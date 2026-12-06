// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, Env, MuxedAddress};

use crate::access;
use crate::errors::PoolError;
use crate::events;
use crate::limits::{BPS_DENOMINATOR, MAX_FEE_BPS};
use crate::math;
use crate::storage;
use crate::transfer;
use crate::types::{FeeMode, Pool};

pub(crate) fn fee_on(amount: i128, fee_bps: u32) -> Result<i128, PoolError> {
    math::share(amount, i128::from(fee_bps), BPS_DENOMINATOR)
}

pub(crate) fn funding_fee(pool: &Pool, amount: i128) -> Result<i128, PoolError> {
    match pool.fee_mode {
        FeeMode::OnTop => fee_on(amount, pool.fee_bps),
        FeeMode::FromRelease => Ok(0),
    }
}

pub(crate) fn fix_rate(env: &Env, pid: &BytesN<32>, fee_bps: u32) -> Result<(), PoolError> {
    let default_fee_bps = storage::default_fee_bps(env).ok_or(PoolError::NotInitialized)?;
    // The owner signs create_pool, so a fee at or above the default, up to the
    // cap, is theirs to agree to; only a fee below it needs a grant.
    if fee_bps >= default_fee_bps {
        return if fee_bps <= MAX_FEE_BPS {
            Ok(())
        } else {
            Err(PoolError::FeeNotAllowed)
        };
    }
    let grant = storage::fee_grant(env, pid).ok_or(PoolError::FeeNotAllowed)?;
    if grant.fee_bps != fee_bps || env.ledger().timestamp() >= grant.expires_at {
        return Err(PoolError::FeeNotAllowed);
    }
    storage::remove_fee_grant(env, pid);
    Ok(())
}

pub(crate) fn charge(env: &Env, token: &Address, fee: i128) -> Result<(), PoolError> {
    if fee == 0 {
        return Ok(());
    }
    let fee_account = storage::fee_account(env).ok_or(PoolError::NotInitialized)?;
    // A fee account that cannot receive must never fail the payer's call.
    if !transfer::try_send_if_authorized(env, token, &MuxedAddress::from(fee_account), fee) {
        let owed = math::add(storage::fee_owed(env, token), fee)?;
        storage::set_fee_owed(env, token, owed);
        events::FeeDeferred {
            token: token.clone(),
            amount: fee,
        }
        .publish(env);
    }
    Ok(())
}

pub(crate) fn sweep(env: &Env, token: Address) -> Result<(), PoolError> {
    access::require_running(env)?;
    let amount = storage::fee_owed(env, &token);
    if amount == 0 {
        return Err(PoolError::WrongState);
    }
    let fee_account = storage::fee_account(env).ok_or(PoolError::NotInitialized)?;
    storage::set_fee_owed(env, &token, 0);
    transfer::send(env, &token, &MuxedAddress::from(fee_account), amount)?;
    events::FeesSwept { token, amount }.publish(env);
    storage::extend_instance(env);
    Ok(())
}
