// SPDX-License-Identifier: MIT
use core::ops::RangeInclusive;

use soroban_sdk::{Address, BytesN};

use crate::errors::PoolError;
use crate::events;
use crate::limits::{
    DAY, GOAL_EXTENSION_BOUNDS, LONG_STOP_BOUNDS, MAX_FEE_BPS, MAX_REVIEW,
    OWNER_SETTLE_EXTENSION_BOUNDS, RESOLVER_SETTLE_EXTENSION_MAX, SETTLEMENT_NOTICE_BOUNDS,
    SETTLE_BY_MAX_AHEAD, SETTLE_GRACE_BOUNDS, STOP_MAX,
};
use crate::storage;
use crate::testutils::fixtures::{
    contract_error, missing_account, Fixture, DEFAULT_FEE_BPS, GOAL_BY, SETTLE_BY, START,
};
use crate::types::{FeeMode, PoolTerms, PoolWindows};

type WindowField = fn(&mut PoolWindows) -> &mut u64;

fn create_refusal(fixture: &Fixture, owner: &Address, terms: &PoolTerms) -> PoolError {
    contract_error(
        fixture
            .client
            .try_create_pool(owner, &fixture.hash(), terms),
    )
}

fn terms_refusal(change: impl FnOnce(&mut PoolTerms)) -> PoolError {
    let fixture = Fixture::unpaused();
    let mut terms = fixture.terms();
    change(&mut terms);
    create_refusal(&fixture, &fixture.account(), &terms)
}

fn accepts(change: impl FnOnce(&mut PoolTerms)) -> bool {
    let fixture = Fixture::unpaused();
    let mut terms = fixture.terms();
    change(&mut terms);
    fixture
        .client
        .try_create_pool(&fixture.account(), &fixture.hash(), &terms)
        .is_ok()
}

fn granted(fixture: &Fixture, owner: &Address, fee_bps: u32, expires_at: u64) -> BytesN<32> {
    let pool_id = fixture.hash();
    fixture.client.grant_fee(
        &fixture.fee_authority,
        owner,
        &pool_id,
        &fee_bps,
        &expires_at,
    );
    pool_id
}

#[test]
fn create_pool_writes_the_pool_under_its_key() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pool_id = fixture.hash();
    let terms = fixture.terms();

    let pid = fixture.client.create_pool(&owner, &pool_id, &terms);

    fixture.assert_signed_only_by(
        &owner,
        "create_pool",
        (owner.clone(), pool_id.clone(), terms.clone()),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::PoolCreated {
            pid: pid.clone(),
            owner: owner.clone(),
            pool_id: pool_id.clone(),
            terms,
        })]
    );
    assert_eq!(pid, fixture.client.pool_key(&owner, &pool_id));
    assert_eq!(
        fixture.client.get_pool(&pid),
        Some(fixture.pool_record(&owner, &pool_id))
    );
}

#[test]
fn a_goal_pool_is_cosigned() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pool_id = fixture.hash();

    let pid = fixture
        .client
        .create_pool(&owner, &pool_id, &fixture.goal_terms(5_000));

    let mut expected = fixture.pool_record(&owner, &pool_id);
    expected.fee_mode = FeeMode::FromRelease;
    expected.goal = Some(5_000);
    expected.goal_by = Some(GOAL_BY);
    expected.cosign = true;
    assert_eq!(fixture.client.get_pool(&pid), Some(expected));
}

#[test]
fn a_pool_copies_the_issuer_of_its_token() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let terms = PoolTerms {
        token: fixture.native.clone(),
        ..fixture.terms()
    };

    let pid = fixture.client.create_pool(&owner, &fixture.hash(), &terms);

    let pool = fixture.client.get_pool(&pid).unwrap();
    assert_eq!(pool.token, fixture.native);
    assert_eq!(pool.token_issuer, None);
}

#[test]
fn a_manager_and_its_allowance_are_kept() {
    let fixture = Fixture::unpaused();
    let manager = fixture.account();
    let terms = PoolTerms {
        manager: Some(manager.clone()),
        manager_allowance: 600,
        ..fixture.terms()
    };

    let pid = fixture
        .client
        .create_pool(&fixture.account(), &fixture.hash(), &terms);

    let pool = fixture.client.get_pool(&pid).unwrap();
    assert_eq!(pool.manager, Some(manager));
    assert_eq!(pool.manager_allowance, 600);
    assert_eq!(pool.manager_allocated, 0);
}

#[test]
fn a_copied_create_by_a_stranger_makes_its_own_pool() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let stranger = fixture.account();
    let pool_id = fixture.hash();
    let terms = fixture.terms();

    let copied = fixture.client.create_pool(&stranger, &pool_id, &terms);
    let pid = fixture.client.create_pool(&owner, &pool_id, &terms);

    assert_ne!(copied, pid);
    assert_eq!(fixture.client.get_pool(&copied).unwrap().owner, stranger);
    assert_eq!(fixture.client.get_pool(&pid).unwrap().owner, owner);
}

#[test]
fn a_pool_id_is_created_once() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pool_id = fixture.hash();
    let terms = fixture.terms();
    fixture.client.create_pool(&owner, &pool_id, &terms);

    assert_eq!(
        contract_error(fixture.client.try_create_pool(&owner, &pool_id, &terms)),
        PoolError::AlreadyExists
    );
}

#[test]
fn create_pool_needs_the_owner_signature() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pool_id = fixture.hash();
    let terms = fixture.terms();

    let signed_by_stranger = fixture.signed_by_stranger(
        "create_pool",
        (owner.clone(), pool_id.clone(), terms.clone()),
        || fixture.client.try_create_pool(&owner, &pool_id, &terms),
    );

    assert!(matches!(signed_by_stranger, Err(Err(_))));
    assert_eq!(
        fixture
            .client
            .get_pool(&fixture.client.pool_key(&owner, &pool_id)),
        None
    );
}

#[test]
fn create_pool_is_blocked_by_the_pause_and_the_stop() {
    let fixture = Fixture::deployed();
    let owner = fixture.account();
    let terms = fixture.terms();

    assert_eq!(
        create_refusal(&fixture, &owner, &terms),
        PoolError::EntriesPaused
    );
    fixture.client.unpause(&fixture.admin);
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    assert_eq!(create_refusal(&fixture, &owner, &terms), PoolError::Stopped);
}

#[test]
fn create_pool_needs_a_registered_token() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let unregistered = PoolTerms {
        token: fixture.issued_token().address(),
        ..fixture.terms()
    };

    assert_eq!(
        create_refusal(&fixture, &owner, &unregistered),
        PoolError::TokenNotSupported
    );
    fixture
        .client
        .remove_token(&fixture.admin, &fixture.usdc.address());
    assert_eq!(
        create_refusal(&fixture, &owner, &fixture.terms()),
        PoolError::TokenNotSupported
    );
}

#[test]
fn owners_that_cannot_hold_a_pool_are_refused() {
    let fixture = Fixture::unpaused();
    let terms = fixture.terms();
    let refused = PoolError::InvalidArgument;

    assert_eq!(
        create_refusal(&fixture, &missing_account(&fixture.env), &terms),
        refused
    );
    assert_eq!(create_refusal(&fixture, &fixture.pool, &terms), refused);
    assert_eq!(
        create_refusal(&fixture, &fixture.usdc.address(), &terms),
        refused
    );
    assert_eq!(
        create_refusal(&fixture, &fixture.usdc_issuer(), &terms),
        refused
    );
    fixture
        .client
        .create_pool(&fixture.deployed_contract(), &fixture.hash(), &terms);
}

#[test]
fn the_fee_is_the_default_or_a_live_grant() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let expires_at = START + DAY;
    let pool_id = granted(&fixture, &owner, 100, expires_at);
    let discounted = PoolTerms {
        fee_bps: 100,
        ..fixture.terms()
    };
    fixture.set_time(expires_at - 1);

    let pid = fixture.client.create_pool(&owner, &pool_id, &discounted);

    assert_eq!(fixture.client.get_pool(&pid).unwrap().fee_bps, 100);
    assert_eq!(
        create_refusal(&fixture, &owner, &discounted),
        PoolError::FeeNotAllowed
    );
}

#[test]
fn a_grant_is_consumed_by_its_pool() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pool_id = granted(&fixture, &owner, 0, START + DAY);
    let discounted = PoolTerms {
        fee_bps: 0,
        ..fixture.terms()
    };

    fixture.client.create_pool(&owner, &pool_id, &discounted);

    assert_eq!(
        contract_error(fixture.client.try_grant_fee(
            &fixture.fee_authority,
            &owner,
            &pool_id,
            &0,
            &(START + DAY)
        )),
        PoolError::AlreadyExists
    );
    let pid = fixture.client.pool_key(&owner, &pool_id);
    let grant_left = fixture
        .env
        .as_contract(&fixture.pool, || storage::fee_grant(&fixture.env, &pid));
    assert_eq!(grant_left, None);
}

#[test]
fn an_owner_may_take_a_fee_above_the_default_up_to_the_cap() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();

    for fee_bps in [DEFAULT_FEE_BPS + 1, 2 * DEFAULT_FEE_BPS, MAX_FEE_BPS] {
        let terms = PoolTerms {
            fee_bps,
            ..fixture.terms()
        };
        let pid = fixture.client.create_pool(&owner, &fixture.hash(), &terms);
        assert_eq!(fixture.client.get_pool(&pid).unwrap().fee_bps, fee_bps);
    }
    let over = PoolTerms {
        fee_bps: MAX_FEE_BPS + 1,
        ..fixture.terms()
    };
    assert_eq!(
        create_refusal(&fixture, &owner, &over),
        PoolError::FeeNotAllowed
    );
}

#[test]
fn fees_below_the_default_without_a_grant_or_above_the_cap_are_refused() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let expires_at = START + DAY;
    let create = |pool_id: &BytesN<32>, fee_bps: u32| {
        let terms = PoolTerms {
            fee_bps,
            ..fixture.terms()
        };
        contract_error(fixture.client.try_create_pool(&owner, pool_id, &terms))
    };
    let refused = PoolError::FeeNotAllowed;

    assert_eq!(create(&fixture.hash(), 0), refused);
    assert_eq!(create(&fixture.hash(), DEFAULT_FEE_BPS - 1), refused);
    assert_eq!(create(&fixture.hash(), MAX_FEE_BPS + 1), refused);
    let pool_id = granted(&fixture, &owner, 100, expires_at);
    assert_eq!(create(&pool_id, 99), refused);
    let other_owner_pool = granted(&fixture, &fixture.account(), 100, expires_at);
    assert_eq!(create(&other_owner_pool, 100), refused);
    fixture.set_time(expires_at);
    assert_eq!(create(&pool_id, 100), refused);
}

#[test]
fn a_grant_above_a_lowered_default_is_a_fee_the_owner_takes_without_it() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pool_id = granted(&fixture, &owner, 100, START + DAY);
    fixture.client.set_default_fee(&fixture.admin, &50);
    let terms = PoolTerms {
        fee_bps: 100,
        ..fixture.terms()
    };

    let pid = fixture.client.create_pool(&owner, &pool_id, &terms);

    assert_eq!(fixture.client.get_pool(&pid).unwrap().fee_bps, 100);
    // only a fee below the default takes a grant, so this one is left unused
    let grant_left = fixture
        .env
        .as_contract(&fixture.pool, || storage::fee_grant(&fixture.env, &pid));
    assert!(grant_left.is_some());
}

#[test]
fn a_live_pool_keeps_its_fee_when_the_default_changes() {
    let fixture = Fixture::unpaused();
    let pid = fixture
        .client
        .create_pool(&fixture.account(), &fixture.hash(), &fixture.terms());

    fixture.client.set_default_fee(&fixture.admin, &0);

    assert_eq!(
        fixture.client.get_pool(&pid).unwrap().fee_bps,
        DEFAULT_FEE_BPS
    );
}

#[test]
fn settle_by_must_be_in_the_future() {
    assert_eq!(
        terms_refusal(|terms| terms.settle_by = START),
        PoolError::InvalidArgument
    );
    assert!(accepts(|terms| terms.settle_by = START + 1));
}

#[test]
fn settle_by_is_at_most_three_years_ahead() {
    let limit = START + SETTLE_BY_MAX_AHEAD;
    assert_eq!(SETTLE_BY_MAX_AHEAD, 1_095 * DAY);

    assert!(accepts(|terms| terms.settle_by = limit));
    for settle_by in [limit + 1, u64::MAX] {
        assert_eq!(
            terms_refusal(|terms| terms.settle_by = settle_by),
            PoolError::InvalidArgument
        );
    }
}

#[test]
fn the_latest_long_stop_of_a_new_pool_computes_without_saturating() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let (_, long_stop_max) = LONG_STOP_BOUNDS.into_inner();
    let mut terms = fixture.terms();
    terms.settle_by = START + SETTLE_BY_MAX_AHEAD;
    terms.windows.long_stop = long_stop_max;
    let pid = fixture.create(&owner, &terms);

    fixture.client.extend_settle_by(
        &fixture.resolver,
        &pid,
        &(terms.settle_by + RESOLVER_SETTLE_EXTENSION_MAX),
    );

    assert_eq!(
        fixture.client.get_pool(&pid).unwrap().long_stop(),
        START + (1_095 + 365 + 730) * DAY
    );
}

#[test]
fn a_goal_comes_with_its_date_before_settle_by() {
    let refused = PoolError::InvalidArgument;
    let goal = |goal: Option<i128>, goal_by: Option<u64>| {
        move |terms: &mut PoolTerms| {
            terms.goal = goal;
            terms.goal_by = goal_by;
        }
    };

    assert_eq!(terms_refusal(goal(Some(5_000), None)), refused);
    assert_eq!(terms_refusal(goal(None, Some(GOAL_BY))), refused);
    assert_eq!(terms_refusal(goal(Some(0), Some(GOAL_BY))), refused);
    assert_eq!(terms_refusal(goal(Some(-1), Some(GOAL_BY))), refused);
    assert_eq!(terms_refusal(goal(Some(5_000), Some(START))), refused);
    assert_eq!(terms_refusal(goal(Some(5_000), Some(SETTLE_BY))), refused);
    assert!(accepts(goal(Some(1), Some(START + 1))));
    assert!(accepts(goal(Some(5_000), Some(SETTLE_BY - 1))));
}

#[test]
fn a_goal_pool_is_neither_locked_nor_reviewed() {
    let refused = PoolError::InvalidArgument;
    let goal_pool = |terms: &mut PoolTerms| {
        terms.goal = Some(5_000);
        terms.goal_by = Some(GOAL_BY);
    };

    assert_eq!(
        terms_refusal(|terms| {
            goal_pool(terms);
            terms.locked = true;
        }),
        refused
    );
    assert_eq!(
        terms_refusal(|terms| {
            goal_pool(terms);
            terms.review_secs = 1;
        }),
        refused
    );
    assert!(accepts(|terms| terms.locked = true));
}

#[test]
fn review_secs_is_at_most_max_review() {
    assert_eq!(
        terms_refusal(|terms| terms.review_secs = MAX_REVIEW + 1),
        PoolError::InvalidArgument
    );
    assert!(accepts(|terms| terms.review_secs = MAX_REVIEW));
}

#[test]
fn each_window_lies_within_its_bounds() {
    let windows: [(WindowField, RangeInclusive<u64>); 5] = [
        (|windows| &mut windows.settle_grace, SETTLE_GRACE_BOUNDS),
        (
            |windows| &mut windows.settlement_notice,
            SETTLEMENT_NOTICE_BOUNDS,
        ),
        (
            |windows| &mut windows.goal_extension_max,
            GOAL_EXTENSION_BOUNDS,
        ),
        (
            |windows| &mut windows.owner_settle_extension_max,
            OWNER_SETTLE_EXTENSION_BOUNDS,
        ),
        (|windows| &mut windows.long_stop, LONG_STOP_BOUNDS),
    ];

    for (field, bounds) in windows {
        let set = |secs: u64| move |terms: &mut PoolTerms| *field(&mut terms.windows) = secs;
        let (min, max) = bounds.into_inner();
        assert!(accepts(set(min)), "{min} is a lower bound");
        assert!(accepts(set(max)), "{max} is an upper bound");
        assert_eq!(terms_refusal(set(max + 1)), PoolError::InvalidArgument);
        if let Some(below) = min.checked_sub(1) {
            assert_eq!(terms_refusal(set(below)), PoolError::InvalidArgument);
        }
    }
}

#[test]
fn a_manager_follows_the_address_rules() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let with_manager = |manager: Option<Address>, manager_allowance: i128| PoolTerms {
        manager,
        manager_allowance,
        ..fixture.terms()
    };
    let refused = PoolError::InvalidArgument;

    assert_eq!(
        create_refusal(&fixture, &owner, &with_manager(Some(owner.clone()), 0)),
        refused
    );
    assert_eq!(
        create_refusal(
            &fixture,
            &owner,
            &with_manager(Some(missing_account(&fixture.env)), 0)
        ),
        refused
    );
    assert_eq!(
        create_refusal(
            &fixture,
            &owner,
            &with_manager(Some(fixture.pool.clone()), 0)
        ),
        refused
    );
    assert_eq!(
        create_refusal(&fixture, &owner, &with_manager(Some(fixture.account()), -1)),
        refused
    );
    assert_eq!(
        create_refusal(&fixture, &owner, &with_manager(None, 1)),
        refused
    );
    fixture.client.create_pool(
        &owner,
        &fixture.hash(),
        &with_manager(Some(fixture.account()), 0),
    );
}
