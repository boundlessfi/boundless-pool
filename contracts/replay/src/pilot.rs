// SPDX-License-Identifier: MIT
use soroban_sdk::Address;

use crate::entries::{self, pool_entries};
use crate::events_v1_8_0;
use crate::mainnet::{release_wasm, Replay, POOL_LABEL, PROFILE};

impl Replay {
    /// The pilot: a fresh instance of the 1.8.0 Wasm under the same admin and
    /// fee account, paused as the canonical address is before its upgrade.
    fn pilot(&self) -> Replay {
        let env = &self.env;
        let args = (
            self.admin.clone(),
            self.fee_account.clone(),
            self.fee_bps,
            Address::from_str(env, PROFILE),
        );
        let pilot = Replay {
            events: env.register(events_v1_8_0::WASM, args),
            ..self.clone()
        };
        let v1 = pilot.events_v1();
        pilot.signed(&pilot.admin, &pilot.events, "pause", (), || v1.pause());
        pilot
    }
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn the_canonical_address_initializes_exactly_like_a_fresh_pilot() {
    let (canonical, _) = Replay::drained();
    let pilot = canonical.pilot();
    let wasm = release_wasm();

    let pending = canonical.propose_through_events(&wasm, POOL_LABEL);
    let pilot_pending = pilot.propose_through_events(&wasm, POOL_LABEL);
    assert_eq!(
        pending.available_at_ledger,
        pilot_pending.available_at_ledger
    );
    canonical.apply_through_events(&pending);
    pilot.apply_through_events(&pilot_pending);
    canonical.init();
    pilot.init();

    let state = |replay: &Replay| pool_entries(&entries::of(&replay.env, &replay.events));
    assert_eq!(state(&canonical), state(&pilot));
    assert_eq!(canonical.pool().config(), pilot.pool().config());
}
