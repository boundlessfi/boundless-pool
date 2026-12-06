// SPDX-License-Identifier: MIT
use crate::errors::PoolError;
use crate::events;
use crate::limits::{MIN_TIMELOCK, STOP_MAX, STOP_RENEWAL_SLACK};
use crate::testutils::fixtures::{contract_error, Fixture, START, SUCCESSOR_VERSION};
use crate::types::StopState;

// The admin alone stops, renews the stop to its cap while an upgrade is
// pending, lifts it and applies the upgrade.
#[test]
fn the_stop_and_upgrade_sequence() {
    let fixture = Fixture::deployed();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let wasm_hash = fixture.propose_successor();
    let executable_at = START + MIN_TIMELOCK;
    let cap = executable_at + STOP_RENEWAL_SLACK;
    client.stop(admin, &(START + STOP_MAX));

    assert_eq!(
        contract_error(client.try_stop(admin, &(cap + 1))),
        PoolError::LimitExceeded
    );
    client.stop(admin, &cap);
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Stopped {
            until: cap,
            renewal: true,
        })]
    );
    assert_eq!(
        client.stop_state(),
        Some(StopState {
            until: cap,
            started_at: START,
            renewed: true,
        })
    );

    fixture.set_time(executable_at);
    client.lift_stop(admin);
    assert_eq!(fixture.emitted(), [fixture.event(events::StopLifted {})]);
    assert_eq!(client.stop_state().unwrap().until, executable_at);

    client.apply_upgrade(admin);
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::UpgradeCompleted {
            wasm_hash,
            version: fixture.text(SUCCESSOR_VERSION),
        })]
    );
    assert_eq!(client.version(), fixture.text(SUCCESSOR_VERSION));
}

// A new Resolver is in force as soon as it is set, and a new admin accepts in
// the ledger it was proposed in.
#[test]
fn role_changes_take_effect_at_once() {
    let fixture = Fixture::deployed();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let resolver = fixture.account();
    let new_admin = fixture.account();

    client.set_resolver(admin, &resolver);
    assert_eq!(client.config().resolver, resolver);

    client.propose_admin(admin, &new_admin);
    client.accept_admin(&new_admin);
    assert_eq!(client.config().admin, new_admin);
    assert_eq!(client.admin_pending(), None);
}
