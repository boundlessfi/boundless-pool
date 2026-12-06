// SPDX-License-Identifier: MIT
use core::ops::RangeInclusive;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CONFIG_VERSION: u32 = 1;

pub const MAX_FEE_BPS: u32 = 1_000;
pub const BPS_DENOMINATOR: i128 = 10_000;

pub const HOUR: u64 = 3_600;
pub const DAY: u64 = 24 * HOUR;

pub const MAX_BATCH: u32 = 18;
pub const MAX_DUE_ITEMS: u32 = 20;
pub const MAX_REVIEW: u64 = 30 * DAY;

#[cfg(not(feature = "upgrade-test"))]
pub const SETTLE_GRACE_BOUNDS: RangeInclusive<u64> = 14 * DAY..=90 * DAY;
// The test V2 of TEST-PLAN U6 raises the protective bound, so B9 can show that
// a live pool keeps the windows it was created with.
#[cfg(feature = "upgrade-test")]
pub const SETTLE_GRACE_BOUNDS: RangeInclusive<u64> = 21 * DAY..=90 * DAY;
pub const SETTLEMENT_NOTICE_BOUNDS: RangeInclusive<u64> = 7 * DAY..=30 * DAY;
pub const GOAL_EXTENSION_BOUNDS: RangeInclusive<u64> = 0..=30 * DAY;
pub const OWNER_SETTLE_EXTENSION_BOUNDS: RangeInclusive<u64> = 0..=90 * DAY;
pub const LONG_STOP_BOUNDS: RangeInclusive<u64> = 365 * DAY..=730 * DAY;
pub const RESOLVER_SETTLE_EXTENSION_MAX: u64 = 365 * DAY;
pub const SETTLE_BY_MAX_AHEAD: u64 = 1_095 * DAY;
pub const SETTLEMENT_EXECUTE_WINDOW: u64 = 30 * DAY;
// The first byte of the award ids settlements use, which `award` refuses.
pub const SETTLEMENT_AWARD_ID_BYTE: u8 = 0xFF;

pub const STOP_MAX: u64 = 72 * HOUR;
pub const STOP_RENEWAL_SLACK: u64 = 24 * HOUR;

#[cfg(not(feature = "testnet"))]
pub const MIN_TIMELOCK: u64 = 7 * DAY;
#[cfg(feature = "testnet")]
pub const MIN_TIMELOCK: u64 = 0;

#[cfg(not(feature = "testnet"))]
pub const PRE_INIT_TIMELOCK: u64 = DAY;
#[cfg(feature = "testnet")]
pub const PRE_INIT_TIMELOCK: u64 = 0;

// How long a Resolver change waits before it is in force.
#[cfg(not(feature = "testnet"))]
pub const RESOLVER_CHANGE_DELAY: u64 = 48 * HOUR;
#[cfg(feature = "testnet")]
pub const RESOLVER_CHANGE_DELAY: u64 = 0;

pub const MAX_TIMELOCK: u64 = 30 * DAY;
pub const UPGRADE_APPLY_WINDOW: u64 = 30 * DAY;
pub const ADMIN_PENDING_WINDOW: u64 = 7 * DAY;
pub const FEE_GRANT_MAX: u64 = 30 * DAY;

// The Wasm of the events contract 1.8.0, which this address ran before pool v1
// and which can't see a pool. Testnet holds the same Wasm, so both builds
// refuse it once a pool is funded.
pub const EVENTS_V1_8_0_WASM_HASH: [u8; 32] = [
    0xac, 0xf7, 0x0c, 0xa0, 0x19, 0xf7, 0x5e, 0xe6, 0xbc, 0x60, 0xf7, 0x80, 0x62, 0x54, 0xdf, 0xb3,
    0x50, 0x8f, 0xd5, 0xa7, 0x66, 0x34, 0xc7, 0x08, 0x97, 0x7e, 0x60, 0x30, 0x87, 0x0d, 0xc6, 0x54,
];

pub const TTL_REFRESH_MARGIN_LEDGERS: u32 = 17_280;
