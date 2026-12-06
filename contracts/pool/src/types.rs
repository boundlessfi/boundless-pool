// SPDX-License-Identifier: MIT
use soroban_sdk::{contracttype, Address, BytesN, MuxedAddress, String, Vec};

use crate::errors::PoolError;
use crate::limits::SETTLEMENT_EXECUTE_WINDOW;

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigV1 {
    pub version: u32,
    pub initialized_at: u64,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminProposal {
    pub admin: Address,
    pub expires_at: u64,
}

// The Resolver from `effective_at`, until then the one in `Resolver`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolverPending {
    pub resolver: Address,
    pub effective_at: u64,
}

// The guardian from `effective_at`, until then the one in `Guardian`.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GuardianPending {
    pub guardian: Address,
    pub effective_at: u64,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StopIncident {
    pub started_at: u64,
    pub renewed: bool,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TimelockChange {
    pub secs: u64,
    pub effective_at: u64,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpgradeProposal {
    pub wasm_hash: BytesN<32>,
    pub version: String,
    pub proposed_at: u64,
    pub executable_at: u64,
    pub expires_at: u64,
    pub stop_renewed: bool,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenInfo {
    pub issuer: Option<Address>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FeeGrant {
    pub fee_bps: u32,
    pub expires_at: u64,
}

#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum FeeMode {
    OnTop,
    FromRelease,
}

#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum PoolStatus {
    Open,
    Cancelled,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PoolWindows {
    pub settle_grace: u64,
    pub settlement_notice: u64,
    pub goal_extension_max: u64,
    pub owner_settle_extension_max: u64,
    pub long_stop: u64,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PoolTerms {
    pub token: Address,
    pub fee_bps: u32,
    pub fee_mode: FeeMode,
    pub goal: Option<i128>,
    pub goal_by: Option<u64>,
    pub settle_by: u64,
    pub windows: PoolWindows,
    pub locked: bool,
    pub review_secs: u64,
    pub manager: Option<Address>,
    pub manager_allowance: i128,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pool {
    pub owner: Address,
    pub pool_id: BytesN<32>,
    pub token: Address,
    pub token_issuer: Option<Address>,
    pub fee_bps: u32,
    pub fee_mode: FeeMode,
    pub goal: Option<i128>,
    pub goal_by: Option<u64>,
    pub goal_extended: bool,
    pub settle_by: u64,
    pub settle_by_original: u64,
    pub windows: PoolWindows,
    pub locked: bool,
    pub review_secs: u64,
    pub cosign: bool,
    pub manager: Option<Address>,
    pub manager_allowance: i128,
    pub manager_allocated: i128,
    pub owner_funded: i128,
    pub backer_funded: i128,
    pub allocated: i128,
    pub released: i128,
    pub withdrawn: i128,
    pub refundable: i128,
    pub residual_held: i128,
    pub settlement_requested: bool,
    pub pending_settlement: Option<BytesN<32>>,
    pub status: PoolStatus,
}

impl Pool {
    #[must_use]
    pub fn long_stop(&self) -> u64 {
        // Saturates: a pool from before 3.4.0 may hold any settle_by, and the
        // deadline must always compute.
        self.settle_by.saturating_add(self.windows.long_stop)
    }

    pub fn unallocated(&self) -> Result<i128, PoolError> {
        // Fund and withdraw cycles can grow owner_funded far past the money held,
        // so withdrawn comes off first to keep every step within range.
        self.owner_funded
            .checked_sub(self.withdrawn)
            .and_then(|owner_net| owner_net.checked_add(self.backer_funded))
            .and_then(|funded| funded.checked_sub(self.allocated))
            .ok_or(PoolError::InvalidAmount)
    }

    pub fn withdrawable(&self) -> Result<i128, PoolError> {
        // Backers' open contributions stay covered, so a cancel right after a
        // withdrawal still refunds each of them in full. Awards count against
        // the owner's money first; once they reach into the backers', nothing
        // is withdrawable.
        self.unallocated()?
            .checked_sub(self.backer_funded)
            .map(|spare| spare.max(0))
            .ok_or(PoolError::InvalidAmount)
    }

    #[must_use]
    pub fn goal_met(&self) -> bool {
        self.goal.is_some_and(|goal| self.backer_funded >= goal)
    }

    #[must_use]
    pub fn goal_missed(&self, now: u64) -> bool {
        self.goal_by.is_some_and(|goal_by| now >= goal_by) && !self.goal_met()
    }

    pub fn overdue(&self, now: u64) -> Result<bool, PoolError> {
        if now < self.settle_by.saturating_add(self.windows.settle_grace) {
            return Ok(false);
        }
        // Awarded but unreleased money counts, so a crowdfund whose builder
        // stopped delivering can be settled.
        Ok(self.unallocated()? > 0 || self.allocated > self.released)
    }
}

#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum CancelReason {
    Owner,
    GoalMissed,
    LongStop,
    Settlement,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DueItem {
    pub amount: i128,
    pub due_at: u64,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Award {
    pub recipient: MuxedAddress,
    pub amount: i128,
    pub released: i128,
    pub scheduled: i128,
    pub held: i128,
    pub due: Vec<DueItem>,
    pub expires_at: Option<u64>,
    pub open_request: Option<BytesN<32>>,
    pub by_manager: bool,
}

impl Award {
    pub fn releasable(&self) -> Result<i128, PoolError> {
        self.amount
            .checked_sub(self.released)
            .and_then(|unreleased| unreleased.checked_sub(self.scheduled))
            .ok_or(PoolError::InvalidAmount)
    }

    pub fn requestable(&self, now: u64) -> Result<i128, PoolError> {
        let due_now = if self.due.is_empty() {
            Some(self.amount)
        } else {
            self.due
                .iter()
                .take_while(|item| item.due_at <= now)
                .try_fold(0i128, |sum, item| sum.checked_add(item.amount))
        };
        // The owner may release ahead of the schedule, so released and
        // scheduled can exceed what is due.
        due_now
            .and_then(|due| due.checked_sub(self.released))
            .and_then(|unpaid| unpaid.checked_sub(self.scheduled))
            .map(|unpaid| unpaid.max(0))
            .ok_or(PoolError::InvalidAmount)
    }
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Contribution {
    pub amount: i128,
    pub refunded: Option<i128>,
}

#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum EntryKind {
    Scheduled,
    Requested,
    AwaitingApproval,
}

#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum EntryState {
    Pending,
    Disputed,
    Executed,
    Cancelled,
    Voided,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseEntry {
    pub amount: i128,
    pub not_before: u64,
    pub kind: EntryKind,
    pub state: EntryState,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Ground {
    Overdue,
    Disputed(BytesN<32>, BytesN<32>),
    OwnerRequest,
}

#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum SettlementState {
    Proposed,
    Executed,
    Withdrawn,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Settlement {
    pub ground: Ground,
    pub actions_hash: BytesN<32>,
    pub proposed_at: u64,
    pub executable_at: u64,
    pub state: SettlementState,
}

impl Settlement {
    #[must_use]
    pub fn expires_at(&self) -> u64 {
        // Computed from the stored executable_at, so the stored type is
        // unchanged and a settlement proposed under 3.3.0 expires too.
        self.executable_at.saturating_add(SETTLEMENT_EXECUTE_WINDOW)
    }
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AwardItem {
    pub award: BytesN<32>,
    pub recipient: MuxedAddress,
    pub amount: i128,
    pub pay_now: bool,
    pub expires_at: Option<u64>,
    pub due: Vec<DueItem>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RefundItem {
    pub from: Address,
    pub contribution: BytesN<32>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SettlementAction {
    Award(BytesN<32>, MuxedAddress, i128),
    PayRequest(BytesN<32>, BytesN<32>),
    Drop(BytesN<32>, BytesN<32>),
    Reduce(BytesN<32>, i128),
    Cancel,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TokenRegistration {
    pub token: Address,
    pub issuer: Option<Address>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PoolConfig {
    pub admin: Address,
    pub fee_account: Address,
    pub default_fee_bps: u32,
    pub fee_authority: Address,
    pub resolver: Address,
    pub timelock_secs: u64,
    pub tokens: Vec<TokenRegistration>,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigView {
    pub config: ConfigV1,
    pub admin: Address,
    pub fee_account: Address,
    pub default_fee_bps: u32,
    pub fee_authority: Address,
    pub resolver: Address,
    pub entries_paused: bool,
    pub upgrades_renounced: bool,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StopState {
    pub until: u64,
    pub started_at: u64,
    pub renewed: bool,
}
