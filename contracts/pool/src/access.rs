// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, Env};

use crate::errors::PoolError;
use crate::governance;
use crate::limits::MAX_BATCH;
use crate::stop;
use crate::storage;
use crate::types::{Award, Pool, PoolStatus};

pub(crate) fn require_initialized(env: &Env) -> Result<(), PoolError> {
    storage::config(env)
        .map(|_| ())
        .ok_or(PoolError::NotInitialized)
}

pub(crate) fn require_running(env: &Env) -> Result<(), PoolError> {
    require_initialized(env)?;
    if stop::holds(env) {
        return Err(PoolError::Stopped);
    }
    Ok(())
}

pub(crate) fn require_entries_open(env: &Env) -> Result<(), PoolError> {
    require_running(env)?;
    if storage::entries_paused(env) {
        return Err(PoolError::EntriesPaused);
    }
    Ok(())
}

pub(crate) fn pool(env: &Env, pid: &BytesN<32>) -> Result<Pool, PoolError> {
    storage::pool(env, pid).ok_or(PoolError::NotFound)
}

pub(crate) fn open_pool(env: &Env, pid: &BytesN<32>) -> Result<Pool, PoolError> {
    let pool = pool(env, pid)?;
    if pool.status != PoolStatus::Open {
        return Err(PoolError::WrongState);
    }
    Ok(pool)
}

pub(crate) fn award(env: &Env, pid: &BytesN<32>, award: &BytesN<32>) -> Result<Award, PoolError> {
    storage::award(env, pid, award).ok_or(PoolError::NotFound)
}

pub(crate) fn require_live(env: &Env, pool: &Pool) -> Result<(), PoolError> {
    if env.ledger().timestamp() >= pool.long_stop() {
        return Err(PoolError::TooLate);
    }
    Ok(())
}

pub(crate) fn require_positive(amount: i128) -> Result<(), PoolError> {
    if amount <= 0 {
        return Err(PoolError::InvalidAmount);
    }
    Ok(())
}

pub(crate) fn require_no_settlement(pool: &Pool) -> Result<(), PoolError> {
    if pool.pending_settlement.is_some() {
        return Err(PoolError::SettlementPending);
    }
    Ok(())
}

pub(crate) fn require_batch(len: u32) -> Result<(), PoolError> {
    if len == 0 || len > MAX_BATCH {
        return Err(PoolError::BatchSize);
    }
    Ok(())
}

pub(crate) fn authorize(caller: &Address, holder: Option<Address>) -> Result<(), PoolError> {
    // Compared before require_auth, so a wrong signer is refused without being
    // asked for a signature.
    if holder.as_ref() != Some(caller) {
        return Err(PoolError::Unauthorized);
    }
    caller.require_auth();
    Ok(())
}

pub(crate) fn authorize_by(by: &Address, pool: &Pool) -> Result<bool, PoolError> {
    let by_manager = *by != pool.owner;
    let holder = if by_manager {
        pool.manager.clone()
    } else {
        Some(pool.owner.clone())
    };
    authorize(by, holder)?;
    Ok(by_manager)
}

pub(crate) fn require_own(by_manager: bool, award: &Award) -> Result<(), PoolError> {
    if by_manager && !award.by_manager {
        return Err(PoolError::Unauthorized);
    }
    Ok(())
}

pub(crate) fn authorize_admin(env: &Env, admin: &Address) -> Result<(), PoolError> {
    authorize(admin, storage::admin(env))
}

pub(crate) fn require_admin(env: &Env, admin: &Address) -> Result<(), PoolError> {
    require_initialized(env)?;
    authorize_admin(env, admin)
}

pub(crate) fn authorize_resolver(env: &Env, resolver: &Address) -> Result<(), PoolError> {
    authorize(resolver, governance::resolver_in_force(env))
}

pub(crate) fn require_guardian(env: &Env, guardian: &Address) -> Result<(), PoolError> {
    require_initialized(env)?;
    authorize(guardian, governance::guardian_in_force(env))
}
