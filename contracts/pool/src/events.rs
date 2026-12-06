// SPDX-License-Identifier: MIT
use soroban_sdk::{contractevent, Address, BytesN, String};

use crate::types::{CancelReason, Ground, PoolTerms};

#[contractevent]
pub struct Initialized {
    pub version: String,
    pub admin: Address,
    pub fee_account: Address,
    pub default_fee_bps: u32,
    pub fee_authority: Address,
    pub resolver: Address,
    pub timelock_secs: u64,
}

#[contractevent]
pub struct AdminProposed {
    pub admin: Address,
    pub expires_at: u64,
}

#[contractevent]
pub struct AdminChanged {
    pub admin: Address,
}

#[contractevent]
pub struct DefaultFeeSet {
    pub fee_bps: u32,
}

#[contractevent]
pub struct FeeAccountSet {
    pub account: Address,
}

#[contractevent]
pub struct FeeAuthoritySet {
    pub authority: Address,
}

#[contractevent]
pub struct FeeGranted {
    #[topic]
    pub pid: BytesN<32>,
    pub fee_bps: u32,
    pub expires_at: u64,
}

#[contractevent]
pub struct ResolverSet {
    pub resolver: Address,
}

// Not sparse: a None issuer is written as Void, never left out of the map.
#[contractevent(sparse = false)]
pub struct TokenAdded {
    pub token: Address,
    pub issuer: Option<Address>,
}

#[contractevent]
pub struct TokenRemoved {
    pub token: Address,
}

#[contractevent]
pub struct EntriesPaused {}

#[contractevent]
pub struct EntriesUnpaused {}

#[contractevent]
pub struct Stopped {
    pub until: u64,
    pub renewal: bool,
}

#[contractevent]
pub struct StopLifted {}

#[contractevent]
pub struct TimelockSet {
    pub secs: u64,
    pub effective_at: u64,
}

#[contractevent]
pub struct UpgradeProposed {
    pub wasm_hash: BytesN<32>,
    pub version: String,
    pub executable_at: u64,
    pub expires_at: u64,
}

#[contractevent]
pub struct UpgradeCancelled {
    pub wasm_hash: BytesN<32>,
}

#[contractevent]
pub struct UpgradeCompleted {
    pub wasm_hash: BytesN<32>,
    pub version: String,
}

#[contractevent]
pub struct UpgradesRenounced {}

#[contractevent]
pub struct GuardianProposed {
    pub guardian: Address,
    pub effective_at: u64,
}

#[contractevent]
pub struct GuardianProposalCancelled {
    pub guardian: Address,
}

// The guardian's own events, so a reader tells its calls from the admin's.
#[contractevent]
pub struct GuardianUpgradeCancelled {
    pub wasm_hash: BytesN<32>,
}

#[contractevent]
pub struct GuardianStopLifted {}

#[contractevent]
pub struct GuardianAdminCancelled {
    pub admin: Address,
}

#[contractevent]
pub struct GuardianResolverCancelled {
    pub resolver: Address,
}

#[contractevent]
pub struct PoolCreated {
    #[topic]
    pub pid: BytesN<32>,
    pub owner: Address,
    pub pool_id: BytesN<32>,
    pub terms: PoolTerms,
}

#[contractevent]
pub struct Funded {
    #[topic]
    pub pid: BytesN<32>,
    pub from: Address,
    pub contribution: BytesN<32>,
    pub amount: i128,
    pub fee: i128,
}

#[contractevent]
pub struct FeesSwept {
    #[topic]
    pub token: Address,
    pub amount: i128,
}

#[contractevent]
pub struct FeeDeferred {
    #[topic]
    pub token: Address,
    pub amount: i128,
}

#[contractevent]
pub struct SettleByExtended {
    #[topic]
    pub pid: BytesN<32>,
    pub settle_by: u64,
    pub by_resolver: bool,
}

#[contractevent]
pub struct GoalExtended {
    #[topic]
    pub pid: BytesN<32>,
    pub goal_by: u64,
}

// Not sparse: a removed manager is written as Void, never left out of the map.
#[contractevent(sparse = false)]
pub struct ManagerSet {
    #[topic]
    pub pid: BytesN<32>,
    pub manager: Option<Address>,
    pub allowance: i128,
}

#[contractevent]
pub struct Withdrawn {
    #[topic]
    pub pid: BytesN<32>,
    pub amount: i128,
}

#[contractevent]
pub struct ContributionWithdrawn {
    #[topic]
    pub pid: BytesN<32>,
    pub from: Address,
    pub contribution: BytesN<32>,
    pub amount: i128,
}

#[contractevent]
pub struct Cancelled {
    #[topic]
    pub pid: BytesN<32>,
    pub reason: CancelReason,
    pub refundable: i128,
    pub residual: i128,
    pub residual_paid: i128,
}

#[contractevent(data_format = "vec")]
pub struct Refunded {
    #[topic]
    pub pid: BytesN<32>,
    pub from: Address,
    pub contribution: BytesN<32>,
    pub paid: i128,
}

#[contractevent]
pub struct ResidualClaimed {
    #[topic]
    pub pid: BytesN<32>,
    pub paid: i128,
}

#[contractevent(data_format = "vec")]
pub struct Awarded {
    #[topic]
    pub pid: BytesN<32>,
    pub award: BytesN<32>,
    pub to: Address,
    pub to_muxed_id: Option<u64>,
    pub amount: i128,
    pub released: i128,
    pub fee: i128,
    pub paid: i128,
}

#[contractevent]
pub struct Raised {
    #[topic]
    pub pid: BytesN<32>,
    pub award: BytesN<32>,
    pub amount: i128,
}

#[contractevent]
pub struct Reduced {
    #[topic]
    pub pid: BytesN<32>,
    pub award: BytesN<32>,
    pub amount: i128,
}

#[contractevent]
pub struct ReleaseRequested {
    #[topic]
    pub pid: BytesN<32>,
    pub award: BytesN<32>,
    pub release: BytesN<32>,
    pub amount: i128,
}

#[contractevent(data_format = "vec")]
pub struct Released {
    #[topic]
    pub pid: BytesN<32>,
    pub award: BytesN<32>,
    pub release: BytesN<32>,
    pub to: Address,
    pub to_muxed_id: Option<u64>,
    pub released: i128,
    pub fee: i128,
    pub paid: i128,
}

#[contractevent]
pub struct PaymentDeferred {
    #[topic]
    pub pid: BytesN<32>,
    pub award: BytesN<32>,
    pub held: i128,
}

#[contractevent(data_format = "vec")]
pub struct Claimed {
    #[topic]
    pub pid: BytesN<32>,
    pub award: BytesN<32>,
    pub to: Address,
    pub to_muxed_id: Option<u64>,
    pub paid: i128,
}

#[contractevent]
pub struct Scheduled {
    #[topic]
    pub pid: BytesN<32>,
    pub award: BytesN<32>,
    pub release: BytesN<32>,
    pub amount: i128,
    pub not_before: u64,
}

#[contractevent(data_format = "vec")]
pub struct Executed {
    #[topic]
    pub pid: BytesN<32>,
    pub award: BytesN<32>,
    pub release: BytesN<32>,
    pub to: Address,
    pub to_muxed_id: Option<u64>,
    pub released: i128,
    pub fee: i128,
    pub paid: i128,
}

#[contractevent]
pub struct ScheduleCancelled {
    #[topic]
    pub pid: BytesN<32>,
    pub award: BytesN<32>,
    pub release: BytesN<32>,
    pub amount: i128,
    pub voided: bool,
}

#[contractevent]
pub struct Expired {
    #[topic]
    pub pid: BytesN<32>,
    pub award: BytesN<32>,
    pub returned: i128,
}

#[contractevent]
pub struct PaymentRequested {
    #[topic]
    pub pid: BytesN<32>,
    pub award: BytesN<32>,
    pub release: BytesN<32>,
    pub amount: i128,
    pub not_before: u64,
}

#[contractevent]
pub struct Disputed {
    #[topic]
    pub pid: BytesN<32>,
    pub award: BytesN<32>,
    pub release: BytesN<32>,
}

#[contractevent]
pub struct SettlementRequested {
    #[topic]
    pub pid: BytesN<32>,
    pub owner: Address,
}

#[contractevent]
pub struct SettlementRequestDeclined {
    #[topic]
    pub pid: BytesN<32>,
}

#[contractevent]
pub struct SettlementProposed {
    #[topic]
    pub pid: BytesN<32>,
    pub settlement: BytesN<32>,
    pub ground: Ground,
    pub actions_hash: BytesN<32>,
    pub executable_at: u64,
}

#[contractevent]
pub struct SettlementExecuted {
    #[topic]
    pub pid: BytesN<32>,
    pub settlement: BytesN<32>,
    pub applied: u32,
    pub skipped: u32,
}

#[contractevent]
pub struct SettlementWithdrawn {
    #[topic]
    pub pid: BytesN<32>,
    pub settlement: BytesN<32>,
}

#[contractevent]
pub struct SettlementExpired {
    #[topic]
    pub pid: BytesN<32>,
    pub settlement: BytesN<32>,
}
