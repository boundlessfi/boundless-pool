// SPDX-License-Identifier: MIT
use soroban_sdk::testutils::EnvTestConfig;
use soroban_sdk::Env;

use crate::testutils::fixtures::Fixture;
use crate::testutils::props::check_random_call_sequences;

#[test]
fn every_invariant_holds_after_every_step() {
    check_random_call_sequences(
        256,
        || {
            Fixture::unpaused_in(Env::new_with_config(EnvTestConfig {
                capture_snapshot_at_drop: false,
            }))
        },
        |_| {},
    );
}
