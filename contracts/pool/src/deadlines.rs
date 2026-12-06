// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, Env};

use crate::access;
use crate::errors::PoolError;
use crate::events;
use crate::governance;
use crate::limits::RESOLVER_SETTLE_EXTENSION_MAX;
use crate::stop;
use crate::storage;

pub(crate) fn extend_settle_by(
    env: &Env,
    by: Address,
    pid: BytesN<32>,
    to: u64,
) -> Result<(), PoolError> {
    access::require_initialized(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    // From the long stop anyone may wind the pool down, and no extension
    // moves that point back out of reach.
    access::require_live(env, &pool)?;
    // An owner that is also the Resolver is held to the owner's cap.
    let by_resolver = by != pool.owner;
    // The owner's path stays open during a stop, so an owner can still end an
    // overdue ground during a notice. The Resolver's waits the stop out.
    if by_resolver && stop::holds(env) {
        return Err(PoolError::Stopped);
    }
    let (holder, extension_max) = if by_resolver {
        (
            governance::resolver_in_force(env),
            RESOLVER_SETTLE_EXTENSION_MAX,
        )
    } else {
        (
            Some(pool.owner.clone()),
            pool.windows.owner_settle_extension_max,
        )
    };
    access::authorize(&by, holder)?;
    if to <= pool.settle_by {
        return Err(PoolError::InvalidArgument);
    }
    // Both caps count from the original date, so the long stop stays in reach.
    if to > pool.settle_by_original.saturating_add(extension_max) {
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
    access::authorize_resolver(env, &resolver)?;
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
