// SPDX-License-Identifier: MIT
use soroban_sdk::token::TokenClient;
use soroban_sdk::xdr::TrustLineFlags;
use soroban_sdk::{vec, Address, BytesN, Vec};

use crate::errors::PoolError;
use crate::events;
use crate::limits::{DAY, MAX_BATCH, MIN_TIMELOCK, STOP_MAX};
use crate::testutils::fixtures::{contract_error, edit_trustline, Fixture, GOAL_BY, START};
use crate::types::{CancelReason, Contribution, PoolStatus, PoolTerms, RefundItem};

struct Backing {
    fixture: Fixture,
    owner: Address,
    pid: BytesN<32>,
    backers: std::vec::Vec<(Address, BytesN<32>)>,
}

impl Backing {
    fn new(
        terms: impl FnOnce(&Fixture) -> PoolTerms,
        owner_funds: i128,
        backs: &[i128],
    ) -> Backing {
        let fixture = Fixture::unpaused();
        fixture.accept_fees();
        let owner = fixture.holder(owner_funds * 2);
        let pid = fixture.create(&owner, &terms(&fixture));
        if owner_funds > 0 {
            fixture.fund(&pid, &owner, owner_funds);
        }
        let backers = backs
            .iter()
            .map(|amount| {
                let backer = fixture.holder(amount * 2);
                let contribution = fixture.fund(&pid, &backer, *amount);
                (backer, contribution)
            })
            .collect();
        Backing {
            fixture,
            owner,
            pid,
            backers,
        }
    }

    fn unlocked(owner_funds: i128, backs: &[i128]) -> Backing {
        Backing::new(Fixture::terms, owner_funds, backs)
    }

    fn items(&self) -> Vec<RefundItem> {
        let mut items = Vec::new(&self.fixture.env);
        for (from, contribution) in &self.backers {
            items.push_back(RefundItem {
                from: from.clone(),
                contribution: contribution.clone(),
            });
        }
        items
    }

    fn balances(&self) -> std::vec::Vec<i128> {
        self.backers
            .iter()
            .map(|(backer, _)| self.fixture.balance(backer))
            .collect()
    }

    fn record(&self, index: usize) -> Option<Contribution> {
        let (backer, contribution) = &self.backers[index];
        self.fixture
            .client
            .get_contribution(&self.pid, backer, contribution)
    }

    fn cancel_refusal(&self) -> PoolError {
        contract_error(self.fixture.client.try_cancel(&self.pid))
    }

    fn cancel_unsigned(&self) {
        self.fixture.env.set_auths(&[]);
        self.fixture.client.cancel(&self.pid);
        self.fixture.env.mock_all_auths();
    }
}

fn refund_item(from: &Address, contribution: &BytesN<32>) -> RefundItem {
    RefundItem {
        from: from.clone(),
        contribution: contribution.clone(),
    }
}

#[test]
fn the_owner_cancels_and_backers_are_covered_before_the_residual() {
    let backing = Backing::unlocked(1_000, &[300, 200]);
    let fixture = &backing.fixture;
    let owner_before = fixture.balance(&backing.owner);

    fixture.client.cancel(&backing.pid);

    fixture.assert_signed_only_by(&backing.owner, "cancel", (backing.pid.clone(),));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Cancelled {
            pid: backing.pid.clone(),
            reason: CancelReason::Owner,
            refundable: 500,
            residual: 1_000,
            residual_paid: 1_000,
        })]
    );
    let pool = fixture.client.get_pool(&backing.pid).unwrap();
    assert_eq!(pool.status, PoolStatus::Cancelled);
    assert_eq!((pool.refundable, pool.residual_held), (500, 0));
    assert_eq!(fixture.balance(&backing.owner) - owner_before, 1_000);
    assert_eq!(fixture.balance(&fixture.pool), 500);
    fixture.assert_books();

    fixture.env.set_auths(&[]);
    fixture.client.refund(&backing.pid, &backing.items());
    fixture.env.mock_all_auths();

    let refunds = fixture.emitted();
    assert_eq!(
        refunds,
        [
            fixture.event(events::Refunded {
                pid: backing.pid.clone(),
                from: backing.backers[0].0.clone(),
                contribution: backing.backers[0].1.clone(),
                paid: 300,
            }),
            fixture.event(events::Refunded {
                pid: backing.pid.clone(),
                from: backing.backers[1].0.clone(),
                contribution: backing.backers[1].1.clone(),
                paid: 200,
            }),
        ]
    );
    assert_eq!(backing.balances(), [300 + 293, 200 + 195]);
    assert_eq!(
        backing.record(0),
        Some(Contribution {
            amount: 300,
            refunded: Some(300),
        })
    );
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn a_locked_pool_is_not_the_owners_to_cancel() {
    let backing = Backing::new(
        |fixture| PoolTerms {
            locked: true,
            ..fixture.terms()
        },
        1_000,
        &[],
    );

    assert_eq!(backing.cancel_refusal(), PoolError::Unauthorized);
    assert_eq!(
        backing
            .fixture
            .client
            .get_pool(&backing.pid)
            .unwrap()
            .status,
        PoolStatus::Open
    );
}

#[test]
fn an_owner_cancel_needs_the_owner_signature() {
    let backing = Backing::unlocked(1_000, &[500]);
    let fixture = &backing.fixture;
    let pid = &backing.pid;

    let signed_by_stranger =
        fixture.signed_by_stranger("cancel", (pid.clone(),), || fixture.client.try_cancel(pid));
    fixture.env.set_auths(&[]);
    let unsigned = fixture.client.try_cancel(pid);
    fixture.env.mock_all_auths();

    assert!(matches!(signed_by_stranger, Err(Err(_))));
    assert!(matches!(unsigned, Err(Err(_))));
    assert_eq!(
        fixture.client.get_pool(pid).unwrap().status,
        PoolStatus::Open
    );
    fixture.assert_books();
}

#[test]
fn anyone_cancels_a_missed_goal_and_backers_get_everything_back() {
    let backing = Backing::new(|fixture| fixture.goal_terms(5_000), 0, &[1_000, 1_200, 800]);
    let fixture = &backing.fixture;
    fixture.set_time(GOAL_BY - 1);
    fixture.env.set_auths(&[]);
    assert!(fixture.client.try_cancel(&backing.pid).is_err());
    fixture.env.mock_all_auths();
    fixture.set_time(GOAL_BY);

    backing.cancel_unsigned();

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Cancelled {
            pid: backing.pid.clone(),
            reason: CancelReason::GoalMissed,
            refundable: 3_000,
            residual: 0,
            residual_paid: 0,
        })]
    );
    fixture.assert_books();
    fixture.client.refund(&backing.pid, &backing.items());
    assert_eq!(backing.balances(), [2_000, 2_400, 1_600]);
    assert_eq!(fixture.balance(&fixture.fee_account), 0);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn anyone_cancels_from_the_long_stop() {
    let backing = Backing::new(
        |fixture| PoolTerms {
            locked: true,
            ..fixture.terms()
        },
        1_000,
        &[500],
    );
    let fixture = &backing.fixture;
    let long_stop = fixture.client.get_pool(&backing.pid).unwrap().long_stop();
    let owner_before = fixture.balance(&backing.owner);
    fixture.set_time(long_stop - 1);
    assert_eq!(backing.cancel_refusal(), PoolError::Unauthorized);
    fixture.set_time(long_stop);

    backing.cancel_unsigned();

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Cancelled {
            pid: backing.pid.clone(),
            reason: CancelReason::LongStop,
            refundable: 500,
            residual: 1_000,
            residual_paid: 1_000,
        })]
    );
    assert_eq!(fixture.balance(&backing.owner) - owner_before, 1_000);
    fixture.assert_books();
    fixture.client.refund(&backing.pid, &backing.items());
    assert_eq!(backing.balances(), [500 + 488]);
    fixture.assert_books();
}

#[test]
fn a_missed_goal_is_the_reason_even_past_the_long_stop() {
    let backing = Backing::new(|fixture| fixture.goal_terms(5_000), 0, &[100]);
    let fixture = &backing.fixture;
    let long_stop = fixture.client.get_pool(&backing.pid).unwrap().long_stop();
    fixture.set_time(long_stop);

    backing.cancel_unsigned();

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Cancelled {
            pid: backing.pid.clone(),
            reason: CancelReason::GoalMissed,
            refundable: 100,
            residual: 0,
            residual_paid: 0,
        })]
    );
}

#[test]
fn cancel_waits_until_every_award_is_paid() {
    let backing = Backing::unlocked(1_000, &[]);
    let fixture = &backing.fixture;
    let pid = &backing.pid;
    let item = fixture.item(&fixture.holder(0), 100);
    fixture.award(&backing.owner, pid, [item.clone()]);

    assert_eq!(backing.cancel_refusal(), PoolError::WrongState);
    assert_eq!(
        fixture.client.get_pool(pid).unwrap().status,
        PoolStatus::Open
    );
    fixture
        .client
        .release(&backing.owner, pid, &item.award, &fixture.hash(), &100, &0);
    fixture.client.cancel(pid);
    assert_eq!(
        fixture.client.get_pool(pid).unwrap().status,
        PoolStatus::Cancelled
    );
    fixture.assert_books();
}

#[test]
fn a_cancelled_pool_takes_no_more_calls_for_open_pools() {
    let backing = Backing::unlocked(1_000, &[]);
    let fixture = &backing.fixture;
    let pid = &backing.pid;
    fixture.client.cancel(pid);
    let backer = fixture.holder(1_000);

    assert_eq!(backing.cancel_refusal(), PoolError::WrongState);
    assert_eq!(
        contract_error(fixture.client.try_fund(pid, &fixture.hash(), &backer, &100)),
        PoolError::WrongState
    );
    assert_eq!(
        contract_error(fixture.client.try_withdraw(pid, &100)),
        PoolError::WrongState
    );
    assert_eq!(
        contract_error(fixture.client.try_extend_settle_by(
            &backing.owner,
            pid,
            &(fixture.now() + DAY)
        )),
        PoolError::WrongState
    );
    assert_eq!(
        contract_error(fixture.client.try_cancel(&fixture.hash())),
        PoolError::NotFound
    );
}

#[test]
fn refunds_are_pro_rata_once_awards_were_paid() {
    let backing = Backing::new(
        |fixture| PoolTerms {
            locked: true,
            ..fixture.terms()
        },
        2_000,
        &[500, 500],
    );
    let fixture = &backing.fixture;
    fixture.pay_winner(&backing.pid, 2_500);
    fixture.assert_books();
    let long_stop = fixture.client.get_pool(&backing.pid).unwrap().long_stop();
    fixture.set_time(long_stop);
    backing.cancel_unsigned();

    let pool = fixture.client.get_pool(&backing.pid).unwrap();
    assert_eq!((pool.refundable, pool.residual_held), (500, 0));
    fixture.assert_books();
    fixture.client.refund(&backing.pid, &backing.items());

    assert_eq!(backing.balances(), [488 + 250, 488 + 250]);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn pro_rata_refunds_round_down_and_leave_the_rest_in_the_contract() {
    let backing = Backing::unlocked(0, &[100, 200, 300]);
    let fixture = &backing.fixture;
    fixture.pay_winner(&backing.pid, 250);
    fixture.client.cancel(&backing.pid);
    let before = backing.balances();

    fixture.client.refund(&backing.pid, &backing.items());

    let paid: std::vec::Vec<i128> = backing
        .balances()
        .iter()
        .zip(before)
        .map(|(after, before)| after - before)
        .collect();
    assert_eq!(paid, [58, 116, 175]);
    assert_eq!(fixture.balance(&fixture.pool), 1);
    fixture.assert_books();
}

#[test]
fn refunds_of_nothing_close_the_contributions() {
    let backing = Backing::unlocked(0, &[100]);
    let fixture = &backing.fixture;
    fixture.pay_winner(&backing.pid, 100);
    fixture.client.cancel(&backing.pid);

    fixture.client.refund(&backing.pid, &backing.items());

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Refunded {
            pid: backing.pid.clone(),
            from: backing.backers[0].0.clone(),
            contribution: backing.backers[0].1.clone(),
            paid: 0,
        })]
    );
    assert_eq!(backing.record(0).unwrap().refunded, Some(0));
    fixture.assert_books();
}

#[test]
fn refunds_skip_closed_owner_and_repeated_contributions() {
    let backing = Backing::unlocked(1_000, &[300]);
    let fixture = &backing.fixture;
    let (backer, contribution) = &backing.backers[0];
    let owner_contribution = fixture.fund(&backing.pid, &backing.owner, 500);
    fixture.client.cancel(&backing.pid);
    let items = vec![
        &fixture.env,
        refund_item(backer, contribution),
        refund_item(backer, contribution),
        refund_item(&backing.owner, &owner_contribution),
    ];

    fixture.client.refund(&backing.pid, &items);

    assert_eq!(fixture.emitted().events().len(), 1);
    assert_eq!(backing.balances(), [300 + 293]);
    assert_eq!(
        fixture
            .client
            .get_contribution(&backing.pid, &backing.owner, &owner_contribution)
            .unwrap()
            .refunded,
        None
    );
    fixture.client.refund(&backing.pid, &items);
    assert_eq!(fixture.emitted().events().len(), 0);
    assert_eq!(backing.balances(), [300 + 293]);
    fixture.assert_books();
}

#[test]
fn a_refund_batch_holds_one_to_max_batch_items() {
    let backing = Backing::unlocked(0, &[1; MAX_BATCH as usize]);
    let fixture = &backing.fixture;
    fixture.client.cancel(&backing.pid);
    let mut too_many = backing.items();
    too_many.push_back(too_many.get_unchecked(0));

    assert_eq!(
        contract_error(
            fixture
                .client
                .try_refund(&backing.pid, &Vec::new(&fixture.env))
        ),
        PoolError::BatchSize
    );
    assert_eq!(
        contract_error(fixture.client.try_refund(&backing.pid, &too_many)),
        PoolError::BatchSize
    );
    // The harness records auths on a shadow budget that a full batch, asked
    // about and paid, runs out of; the host still meters the call itself.
    fixture.env.cost_estimate().budget().reset_unlimited();
    fixture.client.refund(&backing.pid, &backing.items());
    assert_eq!(fixture.asked_and_tried(&fixture.usdc.address()), (18, 18));
    assert_eq!(fixture.emitted().events().len(), MAX_BATCH as usize);
    fixture.assert_books();
}

#[test]
fn refund_refusals() {
    let backing = Backing::unlocked(0, &[100]);
    let fixture = &backing.fixture;
    let unknown = vec![
        &fixture.env,
        refund_item(&backing.backers[0].0, &fixture.hash()),
    ];

    assert_eq!(
        contract_error(fixture.client.try_refund(&backing.pid, &backing.items())),
        PoolError::WrongState
    );
    fixture.client.cancel(&backing.pid);
    assert_eq!(
        contract_error(fixture.client.try_refund(&backing.pid, &unknown)),
        PoolError::NotFound
    );
    assert_eq!(
        contract_error(fixture.client.try_refund(&fixture.hash(), &backing.items())),
        PoolError::NotFound
    );
}

#[test]
fn a_refund_the_backer_cannot_receive_stays_open_for_a_retry() {
    let backing = Backing::unlocked(0, &[100, 200]);
    let fixture = &backing.fixture;
    let (blocked, _) = &backing.backers[0];
    fixture.client.cancel(&backing.pid);
    fixture.deauthorize(blocked);

    fixture.client.refund(&backing.pid, &backing.items());

    // Both backers are asked about; only the one the token accepts is tried.
    assert_eq!(fixture.asked_and_tried(&fixture.usdc.address()), (2, 1));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Refunded {
            pid: backing.pid.clone(),
            from: backing.backers[1].0.clone(),
            contribution: backing.backers[1].1.clone(),
            paid: 200,
        })]
    );
    assert_eq!(backing.record(0).unwrap().refunded, None);
    fixture.assert_books();

    fixture.reauthorize(blocked);
    fixture.client.refund(&backing.pid, &backing.items());
    assert_eq!(backing.record(0).unwrap().refunded, Some(100));
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn a_backer_at_its_limit_or_held_to_its_liabilities_is_refunded_later() {
    let backing = Backing::unlocked(0, &[100, 200]);
    let fixture = &backing.fixture;
    let (capped, restricted) = (&backing.backers[0].0, &backing.backers[1].0);
    fixture.client.cancel(&backing.pid);
    edit_trustline(&fixture.env, capped, &fixture.usdc, |line| line.limit = 150);
    edit_trustline(&fixture.env, restricted, &fixture.usdc, |line| {
        line.flags = TrustLineFlags::AuthorizedToMaintainLiabilitiesFlag as u32
    });

    fixture.client.refund(&backing.pid, &backing.items());

    assert_eq!(fixture.emitted(), []);
    assert_eq!(
        [0, 1].map(|index| backing.record(index).unwrap().refunded),
        [None, None]
    );
    fixture.assert_books();
    edit_trustline(&fixture.env, capped, &fixture.usdc, |line| {
        line.limit = i64::MAX
    });
    fixture.reauthorize(restricted);
    fixture.client.refund(&backing.pid, &backing.items());
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn a_contract_backer_the_issuer_deauthorized_is_refunded_later() {
    let fixture = Fixture::unpaused();
    let owner = fixture.holder(0);
    let pid = fixture.create(&owner, &fixture.terms());
    let backer = fixture.deployed_contract();
    fixture.mint(&backer, 200);
    let contribution = fixture.fund(&pid, &backer, 100);
    let items = vec![
        &fixture.env,
        RefundItem {
            from: backer.clone(),
            contribution: contribution.clone(),
        },
    ];
    fixture.client.cancel(&pid);
    fixture.deauthorize(&backer);

    fixture.client.refund(&pid, &items);

    assert_eq!(fixture.asked_and_tried(&fixture.usdc.address()), (1, 0));
    let refunded = || {
        fixture
            .client
            .get_contribution(&pid, &backer, &contribution)
            .unwrap()
            .refunded
    };
    assert_eq!(refunded(), None);
    fixture.reauthorize(&backer);
    fixture.client.refund(&pid, &items);
    assert_eq!(refunded(), Some(100));
    assert_eq!(fixture.balance(&backer), 200 - 2);
    fixture.assert_books();
}

#[test]
fn a_residual_the_owner_cannot_receive_is_held_until_claimed() {
    let backing = Backing::unlocked(1_000, &[400]);
    let fixture = &backing.fixture;
    fixture.deauthorize(&backing.owner);

    fixture.client.cancel(&backing.pid);

    assert_eq!(fixture.asked_and_tried(&fixture.usdc.address()), (1, 0));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Cancelled {
            pid: backing.pid.clone(),
            reason: CancelReason::Owner,
            refundable: 400,
            residual: 1_000,
            residual_paid: 0,
        })]
    );
    assert_eq!(
        fixture.client.get_pool(&backing.pid).unwrap().residual_held,
        1_000
    );
    fixture.assert_books();
    fixture.client.refund(&backing.pid, &backing.items());
    assert_eq!(backing.balances(), [400 + 390]);
    assert_eq!(
        contract_error(fixture.client.try_claim_residual(&backing.pid)),
        PoolError::TransferFailed
    );
    fixture.assert_books();

    fixture.reauthorize(&backing.owner);
    let owner_before = fixture.balance(&backing.owner);
    fixture.env.set_auths(&[]);
    fixture.client.claim_residual(&backing.pid);
    fixture.env.mock_all_auths();

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::ResidualClaimed {
            pid: backing.pid.clone(),
            paid: 1_000,
        })]
    );
    assert_eq!(fixture.balance(&backing.owner) - owner_before, 1_000);
    assert_eq!(
        fixture.client.get_pool(&backing.pid).unwrap().residual_held,
        0
    );
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
    assert_eq!(
        contract_error(fixture.client.try_claim_residual(&backing.pid)),
        PoolError::WrongState
    );
}

#[test]
fn a_contract_owner_the_issuer_deauthorized_has_its_residual_held_without_a_transfer() {
    let fixture = Fixture::unpaused();
    let usdc = fixture.usdc.address();
    fixture.accept_fees();
    let owner = fixture.deployed_contract();
    fixture.mint(&owner, 1_025);
    let pid = fixture.create(&owner, &fixture.terms());
    fixture.fund(&pid, &owner, 1_000);
    fixture.deauthorize(&owner);

    fixture.client.cancel(&pid);

    assert_eq!(fixture.asked_and_tried(&usdc), (1, 0));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Cancelled {
            pid: pid.clone(),
            reason: CancelReason::Owner,
            refundable: 0,
            residual: 1_000,
            residual_paid: 0,
        })]
    );
    assert_eq!(fixture.client.get_pool(&pid).unwrap().residual_held, 1_000);
    assert_eq!(fixture.balance(&fixture.pool), 1_000);
    fixture.assert_books();
    fixture.reauthorize(&owner);
    fixture.client.claim_residual(&pid);
    assert_eq!(fixture.balance(&owner), 1_000);
    fixture.assert_books();
}

// XLM has no authorization flags, so the token says yes to every receiver,
// and the fee, the residual and each refund are tried and paid.
#[test]
fn the_native_asset_is_asked_too_and_pays_every_receiver() {
    let fixture = Fixture::unpaused();
    let xlm = fixture.native.clone();
    let token = TokenClient::new(&fixture.env, &xlm);
    let owner = fixture.native_holder(2_000);
    let backer = fixture.native_holder(1_000);
    let wallet = fixture.deployed_contract();
    token.transfer(&backer, &wallet, &500);
    let terms = PoolTerms {
        token: xlm.clone(),
        ..fixture.terms()
    };
    let pid = fixture.client.create_pool(&owner, &fixture.hash(), &terms);
    let mut items = Vec::new(&fixture.env);
    for (from, amount) in [(&owner, 1_000), (&backer, 400), (&wallet, 200)] {
        let contribution = fixture.hash();
        fixture.client.fund(&pid, &contribution, from, &amount);
        assert_eq!(fixture.asked_and_tried(&xlm), (1, 1));
        if *from != owner {
            items.push_back(refund_item(from, &contribution));
        }
    }
    assert_eq!(token.balance(&fixture.fee_account), 25 + 10 + 5);

    fixture.client.cancel(&pid);
    assert_eq!(fixture.asked_and_tried(&xlm), (1, 1));
    fixture.client.refund(&pid, &items);
    assert_eq!(fixture.asked_and_tried(&xlm), (2, 2));

    assert_eq!(token.balance(&owner), 2_000 - 25);
    assert_eq!(token.balance(&backer), 1_000 - 500 - 10);
    assert_eq!(token.balance(&wallet), 500 - 5);
    assert_eq!(token.balance(&fixture.pool), 0);
    assert_eq!(fixture.client.get_pool(&pid).unwrap().residual_held, 0);
}

#[test]
fn claim_residual_needs_a_held_residual() {
    let backing = Backing::unlocked(1_000, &[]);
    let fixture = &backing.fixture;

    assert_eq!(
        contract_error(fixture.client.try_claim_residual(&backing.pid)),
        PoolError::WrongState
    );
    fixture.client.cancel(&backing.pid);
    assert_eq!(
        contract_error(fixture.client.try_claim_residual(&backing.pid)),
        PoolError::WrongState
    );
    assert_eq!(
        contract_error(fixture.client.try_claim_residual(&fixture.hash())),
        PoolError::NotFound
    );
}

#[test]
fn a_withdrawn_contribution_is_not_refunded_again() {
    let backing = Backing::new(|fixture| fixture.goal_terms(5_000), 0, &[1_000, 2_000]);
    let fixture = &backing.fixture;
    let (leaver, left) = &backing.backers[0];
    let extended = GOAL_BY + 30 * DAY;
    fixture
        .client
        .extend_goal_by(&fixture.resolver, &backing.pid, &extended);
    fixture
        .client
        .withdraw_contribution(&backing.pid, leaver, left);
    fixture.set_time(extended);
    backing.cancel_unsigned();

    assert_eq!(
        fixture.client.get_pool(&backing.pid).unwrap().refundable,
        2_000
    );
    fixture.client.refund(&backing.pid, &backing.items());

    assert_eq!(backing.balances(), [2_000, 4_000]);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn cancel_refund_and_claim_residual_are_blocked_only_by_the_stop() {
    let backing = Backing::unlocked(1_000, &[100]);
    let fixture = &backing.fixture;
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));

    assert_eq!(backing.cancel_refusal(), PoolError::Stopped);
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.pause_entries(&fixture.admin);
    fixture.deauthorize(&backing.owner);
    fixture.client.cancel(&backing.pid);
    fixture.advance(MIN_TIMELOCK);
    fixture
        .client
        .stop(&fixture.admin, &(fixture.now() + STOP_MAX));

    assert_eq!(
        contract_error(fixture.client.try_refund(&backing.pid, &backing.items())),
        PoolError::Stopped
    );
    assert_eq!(
        contract_error(fixture.client.try_claim_residual(&backing.pid)),
        PoolError::Stopped
    );
    fixture.client.lift_stop(&fixture.admin);
    fixture.reauthorize(&backing.owner);
    fixture.client.refund(&backing.pid, &backing.items());
    fixture.client.claim_residual(&backing.pid);

    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}
