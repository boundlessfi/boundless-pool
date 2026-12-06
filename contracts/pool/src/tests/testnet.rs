// SPDX-License-Identifier: MIT
//! Checks of the `testnet` build, which `cargo test` on the mainnet build
//! leaves out. Run with `cargo test --locked -p boundless-pool --features
//! testnet`.

use soroban_sdk::{BytesN, Env, TryFromVal, Val};

use crate::errors::PoolError;
use crate::limits::{EVENTS_V2_1_0_WASM_HASH, MIN_TIMELOCK};
use crate::storage::PoolKey;
use crate::testutils::fixtures::{contract_error, Fixture, START};

fn stored<T: TryFromVal<Env, Val>>(fixture: &Fixture, key: PoolKey) -> Option<T> {
    fixture
        .env
        .as_contract(&fixture.pool, || fixture.env.storage().instance().get(&key))
}

// The testnet events contract ran 2.1.0 before pool v1, and 2.1.0 can't see a
// pool either, so once a pool is funded the testnet build refuses its Wasm as
// both builds refuse 1.8.0's.
#[test]
fn events_2_1_0_is_refused_once_a_pool_is_funded() {
    let fixture = Fixture::unpaused();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let mut hash = [0u8; 32];
    let hex = b"c742cb96e0a92f10241ce3d35cd21b09b2f382fc4f4696a1b5fac290d1b9cd38";
    for (byte, pair) in hash.iter_mut().zip(hex.chunks(2)) {
        let digit = |c: u8| (c as char).to_digit(16).unwrap() as u8;
        *byte = digit(pair[0]) << 4 | digit(pair[1]);
    }
    assert_eq!(EVENTS_V2_1_0_WASM_HASH, hash);
    let events = BytesN::from_array(&fixture.env, &hash);
    let label = fixture.text("2.1.0");
    client.propose_upgrade(admin, &events, &label);

    let owner = fixture.holder(2_050);
    let pid = fixture.create(&owner, &fixture.terms());
    fixture.fund(&pid, &owner, 1_000);
    assert_eq!(stored(&fixture, PoolKey::Funded), Some(true));
    fixture.set_time(START + MIN_TIMELOCK);
    assert_eq!(
        contract_error(client.try_apply_upgrade(admin)),
        PoolError::UpgradeNotAllowed
    );
    assert_eq!(client.upgrade_proposal().unwrap().wasm_hash, events);
    client.cancel_upgrade(admin);
    assert_eq!(
        contract_error(client.try_propose_upgrade(admin, &events, &label)),
        PoolError::UpgradeNotAllowed
    );
    assert_eq!(client.upgrade_proposal(), None);
}
