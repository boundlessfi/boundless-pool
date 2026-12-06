// SPDX-License-Identifier: MIT
use soroban_sdk::contracterror;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum PoolError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    NotUpgradedFromEvents = 3,
    Unauthorized = 4,
    InvalidAmount = 5,
    InvalidArgument = 6,
    BatchSize = 7,
    AlreadyExists = 8,
    NotFound = 9,
    EntriesPaused = 10,
    Stopped = 11,
    WrongState = 12,
    TooEarly = 13,
    TooLate = 14,
    InsufficientFunds = 15,
    AllowanceExceeded = 16,
    GoalNotMet = 17,
    RefusedPayee = 18,
    TokenNotSupported = 19,
    FeeNotAllowed = 20,
    StaleState = 21,
    TransferFailed = 22,
    SettlementNotAllowed = 23,
    SettlementPending = 24,
    UpgradeNotAllowed = 25,
    LimitExceeded = 26,
}
