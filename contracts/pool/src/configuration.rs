// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, Env};

use crate::access;
use crate::address;
use crate::errors::PoolError;
use crate::events;
use crate::governance::{self, Role};
use crate::limits::{ADMIN_PENDING_WINDOW, FEE_GRANT_MAX, MAX_FEE_BPS};
use crate::storage;
use crate::types::{AdminProposal, ConfigView, FeeGrant, TokenInfo, TokenRegistration};
use crate::upgrade;

pub(crate) fn check_default_fee(fee_bps: u32) -> Result<(), PoolError> {
    if fee_bps > MAX_FEE_BPS {
        return Err(PoolError::InvalidArgument);
    }
    Ok(())
}

pub(crate) fn register_token(
    env: &Env,
    registration: &TokenRegistration,
    fee_account: &Address,
) -> Result<(), PoolError> {
    address::check_token(&registration.token)?;
    let is_native = registration.token == address::native_asset(env);
    if is_native != registration.issuer.is_none()
        || registration.issuer.as_ref() == Some(fee_account)
    {
        return Err(PoolError::InvalidArgument);
    }
    address::check_issuer(env, &registration.token, &registration.issuer)?;
    if storage::token(env, &registration.token).is_some() {
        return Err(PoolError::AlreadyExists);
    }
    storage::set_token(
        env,
        &registration.token,
        &TokenInfo {
            issuer: registration.issuer.clone(),
        },
    );
    events::TokenAdded {
        token: registration.token.clone(),
        issuer: registration.issuer.clone(),
    }
    .publish(env);
    Ok(())
}

pub(crate) fn propose_admin(
    env: &Env,
    admin: Address,
    new_admin: Address,
) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    address::check_role(&new_admin)?;
    governance::require_unheld(env, &new_admin, Role::Admin)?;
    // The new admin accepts one timelock in force from now, for the window
    // after that.
    let from = env
        .ledger()
        .timestamp()
        .saturating_add(upgrade::timelock_in_force(env)?);
    let expires_at = from.saturating_add(ADMIN_PENDING_WINDOW);
    storage::set_admin_pending(
        env,
        &AdminProposal {
            admin: new_admin.clone(),
            expires_at,
        },
    );
    storage::set_admin_pending_from(env, from);
    events::AdminProposed {
        admin: new_admin,
        expires_at,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn accept_admin(env: &Env, new_admin: Address) -> Result<(), PoolError> {
    access::require_initialized(env)?;
    let pending = storage::admin_pending(env).ok_or(PoolError::Unauthorized)?;
    access::authorize(&new_admin, Some(pending.admin))?;
    let now = env.ledger().timestamp();
    // A rotation proposed before 3.4.0 has no AdminPendingFrom and is taken
    // as it was proposed.
    if now < storage::admin_pending_from(env).unwrap_or(0) {
        return Err(PoolError::TooEarly);
    }
    if now >= pending.expires_at {
        return Err(PoolError::TooLate);
    }
    governance::require_unheld(env, &new_admin, Role::Admin)?;
    storage::set_admin(env, &new_admin);
    storage::remove_admin_pending(env);
    storage::remove_admin_pending_from(env);
    events::AdminChanged { admin: new_admin }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn set_default_fee(env: &Env, admin: Address, fee_bps: u32) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    check_default_fee(fee_bps)?;
    storage::set_default_fee_bps(env, fee_bps);
    events::DefaultFeeSet { fee_bps }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn set_fee_account(
    env: &Env,
    admin: Address,
    account: Address,
) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    address::check_fee_account(env, &account)?;
    storage::set_fee_account(env, &account);
    events::FeeAccountSet { account }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn set_fee_authority(
    env: &Env,
    admin: Address,
    authority: Address,
) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    address::check_role(&authority)?;
    storage::set_fee_authority(env, &authority);
    events::FeeAuthoritySet { authority }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn grant_fee(
    env: &Env,
    fee_authority: Address,
    owner: Address,
    pool_id: BytesN<32>,
    fee_bps: u32,
    expires_at: u64,
) -> Result<(), PoolError> {
    access::require_initialized(env)?;
    access::authorize(&fee_authority, storage::fee_authority(env))?;
    let default_fee_bps = storage::default_fee_bps(env).ok_or(PoolError::NotInitialized)?;
    let now = env.ledger().timestamp();
    if fee_bps >= default_fee_bps
        || expires_at <= now
        || expires_at > now.saturating_add(FEE_GRANT_MAX)
    {
        return Err(PoolError::InvalidArgument);
    }
    let pid = storage::pool_key(env, &owner, &pool_id);
    if storage::pool_exists(env, &pid) {
        return Err(PoolError::AlreadyExists);
    }
    storage::set_fee_grant(
        env,
        &pid,
        &FeeGrant {
            fee_bps,
            expires_at,
        },
    );
    events::FeeGranted {
        pid,
        fee_bps,
        expires_at,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn set_resolver(env: &Env, admin: Address, resolver: Address) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    address::check_role(&resolver)?;
    governance::require_unheld(env, &resolver, Role::Resolver)?;
    governance::change_resolver(env, &resolver);
    events::ResolverSet { resolver }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn add_token(
    env: &Env,
    admin: Address,
    token: Address,
    issuer: Option<Address>,
) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    let fee_account = storage::fee_account(env).ok_or(PoolError::NotInitialized)?;
    register_token(env, &TokenRegistration { token, issuer }, &fee_account)?;
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn remove_token(env: &Env, admin: Address, token: Address) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    if storage::token(env, &token).is_none() {
        return Err(PoolError::TokenNotSupported);
    }
    storage::remove_token(env, &token);
    events::TokenRemoved { token }.publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn view(env: &Env) -> Result<ConfigView, PoolError> {
    let missing = PoolError::NotInitialized;
    Ok(ConfigView {
        config: storage::config(env).ok_or(missing)?,
        admin: storage::admin(env).ok_or(missing)?,
        fee_account: storage::fee_account(env).ok_or(missing)?,
        default_fee_bps: storage::default_fee_bps(env).ok_or(missing)?,
        fee_authority: storage::fee_authority(env).ok_or(missing)?,
        resolver: governance::resolver_in_force(env).ok_or(missing)?,
        entries_paused: storage::entries_paused(env),
        upgrades_renounced: storage::upgrades_renounced(env),
    })
}

pub(crate) fn admin_pending(env: &Env) -> Result<Option<AdminProposal>, PoolError> {
    access::require_initialized(env)?;
    Ok(storage::admin_pending(env))
}

pub(crate) fn token_info(env: &Env, token: Address) -> Result<Option<TokenInfo>, PoolError> {
    access::require_initialized(env)?;
    Ok(storage::token(env, &token))
}
