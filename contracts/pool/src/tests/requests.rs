// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, Vec};

use crate::errors::PoolError;
use crate::events;
use crate::limits::{DAY, STOP_MAX};
use crate::testutils::fixtures::{contract_error, muxed, Fixture, START};
use crate::types::{Award, AwardItem, DueItem, EntryKind, EntryState, PoolTerms, ReleaseEntry};

const REVIEW: u64 = 14 * DAY;

struct Grant {
    fixture: Fixture,
    owner: Address,
    builder: Address,
    pid: BytesN<32>,
    award: BytesN<32>,
}

impl Grant {
    fn new(due: &[(i128, u64)]) -> Grant {
        let fixture = Fixture::unpaused();
        fixture.accept_fees();
        let owner = fixture.holder(20_000);
        let pid = fixture.create(
            &owner,
            &PoolTerms {
                review_secs: REVIEW,
                ..fixture.terms()
            },
        );
        fixture.fund(&pid, &owner, 10_000);
        let builder = fixture.holder(0);
        let mut schedule = Vec::new(&fixture.env);
        for (amount, due_at) in due {
            schedule.push_back(DueItem {
                amount: *amount,
                due_at: *due_at,
            });
        }
        let item = AwardItem {
            due: schedule,
            ..fixture.item(&builder, 3_000)
        };
        fixture.award(&owner, &pid, [item.clone()]);
        Grant {
            fixture,
            owner,
            builder,
            pid,
            award: item.award,
        }
    }

    fn open() -> Grant {
        Grant::new(&[])
    }

    fn request(&self, amount: i128) -> BytesN<32> {
        self.request_on(&self.award, amount)
    }

    fn request_on(&self, award: &BytesN<32>, amount: i128) -> BytesN<32> {
        let release = self.fixture.hash();
        self.fixture
            .client
            .request_payment(&self.pid, award, &release, &amount);
        self.fixture.track_release(&self.pid, award, &release);
        release
    }

    fn request_refusal(&self, release: &BytesN<32>, amount: i128) -> PoolError {
        contract_error(self.fixture.client.try_request_payment(
            &self.pid,
            &self.award,
            release,
            &amount,
        ))
    }

    fn dispute_refusal(&self, release: &BytesN<32>) -> PoolError {
        contract_error(
            self.fixture
                .client
                .try_dispute(&self.pid, &self.award, release),
        )
    }

    fn approve_refusal(&self, release: &BytesN<32>) -> PoolError {
        contract_error(
            self.fixture
                .client
                .try_approve_request(&self.pid, &self.award, release),
        )
    }

    fn execute_refusal(&self, release: &BytesN<32>) -> PoolError {
        contract_error(
            self.fixture
                .client
                .try_execute(&self.pid, &self.award, release),
        )
    }

    fn schedule(&self, amount: i128, not_before: u64) -> BytesN<32> {
        let release = self.fixture.hash();
        self.fixture.client.schedule(
            &self.owner,
            &self.pid,
            &self.award,
            &release,
            &amount,
            &not_before,
        );
        self.fixture.track_release(&self.pid, &self.award, &release);
        release
    }

    fn entry(&self, release: &BytesN<32>) -> ReleaseEntry {
        self.fixture
            .client
            .get_release(&self.pid, &self.award, release)
            .unwrap()
    }

    fn record(&self) -> Award {
        self.fixture
            .client
            .get_award(&self.pid, &self.award)
            .unwrap()
    }
}

#[test]
fn the_recipient_requests_and_anyone_executes_after_the_review() {
    let grant = Grant::open();
    let fixture = &grant.fixture;
    let release = fixture.hash();

    fixture
        .client
        .request_payment(&grant.pid, &grant.award, &release, &1_500);
    fixture.track_release(&grant.pid, &grant.award, &release);

    fixture.assert_signed_only_by(
        &grant.builder,
        "request_payment",
        (
            grant.pid.clone(),
            grant.award.clone(),
            release.clone(),
            1_500i128,
        ),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::PaymentRequested {
            pid: grant.pid.clone(),
            award: grant.award.clone(),
            release: release.clone(),
            amount: 1_500,
            not_before: START + REVIEW,
        })]
    );
    assert_eq!(
        grant.entry(&release),
        ReleaseEntry {
            amount: 1_500,
            not_before: START + REVIEW,
            kind: EntryKind::Requested,
            state: EntryState::Pending,
        }
    );
    let requested = grant.record();
    assert_eq!(requested.scheduled, 1_500);
    assert_eq!(requested.open_request, Some(release.clone()));
    fixture.assert_books();
    fixture.set_time(START + REVIEW - 1);
    assert_eq!(grant.execute_refusal(&release), PoolError::TooEarly);
    fixture.set_time(START + REVIEW);

    fixture.env.set_auths(&[]);
    fixture.client.execute(&grant.pid, &grant.award, &release);
    fixture.env.mock_all_auths();

    assert_eq!(fixture.env.auths(), []);
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Executed {
            pid: grant.pid.clone(),
            award: grant.award.clone(),
            release: release.clone(),
            to: grant.builder.clone(),
            to_muxed_id: None,
            released: 1_500,
            fee: 0,
            paid: 1_500,
        })]
    );
    assert_eq!(grant.entry(&release).state, EntryState::Executed);
    let paid = grant.record();
    assert_eq!((paid.scheduled, paid.released), (0, 1_500));
    assert_eq!(paid.open_request, None);
    assert_eq!(fixture.balance(&grant.builder), 1_500);
    fixture.assert_books();
    grant.request(1_500);
    fixture.assert_books();
}

#[test]
fn request_payment_refusals() {
    let grant = Grant::open();
    let fixture = &grant.fixture;
    let taken = grant.request(1_000);
    let fresh = fixture.hash();

    assert_eq!(grant.request_refusal(&fresh, 100), PoolError::WrongState);
    fixture
        .client
        .approve_request(&grant.pid, &grant.award, &taken);
    fixture.assert_books();
    assert_eq!(grant.request_refusal(&taken, 100), PoolError::AlreadyExists);
    assert_eq!(grant.request_refusal(&fresh, 0), PoolError::InvalidAmount);
    assert_eq!(
        grant.request_refusal(&fresh, 2_001),
        PoolError::InsufficientFunds
    );
    assert_eq!(
        contract_error(fixture.client.try_request_payment(
            &grant.pid,
            &fixture.hash(),
            &fresh,
            &100
        )),
        PoolError::NotFound
    );
    let signed_by_stranger = fixture.signed_by_stranger(
        "request_payment",
        (
            grant.pid.clone(),
            grant.award.clone(),
            fresh.clone(),
            100i128,
        ),
        || {
            fixture
                .client
                .try_request_payment(&grant.pid, &grant.award, &fresh, &100)
        },
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));

    let exchange = fixture.holder(0);
    let vault = fixture.deployed_contract();
    let shared = [
        fixture.item_to(&muxed(&exchange), 100),
        fixture.item_to(&muxed(&vault), 100),
    ];
    fixture.award(&grant.owner, &grant.pid, &shared);
    for item in &shared {
        assert_eq!(
            contract_error(fixture.client.try_request_payment(
                &grant.pid,
                &item.award,
                &fixture.hash(),
                &100
            )),
            PoolError::Unauthorized
        );
    }
    let wallet = fixture.deployed_contract();
    let own = fixture.item(&wallet, 100);
    fixture.award(&grant.owner, &grant.pid, [own.clone()]);
    let release = grant.request_on(&own.award, 100);
    fixture.assert_signed_only_by(
        &wallet,
        "request_payment",
        (grant.pid.clone(), own.award.clone(), release, 100i128),
    );
    grant.request(2_000);
    fixture.assert_books();
}

#[test]
fn requests_need_a_review_period() {
    let fixture = Fixture::unpaused();
    let owner = fixture.holder(2_000);
    let pid = fixture.create(&owner, &fixture.terms());
    fixture.fund(&pid, &owner, 1_000);
    let item = fixture.item(&fixture.holder(0), 100);
    fixture.award(&owner, &pid, [item.clone()]);

    assert_eq!(
        contract_error(fixture.client.try_request_payment(
            &pid,
            &item.award,
            &fixture.hash(),
            &100
        )),
        PoolError::WrongState
    );
}

#[test]
fn requests_follow_the_due_schedule() {
    let day = |days: u64| START + days * DAY;
    let grant = Grant::new(&[(1_000, day(10)), (1_000, day(20)), (1_000, day(30))]);
    let fixture = &grant.fixture;
    let fresh = fixture.hash();
    fixture.set_time(day(10) - 1);
    assert_eq!(
        grant.request_refusal(&fresh, 1),
        PoolError::InsufficientFunds
    );
    fixture.set_time(day(10));
    assert_eq!(
        grant.request_refusal(&fresh, 1_001),
        PoolError::InsufficientFunds
    );

    let first = grant.request(1_000);
    fixture.assert_books();
    fixture.set_time(day(11));
    fixture
        .client
        .approve_request(&grant.pid, &grant.award, &first);
    fixture.assert_books();
    fixture.set_time(day(20));
    assert_eq!(
        grant.request_refusal(&fresh, 1_001),
        PoolError::InsufficientFunds
    );
    fixture.client.release(
        &grant.owner,
        &grant.pid,
        &grant.award,
        &fixture.hash(),
        &1_500,
        &1_000,
    );
    fixture.assert_books();
    assert_eq!(
        grant.request_refusal(&fresh, 1),
        PoolError::InsufficientFunds
    );
    fixture.set_time(day(30));
    assert_eq!(
        grant.request_refusal(&fresh, 501),
        PoolError::InsufficientFunds
    );
    let last = grant.request(500);

    assert_eq!(grant.record().scheduled, 500);
    fixture.set_time(day(30) + REVIEW);
    fixture.client.execute(&grant.pid, &grant.award, &last);
    assert_eq!(fixture.balance(&grant.builder), 3_000);
    fixture.assert_books();
}

#[test]
fn the_owner_disputes_a_request_within_its_review() {
    let grant = Grant::open();
    let fixture = &grant.fixture;
    let release = grant.request(1_000);
    fixture.set_time(START + REVIEW - 1);

    fixture.client.dispute(&grant.pid, &grant.award, &release);

    fixture.assert_signed_only_by(
        &grant.owner,
        "dispute",
        (grant.pid.clone(), grant.award.clone(), release.clone()),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Disputed {
            pid: grant.pid.clone(),
            award: grant.award.clone(),
            release: release.clone(),
        })]
    );
    assert_eq!(grant.entry(&release).state, EntryState::Disputed);
    let disputed = grant.record();
    assert_eq!(disputed.scheduled, 1_000);
    assert_eq!(disputed.open_request, Some(release.clone()));
    fixture.assert_books();
    fixture.set_time(START + REVIEW);
    assert_eq!(grant.execute_refusal(&release), PoolError::WrongState);
    assert_eq!(grant.dispute_refusal(&release), PoolError::WrongState);
    assert_eq!(
        grant.request_refusal(&fixture.hash(), 100),
        PoolError::WrongState
    );
    assert_eq!(
        contract_error(
            fixture
                .client
                .try_cancel_scheduled(&grant.pid, &grant.award, &release)
        ),
        PoolError::WrongState
    );
    assert_eq!(fixture.balance(&grant.builder), 0);
    fixture.assert_books();
}

#[test]
fn a_dispute_is_too_late_from_not_before() {
    let grant = Grant::open();
    let fixture = &grant.fixture;
    let release = grant.request(1_000);
    let scheduled = grant.schedule(500, START + DAY);
    fixture.set_time(START + REVIEW);

    assert_eq!(grant.dispute_refusal(&release), PoolError::TooLate);
    assert_eq!(grant.dispute_refusal(&scheduled), PoolError::WrongState);
    assert_eq!(grant.dispute_refusal(&fixture.hash()), PoolError::NotFound);
    let signed_by_stranger = fixture.signed_by_stranger(
        "dispute",
        (grant.pid.clone(), grant.award.clone(), release.clone()),
        || {
            fixture
                .client
                .try_dispute(&grant.pid, &grant.award, &release)
        },
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));
    fixture.client.execute(&grant.pid, &grant.award, &release);
    assert_eq!(grant.dispute_refusal(&release), PoolError::WrongState);
    assert_eq!(fixture.balance(&grant.builder), 1_000);
    fixture.assert_books();
}

#[test]
fn the_owner_cannot_cancel_a_request() {
    let grant = Grant::open();
    let release = grant.request(1_000);

    assert_eq!(
        contract_error(grant.fixture.client.try_cancel_scheduled(
            &grant.pid,
            &grant.award,
            &release
        )),
        PoolError::WrongState
    );
    assert_eq!(grant.entry(&release).state, EntryState::Pending);
}

#[test]
fn the_owner_approves_a_request_early_or_after_disputing_it() {
    let grant = Grant::open();
    let fixture = &grant.fixture;
    let early = grant.request(1_000);

    fixture
        .client
        .approve_request(&grant.pid, &grant.award, &early);

    fixture.assert_signed_only_by(
        &grant.owner,
        "approve_request",
        (grant.pid.clone(), grant.award.clone(), early.clone()),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Released {
            pid: grant.pid.clone(),
            award: grant.award.clone(),
            release: early.clone(),
            to: grant.builder.clone(),
            to_muxed_id: None,
            released: 1_000,
            fee: 0,
            paid: 1_000,
        })]
    );
    assert_eq!(grant.entry(&early).state, EntryState::Executed);
    assert_eq!(grant.record().open_request, None);
    assert_eq!(fixture.balance(&grant.builder), 1_000);
    fixture.assert_books();
    let disputed = grant.request(500);
    fixture.client.dispute(&grant.pid, &grant.award, &disputed);
    fixture.set_time(START + 2 * REVIEW);

    fixture
        .client
        .approve_request(&grant.pid, &grant.award, &disputed);

    assert_eq!(grant.entry(&disputed).state, EntryState::Executed);
    assert_eq!(fixture.balance(&grant.builder), 1_500);
    fixture.assert_books();
    assert_eq!(grant.approve_refusal(&disputed), PoolError::WrongState);
    assert_eq!(grant.approve_refusal(&fixture.hash()), PoolError::NotFound);
    let scheduled = grant.schedule(100, START + 3 * REVIEW);
    assert_eq!(grant.approve_refusal(&scheduled), PoolError::WrongState);
    let pending = grant.request(100);
    let signed_by_stranger = fixture.signed_by_stranger(
        "approve_request",
        (grant.pid.clone(), grant.award.clone(), pending.clone()),
        || {
            fixture
                .client
                .try_approve_request(&grant.pid, &grant.award, &pending)
        },
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));
    fixture.assert_books();
}

#[test]
fn requests_are_open_during_the_pause_and_blocked_by_the_stop() {
    let grant = Grant::open();
    let fixture = &grant.fixture;

    fixture.client.pause_entries(&fixture.admin);
    let paused = grant.request(500);
    fixture.client.dispute(&grant.pid, &grant.award, &paused);
    fixture
        .client
        .approve_request(&grant.pid, &grant.award, &paused);
    fixture.assert_books();
    let pending = grant.request(500);
    fixture.client.unpause(&fixture.admin);
    fixture
        .client
        .stop(&fixture.admin, &(fixture.now() + STOP_MAX));

    assert_eq!(
        grant.request_refusal(&fixture.hash(), 100),
        PoolError::Stopped
    );
    assert_eq!(grant.approve_refusal(&pending), PoolError::Stopped);
    assert_eq!(grant.execute_refusal(&pending), PoolError::Stopped);
    fixture.client.dispute(&grant.pid, &grant.award, &pending);
    fixture.client.lift_stop(&fixture.admin);

    assert_eq!(grant.entry(&pending).state, EntryState::Disputed);
    assert_eq!(fixture.balance(&grant.builder), 500);
    fixture.assert_books();
}

#[test]
fn requests_end_at_the_long_stop() {
    let grant = Grant::open();
    let fixture = &grant.fixture;
    let long_stop = fixture.client.get_pool(&grant.pid).unwrap().long_stop();
    fixture.set_time(long_stop - 1);
    let late = grant.request(1_000);
    fixture.set_time(long_stop);

    assert_eq!(
        grant.request_refusal(&fixture.hash(), 100),
        PoolError::TooLate
    );
    assert_eq!(grant.execute_refusal(&late), PoolError::TooEarly);
    fixture.set_time(long_stop - 1 + REVIEW);
    fixture.env.set_auths(&[]);
    fixture.client.execute(&grant.pid, &grant.award, &late);
    fixture.env.mock_all_auths();

    assert_eq!(fixture.balance(&grant.builder), 1_000);
    fixture.assert_books();
}

#[test]
fn a_request_the_payee_cannot_receive_is_held_and_claimed() {
    let grant = Grant::open();
    let fixture = &grant.fixture;
    let release = grant.request(800);
    fixture.deauthorize(&grant.builder);
    fixture.set_time(START + REVIEW);

    fixture.client.execute(&grant.pid, &grant.award, &release);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(events::PaymentDeferred {
                pid: grant.pid.clone(),
                award: grant.award.clone(),
                held: 800,
            }),
            fixture.event(events::Executed {
                pid: grant.pid.clone(),
                award: grant.award.clone(),
                release: release.clone(),
                to: grant.builder.clone(),
                to_muxed_id: None,
                released: 800,
                fee: 0,
                paid: 0,
            }),
        ]
    );
    assert_eq!(grant.record().held, 800);
    fixture.assert_books();
    fixture.reauthorize(&grant.builder);
    fixture.client.claim(&grant.pid, &grant.award);
    assert_eq!(fixture.balance(&grant.builder), 800);
    fixture.assert_books();
}
