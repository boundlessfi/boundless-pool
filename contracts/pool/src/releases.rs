// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, Env};

use crate::access;
use crate::errors::PoolError;
use crate::events;
use crate::math;
use crate::payout::{self, Payout};
use crate::storage;
use crate::types::{Award, EntryKind, EntryState, Pool, ReleaseEntry};

pub(crate) fn release(
    env: &Env,
    by: Address,
    pid: BytesN<32>,
    award: BytesN<32>,
    release: BytesN<32>,
    amount: i128,
    expected_released: i128,
) -> Result<(), PoolError> {
    access::require_running(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    let by_manager = access::authorize_by(&by, &pool)?;
    // A cosign release pays nothing yet: it opens an entry awaiting the
    // Resolver, which a pending settlement's hashed actions can't name. So it
    // waits for the settlement, as raise and schedule do; elsewhere a release
    // pays at once and stays open.
    if pool.cosign {
        access::require_no_settlement(&pool)?;
    }
    let mut record = access::award(env, &pid, &award)?;
    access::require_own(by_manager, &record)?;
    if record.released != expected_released {
        return Err(PoolError::StaleState);
    }
    access::require_positive(amount)?;
    if amount > record.releasable()? {
        return Err(PoolError::InsufficientFunds);
    }

    if pool.cosign {
        require_new_entry(env, &pid, &award, &release)?;
        let entry = ReleaseEntry {
            amount,
            not_before: env.ledger().timestamp(),
            kind: EntryKind::AwaitingApproval,
            state: EntryState::Pending,
        };
        open_entry(env, &pid, &award, &mut record, &release, &entry)?;
        events::ReleaseRequested {
            pid,
            award,
            release,
            amount,
        }
        .publish(env);
    } else {
        let payout = payout::pay(env, &pid, &mut pool, &award, &mut record, amount)?;
        events::Released {
            pid,
            award,
            release,
            to: record.recipient.address(),
            to_muxed_id: record.recipient.id(),
            released: amount,
            fee: payout.fee,
            paid: payout.paid,
        }
        .publish(env);
    }
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn approve_release(
    env: &Env,
    resolver: Address,
    pid: BytesN<32>,
    award: BytesN<32>,
    release: BytesN<32>,
) -> Result<(), PoolError> {
    access::require_running(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    access::authorize_resolver(env, &resolver)?;
    let entry = entry(env, &pid, &award, &release)?;
    if entry.kind != EntryKind::AwaitingApproval || entry.state != EntryState::Pending {
        return Err(PoolError::WrongState);
    }
    require_not_payee(env, &pid, &award, &resolver)?;

    release_entry(env, &pid, &mut pool, &award, &release, entry)?;
    storage::extend_instance(env);
    Ok(())
}

// award refuses the Resolver of its moment, so this catches an award made
// before its recipient became the Resolver.
pub(crate) fn require_not_payee(
    env: &Env,
    pid: &BytesN<32>,
    award: &BytesN<32>,
    resolver: &Address,
) -> Result<(), PoolError> {
    if access::award(env, pid, award)?.recipient.address() == *resolver {
        return Err(PoolError::RefusedPayee);
    }
    Ok(())
}

pub(crate) fn schedule(
    env: &Env,
    by: Address,
    pid: BytesN<32>,
    award: BytesN<32>,
    release: BytesN<32>,
    amount: i128,
    not_before: u64,
) -> Result<(), PoolError> {
    access::require_entries_open(env)?;
    let pool = access::open_pool(env, &pid)?;
    access::require_live(env, &pool)?;
    access::require_no_settlement(&pool)?;
    let by_manager = access::authorize_by(&by, &pool)?;
    if pool.cosign {
        return Err(PoolError::WrongState);
    }
    let mut record = access::award(env, &pid, &award)?;
    access::require_own(by_manager, &record)?;
    require_new_entry(env, &pid, &award, &release)?;
    access::require_positive(amount)?;
    if amount > record.releasable()? {
        return Err(PoolError::InsufficientFunds);
    }
    // Capped at settle_by, so anyone can execute every scheduled release
    // before the long stop and none can hold a wind-down back.
    if not_before <= env.ledger().timestamp() || not_before > pool.settle_by {
        return Err(PoolError::InvalidArgument);
    }

    let entry = ReleaseEntry {
        amount,
        not_before,
        kind: EntryKind::Scheduled,
        state: EntryState::Pending,
    };
    open_entry(env, &pid, &award, &mut record, &release, &entry)?;
    events::Scheduled {
        pid,
        award,
        release,
        amount,
        not_before,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn execute(
    env: &Env,
    pid: BytesN<32>,
    award: BytesN<32>,
    release: BytesN<32>,
) -> Result<(), PoolError> {
    access::require_running(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    let entry = entry(env, &pid, &award, &release)?;
    if entry.state != EntryState::Pending || entry.kind == EntryKind::AwaitingApproval {
        return Err(PoolError::WrongState);
    }
    if env.ledger().timestamp() < entry.not_before {
        return Err(PoolError::TooEarly);
    }

    let released = entry.amount;
    let (record, payout) = pay_entry(env, &pid, &mut pool, &award, &release, entry)?;
    events::Executed {
        pid,
        award,
        release,
        to: record.recipient.address(),
        to_muxed_id: record.recipient.id(),
        released,
        fee: payout.fee,
        paid: payout.paid,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn cancel_scheduled(
    env: &Env,
    pid: BytesN<32>,
    award: BytesN<32>,
    release: BytesN<32>,
) -> Result<(), PoolError> {
    access::require_initialized(env)?;
    let pool = access::open_pool(env, &pid)?;
    let entry = entry(env, &pid, &award, &release)?;
    // From the long stop the entries only a Resolver or a settlement could
    // move are void for anyone, so a pool winds down with no role left.
    let state = if env.ledger().timestamp() >= pool.long_stop() && needs_resolver(&entry) {
        EntryState::Voided
    } else {
        pool.owner.require_auth();
        if entry.state != EntryState::Pending || entry.kind == EntryKind::Requested {
            return Err(PoolError::WrongState);
        }
        EntryState::Cancelled
    };

    end_entry(env, &pid, &award, &release, entry, state)?;
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn needs_resolver(entry: &ReleaseEntry) -> bool {
    entry.state == EntryState::Disputed
        || (entry.state == EntryState::Pending && entry.kind == EntryKind::AwaitingApproval)
}

pub(crate) fn release_entry(
    env: &Env,
    pid: &BytesN<32>,
    pool: &mut Pool,
    award: &BytesN<32>,
    release: &BytesN<32>,
    entry: ReleaseEntry,
) -> Result<(), PoolError> {
    let released = entry.amount;
    let (record, payout) = pay_entry(env, pid, pool, award, release, entry)?;
    events::Released {
        pid: pid.clone(),
        award: award.clone(),
        release: release.clone(),
        to: record.recipient.address(),
        to_muxed_id: record.recipient.id(),
        released,
        fee: payout.fee,
        paid: payout.paid,
    }
    .publish(env);
    Ok(())
}

pub(crate) fn end_entry(
    env: &Env,
    pid: &BytesN<32>,
    award: &BytesN<32>,
    release: &BytesN<32>,
    mut entry: ReleaseEntry,
    state: EntryState,
) -> Result<(), PoolError> {
    entry.state = state;
    let mut record = access::award(env, pid, award)?;
    close_entry(&mut record, release, &entry)?;
    storage::set_release(env, pid, award, release, &entry);
    storage::set_award(env, pid, award, &record);
    events::ScheduleCancelled {
        pid: pid.clone(),
        award: award.clone(),
        release: release.clone(),
        amount: entry.amount,
        voided: state == EntryState::Voided,
    }
    .publish(env);
    Ok(())
}

pub(crate) fn entry(
    env: &Env,
    pid: &BytesN<32>,
    award: &BytesN<32>,
    release: &BytesN<32>,
) -> Result<ReleaseEntry, PoolError> {
    storage::release(env, pid, award, release).ok_or(PoolError::NotFound)
}

pub(crate) fn require_new_entry(
    env: &Env,
    pid: &BytesN<32>,
    award: &BytesN<32>,
    release: &BytesN<32>,
) -> Result<(), PoolError> {
    if storage::release_exists(env, pid, award, release) {
        return Err(PoolError::AlreadyExists);
    }
    Ok(())
}

pub(crate) fn open_entry(
    env: &Env,
    pid: &BytesN<32>,
    award: &BytesN<32>,
    record: &mut Award,
    release: &BytesN<32>,
    entry: &ReleaseEntry,
) -> Result<(), PoolError> {
    record.scheduled = math::add(record.scheduled, entry.amount)?;
    storage::set_release(env, pid, award, release, entry);
    storage::set_award(env, pid, award, record);
    Ok(())
}

fn close_entry(
    record: &mut Award,
    release: &BytesN<32>,
    entry: &ReleaseEntry,
) -> Result<(), PoolError> {
    record.scheduled = math::sub(record.scheduled, entry.amount)?;
    if record.open_request.as_ref() == Some(release) {
        record.open_request = None;
    }
    Ok(())
}

fn pay_entry(
    env: &Env,
    pid: &BytesN<32>,
    pool: &mut Pool,
    award: &BytesN<32>,
    release: &BytesN<32>,
    mut entry: ReleaseEntry,
) -> Result<(Award, Payout), PoolError> {
    let mut record = access::award(env, pid, award)?;
    close_entry(&mut record, release, &entry)?;
    entry.state = EntryState::Executed;
    storage::set_release(env, pid, award, release, &entry);
    let payout = payout::pay(env, pid, pool, award, &mut record, entry.amount)?;
    Ok((record, payout))
}
