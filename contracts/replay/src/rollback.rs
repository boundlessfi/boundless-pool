// SPDX-License-Identifier: MIT
use boundless_pool::errors::PoolError;
use boundless_pool::limits::EVENTS_V1_8_0_WASM_HASH;
use boundless_pool::testutils::fixtures::account;
use boundless_pool::types::PoolTerms;
use soroban_sdk::{Env, Executable, String};

use crate::ceremony::refusal;
use crate::entries;
use crate::events_v1_8_0;
use crate::mainnet::{release_wasm, Replay, POOL_LABEL};

const ROLLBACK_LABEL: &str = "1.8.0";

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn an_unfunded_pool_v1_rolls_back_to_a_paused_1_8_0_that_reads_every_event() {
    let (replay, _) = Replay::drained();
    let views = replay.views();
    let pending = replay.propose_through_events(&release_wasm(), POOL_LABEL);
    replay.apply_through_events(&pending);
    replay.init();

    replay.upgrade_through_pool(&replay.admin, &replay.events_code, ROLLBACK_LABEL);

    assert_eq!(
        replay.events.executable(),
        Some(Executable::Wasm(replay.events_code.clone()))
    );
    let v1 = replay.events_v1();
    assert!(v1.is_paused());
    assert_eq!(v1.get_admin(), replay.admin);
    assert_eq!(replay.views(), views);
    // 1.8.0 reads the Version its own apply wrote, so clients tell the code by
    // its Wasm hash (spec section 12.5).
    assert_eq!(v1.version(), String::from_str(&replay.env, POOL_LABEL));

    // Going forward again lands on pool v1 as it was left, already set up.
    let pending = replay.propose_through_events(&release_wasm(), POOL_LABEL);
    replay.apply_through_events(&pending);
    let config = replay.pool().config();
    assert_eq!(config.admin, replay.admin);
    assert!(config.entries_paused);
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn a_rollback_after_an_admin_change_hands_1_8_0_the_new_admin() {
    let (replay, _) = Replay::initialized();
    let pool = replay.pool();
    let admin = account(&replay.env);
    pool.propose_admin(&replay.admin, &admin);
    // A new admin accepts one timelock in force after the proposal.
    replay.go_to_time(replay.now() + pool.timelock());
    replay.signed(
        &admin,
        &replay.events,
        "accept_admin",
        (admin.clone(),),
        || pool.accept_admin(&admin),
    );

    replay.upgrade_through_pool(&admin, &replay.events_code, ROLLBACK_LABEL);

    let v1 = replay.events_v1();
    assert_eq!(v1.get_admin(), admin);
    replay.signed(&admin, &replay.events, "unpause", (), || v1.unpause());
    assert!(!v1.is_paused());
}

// The hash pool v1 refuses once a pool is funded is the 1.8.0 Wasm this
// address runs before the upgrade.
#[test]
fn pool_v1_refuses_the_hash_of_the_1_8_0_fixture() {
    let env = Env::default();
    let events_code = env.deployer().upload_contract_wasm(events_v1_8_0::WASM);
    assert_eq!(events_code.to_array(), EVENTS_V1_8_0_WASM_HASH);
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn a_rollback_to_1_8_0_is_refused_once_a_pool_is_funded() {
    let (replay, drained) = Replay::drained();
    let pending = replay.propose_through_events(&release_wasm(), POOL_LABEL);
    replay.apply_through_events(&pending);
    replay.init();
    replay.unpause();
    let pool = replay.pool();
    let label = String::from_str(&replay.env, ROLLBACK_LABEL);
    let code = &replay.events_code;
    pool.propose_upgrade(&replay.admin, code, &label);
    let usdc = replay.usdc();
    let fixture = replay.fixture();
    let owner = replay.usdc_holder(2_000);
    let terms = PoolTerms {
        token: usdc.clone(),
        ..fixture.terms()
    };
    let pid = fixture.client.create_pool(&owner, &fixture.hash(), &terms);
    fixture.client.fund(&pid, &fixture.hash(), &owner, &1_000);
    let held = replay.balance(&usdc);
    assert!(held >= replay.listed_surplus(&usdc) + 1_000);

    // The proposal made before the fund can't be applied after it, nor can
    // 1.8.0 be proposed again.
    replay.go_to_time(pool.upgrade_proposal().unwrap().executable_at);
    assert_eq!(
        refusal(pool.try_apply_upgrade(&replay.admin)),
        PoolError::UpgradeNotAllowed
    );
    pool.cancel_upgrade(&replay.admin);
    assert_eq!(
        refusal(pool.try_propose_upgrade(&replay.admin, code, &label)),
        PoolError::UpgradeNotAllowed
    );

    // Pool v1 stays, with the money where it pays it out, and 1.8.0's entries
    // as the drain left them.
    let pool_code = replay
        .env
        .deployer()
        .upload_contract_wasm(release_wasm().as_slice());
    assert_eq!(
        replay.events.executable(),
        Some(Executable::Wasm(pool_code))
    );
    assert_eq!(fixture.client.get_pool(&pid).unwrap().owner_funded, 1_000);
    assert_eq!(replay.balance(&usdc), held);
    let after = entries::of(&replay.env, &replay.events);
    entries::assert_legacy_kept(&drained, &after, &["Version"]);
}
