// SPDX-License-Identifier: MIT
use soroban_sdk::{vec, Address, BytesN};

use crate::errors::PoolError;
use crate::events;
use crate::limits::{DAY, STOP_MAX};
use crate::testutils::fixtures::{contract_error, Fixture, GOAL_BY, START};
use crate::types::{Contribution, FeeMode, PoolTerms, RefundItem};

const EXTENDED_GOAL_BY: u64 = GOAL_BY + 30 * DAY;

struct Crowdfund {
    fixture: Fixture,
    owner: Address,
    pid: BytesN<32>,
    backer: Address,
    contribution: BytesN<32>,
}

impl Crowdfund {
    fn new() -> Crowdfund {
        let fixture = Fixture::unpaused();
        fixture.accept_fees();
        let owner = fixture.holder(1_025);
        let terms = PoolTerms {
            fee_mode: FeeMode::OnTop,
            ..fixture.goal_terms(5_000)
        };
        let pid = fixture.create(&owner, &terms);
        let backer = fixture.holder(3_075);
        let contribution = fixture.fund(&pid, &backer, 3_000);
        Crowdfund {
            fixture,
            owner,
            pid,
            backer,
            contribution,
        }
    }

    fn extended() -> Crowdfund {
        let crowdfund = Crowdfund::new();
        let fixture = &crowdfund.fixture;
        fixture
            .client
            .extend_goal_by(&fixture.resolver, &crowdfund.pid, &EXTENDED_GOAL_BY);
        crowdfund
    }

    fn leave(&self, from: &Address, contribution: &BytesN<32>) -> PoolError {
        contract_error(
            self.fixture
                .client
                .try_withdraw_contribution(&self.pid, from, contribution),
        )
    }

    fn backer_leaves(&self) {
        self.fixture
            .client
            .withdraw_contribution(&self.pid, &self.backer, &self.contribution);
    }
}

fn funded_by_owner(terms: impl FnOnce(&mut PoolTerms)) -> (Fixture, Address, BytesN<32>) {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let owner = fixture.holder(1_025);
    let mut pool_terms = fixture.terms();
    terms(&mut pool_terms);
    let pid = fixture.create(&owner, &pool_terms);
    fixture.fund(&pid, &owner, 1_000);
    (fixture, owner, pid)
}

fn withdraw_refusal(fixture: &Fixture, pid: &BytesN<32>, amount: i128) -> PoolError {
    contract_error(fixture.client.try_withdraw(pid, &amount))
}

#[test]
fn the_owner_withdraws_unallocated_money() {
    let (fixture, owner, pid) = funded_by_owner(|_| {});

    fixture.client.withdraw(&pid, &400);

    fixture.assert_signed_only_by(&owner, "withdraw", (pid.clone(), 400i128));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Withdrawn {
            pid: pid.clone(),
            amount: 400,
        })]
    );
    assert_eq!(fixture.balance(&owner), 400);
    assert_eq!(fixture.balance(&fixture.pool), 600);
    assert_eq!(fixture.client.get_pool(&pid).unwrap().withdrawn, 400);
    fixture.assert_books();

    assert_eq!(
        withdraw_refusal(&fixture, &pid, 601),
        PoolError::InsufficientFunds
    );
    fixture.client.withdraw(&pid, &600);
    assert_eq!(fixture.balance(&owner), 1_000);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn withdraw_needs_an_unlocked_pool() {
    let (locked, owner, pid) = funded_by_owner(|terms| terms.locked = true);
    let (backed, backed_owner, backed_pid) = funded_by_owner(|terms| terms.locked = true);
    backed.fund(&backed_pid, &backed.holder(102), 100);

    assert_eq!(withdraw_refusal(&locked, &pid, 1), PoolError::WrongState);
    assert_eq!(
        withdraw_refusal(&backed, &backed_pid, 1),
        PoolError::WrongState
    );
    assert_eq!(locked.balance(&owner), 0);
    assert_eq!(backed.balance(&backed_owner), 0);
    locked.assert_books();
    backed.assert_books();
}

fn refund(fixture: &Fixture, pid: &BytesN<32>, from: &Address, contribution: &BytesN<32>) {
    let item = RefundItem {
        from: from.clone(),
        contribution: contribution.clone(),
    };
    fixture.client.refund(pid, &vec![&fixture.env, item]);
}

#[test]
fn the_owner_withdraws_only_what_backers_do_not_need() {
    let (fixture, owner, pid) = funded_by_owner(|_| {});
    let backer = fixture.holder(102);
    let contribution = fixture.fund(&pid, &backer, 100);
    let item = fixture.item(&fixture.holder(0), 200);
    fixture.award(&owner, &pid, [item.clone()]);
    let pool = fixture.client.get_pool(&pid).unwrap();
    assert_eq!(pool.unallocated(), Ok(900));
    assert_eq!(pool.withdrawable(), Ok(800));

    assert_eq!(
        withdraw_refusal(&fixture, &pid, 801),
        PoolError::InsufficientFunds
    );
    fixture.client.withdraw(&pid, &800);

    let pool = fixture.client.get_pool(&pid).unwrap();
    assert_eq!(pool.unallocated(), Ok(pool.backer_funded));
    assert_eq!(pool.withdrawable(), Ok(0));
    assert_eq!(fixture.balance(&owner), 800);
    assert_eq!(
        withdraw_refusal(&fixture, &pid, 1),
        PoolError::InsufficientFunds
    );
    fixture.assert_books();

    fixture
        .client
        .release(&owner, &pid, &item.award, &fixture.hash(), &200, &0);
    fixture.client.cancel(&pid);
    let pool = fixture.client.get_pool(&pid).unwrap();
    assert_eq!((pool.refundable, pool.residual_held), (100, 0));
    refund(&fixture, &pid, &backer, &contribution);
    assert_eq!(fixture.balance(&backer), 100);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn a_stroop_from_a_stranger_leaves_the_rest_withdrawable() {
    let (fixture, owner, pid) = funded_by_owner(|_| {});
    let stranger = fixture.holder(1);
    let contribution = fixture.fund(&pid, &stranger, 1);

    assert_eq!(
        withdraw_refusal(&fixture, &pid, 1_001),
        PoolError::InsufficientFunds
    );
    fixture.client.withdraw(&pid, &1_000);

    assert_eq!(fixture.balance(&owner), 1_000);
    assert_eq!(fixture.balance(&fixture.pool), 1);
    fixture.client.cancel(&pid);
    refund(&fixture, &pid, &stranger, &contribution);
    assert_eq!(fixture.balance(&stranger), 1);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn awards_count_against_the_owners_money_first() {
    let (fixture, owner, pid) = funded_by_owner(|_| {});
    fixture.fund(&pid, &fixture.holder(512), 500);
    let item = fixture.item(&fixture.holder(0), 1_200);
    fixture.award(&owner, &pid, [item.clone()]);

    let pool = fixture.client.get_pool(&pid).unwrap();
    assert_eq!(pool.unallocated(), Ok(300));
    assert_eq!(pool.withdrawable(), Ok(0));
    assert_eq!(
        withdraw_refusal(&fixture, &pid, 1),
        PoolError::InsufficientFunds
    );

    fixture.client.reduce(&pid, &item.award, &300);
    assert_eq!(
        withdraw_refusal(&fixture, &pid, 101),
        PoolError::InsufficientFunds
    );
    fixture.client.withdraw(&pid, &100);
    assert_eq!(fixture.balance(&owner), 100);
    fixture.assert_books();
}

#[test]
fn fees_and_held_payouts_are_never_withdrawable() {
    let (fixture, owner, pid) = funded_by_owner(|terms| terms.fee_mode = FeeMode::FromRelease);
    let backer = fixture.holder(100);
    fixture.fund(&pid, &backer, 100);
    let item = fixture.paid_item(&fixture.account(), 400);
    fixture.award(&owner, &pid, [item.clone()]);
    let held = fixture.client.get_award(&pid, &item.award).unwrap().held;
    assert_eq!(held, 390);
    assert_eq!(fixture.balance(&fixture.fee_account), 10);

    assert_eq!(
        withdraw_refusal(&fixture, &pid, 601),
        PoolError::InsufficientFunds
    );
    fixture.client.withdraw(&pid, &600);

    assert_eq!(fixture.balance(&fixture.pool), held + 100);
    assert_eq!(fixture.balance(&owner), 625);
    fixture.assert_books();
}

#[test]
fn a_goal_pool_owner_withdraws_its_own_money_and_backers_stay_whole() {
    let crowdfund = Crowdfund::extended();
    let fixture = &crowdfund.fixture;
    let (pid, owner) = (&crowdfund.pid, &crowdfund.owner);
    fixture.fund(pid, owner, 1_000);
    assert_eq!(fixture.balance(owner), 0);

    assert_eq!(
        withdraw_refusal(fixture, pid, 1_001),
        PoolError::InsufficientFunds
    );
    fixture.client.withdraw(pid, &400);
    crowdfund.backer_leaves();
    let late = fixture.holder(2_050);
    let late_contribution = fixture.fund(pid, &late, 2_000);
    fixture.client.withdraw(pid, &600);
    assert_eq!(fixture.balance(owner), 1_000);
    assert_eq!(
        withdraw_refusal(fixture, pid, 1),
        PoolError::InsufficientFunds
    );

    fixture.set_time(EXTENDED_GOAL_BY);
    fixture.client.cancel(pid);
    refund(fixture, pid, &late, &late_contribution);
    assert_eq!(fixture.balance(&late), 2_000);
    assert_eq!(fixture.balance(&crowdfund.backer), 3_000);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn withdraw_refusals() {
    let (fixture, _, pid) = funded_by_owner(|_| {});

    assert_eq!(
        withdraw_refusal(&fixture, &pid, 0),
        PoolError::InvalidAmount
    );
    assert_eq!(
        withdraw_refusal(&fixture, &pid, -1),
        PoolError::InvalidAmount
    );
    assert_eq!(
        withdraw_refusal(&fixture, &fixture.hash(), 100),
        PoolError::NotFound
    );
}

#[test]
fn withdraw_needs_the_owner_signature() {
    let (fixture, owner, pid) = funded_by_owner(|_| {});

    let signed_by_stranger = fixture.signed_by_stranger("withdraw", (pid.clone(), 100i128), || {
        fixture.client.try_withdraw(&pid, &100)
    });

    assert!(matches!(signed_by_stranger, Err(Err(_))));
    assert_eq!(fixture.balance(&owner), 0);
    assert_eq!(fixture.client.get_pool(&pid).unwrap().withdrawn, 0);
}

#[test]
fn a_withdrawal_the_owner_cannot_receive_changes_nothing() {
    let (fixture, owner, pid) = funded_by_owner(|_| {});
    fixture.deauthorize(&owner);

    assert_eq!(
        withdraw_refusal(&fixture, &pid, 100),
        PoolError::TransferFailed
    );
    assert_eq!(fixture.client.get_pool(&pid).unwrap().withdrawn, 0);
    fixture.assert_books();

    fixture.reauthorize(&owner);
    fixture.client.withdraw(&pid, &100);
    assert_eq!(fixture.balance(&owner), 100);
    fixture.assert_books();
}

#[test]
fn withdraw_is_blocked_only_by_the_stop() {
    let (fixture, owner, pid) = funded_by_owner(|_| {});
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));

    assert_eq!(withdraw_refusal(&fixture, &pid, 100), PoolError::Stopped);
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.pause_entries(&fixture.admin);
    fixture.client.withdraw(&pid, &100);

    assert_eq!(fixture.balance(&owner), 100);
    fixture.assert_books();
}

#[test]
fn a_backer_takes_its_contribution_back_after_an_extension() {
    let crowdfund = Crowdfund::extended();
    let fixture = &crowdfund.fixture;
    let (pid, backer, contribution) = (&crowdfund.pid, &crowdfund.backer, &crowdfund.contribution);
    fixture.assert_books();

    crowdfund.backer_leaves();

    fixture.assert_signed_only_by(
        backer,
        "withdraw_contribution",
        (pid.clone(), backer.clone(), contribution.clone()),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::ContributionWithdrawn {
            pid: pid.clone(),
            from: backer.clone(),
            contribution: contribution.clone(),
            amount: 3_000,
        })]
    );
    assert_eq!(fixture.balance(backer), 3_000);
    assert_eq!(fixture.balance(&fixture.fee_account), 75);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    assert_eq!(fixture.client.get_pool(pid).unwrap().backer_funded, 0);
    assert_eq!(
        fixture.client.get_contribution(pid, backer, contribution),
        Some(Contribution {
            amount: 3_000,
            refunded: Some(3_000),
        })
    );
    fixture.assert_books();
    assert_eq!(crowdfund.leave(backer, contribution), PoolError::WrongState);
}

#[test]
fn new_backers_can_still_meet_the_goal_after_one_leaves() {
    let crowdfund = Crowdfund::extended();
    let fixture = &crowdfund.fixture;
    crowdfund.backer_leaves();
    let late = fixture.holder(5_125);
    fixture.set_time(EXTENDED_GOAL_BY - 1);

    let late_contribution = fixture.fund(&crowdfund.pid, &late, 5_000);

    let pool = fixture.client.get_pool(&crowdfund.pid).unwrap();
    assert_eq!(pool.backer_funded, 5_000);
    assert!(pool.goal_met());
    assert_eq!(
        crowdfund.leave(&late, &late_contribution),
        PoolError::WrongState
    );
    fixture.assert_books();
}

#[test]
fn a_contribution_stays_until_the_goal_is_extended() {
    let crowdfund = Crowdfund::new();
    let (backer, contribution) = (&crowdfund.backer, &crowdfund.contribution);
    let fixture = &crowdfund.fixture;
    let plain = fixture.create(&crowdfund.owner, &fixture.terms());
    let plain_contribution = fixture.fund(&plain, &fixture.holder(102), 100);

    assert_eq!(crowdfund.leave(backer, contribution), PoolError::WrongState);
    assert_eq!(
        contract_error(fixture.client.try_withdraw_contribution(
            &plain,
            backer,
            &plain_contribution
        )),
        PoolError::WrongState
    );
}

#[test]
fn an_extension_lets_backers_leave_only_before_the_new_goal_by() {
    let crowdfund = Crowdfund::extended();
    crowdfund.fixture.set_time(EXTENDED_GOAL_BY);

    assert_eq!(
        crowdfund.leave(&crowdfund.backer, &crowdfund.contribution),
        PoolError::TooLate
    );
}

#[test]
fn only_backers_take_back_their_own_open_contributions() {
    let crowdfund = Crowdfund::extended();
    let fixture = &crowdfund.fixture;
    let (pid, backer, contribution) = (&crowdfund.pid, &crowdfund.backer, &crowdfund.contribution);
    let owner_contribution = fixture.fund(pid, &crowdfund.owner, 1_000);

    assert_eq!(
        crowdfund.leave(&crowdfund.owner, &owner_contribution),
        PoolError::Unauthorized
    );
    assert_eq!(
        crowdfund.leave(backer, &fixture.hash()),
        PoolError::NotFound
    );
    let signed_by_stranger = fixture.signed_by_stranger(
        "withdraw_contribution",
        (pid.clone(), backer.clone(), contribution.clone()),
        || {
            fixture
                .client
                .try_withdraw_contribution(pid, backer, contribution)
        },
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));
    assert_eq!(fixture.client.get_pool(pid).unwrap().backer_funded, 3_000);
    fixture.assert_books();
}

#[test]
fn a_backer_that_cannot_receive_retries_later() {
    let crowdfund = Crowdfund::extended();
    let fixture = &crowdfund.fixture;
    fixture.deauthorize(&crowdfund.backer);

    assert_eq!(
        crowdfund.leave(&crowdfund.backer, &crowdfund.contribution),
        PoolError::TransferFailed
    );
    assert_eq!(
        fixture
            .client
            .get_pool(&crowdfund.pid)
            .unwrap()
            .backer_funded,
        3_000
    );
    fixture.assert_books();

    fixture.reauthorize(&crowdfund.backer);
    crowdfund.backer_leaves();
    assert_eq!(fixture.balance(&crowdfund.backer), 3_000);
    fixture.assert_books();
}

#[test]
fn withdraw_contribution_is_blocked_only_by_the_stop() {
    let crowdfund = Crowdfund::extended();
    let fixture = &crowdfund.fixture;
    fixture
        .client
        .stop(&fixture.admin, &(fixture.now() + STOP_MAX));

    assert_eq!(
        crowdfund.leave(&crowdfund.backer, &crowdfund.contribution),
        PoolError::Stopped
    );
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.pause_entries(&fixture.admin);
    crowdfund.backer_leaves();

    assert_eq!(fixture.balance(&crowdfund.backer), 3_000);
    fixture.assert_books();
}
