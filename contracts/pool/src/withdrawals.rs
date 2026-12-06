// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, Env, MuxedAddress};

use crate::access;
use crate::errors::PoolError;
use crate::events;
use crate::math;
use crate::storage;
use crate::transfer;

pub(crate) fn withdraw(env: &Env, pid: BytesN<32>, amount: i128) -> Result<(), PoolError> {
    access::require_running(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    pool.owner.require_auth();
    if pool.locked {
        return Err(PoolError::WrongState);
    }
    // A settlement is proposed against the money in the pool. A withdrawal
    // during its notice would leave its awards to spend the backers' share and
    // its cancel to refund less. A requested settlement needs a locked pool.
    access::require_no_settlement(&pool)?;
    access::require_positive(amount)?;
    if amount > pool.withdrawable()? {
        return Err(PoolError::InsufficientFunds);
    }

    pool.withdrawn = math::add(pool.withdrawn, amount)?;
    storage::set_pool(env, &pid, &pool);
    transfer::send(env, &pool.token, &MuxedAddress::from(&pool.owner), amount)?;
    events::Withdrawn { pid, amount }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn withdraw_contribution(
    env: &Env,
    pid: BytesN<32>,
    from: Address,
    contribution: BytesN<32>,
) -> Result<(), PoolError> {
    access::require_running(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    from.require_auth();
    if from == pool.owner {
        return Err(PoolError::Unauthorized);
    }
    let goal_by = pool
        .goal_by
        .filter(|_| pool.goal_extended)
        .ok_or(PoolError::WrongState)?;
    if env.ledger().timestamp() >= goal_by {
        return Err(PoolError::TooLate);
    }
    if pool.goal_met() {
        return Err(PoolError::WrongState);
    }
    let mut record =
        storage::contribution(env, &pid, &from, &contribution).ok_or(PoolError::NotFound)?;
    if record.refunded.is_some() {
        return Err(PoolError::WrongState);
    }

    record.refunded = Some(record.amount);
    // Nothing can be awarded while the goal is unmet, so lowering backer_funded
    // cannot leave allocated above what the pool holds.
    pool.backer_funded = math::sub(pool.backer_funded, record.amount)?;
    storage::set_contribution(env, &pid, &from, &contribution, &record);
    storage::set_pool(env, &pid, &pool);
    transfer::send(env, &pool.token, &MuxedAddress::from(&from), record.amount)?;
    events::ContributionWithdrawn {
        pid,
        from,
        contribution,
        amount: record.amount,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}
