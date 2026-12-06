// SPDX-License-Identifier: MIT
use soroban_sdk::{BytesN, Env, MuxedAddress, Vec};

use crate::access;
use crate::errors::PoolError;
use crate::events;
use crate::math;
use crate::storage;
use crate::transfer;
use crate::types::{CancelReason, Contribution, Pool, PoolStatus, RefundItem};

pub(crate) fn cancel(env: &Env, pid: BytesN<32>) -> Result<(), PoolError> {
    access::require_running(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    let reason = authorize_cancel(env, &pool)?;
    close(env, &pid, &mut pool, reason)?;
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn close(
    env: &Env,
    pid: &BytesN<32>,
    pool: &mut Pool,
    reason: CancelReason,
) -> Result<(), PoolError> {
    if pool.allocated != pool.released {
        return Err(PoolError::WrongState);
    }
    let unallocated = pool.unallocated()?;
    // When awards spent backer money, backers share what is left pro rata and
    // the owner gets nothing; otherwise backers are made whole first.
    let refundable = unallocated.min(pool.backer_funded);
    let residual = math::sub(unallocated, refundable)?;

    pool.refundable = refundable;
    pool.status = PoolStatus::Cancelled;
    pool.pending_settlement = None;
    storage::set_pool(env, pid, pool);
    // A residual the owner cannot take is held for claim_residual, so the owner
    // can never block the backers' refunds.
    let owner = MuxedAddress::from(&pool.owner);
    let residual_paid =
        if residual > 0 && !transfer::try_send_if_authorized(env, &pool.token, &owner, residual) {
            pool.residual_held = residual;
            storage::set_pool(env, pid, pool);
            0
        } else {
            residual
        };
    events::Cancelled {
        pid: pid.clone(),
        reason,
        refundable,
        residual,
        residual_paid,
    }
    .publish(env);
    Ok(())
}

fn authorize_cancel(env: &Env, pool: &Pool) -> Result<CancelReason, PoolError> {
    let now = env.ledger().timestamp();
    if pool.goal_missed(now) {
        return Ok(CancelReason::GoalMissed);
    }
    if now >= pool.long_stop() {
        return Ok(CancelReason::LongStop);
    }
    if pool.locked {
        return Err(PoolError::Unauthorized);
    }
    pool.owner.require_auth();
    Ok(CancelReason::Owner)
}

pub(crate) fn refund(env: &Env, pid: BytesN<32>, items: Vec<RefundItem>) -> Result<(), PoolError> {
    access::require_running(env)?;
    let pool = access::pool(env, &pid)?;
    access::require_batch(items.len())?;
    if pool.status != PoolStatus::Cancelled {
        return Err(PoolError::WrongState);
    }
    for item in items.iter() {
        let open = storage::contribution(env, &pid, &item.from, &item.contribution)
            .ok_or(PoolError::NotFound)?;
        if open.refunded.is_some() || item.from == pool.owner {
            continue;
        }
        // backer_funded and refundable are frozen at cancel, so the floored
        // shares of the open backer contributions sum to at most refundable.
        let paid = math::share(open.amount, pool.refundable, pool.backer_funded)?;
        // Closed before the transfer, as every payout writes state first; a
        // failed transfer reopens it for a later retry.
        let closed = Contribution {
            amount: open.amount,
            refunded: Some(paid),
        };
        storage::set_contribution(env, &pid, &item.from, &item.contribution, &closed);
        let to = MuxedAddress::from(&item.from);
        if paid > 0 && !transfer::try_send_if_authorized(env, &pool.token, &to, paid) {
            storage::set_contribution(env, &pid, &item.from, &item.contribution, &open);
            continue;
        }
        events::Refunded {
            pid: pid.clone(),
            from: item.from,
            contribution: item.contribution,
            paid,
        }
        .publish(env);
    }
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn claim_residual(env: &Env, pid: BytesN<32>) -> Result<(), PoolError> {
    access::require_running(env)?;
    let mut pool = access::pool(env, &pid)?;
    let paid = pool.residual_held;
    if paid == 0 {
        return Err(PoolError::WrongState);
    }

    pool.residual_held = 0;
    storage::set_pool(env, &pid, &pool);
    transfer::send(env, &pool.token, &MuxedAddress::from(&pool.owner), paid)?;
    events::ResidualClaimed { pid, paid }.publish(env);
    storage::extend_instance(env);
    Ok(())
}
