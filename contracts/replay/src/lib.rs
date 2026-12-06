// SPDX-License-Identifier: MIT
#![cfg(test)]

mod events_v1_8_0 {
    soroban_sdk::contractimport!(file = "fixtures/mainnet-events-1.8.0.wasm");
}

mod ceremony;
mod drain;
mod entries;
mod mainnet;
mod next;
mod pilot;
mod previous;
mod rollback;
mod suite;
mod upgrade;
