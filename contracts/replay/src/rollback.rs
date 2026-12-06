// SPDX-License-Identifier: MIT
use boundless_pool::testutils::fixtures::account;
use boundless_pool::types::PoolTerms;
use soroban_sdk::{Executable, String};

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

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn a_rollback_after_a_fund_leaves_the_money_where_1_8_0_cannot_see_it() {
    let (replay, _) = Replay::drained();
    let views = replay.views();
    let pending = replay.propose_through_events(&release_wasm(), POOL_LABEL);
    replay.apply_through_events(&pending);
    replay.init();
    replay.unpause();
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

    replay.upgrade_through_pool(&replay.admin, &replay.events_code, ROLLBACK_LABEL);

    // The pool's money stays at the address, and 1.8.0 neither books it nor
    // knows an event that could pay it out.
    assert_eq!(replay.balance(&usdc), held);
    assert_eq!(replay.books(&usdc), 0);
    assert_eq!(replay.views(), views);
}
