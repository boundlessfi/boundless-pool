// SPDX-License-Identifier: MIT
use crate::errors::PoolError;
use crate::limits::{PRE_INIT_TIMELOCK, UPGRADE_APPLY_WINDOW, VERSION};
use crate::testutils::fixtures::{contract_error, Fixture, START, SUCCESSOR_VERSION};
use crate::testutils::pre_init::assert_every_entrypoint_but_version_and_upgrades_needs_init;
use crate::types::UpgradeProposal;

#[test]
fn every_entrypoint_but_version_and_upgrades_needs_init() {
    assert_every_entrypoint_but_version_and_upgrades_needs_init(&Fixture::upgraded_from_events());
}

#[test]
fn version_and_proposal_reads_work_before_init() {
    let fixture = Fixture::upgraded_from_events();

    assert_eq!(fixture.client.version(), fixture.text(VERSION));
    assert_eq!(fixture.client.upgrade_proposal(), None);
}

#[test]
fn upgrades_before_init_run_on_the_stored_admin_and_pre_init_timelock() {
    let fixture = Fixture::upgraded_from_events();

    let wasm_hash = fixture.propose_successor();

    fixture.assert_signed_only_by(
        &fixture.admin,
        "propose_upgrade",
        (
            fixture.admin.clone(),
            wasm_hash.clone(),
            fixture.text(SUCCESSOR_VERSION),
        ),
    );
    let executable_at = START + PRE_INIT_TIMELOCK;
    assert_eq!(
        fixture.client.upgrade_proposal(),
        Some(UpgradeProposal {
            wasm_hash,
            version: fixture.text(SUCCESSOR_VERSION),
            proposed_at: START,
            executable_at,
            expires_at: executable_at + UPGRADE_APPLY_WINDOW,
            stop_renewed: false,
        })
    );

    fixture.set_time(executable_at - 1);
    assert_eq!(
        contract_error(fixture.client.try_apply_upgrade(&fixture.admin)),
        PoolError::TooEarly
    );

    fixture.set_time(executable_at);
    fixture.client.apply_upgrade(&fixture.admin);
    assert_eq!(fixture.client.version(), fixture.text(SUCCESSOR_VERSION));
}

#[test]
fn upgrades_before_init_refuse_another_signer() {
    let fixture = Fixture::upgraded_from_events();
    let stranger = fixture.account();

    assert_eq!(
        contract_error(fixture.client.try_propose_upgrade(
            &stranger,
            &fixture.hash(),
            &fixture.text(SUCCESSOR_VERSION)
        )),
        PoolError::Unauthorized
    );
    fixture.propose_successor();
    assert_eq!(
        contract_error(fixture.client.try_cancel_upgrade(&stranger)),
        PoolError::Unauthorized
    );
    fixture.set_time(START + PRE_INIT_TIMELOCK);
    assert_eq!(
        contract_error(fixture.client.try_apply_upgrade(&stranger)),
        PoolError::Unauthorized
    );
}

#[test]
fn a_pre_init_proposal_can_be_cancelled() {
    let fixture = Fixture::upgraded_from_events();
    fixture.propose_successor();

    fixture.client.cancel_upgrade(&fixture.admin);

    fixture.assert_signed_only_by(&fixture.admin, "cancel_upgrade", (fixture.admin.clone(),));
    assert_eq!(fixture.client.upgrade_proposal(), None);
    fixture.client.init_from_events_v1(&fixture.config());
}
