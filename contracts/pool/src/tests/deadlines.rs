// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN};

use crate::errors::PoolError;
use crate::events;
use crate::limits::{DAY, STOP_MAX};
use crate::testutils::fixtures::{contract_error, Fixture, GOAL_BY, SETTLE_BY, START};
use crate::types::PoolTerms;

const OWNER_CAP: u64 = SETTLE_BY + 90 * DAY;
const GOAL_CAP: u64 = GOAL_BY + 30 * DAY;

fn settle_by_refusal(fixture: &Fixture, by: &Address, pid: &BytesN<32>, to: u64) -> PoolError {
    contract_error(fixture.client.try_extend_settle_by(by, pid, &to))
}

fn goal_by_refusal(fixture: &Fixture, resolver: &Address, pid: &BytesN<32>, to: u64) -> PoolError {
    contract_error(fixture.client.try_extend_goal_by(resolver, pid, &to))
}

#[test]
fn the_owner_extends_settle_by_and_the_long_stop_moves_with_it() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pid = fixture.create(&owner, &fixture.terms());
    let to = SETTLE_BY + 30 * DAY;

    fixture.client.extend_settle_by(&owner, &pid, &to);

    fixture.assert_signed_only_by(&owner, "extend_settle_by", (owner.clone(), pid.clone(), to));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::SettleByExtended {
            pid: pid.clone(),
            settle_by: to,
            by_resolver: false,
        })]
    );
    let pool = fixture.client.get_pool(&pid).unwrap();
    assert_eq!(pool.settle_by, to);
    assert_eq!(pool.settle_by_original, SETTLE_BY);
    assert_eq!(pool.long_stop(), to + 365 * DAY);
}

#[test]
fn the_owner_extensions_stop_at_the_owner_cap() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pid = fixture.create(&owner, &fixture.terms());
    fixture
        .client
        .extend_settle_by(&owner, &pid, &(SETTLE_BY + DAY));

    fixture.client.extend_settle_by(&owner, &pid, &OWNER_CAP);

    assert_eq!(
        settle_by_refusal(&fixture, &owner, &pid, OWNER_CAP + 1),
        PoolError::LimitExceeded
    );
    assert_eq!(fixture.client.get_pool(&pid).unwrap().settle_by, OWNER_CAP);
}

#[test]
fn the_resolver_extends_settle_by_past_the_owner_cap() {
    let fixture = Fixture::unpaused();
    let pid = fixture.create(&fixture.account(), &fixture.terms());
    let to = OWNER_CAP + 365 * DAY;

    fixture
        .client
        .extend_settle_by(&fixture.resolver, &pid, &to);

    fixture.assert_signed_only_by(
        &fixture.resolver,
        "extend_settle_by",
        (fixture.resolver.clone(), pid.clone(), to),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::SettleByExtended {
            pid: pid.clone(),
            settle_by: to,
            by_resolver: true,
        })]
    );
    assert_eq!(fixture.client.get_pool(&pid).unwrap().settle_by, to);
}

#[test]
fn settle_by_only_moves_forward() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pid = fixture.create(&owner, &fixture.terms());

    for by in [&owner, &fixture.resolver] {
        assert_eq!(
            settle_by_refusal(&fixture, by, &pid, SETTLE_BY),
            PoolError::InvalidArgument
        );
        assert_eq!(
            settle_by_refusal(&fixture, by, &pid, SETTLE_BY - 1),
            PoolError::InvalidArgument
        );
    }
}

#[test]
fn only_the_owner_and_the_resolver_extend_settle_by() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pid = fixture.create(&owner, &fixture.terms());
    let to = SETTLE_BY + DAY;

    assert_eq!(
        settle_by_refusal(&fixture, &fixture.account(), &pid, to),
        PoolError::Unauthorized
    );
    assert_eq!(
        settle_by_refusal(&fixture, &fixture.admin, &pid, to),
        PoolError::Unauthorized
    );
    assert_eq!(
        settle_by_refusal(&fixture, &owner, &fixture.hash(), to),
        PoolError::NotFound
    );
    let signed_by_stranger =
        fixture.signed_by_stranger("extend_settle_by", (owner.clone(), pid.clone(), to), || {
            fixture.client.try_extend_settle_by(&owner, &pid, &to)
        });
    assert!(matches!(signed_by_stranger, Err(Err(_))));
    assert_eq!(fixture.client.get_pool(&pid).unwrap().settle_by, SETTLE_BY);
}

#[test]
fn extend_settle_by_runs_during_a_pause_and_a_stop() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pid = fixture.create(&owner, &fixture.terms());
    fixture.client.pause_entries(&fixture.admin);
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));

    fixture
        .client
        .extend_settle_by(&owner, &pid, &(SETTLE_BY + DAY));
    fixture
        .client
        .extend_settle_by(&fixture.resolver, &pid, &(SETTLE_BY + 2 * DAY));

    assert_eq!(
        fixture.client.get_pool(&pid).unwrap().settle_by,
        SETTLE_BY + 2 * DAY
    );
}

#[test]
fn the_resolver_extends_goal_by_once() {
    let fixture = Fixture::unpaused();
    let pid = fixture.create(&fixture.account(), &fixture.goal_terms(5_000));

    fixture
        .client
        .extend_goal_by(&fixture.resolver, &pid, &GOAL_CAP);

    fixture.assert_signed_only_by(
        &fixture.resolver,
        "extend_goal_by",
        (fixture.resolver.clone(), pid.clone(), GOAL_CAP),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::GoalExtended {
            pid: pid.clone(),
            goal_by: GOAL_CAP,
        })]
    );
    let pool = fixture.client.get_pool(&pid).unwrap();
    assert_eq!(pool.goal_by, Some(GOAL_CAP));
    assert!(pool.goal_extended);
    assert_eq!(
        goal_by_refusal(&fixture, &fixture.resolver, &pid, GOAL_CAP + 1),
        PoolError::LimitExceeded
    );
}

#[test]
fn a_goal_extension_stays_within_its_window_and_before_settle_by() {
    let fixture = Fixture::unpaused();
    let pid = fixture.create(&fixture.account(), &fixture.goal_terms(5_000));
    let resolver = &fixture.resolver;
    let late_goal = PoolTerms {
        goal_by: Some(SETTLE_BY - DAY),
        ..fixture.goal_terms(5_000)
    };
    let late_pid = fixture.create(&fixture.account(), &late_goal);

    assert_eq!(
        goal_by_refusal(&fixture, resolver, &pid, GOAL_CAP + 1),
        PoolError::LimitExceeded
    );
    assert_eq!(
        goal_by_refusal(&fixture, resolver, &pid, GOAL_BY),
        PoolError::InvalidArgument
    );
    assert_eq!(
        goal_by_refusal(&fixture, resolver, &late_pid, SETTLE_BY),
        PoolError::InvalidArgument
    );
    fixture
        .client
        .extend_goal_by(resolver, &late_pid, &(SETTLE_BY - 1));
}

#[test]
fn a_goal_extension_needs_an_unmet_goal_before_goal_by() {
    let fixture = Fixture::unpaused();
    let resolver = &fixture.resolver;
    let pid = fixture.create(&fixture.account(), &fixture.goal_terms(5_000));
    let met = fixture.create(&fixture.account(), &fixture.goal_terms(500));
    let plain = fixture.create(&fixture.account(), &fixture.terms());
    fixture.fund(&met, &fixture.holder(500), 500);
    fixture.assert_books();

    assert_eq!(
        goal_by_refusal(&fixture, resolver, &met, GOAL_CAP),
        PoolError::WrongState
    );
    assert_eq!(
        goal_by_refusal(&fixture, resolver, &plain, GOAL_CAP),
        PoolError::WrongState
    );
    fixture.set_time(GOAL_BY);
    assert_eq!(
        goal_by_refusal(&fixture, resolver, &pid, GOAL_CAP),
        PoolError::TooLate
    );
}

#[test]
fn only_the_resolver_extends_goal_by() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pid = fixture.create(&owner, &fixture.goal_terms(5_000));

    assert_eq!(
        goal_by_refusal(&fixture, &owner, &pid, GOAL_CAP),
        PoolError::Unauthorized
    );
    assert_eq!(
        goal_by_refusal(&fixture, &fixture.admin, &pid, GOAL_CAP),
        PoolError::Unauthorized
    );
    fixture.env.set_auths(&[]);
    assert!(matches!(
        fixture
            .client
            .try_extend_goal_by(&fixture.resolver, &pid, &GOAL_CAP),
        Err(Err(_))
    ));
    fixture.env.mock_all_auths();
    assert_eq!(
        fixture.client.get_pool(&pid).unwrap().goal_by,
        Some(GOAL_BY)
    );
}

#[test]
fn extend_goal_by_is_blocked_only_by_the_stop() {
    let fixture = Fixture::unpaused();
    let pid = fixture.create(&fixture.account(), &fixture.goal_terms(5_000));
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));

    assert_eq!(
        goal_by_refusal(&fixture, &fixture.resolver, &pid, GOAL_CAP),
        PoolError::Stopped
    );
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.pause_entries(&fixture.admin);
    fixture
        .client
        .extend_goal_by(&fixture.resolver, &pid, &GOAL_CAP);
}
