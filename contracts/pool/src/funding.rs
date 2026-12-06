// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, Env};

use crate::access;
use crate::address;
use crate::errors::PoolError;
use crate::events;
use crate::fees;
use crate::math;
use crate::storage;
use crate::transfer;
use crate::types::Contribution;

pub(crate) fn fund(
    env: &Env,
    pid: BytesN<32>,
    contribution: BytesN<32>,
    from: Address,
    amount: i128,
) -> Result<(), PoolError> {
    access::require_entries_open(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    access::require_live(env, &pool)?;
    from.require_auth();
    address::check_funder(env, &from)?;
    access::require_positive(amount)?;
    if storage::contribution_exists(env, &pid, &from, &contribution) {
        return Err(PoolError::AlreadyExists);
    }
    if pool
        .goal_by
        .is_some_and(|goal_by| env.ledger().timestamp() >= goal_by)
    {
        return Err(PoolError::TooLate);
    }
    let fee = fees::funding_fee(&pool, amount)?;
    let paid_in = math::add(amount, fee)?;

    if from == pool.owner {
        pool.owner_funded = math::add(pool.owner_funded, amount)?;
    } else {
        pool.backer_funded = math::add(pool.backer_funded, amount)?;
    }
    storage::set_contribution(
        env,
        &pid,
        &from,
        &contribution,
        &Contribution {
            amount,
            refunded: None,
        },
    );
    storage::set_pool(env, &pid, &pool);
    // Once a pool holds money, the code can't go back to 1.8.0.
    if !storage::funded(env) {
        storage::set_funded(env);
    }
    transfer::receive(env, &pool.token, &from, paid_in)?;
    fees::charge(env, &pool.token, fee)?;
    events::Funded {
        pid,
        from,
        contribution,
        amount,
        fee,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}
