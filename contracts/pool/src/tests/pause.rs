// SPDX-License-Identifier: MIT
use crate::errors::PoolError;
use crate::events;
use crate::testutils::fixtures::{contract_error, Fixture};

#[test]
fn entries_start_paused_and_unpause_once() {
    let fixture = Fixture::deployed();

    assert_eq!(
        contract_error(fixture.client.try_pause_entries(&fixture.admin)),
        PoolError::WrongState
    );
    assert_eq!(
        contract_error(fixture.client.try_unpause(&fixture.account())),
        PoolError::Unauthorized
    );

    fixture.client.unpause(&fixture.admin);

    fixture.assert_signed_only_by(&fixture.admin, "unpause", (fixture.admin.clone(),));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::EntriesUnpaused {})]
    );
    assert!(!fixture.client.config().entries_paused);
    assert_eq!(
        contract_error(fixture.client.try_unpause(&fixture.admin)),
        PoolError::WrongState
    );
}

#[test]
fn entries_pause_again() {
    let fixture = Fixture::deployed();
    fixture.client.unpause(&fixture.admin);

    assert_eq!(
        contract_error(fixture.client.try_pause_entries(&fixture.account())),
        PoolError::Unauthorized
    );

    fixture.client.pause_entries(&fixture.admin);

    fixture.assert_signed_only_by(&fixture.admin, "pause_entries", (fixture.admin.clone(),));
    assert_eq!(fixture.emitted(), [fixture.event(events::EntriesPaused {})]);
    assert!(fixture.client.config().entries_paused);
}
