// SPDX-License-Identifier: MIT
use soroban_sdk::{xdr::ToXdr, Address, BytesN, Env, MuxedAddress, Vec};

use crate::access;
use crate::address::{self, PayeeContext};
use crate::awards;
use crate::cancel;
use crate::errors::PoolError;
use crate::events;
use crate::math;
use crate::releases;
use crate::storage;
use crate::types::{
    Award, CancelReason, EntryState, Ground, Pool, Settlement, SettlementAction, SettlementState,
};

pub(crate) fn request(env: &Env, pid: BytesN<32>) -> Result<(), PoolError> {
    access::require_initialized(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    pool.owner.require_auth();
    if !pool.locked || pool.settlement_requested {
        return Err(PoolError::WrongState);
    }

    pool.settlement_requested = true;
    storage::set_pool(env, &pid, &pool);
    events::SettlementRequested {
        pid,
        owner: pool.owner,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn decline(env: &Env, resolver: Address, pid: BytesN<32>) -> Result<(), PoolError> {
    access::require_initialized(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    access::authorize(&resolver, storage::resolver(env))?;
    if !pool.settlement_requested {
        return Err(PoolError::WrongState);
    }
    // A pending settlement answers the request when it executes, so it is
    // withdrawn first; a decline never leaves one whose ground has gone.
    access::require_no_settlement(&pool)?;

    pool.settlement_requested = false;
    storage::set_pool(env, &pid, &pool);
    events::SettlementRequestDeclined { pid }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn propose(
    env: &Env,
    resolver: Address,
    pid: BytesN<32>,
    settlement: BytesN<32>,
    ground: Ground,
    actions_hash: BytesN<32>,
) -> Result<(), PoolError> {
    access::require_entries_open(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    access::require_no_settlement(&pool)?;
    access::authorize(&resolver, storage::resolver(env))?;
    if storage::settlement_exists(env, &pid, &settlement) {
        return Err(PoolError::AlreadyExists);
    }
    require_ground(env, &pid, &pool, &ground)?;

    let proposed_at = env.ledger().timestamp();
    let executable_at = proposed_at.saturating_add(pool.windows.settlement_notice);
    let record = Settlement {
        ground: ground.clone(),
        actions_hash: actions_hash.clone(),
        proposed_at,
        executable_at,
        state: SettlementState::Proposed,
    };
    storage::set_settlement(env, &pid, &settlement, &record);
    storage::set_settlement_award_ids_reserved(env, &pid, &settlement);
    pool.pending_settlement = Some(settlement.clone());
    storage::set_pool(env, &pid, &pool);
    events::SettlementProposed {
        pid,
        settlement,
        ground,
        actions_hash,
        executable_at,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn execute(
    env: &Env,
    resolver: Address,
    pid: BytesN<32>,
    settlement: BytesN<32>,
    actions: Vec<SettlementAction>,
) -> Result<(), PoolError> {
    access::require_entries_open(env)?;
    let mut pool = access::open_pool(env, &pid)?;
    access::require_batch(actions.len())?;
    access::authorize(&resolver, storage::resolver(env))?;
    let mut record = proposed(env, &pid, &settlement)?;
    let now = env.ledger().timestamp();
    if now < record.executable_at {
        return Err(PoolError::TooEarly);
    }
    // A settlement left unexecuted would hold the pool's SettlementPending
    // refusals for good; after its window anyone expires it instead.
    if now >= record.expires_at() {
        return Err(PoolError::TooLate);
    }
    if env.crypto().sha256(&actions.clone().to_xdr(env)).to_bytes() != record.actions_hash {
        return Err(PoolError::InvalidArgument);
    }
    require_ground(env, &pid, &pool, &record.ground)?;
    let reserved_ids = storage::settlement_award_ids_reserved(env, &pid, &settlement);
    check_actions(env, &pid, &record.ground, &actions, reserved_ids)?;

    record.state = SettlementState::Executed;
    storage::set_settlement(env, &pid, &settlement, &record);
    pool.pending_settlement = None;
    pool.settlement_requested = false;
    // The owner can name any address its manager during the notice, so the
    // manager rule would let it veto a settlement award the Resolver chose.
    let payees = awards::payee_context(env, &pool, None)?;
    let mut applied = 0;
    let mut skipped = 0;
    for action in actions.iter() {
        if apply(env, &pid, &mut pool, &payees, &resolver, action)? {
            applied += 1;
        } else {
            skipped += 1;
        }
    }
    storage::set_pool(env, &pid, &pool);
    events::SettlementExecuted {
        pid,
        settlement,
        applied,
        skipped,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn withdraw(
    env: &Env,
    resolver: Address,
    pid: BytesN<32>,
    settlement: BytesN<32>,
) -> Result<(), PoolError> {
    access::require_initialized(env)?;
    let pool = access::pool(env, &pid)?;
    access::authorize(&resolver, storage::resolver(env))?;
    let record = proposed(env, &pid, &settlement)?;

    end(env, &pid, pool, &settlement, record);
    events::SettlementWithdrawn { pid, settlement }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn expire(env: &Env, pid: BytesN<32>, settlement: BytesN<32>) -> Result<(), PoolError> {
    access::require_initialized(env)?;
    let pool = access::pool(env, &pid)?;
    let record = proposed(env, &pid, &settlement)?;
    if env.ledger().timestamp() < record.expires_at() {
        return Err(PoolError::TooEarly);
    }

    end(env, &pid, pool, &settlement, record);
    events::SettlementExpired { pid, settlement }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

// A cancel clears pending_settlement but leaves its settlement Proposed, for
// the Resolver to withdraw, or anyone to expire, here.
fn end(
    env: &Env,
    pid: &BytesN<32>,
    mut pool: Pool,
    settlement: &BytesN<32>,
    mut record: Settlement,
) {
    record.state = SettlementState::Withdrawn;
    storage::set_settlement(env, pid, settlement, &record);
    if pool.pending_settlement.as_ref() == Some(settlement) {
        pool.pending_settlement = None;
        storage::set_pool(env, pid, &pool);
    }
}

fn proposed(env: &Env, pid: &BytesN<32>, settlement: &BytesN<32>) -> Result<Settlement, PoolError> {
    let record = storage::settlement(env, pid, settlement).ok_or(PoolError::NotFound)?;
    if record.state != SettlementState::Proposed {
        return Err(PoolError::WrongState);
    }
    Ok(record)
}

fn require_ground(
    env: &Env,
    pid: &BytesN<32>,
    pool: &Pool,
    ground: &Ground,
) -> Result<(), PoolError> {
    let holds = match ground {
        Ground::Overdue => pool.overdue(env.ledger().timestamp())?,
        Ground::Disputed(award, release) => storage::release(env, pid, award, release)
            .is_some_and(|entry| entry.state == EntryState::Disputed),
        Ground::OwnerRequest => pool.locked && pool.settlement_requested,
    };
    if !holds {
        return Err(PoolError::SettlementNotAllowed);
    }
    Ok(())
}

// A settlement proposed from 3.4.0 awards only under reserved ids that no
// award has. Only a settlement creates one, and one is pending on a pool at a
// time, so an award that exists now, before any action applies, existed when
// the settlement was proposed. One proposed earlier keeps the rule it was
// proposed under: any id, skipped at execution if it exists.
fn check_actions(
    env: &Env,
    pid: &BytesN<32>,
    ground: &Ground,
    actions: &Vec<SettlementAction>,
    reserved_ids: bool,
) -> Result<(), PoolError> {
    let fresh_id = |award: &BytesN<32>| {
        !reserved_ids
            || (awards::is_settlement_award_id(award) && !storage::award_exists(env, pid, award))
    };
    let mut cancelled = false;
    for action in actions.iter() {
        let allowed = !cancelled
            && match (ground, &action) {
                (Ground::Disputed(..), SettlementAction::Award(..) | SettlementAction::Cancel) => {
                    false
                }
                (
                    Ground::Disputed(disputed, entry),
                    SettlementAction::PayRequest(award, release)
                    | SettlementAction::Drop(award, release),
                ) => award == disputed && release == entry,
                (Ground::Disputed(disputed, _), SettlementAction::Reduce(award, _)) => {
                    award == disputed
                }
                (_, SettlementAction::Award(award, ..)) => fresh_id(award),
                _ => true,
            };
        if !allowed {
            return Err(PoolError::SettlementNotAllowed);
        }
        match action {
            SettlementAction::Award(_, _, amount) | SettlementAction::Reduce(_, amount) => {
                access::require_positive(amount)?;
            }
            SettlementAction::Cancel => cancelled = true,
            _ => {}
        }
    }
    Ok(())
}

// Each action is capped or skipped against the state it finds, so an owner
// paying out during the notice can't make the settlement fail.
fn apply(
    env: &Env,
    pid: &BytesN<32>,
    pool: &mut Pool,
    payees: &PayeeContext,
    resolver: &Address,
    action: SettlementAction,
) -> Result<bool, PoolError> {
    match action {
        SettlementAction::Award(award, recipient, amount) => {
            award_now(env, pid, pool, payees, award, recipient, amount)
        }
        SettlementAction::PayRequest(award, release) => {
            let Some(entry) = storage::release(env, pid, &award, &release)
                .filter(|entry| entry.state == EntryState::Disputed)
            else {
                return Ok(false);
            };
            releases::require_not_payee(env, pid, &award, resolver)?;
            releases::release_entry(env, pid, pool, &award, &release, entry)?;
            Ok(true)
        }
        SettlementAction::Drop(award, release) => {
            let Some(entry) =
                storage::release(env, pid, &award, &release).filter(releases::needs_resolver)
            else {
                return Ok(false);
            };
            releases::end_entry(env, pid, &award, &release, entry, EntryState::Voided)?;
            Ok(true)
        }
        SettlementAction::Reduce(award, amount) => {
            let Some(mut record) = storage::award(env, pid, &award) else {
                return Ok(false);
            };
            let amount = amount.min(record.releasable()?);
            if amount <= 0 {
                return Ok(false);
            }
            awards::unallocate(env, pid, pool, &award, &mut record, amount)?;
            events::Reduced {
                pid: pid.clone(),
                award,
                amount,
            }
            .publish(env);
            Ok(true)
        }
        SettlementAction::Cancel => {
            cancel::close(env, pid, pool, CancelReason::Settlement)?;
            Ok(true)
        }
    }
}

fn award_now(
    env: &Env,
    pid: &BytesN<32>,
    pool: &mut Pool,
    payees: &PayeeContext,
    award: BytesN<32>,
    recipient: MuxedAddress,
    amount: i128,
) -> Result<bool, PoolError> {
    // Best effort: with reserved ids only an earlier action of this settlement,
    // or a settlement proposed before 3.4.0, finds its id taken.
    if storage::award_exists(env, pid, &award) {
        return Ok(false);
    }
    let amount = amount.min(pool.unallocated()?);
    if amount <= 0 {
        return Ok(false);
    }
    awards::require_goal_met(pool)?;
    address::check_payee(env, payees, &recipient)?;

    pool.allocated = math::add(pool.allocated, amount)?;
    let record = Award {
        recipient,
        amount,
        released: 0,
        scheduled: 0,
        held: 0,
        due: Vec::new(env),
        expires_at: None,
        open_request: None,
        by_manager: false,
    };
    awards::open_award(env, pid, pool, &award, record, true)?;
    Ok(true)
}
