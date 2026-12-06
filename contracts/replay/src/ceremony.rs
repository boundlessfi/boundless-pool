// SPDX-License-Identifier: MIT
use core::fmt::Debug;

use boundless_pool::testutils::fixtures::{account, Fixture};
use boundless_pool::types::PoolConfig;
use soroban_sdk::testutils::IssuerFlags;
use soroban_sdk::{Address, BytesN, Env, InvokeError, String};

use crate::entries::{self, Entries};
use crate::events_v1_8_0::PendingUpgrade;
use crate::mainnet::{release_wasm, Replay, POOL_LABEL};

/// The error a refused call returned, whichever contract's error type it is.
pub fn refusal<T: Debug, C: Debug, E: Debug>(
    outcome: Result<Result<T, C>, Result<E, InvokeError>>,
) -> E {
    match outcome {
        Err(Ok(error)) => error,
        other => panic!("expected a contract error, got {other:?}"),
    }
}

impl Replay {
    /// The capture, drained, and its 1.8.0 entries, which stand for a capture
    /// taken after the drain on chain.
    pub fn drained() -> (Replay, Entries) {
        let replay = Replay::load();
        replay.drain();
        replay.assert_drained();
        let drained = entries::of(&replay.env, &replay.events);
        (replay, drained)
    }

    /// Ceremony 2: the proposal through 1.8.0's own `propose_upgrade`.
    pub fn propose_through_events(&self, wasm: &[u8], label: &str) -> PendingUpgrade {
        let hash = self.env.deployer().upload_contract_wasm(wasm);
        let label = String::from_str(&self.env, label);
        let v1 = self.events_v1();
        self.signed(
            &self.admin,
            &self.events,
            "propose_upgrade",
            (hash.clone(), label.clone()),
            || v1.propose_upgrade(&hash, &label),
        );
        v1.get_pending_upgrade().unwrap()
    }

    /// Ceremony 3, at the first ledger 1.8.0's timelock allows.
    pub fn apply_through_events(&self, pending: &PendingUpgrade) {
        self.go_to_ledger(pending.available_at_ledger);
        let v1 = self.events_v1();
        self.signed(&self.admin, &self.events, "apply_upgrade", (), || {
            v1.apply_upgrade();
        });
    }

    pub fn upgraded() -> (Replay, Entries) {
        let (replay, drained) = Replay::drained();
        let pending = replay.propose_through_events(&release_wasm(), POOL_LABEL);
        replay.apply_through_events(&pending);
        (replay, drained)
    }

    /// Ceremony 4.
    pub fn init(&self) {
        let config = self.config();
        let pool = self.pool();
        self.signed(
            &self.admin,
            &self.events,
            "init_from_events_v1",
            (config.clone(),),
            || pool.init_from_events_v1(&config),
        );
    }

    pub fn initialized() -> (Replay, Entries) {
        let (replay, drained) = Replay::upgraded();
        replay.init();
        (replay, drained)
    }

    /// Ceremony 5.
    pub fn unpause(&self) {
        let pool = self.pool();
        self.signed(
            &self.admin,
            &self.events,
            "unpause",
            (self.admin.clone(),),
            || pool.unpause(&self.admin),
        );
    }

    /// An upgrade through pool v1's own `propose_upgrade` and `apply_upgrade`,
    /// signed by `admin`, once the timelock in force has passed.
    pub fn upgrade_through_pool(&self, admin: &Address, wasm_hash: &BytesN<32>, label: &str) {
        let pool = self.pool();
        let label = String::from_str(&self.env, label);
        self.signed(
            admin,
            &self.events,
            "propose_upgrade",
            (admin.clone(), wasm_hash.clone(), label.clone()),
            || pool.propose_upgrade(admin, wasm_hash, &label),
        );
        self.go_to_time(pool.upgrade_proposal().unwrap().executable_at);
        self.signed(
            admin,
            &self.events,
            "apply_upgrade",
            (admin.clone(),),
            || pool.apply_upgrade(admin),
        );
    }

    /// A fixture over the upgraded address that pays in a fresh token, which
    /// the admin registers once pool v1 is initialized.
    pub fn fixture(&self) -> Fixture {
        attach(&self.env, &self.events, &self.config())
    }
}

pub fn attach(env: &Env, events: &Address, config: &PoolConfig) -> Fixture {
    let token = env.register_stellar_asset_contract_v2(account(env));
    token.issuer().set_flag(IssuerFlags::RevocableFlag);
    let fixture = Fixture::attach(env.clone(), events.clone(), config, token);
    if fixture.client.try_config().is_ok() {
        fixture.client.add_token(
            &config.admin,
            &fixture.usdc.address(),
            &Some(fixture.usdc_issuer()),
        );
    }
    fixture
}
