// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, Vec};

use crate::errors::PoolError;
use crate::events;
use crate::limits::{DAY, MAX_BATCH, MAX_DUE_ITEMS, STOP_MAX};
use crate::testutils::fixtures::{
    contract_error, missing_account, missing_contract, muxed, plain, trustline, Fixture, GOAL_BY,
    START,
};
use crate::types::{Award, AwardItem, DueItem, Ground, PoolTerms, SettlementAction};

const ALLOWANCE: i128 = 600;

struct Program {
    fixture: Fixture,
    owner: Address,
    manager: Address,
    pid: BytesN<32>,
}

impl Program {
    fn new(change: impl FnOnce(&mut PoolTerms)) -> Program {
        let fixture = Fixture::unpaused();
        fixture.accept_fees();
        let manager = fixture.account();
        let mut terms = PoolTerms {
            manager: Some(manager.clone()),
            manager_allowance: ALLOWANCE,
            ..fixture.terms()
        };
        change(&mut terms);
        let owner = fixture.holder(2_000);
        let pid = fixture.create(&owner, &terms);
        fixture.fund(&pid, &owner, 1_000);
        Program {
            fixture,
            owner,
            manager,
            pid,
        }
    }

    fn unlocked() -> Program {
        Program::new(|_| {})
    }

    fn refusal_by(&self, by: &Address, items: impl AsRef<[AwardItem]>) -> PoolError {
        let batch = self.fixture.batch(items);
        contract_error(self.fixture.client.try_award(by, &self.pid, &batch))
    }

    fn refusal(&self, items: impl AsRef<[AwardItem]>) -> PoolError {
        self.refusal_by(&self.owner, items)
    }

    fn award(&self, items: impl AsRef<[AwardItem]>) {
        self.fixture.award(&self.owner, &self.pid, items);
    }

    fn record(&self, item: &AwardItem) -> Option<Award> {
        self.fixture.client.get_award(&self.pid, &item.award)
    }

    fn raise_refusal(&self, by: &Address, item: &AwardItem, amount: i128) -> PoolError {
        contract_error(
            self.fixture
                .client
                .try_raise(by, &self.pid, &item.award, &amount),
        )
    }

    fn reduce_refusal(&self, item: &AwardItem, amount: i128) -> PoolError {
        contract_error(
            self.fixture
                .client
                .try_reduce(&self.pid, &item.award, &amount),
        )
    }

    fn expire_refusal(&self, item: &AwardItem) -> PoolError {
        contract_error(self.fixture.client.try_expire(&self.pid, &item.award))
    }

    fn allocated(&self) -> i128 {
        self.fixture.client.get_pool(&self.pid).unwrap().allocated
    }

    fn due(&self, items: &[(i128, u64)]) -> Vec<DueItem> {
        let mut due = Vec::new(&self.fixture.env);
        for (amount, due_at) in items {
            due.push_back(DueItem {
                amount: *amount,
                due_at: *due_at,
            });
        }
        due
    }

    fn scheduled_item(&self, amount: i128, due: &[(i128, u64)]) -> AwardItem {
        AwardItem {
            due: self.due(due),
            ..self.fixture.item(&self.fixture.holder(0), amount)
        }
    }
}

fn awarded(pid: &BytesN<32>, item: &AwardItem, released: i128, paid: i128) -> events::Awarded {
    events::Awarded {
        pid: pid.clone(),
        award: item.award.clone(),
        to: item.recipient.address(),
        to_muxed_id: item.recipient.id(),
        amount: item.amount,
        released,
        fee: 0,
        paid,
    }
}

#[test]
fn the_owner_awards_a_batch_for_later_payment() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let first = fixture.item(&fixture.holder(0), 300);
    let second = AwardItem {
        expires_at: Some(START + 40 * DAY),
        ..program.scheduled_item(200, &[(50, START + 10 * DAY), (150, START + 20 * DAY)])
    };
    let items = fixture.batch(&[first.clone(), second.clone()]);

    fixture.client.award(&program.owner, &program.pid, &items);
    fixture.track_award(&program.pid, &first.award);
    fixture.track_award(&program.pid, &second.award);

    fixture.assert_signed_only_by(
        &program.owner,
        "award",
        (program.owner.clone(), program.pid.clone(), items),
    );
    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(awarded(&program.pid, &first, 0, 0)),
            fixture.event(awarded(&program.pid, &second, 0, 0)),
        ]
    );
    assert_eq!(
        program.record(&first),
        Some(Award {
            recipient: first.recipient.clone(),
            amount: 300,
            released: 0,
            scheduled: 0,
            held: 0,
            due: Vec::new(&fixture.env),
            expires_at: None,
            open_request: None,
            by_manager: false,
        })
    );
    let stored = program.record(&second).unwrap();
    assert_eq!(
        (stored.due, stored.expires_at),
        (second.due, second.expires_at)
    );
    let pool = fixture.client.get_pool(&program.pid).unwrap();
    assert_eq!((pool.allocated, pool.released), (500, 0));
    assert_eq!(pool.manager_allocated, 0);
    assert_eq!(fixture.balance(&fixture.pool), 1_000);
    fixture.assert_books();
}

#[test]
fn pay_now_items_are_paid_at_award() {
    let program = Program::new(|terms| terms.locked = true);
    let fixture = &program.fixture;
    let winners = [fixture.holder(0), fixture.holder(0), fixture.holder(0)];
    let items = [
        fixture.paid_item(&winners[0], 500),
        fixture.paid_item(&winners[1], 300),
        fixture.paid_item(&winners[2], 200),
    ];
    let fees_before = fixture.balance(&fixture.fee_account);

    program.award(&items);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(awarded(&program.pid, &items[0], 500, 500)),
            fixture.event(awarded(&program.pid, &items[1], 300, 300)),
            fixture.event(awarded(&program.pid, &items[2], 200, 200)),
        ]
    );
    assert_eq!(
        winners.map(|winner| fixture.balance(&winner)),
        [500, 300, 200]
    );
    assert_eq!(fixture.balance(&fixture.fee_account), fees_before);
    let pool = fixture.client.get_pool(&program.pid).unwrap();
    assert_eq!((pool.allocated, pool.released), (1_000, 1_000));
    assert_eq!(program.record(&items[0]).unwrap().released, 500);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn only_the_owner_and_the_manager_award() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let item = fixture.item(&fixture.holder(0), 100);
    let batch = fixture.batch([item.clone()]);

    let signed_by_stranger = fixture.signed_by_stranger(
        "award",
        (program.owner.clone(), program.pid.clone(), batch.clone()),
        || {
            fixture
                .client
                .try_award(&program.owner, &program.pid, &batch)
        },
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));
    for by in [
        &fixture.account(),
        &fixture.admin,
        &fixture.resolver,
        &fixture.fee_authority,
    ] {
        assert_eq!(
            program.refusal_by(by, [item.clone()]),
            PoolError::Unauthorized
        );
    }
    assert_eq!(program.record(&item), None);

    fixture.award(&program.manager, &program.pid, [item.clone()]);

    fixture.assert_signed_only_by(
        &program.manager,
        "award",
        (program.manager.clone(), program.pid.clone(), batch),
    );
    assert!(program.record(&item).unwrap().by_manager);
    fixture.assert_books();
}

#[test]
fn a_pool_without_a_manager_takes_awards_from_its_owner_only() {
    let program = Program::new(|terms| {
        terms.manager = None;
        terms.manager_allowance = 0;
    });
    let item = program.fixture.item(&program.fixture.holder(0), 100);

    assert_eq!(
        program.refusal_by(&program.manager, &[item]),
        PoolError::Unauthorized
    );
}

#[test]
fn the_manager_awards_up_to_its_allowance() {
    let program = Program::new(|terms| terms.locked = true);
    let fixture = &program.fixture;
    let paid: std::vec::Vec<AwardItem> = (0..MAX_BATCH)
        .map(|_| fixture.paid_item(&fixture.holder(0), 25))
        .collect();
    let batch = 25 * i128::from(MAX_BATCH);
    // The harness records auths on a shadow budget that a full batch paid at
    // once runs out of; the host still meters the call itself.
    fixture.env.cost_estimate().budget().reset_unlimited();

    fixture.award(&program.manager, &program.pid, &paid);

    assert_eq!(fixture.emitted().events().len(), MAX_BATCH as usize);
    let pool = fixture.client.get_pool(&program.pid).unwrap();
    assert_eq!((pool.manager_allocated, pool.released), (batch, batch));
    fixture.assert_books();
    let over: std::vec::Vec<AwardItem> = (0..=(ALLOWANCE - batch) / 25)
        .map(|_| fixture.item(&fixture.holder(0), 25))
        .collect();
    assert_eq!(
        program.refusal_by(&program.manager, &over),
        PoolError::AllowanceExceeded
    );
    assert_eq!(program.record(&over[0]), None);
    fixture.award(&program.manager, &program.pid, &over[1..]);
    assert_eq!(
        fixture
            .client
            .get_pool(&program.pid)
            .unwrap()
            .manager_allocated,
        ALLOWANCE
    );

    fixture.client.reduce(&program.pid, &over[1].award, &25);

    assert_eq!(
        fixture
            .client
            .get_pool(&program.pid)
            .unwrap()
            .manager_allocated,
        ALLOWANCE
    );
    assert_eq!(
        program.refusal_by(&program.manager, &[fixture.item(&fixture.holder(0), 1)]),
        PoolError::AllowanceExceeded
    );
    program.award(&[fixture.item(&fixture.holder(0), 100)]);
    fixture.assert_books();
}

#[test]
fn a_manager_acts_only_on_awards_it_made() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let item = fixture.item(&fixture.holder(0), 300);
    program.award([item.clone()]);
    let manager = &program.manager;

    assert_eq!(
        program.raise_refusal(manager, &item, 10),
        PoolError::Unauthorized
    );
    assert_eq!(
        contract_error(fixture.client.try_release(
            manager,
            &program.pid,
            &item.award,
            &fixture.hash(),
            &10,
            &0
        )),
        PoolError::Unauthorized
    );
    assert_eq!(
        contract_error(fixture.client.try_schedule(
            manager,
            &program.pid,
            &item.award,
            &fixture.hash(),
            &10,
            &(START + DAY)
        )),
        PoolError::Unauthorized
    );
    assert_eq!(program.record(&item).unwrap().amount, 300);
}

#[test]
fn an_award_batch_holds_one_to_max_batch_items() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let too_many: std::vec::Vec<AwardItem> = (0..=MAX_BATCH)
        .map(|_| fixture.item(&fixture.holder(0), 1))
        .collect();
    let item = fixture.item(&fixture.holder(0), 100);
    let repeated = AwardItem {
        amount: 50,
        ..item.clone()
    };

    assert_eq!(program.refusal(&[]), PoolError::BatchSize);
    assert_eq!(program.refusal(&too_many), PoolError::BatchSize);
    assert_eq!(
        program.refusal(&[item.clone(), repeated.clone()]),
        PoolError::AlreadyExists
    );
    assert_eq!(program.record(&item), None);
    assert_eq!(program.allocated(), 0);
    program.award(&too_many[1..]);
    program.award([item.clone()]);
    assert_eq!(program.refusal(&[repeated]), PoolError::AlreadyExists);
    assert_eq!(program.record(&item).unwrap().amount, 100);
    fixture.assert_books();
}

// Settlements award under ids whose first byte is 0xFF, so neither the owner
// nor the manager can create one; the byte below is an ordinary id.
#[test]
fn award_ids_whose_first_byte_is_0xff_are_left_to_settlements() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let winner = fixture.holder(0);
    let under = |first: u8, rest: u8| {
        let mut id = [rest; 32];
        id[0] = first;
        AwardItem {
            award: BytesN::from_array(&fixture.env, &id),
            ..fixture.item(&winner, 100)
        }
    };
    let (lowest, highest) = (under(0xFF, 0x00), under(0xFF, 0xFF));

    for reserved in [&lowest, &highest] {
        assert_eq!(
            program.refusal([reserved.clone()]),
            PoolError::InvalidArgument
        );
        assert_eq!(
            program.refusal_by(&program.manager, [reserved.clone()]),
            PoolError::InvalidArgument
        );
    }
    assert_eq!(
        program.refusal([fixture.item(&winner, 100), highest.clone()]),
        PoolError::InvalidArgument
    );
    assert_eq!(program.record(&lowest), None);
    assert_eq!(program.allocated(), 0);

    let ordinary = under(0xFE, 0xFF);
    program.award([ordinary.clone()]);
    assert_eq!(program.record(&ordinary).unwrap().amount, 100);
    fixture.assert_books();
}

#[test]
fn award_refusals() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let winner = fixture.holder(0);
    let expiring = |expires_at: u64| AwardItem {
        expires_at: Some(expires_at),
        ..fixture.item(&winner, 100)
    };

    assert_eq!(
        program.refusal(&[fixture.item(&winner, 0)]),
        PoolError::InvalidAmount
    );
    assert_eq!(
        program.refusal(&[fixture.item(&winner, -1)]),
        PoolError::InvalidAmount
    );
    assert_eq!(
        program.refusal(&[fixture.item(&winner, i128::MAX), fixture.item(&winner, 1)]),
        PoolError::InvalidAmount
    );
    assert_eq!(
        program.refusal(&[expiring(START)]),
        PoolError::InvalidArgument
    );
    assert_eq!(
        program.refusal(&[AwardItem {
            pay_now: true,
            ..expiring(START + 1)
        }]),
        PoolError::InvalidArgument
    );
    assert_eq!(
        program.refusal(&[fixture.item(&winner, 600), fixture.item(&winner, 401)]),
        PoolError::InsufficientFunds
    );
    assert_eq!(
        contract_error(fixture.client.try_award(
            &program.owner,
            &fixture.hash(),
            &fixture.batch(&[fixture.item(&winner, 100)])
        )),
        PoolError::NotFound
    );
    assert_eq!(program.allocated(), 0);

    program.award(&[expiring(START + 1), fixture.item(&winner, 900)]);
    assert_eq!(program.allocated(), 1_000);
    fixture.assert_books();
}

#[test]
fn refused_payees_are_refused_at_award() {
    let program = Program::unlocked();
    let locked = Program::new(|terms| terms.locked = true);
    let fixture = &program.fixture;
    let issuer = fixture.usdc_issuer();
    let deauthorized = fixture.holder(0);
    fixture.deauthorize(&deauthorized);
    let refused = [
        plain(&fixture.pool),
        plain(&fixture.usdc.address()),
        plain(&fixture.native),
        plain(&issuer),
        muxed(&issuer),
        plain(&missing_account(&fixture.env)),
        plain(&missing_contract(&fixture.env)),
        plain(&fixture.fee_account),
        plain(&fixture.resolver),
        plain(&fixture.admin),
        plain(&fixture.fee_authority),
        plain(&program.manager),
        plain(&program.owner),
        muxed(&program.owner),
        muxed(&fixture.account()),
        muxed(&deauthorized),
    ];

    for (index, recipient) in refused.iter().enumerate() {
        assert_eq!(
            program.refusal(&[fixture.item_to(recipient, 100)]),
            PoolError::RefusedPayee,
            "payee {index}"
        );
    }
    assert_eq!(
        locked.refusal(&[locked.fixture.item(&locked.owner, 100)]),
        PoolError::RefusedPayee
    );
    assert_eq!(program.allocated(), 0);
    let with_trustline = fixture.account();
    trustline(&fixture.env, &with_trustline, &fixture.usdc, true);
    program.award(&[
        fixture.item(&fixture.account(), 100),
        fixture.item(&deauthorized, 100),
        fixture.item_to(&muxed(&with_trustline), 100),
    ]);
    fixture.assert_books();
}

#[test]
fn a_goal_pool_awards_only_once_its_goal_is_met() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pid = fixture.create(&owner, &fixture.goal_terms(5_000));
    fixture.fund(&pid, &fixture.holder(4_000), 4_000);
    let milestone = fixture.item(&owner, 2_000);
    let award = |item: &AwardItem| {
        contract_error(
            fixture
                .client
                .try_award(&owner, &pid, &fixture.batch([item.clone()])),
        )
    };

    assert_eq!(award(&milestone), PoolError::GoalNotMet);
    fixture.set_time(GOAL_BY - 1);
    fixture.fund(&pid, &fixture.holder(1_000), 1_000);
    assert_eq!(
        award(&AwardItem {
            pay_now: true,
            ..milestone.clone()
        }),
        PoolError::InvalidArgument
    );

    fixture.award(&owner, &pid, [milestone.clone()]);

    assert_eq!(
        fixture
            .client
            .get_award(&pid, &milestone.award)
            .unwrap()
            .recipient,
        plain(&owner)
    );
    fixture.assert_books();
}

#[test]
fn due_schedules_follow_the_rules() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let day = |days: u64| START + days * DAY;
    let refused = PoolError::InvalidArgument;
    let full: std::vec::Vec<(i128, u64)> = (1..=u64::from(MAX_DUE_ITEMS))
        .map(|days| (5, day(days)))
        .collect();
    let mut too_long = full.clone();
    too_long.push((5, day(30)));

    assert_eq!(
        program.refusal(&[program.scheduled_item(300, &[(100, day(10)), (100, day(20))])]),
        refused
    );
    assert_eq!(
        program.refusal(&[program.scheduled_item(300, &[(100, day(10)), (300, day(20))])]),
        refused
    );
    assert_eq!(
        program.refusal(&[program.scheduled_item(300, &[(100, day(10)), (200, day(10))])]),
        refused
    );
    assert_eq!(
        program.refusal(&[program.scheduled_item(300, &[(100, day(20)), (200, day(10))])]),
        refused
    );
    assert_eq!(
        program.refusal(&[program.scheduled_item(300, &[(0, day(5)), (300, day(10))])]),
        refused
    );
    assert_eq!(
        program.refusal(&[program.scheduled_item(300, &[(-100, day(5)), (400, day(10))])]),
        refused
    );
    assert_eq!(
        program.refusal(&[program.scheduled_item(105, &too_long)]),
        refused
    );
    assert_eq!(
        program.refusal(&[AwardItem {
            pay_now: true,
            ..program.scheduled_item(100, &[(100, day(10))])
        }]),
        refused
    );
    assert_eq!(program.allocated(), 0);

    let longest = program.scheduled_item(100, &full);
    let past_dates = program.scheduled_item(300, &[(100, START - DAY), (200, START)]);
    program.award(&[longest.clone(), past_dates.clone()]);

    assert_eq!(program.record(&longest).unwrap().due.len(), MAX_DUE_ITEMS);
    assert_eq!(program.record(&past_dates).unwrap().due, past_dates.due);
    fixture.assert_books();
}

#[test]
fn award_and_raise_are_blocked_by_the_pause_the_stop_and_the_long_stop() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let item = fixture.item(&fixture.holder(0), 100);
    let awarded = fixture.item(&fixture.holder(0), 100);
    program.award([awarded.clone()]);
    let blocked = |error: PoolError| {
        assert_eq!(program.refusal([item.clone()]), error);
        assert_eq!(program.raise_refusal(&program.owner, &awarded, 10), error);
    };

    fixture.client.pause_entries(&fixture.admin);
    blocked(PoolError::EntriesPaused);
    fixture.client.unpause(&fixture.admin);
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    blocked(PoolError::Stopped);
    fixture.client.lift_stop(&fixture.admin);
    let long_stop = fixture.client.get_pool(&program.pid).unwrap().long_stop();
    fixture.set_time(long_stop - 1);
    program.award([item.clone()]);
    fixture.set_time(long_stop);
    assert_eq!(
        program.refusal(&[fixture.item(&fixture.holder(0), 100)]),
        PoolError::TooLate
    );
    assert_eq!(
        program.raise_refusal(&program.owner, &awarded, 10),
        PoolError::TooLate
    );
    fixture.assert_books();
}

#[test]
fn while_a_settlement_is_pending_awards_must_be_paid_at_once() {
    let program = Program::new(|terms| terms.locked = true);
    let fixture = &program.fixture;
    let awarded = fixture.item(&fixture.holder(0), 100);
    program.award([awarded.clone()]);
    fixture.client.request_settlement(&program.pid);
    let actions = fixture.actions([SettlementAction::Cancel]);
    fixture.propose_settlement(&program.pid, &Ground::OwnerRequest, &actions);
    let paid = fixture.paid_item(&fixture.holder(0), 100);
    let unpaid = fixture.item(&fixture.holder(0), 100);

    assert_eq!(
        program.refusal(&[paid.clone(), unpaid]),
        PoolError::SettlementPending
    );
    assert_eq!(
        program.raise_refusal(&program.owner, &awarded, 10),
        PoolError::SettlementPending
    );
    assert_eq!(
        contract_error(fixture.client.try_schedule(
            &program.owner,
            &program.pid,
            &awarded.award,
            &fixture.hash(),
            &10,
            &(START + DAY)
        )),
        PoolError::SettlementPending
    );
    program.award(&[paid]);
    fixture.client.release(
        &program.owner,
        &program.pid,
        &awarded.award,
        &fixture.hash(),
        &100,
        &0,
    );
    fixture.assert_books();
}

#[test]
fn awards_need_an_open_pool() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let awarded = fixture.paid_item(&fixture.holder(0), 100);
    program.award([awarded.clone()]);
    fixture.client.cancel(&program.pid);
    fixture.assert_books();

    assert_eq!(
        program.refusal(&[fixture.item(&fixture.holder(0), 100)]),
        PoolError::WrongState
    );
    assert_eq!(
        program.raise_refusal(&program.owner, &awarded, 10),
        PoolError::WrongState
    );
    assert_eq!(program.reduce_refusal(&awarded, 10), PoolError::WrongState);
    assert_eq!(program.expire_refusal(&awarded), PoolError::WrongState);
}

#[test]
fn the_owner_raises_an_award_and_its_last_due_item() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let day = |days: u64| START + days * DAY;
    let item = program.scheduled_item(300, &[(100, day(10)), (200, day(20))]);
    let unscheduled = fixture.item(&fixture.holder(0), 100);
    program.award(&[item.clone(), unscheduled.clone()]);

    fixture
        .client
        .raise(&program.owner, &program.pid, &item.award, &50);

    fixture.assert_signed_only_by(
        &program.owner,
        "raise",
        (
            program.owner.clone(),
            program.pid.clone(),
            item.award.clone(),
            50i128,
        ),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Raised {
            pid: program.pid.clone(),
            award: item.award.clone(),
            amount: 50,
        })]
    );
    let raised = program.record(&item).unwrap();
    assert_eq!(raised.amount, 350);
    assert_eq!(raised.due, program.due(&[(100, day(10)), (250, day(20))]));
    fixture
        .client
        .raise(&program.owner, &program.pid, &unscheduled.award, &550);
    assert!(program.record(&unscheduled).unwrap().due.is_empty());
    assert_eq!(program.allocated(), 1_000);
    fixture.assert_books();
}

#[test]
fn raise_refusals() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let exchange = fixture.holder(0);
    let item = fixture.item_to(&muxed(&exchange), 300);
    program.award([item.clone()]);
    let owner = &program.owner;
    let unknown = fixture.item(&exchange, 300);

    assert_eq!(
        program.raise_refusal(owner, &unknown, 10),
        PoolError::NotFound
    );
    assert_eq!(
        program.raise_refusal(owner, &item, 0),
        PoolError::InvalidAmount
    );
    assert_eq!(
        program.raise_refusal(owner, &item, 701),
        PoolError::InsufficientFunds
    );
    assert_eq!(
        program.raise_refusal(&fixture.account(), &item, 10),
        PoolError::Unauthorized
    );
    let signed_by_stranger = fixture.signed_by_stranger(
        "raise",
        (
            owner.clone(),
            program.pid.clone(),
            item.award.clone(),
            10i128,
        ),
        || {
            fixture
                .client
                .try_raise(owner, &program.pid, &item.award, &10)
        },
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));
    fixture.deauthorize(&exchange);
    assert_eq!(
        program.raise_refusal(owner, &item, 10),
        PoolError::RefusedPayee
    );
    fixture.reauthorize(&exchange);
    fixture.client.raise(owner, &program.pid, &item.award, &700);
    assert_eq!(program.allocated(), 1_000);
    fixture.assert_books();
}

#[test]
fn the_manager_raises_its_own_awards_within_the_allowance() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let item = fixture.item(&fixture.holder(0), 500);
    fixture.award(&program.manager, &program.pid, [item.clone()]);

    fixture
        .client
        .raise(&program.manager, &program.pid, &item.award, &100);

    fixture.assert_signed_only_by(
        &program.manager,
        "raise",
        (
            program.manager.clone(),
            program.pid.clone(),
            item.award.clone(),
            100i128,
        ),
    );
    assert_eq!(
        program.raise_refusal(&program.manager, &item, 1),
        PoolError::AllowanceExceeded
    );
    fixture
        .client
        .raise(&program.owner, &program.pid, &item.award, &1);
    let pool = fixture.client.get_pool(&program.pid).unwrap();
    assert_eq!((pool.manager_allocated, pool.allocated), (ALLOWANCE, 601));
    fixture.assert_books();
}

#[test]
fn the_owner_reduces_an_award_from_the_end_of_its_schedule() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let day = |days: u64| START + days * DAY;
    let item = program.scheduled_item(600, &[(100, day(10)), (200, day(20)), (300, day(30))]);
    program.award([item.clone()]);

    fixture.client.reduce(&program.pid, &item.award, &350);

    fixture.assert_signed_only_by(
        &program.owner,
        "reduce",
        (program.pid.clone(), item.award.clone(), 350i128),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Reduced {
            pid: program.pid.clone(),
            award: item.award.clone(),
            amount: 350,
        })]
    );
    let reduced = program.record(&item).unwrap();
    assert_eq!(reduced.amount, 250);
    assert_eq!(reduced.due, program.due(&[(100, day(10)), (150, day(20))]));
    assert_eq!(program.allocated(), 250);
    fixture.assert_books();

    fixture.client.reduce(&program.pid, &item.award, &250);
    assert_eq!(program.record(&item).unwrap().due, program.due(&[]));
    fixture
        .client
        .raise(&program.owner, &program.pid, &item.award, &40);
    assert_eq!(program.record(&item).unwrap().due, program.due(&[]));
    fixture.client.withdraw(&program.pid, &960);
    assert_eq!(fixture.balance(&fixture.pool), 40);
    fixture.assert_books();
}

#[test]
fn reduce_refusals() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let item = fixture.item(&fixture.holder(0), 300);
    program.award([item.clone()]);
    fixture.client.release(
        &program.owner,
        &program.pid,
        &item.award,
        &fixture.hash(),
        &100,
        &0,
    );
    let release = fixture.hash();
    fixture.client.schedule(
        &program.owner,
        &program.pid,
        &item.award,
        &release,
        &100,
        &(START + DAY),
    );
    fixture.track_release(&program.pid, &item.award, &release);
    fixture.assert_books();

    assert_eq!(program.reduce_refusal(&item, 0), PoolError::InvalidAmount);
    assert_eq!(
        program.reduce_refusal(&item, 101),
        PoolError::InsufficientFunds
    );
    assert_eq!(
        program.reduce_refusal(&fixture.item(&fixture.holder(0), 1), 1),
        PoolError::NotFound
    );
    let signed_by_stranger = fixture.signed_by_stranger(
        "reduce",
        (program.pid.clone(), item.award.clone(), 100i128),
        || fixture.client.try_reduce(&program.pid, &item.award, &100),
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));
    fixture.client.reduce(&program.pid, &item.award, &100);
    assert_eq!(program.record(&item).unwrap().amount, 200);
    fixture.assert_books();
}

#[test]
fn reduce_and_expire_are_open_during_the_pause_and_blocked_by_the_stop() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let item = AwardItem {
        expires_at: Some(START + DAY),
        ..fixture.item(&fixture.holder(0), 300)
    };
    program.award([item.clone()]);
    fixture.set_time(START + DAY);

    fixture
        .client
        .stop(&fixture.admin, &(fixture.now() + STOP_MAX));
    assert_eq!(program.reduce_refusal(&item, 100), PoolError::Stopped);
    assert_eq!(program.expire_refusal(&item), PoolError::Stopped);
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.pause_entries(&fixture.admin);
    fixture.client.reduce(&program.pid, &item.award, &100);
    fixture.client.expire(&program.pid, &item.award);

    assert_eq!(program.allocated(), 0);
    fixture.assert_books();
}

#[test]
fn anyone_expires_an_award_from_its_expires_at() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let day = |days: u64| START + days * DAY;
    let item = AwardItem {
        expires_at: Some(day(40)),
        ..program.scheduled_item(300, &[(100, day(10)), (200, day(20))])
    };
    program.award([item.clone()]);
    fixture.client.release(
        &program.owner,
        &program.pid,
        &item.award,
        &fixture.hash(),
        &120,
        &0,
    );
    fixture.set_time(day(40) - 1);
    assert_eq!(program.expire_refusal(&item), PoolError::TooEarly);
    fixture.set_time(day(40));

    fixture.env.set_auths(&[]);
    fixture.client.expire(&program.pid, &item.award);
    fixture.env.mock_all_auths();

    assert_eq!(fixture.env.auths(), []);
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Expired {
            pid: program.pid.clone(),
            award: item.award.clone(),
            returned: 180,
        })]
    );
    let expired = program.record(&item).unwrap();
    assert_eq!((expired.amount, expired.released), (120, 120));
    assert_eq!(expired.due, program.due(&[(100, day(10)), (20, day(20))]));
    assert_eq!(program.allocated(), 120);
    assert_eq!(program.expire_refusal(&item), PoolError::WrongState);
    fixture.assert_books();
}

#[test]
fn any_award_expires_from_the_long_stop() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let item = fixture.item(&fixture.holder(0), 300);
    program.award([item.clone()]);
    let release = fixture.hash();
    fixture.client.schedule(
        &program.owner,
        &program.pid,
        &item.award,
        &release,
        &100,
        &(START + DAY),
    );
    fixture.track_release(&program.pid, &item.award, &release);
    let long_stop = fixture.client.get_pool(&program.pid).unwrap().long_stop();
    fixture.set_time(long_stop - 1);
    assert_eq!(program.expire_refusal(&item), PoolError::TooEarly);
    fixture.set_time(long_stop);

    fixture.client.expire(&program.pid, &item.award);

    let expired = program.record(&item).unwrap();
    assert_eq!((expired.amount, expired.scheduled), (100, 100));
    assert_eq!(program.allocated(), 100);
    assert_eq!(
        program.expire_refusal(&fixture.item(&fixture.holder(0), 1)),
        PoolError::NotFound
    );
    fixture.assert_books();
}
