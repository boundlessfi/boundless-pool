// SPDX-License-Identifier: MIT
use soroban_sdk::testutils::Ledger;
use soroban_sdk::{Address, BytesN};

use crate::errors::PoolError;
use crate::events;
use crate::limits::{DAY, STOP_MAX};
use crate::testutils::fixtures::{
    contract_error, muxed, trustline, Fixture, GOAL_BY, SETTLE_BY, START,
};
use crate::types::{EntryKind, EntryState, PoolTerms, RefundItem, ReleaseEntry};

struct Grant {
    fixture: Fixture,
    owner: Address,
    manager: Address,
    builder: Address,
    pid: BytesN<32>,
    award: BytesN<32>,
}

impl Grant {
    fn new(terms: impl FnOnce(&Fixture) -> PoolTerms) -> Grant {
        let fixture = Fixture::unpaused();
        fixture.accept_fees();
        let manager = fixture.account();
        let owner = fixture.holder(20_000);
        let pid = fixture.create(
            &owner,
            &PoolTerms {
                manager: Some(manager.clone()),
                manager_allowance: 5_000,
                ..terms(&fixture)
            },
        );
        fixture.fund(&pid, &owner, 10_000);
        let builder = fixture.holder(0);
        let item = fixture.item(&builder, 3_000);
        fixture.award(&owner, &pid, [item.clone()]);
        Grant {
            fixture,
            owner,
            manager,
            builder,
            pid,
            award: item.award,
        }
    }

    fn unlocked() -> Grant {
        Grant::new(Fixture::terms)
    }

    fn crowdfund() -> Grant {
        let fixture = Fixture::unpaused();
        fixture.accept_fees();
        let owner = fixture.account();
        let manager = fixture.account();
        let pid = fixture.create(
            &owner,
            &PoolTerms {
                manager: Some(manager.clone()),
                manager_allowance: 5_000,
                ..fixture.goal_terms(5_000)
            },
        );
        fixture.fund(&pid, &fixture.holder(4_000), 4_000);
        fixture.fund(&pid, &fixture.holder(2_000), 2_000);
        let item = fixture.item(&owner, 2_000);
        fixture.award(&owner, &pid, [item.clone()]);
        Grant {
            fixture,
            builder: owner.clone(),
            owner,
            manager,
            pid,
            award: item.award,
        }
    }

    fn release(&self, amount: i128, expected_released: i128) -> BytesN<32> {
        let release = self.fixture.hash();
        self.fixture.client.release(
            &self.owner,
            &self.pid,
            &self.award,
            &release,
            &amount,
            &expected_released,
        );
        if self.fixture.client.get_pool(&self.pid).unwrap().cosign {
            self.fixture.track_release(&self.pid, &self.award, &release);
        }
        release
    }

    fn release_refusal(&self, by: &Address, amount: i128, expected_released: i128) -> PoolError {
        contract_error(self.fixture.client.try_release(
            by,
            &self.pid,
            &self.award,
            &self.fixture.hash(),
            &amount,
            &expected_released,
        ))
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

    fn schedule_refusal(
        &self,
        by: &Address,
        release: &BytesN<32>,
        amount: i128,
        not_before: u64,
    ) -> PoolError {
        contract_error(self.fixture.client.try_schedule(
            by,
            &self.pid,
            &self.award,
            release,
            &amount,
            &not_before,
        ))
    }

    fn execute_refusal(&self, release: &BytesN<32>) -> PoolError {
        contract_error(
            self.fixture
                .client
                .try_execute(&self.pid, &self.award, release),
        )
    }

    fn approve_refusal(&self, resolver: &Address, release: &BytesN<32>) -> PoolError {
        contract_error(self.fixture.client.try_approve_release(
            resolver,
            &self.pid,
            &self.award,
            release,
        ))
    }

    fn cancel_refusal(&self, release: &BytesN<32>) -> PoolError {
        contract_error(
            self.fixture
                .client
                .try_cancel_scheduled(&self.pid, &self.award, release),
        )
    }

    fn entry(&self, release: &BytesN<32>) -> ReleaseEntry {
        self.fixture
            .client
            .get_release(&self.pid, &self.award, release)
            .unwrap()
    }

    fn scheduled(&self) -> i128 {
        self.fixture
            .client
            .get_award(&self.pid, &self.award)
            .unwrap()
            .scheduled
    }

    fn released(&self) -> i128 {
        self.fixture
            .client
            .get_award(&self.pid, &self.award)
            .unwrap()
            .released
    }

    fn long_stop(&self) -> u64 {
        self.fixture.client.get_pool(&self.pid).unwrap().long_stop()
    }
}

fn released_event(
    grant: &Grant,
    release: &BytesN<32>,
    released: i128,
    fee: i128,
) -> events::Released {
    events::Released {
        pid: grant.pid.clone(),
        award: grant.award.clone(),
        release: release.clone(),
        to: grant.builder.clone(),
        to_muxed_id: None,
        released,
        fee,
        paid: released - fee,
    }
}

#[test]
fn the_owner_releases_part_of_an_award() {
    let grant = Grant::unlocked();
    let fixture = &grant.fixture;
    let release = fixture.hash();

    fixture
        .client
        .release(&grant.owner, &grant.pid, &grant.award, &release, &1_000, &0);

    fixture.assert_signed_only_by(
        &grant.owner,
        "release",
        (
            grant.owner.clone(),
            grant.pid.clone(),
            grant.award.clone(),
            release.clone(),
            1_000i128,
            0i128,
        ),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(released_event(&grant, &release, 1_000, 0))]
    );
    assert_eq!(fixture.balance(&grant.builder), 1_000);
    assert_eq!(grant.released(), 1_000);
    assert_eq!(
        fixture
            .client
            .get_release(&grant.pid, &grant.award, &release),
        None
    );
    fixture.assert_books();
    assert_eq!(
        contract_error(fixture.client.try_release(
            &grant.owner,
            &grant.pid,
            &grant.award,
            &release,
            &1_000,
            &0
        )),
        PoolError::StaleState
    );
    grant.release(2_000, 1_000);
    assert_eq!(fixture.balance(&grant.builder), 3_000);
    fixture.assert_books();
}

#[test]
fn release_refusals() {
    let grant = Grant::unlocked();
    let fixture = &grant.fixture;
    grant.schedule(500, START + DAY);

    assert_eq!(
        grant.release_refusal(&grant.owner, 0, 0),
        PoolError::InvalidAmount
    );
    assert_eq!(
        grant.release_refusal(&grant.owner, 2_501, 0),
        PoolError::InsufficientFunds
    );
    assert_eq!(
        grant.release_refusal(&grant.owner, 100, 100),
        PoolError::StaleState
    );
    assert_eq!(
        grant.release_refusal(&fixture.account(), 100, 0),
        PoolError::Unauthorized
    );
    assert_eq!(
        grant.release_refusal(&fixture.resolver, 100, 0),
        PoolError::Unauthorized
    );
    assert_eq!(
        contract_error(fixture.client.try_release(
            &grant.owner,
            &grant.pid,
            &fixture.hash(),
            &fixture.hash(),
            &100,
            &0
        )),
        PoolError::NotFound
    );
    let signed_by_stranger = fixture.signed_by_stranger(
        "release",
        (
            grant.owner.clone(),
            grant.pid.clone(),
            grant.award.clone(),
            grant.award.clone(),
            100i128,
            0i128,
        ),
        || {
            fixture.client.try_release(
                &grant.owner,
                &grant.pid,
                &grant.award,
                &grant.award,
                &100,
                &0,
            )
        },
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));
    grant.release(2_500, 0);
    assert_eq!(fixture.balance(&grant.builder), 2_500);
    fixture.assert_books();
}

#[test]
fn the_manager_releases_and_schedules_its_own_awards() {
    let grant = Grant::unlocked();
    let fixture = &grant.fixture;
    let winner = fixture.holder(0);
    let item = fixture.item(&winner, 1_000);
    fixture.award(&grant.manager, &grant.pid, [item.clone()]);
    let release = fixture.hash();

    fixture
        .client
        .release(&grant.manager, &grant.pid, &item.award, &release, &400, &0);

    fixture.assert_signed_only_by(
        &grant.manager,
        "release",
        (
            grant.manager.clone(),
            grant.pid.clone(),
            item.award.clone(),
            release,
            400i128,
            0i128,
        ),
    );
    fixture.assert_books();
    let scheduled = fixture.hash();
    fixture.client.schedule(
        &grant.manager,
        &grant.pid,
        &item.award,
        &scheduled,
        &600,
        &(START + DAY),
    );
    fixture.track_release(&grant.pid, &item.award, &scheduled);
    fixture.set_time(START + DAY);
    fixture.client.execute(&grant.pid, &item.award, &scheduled);
    assert_eq!(fixture.balance(&winner), 1_000);
    fixture.assert_books();
}

#[test]
fn anyone_executes_a_scheduled_release_from_not_before() {
    let grant = Grant::unlocked();
    let fixture = &grant.fixture;
    let not_before = START + 30 * DAY;
    let release = fixture.hash();
    assert_eq!(
        grant.schedule_refusal(&grant.owner, &release, 500, SETTLE_BY + 1),
        PoolError::InvalidArgument
    );

    fixture.client.schedule(
        &grant.owner,
        &grant.pid,
        &grant.award,
        &release,
        &500,
        &not_before,
    );
    fixture.track_release(&grant.pid, &grant.award, &release);

    fixture.assert_signed_only_by(
        &grant.owner,
        "schedule",
        (
            grant.owner.clone(),
            grant.pid.clone(),
            grant.award.clone(),
            release.clone(),
            500i128,
            not_before,
        ),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Scheduled {
            pid: grant.pid.clone(),
            award: grant.award.clone(),
            release: release.clone(),
            amount: 500,
            not_before,
        })]
    );
    assert_eq!(
        grant.entry(&release),
        ReleaseEntry {
            amount: 500,
            not_before,
            kind: EntryKind::Scheduled,
            state: EntryState::Pending,
        }
    );
    assert_eq!(grant.scheduled(), 500);
    assert_eq!(
        grant.release_refusal(&grant.owner, 2_501, 0),
        PoolError::InsufficientFunds
    );
    fixture.assert_books();
    fixture.set_time(not_before - 1);
    assert_eq!(grant.execute_refusal(&release), PoolError::TooEarly);
    fixture.set_time(not_before);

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
            released: 500,
            fee: 0,
            paid: 500,
        })]
    );
    assert_eq!(grant.entry(&release).state, EntryState::Executed);
    assert_eq!((grant.scheduled(), grant.released()), (0, 500));
    assert_eq!(fixture.balance(&grant.builder), 500);
    assert_eq!(grant.execute_refusal(&release), PoolError::WrongState);
    fixture.assert_books();
}

#[test]
fn entries_due_together_execute_out_of_order_on_ledgers_sharing_a_timestamp() {
    let grant = Grant::unlocked();
    let fixture = &grant.fixture;
    let not_before = START + DAY;
    let first = grant.schedule(100, not_before);
    let second = grant.schedule(200, not_before);
    fixture.set_time(not_before);

    fixture.client.execute(&grant.pid, &grant.award, &second);
    fixture.assert_books();
    fixture
        .env
        .ledger()
        .set_sequence_number(fixture.env.ledger().sequence() + 1);
    fixture.client.execute(&grant.pid, &grant.award, &first);

    assert_eq!(fixture.now(), not_before);
    assert_eq!(fixture.balance(&grant.builder), 300);
    fixture.assert_books();
}

#[test]
fn schedule_refusals() {
    let grant = Grant::unlocked();
    let fixture = &grant.fixture;
    let other = fixture.item(&fixture.holder(0), 100);
    fixture.award(&grant.owner, &grant.pid, [other.clone()]);
    let taken = grant.schedule(1_000, START + DAY);
    let fresh = fixture.hash();
    let owner = &grant.owner;

    assert_eq!(
        grant.schedule_refusal(owner, &fresh, 100, START),
        PoolError::InvalidArgument
    );
    assert_eq!(
        grant.schedule_refusal(owner, &fresh, 0, START + DAY),
        PoolError::InvalidAmount
    );
    assert_eq!(
        grant.schedule_refusal(owner, &fresh, 2_001, START + DAY),
        PoolError::InsufficientFunds
    );
    assert_eq!(
        grant.schedule_refusal(owner, &taken, 100, START + DAY),
        PoolError::AlreadyExists
    );
    assert_eq!(
        grant.schedule_refusal(&fixture.account(), &fresh, 100, START + DAY),
        PoolError::Unauthorized
    );
    let signed_by_stranger = fixture.signed_by_stranger(
        "schedule",
        (
            owner.clone(),
            grant.pid.clone(),
            grant.award.clone(),
            fresh.clone(),
            100i128,
            START + DAY,
        ),
        || {
            fixture.client.try_schedule(
                owner,
                &grant.pid,
                &grant.award,
                &fresh,
                &100,
                &(START + DAY),
            )
        },
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));
    assert_eq!(
        contract_error(fixture.client.try_schedule(
            owner,
            &grant.pid,
            &fixture.hash(),
            &fresh,
            &100,
            &(START + DAY)
        )),
        PoolError::NotFound
    );
    fixture
        .client
        .schedule(owner, &grant.pid, &other.award, &taken, &100, &SETTLE_BY);
    fixture.track_release(&grant.pid, &other.award, &taken);
    fixture.assert_books();
}

#[test]
fn schedule_is_blocked_by_the_pause_the_stop_and_the_long_stop() {
    let grant = Grant::unlocked();
    let fixture = &grant.fixture;
    let release = fixture.hash();

    fixture.client.pause_entries(&fixture.admin);
    assert_eq!(
        grant.schedule_refusal(&grant.owner, &release, 100, START + DAY),
        PoolError::EntriesPaused
    );
    fixture.client.unpause(&fixture.admin);
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    assert_eq!(
        grant.schedule_refusal(&grant.owner, &release, 100, START + DAY),
        PoolError::Stopped
    );
    fixture.client.lift_stop(&fixture.admin);
    fixture.set_time(grant.long_stop());
    assert_eq!(
        grant.schedule_refusal(&grant.owner, &release, 100, fixture.now() + 1),
        PoolError::TooLate
    );
}

#[test]
fn releases_and_executions_are_open_during_the_pause_and_blocked_by_the_stop() {
    let grant = Grant::unlocked();
    let fixture = &grant.fixture;
    let scheduled = grant.schedule(500, START + DAY);
    let cancelled = grant.schedule(500, START + DAY);
    fixture.set_time(START + DAY);

    fixture
        .client
        .stop(&fixture.admin, &(fixture.now() + STOP_MAX));
    assert_eq!(
        grant.release_refusal(&grant.owner, 100, 0),
        PoolError::Stopped
    );
    assert_eq!(grant.execute_refusal(&scheduled), PoolError::Stopped);
    fixture
        .client
        .cancel_scheduled(&grant.pid, &grant.award, &cancelled);
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.pause_entries(&fixture.admin);
    grant.release(100, 0);
    fixture.assert_books();
    fixture.client.execute(&grant.pid, &grant.award, &scheduled);

    assert_eq!(fixture.balance(&grant.builder), 600);
    fixture.assert_books();
}

#[test]
fn a_cosign_release_waits_for_the_resolver() {
    let grant = Grant::crowdfund();
    let fixture = &grant.fixture;
    let release = fixture.hash();

    fixture
        .client
        .release(&grant.owner, &grant.pid, &grant.award, &release, &1_000, &0);
    fixture.track_release(&grant.pid, &grant.award, &release);

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::ReleaseRequested {
            pid: grant.pid.clone(),
            award: grant.award.clone(),
            release: release.clone(),
            amount: 1_000,
        })]
    );
    assert_eq!(
        grant.entry(&release),
        ReleaseEntry {
            amount: 1_000,
            not_before: START,
            kind: EntryKind::AwaitingApproval,
            state: EntryState::Pending,
        }
    );
    assert_eq!((grant.scheduled(), grant.released()), (1_000, 0));
    assert_eq!(fixture.balance(&fixture.pool), 6_000);
    assert_eq!(grant.execute_refusal(&release), PoolError::WrongState);
    fixture.assert_books();
    trustline(&fixture.env, &grant.builder, &fixture.usdc, true);
    let fees_before = fixture.balance(&fixture.fee_account);

    fixture
        .client
        .approve_release(&fixture.resolver, &grant.pid, &grant.award, &release);

    fixture.assert_signed_only_by(
        &fixture.resolver,
        "approve_release",
        (
            fixture.resolver.clone(),
            grant.pid.clone(),
            grant.award.clone(),
            release.clone(),
        ),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(released_event(&grant, &release, 1_000, 25))]
    );
    assert_eq!(grant.entry(&release).state, EntryState::Executed);
    assert_eq!((grant.scheduled(), grant.released()), (0, 1_000));
    assert_eq!(fixture.balance(&grant.builder), 975);
    assert_eq!(fixture.balance(&fixture.fee_account) - fees_before, 25);
    assert_eq!(
        grant.approve_refusal(&fixture.resolver, &release),
        PoolError::WrongState
    );
    fixture.assert_books();
}

#[test]
fn approve_release_refusals() {
    let grant = Grant::crowdfund();
    let fixture = &grant.fixture;
    let release = grant.release(500, 0);

    for resolver in [&fixture.admin, &grant.owner, &fixture.account()] {
        assert_eq!(
            grant.approve_refusal(resolver, &release),
            PoolError::Unauthorized
        );
    }
    let signed_by_stranger = fixture.signed_by_stranger(
        "approve_release",
        (
            fixture.resolver.clone(),
            grant.pid.clone(),
            grant.award.clone(),
            release.clone(),
        ),
        || {
            fixture.client.try_approve_release(
                &fixture.resolver,
                &grant.pid,
                &grant.award,
                &release,
            )
        },
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));
    assert_eq!(
        grant.approve_refusal(&fixture.resolver, &fixture.hash()),
        PoolError::NotFound
    );
    assert_eq!(
        contract_error(fixture.client.try_release(
            &grant.owner,
            &grant.pid,
            &grant.award,
            &release,
            &100,
            &0
        )),
        PoolError::AlreadyExists
    );
    assert_eq!(
        grant.release_refusal(&grant.owner, 1_501, 0),
        PoolError::InsufficientFunds
    );
    fixture
        .client
        .cancel_scheduled(&grant.pid, &grant.award, &release);
    assert_eq!(
        grant.approve_refusal(&fixture.resolver, &release),
        PoolError::WrongState
    );

    let unlocked = Grant::unlocked();
    let scheduled = unlocked.schedule(100, START + DAY);
    unlocked.fixture.set_time(START + DAY);
    assert_eq!(
        unlocked.approve_refusal(&unlocked.fixture.resolver, &scheduled),
        PoolError::WrongState
    );
    fixture.assert_books();
    unlocked.fixture.assert_books();
}

#[test]
fn the_resolver_never_approves_a_release_to_itself() {
    let grant = Grant::crowdfund();
    let fixture = &grant.fixture;
    let colleague = fixture.holder(0);
    let item = fixture.item_to(&muxed(&colleague), 1_000);
    fixture.award(&grant.owner, &grant.pid, [item.clone()]);
    let release = fixture.hash();
    fixture
        .client
        .release(&grant.owner, &grant.pid, &item.award, &release, &1_000, &0);
    fixture.track_release(&grant.pid, &item.award, &release);
    fixture.client.set_resolver(&fixture.admin, &colleague);

    assert_eq!(
        contract_error(fixture.client.try_approve_release(
            &colleague,
            &grant.pid,
            &item.award,
            &release
        )),
        PoolError::RefusedPayee
    );
    fixture.assert_books();
    fixture
        .client
        .set_resolver(&fixture.admin, &fixture.resolver);
    fixture
        .client
        .approve_release(&fixture.resolver, &grant.pid, &item.award, &release);

    assert_eq!(fixture.balance(&colleague), 975);
    fixture.assert_books();
}

#[test]
fn approve_release_is_open_during_the_pause_and_blocked_by_the_stop() {
    let grant = Grant::crowdfund();
    let fixture = &grant.fixture;
    let release = grant.release(500, 0);
    trustline(&fixture.env, &grant.builder, &fixture.usdc, true);

    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    assert_eq!(
        grant.approve_refusal(&fixture.resolver, &release),
        PoolError::Stopped
    );
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.pause_entries(&fixture.admin);
    fixture
        .client
        .approve_release(&fixture.resolver, &grant.pid, &grant.award, &release);

    assert_eq!(fixture.balance(&grant.builder), 488);
    fixture.assert_books();
}

#[test]
fn a_cosign_pool_refuses_schedule() {
    let grant = Grant::crowdfund();

    assert_eq!(
        grant.schedule_refusal(&grant.owner, &grant.fixture.hash(), 100, START + DAY),
        PoolError::WrongState
    );
}

#[test]
fn execute_refusals() {
    let grant = Grant::unlocked();
    let fixture = &grant.fixture;
    let cancelled = grant.schedule(100, START + DAY);
    fixture
        .client
        .cancel_scheduled(&grant.pid, &grant.award, &cancelled);
    fixture.set_time(START + DAY);

    assert_eq!(grant.execute_refusal(&cancelled), PoolError::WrongState);
    assert_eq!(grant.execute_refusal(&fixture.hash()), PoolError::NotFound);
}

#[test]
fn the_owner_cancels_a_pending_release() {
    let grant = Grant::unlocked();
    let fixture = &grant.fixture;
    let release = grant.schedule(1_000, START + DAY);
    let signed_by_stranger = fixture.signed_by_stranger(
        "cancel_scheduled",
        (grant.pid.clone(), grant.award.clone(), release.clone()),
        || {
            fixture
                .client
                .try_cancel_scheduled(&grant.pid, &grant.award, &release)
        },
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));

    fixture
        .client
        .cancel_scheduled(&grant.pid, &grant.award, &release);

    fixture.assert_signed_only_by(
        &grant.owner,
        "cancel_scheduled",
        (grant.pid.clone(), grant.award.clone(), release.clone()),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::ScheduleCancelled {
            pid: grant.pid.clone(),
            award: grant.award.clone(),
            release: release.clone(),
            amount: 1_000,
            voided: false,
        })]
    );
    assert_eq!(grant.entry(&release).state, EntryState::Cancelled);
    assert_eq!(grant.scheduled(), 0);
    assert_eq!(grant.cancel_refusal(&release), PoolError::WrongState);
    assert_eq!(grant.cancel_refusal(&fixture.hash()), PoolError::NotFound);
    let executed = grant.schedule(100, START + DAY);
    fixture.set_time(START + DAY);
    fixture.client.execute(&grant.pid, &grant.award, &executed);
    assert_eq!(grant.cancel_refusal(&executed), PoolError::WrongState);
    grant.release(2_900, 100);
    fixture.assert_books();
}

#[test]
fn the_owner_cancels_a_release_awaiting_approval() {
    let grant = Grant::crowdfund();
    let fixture = &grant.fixture;
    let release = grant.release(800, 0);

    fixture
        .client
        .cancel_scheduled(&grant.pid, &grant.award, &release);

    assert_eq!(grant.entry(&release).state, EntryState::Cancelled);
    assert_eq!(grant.scheduled(), 0);
    fixture.assert_books();
}

#[test]
fn from_the_long_stop_anyone_voids_a_release_awaiting_approval() {
    let grant = Grant::crowdfund();
    let fixture = &grant.fixture;
    let release = grant.release(800, 0);
    fixture.set_time(grant.long_stop() - 1);
    fixture.env.set_auths(&[]);
    assert!(fixture
        .client
        .try_cancel_scheduled(&grant.pid, &grant.award, &release)
        .is_err());
    fixture.set_time(grant.long_stop());

    fixture
        .client
        .cancel_scheduled(&grant.pid, &grant.award, &release);
    fixture.env.mock_all_auths();

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::ScheduleCancelled {
            pid: grant.pid.clone(),
            award: grant.award.clone(),
            release: release.clone(),
            amount: 800,
            voided: true,
        })]
    );
    assert_eq!(grant.entry(&release).state, EntryState::Voided);
    assert_eq!(grant.scheduled(), 0);
    fixture.assert_books();
}

#[test]
fn from_the_long_stop_scheduled_releases_are_executed_not_voided() {
    let grant = Grant::unlocked();
    let fixture = &grant.fixture;
    let release = grant.schedule(700, SETTLE_BY);
    fixture.set_time(grant.long_stop());
    fixture.env.set_auths(&[]);

    assert!(fixture
        .client
        .try_cancel_scheduled(&grant.pid, &grant.award, &release)
        .is_err());
    fixture.client.execute(&grant.pid, &grant.award, &release);
    fixture.assert_books();
    fixture.client.expire(&grant.pid, &grant.award);
    fixture.client.cancel(&grant.pid);
    fixture.env.mock_all_auths();

    assert_eq!(fixture.balance(&grant.builder), 700);
    assert_eq!(fixture.balance(&grant.owner), 20_000 - 10_250 + 9_300);
    fixture.assert_books();
}

#[test]
fn a_crowdfund_winds_down_from_the_long_stop_with_no_role() {
    let grant = Grant::crowdfund();
    let fixture = &grant.fixture;
    let backers = [fixture.holder(1_000), fixture.holder(3_000)];
    fixture.set_time(GOAL_BY - 1);
    let contributions = [
        fixture.fund(&grant.pid, &backers[0], 1_000),
        fixture.fund(&grant.pid, &backers[1], 3_000),
    ];
    let awaiting = grant.release(500, 0);
    let paid = grant.release(500, 0);
    fixture
        .client
        .approve_release(&fixture.resolver, &grant.pid, &grant.award, &paid);
    fixture.assert_books();
    fixture.set_time(grant.long_stop());
    fixture.env.set_auths(&[]);

    fixture
        .client
        .cancel_scheduled(&grant.pid, &grant.award, &awaiting);
    fixture.client.expire(&grant.pid, &grant.award);
    fixture.client.cancel(&grant.pid);
    fixture.assert_books();
    let mut items = soroban_sdk::Vec::new(&fixture.env);
    for (backer, contribution) in backers.iter().zip(&contributions) {
        items.push_back(RefundItem {
            from: backer.clone(),
            contribution: contribution.clone(),
        });
    }
    fixture.client.refund(&grant.pid, &items);
    fixture.env.mock_all_auths();

    let pool = fixture.client.get_pool(&grant.pid).unwrap();
    assert_eq!((pool.allocated, pool.released), (500, 500));
    assert_eq!(pool.refundable, 9_500);
    assert_eq!(backers.map(|backer| fixture.balance(&backer)), [950, 2_850]);
    let builder_award = fixture.client.get_award(&grant.pid, &grant.award).unwrap();
    assert_eq!(builder_award.held, 488);
    fixture.assert_books();
}
