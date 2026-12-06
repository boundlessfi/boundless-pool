// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, Env};

use crate::access;
use crate::errors::PoolError;
use crate::events;
use crate::storage;

pub(crate) fn pause_entries(env: &Env, admin: Address) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    if storage::entries_paused(env) {
        return Err(PoolError::WrongState);
    }
    storage::set_entries_paused(env, true);
    events::EntriesPaused {}.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn unpause(env: &Env, admin: Address) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    if storage::upgrades_renounced(env) {
        return Err(PoolError::UpgradeNotAllowed);
    }
    if !storage::entries_paused(env) {
        return Err(PoolError::WrongState);
    }
    storage::set_entries_paused(env, false);
    events::EntriesUnpaused {}.publish(env);
    storage::extend_instance(env);
    Ok(())
}
