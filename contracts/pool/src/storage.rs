// SPDX-License-Identifier: MIT
use soroban_sdk::{
    contracttype, xdr::ToXdr, Address, Bytes, BytesN, Env, IntoVal, TryFromVal, Val,
};

use crate::limits::TTL_REFRESH_MARGIN_LEDGERS;
use crate::types::{
    AdminProposal, Award, ConfigV1, Contribution, FeeGrant, GuardianPending, Pool, ReleaseEntry,
    ResolverPending, Settlement, StopIncident, TimelockChange, TokenInfo, UpgradeProposal,
};

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PoolKey {
    Config,
    // Same name and value type as 1.8.0's Admin, or a rollback to 1.8.0 cannot
    // read its admin; shared_keys_encode_as_the_events_keys guards it.
    Admin,
    AdminPending,
    PoolFeeAccount,
    DefaultFeeBps,
    FeeAuthority,
    Resolver,
    EntriesPaused,
    StoppedUntil,
    StopIncident,
    TimelockSecs,
    TimelockPending,
    UpgradeProposal,
    UpgradesRenounced,
    // Set by the first fund, and never removed.
    Funded,
    // The earliest time accept_admin takes AdminPending, written with it.
    AdminPendingFrom,
    // With Resolver, read only through governance, which takes a pending
    // change from its effective_at.
    ResolverPending,
    Guardian,
    GuardianPending,
    Token(Address),
    FeeOwed(Address),
    FeeGrant(BytesN<32>),
    Pool(BytesN<32>),
    Award(BytesN<32>, BytesN<32>),
    Contribution(BytesN<32>, Address, BytesN<32>),
    Scheduled(BytesN<32>, BytesN<32>, BytesN<32>),
    Settlement(BytesN<32>, BytesN<32>),
    // Written by a proposal from 3.4.0, whose award ids must be reserved ones.
    SettlementAwardIds(BytesN<32>, BytesN<32>),
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LegacyKey {
    Version,
}

#[must_use]
pub fn pool_key(env: &Env, owner: &Address, pool_id: &BytesN<32>) -> BytesN<32> {
    let mut preimage = owner.to_xdr(env);
    preimage.append(&Bytes::from(pool_id));
    env.crypto().sha256(&preimage).to_bytes()
}

pub(crate) fn extend_instance(env: &Env) {
    let max = env.storage().max_ttl();
    env.storage()
        .instance()
        .extend_ttl(max.saturating_sub(TTL_REFRESH_MARGIN_LEDGERS), max);
}

fn extend_persistent(env: &Env, key: &PoolKey) {
    let max = env.storage().max_ttl();
    env.storage()
        .persistent()
        .extend_ttl(key, max.saturating_sub(TTL_REFRESH_MARGIN_LEDGERS), max);
}

fn get_instance<V: TryFromVal<Env, Val>>(env: &Env, key: &PoolKey) -> Option<V> {
    env.storage().instance().get(key)
}

fn set_instance<V: IntoVal<Env, Val>>(env: &Env, key: &PoolKey, value: &V) {
    env.storage().instance().set(key, value);
}

fn remove_instance(env: &Env, key: &PoolKey) {
    env.storage().instance().remove(key);
}

fn get_persistent<V: TryFromVal<Env, Val>>(env: &Env, key: &PoolKey) -> Option<V> {
    env.storage().persistent().get(key)
}

fn set_persistent<V: IntoVal<Env, Val>>(env: &Env, key: &PoolKey, value: &V) {
    env.storage().persistent().set(key, value);
    extend_persistent(env, key);
}

fn remove_persistent(env: &Env, key: &PoolKey) {
    env.storage().persistent().remove(key);
}

pub(crate) fn legacy_version_present(env: &Env) -> bool {
    env.storage().instance().has(&LegacyKey::Version)
}

pub(crate) fn config(env: &Env) -> Option<ConfigV1> {
    get_instance(env, &PoolKey::Config)
}

pub(crate) fn set_config(env: &Env, config: &ConfigV1) {
    set_instance(env, &PoolKey::Config, config);
}

pub(crate) fn admin(env: &Env) -> Option<Address> {
    get_instance(env, &PoolKey::Admin)
}

pub(crate) fn set_admin(env: &Env, admin: &Address) {
    set_instance(env, &PoolKey::Admin, admin);
}

pub(crate) fn admin_pending(env: &Env) -> Option<AdminProposal> {
    get_instance(env, &PoolKey::AdminPending)
}

pub(crate) fn set_admin_pending(env: &Env, proposal: &AdminProposal) {
    set_instance(env, &PoolKey::AdminPending, proposal);
}

pub(crate) fn remove_admin_pending(env: &Env) {
    remove_instance(env, &PoolKey::AdminPending);
}

pub(crate) fn admin_pending_from(env: &Env) -> Option<u64> {
    get_instance(env, &PoolKey::AdminPendingFrom)
}

pub(crate) fn set_admin_pending_from(env: &Env, from: u64) {
    set_instance(env, &PoolKey::AdminPendingFrom, &from);
}

pub(crate) fn remove_admin_pending_from(env: &Env) {
    remove_instance(env, &PoolKey::AdminPendingFrom);
}

pub(crate) fn fee_account(env: &Env) -> Option<Address> {
    get_instance(env, &PoolKey::PoolFeeAccount)
}

pub(crate) fn set_fee_account(env: &Env, account: &Address) {
    set_instance(env, &PoolKey::PoolFeeAccount, account);
}

pub(crate) fn default_fee_bps(env: &Env) -> Option<u32> {
    get_instance(env, &PoolKey::DefaultFeeBps)
}

pub(crate) fn set_default_fee_bps(env: &Env, fee_bps: u32) {
    set_instance(env, &PoolKey::DefaultFeeBps, &fee_bps);
}

pub(crate) fn fee_authority(env: &Env) -> Option<Address> {
    get_instance(env, &PoolKey::FeeAuthority)
}

pub(crate) fn set_fee_authority(env: &Env, authority: &Address) {
    set_instance(env, &PoolKey::FeeAuthority, authority);
}

pub(crate) fn resolver(env: &Env) -> Option<Address> {
    get_instance(env, &PoolKey::Resolver)
}

pub(crate) fn set_resolver(env: &Env, resolver: &Address) {
    set_instance(env, &PoolKey::Resolver, resolver);
}

pub(crate) fn resolver_pending(env: &Env) -> Option<ResolverPending> {
    get_instance(env, &PoolKey::ResolverPending)
}

pub(crate) fn set_resolver_pending(env: &Env, change: &ResolverPending) {
    set_instance(env, &PoolKey::ResolverPending, change);
}

pub(crate) fn remove_resolver_pending(env: &Env) {
    remove_instance(env, &PoolKey::ResolverPending);
}

pub(crate) fn guardian(env: &Env) -> Option<Address> {
    get_instance(env, &PoolKey::Guardian)
}

pub(crate) fn set_guardian(env: &Env, guardian: &Address) {
    set_instance(env, &PoolKey::Guardian, guardian);
}

pub(crate) fn guardian_pending(env: &Env) -> Option<GuardianPending> {
    get_instance(env, &PoolKey::GuardianPending)
}

pub(crate) fn set_guardian_pending(env: &Env, change: &GuardianPending) {
    set_instance(env, &PoolKey::GuardianPending, change);
}

pub(crate) fn remove_guardian_pending(env: &Env) {
    remove_instance(env, &PoolKey::GuardianPending);
}

pub(crate) fn entries_paused(env: &Env) -> bool {
    get_instance(env, &PoolKey::EntriesPaused).unwrap_or(false)
}

pub(crate) fn set_entries_paused(env: &Env, paused: bool) {
    set_instance(env, &PoolKey::EntriesPaused, &paused);
}

pub(crate) fn stopped_until(env: &Env) -> u64 {
    get_instance(env, &PoolKey::StoppedUntil).unwrap_or(0)
}

pub(crate) fn set_stopped_until(env: &Env, until: u64) {
    set_instance(env, &PoolKey::StoppedUntil, &until);
}

pub(crate) fn stop_incident(env: &Env) -> Option<StopIncident> {
    get_instance(env, &PoolKey::StopIncident)
}

pub(crate) fn set_stop_incident(env: &Env, incident: &StopIncident) {
    set_instance(env, &PoolKey::StopIncident, incident);
}

pub(crate) fn timelock_secs(env: &Env) -> Option<u64> {
    get_instance(env, &PoolKey::TimelockSecs)
}

pub(crate) fn set_timelock_secs(env: &Env, secs: u64) {
    set_instance(env, &PoolKey::TimelockSecs, &secs);
}

pub(crate) fn timelock_pending(env: &Env) -> Option<TimelockChange> {
    get_instance(env, &PoolKey::TimelockPending)
}

pub(crate) fn set_timelock_pending(env: &Env, change: &TimelockChange) {
    set_instance(env, &PoolKey::TimelockPending, change);
}

pub(crate) fn remove_timelock_pending(env: &Env) {
    remove_instance(env, &PoolKey::TimelockPending);
}

pub(crate) fn upgrade_proposal(env: &Env) -> Option<UpgradeProposal> {
    get_instance(env, &PoolKey::UpgradeProposal)
}

pub(crate) fn set_upgrade_proposal(env: &Env, proposal: &UpgradeProposal) {
    set_instance(env, &PoolKey::UpgradeProposal, proposal);
}

pub(crate) fn remove_upgrade_proposal(env: &Env) {
    remove_instance(env, &PoolKey::UpgradeProposal);
}

pub(crate) fn upgrades_renounced(env: &Env) -> bool {
    get_instance(env, &PoolKey::UpgradesRenounced).unwrap_or(false)
}

pub(crate) fn set_upgrades_renounced(env: &Env) {
    set_instance(env, &PoolKey::UpgradesRenounced, &true);
}

pub(crate) fn funded(env: &Env) -> bool {
    get_instance(env, &PoolKey::Funded).unwrap_or(false)
}

pub(crate) fn set_funded(env: &Env) {
    set_instance(env, &PoolKey::Funded, &true);
}

pub(crate) fn token(env: &Env, token: &Address) -> Option<TokenInfo> {
    get_instance(env, &PoolKey::Token(token.clone()))
}

pub(crate) fn set_token(env: &Env, token: &Address, info: &TokenInfo) {
    set_instance(env, &PoolKey::Token(token.clone()), info);
}

pub(crate) fn remove_token(env: &Env, token: &Address) {
    remove_instance(env, &PoolKey::Token(token.clone()));
}

pub(crate) fn fee_owed(env: &Env, token: &Address) -> i128 {
    get_persistent(env, &PoolKey::FeeOwed(token.clone())).unwrap_or(0)
}

pub(crate) fn set_fee_owed(env: &Env, token: &Address, amount: i128) {
    set_persistent(env, &PoolKey::FeeOwed(token.clone()), &amount);
}

pub(crate) fn fee_grant(env: &Env, pid: &BytesN<32>) -> Option<FeeGrant> {
    get_persistent(env, &PoolKey::FeeGrant(pid.clone()))
}

pub(crate) fn set_fee_grant(env: &Env, pid: &BytesN<32>, grant: &FeeGrant) {
    set_persistent(env, &PoolKey::FeeGrant(pid.clone()), grant);
}

pub(crate) fn remove_fee_grant(env: &Env, pid: &BytesN<32>) {
    remove_persistent(env, &PoolKey::FeeGrant(pid.clone()));
}

pub(crate) fn pool_exists(env: &Env, pid: &BytesN<32>) -> bool {
    env.storage().persistent().has(&PoolKey::Pool(pid.clone()))
}

pub(crate) fn pool(env: &Env, pid: &BytesN<32>) -> Option<Pool> {
    get_persistent(env, &PoolKey::Pool(pid.clone()))
}

pub(crate) fn set_pool(env: &Env, pid: &BytesN<32>, pool: &Pool) {
    set_persistent(env, &PoolKey::Pool(pid.clone()), pool);
}

fn contribution_key(pid: &BytesN<32>, from: &Address, contribution: &BytesN<32>) -> PoolKey {
    PoolKey::Contribution(pid.clone(), from.clone(), contribution.clone())
}

pub(crate) fn contribution_exists(
    env: &Env,
    pid: &BytesN<32>,
    from: &Address,
    contribution: &BytesN<32>,
) -> bool {
    env.storage()
        .persistent()
        .has(&contribution_key(pid, from, contribution))
}

pub(crate) fn contribution(
    env: &Env,
    pid: &BytesN<32>,
    from: &Address,
    contribution: &BytesN<32>,
) -> Option<Contribution> {
    get_persistent(env, &contribution_key(pid, from, contribution))
}

pub(crate) fn set_contribution(
    env: &Env,
    pid: &BytesN<32>,
    from: &Address,
    contribution: &BytesN<32>,
    record: &Contribution,
) {
    set_persistent(env, &contribution_key(pid, from, contribution), record);
}

fn award_key(pid: &BytesN<32>, award: &BytesN<32>) -> PoolKey {
    PoolKey::Award(pid.clone(), award.clone())
}

pub(crate) fn award_exists(env: &Env, pid: &BytesN<32>, award: &BytesN<32>) -> bool {
    env.storage().persistent().has(&award_key(pid, award))
}

pub(crate) fn award(env: &Env, pid: &BytesN<32>, award: &BytesN<32>) -> Option<Award> {
    get_persistent(env, &award_key(pid, award))
}

pub(crate) fn set_award(env: &Env, pid: &BytesN<32>, award: &BytesN<32>, record: &Award) {
    set_persistent(env, &award_key(pid, award), record);
}

fn release_key(pid: &BytesN<32>, award: &BytesN<32>, release: &BytesN<32>) -> PoolKey {
    PoolKey::Scheduled(pid.clone(), award.clone(), release.clone())
}

pub(crate) fn release_exists(
    env: &Env,
    pid: &BytesN<32>,
    award: &BytesN<32>,
    release: &BytesN<32>,
) -> bool {
    env.storage()
        .persistent()
        .has(&release_key(pid, award, release))
}

pub(crate) fn release(
    env: &Env,
    pid: &BytesN<32>,
    award: &BytesN<32>,
    release: &BytesN<32>,
) -> Option<ReleaseEntry> {
    get_persistent(env, &release_key(pid, award, release))
}

pub(crate) fn set_release(
    env: &Env,
    pid: &BytesN<32>,
    award: &BytesN<32>,
    release: &BytesN<32>,
    entry: &ReleaseEntry,
) {
    set_persistent(env, &release_key(pid, award, release), entry);
}

fn settlement_key(pid: &BytesN<32>, settlement: &BytesN<32>) -> PoolKey {
    PoolKey::Settlement(pid.clone(), settlement.clone())
}

pub(crate) fn settlement_exists(env: &Env, pid: &BytesN<32>, settlement: &BytesN<32>) -> bool {
    env.storage()
        .persistent()
        .has(&settlement_key(pid, settlement))
}

pub(crate) fn settlement(
    env: &Env,
    pid: &BytesN<32>,
    settlement: &BytesN<32>,
) -> Option<Settlement> {
    get_persistent(env, &settlement_key(pid, settlement))
}

pub(crate) fn set_settlement(
    env: &Env,
    pid: &BytesN<32>,
    settlement: &BytesN<32>,
    record: &Settlement,
) {
    set_persistent(env, &settlement_key(pid, settlement), record);
}

fn settlement_award_ids_key(pid: &BytesN<32>, settlement: &BytesN<32>) -> PoolKey {
    PoolKey::SettlementAwardIds(pid.clone(), settlement.clone())
}

pub(crate) fn settlement_award_ids_reserved(
    env: &Env,
    pid: &BytesN<32>,
    settlement: &BytesN<32>,
) -> bool {
    get_persistent(env, &settlement_award_ids_key(pid, settlement)).unwrap_or(false)
}

pub(crate) fn set_settlement_award_ids_reserved(
    env: &Env,
    pid: &BytesN<32>,
    settlement: &BytesN<32>,
) {
    set_persistent(env, &settlement_award_ids_key(pid, settlement), &true);
}
