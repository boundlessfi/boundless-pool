// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, Env};

use crate::access;
use crate::address;
use crate::errors::PoolError;
use crate::events;
use crate::fees;
use crate::limits::{
    GOAL_EXTENSION_BOUNDS, LONG_STOP_BOUNDS, MAX_REVIEW, OWNER_SETTLE_EXTENSION_BOUNDS,
    SETTLEMENT_NOTICE_BOUNDS, SETTLE_BY_MAX_AHEAD, SETTLE_GRACE_BOUNDS,
};
use crate::storage;
use crate::types::{Pool, PoolStatus, PoolTerms, PoolWindows};

pub(crate) fn create(
    env: &Env,
    owner: Address,
    pool_id: BytesN<32>,
    terms: PoolTerms,
) -> Result<BytesN<32>, PoolError> {
    access::require_entries_open(env)?;
    owner.require_auth();
    let pid = storage::pool_key(env, &owner, &pool_id);
    if storage::pool_exists(env, &pid) {
        return Err(PoolError::AlreadyExists);
    }
    let token = storage::token(env, &terms.token).ok_or(PoolError::TokenNotSupported)?;
    address::check_owner(env, &owner, &token.issuer)?;
    check_terms(env, &owner, &terms)?;
    fees::fix_rate(env, &pid, terms.fee_bps)?;

    let pool = Pool {
        owner: owner.clone(),
        pool_id: pool_id.clone(),
        token: terms.token.clone(),
        token_issuer: token.issuer,
        fee_bps: terms.fee_bps,
        fee_mode: terms.fee_mode,
        goal: terms.goal,
        goal_by: terms.goal_by,
        goal_extended: false,
        settle_by: terms.settle_by,
        settle_by_original: terms.settle_by,
        windows: terms.windows.clone(),
        locked: terms.locked,
        review_secs: terms.review_secs,
        cosign: terms.goal.is_some(),
        manager: terms.manager.clone(),
        manager_allowance: terms.manager_allowance,
        manager_allocated: 0,
        owner_funded: 0,
        backer_funded: 0,
        allocated: 0,
        released: 0,
        withdrawn: 0,
        refundable: 0,
        residual_held: 0,
        settlement_requested: false,
        pending_settlement: None,
        status: PoolStatus::Open,
    };
    storage::set_pool(env, &pid, &pool);
    events::PoolCreated {
        pid: pid.clone(),
        owner,
        pool_id,
        terms,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(pid)
}

pub(crate) fn set_manager(
    env: &Env,
    pid: BytesN<32>,
    manager: Option<Address>,
    allowance: i128,
) -> Result<(), PoolError> {
    access::require_initialized(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    pool.owner.require_auth();
    if let Some(manager) = &manager {
        address::check_manager(env, manager, &pool.owner)?;
    }
    if allowance < pool.manager_allocated {
        return Err(PoolError::InvalidArgument);
    }

    pool.manager.clone_from(&manager);
    pool.manager_allowance = allowance;
    storage::set_pool(env, &pid, &pool);
    events::ManagerSet {
        pid,
        manager,
        allowance,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

fn check_terms(env: &Env, owner: &Address, terms: &PoolTerms) -> Result<(), PoolError> {
    let now = env.ledger().timestamp();
    // A bounded settle_by keeps every deadline a new pool computes, the long
    // stop included, short of the largest u64.
    if terms.settle_by <= now
        || terms.settle_by > now.saturating_add(SETTLE_BY_MAX_AHEAD)
        || terms.review_secs > MAX_REVIEW
        || !goal_fits(now, terms)
        || !windows_fit(&terms.windows)
    {
        return Err(PoolError::InvalidArgument);
    }
    match &terms.manager {
        Some(manager) if terms.manager_allowance >= 0 => {
            address::check_manager(env, manager, owner)
        }
        None if terms.manager_allowance == 0 => Ok(()),
        _ => Err(PoolError::InvalidArgument),
    }
}

fn goal_fits(now: u64, terms: &PoolTerms) -> bool {
    match (terms.goal, terms.goal_by) {
        (None, None) => true,
        (Some(goal), Some(goal_by)) => {
            // Anyone may cancel a missed goal, which a lock would forbid, and
            // payment requests would skip the Resolver's cosign.
            goal > 0
                && now < goal_by
                && goal_by < terms.settle_by
                && !terms.locked
                && terms.review_secs == 0
        }
        _ => false,
    }
}

fn windows_fit(windows: &PoolWindows) -> bool {
    SETTLE_GRACE_BOUNDS.contains(&windows.settle_grace)
        && SETTLEMENT_NOTICE_BOUNDS.contains(&windows.settlement_notice)
        && GOAL_EXTENSION_BOUNDS.contains(&windows.goal_extension_max)
        && OWNER_SETTLE_EXTENSION_BOUNDS.contains(&windows.owner_settle_extension_max)
        && LONG_STOP_BOUNDS.contains(&windows.long_stop)
}
