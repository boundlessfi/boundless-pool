// SPDX-License-Identifier: MIT
use soroban_sdk::{vec, Address, BytesN, Env, Vec};

use crate::access;
use crate::address::{self, PayeeContext};
use crate::errors::PoolError;
use crate::events;
use crate::governance;
use crate::limits::{MAX_DUE_ITEMS, SETTLEMENT_AWARD_ID_BYTE};
use crate::math;
use crate::payout::{self, Payout};
use crate::storage;
use crate::types::{Award, AwardItem, DueItem, Pool};

pub(crate) fn award(
    env: &Env,
    by: Address,
    pid: BytesN<32>,
    items: Vec<AwardItem>,
) -> Result<(), PoolError> {
    access::require_entries_open(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    access::require_live(env, &pool)?;
    access::require_batch(items.len())?;
    let by_manager = access::authorize_by(&by, &pool)?;
    let payees = payee_context(env, &pool, pool.manager.as_ref())?;
    // Nothing is written until every item passes, so an id repeated in the
    // batch is caught here; storage would not see it.
    let mut ids = Vec::new(env);
    let mut total = 0;
    for item in items.iter() {
        if is_settlement_award_id(&item.award) {
            return Err(PoolError::InvalidArgument);
        }
        if ids.contains(&item.award) || storage::award_exists(env, &pid, &item.award) {
            return Err(PoolError::AlreadyExists);
        }
        ids.push_back(item.award.clone());
        check_item(env, &pool, &payees, &item)?;
        total = math::add(total, item.amount)?;
    }
    require_goal_met(&pool)?;
    if total > pool.unallocated()? {
        return Err(PoolError::InsufficientFunds);
    }
    if by_manager {
        charge_allowance(&mut pool, total)?;
    }

    pool.allocated = math::add(pool.allocated, total)?;
    storage::set_pool(env, &pid, &pool);
    for item in items.iter() {
        let record = Award {
            recipient: item.recipient,
            amount: item.amount,
            released: 0,
            scheduled: 0,
            held: 0,
            due: item.due,
            expires_at: item.expires_at,
            open_request: None,
            by_manager,
        };
        open_award(env, &pid, &mut pool, &item.award, record, item.pay_now)?;
    }
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn open_award(
    env: &Env,
    pid: &BytesN<32>,
    pool: &mut Pool,
    award: &BytesN<32>,
    mut record: Award,
    pay_now: bool,
) -> Result<(), PoolError> {
    let amount = record.amount;
    let payout = if pay_now {
        payout::pay(env, pid, pool, award, &mut record, amount)?
    } else {
        storage::set_award(env, pid, award, &record);
        Payout { fee: 0, paid: 0 }
    };
    events::Awarded {
        pid: pid.clone(),
        award: award.clone(),
        to: record.recipient.address(),
        to_muxed_id: record.recipient.id(),
        amount,
        released: record.released,
        fee: payout.fee,
        paid: payout.paid,
    }
    .publish(env);
    Ok(())
}

pub(crate) fn raise(
    env: &Env,
    by: Address,
    pid: BytesN<32>,
    award: BytesN<32>,
    amount: i128,
) -> Result<(), PoolError> {
    access::require_entries_open(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    access::require_live(env, &pool)?;
    access::require_no_settlement(&pool)?;
    let by_manager = access::authorize_by(&by, &pool)?;
    let mut record = access::award(env, &pid, &award)?;
    access::require_own(by_manager, &record)?;
    access::require_positive(amount)?;
    if amount > pool.unallocated()? {
        return Err(PoolError::InsufficientFunds);
    }
    let payees = payee_context(env, &pool, pool.manager.as_ref())?;
    address::check_payee(env, &payees, &record.recipient)?;
    require_goal_met(&pool)?;
    if by_manager {
        charge_allowance(&mut pool, amount)?;
    }

    pool.allocated = math::add(pool.allocated, amount)?;
    record.amount = math::add(record.amount, amount)?;
    if let Some(mut last) = record.due.pop_back() {
        last.amount = math::add(last.amount, amount)?;
        record.due.push_back(last);
    }
    storage::set_award(env, &pid, &award, &record);
    storage::set_pool(env, &pid, &pool);
    events::Raised { pid, award, amount }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn reduce(
    env: &Env,
    pid: BytesN<32>,
    award: BytesN<32>,
    amount: i128,
) -> Result<(), PoolError> {
    access::require_running(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    pool.owner.require_auth();
    let mut record = access::award(env, &pid, &award)?;
    access::require_positive(amount)?;
    if amount > record.releasable()? {
        return Err(PoolError::InsufficientFunds);
    }

    unallocate(env, &pid, &mut pool, &award, &mut record, amount)?;
    events::Reduced { pid, award, amount }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn expire(env: &Env, pid: BytesN<32>, award: BytesN<32>) -> Result<(), PoolError> {
    access::require_running(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    let mut record = access::award(env, &pid, &award)?;
    let now = env.ledger().timestamp();
    let expired = record
        .expires_at
        .is_some_and(|expires_at| now >= expires_at);
    if !expired && now < pool.long_stop() {
        return Err(PoolError::TooEarly);
    }
    let returned = record.releasable()?;
    if returned == 0 {
        return Err(PoolError::WrongState);
    }

    unallocate(env, &pid, &mut pool, &award, &mut record, returned)?;
    events::Expired {
        pid,
        award,
        returned,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

// Settlements award under ids whose first byte is reserved for them, so an
// owner can never create, ahead of a settlement, the award it names.
pub(crate) fn is_settlement_award_id(award: &BytesN<32>) -> bool {
    award.get(0) == Some(SETTLEMENT_AWARD_ID_BYTE)
}

pub(crate) fn payee_context(
    env: &Env,
    pool: &Pool,
    manager: Option<&Address>,
) -> Result<PayeeContext, PoolError> {
    let missing = PoolError::NotInitialized;
    let mut roles = vec![
        env,
        storage::fee_account(env).ok_or(missing)?,
        governance::resolver_in_force(env).ok_or(missing)?,
        storage::admin(env).ok_or(missing)?,
        storage::fee_authority(env).ok_or(missing)?,
    ];
    // The address a Resolver change names is refused from set_resolver on,
    // not only once the change is in force.
    if let Some(change) = governance::resolver_pending(env) {
        roles.push_back(change.resolver);
    }
    if let Some(manager) = manager {
        roles.push_back(manager.clone());
    }
    Ok(PayeeContext {
        token: pool.token.clone(),
        token_issuer: pool.token_issuer.clone(),
        owner: pool.owner.clone(),
        cosign: pool.cosign,
        roles,
    })
}

fn check_item(
    env: &Env,
    pool: &Pool,
    payees: &PayeeContext,
    item: &AwardItem,
) -> Result<(), PoolError> {
    access::require_positive(item.amount)?;
    address::check_payee(env, payees, &item.recipient)?;
    let now = env.ledger().timestamp();
    let expiry_fits = item
        .expires_at
        .is_none_or(|expires_at| expires_at > now && !item.pay_now);
    if !expiry_fits || (pool.cosign && item.pay_now) {
        return Err(PoolError::InvalidArgument);
    }
    check_due(&item.due, item.amount, item.pay_now)?;
    if pool.pending_settlement.is_some() && !item.pay_now {
        return Err(PoolError::SettlementPending);
    }
    Ok(())
}

fn check_due(due: &Vec<DueItem>, amount: i128, pay_now: bool) -> Result<(), PoolError> {
    if due.is_empty() {
        return Ok(());
    }
    if pay_now || due.len() > MAX_DUE_ITEMS {
        return Err(PoolError::InvalidArgument);
    }
    let mut sum = 0;
    let mut last_due_at = None;
    for item in due.iter() {
        if item.amount <= 0 || last_due_at.is_some_and(|last| item.due_at <= last) {
            return Err(PoolError::InvalidArgument);
        }
        sum = math::add(sum, item.amount)?;
        last_due_at = Some(item.due_at);
    }
    if sum != amount {
        return Err(PoolError::InvalidArgument);
    }
    Ok(())
}

pub(crate) fn require_goal_met(pool: &Pool) -> Result<(), PoolError> {
    if pool.goal.is_some() && !pool.goal_met() {
        return Err(PoolError::GoalNotMet);
    }
    Ok(())
}

fn charge_allowance(pool: &mut Pool, amount: i128) -> Result<(), PoolError> {
    let allocated = math::add(pool.manager_allocated, amount)?;
    if allocated > pool.manager_allowance {
        return Err(PoolError::AllowanceExceeded);
    }
    pool.manager_allocated = allocated;
    Ok(())
}

pub(crate) fn unallocate(
    env: &Env,
    pid: &BytesN<32>,
    pool: &mut Pool,
    award: &BytesN<32>,
    record: &mut Award,
    amount: i128,
) -> Result<(), PoolError> {
    pool.allocated = math::sub(pool.allocated, amount)?;
    record.amount = math::sub(record.amount, amount)?;
    // The schedule sums to the amount, so it runs out only when the amount
    // reaches 0, and an empty one stays all due at once.
    let mut rest = amount;
    while rest > 0 {
        match record.due.pop_back() {
            Some(mut last) if last.amount > rest => {
                last.amount = math::sub(last.amount, rest)?;
                record.due.push_back(last);
                rest = 0;
            }
            Some(last) => rest = math::sub(rest, last.amount)?,
            None => break,
        }
    }
    storage::set_award(env, pid, award, record);
    storage::set_pool(env, pid, pool);
    Ok(())
}
