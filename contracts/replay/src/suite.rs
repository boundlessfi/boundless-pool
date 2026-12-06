// SPDX-License-Identifier: MIT
use boundless_pool::testutils::props::check_random_call_sequences;
use soroban_sdk::testutils::{BytesN as _, EnvTestConfig};
use soroban_sdk::{BytesN, Env};

use crate::ceremony::attach;
use crate::entries;
use crate::mainnet::Replay;

const CASES: u32 = 256;

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn every_invariant_holds_after_every_step_on_the_upgraded_address() {
    let (replay, drained) = Replay::initialized();
    replay.unpause();
    let upgraded = replay.env.to_snapshot();

    check_random_call_sequences(
        CASES,
        || {
            let mut env = Env::from_snapshot(upgraded.clone());
            env.set_config(EnvTestConfig {
                capture_snapshot_at_drop: false,
            });
            // Each Env seeds its PRNG alike, and recorded auths draw their
            // nonces from it, so a copy would reuse the nonces already spent.
            let seed: BytesN<32> = BytesN::random(&env);
            env.host().set_base_prng_seed(seed.to_array()).unwrap();
            let case = replay.in_env(env);
            attach(&case.env, &case.events, &case.config())
        },
        |fixture| {
            let case = replay.in_env(fixture.env.clone());
            let after = entries::of(&case.env, &case.events);
            // The sequence may rotate the admin, the one 1.8.0 key pool v1
            // writes, with the same type.
            entries::assert_legacy_kept(&drained, &after, &["Version", "Admin"]);
            case.assert_balances_are_the_listed_surplus();
        },
    );
}
