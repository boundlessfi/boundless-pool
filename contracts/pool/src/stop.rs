// SPDX-License-Identifier: MIT
use core::cmp::max;

use soroban_sdk::{Address, Env};

use crate::access;
use crate::errors::PoolError;
use crate::events;
use crate::governance;
use crate::limits::{MIN_STOP_GAP, STOP_MAX, STOP_RENEWAL_SLACK};
use crate::storage;
use crate::types::{StopIncident, StopState};
use crate::upgrade;

pub(crate) fn holds(env: &Env) -> bool {
    env.ledger().timestamp() < storage::stopped_until(env)
}

pub(crate) fn end(env: &Env) {
    if holds(env) {
        storage::set_stopped_until(env, env.ledger().timestamp());
    }
}

pub(crate) fn hold(env: &Env, admin: Address, until: u64) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    let renewal = holds(env);
    if renewal {
        renew_incident(env, until)?;
    } else {
        open_incident(env, until)?;
    }
    storage::set_stopped_until(env, until);
    events::Stopped { until, renewal }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

fn open_incident(env: &Env, until: u64) -> Result<(), PoolError> {
    let now = env.ledger().timestamp();
    if until <= now || until > now.saturating_add(STOP_MAX) {
        return Err(PoolError::LimitExceeded);
    }
    // A stop blocks exits, so incidents back to back could hold funds with no
    // end. Between two incidents exits stay open for MIN_STOP_GAP, or for the
    // timelock in force if longer, counted from when the last one ended.
    let gap = max(upgrade::timelock_in_force(env)?, MIN_STOP_GAP);
    if storage::stop_incident(env).is_some()
        && now < storage::stopped_until(env).saturating_add(gap)
    {
        return Err(PoolError::LimitExceeded);
    }
    storage::set_stop_incident(
        env,
        &StopIncident {
            started_at: now,
            renewed: false,
        },
    );
    Ok(())
}

fn renew_incident(env: &Env, until: u64) -> Result<(), PoolError> {
    // Someone besides the admin can always end a renewed stop, and cancel the
    // upgrade it waits for.
    if governance::guardian_in_force(env).is_none() {
        return Err(PoolError::LimitExceeded);
    }
    let mut incident = storage::stop_incident(env).ok_or(PoolError::LimitExceeded)?;
    let mut proposal = storage::upgrade_proposal(env).ok_or(PoolError::LimitExceeded)?;
    if incident.renewed
        || proposal.stop_renewed
        || until <= storage::stopped_until(env)
        || until > proposal.executable_at.saturating_add(STOP_RENEWAL_SLACK)
    {
        return Err(PoolError::LimitExceeded);
    }
    incident.renewed = true;
    proposal.stop_renewed = true;
    storage::set_stop_incident(env, &incident);
    storage::set_upgrade_proposal(env, &proposal);
    Ok(())
}

pub(crate) fn lift(env: &Env, admin: Address) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    end_holding(env)?;
    events::StopLifted {}.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn guardian_lift(env: &Env, guardian: Address) -> Result<(), PoolError> {
    access::require_guardian(env, &guardian)?;
    // The admin's first stop of an incident runs its course, at most
    // STOP_MAX. The guardian ends a stop only once it has been renewed, the
    // one way a stop holds the exits past STOP_MAX.
    let renewed = storage::stop_incident(env).is_some_and(|incident| incident.renewed);
    if !renewed {
        return Err(PoolError::WrongState);
    }
    end_holding(env)?;
    events::GuardianStopLifted {}.publish(env);
    storage::extend_instance(env);
    Ok(())
}

fn end_holding(env: &Env) -> Result<(), PoolError> {
    if !holds(env) {
        return Err(PoolError::WrongState);
    }
    storage::set_stopped_until(env, env.ledger().timestamp());
    Ok(())
}

pub(crate) fn state(env: &Env) -> Result<Option<StopState>, PoolError> {
    access::require_initialized(env)?;
    Ok(storage::stop_incident(env).map(|incident| StopState {
        until: storage::stopped_until(env),
        started_at: incident.started_at,
        renewed: incident.renewed,
    }))
}
