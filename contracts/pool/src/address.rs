// SPDX-License-Identifier: MIT
use soroban_sdk::token::{StellarAssetClient, TokenClient};
use soroban_sdk::{Address, Bytes, Env, Executable, MuxedAddress, Vec};

use crate::errors::PoolError;

const NATIVE_ASSET_XDR: [u8; 4] = [0; 4];

pub struct PayeeContext {
    pub token: Address,
    pub token_issuer: Option<Address>,
    pub owner: Address,
    pub cosign: bool,
    pub roles: Vec<Address>,
}

#[must_use]
pub fn native_asset(env: &Env) -> Address {
    env.deployer()
        .with_stellar_asset(Bytes::from_array(env, &NATIVE_ASSET_XDR))
        .deployed_address()
}

#[must_use]
pub fn is_stellar_asset(address: &Address) -> bool {
    matches!(address.executable(), Some(Executable::StellarAsset))
}

pub fn check_token(token: &Address) -> Result<(), PoolError> {
    require(is_stellar_asset(token))
}

// The host names a Stellar Asset Contract `native`, or `CODE:ISSUER` with the
// issuer's strkey, so the issuer passed with it must be the one its name gives.
// Called only on a token check_token passed, so only a SAC's code runs.
pub fn check_issuer(env: &Env, token: &Address, issuer: &Option<Address>) -> Result<(), PoolError> {
    let name = TokenClient::new(env, token).name().to_bytes();
    let named = match issuer {
        None => name == Bytes::from_slice(env, b"native"),
        Some(issuer) => {
            let mut suffix = Bytes::from_slice(env, b":");
            suffix.append(&issuer.to_string().to_bytes());
            name.len() > suffix.len() && name.slice(name.len() - suffix.len()..) == suffix
        }
    };
    require(named)
}

pub fn check_role(role: &Address) -> Result<(), PoolError> {
    require(role.exists())
}

pub fn check_fee_account(env: &Env, account: &Address) -> Result<(), PoolError> {
    require(account.exists() && !is_current_contract(env, account) && !is_stellar_asset(account))
}

pub fn check_owner(
    env: &Env,
    owner: &Address,
    token_issuer: &Option<Address>,
) -> Result<(), PoolError> {
    require(
        owner.exists()
            && !is_current_contract(env, owner)
            && !is_stellar_asset(owner)
            && token_issuer.as_ref() != Some(owner),
    )
}

pub fn check_funder(env: &Env, funder: &Address) -> Result<(), PoolError> {
    require(!is_current_contract(env, funder))
}

pub fn check_manager(env: &Env, manager: &Address, owner: &Address) -> Result<(), PoolError> {
    require(manager.exists() && manager != owner && !is_current_contract(env, manager))
}

pub fn check_payee(
    env: &Env,
    context: &PayeeContext,
    recipient: &MuxedAddress,
) -> Result<(), PoolError> {
    let payee = recipient.address();
    let executable = payee.executable();
    let refused = executable.is_none()
        || is_sink(env, context, &payee, executable.as_ref())
        || context.roles.contains(&payee)
        || (payee == context.owner && !context.cosign)
        || (is_muxed_account(recipient, executable.as_ref())
            && !has_authorized_balance(env, &context.token, &payee));
    if refused {
        Err(PoolError::RefusedPayee)
    } else {
        Ok(())
    }
}

fn is_sink(
    env: &Env,
    context: &PayeeContext,
    payee: &Address,
    executable: Option<&Executable>,
) -> bool {
    is_current_contract(env, payee)
        || matches!(executable, Some(Executable::StellarAsset))
        || context.token_issuer.as_ref() == Some(payee)
}

fn is_muxed_account(recipient: &MuxedAddress, executable: Option<&Executable>) -> bool {
    recipient.id().is_some() && matches!(executable, Some(Executable::Account))
}

// Asks the token the same question its transfer asks before crediting a
// holder: an authorized trustline for a G, and for a C an authorized balance,
// or none yet on an asset that doesn't require authorization.
pub(crate) fn has_authorized_balance(env: &Env, token: &Address, holder: &Address) -> bool {
    matches!(
        StellarAssetClient::new(env, token).try_authorized(holder),
        Ok(Ok(true))
    )
}

fn is_current_contract(env: &Env, address: &Address) -> bool {
    *address == env.current_contract_address()
}

fn require(holds: bool) -> Result<(), PoolError> {
    if holds {
        Ok(())
    } else {
        Err(PoolError::InvalidArgument)
    }
}
