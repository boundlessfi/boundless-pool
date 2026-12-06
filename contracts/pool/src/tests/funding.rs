// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN};

use crate::errors::PoolError;
use crate::events;
use crate::limits::STOP_MAX;
use crate::testutils::fixtures::{contract_error, Fixture, GOAL_BY, START};
use crate::types::Contribution;

fn fund_refusal(fixture: &Fixture, pid: &BytesN<32>, from: &Address, amount: i128) -> PoolError {
    contract_error(fixture.client.try_fund(pid, &fixture.hash(), from, &amount))
}

#[test]
fn the_owner_funds_its_pool_and_pays_the_fee_on_top() {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let owner = fixture.holder(1_025);
    let pid = fixture.create(&owner, &fixture.terms());
    let contribution = fixture.hash();

    fixture.client.fund(&pid, &contribution, &owner, &1_000);
    fixture.track_contribution(&pid, &owner, &contribution);

    fixture.assert_signed_with_transfer(
        &owner,
        "fund",
        (pid.clone(), contribution.clone(), owner.clone(), 1_000i128),
        1_025,
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Funded {
            pid: pid.clone(),
            from: owner.clone(),
            contribution: contribution.clone(),
            amount: 1_000,
            fee: 25,
        })]
    );
    assert_eq!(fixture.balance(&owner), 0);
    assert_eq!(fixture.balance(&fixture.pool), 1_000);
    assert_eq!(fixture.balance(&fixture.fee_account), 25);
    let pool = fixture.client.get_pool(&pid).unwrap();
    assert_eq!((pool.owner_funded, pool.backer_funded), (1_000, 0));
    assert_eq!(
        fixture.client.get_contribution(&pid, &owner, &contribution),
        Some(Contribution {
            amount: 1_000,
            refunded: None,
        })
    );
    fixture.assert_books();
}

#[test]
fn backers_are_credited_apart_from_the_owner() {
    let fixture = Fixture::unpaused();
    let owner = fixture.holder(2_050);
    let partner = fixture.holder(512);
    let contract = fixture.deployed_contract();
    fixture.mint(&contract, 256);
    let pid = fixture.create(&owner, &fixture.terms());

    fixture.fund(&pid, &owner, 2_000);
    fixture.fund(&pid, &partner, 500);
    fixture.fund(&pid, &contract, 250);

    let pool = fixture.client.get_pool(&pid).unwrap();
    assert_eq!((pool.owner_funded, pool.backer_funded), (2_000, 750));
    assert_eq!(fixture.balance(&partner), 0);
    assert_eq!(fixture.balance(&contract), 0);
    fixture.assert_books();
}

#[test]
fn contribution_ids_are_scoped_by_funder() {
    let fixture = Fixture::unpaused();
    let first = fixture.holder(2_000);
    let second = fixture.holder(1_000);
    let pid = fixture.create(&fixture.account(), &fixture.terms());
    let contribution = fixture.hash();
    fixture.client.fund(&pid, &contribution, &first, &100);
    fixture.track_contribution(&pid, &first, &contribution);

    assert_eq!(
        contract_error(fixture.client.try_fund(&pid, &contribution, &first, &100)),
        PoolError::AlreadyExists
    );
    fixture.client.fund(&pid, &contribution, &second, &100);
    fixture.track_contribution(&pid, &second, &contribution);

    assert_eq!(fixture.client.get_pool(&pid).unwrap().backer_funded, 200);
    fixture.assert_books();
}

#[test]
fn fund_needs_the_funder_signature() {
    let fixture = Fixture::unpaused();
    let backer = fixture.holder(1_000);
    let pid = fixture.create(&fixture.account(), &fixture.terms());
    let contribution = fixture.hash();

    let signed_by_stranger = fixture.signed_by_stranger(
        "fund",
        (pid.clone(), contribution.clone(), backer.clone(), 100i128),
        || fixture.client.try_fund(&pid, &contribution, &backer, &100),
    );

    assert!(matches!(signed_by_stranger, Err(Err(_))));
    assert_eq!(
        fixture
            .client
            .get_contribution(&pid, &backer, &contribution),
        None
    );
    assert_eq!(fixture.balance(&backer), 1_000);
}

#[test]
fn fund_refusals() {
    let fixture = Fixture::unpaused();
    let backer = fixture.holder(1_000);
    let pid = fixture.create(&fixture.account(), &fixture.terms());

    assert_eq!(
        fund_refusal(&fixture, &pid, &backer, 0),
        PoolError::InvalidAmount
    );
    assert_eq!(
        fund_refusal(&fixture, &pid, &backer, -1),
        PoolError::InvalidAmount
    );
    assert_eq!(
        fund_refusal(&fixture, &pid, &fixture.pool, 100),
        PoolError::InvalidArgument
    );
    assert_eq!(
        fund_refusal(&fixture, &fixture.hash(), &backer, 100),
        PoolError::NotFound
    );
    assert_eq!(fixture.balance(&backer), 1_000);
}

#[test]
fn a_funder_without_the_money_writes_nothing() {
    let fixture = Fixture::unpaused();
    let backer = fixture.holder(1_000);
    let pid = fixture.create(&fixture.account(), &fixture.terms());
    let contribution = fixture.hash();

    assert_eq!(
        contract_error(
            fixture
                .client
                .try_fund(&pid, &contribution, &backer, &1_000)
        ),
        PoolError::TransferFailed
    );

    assert_eq!(
        fixture
            .client
            .get_contribution(&pid, &backer, &contribution),
        None
    );
    assert_eq!(fixture.client.get_pool(&pid).unwrap().backer_funded, 0);
    assert_eq!(fixture.balance(&backer), 1_000);
    fixture.assert_books();
}

#[test]
fn fund_is_blocked_by_the_pause_and_the_stop() {
    let fixture = Fixture::unpaused();
    let backer = fixture.holder(1_000);
    let pid = fixture.create(&fixture.account(), &fixture.terms());

    fixture.client.pause_entries(&fixture.admin);
    assert_eq!(
        fund_refusal(&fixture, &pid, &backer, 100),
        PoolError::EntriesPaused
    );
    fixture.client.unpause(&fixture.admin);
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    assert_eq!(
        fund_refusal(&fixture, &pid, &backer, 100),
        PoolError::Stopped
    );
}

#[test]
fn a_goal_pool_takes_funds_before_goal_by() {
    let fixture = Fixture::unpaused();
    let backer = fixture.holder(1_000);
    let pid = fixture.create(&fixture.account(), &fixture.goal_terms(5_000));

    fixture.set_time(GOAL_BY - 1);
    fixture.fund(&pid, &backer, 100);
    fixture.set_time(GOAL_BY);

    assert_eq!(
        fund_refusal(&fixture, &pid, &backer, 100),
        PoolError::TooLate
    );
    assert_eq!(fixture.balance(&backer), 900);
    fixture.assert_books();
}

#[test]
fn a_pool_without_a_goal_takes_funds_until_its_long_stop() {
    let fixture = Fixture::unpaused();
    let backer = fixture.holder(1_000);
    let pid = fixture.create(&fixture.account(), &fixture.terms());
    let long_stop = fixture.client.get_pool(&pid).unwrap().long_stop();

    fixture.set_time(long_stop - 1);
    fixture.fund(&pid, &backer, 100);
    fixture.set_time(long_stop);

    assert_eq!(
        fund_refusal(&fixture, &pid, &backer, 100),
        PoolError::TooLate
    );
    fixture.assert_books();
}

#[test]
fn a_removed_token_still_funds_live_pools() {
    let fixture = Fixture::unpaused();
    let backer = fixture.holder(1_025);
    let pid = fixture.create(&fixture.account(), &fixture.terms());

    fixture
        .client
        .remove_token(&fixture.admin, &fixture.usdc.address());
    fixture.fund(&pid, &backer, 1_000);

    assert_eq!(fixture.client.get_pool(&pid).unwrap().backer_funded, 1_000);
    fixture.assert_books();
}

#[test]
fn an_amount_whose_fee_cannot_be_computed_is_refused() {
    let fixture = Fixture::unpaused();
    let pid = fixture.create(&fixture.account(), &fixture.terms());

    assert_eq!(
        fund_refusal(&fixture, &pid, &fixture.account(), i128::MAX / 2),
        PoolError::InvalidAmount
    );
}
