// SPDX-License-Identifier: MIT
use crate::errors::PoolError;
use crate::events;
use crate::limits::{DAY, HOUR, MIN_STOP_GAP, MIN_TIMELOCK, STOP_MAX, STOP_RENEWAL_SLACK};
use crate::storage;
use crate::testutils::fixtures::{contract_error, Fixture, START, SUCCESSOR_VERSION};
use crate::types::StopState;

fn renewal_cap(fixture: &Fixture) -> u64 {
    fixture
        .client
        .upgrade_proposal()
        .map(|proposal| proposal.executable_at + STOP_RENEWAL_SLACK)
        .unwrap()
}

fn stop_refusal(fixture: &Fixture, until: u64) -> PoolError {
    contract_error(fixture.client.try_stop(&fixture.admin, &until))
}

#[test]
fn a_stop_opens_an_incident_of_at_most_stop_max() {
    let fixture = Fixture::deployed();
    let until = START + STOP_MAX;

    assert_eq!(
        contract_error(fixture.client.try_stop(&fixture.account(), &until)),
        PoolError::Unauthorized
    );
    assert_eq!(stop_refusal(&fixture, START), PoolError::LimitExceeded);
    assert_eq!(stop_refusal(&fixture, until + 1), PoolError::LimitExceeded);

    fixture.client.stop(&fixture.admin, &until);

    fixture.assert_signed_only_by(&fixture.admin, "stop", (fixture.admin.clone(), until));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Stopped {
            until,
            renewal: false,
        })]
    );
    assert_eq!(
        fixture.client.stop_state(),
        Some(StopState {
            until,
            started_at: START,
            renewed: false,
        })
    );
}

#[test]
fn a_stop_holds_until_its_end_and_not_at_it() {
    let fixture = Fixture::deployed();
    let until = START + STOP_MAX;
    fixture.client.stop(&fixture.admin, &until);

    fixture.set_time(until - 1);
    assert_eq!(stop_refusal(&fixture, until + 1), PoolError::LimitExceeded);

    fixture.set_time(until);
    assert_eq!(
        contract_error(fixture.client.try_lift_stop(&fixture.admin)),
        PoolError::WrongState
    );
}

#[test]
fn a_new_incident_waits_the_stop_gap_after_the_last_one_ends() {
    let fixture = Fixture::deployed();
    let until = START + STOP_MAX;
    fixture.client.stop(&fixture.admin, &until);
    let reopen = until + MIN_STOP_GAP;

    fixture.set_time(until);
    assert_eq!(
        stop_refusal(&fixture, until + STOP_MAX),
        PoolError::LimitExceeded
    );
    fixture.set_time(reopen - 1);
    assert_eq!(stop_refusal(&fixture, reopen), PoolError::LimitExceeded);

    fixture.set_time(reopen);
    fixture.client.stop(&fixture.admin, &(reopen + STOP_MAX));

    assert_eq!(
        fixture.client.stop_state(),
        Some(StopState {
            until: reopen + STOP_MAX,
            started_at: reopen,
            renewed: false,
        })
    );
}

#[test]
fn a_longer_timelock_lengthens_the_gap_which_runs_from_a_lift() {
    let fixture = Fixture::deployed();
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    fixture.advance(60);
    fixture.client.lift_stop(&fixture.admin);
    let lifted = fixture.now();
    let timelock = MIN_STOP_GAP + DAY;
    fixture.client.set_timelock(&fixture.admin, &timelock);

    fixture.set_time(lifted + MIN_STOP_GAP);
    assert_eq!(
        stop_refusal(&fixture, lifted + MIN_STOP_GAP + STOP_MAX),
        PoolError::LimitExceeded
    );

    fixture.set_time(lifted + timelock);
    fixture
        .client
        .stop(&fixture.admin, &(lifted + timelock + STOP_MAX));

    assert_eq!(
        fixture.client.stop_state().unwrap().started_at,
        lifted + timelock
    );
}

// At the shortest timelock a fix lands inside the stop that opened with it,
// with no renewal and so no guardian.
#[test]
fn the_first_stop_covers_a_fix_at_the_shortest_timelock() {
    let fixture = Fixture::deployed();
    fixture.propose_successor();
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    let executable_at = START + MIN_TIMELOCK;

    fixture.set_time(executable_at);
    assert_eq!(
        contract_error(fixture.client.try_sweep_fees(&fixture.usdc.address())),
        PoolError::Stopped
    );
    fixture.client.apply_upgrade(&fixture.admin);

    assert_eq!(fixture.client.version(), fixture.text(SUCCESSOR_VERSION));
}

#[test]
fn a_renewal_needs_a_pending_upgrade() {
    let fixture = Fixture::deployed();
    fixture.install_guardian();
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));

    assert_eq!(
        stop_refusal(&fixture, START + STOP_MAX + 1),
        PoolError::LimitExceeded
    );
}

#[test]
fn a_renewal_reaches_the_pending_upgrade_plus_slack() {
    let fixture = Fixture::deployed();
    fixture.install_guardian();
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    fixture.advance(DAY);
    fixture.propose_successor();
    let cap = renewal_cap(&fixture);
    assert_eq!(cap, START + DAY + MIN_TIMELOCK + STOP_RENEWAL_SLACK);

    assert_eq!(stop_refusal(&fixture, cap + 1), PoolError::LimitExceeded);
    assert_eq!(
        stop_refusal(&fixture, START + STOP_MAX),
        PoolError::LimitExceeded
    );

    fixture.client.stop(&fixture.admin, &cap);

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Stopped {
            until: cap,
            renewal: true,
        })]
    );
    assert_eq!(
        fixture.client.stop_state(),
        Some(StopState {
            until: cap,
            started_at: START,
            renewed: true,
        })
    );
    assert!(fixture.client.upgrade_proposal().unwrap().stop_renewed);
}

#[test]
fn an_incident_renews_once() {
    let fixture = Fixture::deployed();
    fixture.install_guardian();
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    fixture.advance(DAY);
    fixture.propose_successor();
    let cap = renewal_cap(&fixture);
    fixture.client.stop(&fixture.admin, &(cap - 1));

    assert_eq!(stop_refusal(&fixture, cap), PoolError::LimitExceeded);
}

#[test]
fn a_re_proposal_gives_no_new_renewal() {
    let fixture = Fixture::deployed();
    fixture.install_guardian();
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    fixture.advance(DAY);
    fixture.propose_successor();
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX + 1));

    fixture.client.cancel_upgrade(&fixture.admin);
    fixture.advance(1);
    fixture.propose_successor();

    assert_eq!(
        stop_refusal(&fixture, renewal_cap(&fixture)),
        PoolError::LimitExceeded
    );
}

#[test]
fn a_proposal_renews_only_one_incident() {
    let fixture = Fixture::deployed();
    fixture.install_guardian();
    // Long enough that the proposal still waits when the next incident opens.
    fixture
        .client
        .set_timelock(&fixture.admin, &(MIN_STOP_GAP + DAY));
    fixture.propose_successor();
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX + 1));
    fixture.client.lift_stop(&fixture.admin);
    fixture.advance(MIN_STOP_GAP + DAY);
    let now = fixture.now();

    fixture.client.stop(&fixture.admin, &(now + HOUR));

    assert_eq!(
        stop_refusal(&fixture, renewal_cap(&fixture)),
        PoolError::LimitExceeded
    );
}

#[test]
fn a_new_proposal_can_renew_a_later_incident() {
    let fixture = Fixture::deployed();
    fixture.install_guardian();
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    fixture.advance(DAY);
    fixture.propose_successor();
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX + 1));
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.cancel_upgrade(&fixture.admin);
    fixture.advance(MIN_STOP_GAP);
    fixture
        .client
        .stop(&fixture.admin, &(fixture.now() + STOP_MAX));
    fixture.advance(DAY);
    fixture.propose_successor();

    fixture.client.stop(&fixture.admin, &renewal_cap(&fixture));

    assert!(fixture.client.stop_state().unwrap().renewed);
}

#[test]
fn applying_the_upgrade_ends_the_stop() {
    let fixture = Fixture::deployed();
    fixture.install_guardian();
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    fixture.advance(DAY);
    fixture.propose_successor();
    let cap = renewal_cap(&fixture);
    fixture.client.stop(&fixture.admin, &cap);
    let executable_at = START + DAY + MIN_TIMELOCK;
    fixture.set_time(executable_at);

    fixture.client.apply_upgrade(&fixture.admin);

    let stopped_until = fixture
        .env
        .as_contract(&fixture.pool, || storage::stopped_until(&fixture.env));
    assert_eq!(stopped_until, executable_at);
}

#[test]
fn lifting_ends_the_incident() {
    let fixture = Fixture::deployed();

    assert_eq!(
        contract_error(fixture.client.try_lift_stop(&fixture.admin)),
        PoolError::WrongState
    );
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    assert_eq!(
        contract_error(fixture.client.try_lift_stop(&fixture.account())),
        PoolError::Unauthorized
    );
    fixture.advance(60);

    fixture.client.lift_stop(&fixture.admin);

    fixture.assert_signed_only_by(&fixture.admin, "lift_stop", (fixture.admin.clone(),));
    assert_eq!(fixture.emitted(), [fixture.event(events::StopLifted {})]);
    assert_eq!(fixture.client.stop_state().unwrap().until, START + 60);
}

#[test]
fn configuration_and_upgrades_run_during_a_pause_and_a_stop() {
    let fixture = Fixture::deployed();
    let admin = &fixture.admin;
    let client = &fixture.client;
    // Proposed a timelock ahead, so the new admin accepts during the stop.
    let new_admin = fixture.account();
    client.propose_admin(admin, &new_admin);
    fixture.set_time(START + MIN_TIMELOCK);
    let now = fixture.now();
    client.stop(admin, &(now + STOP_MAX));
    let token = fixture.issued_token();
    let guardian = fixture.install_guardian();

    client.set_default_fee(admin, &100);
    client.set_fee_account(admin, &fixture.account());
    client.set_fee_authority(admin, &fixture.account());
    client.set_resolver(admin, &fixture.account());
    client.guardian_cancel_resolver(&guardian);
    client.propose_guardian(admin, &fixture.account());
    client.cancel_guardian(admin);
    client.add_token(admin, &token.address(), &Some(token.issuer().address()));
    client.remove_token(admin, &token.address());
    client.set_timelock(admin, &(MIN_TIMELOCK + 1));
    fixture.propose_successor();
    client.guardian_cancel_upgrade(&guardian);
    fixture.propose_successor();
    client.cancel_upgrade(admin);
    client.accept_admin(&new_admin);
    client.propose_admin(&new_admin, &fixture.account());
    client.guardian_cancel_admin(&guardian);
    let fee_authority = client.config().fee_authority;
    client.grant_fee(
        &fee_authority,
        &fixture.account(),
        &fixture.hash(),
        &0,
        &(now + 1),
    );

    assert!(client.config().entries_paused);
    assert_eq!(client.stop_state().unwrap().until, now + STOP_MAX);
    // The guardian lifts a stop once the admin has renewed it.
    client.propose_upgrade(&new_admin, &fixture.hash(), &fixture.text("next"));
    client.stop(&new_admin, &renewal_cap(&fixture));
    client.guardian_lift_stop(&guardian);
    assert_eq!(client.stop_state().unwrap().until, now);
}
