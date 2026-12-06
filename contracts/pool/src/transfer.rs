// SPDX-License-Identifier: MIT
use soroban_sdk::{token::TokenClient, Address, Env, MuxedAddress};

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
pub(crate) fn try_send(env: &Env, token: &Address, to: &MuxedAddress, amount: i128) -> bool {
    let outcome =
        TokenClient::new(env, token).try_transfer(&env.current_contract_address(), to, &amount);
    matches!(outcome, Ok(Ok(())))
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
