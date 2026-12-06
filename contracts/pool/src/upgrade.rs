// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, ContractExecutable, Env, String};

use crate::access;
use crate::errors::PoolError;
use crate::events;
use crate::governance;
use crate::limits::{
    EVENTS_V1_8_0_WASM_HASH, MAX_TIMELOCK, MIN_TIMELOCK, PRE_INIT_TIMELOCK, UPGRADE_APPLY_WINDOW,
};
use crate::stop;
use crate::storage;
use crate::types::{TimelockChange, UpgradeProposal};

pub(crate) fn check_timelock_secs(secs: u64) -> Result<(), PoolError> {
    if !(MIN_TIMELOCK..=MAX_TIMELOCK).contains(&secs) {
        return Err(PoolError::InvalidArgument);
    }
    Ok(())
}

pub(crate) fn timelock_in_force(env: &Env) -> Result<u64, PoolError> {
    if storage::config(env).is_none() {
        return Ok(PRE_INIT_TIMELOCK);
    }
    match storage::timelock_pending(env) {
        Some(change) if env.ledger().timestamp() >= change.effective_at => Ok(change.secs),
        _ => storage::timelock_secs(env).ok_or(PoolError::NotInitialized),
    }
}

// 1.8.0 can't see pool v1's entries, so after the first fund going back to it
// would leave the pools' money where neither version pays it out.
fn require_no_rollback(env: &Env, wasm_hash: &BytesN<32>) -> Result<(), PoolError> {
    if storage::funded(env) && wasm_hash.to_array() == EVENTS_V1_8_0_WASM_HASH {
        return Err(PoolError::UpgradeNotAllowed);
    }
    // The testnet events contract ran 2.1.0 before pool v1, which can't see
    // pool v1's entries either.
    #[cfg(feature = "testnet")]
    if storage::funded(env) && wasm_hash.to_array() == crate::limits::EVENTS_V2_1_0_WASM_HASH {
        return Err(PoolError::UpgradeNotAllowed);
    }
    Ok(())
}

pub(crate) fn propose(
    env: &Env,
    admin: Address,
    wasm_hash: BytesN<32>,
    version: String,
) -> Result<(), PoolError> {
    access::authorize_admin(env, &admin)?;
    if storage::upgrades_renounced(env) || storage::upgrade_proposal(env).is_some() {
        return Err(PoolError::UpgradeNotAllowed);
    }
    require_no_rollback(env, &wasm_hash)?;
    if version.is_empty() {
        return Err(PoolError::InvalidArgument);
    }
    let proposed_at = env.ledger().timestamp();
    let executable_at = proposed_at.saturating_add(timelock_in_force(env)?);
    let expires_at = executable_at.saturating_add(UPGRADE_APPLY_WINDOW);
    storage::set_upgrade_proposal(
        env,
        &UpgradeProposal {
            wasm_hash: wasm_hash.clone(),
            version: version.clone(),
            proposed_at,
            executable_at,
            expires_at,
            stop_renewed: false,
        },
    );
    events::UpgradeProposed {
        wasm_hash,
        version,
        executable_at,
        expires_at,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn cancel(env: &Env, admin: Address) -> Result<(), PoolError> {
    access::authorize_admin(env, &admin)?;
    let proposal = take_proposal(env)?;
    events::UpgradeCancelled {
        wasm_hash: proposal.wasm_hash,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn guardian_cancel(env: &Env, guardian: Address) -> Result<(), PoolError> {
    access::require_guardian(env, &guardian)?;
    let proposal = take_proposal(env)?;
    events::GuardianUpgradeCancelled {
        wasm_hash: proposal.wasm_hash,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

fn take_proposal(env: &Env) -> Result<UpgradeProposal, PoolError> {
    let proposal = storage::upgrade_proposal(env).ok_or(PoolError::UpgradeNotAllowed)?;
    storage::remove_upgrade_proposal(env);
    Ok(proposal)
}

pub(crate) fn apply(env: &Env, admin: Address) -> Result<(), PoolError> {
    access::authorize_admin(env, &admin)?;
    let proposal = storage::upgrade_proposal(env).ok_or(PoolError::UpgradeNotAllowed)?;
    require_no_rollback(env, &proposal.wasm_hash)?;
    // An upgrade never lands while the address that may cancel it is changing.
    if governance::guardian_pending(env).is_some() {
        return Err(PoolError::UpgradeNotAllowed);
    }
    let now = env.ledger().timestamp();
    if now < proposal.executable_at {
        return Err(PoolError::TooEarly);
    }
    if now >= proposal.expires_at {
        return Err(PoolError::TooLate);
    }
    // Writing state and emitting before update_current_contract is safe: the
    // new code takes effect only when this invocation ends.
    storage::remove_upgrade_proposal(env);
    stop::end(env);
    // The code changes when this call ends, so a role change in force is
    // written into its key first and the stored roles are current for it.
    governance::store_resolver_in_force(env);
    governance::store_guardian_in_force(env);
    events::UpgradeCompleted {
        wasm_hash: proposal.wasm_hash.clone(),
        version: proposal.version,
    }
    .publish(env);
    storage::extend_instance(env);
    env.deployer()
        .update_current_contract(ContractExecutable::Wasm(proposal.wasm_hash));
    Ok(())
}

pub(crate) fn renounce(env: &Env, admin: Address) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    if storage::upgrades_renounced(env) || storage::upgrade_proposal(env).is_some() {
        return Err(PoolError::UpgradeNotAllowed);
    }
    if !storage::entries_paused(env) {
        return Err(PoolError::WrongState);
    }
    storage::set_upgrades_renounced(env);
    events::UpgradesRenounced {}.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn set_timelock(env: &Env, admin: Address, secs: u64) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    check_timelock_secs(secs)?;
    let in_force = timelock_in_force(env)?;
    let now = env.ledger().timestamp();
    let effective_at = if secs >= in_force {
        storage::set_timelock_secs(env, secs);
        storage::remove_timelock_pending(env);
        now
    } else {
        let effective_at = now.saturating_add(in_force);
        storage::set_timelock_secs(env, in_force);
        storage::set_timelock_pending(env, &TimelockChange { secs, effective_at });
        effective_at
    };
    events::TimelockSet { secs, effective_at }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn timelock(env: &Env) -> Result<u64, PoolError> {
    access::require_initialized(env)?;
    timelock_in_force(env)
}

pub(crate) fn timelock_pending(env: &Env) -> Result<Option<TimelockChange>, PoolError> {
    access::require_initialized(env)?;
    let now = env.ledger().timestamp();
    Ok(storage::timelock_pending(env).filter(|change| now < change.effective_at))
}
