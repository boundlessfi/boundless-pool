// SPDX-License-Identifier: MIT
use soroban_sdk::{BytesN, Env};

use crate::access;
use crate::address;
use crate::errors::PoolError;
use crate::events;
use crate::fees;
use crate::math;
use crate::storage;
use crate::transfer;
use crate::types::{Award, FeeMode, Pool};

pub(crate) struct Payout {
    pub fee: i128,
    pub paid: i128,
}

pub(crate) fn pay(
    env: &Env,
    pid: &BytesN<32>,
    pool: &mut Pool,
    award: &BytesN<32>,
    record: &mut Award,
    gross: i128,
) -> Result<Payout, PoolError> {
    let fee = match pool.fee_mode {
        FeeMode::FromRelease => fees::fee_on(gross, pool.fee_bps)?,
        FeeMode::OnTop => 0,
    };
    let net = math::sub(gross, fee)?;

    record.released = math::add(record.released, gross)?;
    pool.released = math::add(pool.released, gross)?;
    storage::set_award(env, pid, award, record);
    storage::set_pool(env, pid, pool);
    fees::charge(env, &pool.token, fee)?;
    // A transfer the token refuses after debiting the pool is rolled back, and
    // simulation then under-counts the write bytes, so a transaction built from
    // it fails on chain. The token is asked first; try_send still holds what
    // the question can't see, such as a trustline at its limit.
    if address::has_authorized_balance(env, &pool.token, &record.recipient.address())
        && transfer::try_send(env, &pool.token, &record.recipient, net)
    {
        return Ok(Payout { fee, paid: net });
    }
    // A payee that cannot receive must never fail a batch or block a release;
    // the net amount waits in held, and claim charges no second fee.
    record.held = math::add(record.held, net)?;
    storage::set_award(env, pid, award, record);
    events::PaymentDeferred {
        pid: pid.clone(),
        award: award.clone(),
        held: net,
    }
    .publish(env);
    Ok(Payout { fee, paid: 0 })
}

pub(crate) fn claim(env: &Env, pid: BytesN<32>, award: BytesN<32>) -> Result<(), PoolError> {
    access::require_running(env)?;
    let pool = access::pool(env, &pid)?;
    let mut record = access::award(env, &pid, &award)?;
    let paid = record.held;
    if paid == 0 {
        return Err(PoolError::WrongState);
    }

    record.held = 0;
    storage::set_award(env, &pid, &award, &record);
    transfer::send(env, &pool.token, &record.recipient, paid)?;
    events::Claimed {
        pid,
        award,
        to: record.recipient.address(),
        to_muxed_id: record.recipient.id(),
        paid,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}
