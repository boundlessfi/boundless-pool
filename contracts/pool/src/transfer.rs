// SPDX-License-Identifier: MIT
use soroban_sdk::{token::TokenClient, Address, Env, MuxedAddress};

use crate::address;
use crate::errors::PoolError;

pub(crate) fn receive(
    env: &Env,
    token: &Address,
    from: &Address,
    amount: i128,
) -> Result<(), PoolError> {
    // The funder's one approval of the entrypoint also covers this nested
    // transfer, as long as it runs under the same invocation.
    let outcome =
        TokenClient::new(env, token).try_transfer(from, env.current_contract_address(), &amount);
    succeeded(matches!(outcome, Ok(Ok(()))))
}

// try_transfer recovers only the token's own errors. Host errors, a frozen
// ledger entry among them, still abort the whole call.
fn try_send(env: &Env, token: &Address, to: &MuxedAddress, amount: i128) -> bool {
    let outcome =
        TokenClient::new(env, token).try_transfer(&env.current_contract_address(), to, &amount);
    matches!(outcome, Ok(Ok(())))
}

// Every transfer out that must not fail its call asks the token first, as the
// token's own transfer would, and tries none it would refuse. A refused
// transfer is rolled back after it debited the pool, and simulation then
// under-counts the write bytes, so a transaction built from it fails on chain.
// A refusal the question can't see, such as a trustline at its limit, still
// fails the transfer. False means nothing moved.
pub(crate) fn try_send_if_authorized(
    env: &Env,
    token: &Address,
    to: &MuxedAddress,
    amount: i128,
) -> bool {
    address::has_authorized_balance(env, token, &to.address()) && try_send(env, token, to, amount)
}

pub(crate) fn send(
    env: &Env,
    token: &Address,
    to: &MuxedAddress,
    amount: i128,
) -> Result<(), PoolError> {
    succeeded(try_send(env, token, to, amount))
}

fn succeeded(transferred: bool) -> Result<(), PoolError> {
    if transferred {
        Ok(())
    } else {
        Err(PoolError::TransferFailed)
    }
}
