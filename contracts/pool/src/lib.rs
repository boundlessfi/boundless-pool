// SPDX-License-Identifier: MIT
#![no_std]

mod access;
pub mod address;
mod awards;
mod cancel;
mod configuration;
mod deadlines;
pub mod errors;
mod events;
mod fees;
mod funding;
mod governance;
mod init;
pub mod limits;
mod math;
mod pause;
mod payout;
mod pools;
mod releases;
mod requests;
mod settlements;
mod stop;
pub mod storage;
mod transfer;
pub mod types;
mod upgrade;
#[cfg(feature = "upgrade-test")]
mod upgrade_test;
mod withdrawals;

#[cfg(any(test, feature = "testutils"))]
extern crate std;

#[cfg(all(test, not(any(feature = "testnet", feature = "upgrade-test"))))]
mod tests;

// The checks of the testnet build, run with `--features testnet`.
#[cfg(all(test, feature = "testnet", not(feature = "upgrade-test")))]
#[path = "tests/testnet.rs"]
mod testnet_tests;

#[cfg(any(test, feature = "testutils"))]
pub mod testutils;

use soroban_sdk::{contract, contractimpl, contractmeta, Address, BytesN, Env, String, Vec};

use crate::errors::PoolError;
use crate::limits::VERSION;
use crate::types::{
    AdminProposal, Award, AwardItem, ConfigView, Contribution, Ground, GuardianPending, Pool,
    PoolConfig, PoolTerms, RefundItem, ReleaseEntry, ResolverPending, Settlement, SettlementAction,
    StopState, TimelockChange, TokenInfo, UpgradeProposal,
};

contractmeta!(key = "version", val = env!("CARGO_PKG_VERSION"));
contractmeta!(key = "description", val = env!("CARGO_PKG_DESCRIPTION"));
contractmeta!(key = "license", val = env!("CARGO_PKG_LICENSE"));
contractmeta!(
    key = "source_repo",
    val = "github:boundlessfi/boundless-pool"
);
contractmeta!(key = "home_domain", val = "boundlessfi.xyz");
// SEP-58: the flags a verifier passes to `stellar contract build`, one per
// `bldopt` entry.
contractmeta!(key = "bldopt", val = "--locked");

// A testnet build says so, and how to rebuild it, so it can't pass for the
// mainnet Wasm. The mainnet build's meta is unchanged. Its own module, since
// the macro names an entry after its key and `bldopt` appears twice.
#[cfg(feature = "testnet")]
mod testnet_meta {
    soroban_sdk::contractmeta!(key = "bldopt", val = "--features=testnet");
    soroban_sdk::contractmeta!(key = "network", val = "testnet");
}

#[contract]
pub struct PoolContract;

#[contractimpl]
impl PoolContract {
    pub fn __constructor(env: Env, config: PoolConfig) -> Result<(), PoolError> {
        init::deploy(&env, config)
    }

    pub fn init_from_events_v1(env: Env, config: PoolConfig) -> Result<(), PoolError> {
        init::from_events_v1(&env, config)
    }

    pub fn propose_admin(env: Env, admin: Address, new_admin: Address) -> Result<(), PoolError> {
        configuration::propose_admin(&env, admin, new_admin)
    }

    pub fn accept_admin(env: Env, new_admin: Address) -> Result<(), PoolError> {
        configuration::accept_admin(&env, new_admin)
    }

    pub fn set_default_fee(env: Env, admin: Address, fee_bps: u32) -> Result<(), PoolError> {
        configuration::set_default_fee(&env, admin, fee_bps)
    }

    pub fn set_fee_account(env: Env, admin: Address, account: Address) -> Result<(), PoolError> {
        configuration::set_fee_account(&env, admin, account)
    }

    pub fn set_fee_authority(
        env: Env,
        admin: Address,
        authority: Address,
    ) -> Result<(), PoolError> {
        configuration::set_fee_authority(&env, admin, authority)
    }

    pub fn grant_fee(
        env: Env,
        fee_authority: Address,
        owner: Address,
        pool_id: BytesN<32>,
        fee_bps: u32,
        expires_at: u64,
    ) -> Result<(), PoolError> {
        configuration::grant_fee(&env, fee_authority, owner, pool_id, fee_bps, expires_at)
    }

    pub fn set_resolver(env: Env, admin: Address, resolver: Address) -> Result<(), PoolError> {
        configuration::set_resolver(&env, admin, resolver)
    }

    pub fn propose_guardian(env: Env, admin: Address, guardian: Address) -> Result<(), PoolError> {
        governance::propose_guardian(&env, admin, guardian)
    }

    pub fn cancel_guardian(env: Env, admin: Address) -> Result<(), PoolError> {
        governance::cancel_guardian(&env, admin)
    }

    pub fn guardian_cancel_upgrade(env: Env, guardian: Address) -> Result<(), PoolError> {
        upgrade::guardian_cancel(&env, guardian)
    }

    pub fn guardian_lift_stop(env: Env, guardian: Address) -> Result<(), PoolError> {
        stop::guardian_lift(&env, guardian)
    }

    pub fn guardian_cancel_admin(env: Env, guardian: Address) -> Result<(), PoolError> {
        governance::cancel_admin(&env, guardian)
    }

    pub fn guardian_cancel_resolver(env: Env, guardian: Address) -> Result<(), PoolError> {
        governance::cancel_resolver(&env, guardian)
    }

    pub fn add_token(
        env: Env,
        admin: Address,
        token: Address,
        issuer: Option<Address>,
    ) -> Result<(), PoolError> {
        configuration::add_token(&env, admin, token, issuer)
    }

    pub fn remove_token(env: Env, admin: Address, token: Address) -> Result<(), PoolError> {
        configuration::remove_token(&env, admin, token)
    }

    pub fn pause_entries(env: Env, admin: Address) -> Result<(), PoolError> {
        pause::pause_entries(&env, admin)
    }

    pub fn unpause(env: Env, admin: Address) -> Result<(), PoolError> {
        pause::unpause(&env, admin)
    }

    pub fn stop(env: Env, admin: Address, until: u64) -> Result<(), PoolError> {
        stop::hold(&env, admin, until)
    }

    pub fn lift_stop(env: Env, admin: Address) -> Result<(), PoolError> {
        stop::lift(&env, admin)
    }

    pub fn set_timelock(env: Env, admin: Address, secs: u64) -> Result<(), PoolError> {
        upgrade::set_timelock(&env, admin, secs)
    }

    pub fn propose_upgrade(
        env: Env,
        admin: Address,
        wasm_hash: BytesN<32>,
        version: String,
    ) -> Result<(), PoolError> {
        upgrade::propose(&env, admin, wasm_hash, version)
    }

    pub fn cancel_upgrade(env: Env, admin: Address) -> Result<(), PoolError> {
        upgrade::cancel(&env, admin)
    }

    pub fn apply_upgrade(env: Env, admin: Address) -> Result<(), PoolError> {
        upgrade::apply(&env, admin)
    }

    pub fn renounce_upgrades(env: Env, admin: Address) -> Result<(), PoolError> {
        upgrade::renounce(&env, admin)
    }

    pub fn create_pool(
        env: Env,
        owner: Address,
        pool_id: BytesN<32>,
        terms: PoolTerms,
    ) -> Result<BytesN<32>, PoolError> {
        pools::create(&env, owner, pool_id, terms)
    }

    pub fn fund(
        env: Env,
        pid: BytesN<32>,
        contribution: BytesN<32>,
        from: Address,
        amount: i128,
    ) -> Result<(), PoolError> {
        funding::fund(&env, pid, contribution, from, amount)
    }

    pub fn extend_settle_by(
        env: Env,
        by: Address,
        pid: BytesN<32>,
        to: u64,
    ) -> Result<(), PoolError> {
        deadlines::extend_settle_by(&env, by, pid, to)
    }

    pub fn extend_goal_by(
        env: Env,
        resolver: Address,
        pid: BytesN<32>,
        to: u64,
    ) -> Result<(), PoolError> {
        deadlines::extend_goal_by(&env, resolver, pid, to)
    }

    pub fn withdraw(env: Env, pid: BytesN<32>, amount: i128) -> Result<(), PoolError> {
        withdrawals::withdraw(&env, pid, amount)
    }

    pub fn withdraw_contribution(
        env: Env,
        pid: BytesN<32>,
        from: Address,
        contribution: BytesN<32>,
    ) -> Result<(), PoolError> {
        withdrawals::withdraw_contribution(&env, pid, from, contribution)
    }

    pub fn set_manager(
        env: Env,
        pid: BytesN<32>,
        manager: Option<Address>,
        allowance: i128,
    ) -> Result<(), PoolError> {
        pools::set_manager(&env, pid, manager, allowance)
    }

    pub fn cancel(env: Env, pid: BytesN<32>) -> Result<(), PoolError> {
        cancel::cancel(&env, pid)
    }

    pub fn refund(env: Env, pid: BytesN<32>, items: Vec<RefundItem>) -> Result<(), PoolError> {
        cancel::refund(&env, pid, items)
    }

    pub fn claim_residual(env: Env, pid: BytesN<32>) -> Result<(), PoolError> {
        cancel::claim_residual(&env, pid)
    }

    pub fn sweep_fees(env: Env, token: Address) -> Result<(), PoolError> {
        fees::sweep(&env, token)
    }

    pub fn award(
        env: Env,
        by: Address,
        pid: BytesN<32>,
        items: Vec<AwardItem>,
    ) -> Result<(), PoolError> {
        awards::award(&env, by, pid, items)
    }

    pub fn raise(
        env: Env,
        by: Address,
        pid: BytesN<32>,
        award: BytesN<32>,
        amount: i128,
    ) -> Result<(), PoolError> {
        awards::raise(&env, by, pid, award, amount)
    }

    pub fn reduce(
        env: Env,
        pid: BytesN<32>,
        award: BytesN<32>,
        amount: i128,
    ) -> Result<(), PoolError> {
        awards::reduce(&env, pid, award, amount)
    }

    pub fn release(
        env: Env,
        by: Address,
        pid: BytesN<32>,
        award: BytesN<32>,
        release: BytesN<32>,
        amount: i128,
        expected_released: i128,
    ) -> Result<(), PoolError> {
        releases::release(&env, by, pid, award, release, amount, expected_released)
    }

    pub fn approve_release(
        env: Env,
        resolver: Address,
        pid: BytesN<32>,
        award: BytesN<32>,
        release: BytesN<32>,
    ) -> Result<(), PoolError> {
        releases::approve_release(&env, resolver, pid, award, release)
    }

    pub fn schedule(
        env: Env,
        by: Address,
        pid: BytesN<32>,
        award: BytesN<32>,
        release: BytesN<32>,
        amount: i128,
        not_before: u64,
    ) -> Result<(), PoolError> {
        releases::schedule(&env, by, pid, award, release, amount, not_before)
    }

    pub fn execute(
        env: Env,
        pid: BytesN<32>,
        award: BytesN<32>,
        release: BytesN<32>,
    ) -> Result<(), PoolError> {
        releases::execute(&env, pid, award, release)
    }

    pub fn cancel_scheduled(
        env: Env,
        pid: BytesN<32>,
        award: BytesN<32>,
        release: BytesN<32>,
    ) -> Result<(), PoolError> {
        releases::cancel_scheduled(&env, pid, award, release)
    }

    pub fn request_payment(
        env: Env,
        pid: BytesN<32>,
        award: BytesN<32>,
        release: BytesN<32>,
        amount: i128,
    ) -> Result<(), PoolError> {
        requests::request_payment(&env, pid, award, release, amount)
    }

    pub fn approve_request(
        env: Env,
        pid: BytesN<32>,
        award: BytesN<32>,
        release: BytesN<32>,
    ) -> Result<(), PoolError> {
        requests::approve_request(&env, pid, award, release)
    }

    pub fn dispute(
        env: Env,
        pid: BytesN<32>,
        award: BytesN<32>,
        release: BytesN<32>,
    ) -> Result<(), PoolError> {
        requests::dispute(&env, pid, award, release)
    }

    pub fn expire(env: Env, pid: BytesN<32>, award: BytesN<32>) -> Result<(), PoolError> {
        awards::expire(&env, pid, award)
    }

    pub fn claim(env: Env, pid: BytesN<32>, award: BytesN<32>) -> Result<(), PoolError> {
        payout::claim(&env, pid, award)
    }

    pub fn request_settlement(env: Env, pid: BytesN<32>) -> Result<(), PoolError> {
        settlements::request(&env, pid)
    }

    pub fn decline_settlement_request(
        env: Env,
        resolver: Address,
        pid: BytesN<32>,
    ) -> Result<(), PoolError> {
        settlements::decline(&env, resolver, pid)
    }

    pub fn propose_settlement(
        env: Env,
        resolver: Address,
        pid: BytesN<32>,
        settlement: BytesN<32>,
        ground: Ground,
        actions_hash: BytesN<32>,
    ) -> Result<(), PoolError> {
        settlements::propose(&env, resolver, pid, settlement, ground, actions_hash)
    }

    pub fn execute_settlement(
        env: Env,
        resolver: Address,
        pid: BytesN<32>,
        settlement: BytesN<32>,
        actions: Vec<SettlementAction>,
    ) -> Result<(), PoolError> {
        settlements::execute(&env, resolver, pid, settlement, actions)
    }

    pub fn withdraw_settlement(
        env: Env,
        resolver: Address,
        pid: BytesN<32>,
        settlement: BytesN<32>,
    ) -> Result<(), PoolError> {
        settlements::withdraw(&env, resolver, pid, settlement)
    }

    pub fn expire_settlement(
        env: Env,
        pid: BytesN<32>,
        settlement: BytesN<32>,
    ) -> Result<(), PoolError> {
        settlements::expire(&env, pid, settlement)
    }

    #[cfg(feature = "upgrade-test")]
    pub fn mark_upgraded(env: Env, admin: Address) -> Result<(), PoolError> {
        upgrade_test::mark_upgraded(&env, admin)
    }

    #[cfg(feature = "upgrade-test")]
    pub fn upgraded_at(env: Env) -> Option<u64> {
        upgrade_test::upgraded_at(&env)
    }

    pub fn version(env: Env) -> String {
        String::from_str(&env, VERSION)
    }

    pub fn config(env: Env) -> Result<ConfigView, PoolError> {
        configuration::view(&env)
    }

    pub fn admin_pending(env: Env) -> Result<Option<AdminProposal>, PoolError> {
        configuration::admin_pending(&env)
    }

    pub fn resolver_pending(env: Env) -> Result<Option<ResolverPending>, PoolError> {
        access::require_initialized(&env)?;
        Ok(governance::resolver_pending(&env))
    }

    pub fn guardian(env: Env) -> Result<Option<Address>, PoolError> {
        access::require_initialized(&env)?;
        Ok(governance::guardian_in_force(&env))
    }

    pub fn guardian_pending(env: Env) -> Result<Option<GuardianPending>, PoolError> {
        access::require_initialized(&env)?;
        Ok(governance::guardian_pending(&env))
    }

    pub fn pool_key(
        env: Env,
        owner: Address,
        pool_id: BytesN<32>,
    ) -> Result<BytesN<32>, PoolError> {
        access::require_initialized(&env)?;
        Ok(storage::pool_key(&env, &owner, &pool_id))
    }

    pub fn token_info(env: Env, token: Address) -> Result<Option<TokenInfo>, PoolError> {
        configuration::token_info(&env, token)
    }

    pub fn stop_state(env: Env) -> Result<Option<StopState>, PoolError> {
        stop::state(&env)
    }

    pub fn upgrade_proposal(env: Env) -> Option<UpgradeProposal> {
        storage::upgrade_proposal(&env)
    }

    pub fn timelock(env: Env) -> Result<u64, PoolError> {
        upgrade::timelock(&env)
    }

    pub fn timelock_pending(env: Env) -> Result<Option<TimelockChange>, PoolError> {
        upgrade::timelock_pending(&env)
    }

    pub fn get_pool(env: Env, pid: BytesN<32>) -> Result<Option<Pool>, PoolError> {
        access::require_initialized(&env)?;
        Ok(storage::pool(&env, &pid))
    }

    pub fn get_award(
        env: Env,
        pid: BytesN<32>,
        award: BytesN<32>,
    ) -> Result<Option<Award>, PoolError> {
        access::require_initialized(&env)?;
        Ok(storage::award(&env, &pid, &award))
    }

    pub fn get_contribution(
        env: Env,
        pid: BytesN<32>,
        from: Address,
        contribution: BytesN<32>,
    ) -> Result<Option<Contribution>, PoolError> {
        access::require_initialized(&env)?;
        Ok(storage::contribution(&env, &pid, &from, &contribution))
    }

    pub fn get_release(
        env: Env,
        pid: BytesN<32>,
        award: BytesN<32>,
        release: BytesN<32>,
    ) -> Result<Option<ReleaseEntry>, PoolError> {
        access::require_initialized(&env)?;
        Ok(storage::release(&env, &pid, &award, &release))
    }

    pub fn get_settlement(
        env: Env,
        pid: BytesN<32>,
        settlement: BytesN<32>,
    ) -> Result<Option<Settlement>, PoolError> {
        access::require_initialized(&env)?;
        Ok(storage::settlement(&env, &pid, &settlement))
    }

    pub fn fee_owed(env: Env, token: Address) -> Result<i128, PoolError> {
        access::require_initialized(&env)?;
        Ok(storage::fee_owed(&env, &token))
    }
}
