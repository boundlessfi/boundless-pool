// SPDX-License-Identifier: MIT
use soroban_sdk::{BytesN, Env};

use crate::access;
use crate::errors::PoolError;
use crate::events;
use crate::releases;
use crate::storage;
use crate::types::{EntryKind, EntryState, ReleaseEntry};

pub(crate) fn request_payment(
    env: &Env,
    pid: BytesN<32>,
    award: BytesN<32>,
    release: BytesN<32>,
    amount: i128,
) -> Result<(), PoolError> {
    access::require_running(env)?;
    let pool = access::open_pool(env, &pid)?;
    access::require_live(env, &pool)?;
    if pool.review_secs == 0 {
        return Err(PoolError::WrongState);
    }
    let mut record = access::award(env, &pid, &award)?;
    // Only the exchange holding a shared account can sign for its M, so a
    // muxed recipient can't ask for itself.
    if record.recipient.id().is_some() {
        return Err(PoolError::Unauthorized);
    }
    record.recipient.address().require_auth();
    if record.open_request.is_some() {
        return Err(PoolError::WrongState);
    }
    releases::require_new_entry(env, &pid, &award, &release)?;
    access::require_positive(amount)?;
    let now = env.ledger().timestamp();
    if amount > record.requestable(now)? {
        return Err(PoolError::InsufficientFunds);
    }

    let not_before = now.saturating_add(pool.review_secs);
    let entry = ReleaseEntry {
        amount,
        not_before,
        kind: EntryKind::Requested,
        state: EntryState::Pending,
    };
    record.open_request = Some(release.clone());
    releases::open_entry(env, &pid, &award, &mut record, &release, &entry)?;
    events::PaymentRequested {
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

pub(crate) fn approve_request(
    env: &Env,
    pid: BytesN<32>,
    award: BytesN<32>,
    release: BytesN<32>,
) -> Result<(), PoolError> {
    access::require_running(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    pool.owner.require_auth();
    let entry = releases::entry(env, &pid, &award, &release)?;
    let open = matches!(entry.state, EntryState::Pending | EntryState::Disputed);
    if entry.kind != EntryKind::Requested || !open {
        return Err(PoolError::WrongState);
    }

    releases::release_entry(env, &pid, &mut pool, &award, &release, entry)?;
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn dispute(
    env: &Env,
    pid: BytesN<32>,
    award: BytesN<32>,
    release: BytesN<32>,
) -> Result<(), PoolError> {
    access::require_initialized(env)?;
    let pool = access::open_pool(env, &pid)?;
    pool.owner.require_auth();
    let mut entry = releases::entry(env, &pid, &award, &release)?;
    if entry.kind != EntryKind::Requested || entry.state != EntryState::Pending {
        return Err(PoolError::WrongState);
    }
    if env.ledger().timestamp() >= entry.not_before {
        return Err(PoolError::TooLate);
    }

    entry.state = EntryState::Disputed;
    storage::set_release(env, &pid, &award, &release, &entry);
    events::Disputed {
        pid,
        award,
        release,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}
