// SPDX-License-Identifier: MIT
//! What the test V2 of TEST-PLAN U6 adds to pool v1. It is built only with
//! `--features upgrade-test` and never released: a stored struct with one
//! field more, read from the entry pool v1 wrote, and a key pool v1 lacks.

use soroban_sdk::{contracttype, Address, Env};

use crate::access;
use crate::errors::PoolError;
use crate::storage::{self, PoolKey};

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigNext {
    pub version: u32,
    pub initialized_at: u64,
    pub upgraded_at: Option<u64>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NextKey {
    UpgradedAt,
}

pub(crate) fn mark_upgraded(env: &Env, admin: Address) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    let now = env.ledger().timestamp();
    let mut config: ConfigNext = env
        .storage()
        .instance()
        .get(&PoolKey::Config)
        .ok_or(PoolError::NotInitialized)?;
    config.upgraded_at = Some(now);
    env.storage().instance().set(&PoolKey::Config, &config);
    env.storage().instance().set(&NextKey::UpgradedAt, &now);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn upgraded_at(env: &Env) -> Option<u64> {
    env.storage().instance().get(&NextKey::UpgradedAt)
}
