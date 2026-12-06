// SPDX-License-Identifier: MIT
use soroban_sdk::{Env, String};

use crate::access;
use crate::address;
use crate::configuration;
use crate::errors::PoolError;
use crate::events;
use crate::limits::{CONFIG_VERSION, VERSION};
use crate::storage;
use crate::types::{ConfigV1, PoolConfig};
use crate::upgrade;

pub(crate) fn deploy(env: &Env, config: PoolConfig) -> Result<(), PoolError> {
    storage::set_admin(env, &config.admin);
    initialize(env, config)
}

pub(crate) fn from_events_v1(env: &Env, config: PoolConfig) -> Result<(), PoolError> {
    if storage::config(env).is_some() {
        return Err(PoolError::AlreadyInitialized);
    }
    if !storage::legacy_version_present(env) {
        return Err(PoolError::NotUpgradedFromEvents);
    }
    access::authorize_admin(env, &config.admin)?;
    if storage::upgrade_proposal(env).is_some() {
        return Err(PoolError::UpgradeNotAllowed);
    }
    initialize(env, config)
}

fn initialize(env: &Env, config: PoolConfig) -> Result<(), PoolError> {
    address::check_role(&config.admin)?;
    address::check_role(&config.fee_authority)?;
    address::check_role(&config.resolver)?;
    address::check_fee_account(env, &config.fee_account)?;
    configuration::check_default_fee(config.default_fee_bps)?;
    upgrade::check_timelock_secs(config.timelock_secs)?;
    if config.resolver == config.admin {
        return Err(PoolError::InvalidArgument);
    }

    storage::set_config(
        env,
        &ConfigV1 {
            version: CONFIG_VERSION,
            initialized_at: env.ledger().timestamp(),
        },
    );
    storage::set_fee_account(env, &config.fee_account);
    storage::set_default_fee_bps(env, config.default_fee_bps);
    storage::set_fee_authority(env, &config.fee_authority);
    storage::set_resolver(env, &config.resolver);
    storage::set_timelock_secs(env, config.timelock_secs);
    storage::set_entries_paused(env, true);
    events::Initialized {
        version: String::from_str(env, VERSION),
        admin: config.admin,
        fee_account: config.fee_account.clone(),
        default_fee_bps: config.default_fee_bps,
        fee_authority: config.fee_authority,
        resolver: config.resolver,
        timelock_secs: config.timelock_secs,
    }
    .publish(env);
    for registration in config.tokens.iter() {
        configuration::register_token(env, &registration, &config.fee_account)?;
    }
    storage::extend_instance(env);
    Ok(())
}
