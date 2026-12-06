// SPDX-License-Identifier: MIT
use crate::errors::PoolError;

pub(crate) fn add(augend: i128, addend: i128) -> Result<i128, PoolError> {
    augend.checked_add(addend).ok_or(PoolError::InvalidAmount)
}

pub(crate) fn sub(minuend: i128, subtrahend: i128) -> Result<i128, PoolError> {
    minuend
        .checked_sub(subtrahend)
        .ok_or(PoolError::InvalidAmount)
}

// Rounds down, so a fee never exceeds its rate and pro-rata shares never sum
// past the amount shared.
pub(crate) fn share(amount: i128, numerator: i128, denominator: i128) -> Result<i128, PoolError> {
    amount
        .checked_mul(numerator)
        .and_then(|scaled| scaled.checked_div_euclid(denominator))
        .ok_or(PoolError::InvalidAmount)
}
