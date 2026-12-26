// SPDX-License-Identifier: MIT
use core::cmp::max;

use soroban_sdk::{Address, Env};

use crate::access;
use crate::address;
use crate::errors::PoolError;
use crate::events;
use crate::limits::{MIN_GUARDIAN_CHANGE_DELAY, RESOLVER_CHANGE_DELAY};
use crate::storage;
use crate::types::{GuardianPending, ResolverPending};
use crate::upgrade;

// A Resolver or guardian change takes effect at its effective_at with no
// call: from then every read takes the pending entry, and the next change to
// that role moves it into place before writing its own.

fn in_force(env: &Env, effective_at: u64) -> bool {
    env.ledger().timestamp() >= effective_at
}

pub(crate) fn resolver_in_force(env: &Env) -> Option<Address> {
    match storage::resolver_pending(env) {
        Some(change) if in_force(env, change.effective_at) => Some(change.resolver),
        _ => storage::resolver(env),
    }
}

pub(crate) fn guardian_in_force(env: &Env) -> Option<Address> {
    match storage::guardian_pending(env) {
        Some(change) if in_force(env, change.effective_at) => Some(change.guardian),
        _ => storage::guardian(env),
    }
}

// A change not yet in force.
pub(crate) fn resolver_pending(env: &Env) -> Option<ResolverPending> {
    storage::resolver_pending(env).filter(|change| !in_force(env, change.effective_at))
}

pub(crate) fn guardian_pending(env: &Env) -> Option<GuardianPending> {
    storage::guardian_pending(env).filter(|change| !in_force(env, change.effective_at))
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Role {
    Admin,
    Resolver,
    Guardian,
}

// The admin, the Resolver and the guardian are three addresses. A change to
// one names none of the others' addresses, in force or pending, so no address
// ever holds two of the roles once each change is in force.
pub(crate) fn require_unheld(env: &Env, candidate: &Address, role: Role) -> Result<(), PoolError> {
    let now = env.ledger().timestamp();
    let pending_admin = storage::admin_pending(env)
        .filter(|proposal| now < proposal.expires_at)
        .map(|proposal| proposal.admin);
    let held = [
        (Role::Admin, storage::admin(env)),
        (Role::Admin, pending_admin),
        (Role::Resolver, resolver_in_force(env)),
        (
            Role::Resolver,
            resolver_pending(env).map(|change| change.resolver),
        ),
        (Role::Guardian, guardian_in_force(env)),
        (
            Role::Guardian,
            guardian_pending(env).map(|change| change.guardian),
        ),
    ];
    if held
        .iter()
        .any(|(holder, address)| *holder != role && address.as_ref() == Some(candidate))
    {
        return Err(PoolError::InvalidArgument);
    }
    Ok(())
}

// Moves a Resolver change that has taken effect into `Resolver` and removes
// its pending entry, so the stored key names the Resolver in force.
pub(crate) fn store_resolver_in_force(env: &Env) {
    if let Some(change) = storage::resolver_pending(env) {
        if in_force(env, change.effective_at) {
            storage::set_resolver(env, &change.resolver);
            storage::remove_resolver_pending(env);
        }
    }
}

// The same for a guardian change.
pub(crate) fn store_guardian_in_force(env: &Env) {
    if let Some(change) = storage::guardian_pending(env) {
        if in_force(env, change.effective_at) {
            storage::set_guardian(env, &change.guardian);
            storage::remove_guardian_pending(env);
        }
    }
}

// Naming the Resolver in force drops a pending change.
pub(crate) fn change_resolver(env: &Env, resolver: &Address) {
    store_resolver_in_force(env);
    if storage::resolver(env).as_ref() == Some(resolver) {
        storage::remove_resolver_pending(env);
    } else {
        let effective_at = env
            .ledger()
            .timestamp()
            .saturating_add(RESOLVER_CHANGE_DELAY);
        storage::set_resolver_pending(
            env,
            &ResolverPending {
                resolver: resolver.clone(),
                effective_at,
            },
        );
    }
}

pub(crate) fn propose_guardian(
    env: &Env,
    admin: Address,
    guardian: Address,
) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    address::check_role(&guardian)?;
    require_unheld(env, &guardian, Role::Guardian)?;
    // A guardian is replaced, never removed, and naming the one in force
    // would change nothing.
    let current = guardian_in_force(env);
    if current.as_ref() == Some(&guardian) {
        return Err(PoolError::InvalidArgument);
    }
    let timelock = upgrade::timelock_in_force(env)?;
    let delay = if current.is_some() {
        max(timelock, MIN_GUARDIAN_CHANGE_DELAY)
    } else {
        timelock
    };
    let effective_at = env.ledger().timestamp().saturating_add(delay);
    store_guardian_in_force(env);
    storage::set_guardian_pending(
        env,
        &GuardianPending {
            guardian: guardian.clone(),
            effective_at,
        },
    );
    events::GuardianProposed {
        guardian,
        effective_at,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn cancel_guardian(env: &Env, admin: Address) -> Result<(), PoolError> {
    access::require_admin(env, &admin)?;
    let change = guardian_pending(env).ok_or(PoolError::WrongState)?;
    storage::remove_guardian_pending(env);
    events::GuardianProposalCancelled {
        guardian: change.guardian,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn cancel_admin(env: &Env, guardian: Address) -> Result<(), PoolError> {
    access::require_guardian(env, &guardian)?;
    let proposal = storage::admin_pending(env).ok_or(PoolError::WrongState)?;
    storage::remove_admin_pending(env);
    storage::remove_admin_pending_from(env);
    events::GuardianAdminCancelled {
        admin: proposal.admin,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}

pub(crate) fn cancel_resolver(env: &Env, guardian: Address) -> Result<(), PoolError> {
    access::require_guardian(env, &guardian)?;
    let change = resolver_pending(env).ok_or(PoolError::WrongState)?;
    storage::remove_resolver_pending(env);
    events::GuardianResolverCancelled {
        resolver: change.resolver,
    }
    .publish(env);
    storage::extend_instance(env);
    Ok(())
}
