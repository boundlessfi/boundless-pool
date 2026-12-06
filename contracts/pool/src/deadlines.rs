// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, Env};

use crate::access;
use crate::errors::PoolError;
use crate::events;
use crate::storage;

pub(crate) fn extend_settle_by(
    env: &Env,
    by: Address,
    pid: BytesN<32>,
    to: u64,
) -> Result<(), PoolError> {
    access::require_initialized(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    // An owner that is also the Resolver is held to the owner's cap.
    let by_resolver = by != pool.owner;
    let holder = if by_resolver {
        storage::resolver(env)
    } else {
        Some(pool.owner.clone())
    };
    access::authorize(&by, holder)?;
    if to <= pool.settle_by {
        return Err(PoolError::InvalidArgument);
    }
    let owner_cap = pool
        .settle_by_original
        .saturating_add(pool.windows.owner_settle_extension_max);
    if !by_resolver && to > owner_cap {
        return Err(PoolError::LimitExceeded);
    }

    pool.settle_by = to;
    storage::set_pool(env, &pid, &pool);
    events::SettleByExtended {
        pid,
        settle_by: to,
        by_resolver,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn extend_goal_by(
    env: &Env,
    resolver: Address,
    pid: BytesN<32>,
    to: u64,
) -> Result<(), PoolError> {
    access::require_running(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    access::authorize(&resolver, storage::resolver(env))?;
    let goal_by = pool.goal_by.ok_or(PoolError::WrongState)?;
    if pool.goal_extended {
        return Err(PoolError::LimitExceeded);
    }
    if env.ledger().timestamp() >= goal_by {
        return Err(PoolError::TooLate);
    }
    if pool.goal_met() {
        return Err(PoolError::WrongState);
    }
    if to <= goal_by || to >= pool.settle_by {
        return Err(PoolError::InvalidArgument);
    }
    if to > goal_by.saturating_add(pool.windows.goal_extension_max) {
        return Err(PoolError::LimitExceeded);
    }

    pool.goal_by = Some(to);
    pool.goal_extended = true;
    storage::set_pool(env, &pid, &pool);
    events::GoalExtended { pid, goal_by: to }.publish(env);
    storage::extend_instance(env);
    Ok(())
}
