// SPDX-License-Identifier: MIT
use crate::errors::PoolError;
use crate::events;
use crate::fees::fee_on;
use crate::limits::{DAY, MAX_FEE_BPS, STOP_MAX};
use crate::testutils::fixtures::{contract_error, Fixture, DEFAULT_FEE_BPS, START};
use crate::types::{AwardItem, FeeMode, PoolTerms};

fn fee_deferred(fixture: &Fixture, amount: i128) -> events::FeeDeferred {
    events::FeeDeferred {
        token: fixture.usdc.address(),
        amount,
    }
}

#[test]
fn the_fee_is_the_floor_of_the_amount_times_the_rate() {
    assert_eq!(fee_on(10_000, 1), Ok(1));
    assert_eq!(fee_on(9_999, 1), Ok(0));
    assert_eq!(fee_on(1_009, MAX_FEE_BPS), Ok(100));
    assert_eq!(fee_on(1, MAX_FEE_BPS), Ok(0));
    assert_eq!(fee_on(1_000_000, 0), Ok(0));
    assert_eq!(fee_on(i128::MAX, 1), Ok(i128::MAX / 10_000));
    assert_eq!(fee_on(i128::MAX, 2), Err(PoolError::InvalidAmount));
}

#[test]
fn on_top_fees_round_down_and_the_funder_pays_exactly_amount_plus_fee() {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let pid = fixture.create(&fixture.account(), &fixture.terms());

    for (amount, fee) in [(1, 0), (39, 0), (40, 1), (399, 9), (400, 10)] {
        let backer = fixture.holder(amount + fee);
        let fees_before = fixture.balance(&fixture.fee_account);
        let contribution = fixture.hash();

        fixture.client.fund(&pid, &contribution, &backer, &amount);
        fixture.track_contribution(&pid, &backer, &contribution);

        assert_eq!(
            fixture.emitted(),
            [fixture.event(events::Funded {
                pid: pid.clone(),
                from: backer.clone(),
                contribution,
                amount,
                fee,
            })]
        );
        assert_eq!(fixture.balance(&backer), 0);
        assert_eq!(fixture.balance(&fixture.fee_account) - fees_before, fee);
        fixture.assert_books();
    }
    assert_eq!(fixture.client.fee_owed(&fixture.usdc.address()), 0);
    assert_eq!(fixture.balance(&fixture.pool), 879);
}

#[test]
fn the_highest_fee_is_ten_percent() {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    fixture.client.set_default_fee(&fixture.admin, &MAX_FEE_BPS);
    let terms = PoolTerms {
        fee_bps: MAX_FEE_BPS,
        ..fixture.terms()
    };
    let pid = fixture.create(&fixture.account(), &terms);
    let backer = fixture.holder(1_100);

    fixture.fund(&pid, &backer, 1_000);

    assert_eq!(fixture.balance(&backer), 0);
    assert_eq!(fixture.balance(&fixture.fee_account), 100);
    fixture.assert_books();
}

#[test]
fn from_release_pools_take_no_fee_at_fund() {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let terms = PoolTerms {
        fee_mode: FeeMode::FromRelease,
        ..fixture.terms()
    };
    let pid = fixture.create(&fixture.account(), &terms);
    let backer = fixture.holder(1_000);
    let contribution = fixture.hash();

    fixture.client.fund(&pid, &contribution, &backer, &1_000);
    fixture.track_contribution(&pid, &backer, &contribution);

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Funded {
            pid,
            from: backer.clone(),
            contribution,
            amount: 1_000,
            fee: 0,
        })]
    );
    assert_eq!(fixture.balance(&backer), 0);
    assert_eq!(fixture.balance(&fixture.fee_account), 0);
    assert_eq!(fixture.balance(&fixture.pool), 1_000);
    fixture.assert_books();
}

#[test]
fn a_pool_above_the_default_takes_its_own_rate_from_each_payout() {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let owner = fixture.holder(1_000);
    let terms = PoolTerms {
        fee_bps: 2 * DEFAULT_FEE_BPS,
        fee_mode: FeeMode::FromRelease,
        ..fixture.terms()
    };
    let pid = fixture.create(&owner, &terms);
    fixture.fund(&pid, &owner, 1_000);

    let winner = fixture.pay_winner(&pid, 1_000);

    assert_eq!(fixture.balance(&fixture.fee_account), 50);
    assert_eq!(fixture.balance(&winner), 950);
    fixture.assert_books();
}

#[test]
fn a_discounted_pool_charges_its_granted_rate() {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let owner = fixture.account();
    let backer = fixture.holder(2_010);

    for (fee_bps, fee) in [(100, 10), (0, 0)] {
        let pool_id = fixture.hash();
        fixture.client.grant_fee(
            &fixture.fee_authority,
            &owner,
            &pool_id,
            &fee_bps,
            &(START + DAY),
        );
        let terms = PoolTerms {
            fee_bps,
            ..fixture.terms()
        };
        let pid = fixture.client.create_pool(&owner, &pool_id, &terms);
        fixture.books.borrow_mut().track_pool(&pid);
        let fees_before = fixture.balance(&fixture.fee_account);

        fixture.fund(&pid, &backer, 1_000);

        assert_eq!(fixture.balance(&fixture.fee_account) - fees_before, fee);
        fixture.assert_books();
    }
    assert_eq!(fixture.balance(&backer), 0);
}

#[test]
fn a_fee_the_fee_account_cannot_take_is_owed_then_swept() {
    let fixture = Fixture::unpaused();
    let usdc = fixture.usdc.address();
    let owner = fixture.holder(1_025);
    let partner = fixture.holder(512);
    let pid = fixture.create(&owner, &fixture.terms());

    fixture.fund(&pid, &owner, 1_000);
    fixture.fund(&pid, &partner, 500);

    assert_eq!(fixture.client.fee_owed(&usdc), 37);
    assert_eq!(fixture.balance(&fixture.pool), 1_537);
    fixture.assert_books();
    assert_eq!(
        contract_error(fixture.client.try_sweep_fees(&usdc)),
        PoolError::TransferFailed
    );
    assert_eq!(fixture.client.fee_owed(&usdc), 37);

    fixture.accept_fees();
    fixture.client.sweep_fees(&usdc);

    assert_eq!(fixture.env.auths(), []);
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::FeesSwept {
            token: usdc.clone(),
            amount: 37,
        })]
    );
    assert_eq!(fixture.client.fee_owed(&usdc), 0);
    assert_eq!(fixture.balance(&fixture.fee_account), 37);
    assert_eq!(fixture.balance(&fixture.pool), 1_500);
    fixture.assert_books();
    assert_eq!(
        contract_error(fixture.client.try_sweep_fees(&usdc)),
        PoolError::WrongState
    );
}

#[test]
fn a_fee_added_to_fee_owed_emits_fee_deferred_before_the_funding() {
    let fixture = Fixture::unpaused();
    let usdc = fixture.usdc.address();
    let pid = fixture.create(&fixture.account(), &fixture.terms());
    let backer = fixture.holder(1_025);
    let contribution = fixture.hash();

    fixture.client.fund(&pid, &contribution, &backer, &1_000);
    fixture.track_contribution(&pid, &backer, &contribution);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(fee_deferred(&fixture, 25)),
            fixture.event(events::Funded {
                pid,
                from: backer,
                contribution,
                amount: 1_000,
                fee: 25,
            }),
        ]
    );
    assert_eq!(fixture.client.fee_owed(&usdc), 25);
    fixture.assert_books();
}

#[test]
fn a_payout_fee_added_to_fee_owed_emits_fee_deferred_before_the_payout() {
    let fixture = Fixture::unpaused();
    let owner = fixture.holder(1_000);
    let terms = PoolTerms {
        fee_mode: FeeMode::FromRelease,
        ..fixture.terms()
    };
    let pid = fixture.create(&owner, &terms);
    fixture.fund(&pid, &owner, 1_000);
    let winner = fixture.holder(0);
    let unreachable = fixture.account();
    let paid = fixture.paid_item(&winner, 400);
    let held = fixture.paid_item(&unreachable, 600);

    fixture.award(&owner, &pid, [paid.clone(), held.clone()]);

    let awarded = |item: &AwardItem, fee: i128, paid: i128| events::Awarded {
        pid: pid.clone(),
        award: item.award.clone(),
        to: item.recipient.address(),
        to_muxed_id: None,
        amount: item.amount,
        released: item.amount,
        fee,
        paid,
    };
    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(fee_deferred(&fixture, 10)),
            fixture.event(awarded(&paid, 10, 390)),
            fixture.event(fee_deferred(&fixture, 15)),
            fixture.event(events::PaymentDeferred {
                pid: pid.clone(),
                award: held.award.clone(),
                held: 585,
            }),
            fixture.event(awarded(&held, 15, 0)),
        ]
    );
    assert_eq!(fixture.client.fee_owed(&fixture.usdc.address()), 25);
    assert_eq!(fixture.balance(&winner), 390);
    fixture.assert_books();
}

#[test]
fn fee_deferred_is_emitted_only_when_a_fee_is_owed() {
    let fixture = Fixture::unpaused();
    let usdc = fixture.usdc.address();
    let pid = fixture.create(&fixture.account(), &fixture.terms());
    let backer = fixture.holder(2_000);

    fixture.fund(&pid, &backer, 39);
    assert_eq!(fixture.emitted().events().len(), 1);
    assert_eq!(fixture.client.fee_owed(&usdc), 0);

    fixture.accept_fees();
    fixture.fund(&pid, &backer, 1_000);
    assert_eq!(fixture.emitted().events().len(), 1);
    assert_eq!(fixture.balance(&fixture.fee_account), 25);
    assert_eq!(fixture.client.fee_owed(&usdc), 0);

    fixture.deauthorize(&fixture.fee_account);
    fixture.fund(&pid, &backer, 400);
    assert_eq!(
        fixture.emitted().events()[0],
        fixture.event(fee_deferred(&fixture, 10))
    );
    assert_eq!(fixture.client.fee_owed(&usdc), 10);
    fixture.assert_books();
}

// The fee account is asked first, like a payee, so a fee it can't take is owed
// with no transfer tried, even on a payout that is itself held.
#[test]
fn a_fee_the_token_refuses_is_owed_without_a_transfer() {
    let fixture = Fixture::unpaused();
    let usdc = fixture.usdc.address();
    let owner = fixture.holder(2_000);
    let pid = fixture.create(&owner, &fixture.terms());

    fixture.fund(&pid, &owner, 400);
    assert_eq!(fixture.asked_and_tried(&usdc), (1, 0));
    assert_eq!(fixture.client.fee_owed(&usdc), 10);

    let terms = PoolTerms {
        fee_mode: FeeMode::FromRelease,
        ..fixture.terms()
    };
    let released = fixture.create(&owner, &terms);
    fixture.fund(&released, &owner, 1_000);
    let held = fixture.paid_item(&fixture.account(), 600);
    fixture.award(&owner, &released, [held.clone()]);
    assert_eq!(fixture.asked_and_tried(&usdc), (2, 0));
    assert_eq!(fixture.client.fee_owed(&usdc), 10 + 15);
    // What is owed stays in the contract, beside the held payout.
    assert_eq!(fixture.balance(&fixture.pool), 400 + 10 + 1_000);
    fixture.assert_books();

    let wallet = fixture.deployed_contract();
    fixture.mint(&wallet, 1);
    fixture.deauthorize(&wallet);
    fixture.client.set_fee_account(&fixture.admin, &wallet);
    fixture.fund(&pid, &owner, 200);
    assert_eq!(fixture.asked_and_tried(&usdc), (1, 0));
    assert_eq!(
        fixture.emitted().events()[0],
        fixture.event(fee_deferred(&fixture, 5))
    );
    fixture.reauthorize(&wallet);
    fixture.fund(&pid, &owner, 200);
    assert_eq!(fixture.asked_and_tried(&usdc), (1, 1));
    assert_eq!(fixture.balance(&wallet), 1 + 5);
    assert_eq!(fixture.client.fee_owed(&usdc), 10 + 15 + 5);
    fixture.assert_books();
}

#[test]
fn owed_fees_go_to_the_current_fee_account() {
    let fixture = Fixture::unpaused();
    let usdc = fixture.usdc.address();
    let owner = fixture.holder(1_025);
    let pid = fixture.create(&owner, &fixture.terms());
    fixture.fund(&pid, &owner, 1_000);
    let new_fee_account = fixture.holder(0);
    fixture
        .client
        .set_fee_account(&fixture.admin, &new_fee_account);

    fixture.client.sweep_fees(&usdc);

    assert_eq!(fixture.balance(&new_fee_account), 25);
    assert_eq!(fixture.client.fee_owed(&usdc), 0);
    fixture.assert_books();
}

#[test]
fn sweep_fees_is_blocked_only_by_the_stop() {
    let fixture = Fixture::unpaused();
    let usdc = fixture.usdc.address();
    let owner = fixture.holder(1_025);
    let pid = fixture.create(&owner, &fixture.terms());
    fixture.fund(&pid, &owner, 1_000);
    fixture.accept_fees();

    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    assert_eq!(
        contract_error(fixture.client.try_sweep_fees(&usdc)),
        PoolError::Stopped
    );
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.pause_entries(&fixture.admin);
    fixture.client.sweep_fees(&usdc);

    assert_eq!(fixture.balance(&fixture.fee_account), 25);
    assert_eq!(
        contract_error(fixture.client.try_sweep_fees(&fixture.native)),
        PoolError::WrongState
    );
}

#[test]
fn the_default_fee_applies_without_a_grant() {
    let fixture = Fixture::unpaused();
    let pid = fixture.create(&fixture.account(), &fixture.terms());

    assert_eq!(
        fixture.client.get_pool(&pid).unwrap().fee_bps,
        DEFAULT_FEE_BPS
    );
}
