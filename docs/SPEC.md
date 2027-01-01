# boundless-pool v1 specification

Version 3.5.0. Stellar testnet and mainnet run 3.5.0. Not audited.

This is the document a contract engineer builds pool v1 from and an auditor reviews it against. Section 15 lists the choices where the design had more than one reasonable answer, so reviewers can challenge them, and section 14 the questions this version decided or leaves open. The scenario suite, the address matrix, the upgrade replay cases and the property tests are in `TEST-PLAN.md` beside this file.

## Contents

1. Scope and non-goals
2. Versioning and build
3. Conventions
4. Roles and authorization
5. Storage
6. Address rules
7. Fees and rounding
8. Entrypoints
9. The payout procedure
10. Events
11. Invariants
12. The in-place upgrade
13. Error enum
14. Questions and decisions
15. Design decisions
16. Appendix: 1.8.0 key names and event topics

## 1. Scope and non-goals

Pool v1 is an escrow contract with one primitive: a Pool holds one token, takes Contributions, and pays Awards. The platform decides what a program looks like (places, milestones, judging); the contract enforces who can move the money and when.

It serves:

- prize pools for hackathons, bounties and testing quests, paid at award, with partner top-ups;
- grants, with awards over time, releases by amount, scheduled releases, payment requests and disputes;
- crowdfunding, with a goal, a funding date, Resolver-approved releases and pro-rata refunds;
- settlement of stalled pools by a Resolver, after a public notice, under rules agreed at create;
- a long stop that lets anyone wind a pool down a year or more after its settlement date, as the pool set at create.

On 28 December 2026 it replaced the events contract 1.8.0 in place at `CCFVEGOQJEM47LRAJU2LHEK4KTL5VYN7AOGZ2HH2GNHAMXTILNMMJGQZ` (mainnet), after 1.8.0 there had been drained (section 12).

Non-goals:

- No program shape on chain: no pillar, no release kind, no winner positions, no milestone list, no submission, judging or application dates.
- No reputation and no calls to the profile contract. The only cross-contract calls are to tokens: registered ones, and the Stellar Asset Contract being registered, whose `name()` registration reads.
- No manager handoff and no validator propose and accept.
- No 1.8.0 code: no migration entrypoints, no `OpSeen`, no temporary storage, and no reading of 1.8.0's events or contributors.
- No rosters, index lists or global counters. The contract never enumerates; the off-chain indexer does.
- No oracle and no price reads. Pools move fixed token amounts.
- No allowlist of payee Wasm hashes, so any standard smart account can be paid.
- No second init path in production. The canonical address is reached by upgrading the events contract and set up by `init_from_events_v1`. The constructor exists only for fresh deploys (tests and any new address) and runs the same internal init (section 12.3).

## 2. Versioning and build

- Its own repository and Cargo workspace, `boundless-pool`, with one crate, `contracts/pool`, package version `3.5.0`. `version()` and the `version` meta both read the package version at compile time.
- `soroban-sdk = "=30.0.0"`, pinned once as the workspace dependency; no other SDK version is in the workspace. Build with `stellar contract build` from stellar CLI 30 or later: SDK 30 refuses to build Wasm with an older CLI.
- Release profile as the workspace: `overflow-checks = true`, plus checked arithmetic that returns `InvalidAmount` where an overflow is reachable from arguments.
- Contract meta per SEP-46: `version` 3.5.0, `description` and `license` from the package, `source_repo` `github:boundlessfi/boundless-pool` and `home_domain` `boundlessfi.xyz`, as SEP-55 reads them; SEP-58's `bldopt` `--locked`, one flag to an entry as SEP-58 requires, and on a `testnet` build a second `bldopt`, `--features=testnet`, and `network` `testnet`; and the `rsver`, `rssdkver` and `cliver` that the toolchain adds.
- The Wasm is reproducible. `scripts/reproducible-build.sh [commit]` archives the commit with `git archive --format=tar --prefix=boundless-pool/`, builds it at `/source` in a Linux image built from `rust:1.93.0-slim-bookworm` pinned to its linux/amd64 image `sha256:5c5066e3f3bdd22a5cec7ba22ef0ee6e0bf6eaf63b65b63c9bf25f6f69a5e26a` with stellar CLI 30.0.1 (`cargo install --locked`) and `RUSTUP_TOOLCHAIN=1.93.0`, and prints the sha256 of the archive (SEP-58's `source_sha256`) and of the Wasm. The image follows SEP-58: entrypoint `stellar`, workdir `/source`. `bldimg`, which must name a registry image by its single-architecture digest, is recorded once the image is pushed; `source_sha256` and `source_uri` can't sit in the Wasm they describe, so a release publishes them beside it. Every host builds that same linux/amd64 image (an arm64 host emulates it), so `bldimg` names one single-architecture image; `BUILD_PLATFORM=linux/arm64` builds from the arm64 image `sha256:9a94ba32757132618f161731e0b93b8bbd5a34c10f256a1d883ca50ff4f422f2` only to cross-check the Wasm. The image sets `RUSTC_WRAPPER` to `scripts/rustc-wrapper.sh`, which replaces the `-C metadata` cargo passes to rustc with a hash of the package name and version, crate name and type, features and target. Cargo's own value takes in the proc-macros and build scripts built for the host, so without the wrapper an arm64 host orders the Wasm's functions differently. Releases up to 3.3.0 were built without it; rebuild one with the script at its tag. `.github/workflows/release.yml` is the SEP-55 workflow: on a `v*.*.*` tag that matches the package version it runs the script on amd64 and arm64, checks the Wasm's `source_repo` and `version` and that it has no `network` key, so a `testnet` build can't be released, attests the amd64 Wasm as built (no `--meta`, no optimize) and publishes it with the source archive and both hashes. It fails when the amd64 and arm64 hashes differ, and `.github/workflows/reproducible.yml` runs the same comparison on every pull request that changes a build input.
- Versions only rise at one address. 3.x releases keep the storage layout: keys are only added and no stored type changes, except fields added to stored structs, which sparse maps allow since Protocol 28 (CAP-86). 3.1.0 adds an entrypoint and an event and no key, so a 3.0.0 instance upgrades to it in place. 3.2.0 changes only what `withdraw` allows, with no new entrypoint, event, key or field, so a 3.1.0 instance upgrades to it in place (TEST-PLAN R13). 3.2.1 changes only when `withdraw` is refused, with no new entrypoint, event, key, field or error, so a 3.2.0 instance upgrades to it in place (TEST-PLAN R14). 3.3.0 changes only which fees `create_pool` takes, with no new entrypoint, event, key, field or error, so a 3.2.1 instance upgrades to it in place (TEST-PLAN R15). 3.4.0 adds ten entrypoints (`propose_guardian`, `cancel_guardian`, the four guardian calls, `expire_settlement`, and the reads `guardian()`, `guardian_pending()` and `resolver_pending()`), eight events (`fee_deferred`, `settlement_expired` and the six guardian events) and six keys (`AdminPendingFrom`, `ResolverPending`, `Guardian`, `GuardianPending`, `Funded` and `SettlementAwardIds`, two of them holding new types, `ResolverPending` and `GuardianPending`), and no error. No existing entrypoint's signature, event or stored type changes. Where its checks meet state an earlier version wrote, this spec says which rule applies: a rotation with no `AdminPendingFrom` is accepted as proposed, a settlement with no `SettlementAwardIds` awards under the ids it was proposed with and has the same execution window, an instance funded with no `Funded` sets it at its next `fund`, and a `settle_by` an earlier Resolver set stays. So a 3.3.0 instance upgrades to it in place (TEST-PLAN R16). Anything else needs a guarded migrate entrypoint and a new replay.
- A `testnet` feature sets `MIN_TIMELOCK`, `MIN_STOP_GAP`, `MIN_GUARDIAN_CHANGE_DELAY`, `PRE_INIT_TIMELOCK` and `RESOLVER_CHANGE_DELAY` to 0, as the events contract does today for its timelock, and adds events 2.1.0's Wasm to the hashes the upgrade calls refuse once `Funded` is set (section 12.5). Mainnet builds never enable it. The unit suite runs on the mainnet build only; with `--features testnet`, `cargo test` runs the testnet build's own checks instead (`tests/testnet.rs`). A `testnet` build marks itself in its meta: `network` is `testnet`, and a second `bldopt` entry, `--features=testnet`, sits beside `--locked`, so a SEP-58 verifier, which takes one flag from each `bldopt` entry, rebuilds it with the feature and nobody can present it as the mainnet Wasm. The mainnet build's meta has no `network` key, and the marking leaves its Wasm, and so its hash, unchanged.
- Two features exist for tests and are never in a release build: `testutils` exposes the fixtures and the property test to the upgrade replay, and `upgrade-test` builds the test V2 of TEST-PLAN U6, which adds a stored struct field, a key, and a tighter `settle_grace` bound.
- OpenZeppelin's audited upgradeable and pausable modules have no release on SDK 30, so the contract follows their pattern (Q16). No inherent function may share a name with a trait function (GHSA-4chv).

## 3. Conventions

### Time

All business times are `u64` UNIX seconds from `env.ledger().timestamp()`. Ledger timestamps are whole seconds, and since Protocol 30 consecutive ledgers can share one (CAP-88), so no check assumes a unique or strictly rising timestamp. "Before T" means `now < T`. "From T" means `now >= T`. A day is 86,400 seconds. The contract never converts days to ledgers; the only ledger counts it uses are TTLs (section 5.4).

### Amounts

Amounts are `i128` in the token's base units. Every argument named `amount` must be above 0. Money is never a float.

### Ids

Every id is a `BytesN<32>` chosen by the caller (in practice the platform API), scoped so that nobody else can take it:

- A pool is stored under its key `pid = sha256(xdr(owner) || pool_id)`, where `xdr(owner)` is the XDR of the owner's `ScVal::Address` and `pool_id` is the 32 bytes the owner chose. A stranger who copies a `create_pool` call can only create a pool under their own address, which has a different key. `pool_key(owner, pool_id)` returns it.
- Awards are scoped by pool, contributions by pool and funder, release entries by pool and award, settlements by pool.
- Award ids whose first byte is `0xFF` are reserved for settlements: `award` refuses them, and a settlement proposed from 3.4.0 awards only under them (sections 8.3 and 8.5). So an owner can't create, during a notice, the award a settlement names.

Idempotency comes from state: a repeated create returns `AlreadyExists`, and a repeated release fails `expected_released`.

### Constants

| Name | Value |
|---|---|
| `MAX_BATCH` | 18 items, for `award`, `refund` and settlement actions (Q2) |
| `MAX_DUE_ITEMS` | 20 items in an award's due schedule |
| `MAX_FEE_BPS` | 1,000 (10%) |
| `MAX_REVIEW` | 30 days, the bound on a pool's `review_secs` |
| `STOP_MAX` | 72 hours |
| `STOP_RENEWAL_SLACK` | 24 hours after the pending upgrade's `executable_at` |
| `MIN_STOP_GAP` | 7 days (0 under `testnet`), the least time from the end of a stop to the next one |
| `MIN_GUARDIAN_CHANGE_DELAY` | 7 days (0 under `testnet`), the least time from a proposal to replace a guardian in force until it takes effect |
| `MIN_TIMELOCK` | 2 days (0 under `testnet`) |
| `MAX_TIMELOCK` | 30 days |
| `PRE_INIT_TIMELOCK` | 1 day (0 under `testnet`) |
| `UPGRADE_APPLY_WINDOW` | 30 days after `executable_at` |
| `ADMIN_PENDING_WINDOW` | 7 days, from the earliest acceptance, one timelock in force after the proposal |
| `RESOLVER_CHANGE_DELAY` | 48 hours (0 under `testnet`), from `set_resolver` until the new Resolver is in force |
| `FEE_GRANT_MAX` | 30 days |
| `RESOLVER_SETTLE_EXTENSION_MAX` | 365 days past `settle_by_original`, the cap on the Resolver's `extend_settle_by` |
| `SETTLE_BY_MAX_AHEAD` | 1,095 days (3 years), the furthest ahead of now `create_pool` takes a `settle_by` |
| `SETTLEMENT_EXECUTE_WINDOW` | 30 days after a settlement's `executable_at`, the time it has to execute |
| `SETTLEMENT_AWARD_ID_BYTE` | `0xFF`, the first byte of the award ids reserved for settlements |

`STOP_INCIDENT_MAX` is gone (Q6): a renewal is bounded by the pending proposal instead (section 8.6).

### Pool windows

Each pool stores its own windows, `PoolWindows` (section 5.2), passed to `create_pool` and never changed afterwards (decided, Q5). Each must lie within compiled bounds; a later version can change the bounds for new pools only. The bound on the side that protects the other party equals the default, so no pool is weaker than the published rule.

| Window | Meaning | Min | Default | Max |
|---|---|---|---|---|
| `settle_grace` | from `settle_by` until the `Overdue` ground can hold | 14 days | 14 days | 90 days |
| `settlement_notice` | from a settlement's proposal until it can execute | 7 days | 7 days | 30 days |
| `goal_extension_max` | the Resolver's one extension of `goal_by` | 0 | 30 days | 30 days |
| `owner_settle_extension_max` | the owner's extensions past `settle_by_original`, in total | 0 | 90 days | 90 days |
| `long_stop` | from `settle_by` until anyone can wind the pool down | 365 days | 365 days | 730 days |

`review_secs` stays its own pool field, from 0 (no payment requests) to `MAX_REVIEW`.

### Derived values

For a pool `p`:

- `long_stop(p) = p.settle_by + p.windows.long_stop`
- `unallocated(p) = p.owner_funded + p.backer_funded - p.withdrawn - p.allocated`
- `withdrawable(p) = max(0, unallocated(p) - p.backer_funded)`, which is `p.owner_funded - p.withdrawn - p.allocated` when that is positive: awards count against the owner's money first
- `goal_met(p) = p.backer_funded >= p.goal` (goal pools only)
- `goal_missed(p)`: a goal pool, `now >= p.goal_by` and not `goal_met(p)`
- `overdue(p)`: `now >= p.settle_by + p.windows.settle_grace`, and `unallocated(p) > 0` or `p.allocated > p.released`

Sums of times, such as `long_stop` and the extension caps, saturate at the largest `u64`: a pool from before 3.4.0 may hold any `settle_by`, since neither `create_pool` nor the Resolver's extension had a bound then, and a deadline must always compute. A pool created from 3.4.0 never reaches it: its latest long stop is `SETTLE_BY_MAX_AHEAD`, `RESOLVER_SETTLE_EXTENSION_MAX` and the longest `long_stop` window after its creation, 2,190 days.

For an award `a`:

- `releasable(a) = a.amount - a.released - a.scheduled`
- `due_now(a)`: the sum of the items of `a.due` with `due_at <= now`, or `a.amount` when `a.due` is empty
- `requestable(a) = max(0, due_now(a) - a.released - a.scheduled)`, which is at most `releasable(a)` (Q4)

For a settlement `s`:

- `expires_at(s) = s.executable_at + SETTLEMENT_EXECUTE_WINDOW`, computed from the stored `executable_at`, so it holds for a settlement proposed under an earlier version too

## 4. Roles and authorization

| Role | Stored in | Set by | Can do |
|---|---|---|---|
| Admin | `Admin` (shared with 1.8.0) | two-step change, accepted from one timelock in force after the proposal | configuration, tokens, pause, stop, upgrades, the guardian. Never moves pool money, edits an award or changes a live pool's fee |
| Fee authority | `FeeAuthority` | admin | `grant_fee`, the only way to a fee below the default |
| Resolver | `Resolver`, or `ResolverPending` from its `effective_at` | admin, in force `RESOLVER_CHANGE_DELAY` later | `extend_goal_by`; `extend_settle_by` beyond the owner's cap, up to `RESOLVER_SETTLE_EXTENSION_MAX` past `settle_by_original`; `approve_release` in cosign pools; propose, execute and withdraw settlements; decline an owner's settlement request. Never made a payee, and never pays itself (invariant 14) |
| Guardian | `Guardian`, or `GuardianPending` from its `effective_at`; none at init | admin; the first in force one timelock in force later, a replacement `MIN_GUARDIAN_CHANGE_DELAY` later or one timelock in force, whichever is longer | `guardian_cancel_upgrade`, `guardian_lift_stop`, `guardian_cancel_admin` and `guardian_cancel_resolver`, and nothing else. Never moves money and configures nothing (invariant 26) |
| Fee account | `PoolFeeAccount` | admin | receives fees; no powers |
| Owner | `Pool.owner` | `create_pool` | funds, awards, releases, schedules, reduces, disputes, withdraws and cancels where the rules allow |
| Manager | `Pool.manager` | owner | `award`, `raise`, `release` and `schedule`, only on awards a manager created, and only up to `manager_allowance` |
| Funder | `Contribution` key | `fund` | `withdraw_contribution` after a goal extension |
| Recipient | `Award.recipient` | owner, manager or settlement | `request_payment` |
| Anyone | | | `execute`, `expire`, `claim`, `refund`, `claim_residual`, `sweep_fees`, `cancel` on a missed goal or from the long stop, voiding stuck entries from the long stop, and `expire_settlement` once a settlement's window has passed |

Rules:

1. Every entrypoint requires at most one authorization. Smart-account wallets send a single contract call that one of the wallet's signers approves, so no entrypoint may need two authorizers in one call. Where two parties must agree (a cosigned release), it takes two calls.
2. Authorization is `require_auth()` on an `Address`, which binds the full arguments. `require_auth_for_args` is never used.
3. A call made by a role other than the pool owner or a funder takes that role's address as its first argument (`admin`, `resolver`, `guardian`, `fee_authority`, or `by` where the owner or the manager may call). The contract checks it equals the role in force, then calls `require_auth` on it. This follows CAP-71-02's advice for signers that can rotate.
4. The transaction source is never treated as an authorizer. A C-address can't be a source, so a separate fee payer always submits.
5. For a C-address authorizer the host runs its `__check_auth` with the pool's call and, in `fund`, the nested token transfer, under one approval.
6. The admin, the Resolver and the guardian are three different addresses. A change to one of them names none of the others' addresses, whether in force or pending, so no address holds two of these roles once every change is in force.
7. A Resolver or guardian change takes effect at its `effective_at` with no call. From then every check and read of that role uses the new address; the stored entry moves from `ResolverPending` or `GuardianPending` into `Resolver` or `Guardian` the next time that role is changed or an upgrade is applied. "The Resolver" and "the guardian" below mean the one in force.
8. An instance starts with no guardian. The platform should propose one while entries are still paused and unpause only once it is in force, so the contract never holds money without one (section 15, item 53). The contract doesn't check this. On mainnet the guardian was proposed while entries were paused, but they were unpaused before it came into force on 30 December 2026.

## 5. Storage

### 5.1 Keys

One enum, `PoolKey`. A variant encodes as `Vec[Symbol(name), args…]`, so its name is what can collide with 1.8.0's keys (section 5.3).

| Key | Tier | Value |
|---|---|---|
| `Config` | instance | `ConfigV1 { version: u32, initialized_at: u64 }`, where `version` is the storage layout, 1; absent until init |
| `Admin` | instance | `Address`; shared with 1.8.0, same name and type |
| `AdminPending` | instance | `AdminProposal { admin: Address, expires_at: u64 }` |
| `AdminPendingFrom` | instance | `u64`, the earliest time `accept_admin` takes `AdminPending`, written with it from 3.4.0. A rotation proposed earlier has none |
| `PoolFeeAccount` | instance | `Address` |
| `DefaultFeeBps` | instance | `u32`, at most 1,000 |
| `FeeAuthority` | instance | `Address` |
| `Resolver` | instance | `Address` |
| `ResolverPending` | instance | `ResolverPending { resolver: Address, effective_at: u64 }`, the Resolver from `effective_at` |
| `Guardian` | instance | `Address`; absent until a guardian change has taken effect and the role is changed again or an upgrade is applied (section 4, rule 7) |
| `GuardianPending` | instance | `GuardianPending { guardian: Address, effective_at: u64 }`, the guardian from `effective_at` |
| `EntriesPaused` | instance | `bool` |
| `StoppedUntil` | instance | `u64`; the stop holds while `now < StoppedUntil`; absent reads as 0 |
| `StopIncident` | instance | `StopIncident { started_at: u64, renewed: bool }` |
| `TimelockSecs` | instance | `u64`, at least `MIN_TIMELOCK` |
| `TimelockPending` | instance | `TimelockChange { secs: u64, effective_at: u64 }` |
| `UpgradeProposal` | instance | `UpgradeProposal { wasm_hash: BytesN<32>, version: String, proposed_at: u64, executable_at: u64, expires_at: u64, stop_renewed: bool }`; `stop_renewed` records that this proposal has carried a stop renewal (Q6) |
| `UpgradesRenounced` | instance | `bool`; written only by `renounce_upgrades` |
| `Funded` | instance | `bool`; written `true` by the first `fund` from 3.4.0 and never removed. Once it is set, the upgrade calls refuse 1.8.0's Wasm, and on a `testnet` build events 2.1.0's (section 12.5) |
| `Token(Address)` | instance | `TokenInfo { issuer: Option<Address> }`; `None` only for the native asset |
| `FeeOwed(Address)` | persistent | `i128`, fees the fee account could not take, per token |
| `FeeGrant(BytesN<32>)` | persistent | `FeeGrant { fee_bps: u32, expires_at: u64 }`, keyed by `pid` |
| `Pool(BytesN<32>)` | persistent | `Pool`, keyed by `pid` |
| `Award(BytesN<32>, BytesN<32>)` | persistent | `Award`, keyed by `(pid, award)` |
| `Contribution(BytesN<32>, Address, BytesN<32>)` | persistent | `Contribution`, keyed by `(pid, from, contribution)` |
| `Scheduled(BytesN<32>, BytesN<32>, BytesN<32>)` | persistent | `ReleaseEntry`, keyed by `(pid, award, release)` |
| `Settlement(BytesN<32>, BytesN<32>)` | persistent | `Settlement`, keyed by `(pid, settlement)` |
| `SettlementAwardIds(BytesN<32>, BytesN<32>)` | persistent | `bool`, keyed by `(pid, settlement)`; written `true` by `propose_settlement` from 3.4.0, so the settlement's `Award` actions take reserved ids (section 8.5). A settlement proposed earlier has none |

There is one more key pool v1 touches but does not own: 1.8.0's instance key `Version`, which `init_from_events_v1` checks for presence with `has()` and never decodes or writes. It is declared in a separate `LegacyKey` enum that the disjointness test allows by name.

Pool v1 never removes `Pool`, `Award`, `Contribution`, `Scheduled`, `Settlement` or `SettlementAwardIds` entries, nor `Guardian` once written. `AdminPending`, `AdminPendingFrom`, `TimelockPending`, `UpgradeProposal` and `FeeGrant` are removed when used, cancelled or replaced. `ResolverPending` and `GuardianPending` are removed when cancelled, and replaced by the next change to their role, which first moves one that has taken effect into `Resolver` or `Guardian`; `set_resolver` naming the Resolver in force removes `ResolverPending`; and `apply_upgrade` moves one that has taken effect into `Resolver` or `Guardian` and removes it.

### 5.2 Stored types

```rust
pub enum FeeMode { OnTop, FromRelease }
pub enum PoolStatus { Open, Cancelled }

pub struct PoolWindows {
    pub settle_grace: u64,
    pub settlement_notice: u64,
    pub goal_extension_max: u64,
    pub owner_settle_extension_max: u64,
    pub long_stop: u64,
}

pub struct Pool {
    pub owner: Address,
    pub pool_id: BytesN<32>,
    pub token: Address,
    pub token_issuer: Option<Address>,   // copied from Token(token) at create
    pub fee_bps: u32,
    pub fee_mode: FeeMode,
    pub goal: Option<i128>,
    pub goal_by: Option<u64>,
    pub goal_extended: bool,
    pub settle_by: u64,
    pub settle_by_original: u64,
    pub windows: PoolWindows,            // fixed at create (Q5)
    pub locked: bool,
    pub review_secs: u64,
    pub cosign: bool,                    // true exactly when goal is set
    pub manager: Option<Address>,
    pub manager_allowance: i128,
    pub manager_allocated: i128,         // only rises
    pub owner_funded: i128,
    pub backer_funded: i128,             // falls only by withdraw_contribution
    pub allocated: i128,                 // sum of award amounts
    pub released: i128,                  // gross paid or held, fees included
    pub withdrawn: i128,
    pub refundable: i128,                // fixed at cancel
    pub residual_held: i128,
    pub settlement_requested: bool,
    pub pending_settlement: Option<BytesN<32>>,
    pub status: PoolStatus,
}

pub struct DueItem {
    pub amount: i128,
    pub due_at: u64,
}

pub struct Award {
    pub recipient: MuxedAddress,         // G, M, C or W
    pub amount: i128,
    pub released: i128,
    pub scheduled: i128,
    pub held: i128,                      // net amounts the recipient could not take
    pub due: Vec<DueItem>,               // empty: all due at once (Q4)
    pub expires_at: Option<u64>,
    pub open_request: Option<BytesN<32>>,
    pub by_manager: bool,
}

pub struct Contribution {
    pub amount: i128,                    // credited, net of an on-top fee
    pub refunded: Option<i128>,          // None while open
}

pub enum EntryKind { Scheduled, Requested, AwaitingApproval }
pub enum EntryState { Pending, Disputed, Executed, Cancelled, Voided }

pub struct ReleaseEntry {
    pub amount: i128,
    pub not_before: u64,
    pub kind: EntryKind,
    pub state: EntryState,
}

pub enum Ground { Overdue, Disputed(BytesN<32>, BytesN<32>), OwnerRequest }
pub enum SettlementState { Proposed, Executed, Withdrawn }

pub struct Settlement {
    pub ground: Ground,
    pub actions_hash: BytesN<32>,
    pub proposed_at: u64,
    pub executable_at: u64,
    pub state: SettlementState,
}
```

`MuxedAddress` is stored as a value and never used in a key. Argument types:

```rust
pub struct AwardItem { pub award: BytesN<32>, pub recipient: MuxedAddress, pub amount: i128, pub pay_now: bool, pub expires_at: Option<u64>, pub due: Vec<DueItem> }
pub struct RefundItem { pub from: Address, pub contribution: BytesN<32> }

pub struct PoolTerms {                       // the pool fields the owner chooses at create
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

pub enum SettlementAction {
    Award(BytesN<32>, MuxedAddress, i128),   // award id, recipient, amount
    PayRequest(BytesN<32>, BytesN<32>),      // award, release
    Drop(BytesN<32>, BytesN<32>),            // award, release
    Reduce(BytesN<32>, i128),                // award, amount
    Cancel,
}

pub struct PoolConfig {
    pub admin: Address,
    pub fee_account: Address,
    pub default_fee_bps: u32,
    pub fee_authority: Address,
    pub resolver: Address,
    pub timelock_secs: u64,
    pub tokens: Vec<TokenRegistration>,      // { token: Address, issuer: Option<Address> }
}
```

Read types:

```rust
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

pub struct StopState { pub until: u64, pub started_at: u64, pub renewed: bool }
```

Stored and read types for a role change in waiting:

```rust
pub struct ResolverPending { pub resolver: Address, pub effective_at: u64 }
pub struct GuardianPending { pub guardian: Address, pub effective_at: u64 }
```

Event type: `pub enum CancelReason { Owner, GoalMissed, LongStop, Settlement }`.

No stored or returned struct has a field that is an `Option` of another contract type: SDK 30's test utilities can't convert one. That is why the pending admin, a pending timelock change, a pending Resolver change and the guardian have reads of their own (section 8.8), and why `ConfigView` keeps its fields.

### 5.3 Disjointness from 1.8.0

The upgrade keeps every 1.8.0 entry in place. Two keys with the same variant name and different value types make the host abort on decode, and a key 1.8.0 reads that pool v1 wrote would break a rollback. So:

- No `PoolKey` variant name equals a 1.8.0 or 2.1.0 `DataKey` name, except `Admin`, which has the same tier (instance) and type (`Address`) in both. A rotation of the admin therefore survives a rollback.
- Pool v1 reads no 1.8.0 key except `Admin` and the presence of `Version`, and writes none except `Admin`.
- No pool v1 event topic equals any of 1.8.0's 34 topics.
- A CI test holds the lists in section 16 and fails on any reuse.

1.8.0's other entries stay as inert data: `Paused` (true after the drain), `SupportedToken(..)`, `FeeAccount`, `FeeBps`, `Version` (the version string the admin passed to 1.8.0's own apply), the event records and the rest.

### 5.4 TTL

- Every entrypoint that passes its checks extends the instance, which also extends the code, to `env.storage().max_ttl()` when the remaining TTL is below the maximum less about one day. The maximum is about 180 days.
- Every persistent entry an entrypoint writes is extended the same way. Reads extend nothing.
- There is no temporary storage.
- Since Protocol 23, an archived entry is restored automatically when a transaction's footprint lists it, so `has()` and `get()` checks, and so id uniqueness, keep working on archived entries. Archival never deletes. The same holds for a C payee whose instance is archived: the refused list's `exists()` (section 6) reads the instance, so the call that pays it restores it and pays it, and is charged one more entry read from disk and one more written (TEST-PLAN K1 to K3).
- The off-chain keeper extends and restores, using ledger counts it derives from observed close times: every Open pool and its live entries until its long stop; awards with `held > 0` with no end; open backer contributions of Cancelled pools until refunded (an owner's contributions stay open for good and need no extension); Pending release entries, and Proposed settlements with their `SettlementAwardIds` entry, until they end.

## 6. Address rules

Destinations are `MuxedAddress`: G, M, C and W (W is a muxed contract address, new in Protocol 30, CAP-84). Authorizers are `Address`: G and C. L and B strkeys can't reach a contract, and P, T, X and S are signer and key types, not addresses. `recipient.address()` is the base address and `recipient.id()` the muxed id; from SDK 30 an id may sit over a C, so nothing infers "account" from it.

| Argument | Type | Accepts | Contract check |
|---|---|---|---|
| `owner` | Address | G, C | exists; not the contract, a SAC, or the pool token's issuer |
| `from` (fund); refunds go back here | Address | G, C | not the contract |
| `recipient` (award, settlement award) | MuxedAddress | G, M, C, W | the refused list below, against `recipient.address()` |
| `manager` | Option of Address | G, C | exists; not the owner; not the contract |
| admin, Resolver, guardian, fee authority | Address | G, C | exists when set; the admin, the Resolver and the guardian differ, pending changes included (section 4, rule 6) |
| fee account | Address | G, C | exists; not the contract or a SAC; not the issuer of a token registered at init or by `add_token` |
| `token` | Address | C | a Stellar Asset Contract (`executable()` is `StellarAsset`) whose `name()` gives the issuer passed with it, at registration |

The contract keeps no token list, so `set_fee_account` can't check the new account against the issuers of tokens already registered; the platform does. A miss burns fees, never pool money.

Refused payees. At `award`, `raise` and a settlement `Award` action, a payout target is refused (`RefusedPayee`) when its base `b`:

1. is the contract itself. A SAC self-transfer changes no balance, so the books would say paid and the money would be orphaned;
2. is any Stellar Asset Contract;
3. is the pool token's issuer. The SAC burns the money and `try_transfer` still returns Ok, so nothing would be held;
4. does not exist (`!b.exists()`), such as a never-created G or a C from another network;
5. is one of the pool's role addresses: the fee account, the Resolver in force or the one a Resolver change not yet in force names, the admin, the fee authority, or the pool's manager;
6. is the pool owner, unless the pool is cosign. Elsewhere, paying yourself is a withdraw that dodges the lock or the backer rule;
7. is a G under a muxed id (an M) and has no authorized trustline for the pool token (`try_authorized(b)` is not `Ok(Ok(true))`). Nobody can reach a shared account's owner to fix a held payment there.

A settlement `Award` applies every rule except the pool's manager in rule 5. The owner can name any address its manager during the notice, so that rule would let it veto a payee the Resolver chose. The rule exists to stop a manager awarding itself, which a settlement can't do: only the Resolver picks its payees.

What happens by payee, with the token's own results. The payout procedure asks the token's `authorized` about the base address before it tries a transfer (section 9):

| Payee | `authorized` | Transfer | Pool v1 |
|---|---|---|---|
| G with an authorized trustline | true | credited | paid |
| G with no trustline | trustline missing | not tried | held; the payee adds a trustline, then anyone calls `claim` |
| G deauthorized, or in maintain-liabilities | false | not tried | held |
| G with a limit too low | true | balance error | held |
| C smart account with an authorized balance, or with none yet on an asset that doesn't require authorization | true | balance entry written; no payee code runs | paid |
| C whose balance the issuer deauthorized | false | not tried | held |
| M over a G | as the G | as the G, with the id in the token's event and ours | paid or held |
| W over a C | as the C | as the C, with the id in the events | paid or held |

`claim` pays the stored `MuxedAddress`, so an exchange's id survives a retry.

Refunds, the owner residual and fees ask the same question of their receiver before their transfer (sections 7 and 8.4), so the `authorized` column holds for a backer, the owner and the fee account too.

`try_transfer` recovers the token's contract errors. Host errors (budget, footprint) abort the whole transaction, and so does a ledger entry frozen by validator vote (CAP-77): a single frozen recipient fails a whole batch, so callers read the frozen keys, the network's `frozen_ledger_keys` setting, and leave such recipients out (TEST-PLAN M7).

Left to the platform, not the contract: confirming unknown C and W payees, warning on a G with no trustline, refusing text and hash memos (a contract call can't carry a memo, so an exchange's tag must be an M), and sanctions screening of the base address.

## 7. Fees and rounding

- `fee_bps` is copied into the pool at create and never changes. It is at least `DefaultFeeBps` and at most `MAX_FEE_BPS` (1,000), which the owner agrees to by signing `create_pool`, or the value of a live fee grant for that `pid`, which must be below the default. `DefaultFeeBps` is at most 1,000. A program that charges more than the default, such as crowdfunding, asks its own rate at create; a live pool keeps its rate whatever the default does later.
- `OnTop`: at `fund` the funder pays `amount + fee`, with `fee = floor(amount * fee_bps / 10,000)`. The pool is credited `amount`. The fee is never refunded, by `withdraw_contribution` or by `refund`.
- `FromRelease`: each payout of an award takes `fee = floor(gross * fee_bps / 10,000)`, and the recipient gets `gross - fee`. The goal is checked on the gross amounts credited.
- No fee on `withdraw`, the owner residual, refunds or `claim` (a held amount is already net).
- The fee goes to the fee account with `try_transfer`, once the token says the fee account can hold it (`authorized`, section 9). If it says no or the transfer fails, the fee is added to `FeeOwed(token)`, `fee_deferred` reports the token and the fee, and anyone can later call `sweep_fees(token)`. A user's call never fails because of the fee account.
- Rounding is floor everywhere. The recipient keeps the rounding on fees. Pro-rata refunds leave at most one base unit per contribution in the contract, which no entrypoint can move (surplus).
- A fee that rounds to 0 makes no transfer.

## 8. Entrypoints

`env` is omitted from signatures. `pid` is a pool key (section 3).

### 8.1 Common checks

Each entrypoint lists the checks it runs, by these names, in this order, before its own:

| Check | Fails with |
|---|---|
| init: `Config` exists | `NotInitialized` |
| stop: `now >= StoppedUntil` | `Stopped` |
| pause: `EntriesPaused` is false | `EntriesPaused` |
| pool: `Pool(pid)` exists | `NotFound` |
| open: the pool is Open | `WrongState` |
| live: `now < long_stop(pool)` | `TooLate` |

"No settlement pending" means `pool.pending_settlement` is None; it fails with `SettlementPending`. Batch length outside 1 to `MAX_BATCH` (18) fails with `BatchSize`.

### 8.2 Pools and funding

**`create_pool(owner, pool_id, terms: PoolTerms) -> BytesN<32>`**

- Authorizer: `owner`.
- Checks: init, stop, pause.
- Preconditions, where `token` and the fields after it are those of `terms`: `Pool(pid)` is absent (`AlreadyExists`); `token` is registered (`TokenNotSupported`); `owner` passes section 6; `now < settle_by <= now + SETTLE_BY_MAX_AHEAD`; `goal` and `goal_by` are both set or both absent; with a goal: `goal > 0`, `now < goal_by < settle_by`, `locked` false, `review_secs` 0; `review_secs <= MAX_REVIEW`; every window within its bounds (section 3); with a manager: it passes section 6 and `manager_allowance >= 0`; without one, `manager_allowance` is 0; last, `fee_bps` follows section 7 (`FeeNotAllowed`), checked after the rest because it consumes a grant. Violations fail `InvalidArgument` unless named.
- Effects: writes the pool from the terms with `cosign = goal.is_some()`, `settle_by_original = settle_by`, `token_issuer` from `Token(token)`, all totals 0, status Open. Consumes the fee grant if one was used. Returns `pid`.
- Events: `pool_created`, carrying the terms as signed.

The platform marks a pool live only when its `pool_created` event matches the intent it built.

**`fund(pid, contribution, from, amount)`**

- Authorizer: `from`.
- Checks: init, stop, pause, pool, open, live.
- Preconditions: `from` is not the contract; `amount > 0`; `Contribution(pid, from, contribution)` is absent; in a goal pool, `now < goal_by` (`TooLate`). Pools without a goal take funds at any time while Open.
- Effects: writes the contribution; adds `amount` to `owner_funded` when `from` is the owner, else to `backer_funded`; sets `Funded` if it isn't set yet; transfers `amount + fee` from `from` to the contract (a failure fails the call, `TransferFailed`); then pays the fee out as in section 7.
- Events: `funded`, after `fee_deferred` when the fee account can't take the fee.

**`extend_settle_by(by, pid, to)`**

- Authorizer: `by`, which is the owner or the Resolver (`Unauthorized`). A `by` equal to the owner takes the owner's path and cap even when it is also the Resolver; any other `by` takes the Resolver's path.
- Checks: init, pool, open, live, on both paths: from `long_stop(pool)`, when anyone may cancel, neither party moves `settle_by` and with it the long stop (`TooLate`). The owner's path is allowed during a pause and a stop. The Resolver's path is allowed during a pause only: after live it checks stop (`Stopped`), before it asks for the signature.
- Preconditions: `to > settle_by` (`InvalidArgument`); on the owner's path `to <= settle_by_original + windows.owner_settle_extension_max`, and on the Resolver's `to <= settle_by_original + RESOLVER_SETTLE_EXTENSION_MAX` (`LimitExceeded`). Both caps count from `settle_by_original`, so neither party's extensions add to the other's.
- Effects: sets `settle_by`, which also moves the long stop.
- Events: `settle_by_extended`.

**`extend_goal_by(resolver, pid, to)`**

- Authorizer: the Resolver.
- Checks: init, stop, pool, open.
- Preconditions: a goal pool (`WrongState`); `goal_extended` is false (`LimitExceeded`); `now < goal_by` (`TooLate`); not `goal_met` (`WrongState`); `goal_by < to < settle_by` (`InvalidArgument`); `to <= goal_by + windows.goal_extension_max` (`LimitExceeded`).
- Effects: sets `goal_by = to` and `goal_extended = true`.
- Events: `goal_extended`.

**`withdraw_contribution(pid, from, contribution)`**

- Authorizer: `from`.
- Checks: init, stop, pool, open.
- Preconditions: `from` is not the owner (`Unauthorized`); a goal pool with `goal_extended` (`WrongState`); `now < goal_by` (`TooLate`); not `goal_met` (`WrongState`); the contribution exists (`NotFound`) and is open (`WrongState`).
- Effects: sets `refunded = Some(amount)`, subtracts `amount` from `backer_funded`, and transfers `amount` to `from`. The on-top fee is not returned. A failed transfer fails the call (`TransferFailed`); the funder's own call can be retried once the cause is fixed.
- Events: `contribution_withdrawn`.

**`set_manager(pid, manager: Option<Address>, allowance)`**

- Authorizer: the owner.
- Checks: init, pool, open. Allowed during a pause and a stop, so a manager can be removed in an incident.
- Preconditions: a new manager passes section 6 (`InvalidArgument`); `allowance >= manager_allocated` (`InvalidArgument`), with or without a manager.
- Effects: sets `manager` and `manager_allowance`. `manager_allocated` is kept; it counts every allocation a manager ever made in the pool. `by_manager` marks an award as a manager's, not as one manager's, so a new manager takes over the awards its predecessors made.
- Events: `manager_set`.

### 8.3 Awards and releases

Due schedule (Q4): an award's `due` is fixed by the owner or manager at `award`, so a quiet owner can't block it later. It is empty (the whole amount is due at once) or holds at most `MAX_DUE_ITEMS` items, each with `amount > 0`, with `due_at` strictly rising, summing to the award amount. A `pay_now` item and a settlement `Award` have an empty schedule. Whenever an award's amount changes, the schedule changes at its end: `raise` adds to the last item; `reduce`, `expire` and a settlement `Reduce` take from the last items first and drop any that reach 0. An award brought to 0 is left with an empty schedule, so a later `raise` of it is due at once.

Rules for `by`: where an entrypoint takes `by`, it is the owner or the pool's manager. The manager may act only on awards with `by_manager` true and only within its allowance. While a settlement is pending on the pool, `award` items must be `pay_now` (`SettlementPending`); `raise` and `schedule` fail `SettlementPending`; and so does `release` in a cosign pool, where it pays nothing yet but opens an `AwaitingApproval` entry that the settlement's hashed actions can't name and whose amount would hold its `Cancel` back. So the notice period can't be used to put unpaid allocations in the settlement's way. The owner can still pay: an award paid at once, and a `release` in a pool that isn't cosign, pay during the notice.

**`award(by, pid, items: Vec<AwardItem>)`**

- Authorizer: `by`.
- Checks: init, stop, pause, pool, open, live; batch size.
- Preconditions, per item: the id's first byte is not `0xFF`, which settlements reserve (`InvalidArgument`); `Award(pid, award)` is absent, including earlier items of the same batch (`AlreadyExists`); `amount > 0` (`InvalidAmount`); the recipient passes the refused list (`RefusedPayee`); `expires_at`, if set, is after now and `pay_now` is false, in a cosign pool `pay_now` is false, and `due` follows the due schedule rules (each `InvalidArgument`); while a settlement is pending, `pay_now` is true. For the batch, once every item has passed: in a goal pool, `goal_met` (`GoalNotMet`); the sum fits `unallocated` (`InsufficientFunds`); by the manager, `manager_allocated + sum <= manager_allowance` (`AllowanceExceeded`).
- Effects: nothing is written until the whole batch has passed. Adds the sum to `allocated` (and to `manager_allocated` by the manager). Per item: writes the award with `by_manager` set when `by` is the manager; with `pay_now`, runs the payout procedure (section 9) for the whole amount.
- Events: one `awarded` per item, which is also the payout event when `pay_now`; for an item not paid now, `released`, `fee` and `paid` are 0.

**`raise(by, pid, award, amount)`**

- Authorizer: `by`.
- Checks: init, stop, pause, pool, open, live; no settlement pending.
- Preconditions: the award exists (`NotFound`); by the manager, its own award (`Unauthorized`); `amount > 0` (`InvalidAmount`); `amount <= unallocated` (`InsufficientFunds`); the recipient still passes the refused list (`RefusedPayee`); in a goal pool, `goal_met` (`GoalNotMet`); by the manager, within the allowance (`AllowanceExceeded`).
- Effects: adds `amount` to the award, to the last item of its schedule if it has one, and to `allocated` (and `manager_allocated` by the manager).
- Events: `raised`.

**`reduce(pid, award, amount)`**

- Authorizer: the owner.
- Checks: init, stop, pool, open. Allowed during a pause.
- Preconditions: the award exists (`NotFound`); `amount > 0` (`InvalidAmount`); `amount <= releasable(award)` (`InsufficientFunds`).
- Effects: subtracts `amount` from the award, from the end of its schedule, and from `allocated`. The money is unallocated again; `manager_allocated` is kept.
- Events: `reduced`.

**`release(by, pid, award, release, amount, expected_released)`**

- Authorizer: `by`.
- Checks: init, stop, pool, open. Allowed during a pause: it is an exit.
- Preconditions: in a cosign pool, no settlement pending (`SettlementPending`); the award exists (`NotFound`); by the manager, its own award (`Unauthorized`); `award.released == expected_released` (`StaleState`); `amount > 0` (`InvalidAmount`); `amount <= releasable(award)` (`InsufficientFunds`).
- Effects, not cosign: runs the payout procedure for `amount`. No entry is written; `release` names the payout in the event.
- Effects, cosign: `Scheduled(pid, award, release)` must be absent (`AlreadyExists`); writes it as `AwaitingApproval`, Pending, `not_before = now`, and adds `amount` to `award.scheduled`.
- Events: `released` (not cosign) or `release_requested` (cosign).

**`approve_release(resolver, pid, award, release)`**

- Authorizer: the Resolver.
- Checks: init, stop, pool, open.
- Preconditions: the entry exists (`NotFound`) and is `AwaitingApproval` and Pending (`WrongState`); the award's recipient (`recipient.address()`) is not the Resolver (`RefusedPayee`).
- Effects: marks it Executed, subtracts its amount from `award.scheduled`, and runs the payout procedure for it.
- Events: `released`.

**`schedule(by, pid, award, release, amount, not_before)`**

- Authorizer: `by`.
- Checks: init, stop, pause, pool, open, live; no settlement pending.
- Preconditions: not cosign (`WrongState`); the award exists (`NotFound`), by the manager its own (`Unauthorized`); `Scheduled(pid, award, release)` is absent (`AlreadyExists`); `amount > 0` (`InvalidAmount`); `amount <= releasable(award)` (`InsufficientFunds`); `now < not_before <= settle_by` (`InvalidArgument`). The upper bound keeps every scheduled release executable by anyone once settlement or the long stop needs the pool cleared.
- Effects: writes the entry as `Scheduled`, Pending, and adds `amount` to `award.scheduled`.
- Events: `scheduled`.

**`cancel_scheduled(pid, award, release)`**

- Authorizer: the owner, or nobody from the long stop (below).
- Checks: init, pool, open. Allowed during a pause and a stop.
- The entry exists (`NotFound`).
- Owner path, for any entry the long-stop path does not void: the entry is Pending and of kind `Scheduled` or `AwaitingApproval` (`WrongState`). A recipient's request can't be cancelled by the owner, only disputed.
- Long-stop path: from `long_stop(pool)`, anyone may void an entry that is `Disputed`, or Pending and `AwaitingApproval`.
- Effects: state Cancelled (owner) or Voided (long stop); subtracts the amount from `award.scheduled`; clears `open_request` if it named this entry.
- Events: `schedule_cancelled`.

**`execute(pid, award, release)`**

- Authorizer: none.
- Checks: init, stop, pool, open.
- Preconditions: the entry exists (`NotFound`); it is Pending, of kind `Scheduled` or `Requested` (`WrongState`); `now >= not_before` (`TooEarly`).
- Effects: marks it Executed, subtracts its amount from `award.scheduled`, clears `open_request` for a request, and runs the payout procedure.
- Events: `executed`.

**`request_payment(pid, award, release, amount)`**

- Authorizer: the award's recipient (`recipient.address()`).
- Checks: init, stop, pool, open, live. Allowed during a pause: it is the recipient's way out.
- Preconditions: `review_secs > 0` (`WrongState`); the award exists (`NotFound`); the recipient is not muxed, neither an M nor a W (`Unauthorized`, checked before the signature is asked for): only an exchange can sign for its own M, so requests are for G and C recipients; `award.open_request` is None (`WrongState`); `Scheduled(pid, award, release)` is absent (`AlreadyExists`); `amount > 0` (`InvalidAmount`); `amount <= requestable(award)` (`InsufficientFunds`). A pending settlement doesn't block a request: the notice is the recipient's chance to claim what is due.
- Effects: writes the entry as `Requested`, Pending, `not_before = now + review_secs`; adds `amount` to `award.scheduled`; sets `open_request`.
- Events: `payment_requested`.

**`approve_request(pid, award, release)`**

- Authorizer: the owner.
- Checks: init, stop, pool, open.
- Preconditions: the entry exists (`NotFound`) and is a `Requested` entry, Pending or Disputed (`WrongState`). The owner may pay a request early, or pay one it disputed.
- Effects: as `execute`.
- Events: `released`.

**`dispute(pid, award, release)`**

- Authorizer: the owner.
- Checks: init, pool, open. Allowed during a pause and a stop, so a stop can't run a review window out.
- Preconditions: the entry exists (`NotFound`) and is `Requested` and Pending (`WrongState`); `now < not_before` (`TooLate`).
- Effects: state Disputed. From here only a settlement, the owner's `approve_request`, or the long stop moves it.
- Events: `disputed`.

**`expire(pid, award)`**

- Authorizer: none.
- Checks: init, stop, pool, open.
- Preconditions: the award exists (`NotFound`); `now >= award.expires_at`, or `now >= long_stop(pool)` for any award (`TooEarly`); `releasable(award) > 0` (`WrongState`).
- Effects: subtracts `releasable(award)` from the award, from the end of its schedule, and from `allocated`. Released, scheduled and held amounts are untouched.
- Events: `expired`.

**`claim(pid, award)`**

- Authorizer: none.
- Checks: init, stop, pool. Works on Cancelled pools too: held payments never expire.
- Preconditions: the award exists (`NotFound`); `award.held > 0` (`WrongState`).
- Effects: sets `held` to 0 and transfers it to the stored recipient. A failed transfer fails the call (`TransferFailed`) and changes nothing. `claim` doesn't ask `authorized` first: a refused transfer fails it in simulation as on chain, so it can't land short of resources.
- Events: `claimed`.

### 8.4 Withdrawals, cancel and refunds

**`withdraw(pid, amount)`**

- Authorizer: the owner.
- Checks: init, stop, pool, open.
- Preconditions: the pool is not locked (`WrongState`); no settlement pending (`SettlementPending`); `amount > 0` (`InvalidAmount`); `amount <= withdrawable(pool)` (`InsufficientFunds`).
- Effects: adds `amount` to `withdrawn` and transfers it to the owner. A failed transfer fails the call (`TransferFailed`).
- Events: `withdrawn`.

`withdrawable` leaves `backer_funded` in the pool, so a cancel right after a withdrawal sets `refundable = backer_funded` and refunds every open backer contribution in full (invariant 24). `backer_funded` is already net of what `withdraw_contribution` paid back, and it is the amount `cancel` shares out. Accrued fees and held payouts are never part of `unallocated`: on-top fees are paid out at `fund` and never credited to the pool, `FromRelease` fees and held amounts are parts of `released`, so of `allocated`, and `FeeOwed` is kept per token outside every pool. Awards may still spend backer money later, as they always could; once they reach into it, `withdrawable` is 0. Up to 3.1.0, `withdraw` refused any pool with `backer_funded > 0`, so a `fund` of one unit from anyone blocked it until a cancel. Goal pools follow the same rule (section 15, item 34).

From 3.2.1 `withdraw` waits for a pending settlement (invariant 25). A settlement is proposed against the money in the pool, and at execute its `Award` actions are capped at `unallocated`. Under 3.2.0, an owner who put in 1,000 beside a co-funder's 1,000 could withdraw its 1,000 during the notice of an `Overdue` settlement of `[Award(builder, 1,000), Cancel]`: the award then spent the co-funder's money, and the cancel refunded nothing. Now the owner's money stays until the Resolver executes or withdraws the settlement, so the award spends it first and the cancel refunds the co-funder in full. The owner can still pay awards at once during the notice (section 8.5). A requested settlement needs a locked pool, which `withdraw` refuses already, so only a pending one needs the check (section 15, item 35).

**`cancel(pid)`**

- Authorizer: none when `goal_missed(pool)` or `now >= long_stop(pool)`; otherwise the owner, and only on an unlocked pool (`Unauthorized` on a locked one). A settlement's `Cancel` action is the Resolver's path.
- Checks: init, stop, pool, open.
- Preconditions: `allocated == released` (`WrongState`). Unpaid awards are released, reduced or expired first.
- Effects: let `R = unallocated(pool)`. Sets `refundable = min(R, backer_funded)` and status Cancelled, clears `pending_settlement`, and pays the residual `R - refundable` to the owner with `try_transfer`, once the token says the owner can hold it (section 9); if it says no or the transfer fails, the residual goes to `residual_held`. Backers are covered before the owner gets anything.
- Events: `cancelled`, with the reason (Owner, GoalMissed, LongStop, Settlement). A missed goal is reported as GoalMissed even from the long stop.

**`refund(pid, items: Vec<RefundItem>)`**

- Authorizer: none.
- Checks: init, stop, pool; batch size.
- Preconditions: the pool is Cancelled (`WrongState`); every contribution exists (`NotFound`).
- Effects, per item: skipped if the contribution is closed or `from` is the owner. Otherwise `paid = floor(amount * refundable / backer_funded)`; sets `refunded = Some(paid)` and, once the token says `from` can hold it (section 9), transfers `paid` to `from` with `try_transfer`. If it says no or the transfer fails, the contribution is left open for a retry and no event is emitted for it. A `paid` of 0 closes the contribution with no transfer and still emits `refunded`. An item repeated in one batch is paid once.
- Events: one `refunded` per paid item.

**`claim_residual(pid)`**

- Authorizer: none.
- Checks: init, stop, pool.
- Preconditions: `residual_held > 0` (`WrongState`).
- Effects: sets it to 0 and transfers it to the owner; a failure fails the call (`TransferFailed`).
- Events: `residual_claimed`.

**`sweep_fees(token)`**

- Authorizer: none.
- Checks: init, stop.
- Preconditions: `FeeOwed(token) > 0` (`WrongState`).
- Effects: sets it to 0 and transfers it to the current fee account; a failure fails the call (`TransferFailed`).
- Events: `fees_swept`.

### 8.5 Settlement

A settlement is the Resolver acting on a pool under rules the owner agreed to at create. It is proposed with a hash of its actions, published off chain with that hash, and executable after the pool's `settlement_notice` (7 days by default, never less) until `SETTLEMENT_EXECUTE_WINDOW` after that, when anyone may expire it. The owner keeps the power to pay during the notice, and execution skips or caps whatever the owner paid.

Grounds, checked at propose and again at execute:

| Ground | Holds when |
|---|---|
| `Overdue` | `overdue(pool)` |
| `Disputed(award, release)` | that entry is `Requested` and Disputed |
| `OwnerRequest` | the pool is locked and `settlement_requested` is true |

Actions allowed by ground:

| Action | Overdue or OwnerRequest | Disputed(a, r) |
|---|---|---|
| `Award(award, recipient, amount)` | yes | no |
| `PayRequest(award, release)` | any Disputed request | only (a, r) |
| `Drop(award, release)` | any Disputed or Pending `AwaitingApproval` entry | only (a, r) |
| `Reduce(award, amount)` | any award | only award a |
| `Cancel` | yes, as the last action | no |

**`request_settlement(pid)`**

- Authorizer: the owner.
- Checks: init, pool, open. Allowed during a pause and a stop.
- Preconditions: the pool is locked and `settlement_requested` is false (`WrongState`). An unlocked pool's owner can cancel without help.
- Effects: sets `settlement_requested`. An executed settlement or the Resolver's `decline_settlement_request` clears it, and the owner may then ask again.
- Events: `settlement_requested`.

**`decline_settlement_request(resolver, pid)`**

- Authorizer: the Resolver.
- Checks: init, pool, open. Allowed during a pause and a stop.
- Preconditions: `settlement_requested` is true (`WrongState`); no settlement pending (`SettlementPending`). A settlement pending on any ground is withdrawn first: one on `OwnerRequest` would lose its ground and hold the pool's `SettlementPending` refusals until withdrawn, and one on another ground clears the request when it executes.
- Effects: clears `settlement_requested`, so the `OwnerRequest` ground no longer holds. Nothing else changes; the owner may ask again.
- Events: `settlement_request_declined`.

**`propose_settlement(resolver, pid, settlement, ground, actions_hash)`**

- Authorizer: the Resolver.
- Checks: init, stop, pause, pool, open; no settlement pending.
- Preconditions: `Settlement(pid, settlement)` is absent (`AlreadyExists`); the ground holds (`SettlementNotAllowed`). Only the hash is checked here; the actions are checked at execute.
- Effects: writes it as Proposed with `executable_at = now + windows.settlement_notice`, and `SettlementAwardIds(pid, settlement)` as `true`; sets `pending_settlement`.
- Events: `settlement_proposed`.

**`execute_settlement(resolver, pid, settlement, actions: Vec<SettlementAction>)`**

- Authorizer: the Resolver.
- Checks: init, stop, pause, pool, open; batch size.
- Preconditions: the settlement exists (`NotFound`) and is Proposed (`WrongState`); `executable_at <= now < expires_at(settlement)` (`TooEarly`, `TooLate`); `sha256(xdr(actions)) == actions_hash`, where `xdr(actions)` is the XDR of the actions as an `ScVal::Vec` (`InvalidArgument`); the ground still holds (`SettlementNotAllowed`); every action is allowed for the ground and none follows a `Cancel` (`SettlementNotAllowed`); when `SettlementAwardIds(pid, settlement)` is set, every `Award` action's id starts with `0xFF` and is no award's (`SettlementNotAllowed`); every `Award` and `Reduce` amount is above 0 (`InvalidAmount`). A settlement whose actions fail these checks can never execute; the Resolver withdraws it.
- Only a settlement creates an award under a reserved id, and only one settlement is pending on a pool at a time, so an award that exists when the actions are checked, before any applies, existed when the settlement was proposed. A settlement proposed before 3.4.0 has no `SettlementAwardIds` entry and keeps the rule it was proposed under: its `Award` actions may use any id, and one that exists is skipped. It executes, or expires, within `SETTLEMENT_EXECUTE_WINDOW` of the end of its notice like any other.
- Effects, in order:
  - `Award`: skipped if the award id exists, which with reserved ids only an earlier action of the same settlement can have made. Otherwise the amount is capped at `unallocated`, and skipped if that is 0. In a goal pool, not `goal_met` fails the call (`GoalNotMet`). A refused recipient fails the call (`RefusedPayee`), except the manager (section 6). The award is written with an empty due schedule, no expiry and `by_manager` false, adds to `allocated` but not to `manager_allocated`, and is paid at once through the payout procedure, in a cosign pool too, where the Resolver is the cosigner.
  - `PayRequest`: skipped unless the entry exists and is still Disputed. A recipient that is the Resolver fails the call (`RefusedPayee`). Otherwise it is paid as `execute` pays it, with a `released` event.
  - `Drop`: skipped unless the entry is Disputed, or Pending and `AwaitingApproval`. Otherwise Voided, its amount leaves `award.scheduled`, and `open_request` is cleared if it named it.
  - `Reduce`: skipped if the award doesn't exist; otherwise capped at `releasable(award)`, and skipped if that is 0.
  - `Cancel`: as `cancel` with reason Settlement. If `allocated > released` at this point (a request still in its review window, say), the call fails (`WrongState`) and can be retried later; the settlement stays Proposed. A request opened during the notice, or disputed then, holds a `Cancel` back the same way, and the hashed actions can't name it. A `Reduce` always lands, so a Resolver facing new requests reduces every award in one settlement, which leaves nothing requestable, and cancels in the next once the requests already open are paid, dropped or executed.
  - Then: state Executed, `pending_settlement` and `settlement_requested` cleared.
- Events: each action's own event (`awarded`, `released`, `schedule_cancelled`, `reduced`, `cancelled`), then `settlement_executed` with the counts applied and skipped.

Capping and skipping means an owner who pays one unit during each notice period can't block a settlement.

**`withdraw_settlement(resolver, pid, settlement)`**

- Authorizer: the Resolver.
- Checks: init, pool. Allowed during a pause and a stop.
- Preconditions: the settlement exists (`NotFound`) and is Proposed (`WrongState`).
- Effects: state Withdrawn; clears `pending_settlement` if it names this settlement. A cancel clears `pending_settlement` but leaves the settlement Proposed, so the Resolver withdraws it on a Cancelled pool too.
- Events: `settlement_withdrawn`.

**`expire_settlement(pid, settlement)`**

- Authorizer: none.
- Checks: init, pool. Allowed during a pause and a stop, and on a Cancelled pool.
- Preconditions: the settlement exists (`NotFound`) and is Proposed (`WrongState`); `now >= expires_at(settlement)` (`TooEarly`).
- Effects: as `withdraw_settlement`: state Withdrawn, and clears `pending_settlement` if it names this settlement. No money moves.
- Events: `settlement_expired`.

### 8.6 Configuration

All of these need init, except as section 8.7 says, and all run during a pause and a stop. None touches pool money.

**`init_from_events_v1(cfg: PoolConfig)`**. See section 12.3.

A role argument that isn't the role in force fails `Unauthorized`; any other breach below fails `InvalidArgument` unless named.

**`propose_admin(admin, new_admin)`** [admin]. `new_admin` exists and is neither the Resolver nor the guardian, in force or pending (section 4, rule 6). Writes `AdminPendingFrom = now + timelock in force` and `AdminPending` with `expires_at = AdminPendingFrom + ADMIN_PENDING_WINDOW`, replacing any earlier ones. Event `admin_proposed`, whose `expires_at` less `ADMIN_PENDING_WINDOW` is when the new admin can accept.

**`accept_admin(new_admin)`** [`new_admin`]. `AdminPending` names it (`Unauthorized`), `now >= AdminPendingFrom` (`TooEarly`), `now < expires_at` (`TooLate`), and it is still neither the Resolver nor the guardian, in force or pending. A rotation proposed before 3.4.0 has no `AdminPendingFrom` and is accepted as it was proposed, until its `expires_at`. Writes `Admin`, removes `AdminPending` and `AdminPendingFrom`. Event `admin_changed`.

**`set_default_fee(admin, fee_bps)`** [admin]. `fee_bps <= MAX_FEE_BPS`. Affects pools created later only. Event `default_fee_set`.

**`set_fee_account(admin, account)`** [admin]. Section 6 rules. Event `fee_account_set`.

**`set_fee_authority(admin, authority)`** [admin]. Exists. Event `fee_authority_set`.

**`grant_fee(fee_authority, owner, pool_id, fee_bps, expires_at)`** [fee authority]. `fee_bps < DefaultFeeBps`; `now < expires_at <= now + FEE_GRANT_MAX`; `Pool(pid)` absent (`AlreadyExists`). Writes `FeeGrant(pid)`, replacing any earlier one. `create_pool` by that owner with that id and that `fee_bps` consumes it. Event `fee_granted`.

**`set_resolver(admin, resolver)`** [admin]. Exists; is neither the admin nor the guardian, in force or pending (section 4, rule 6). First moves a pending change that has taken effect into `Resolver`. Then, when `resolver` is the Resolver in force, removes `ResolverPending`, so a change in waiting is dropped; otherwise writes `ResolverPending { resolver, effective_at: now + RESOLVER_CHANGE_DELAY }`, replacing any earlier one. Until `effective_at` the Resolver in force keeps every power it has. Event `resolver_set`.

**`propose_guardian(admin, guardian)`** [admin]. `guardian` exists, is neither the admin nor the Resolver, in force or pending (section 4, rule 6), and is not the guardian in force. First moves a pending change that has taken effect into `Guardian`. Writes `GuardianPending { guardian, effective_at }`, replacing any earlier one. `effective_at` is `now + timelock in force` while no guardian is in force, and `now + max(timelock in force, MIN_GUARDIAN_CHANGE_DELAY)` when one is (section 15, item 54). A guardian is replaced this way, never removed. Event `guardian_proposed`.

**`cancel_guardian(admin)`** [admin]. A guardian change is pending and not yet in force (`WrongState`). Removes `GuardianPending`; the guardian in force, if any, stays. Event `guardian_proposal_cancelled`.

**`add_token(admin, token, issuer: Option<Address>)`** [admin]. `token` is a SAC and not registered (`AlreadyExists`); `issuer` is None exactly when `token` is the native asset's SAC, whose address the contract derives from the network; the issuer is not the fee account; the SAC's `name()` gives the same issuer: `native` when `issuer` is None, else `CODE:ISSUER` with `ISSUER` the strkey of `issuer`. The name is read only once `token` is known to be a SAC, so no other contract's code runs. Event `token_added`.

**`remove_token(admin, token)`** [admin]. Registered (`TokenNotSupported`). Removes `Token(token)`: new pools can't use it, and live pools keep the issuer they copied at create. Event `token_removed`.

**`pause_entries(admin)`** and **`unpause(admin)`** [admin]. Each fails `WrongState` when entries are already in that state, and `unpause` fails after renounce (`UpgradeNotAllowed`). Events `entries_paused`, `entries_unpaused`.

**`stop(admin, until)`** [admin]. Any breach fails `LimitExceeded`.

- Not stopped (`now >= StoppedUntil`): a new incident. `now < until <= now + STOP_MAX`, and once any incident has existed, `now >= StoppedUntil + max(timelock in force, MIN_STOP_GAP)` (Q7). Writes `StopIncident { started_at: now, renewed: false }`.
- Stopped: a renewal (Q6). A guardian is in force; the incident is not yet renewed; an upgrade proposal is pending and has not carried a renewal (`stop_renewed` is false); `StoppedUntil < until <= proposal.executable_at + STOP_RENEWAL_SLACK`. Sets `renewed` on the incident and `stop_renewed` on the proposal. So a cancelled and re-proposed upgrade gives the incident no second renewal, and a proposal that carried one renewal can't carry another in a later incident.
- Writes `StoppedUntil = until`. Event `stopped`.

**`lift_stop(admin)`** [admin]. A stop holds (`WrongState`). Sets `StoppedUntil = now`, ending the incident. Event `stop_lifted`. `guardian_lift_stop`, once the stop has been renewed, and `apply_upgrade` also end it.

**`set_timelock(admin, secs)`** [admin]. `MIN_TIMELOCK <= secs <= MAX_TIMELOCK`. The timelock in force at a time is the pending value from its `effective_at`, else `TimelockSecs`. Raising (to at least the one in force) writes `TimelockSecs = secs` at once and drops any pending lowering. Lowering writes `TimelockSecs` = the one in force and `TimelockPending { secs, effective_at: now + the one in force }`, replacing any earlier lowering. Event `timelock_set`, with `effective_at = now` for a raise.

### 8.7 Upgrades

These three work before init, on the stored `Admin` and `PRE_INIT_TIMELOCK`, and after it on `TimelockSecs`. They run during a pause and a stop.

**`propose_upgrade(admin, wasm_hash, version)`** [admin]. Not renounced and no proposal pending (`UpgradeNotAllowed`; cancel first, a pending proposal is never overwritten); `wasm_hash` is not 1.8.0's, nor on a `testnet` build events 2.1.0's, once `Funded` is set (`UpgradeNotAllowed`, section 12.5); `version` is not empty (`InvalidArgument`). Writes `UpgradeProposal` with `executable_at = now + timelock in force`, `expires_at = executable_at + UPGRADE_APPLY_WINDOW` and `stop_renewed` false. Event `upgrade_proposed`.

**`cancel_upgrade(admin)`** [admin]. A proposal is pending (`UpgradeNotAllowed`). Removes it. Event `upgrade_cancelled`. The guardian can do the same with `guardian_cancel_upgrade` (section 8.10).

**`apply_upgrade(admin)`** [admin]. A proposal is pending (`UpgradeNotAllowed`); its `wasm_hash` is not 1.8.0's, nor on a `testnet` build events 2.1.0's, once `Funded` is set (`UpgradeNotAllowed`), so a rollback proposed before the first `fund` can't be applied after it; no guardian change is pending and not yet in force (`UpgradeNotAllowed`), so an upgrade never lands while the address that may cancel it is changing; `executable_at <= now < expires_at` (`TooEarly`, `TooLate`). Removes the proposal, ends any stop, and moves a Resolver change and a guardian change that have taken effect into `Resolver` and `Guardian`, removing their pending entries, so the stored keys name the roles in force when the code changes; a Resolver change still waiting stays in `ResolverPending`. Then emits `upgrade_completed` and calls `env.deployer().update_current_contract(ContractExecutable::Wasm(wasm_hash))`, which takes effect when the invocation ends. Only a Wasm hash is accepted, never an externally managed executable.

**`renounce_upgrades(admin)`** [admin]. Entries are paused (`WrongState`); not renounced already and no proposal pending (`UpgradeNotAllowed`). Writes `UpgradesRenounced`; from then on `propose_upgrade` and `unpause` fail. Exits stay open. The platform verifies off chain that liabilities are zero before calling it (question Q12).

### 8.8 Reads

`version() -> String` (works before init); `config() -> ConfigView`, whose `resolver` is the Resolver in force; `admin_pending() -> Option<AdminProposal>`, which the new admin can accept from `expires_at - ADMIN_PENDING_WINDOW`; `resolver_pending() -> Option<ResolverPending>`, a Resolver change not yet in force; `guardian() -> Option<Address>`, the guardian in force, None until the first change takes effect; `guardian_pending() -> Option<GuardianPending>`, a guardian change not yet in force; `pool_key(owner, pool_id) -> BytesN<32>`; `get_pool(pid)`; `get_award(pid, award)`; `get_contribution(pid, from, contribution)`; `get_release(pid, award, release)`; `get_settlement(pid, settlement)`; `fee_owed(token)`, 0 when nothing is owed; `token_info(token) -> Option<TokenInfo>`; `stop_state() -> Option<StopState>` (None until the first stop); `upgrade_proposal() -> Option<UpgradeProposal>` (works before init); `timelock() -> u64`, the timelock in force; `timelock_pending() -> Option<TimelockChange>`, a lowering not yet in force. Reads return `Option` where an entry may be absent and extend no TTL; every read but the two marked fails `NotInitialized` before init.

### 8.9 Pause and stop

The pause blocks only new money in and new allocations. The stop blocks everything that moves money, exits included, for a bounded time; it exists for a bug in an exit path, which the pause can't stop.

| Entrypoint | Pause | Stop |
|---|---|---|
| `create_pool`, `fund`, `award`, `raise`, `schedule` | blocked | blocked |
| `propose_settlement`, `execute_settlement` | blocked | blocked |
| `release`, `approve_release`, `approve_request`, `execute`, `request_payment`, `reduce`, `expire`, `claim` | open | blocked |
| `withdraw`, `withdraw_contribution`, `cancel`, `refund`, `claim_residual`, `sweep_fees`, `extend_goal_by`, `extend_settle_by` by the Resolver | open | blocked |
| `dispute`, `cancel_scheduled`, `set_manager`, `extend_settle_by` by the owner, `request_settlement`, `decline_settlement_request`, `withdraw_settlement`, `expire_settlement` | open | open |
| configuration, upgrade and guardian entrypoints, reads | open | open |

A settlement is Boundless acting on a pool, not a user leaving it, so the pause and the stop both block its proposal and execution; the owner's ask, the Resolver's decline of it and the Resolver's withdrawal change no balance and stay open.

For unlocked pools the upgrade timelock is an exit window, unless the admin stops the contract during it: a stop can last longer than a timelock under `STOP_MAX`, and the guardian is then what stands against a hostile upgrade (section 15, item 53). For locked and goal pools it is only a notice window, because their funders can't leave during it; the published policy says so.

### 8.10 The guardian

The guardian has these four calls and no other power. Each needs init, takes the guardian in force as its first argument (`Unauthorized` otherwise), runs during a pause and a stop, and moves no money.

**`guardian_cancel_upgrade(guardian)`** [guardian]. A proposal is pending (`UpgradeNotAllowed`). Removes it, as `cancel_upgrade` does. Event `guardian_upgrade_cancelled`.

**`guardian_lift_stop(guardian)`** [guardian]. A stop holds and has been renewed (`WrongState`). Sets `StoppedUntil = now`, ending the incident, as `lift_stop` does; the next incident waits the gap of Q7 from then. The admin's first stop of an incident runs its course, at most `STOP_MAX`: the guardian bounds a renewal, the one way a stop holds the exits longer, and `guardian_cancel_upgrade` covers the pending upgrade at any time, during a stop or not (section 15, item 50). Event `guardian_stop_lifted`.

**`guardian_cancel_admin(guardian)`** [guardian]. `AdminPending` exists (`WrongState`). Removes `AdminPending` and `AdminPendingFrom`. Event `guardian_admin_cancelled`, naming the admin that was pending.

**`guardian_cancel_resolver(guardian)`** [guardian]. A Resolver change is pending and not yet in force (`WrongState`). Removes `ResolverPending`; the Resolver in force stays. Event `guardian_resolver_cancelled`, naming the Resolver that was pending.

## 9. The payout procedure

Every payout of an award goes through one procedure, `pay(pool, award, gross)`:

1. `fee = floor(gross * fee_bps / 10,000)` in a `FromRelease` pool, else 0; `net = gross - fee`.
2. Add `gross` to `award.released` and `pool.released`, and write both.
3. If `fee > 0`, ask the token about the fee account as step 4 asks about the recipient, then `try_transfer` the fee to it; if the token says no or the transfer fails, add the fee to `FeeOwed(token)` and emit `fee_deferred`.
4. Ask the token whether the recipient's base address can hold it: `authorized(recipient.address())` must return `Ok(true)`, which is the check the token's own `transfer` makes before it credits a holder (an authorized trustline for a G; for a C an authorized balance, or none yet on an asset that doesn't require authorization). If it does, `try_transfer` `net` to `award.recipient` (the `MuxedAddress`).
5. If the token said no, or the transfer failed, add `net` to `award.held`, write the award, and emit `payment_deferred` with that `net`. The payout event, emitted after it, then shows `paid = 0`. The fee is taken either way, so `claim` takes none.

State is written before the transfers. The host forbids re-entry, and the only calls out are to the token.

Steps 3 and 4 ask before they transfer because a refused transfer can fail the transaction. The token debits the pool before it finds the receiver can't be credited; the host rolls that back, but the pool's balance entry stays in the footprint as written. Simulation leaves the bytes of an entry it rolled back out of the write bytes it declares, while the network charges every entry the footprint writes, so when no other transfer in the transaction writes the pool's balance, a transaction assembled from simulation fails on chain with `resource_limit_exceeded`. Under 3.0.0 an `award` of one place to a G with no trustline failed this way. `authorized` writes nothing, so a receiver it refuses gets no transfer and leaves no such entry.

Every transfer out that must not fail its call asks this way, through one helper: the payout and its fee here, the fee at `fund`, each refund and the owner residual (sections 7 and 8.4). A receiver the token refuses is held, owed or left open instead (Q18). The calls that fail when their transfer fails (`withdraw`, `withdraw_contribution`, `claim`, `claim_residual`, `sweep_fees`) don't ask: a refused transfer fails them in simulation as on chain, so they can't land short of resources. The one refusal `authorized` can't see is a limit on the receiving balance: a trustline at its limit, or for XLM, whose `authorized` always says yes, a balance at its maximum or a missing account paid less than the reserve that would create it. That transfer is still tried and fails, with the risk above. The question costs one call to the token per transfer and emits no event.

## 10. Events

Every event is published by the pool contract. Its topics are a vector: the event's name as a `Symbol`, then the topics listed below, which are the `pid` for pool events and `fee_granted`, the token for `fees_swept` and `fee_deferred`, and none for the other configuration events. No topic equals one of 1.8.0's (section 16).

The data takes one of two formats, given per event:

- map: an `ScMap` from each field's name, a `Symbol`, to its value. Every listed field is always present, and an `Option` that is None is written as `Void`; the two events with an `Option` field are declared non-sparse, since SDK 30 otherwise leaves a None field out. An event with no fields has an empty map.
- vec: an `ScVec` of the values in the order listed, None written as `Void`. The payout events and `refunded` use it, since a batch carries up to `MAX_BATCH` (18) of them.

Values are encoded as `#[contracttype]` encodes them: `PoolTerms` as a map of its fields; `CancelReason` and `Ground` as a vector of the variant's name and then its values, so `CancelReason::Owner` is `[Owner]` and `Ground::Disputed(award, release)` is `[Disputed, award, release]`.

Each payout of an award emits exactly one payout event: `awarded` when paid at award, `released`, `executed`, or `claimed`. It carries `to`, the recipient's base address, and `to_muxed_id`, its muxed id or `Void`, like the SAC's own `transfer` event. In `awarded`, `released` is the award's amount when it was paid at award and 0 otherwise. In `awarded`, `released` and `executed`, `fee` is the fee taken (0 in an `OnTop` pool), `paid` is what the recipient received, and `released - fee - paid` is what was held; a held payout's event is preceded by `payment_deferred` with that amount. `claimed` pays a held amount and takes no fee.

Within a call, the token's `transfer` events for a step come before the pool's event for it. A fee the fee account can't take emits `fee_deferred` where its `transfer` would have been: before `funded`, and before a payout's `payment_deferred` and payout event. `execute_settlement` emits each applied action's event in order, then `settlement_executed`, which also clears the pool's `settlement_requested` and `pending_settlement`; `cancelled` clears `pending_settlement` and leaves the settlement Proposed. Init emits `initialized`, then one `token_added` per token. `apply_upgrade` emits `upgrade_completed` before the new code takes over at the end of the call.

The events don't repeat what the caller chose and the reads return: an award's due schedule, `expires_at` and `by_manager` come from `get_award`, and the pool's `manager_allocated` from `get_pool`.

| Event | Topics | Format | Data | Emitted by |
|---|---|---|---|---|
| `pool_created` | `pid: BytesN<32>` | map | `owner: Address`, `pool_id: BytesN<32>`, `terms: PoolTerms` | `create_pool` |
| `funded` | `pid: BytesN<32>` | map | `from: Address`, `contribution: BytesN<32>`, `amount: i128`, `fee: i128` | `fund` |
| `awarded` | `pid: BytesN<32>` | vec | `award: BytesN<32>`, `to: Address`, `to_muxed_id: Option<u64>`, `amount: i128`, `released: i128`, `fee: i128`, `paid: i128` | `award`, settlement `Award` |
| `raised` | `pid: BytesN<32>` | map | `award: BytesN<32>`, `amount: i128` | `raise` |
| `reduced` | `pid: BytesN<32>` | map | `award: BytesN<32>`, `amount: i128` | `reduce`, settlement `Reduce` |
| `release_requested` | `pid: BytesN<32>` | map | `award: BytesN<32>`, `release: BytesN<32>`, `amount: i128` | `release` in a cosign pool |
| `released` | `pid: BytesN<32>` | vec | `award: BytesN<32>`, `release: BytesN<32>`, `to: Address`, `to_muxed_id: Option<u64>`, `released: i128`, `fee: i128`, `paid: i128` | `release`, `approve_release`, `approve_request`, settlement `PayRequest` |
| `payment_deferred` | `pid: BytesN<32>` | map | `award: BytesN<32>`, `held: i128` | the payout procedure, when the recipient can't hold the token or the transfer fails |
| `claimed` | `pid: BytesN<32>` | vec | `award: BytesN<32>`, `to: Address`, `to_muxed_id: Option<u64>`, `paid: i128` | `claim` |
| `scheduled` | `pid: BytesN<32>` | map | `award: BytesN<32>`, `release: BytesN<32>`, `amount: i128`, `not_before: u64` | `schedule` |
| `executed` | `pid: BytesN<32>` | vec | `award: BytesN<32>`, `release: BytesN<32>`, `to: Address`, `to_muxed_id: Option<u64>`, `released: i128`, `fee: i128`, `paid: i128` | `execute` |
| `schedule_cancelled` | `pid: BytesN<32>` | map | `award: BytesN<32>`, `release: BytesN<32>`, `amount: i128`, `voided: bool` | `cancel_scheduled` (voided from the long stop), settlement `Drop` (voided) |
| `expired` | `pid: BytesN<32>` | map | `award: BytesN<32>`, `returned: i128` | `expire` |
| `withdrawn` | `pid: BytesN<32>` | map | `amount: i128` | `withdraw` |
| `cancelled` | `pid: BytesN<32>` | map | `reason: CancelReason`, `refundable: i128`, `residual: i128`, `residual_paid: i128` | `cancel`, settlement `Cancel`; `residual - residual_paid` is held |
| `refunded` | `pid: BytesN<32>` | vec | `from: Address`, `contribution: BytesN<32>`, `paid: i128` | `refund`, once per contribution closed |
| `residual_claimed` | `pid: BytesN<32>` | map | `paid: i128` | `claim_residual` |
| `contribution_withdrawn` | `pid: BytesN<32>` | map | `from: Address`, `contribution: BytesN<32>`, `amount: i128` | `withdraw_contribution` |
| `settle_by_extended` | `pid: BytesN<32>` | map | `settle_by: u64`, `by_resolver: bool` | `extend_settle_by` |
| `goal_extended` | `pid: BytesN<32>` | map | `goal_by: u64` | `extend_goal_by` |
| `payment_requested` | `pid: BytesN<32>` | map | `award: BytesN<32>`, `release: BytesN<32>`, `amount: i128`, `not_before: u64` | `request_payment` |
| `disputed` | `pid: BytesN<32>` | map | `award: BytesN<32>`, `release: BytesN<32>` | `dispute` |
| `manager_set` | `pid: BytesN<32>` | map | `manager: Option<Address>`, `allowance: i128` | `set_manager`; `Void` removes the manager |
| `settlement_requested` | `pid: BytesN<32>` | map | `owner: Address` | `request_settlement` |
| `settlement_request_declined` | `pid: BytesN<32>` | map | none | `decline_settlement_request` |
| `settlement_proposed` | `pid: BytesN<32>` | map | `settlement: BytesN<32>`, `ground: Ground`, `actions_hash: BytesN<32>`, `executable_at: u64` | `propose_settlement` |
| `settlement_executed` | `pid: BytesN<32>` | map | `settlement: BytesN<32>`, `applied: u32`, `skipped: u32` | `execute_settlement` |
| `settlement_withdrawn` | `pid: BytesN<32>` | map | `settlement: BytesN<32>` | `withdraw_settlement` |
| `settlement_expired` | `pid: BytesN<32>` | map | `settlement: BytesN<32>` | `expire_settlement` |
| `initialized` | none | map | `version: String`, `admin: Address`, `fee_account: Address`, `default_fee_bps: u32`, `fee_authority: Address`, `resolver: Address`, `timelock_secs: u64` | `init_from_events_v1`, the constructor |
| `admin_proposed` | none | map | `admin: Address`, `expires_at: u64` | `propose_admin`; the new admin can accept from `expires_at` less `ADMIN_PENDING_WINDOW` |
| `admin_changed` | none | map | `admin: Address` | `accept_admin` |
| `default_fee_set` | none | map | `fee_bps: u32` | `set_default_fee` |
| `fee_account_set` | none | map | `account: Address` | `set_fee_account` |
| `fee_authority_set` | none | map | `authority: Address` | `set_fee_authority` |
| `resolver_set` | none | map | `resolver: Address` | `set_resolver`; that Resolver is in force from this ledger's time plus `RESOLVER_CHANGE_DELAY`, at once when it is the one in force, unless a later `resolver_set` or `guardian_resolver_cancelled` comes first |
| `fee_granted` | `pid: BytesN<32>` | map | `fee_bps: u32`, `expires_at: u64` | `grant_fee` |
| `token_added` | none | map | `token: Address`, `issuer: Option<Address>` | `add_token`, init; `Void` is the native asset |
| `token_removed` | none | map | `token: Address` | `remove_token` |
| `entries_paused` | none | map | none | `pause_entries` |
| `entries_unpaused` | none | map | none | `unpause` |
| `stopped` | none | map | `until: u64`, `renewal: bool` | `stop` |
| `stop_lifted` | none | map | none | `lift_stop` |
| `timelock_set` | none | map | `secs: u64`, `effective_at: u64` | `set_timelock`; `effective_at` is now for a raise |
| `upgrade_proposed` | none | map | `wasm_hash: BytesN<32>`, `version: String`, `executable_at: u64`, `expires_at: u64` | `propose_upgrade` |
| `upgrade_cancelled` | none | map | `wasm_hash: BytesN<32>` | `cancel_upgrade` |
| `upgrade_completed` | none | map | `wasm_hash: BytesN<32>`, `version: String` | `apply_upgrade` |
| `upgrades_renounced` | none | map | none | `renounce_upgrades` |
| `guardian_proposed` | none | map | `guardian: Address`, `effective_at: u64` | `propose_guardian` |
| `guardian_proposal_cancelled` | none | map | `guardian: Address` | `cancel_guardian`; the guardian that was pending |
| `guardian_upgrade_cancelled` | none | map | `wasm_hash: BytesN<32>` | `guardian_cancel_upgrade` |
| `guardian_stop_lifted` | none | map | none | `guardian_lift_stop` |
| `guardian_admin_cancelled` | none | map | `admin: Address` | `guardian_cancel_admin`; the admin that was pending |
| `guardian_resolver_cancelled` | none | map | `resolver: Address` | `guardian_cancel_resolver`; the Resolver that was pending |
| `fees_swept` | `token: Address` | map | `amount: i128` | `sweep_fees` |
| `fee_deferred` | `token: Address` | map | `amount: i128` | `fund` and the payout procedure, when the fee account can't take a fee and it is added to `FeeOwed` |

A unit test reads this table and fails unless it matches the contract's event specs exactly.

### 10.1 Event bytes

A transaction holds at most 16,384 bytes of contract events, the token's included. Measured on the SDK 30 host, whose test assets have the three-letter code `aaa`, an award paid at once costs, per item in a `FromRelease` pool, 768 bytes to a G, 760 to a C, 836 to an M and 828 to a W: the fee's `transfer` (240), the recipient's `transfer` (236 to 300) and `awarded` (284 to 296). An `OnTop` pool has no fee transfer. A settlement adds `settlement_executed` (240 bytes); an `Award` action costs what an award paid at once does, and a `PayRequest` pays with `released`, 20 bytes more than `awarded`, and only to a G or a C, since a muxed recipient can't request payment. A token transfer names its asset as `CODE:ISSUER` in a topic, so a twelve-letter code adds 12 bytes to each transfer, 24 to an item that pays a fee.

The `authorized` call before each transfer out (section 9) emits no event, so these sizes hold. A fee the fee account can't take emits `fee_deferred` (160 bytes) in place of the fee's `transfer` (240), and it names the token by address, not by asset code, so a deferred fee only lowers an item's cost. So `MAX_BATCH` is 18 (Q2). The largest batch is a settlement of 18 `Award` actions to M recipients in a `FromRelease` pool of a twelve-letter asset: `240 + 18 * (836 + 24) = 15,720` bytes. At 19 that batch is 16,580 bytes and fails. The unit tests measure awards, settlement awards and paid requests at `MAX_BATCH` for every recipient and fee mode, and add the longest code's bytes.

The other batches stay below that one. A held payout has no transfer to its recipient (a transfer that fails leaves no event): the fee's `transfer`, `payment_deferred` and the payout event cost 744 bytes to a G, 740 to a C, 748 to a W and 752 to an M at its trustline limit, the one M that can be held, since the refused list takes an M only with an authorized trustline; a held `PayRequest` costs 20 bytes more, 764 to a G. A refund costs its `transfer` and `refunded`, 464 bytes to a G and 456 to a C. A settlement's `Cancel` adds `cancelled` and the `transfer` of the owner residual, 532 bytes. With a twelve-letter code, the largest held batch is a settlement of 18 `PayRequest` actions to G payees, `240 + 18 * (764 + 12) = 14,208` bytes; the largest refund batch is `18 * (464 + 12) = 8,568`; and the largest settlement ending in `Cancel`, 17 `Award` actions to M recipients and the `Cancel`, is `240 + 17 * (836 + 24) + 532 + 12 = 15,404`. The unit tests measure each at `MAX_BATCH` for every payee the token refuses and every backer kind.

On testnet on 7 Dec 2026, on 3.4.0 in a twelve-letter asset, batches of 18 awards paid at once to G, M, C and W payees, one with a held item, and a batch of 18 refunds to G backers emitted exactly these sizes (TEST-PLAN section 7).

## 11. Invariants

Each one is a property test in `TEST-PLAN.md`.

For a pool, its liability is what the contract owes on its behalf: while Open, `owner_funded + backer_funded - withdrawn - released + sum(held)`; once Cancelled, `refundable - sum(refunds paid) + residual_held + sum(held)`.

1. Everything a pool pays out (award payouts and their fees, withdrawals, the owner residual, refunds and withdrawn contributions), plus what it holds for recipients, is at most the sum of every contribution ever credited to it.
2. `allocated <= owner_funded + backer_funded - withdrawn`.
3. For every award, `released + scheduled <= amount`.
4. `manager_allocated <= manager_allowance`.
5. In a goal pool, nothing is funded from `goal_by`, and nothing is awarded or raised while the goal is unmet.
6. Money leaves only to an award's recorded recipient, a recorded funder, the owner, or the fee account.
7. Each id is created once. A release entry pays at most once, and never before its `not_before` unless the owner approves a request early (`approve_request`). From 3.4.0 `award` creates no award under an id whose first byte is `0xFF`, and a settlement proposed from 3.4.0 creates awards only under such ids, none of which an award had when it was proposed.
8. For each token, the contract's balance is at least the sum of the liabilities of that token's pools plus `FeeOwed(token)`. The difference is surplus that no entrypoint can move.
9. A locked pool's money leaves only as award payouts, through a settlement, or by a cancel from the long stop.
10. `settle_by` and `goal_by` only move forward, and an extension never sets `settle_by` more than `RESOLVER_SETTLE_EXTENSION_MAX` past `settle_by_original`.
11. No award is created or raised for a payee on the refused list (section 6) at that moment.
12. Held payments never expire: no cancel, long stop or settlement reduces `held`; only `claim` pays it, to the recorded recipient.
13. A pool's `fee_bps` and `fee_mode` never change after create, `fee_bps <= 1,000`, and every fee is the floor of the amount times `fee_bps` over 10,000.
14. The admin never moves pool money, edits an award or changes a live pool's fee. The Resolver moves pool money only by `approve_release` to the recorded recipient, or by a settlement executed from its pool's `settlement_notice` (7 days or more) after it was proposed and before `SETTLEMENT_EXECUTE_WINDOW` after that. Its `decline_settlement_request` moves no money and changes nothing but the pool's `settlement_requested`. It is never made a payee: `award`, `raise` and a settlement `Award` refuse the Resolver in force at that moment, and the one a pending change names (invariant 11). It can never approve or settle a payment to itself: `approve_release` and a settlement `PayRequest` refuse an award whose recipient is the Resolver in force at that moment. An award made before its recipient became the Resolver keeps paying that recipient by every other path (section 15, item 29).
15. Refunds of a Cancelled pool pay each backer `floor(amount * refundable / backer_funded)` once, where `refundable = min(unallocated, backer_funded)` at cancel, so no backer gets back more than it put in, and they sum to at most `refundable`. Backers are covered before any owner residual.
16. From `long_stop`, anyone with no role signature can bring a pool to Cancelled and refund its backers: every award can expire, every Disputed or `AwaitingApproval` entry can be voided, every other Pending entry is executable (a request at most `MAX_REVIEW` after the long stop, since none is made from it), and `cancel` needs no auth. Neither the owner nor the Resolver can extend `settle_by` from then, so the long stop stays reached.
17. The pause never blocks an exit. A stop never runs past `STOP_MAX` from its start unless it is renewed once, while an upgrade is pending and a guardian is in force, to at most that proposal's `executable_at + STOP_RENEWAL_SLACK`; each proposal carries at most one renewal. A new incident starts at least `MIN_STOP_GAP`, and at least one timelock in force, after the last one ended. A guardian change takes effect, and a new admin is accepted, no sooner than one timelock in force after its proposal, and the replacement of a guardian in force no sooner than `MIN_GUARDIAN_CHANGE_DELAY` after it. A Resolver change takes effect `RESOLVER_CHANGE_DELAY` after it is made.
18. Every entrypoint requires at most one authorization.
19. Every payout of an award emits exactly one payout event with `to` and `to_muxed_id`.
20. Pool v1 writes no 1.8.0 or 2.1.0 key except `Admin`, reads none except `Admin` and the presence of `Version`, and emits none of 1.8.0's topics.
21. Pool v1 calls no contract other than registered tokens, and the Stellar Asset Contract being registered, for its `name()`.
22. An upgrade installs only a Wasm hash, only through the admin, only from `executable_at` to `expires_at`, and never while a guardian change is pending; propose and apply work before init; nothing can be proposed after renounce; and 1.8.0's Wasm, or on a `testnet` build events 2.1.0's, is neither proposed nor applied once `Funded` is set.
23. No payout, fee, refund or owner residual tries a transfer to a receiver whose base address the token says can't hold it (`authorized` is not `Ok(true)`): the payout's net amount is held, the fee owed, the refund left open and the residual held instead. Only a refusal `authorized` can't report, a limit on the receiving balance, reaches a failed transfer.
24. A `withdraw` never leaves `unallocated` below `backer_funded`: it takes only money the owner funded and nobody was awarded, so a cancel right after it refunds every open backer contribution in full.
25. No `withdraw` lands while a settlement is pending, so the money a settlement was proposed against leaves the pool during its notice only as award payouts. Nor does a `release` in a cosign pool, so no entry awaiting the Resolver's approval opens during a notice.
26. The guardian moves no money and changes no configuration: each of its calls only removes the pending upgrade, ends a stop that has been renewed, removes a pending admin rotation or removes a pending Resolver change. The admin, the Resolver and the guardian in force are three different addresses.

## 12. The in-place upgrade

### 12.1 What happens

The upgrade swaps only the executable at the events contract's address. The address, every storage entry, their TTLs and the token balances (held in each SAC, keyed by the contract's address) all stay. 1.8.0's `apply_upgrade` calls `update_current_contract`, which takes effect when that invocation ends, so 1.8.0's code finishes the call: it writes `Version`, the version string the admin passed it ("3.4.0" for this release), removes its `PendingUpgrade` and emits `upgrade_applied` and `upgraded`. The next invocation runs pool v1. The constructor never runs on upgrade, so pool v1 is set up by `init_from_events_v1`.

### 12.2 Before init

Until `Config` exists, every entrypoint returns `NotInitialized` except `init_from_events_v1`, `version()`, `upgrade_proposal()`, `propose_upgrade`, `cancel_upgrade` and `apply_upgrade`. Those work on the stored `Admin` and `PRE_INIT_TIMELOCK`, so a failed or skipped init can't leave the address without an upgrade path. Nothing moves money in this state.

### 12.3 `init_from_events_v1(cfg: PoolConfig)`

- Authorizer: `cfg.admin`, which must equal the stored `Admin` (`Unauthorized`).
- Preconditions, in this order: `Config` is absent (`AlreadyInitialized`); 1.8.0's `Version` key is present (`NotUpgradedFromEvents`); `cfg.admin` is the stored `Admin` (`Unauthorized`); no upgrade proposal is pending (`UpgradeNotAllowed`). Then the shared init checks, each `InvalidArgument` unless named: the admin, Resolver and fee authority exist; the fee account passes section 6; `default_fee_bps <= MAX_FEE_BPS`; `MIN_TIMELOCK <= timelock_secs <= MAX_TIMELOCK`; the Resolver differs from the admin; every token passes `add_token`'s rules, a repeated one failing `AlreadyExists`.
- Effects: writes `Config`, `PoolFeeAccount`, `DefaultFeeBps`, `FeeAuthority`, `Resolver`, `TimelockSecs`, each `Token`, and `EntriesPaused = true`. The Resolver is in force at once, and the instance starts with no guardian. Writes no 1.8.0 key, and doesn't touch `Admin`. Extends the instance and code to the maximum TTL.
- Events: `initialized`, then one `token_added` per token.

The constructor, `__constructor(cfg: PoolConfig)`, is for fresh deploys only. It writes `Admin = cfg.admin` and runs the same shared checks and effects, without the three guards that only an upgraded instance needs. Production has one init path: the pilot instance is a fresh deploy of the same 1.8.0 Wasm, upgraded and initialized by `init_from_events_v1` like the canonical address.

### 12.4 What the drain must leave

Pool v1 can't read or pay 1.8.0 obligations, so before the upgrade is proposed, the address must be in this state. The contract checks none of it; it is verified on chain beforehand and replayed in the storage tests.

1. 1.8.0's token whitelist no longer holds USDC or XLM, so `create_event` is closed on chain while every exit stays open.
2. Every 1.8.0 event is terminal: nothing owed (`EventOwedTotal` 0), no unclaimed prize, no `CancellationState`, no `UnclaimedRefund`.
3. 1.8.0 is paused, so `Paused` is true in storage and a rollback brings back a paused 1.8.0.
4. The balance of each token equals a listed surplus. Pool v1 attributes it to no pool and can't move it (invariant 8).
5. The instance and the 1.8.0 code are live, restored if archived, and pool v1's Wasm is uploaded with its code TTL at the maximum.

### 12.5 Rollback

After apply and before the first `fund` at the address, the admin may propose 1.8.0's Wasm hash through pool v1's own `propose_upgrade`. 1.8.0 comes back paused with its keys intact and reads every event, because pool v1 wrote no 1.8.0 key except `Admin`, which has the same type. After the first `fund`, there is no rollback; fixes go forward, because 1.8.0 can't see pool v1's entries and the pools' money would sit where neither version pays it out. The contract enforces this from 3.4.0: the first `fund` sets `Funded`, and from then `propose_upgrade` and `apply_upgrade` refuse 1.8.0's Wasm hash, `acf70ca019f75ee6bc60f7806254dfb3508fd5a76634c708977e6030870dc654`, a compiled constant (`UpgradeNotAllowed`, replay R12). The `testnet` build also refuses, on the same flag, events 2.1.0's Wasm hash, `c742cb96e0a92f10241ce3d35cd21b09b2f382fc4f4696a1b5fac290d1b9cd38`, a second compiled constant that only that build has: the testnet events contract runs 2.1.0, not 1.8.0 (section 12.7), and 2.1.0 can't see a pool either. The hash is the one that contract's own upgrade to 2.1.0 installed on 8 Oct 2026, and testnet serves under it a Wasm whose `version` meta is 2.1.0. The mainnet build refuses only 1.8.0's hash, and the rule leaves its Wasm unchanged. An instance funded before 3.4.0, such as the testnet pool, has no `Funded` until its next `fund`; until then the rule rests on the admin, as it did before. A rolled-back 1.8.0 still reports the `Version` its apply wrote, pool v1's version string, so clients identify the code by its Wasm hash, never by `version()`. A later upgrade forward lands on pool v1 as it was left, initialized and with its configuration, so it needs no second `init_from_events_v1` and would refuse one.

A rollback to a pool v1 release before 3.4.0 is not a supported recovery step: fixes go forward as a new version. Such a release reads none of the keys 3.4.0 adds, so it drops the guardian and the delays on admin and Resolver changes: it accepts a pending admin rotation at once, puts a new Resolver in force at `set_resolver`, ignores a Resolver change still waiting in `ResolverPending`, and lets a stop renew with no guardian. It drops the other 3.4.0 rules too, the refusal of 1.8.0's Wasm once `Funded` is set among them. `apply_upgrade` writes the Resolver and guardian changes in force into `Resolver` and `Guardian` first, so such a release would find the Resolver in force where it reads it.

### 12.6 Clients across the boundary

- `version()` on pool v1 returns its compiled version and never reads 1.8.0's `Version`.
- An indexer splits decoding at 1.8.0's `upgrade_applied` event and pool v1's `initialized`. Topics don't overlap, so a decoder can dispatch on (contract, topic) and the version in force at the ledger.
- Calls are built against the live contract spec; a call built for 1.8.0's `propose_upgrade(hash, version)` does not match pool v1's `propose_upgrade(admin, hash, version)`.

### 12.7 Testnet

The testnet rehearsal upgrades events 2.1.0 at `CBEODVJGUYCIYTVXD7KI5UG3BJ2UE4T7AGI2TGY3T4Q5GQRFGTRYVTZP`, whose grant state can't be drained. The contract doesn't check the drain, so the rehearsal skips that verification and writes off the test balances; it also proves pool v1 ignores 2.x state. Testnet builds have no timelock, so the timelocked path is proven on the mainnet pilot instance and in the replay. Once a pool there is funded, the `testnet` build refuses an upgrade to 2.1.0's Wasm, as both builds refuse 1.8.0's (section 12.5).

## 13. Error enum

A fresh `#[contracterror]` enum, `PoolError`, numbered from 1. Clients pick the decoder by contract version, so codes may overlap 1.8.0's. It has 26.

| Code | Name | Meaning |
|---|---|---|
| 1 | `NotInitialized` | `Config` absent |
| 2 | `AlreadyInitialized` | init ran already |
| 3 | `NotUpgradedFromEvents` | 1.8.0's `Version` absent at init |
| 4 | `Unauthorized` | the role argument is not the role in force, or the path needs an authorizer the call lacks, such as a muxed recipient's request |
| 5 | `InvalidAmount` | an amount at most 0, or arithmetic overflow |
| 6 | `InvalidArgument` | a bad date, flag, combination or hash, an award id reserved for settlements, or a role address another of the admin, the Resolver and the guardian holds or is changing to |
| 7 | `BatchSize` | 0 items or more than `MAX_BATCH` (18) |
| 8 | `AlreadyExists` | the id is taken |
| 9 | `NotFound` | no such pool, award, contribution, entry or settlement |
| 10 | `EntriesPaused` | blocked by the pause |
| 11 | `Stopped` | blocked by the stop |
| 12 | `WrongState` | the pool, award, entry or settlement is not in the state the call needs, such as a decline with no settlement requested, or there is no stop to lift (for the guardian, no renewed one) or role change to cancel |
| 13 | `TooEarly` | a time not yet reached, such as an admin acceptance before `AdminPendingFrom` |
| 14 | `TooLate` | a time already passed |
| 15 | `InsufficientFunds` | over `unallocated`, `withdrawable` or `releasable` |
| 16 | `AllowanceExceeded` | over the manager allowance |
| 17 | `GoalNotMet` | an award in a goal pool below its goal |
| 18 | `RefusedPayee` | the recipient is on the refused list, or is the Resolver approving or settling its own payment |
| 19 | `TokenNotSupported` | the token is not registered |
| 20 | `FeeNotAllowed` | `fee_bps` is above `MAX_FEE_BPS`, or below the default without a live grant at that value |
| 21 | `StaleState` | `expected_released` differs |
| 22 | `TransferFailed` | a transfer the call needs failed: `fund` could not collect, or `withdraw`, `withdraw_contribution`, `claim`, `claim_residual` or `sweep_fees` could not pay |
| 23 | `SettlementNotAllowed` | the ground does not hold, an action is not allowed for it or follows a `Cancel`, or an `Award` action's id is not reserved or is taken |
| 24 | `SettlementPending` | the call is barred while a settlement is pending, as `withdraw`, a cosign `release` and `decline_settlement_request` are, or one is already pending |
| 25 | `UpgradeNotAllowed` | no proposal, one already pending, renounced, unpause after renounce, 1.8.0's Wasm (on a `testnet` build, also events 2.1.0's) once a pool was funded, or an apply while a guardian change is pending |
| 26 | `LimitExceeded` | an extension or stop cap, including a stop renewal with no guardian in force |

## 14. Questions and decisions

The sections above cite these by id. Decided ones are applied where noted; open ones don't change this version's behaviour.

- Q1, **answered; the settlement call lands from 14 Dec 2026.** Does the wallet provider's single contract call carry the `PoolTerms` struct, and `Vec<AwardItem>`, `Vec<RefundItem>` and `Vec<SettlementAction>` arguments, and M and W strings for a `MuxedAddress`? Does `fund` with its nested token transfer authorize under one approval? If `Vec` of structs fails, owner-signed batches become single-item calls. The unit tests check the authorization each call records (TEST-PLAN section 2) but sign nothing; the testnet runs sign. On 30 Nov 2026, on the testnet pool at 3.0.0, a smart wallet on the wallet provider's staging service, signing with its own admin key, created a pool from `PoolTerms` and `PoolWindows` in the transaction that deployed it (`0d684c84...`), funded it under one approval that covered the nested token transfer (`ea4bfabe...`), and awarded `Vec<AwardItem>` batches of one and two items paid at once to a G, an M (`33b0d10b...`), another of the provider's wallets and a W (`144f81a6...`). On 7 Dec 2026 the run was repeated on 3.4.0 with three such wallets (TEST-PLAN section 4). The owner's created a pool from `PoolTerms` (`a1ef43af...`), funded it under one approval (`37fb5a97...`), and awarded a `Vec<AwardItem>` paid at once to an M and to a W over a second wallet, which was paid through it (`a31562b1...`). A `Vec<RefundItem>` sent from that wallet refunded it as a backer (`d0d0c469...`). The third wallet, the Resolver of a second instance of the build, proposed a settlement (`81f47317...`); for its `execute_settlement`, the provider built the `Vec<SettlementAction>` and the other arguments exactly as ours, and refused the call as `TooEarly` until the notice ends. In both runs the provider encoded every argument, the M and W strings included, as our client does, and each payee was paid. Two things differ from 3.0.0. From 3.3.0 the owner must exist (section 6), so a wallet is deployed before it creates a pool, not by that call. And `refund` needs no signature, so the provider sends it without asking the wallet's user; the platform sends no such call through a wallet.
- Q2, **decided: `MAX_BATCH` is 18.** Applied in sections 3 and 10.1. Every batch then fits the event limit whatever its recipients, fee mode or asset code, so callers never count bytes. Instruction and footprint costs on the release Wasm can only lower it (TEST-PLAN section 7).
- Q3, **decided: funders.** At the long stop, money awarded but not released goes back to funders, as specified: anyone may expire any award from the long stop, and cancel returns it. Recipients have had a year to claim or request payment. Held payments are unaffected (invariant 12).
- Q4, **decided: yes, due amounts only.** Applied in sections 3, 5.2 and 8.3. The owner sets the due schedule when it awards, so a quiet owner can't block it later. Each award item carries `due: Vec<DueItem { amount, due_at }>`, whose amounts sum to the award amount (an empty list means the whole amount is due at once). `request_payment` may ask only for `due_now(a) - a.released - a.scheduled`, where `due_now(a)` sums the items with `due_at <= now`. `raise` and `reduce` adjust the schedule's last item. One open request per award still holds, and the owner can still dispute.
- Q5, **decided: copied into each pool.** Applied in sections 3, 5.2, 8.2 and 8.5, with the bounds in section 3. At create, the pool stores its own windows (settle grace, settlement notice, goal-extension cap, owner settle-extension cap, long stop, review period), each checked against contract-wide bounds the admin can't widen for a live pool. A later version can never change a live pool's rules. The constants table in section 3 becomes the defaults and bounds.
- Q6, **decided: the stop always covers one queued patch.** Applied in sections 5.1, 8.6 and 11. A stop lasts at most `STOP_MAX`. While an upgrade proposal is pending it may be renewed once per proposal, and never past that proposal's `executable_at` plus `STOP_RENEWAL_SLACK`. A re-proposal gives no new renewal, and applying the upgrade clears the stop. This replaces the fixed 10-day `STOP_INCIDENT_MAX`, so with a 14-day timelock the longest stop is about 15 days, and it can only last that long while a fix is queued. From 3.4.0 a renewal also needs a guardian in force (section 15, item 50).
- Q7, **decided: yes, a week or one timelock, whichever is longer.** Applied in sections 8.6 and 11. Once a stop has ended, by lapsing, by `lift_stop` or by `apply_upgrade`, a new incident can't start until `MIN_STOP_GAP` and the timelock in force have both passed, so exits stay open that long between any two incidents. Up to 3.4.0 the gap was the timelock alone, which was never under 7 days. A renewal is unaffected, and `pause_entries` stays available meanwhile since it never blocks an exit.
- Q8, **answered.** Does `Address::exists()` on an archived C instance force a paid restore, and who pays? Can the replay capture read archived entries? Yes: `exists()` reads the instance, so the call that pays such a C restores it, and the payout lands; the restore adds one entry read from disk and one written to that call, so whoever submits the call pays for it in its resource fee. An archived pool or award is restored the same way by the call that reads it (section 5.4, TEST-PLAN K1 to K3). The replay capture sets every TTL to the largest `u32`, so nothing in it is archived; the SDK 30 host restores an archived entry as the network does, so the unit tests cover archival instead.
- Q9, **answered: both forms, and the pool takes both.** Do wallet providers and the role signers emit `ADDRESS_V2` credentials for role addresses? The host, not the contract, checks a call's credentials, so the pool takes the legacy `ADDRESS` form and `ADDRESS_V2` (CAP-71) alike. The wallet provider's smart wallets signed every call of the 30 Nov 2026 run on 3.0.0 and of the 7 Dec 2026 run on 3.4.0 in the `ADDRESS_V2` form, one entry per call, the wallet Resolver's `propose_settlement` among them (Q1). A role signer signs as the transaction's source, which needs no address credential, or, when another account submits, signs the entry public RPC's simulation returns: on 7 Dec 2026, on 3.4.0, that was the legacy `ADDRESS` form, and the Resolver's `propose_settlement`, submitted by another account and signed that way, landed (`d12803be...`).
- Q10, **decided: no.** Money held for a payee that can never receive (a merged G, a lost C) stays held forever under invariant 12. May a settlement return it after a long wait? No: held money stays claimable by its recipient for good, and no settlement, cancel or long stop takes it back. A recipient's certainty that what it was paid stays its own is worth more than the small amounts that may sit unclaimed.
- Q11, **answered.** `contracts/replay` runs SDK 30 testutils at protocol 30. The SDK 30 host refuses a ledger below protocol 30, so it loads the 16 Oct capture (protocol 29) at 30; 1.8.0's SDK 28 Wasm runs there unchanged, drains the capture through its own entrypoints and installs pool v1 through its own upgrade path. "Apply, skip init, upgrade again" holds (TEST-PLAN R4), and so do R1 to R12 and U6. What the capture lacks is replaced by named stand-ins (TEST-PLAN section 5).
- Q12, **decided: no, not in 3.x.** Should the contract keep a per-token liability total, so it can check invariant 8 and a zero-liability sunset itself? That is one more write per money call. Invariant 8 is checked off chain instead: the platform reconciles the contract's balance in each token with what its pools owe, and checks that liabilities are zero before `renounce_upgrades` (section 8.7). A later major version with its own storage layout can take it up again.
- Q13, **decided: no contract change.** Mainnet USDC is revocable without clawback, so an issuer can deauthorize a C payee and its payment is held. How do explorers show C balances? A payment to a C the issuer deauthorized is held without a transfer and paid by `claim` once it is reauthorized (section 9, invariant 12), so the contract already covers the case. The platform tells an organizer before it pays a C in a revocable asset; how explorers show C balances is outside the contract.
- Q14, **decided: no.** Should an org be able to award itself on an unlocked grant pool? This version refuses it (refused-list rule 6), and keeps refusing: an award to oneself from an unlocked pool is a withdrawal, which `withdraw` already provides within the limit that keeps backers covered (invariant 24).
- Q15, **decided: yes.** Applied in sections 6 and 8.6. `add_token` and init read the SAC's `name()`, `CODE:ISSUER` for an issued asset and `native` for XLM, and refuse an issuer it doesn't give (`InvalidArgument`), so a mistyped issuer can't reach `Token(token)` and from there the refused-payee, owner and fee account checks of every pool in that token (section 15, item 40).
- Q16, **decided: keep their pattern.** Once OpenZeppelin's upgradeable and pausable modules have a release on SDK 30, should a later version adopt them? The contract keeps following their pattern (section 2) and adopts nothing until the modules have a release on the SDK it builds with; the question is asked again at each SDK upgrade.
- Q17, **decided: keep the grant.** A discount is a grant the fee authority signs first and the owner's `create_pool` consumes (section 15, item 4). The alternative is the fee authority signing `create_pool` itself, which leaves the owner's signature off the rules it agrees to. With the grant, the owner signs `create_pool` over its terms, the granted fee included, so its signature covers every rule it agrees to and the call keeps one authorizer (section 4, rule 1).
- Q18, **decided: the contract asks.** Applied in sections 6, 7, 8.4, 9 and 11. A refund, the owner residual and every fee ask the token's `authorized` about their receiver before the transfer, as payouts have since 3.1.0, and a receiver it refuses gets no transfer: the refund stays open for a retry, the residual is held for `claim_residual`, and the fee is owed with `fee_deferred`. So a `refund` batch in which every transfer is refused, the residual of a `cancel` the owner can't take, and a fee the fee account can't take on a payout that is itself held no longer under-declare write bytes, and callers need not correct simulation for them. A limit on the receiving balance, which `authorized` can't see, is the one refusal still tried (section 9).
- Q19, **decided: capped, and not during a stop.** Should the Resolver's extension of `settle_by` have a limit, and may the Resolver extend during a stop? It may set `settle_by` at most `RESOLVER_SETTLE_EXTENSION_MAX`, 365 days, past `settle_by_original`, and only outside a stop, so a pool's long stop stays within a known time of its original date and doesn't move while funders can't act. The owner's own extension is unchanged (section 8.2, section 15, item 36).
- Q20, **decided: at most three years.** Should `create_pool` limit how far ahead `settle_by` may be? It takes a `settle_by` at most `SETTLE_BY_MAX_AHEAD`, 1,095 days, ahead, so with Q19 a new pool's latest long stop is 2,190 days after its creation and no deadline of it saturates (section 8.2, section 15, item 37).
- Q21, **decided: 30 days.** Should a proposed settlement stay executable until it is executed or withdrawn? It executes only within `SETTLEMENT_EXECUTE_WINDOW`, 30 days after its notice ends, and from then anyone can expire it with `expire_settlement`, which moves no money. The window counts from the stored `executable_at`, so it holds for a settlement proposed under an earlier version too (section 8.5, section 15, item 38).
- Q22, **decided: yes.** Should a fee the fee account can't take have an event of its own? `fee_deferred { token, amount }` is emitted where the fee's transfer would have been, so `FeeOwed` changes only with an event: it rises by `fee_deferred` and falls by `fees_swept` (sections 7 and 10, section 15, item 39).
- Q23, **decided: a reserved first byte.** Should the award ids a settlement creates be kept apart from the ones `award` creates? Ids whose first byte is `0xFF` are for settlements: `award` refuses them, and a settlement proposed from 3.4.0 awards only under them and only under ids no award has. A new key records which settlements follow the rule, so one proposed earlier executes as it was proposed (sections 3, 8.3 and 8.5, section 15, item 43).
- Q24, **decided: delays, and a guardian.** Should a change of admin or Resolver take effect at once, and should only the admin be able to undo a change it started? An admin rotation is accepted from one timelock in force after its proposal, and a Resolver change takes effect `RESOLVER_CHANGE_DELAY`, 48 hours, after `set_resolver`. A guardian, a third address the admin sets with a timelock's wait and replaces with a week's or more, can cancel a pending upgrade, admin rotation or Resolver change and lift a renewed stop, and nothing else; a stop renews only while a guardian is in force (sections 4, 8.6 and 8.10, section 15, items 45 to 52 and 54).
- Q25, **decided: the contract refuses it.** Should the rule that there is no rollback to 1.8.0 after the first fund rest on the contract rather than on the admin? The first `fund` sets `Funded`, and from then `propose_upgrade` and `apply_upgrade` refuse 1.8.0's Wasm hash (section 12.5, section 15, item 44).
- Q26, **decided: in the meta.** Should a testnet build say so in its Wasm? A `testnet` build carries `network` = `testnet` and a second `bldopt`, `--features=testnet`, so a SEP-58 verifier rebuilds it with the feature; the mainnet build's meta, and its hash, are unchanged (section 2, section 15, item 41).

## 15. Design decisions

Where the design had more than one reasonable answer, the choice it makes and why. Each is open to review.

1. Pools are keyed by `pid = sha256(xdr(owner) || pool_id)` rather than by the pair, so every other key and call can carry one 32-byte pool reference.
2. Release entries are keyed by `(pid, award, release)`. Keyed by `(pid, release)`, a recipient's `request_payment` could take an id the owner meant to use.
3. `release` takes a `release` id, because the cosign path writes an entry that `approve_release` names.
4. A fee discount is a `grant_fee` the owner's `create_pool` consumes, so create keeps one authorizer, the owner. A fee above the default needs no grant: the owner's own signature on `create_pool` agrees to it, and it goes to the fee account, so no one gains by asking it of an owner.
5. The `Overdue` ground starts the pool's `settle_grace` (14 days by default, never less) after `settle_by`, matching the published rule, and counts awarded but unreleased money, so a crowdfunding pool whose builder stopped delivering can be settled.
6. `request_settlement` records the owner's ask to call a locked pool off, so that ground is on chain.
7. While a settlement is pending, awards must be paid at once, and `raise`, `schedule` and a cosign pool's `release` are refused. A cosign release would open an entry awaiting the Resolver's approval rather than pay, and its amount, which the settlement's published actions can't name, would leave `Reduce` nothing to take and hold `Cancel` back; the release waits for the settlement to be executed, withdrawn or expired, with the error `withdraw` uses (item 35). `schedule` can't set `not_before` past `settle_by`. Without these, the notice period could be used to block the settlement.
8. From the long stop, any award can expire and Disputed or `AwaitingApproval` entries can be voided by anyone, so the long stop always works, even with no Resolver (invariant 16).
9. A failed owner residual is held in `residual_held` and paid by `claim_residual`, so an owner can't block backers' refunds by refusing the residual.
10. A failed fee transfer accrues in `FeeOwed` and is swept later, so the fee account can't block funding or payouts.
11. `approve_request` lets the owner pay a request early, or pay one it disputed.
12. The manager acts only on awards a manager created (`by_manager`). `by_manager` is a flag, not an address, so after `set_manager` the new manager takes over its predecessors' awards.
13. A cosign pool refuses `pay_now`, `schedule` and `review_secs`, any of which would skip the Resolver's approval. A goal pool can't be locked, so invariant 9 holds as written.
14. A pending upgrade proposal is never overwritten; it is cancelled first. A stop renews at most once per incident and once per proposal (Q6).
15. The fee authority is on the refused-payee list with the other role addresses.
16. From the long stop, `fund`, `award`, `raise`, `schedule`, `request_payment` and `extend_settle_by`, by the owner and by the Resolver, are refused. An extension then would move the long stop out of reach again after anyone could already wind the pool down, so the wind-down invariant 16 gives would depend on the owner and the Resolver not acting.
17. A constructor exists for fresh deploys and shares init with `init_from_events_v1` (section 12.3).
18. A pool copies its token's issuer at create, so `remove_token` or a later registration can't change a live pool's refused-payee check.
19. The timelock is capped at `MAX_TIMELOCK`, so a mistyped value can't make upgrades impossible.
20. Window bounds (section 3): the protective side equals the default; the other side is 90 days of grace, 30 days of notice and two years of long stop.
21. A due schedule holds at most `MAX_DUE_ITEMS` items with strictly rising dates; `pay_now` and settlement awards have none; amount changes adjust it at its end.
22. `pause_entries`, `unpause` and `lift_stop` fail `WrongState` when they would change nothing.
23. `create_pool` takes its terms as one `PoolTerms` struct rather than 11 arguments beside the owner and id. The earlier 13-argument form already passed a struct (`PoolWindows`), so wallets must pass struct arguments either way (Q1); with one struct, the owner signs and `pool_created` repeats the same value, so the platform's check that the event matches its intent is one comparison.
24. Refusals are named in section 8: a state the call needs is `WrongState`, a cap `LimitExceeded`, a bad date `InvalidArgument`, and the owner calling a funder's exit `Unauthorized`.
25. A refund share that rounds to 0 closes the contribution and emits `refunded` with `paid = 0`, so the indexer sees every backer settled.
26. In `release` and `raise`, the manager's own-award check comes straight after the award is found, as in `schedule`, so a manager acting on the owner's award fails `Unauthorized` whatever its other arguments.
27. `payment_deferred` carries the amount that payout held, matching `held = released - fee - paid` in its payout event; the award's running total is `get_award`'s `held`.
28. A settlement `Award` skips the manager rule of the refused list (section 6). Without that, an owner could make the Resolver's chosen payee its manager during the notice and fail the execution, as often as the Resolver proposed again.
29. Invariant 14 holds at award time and at the Resolver's own payout calls. `set_resolver` can't check the new address against existing awards, since the contract never enumerates, so the Resolver is refused when an award is created or raised and when a settlement awards, and so is the address a pending Resolver change names, from `set_resolver` rather than from its `effective_at`, so no award to it is made while it waits to take office. An award made before its recipient became the Resolver, or before `set_resolver` named it, keeps paying: refusing the payout would take money the recipient was already owed. Such a Resolver can't approve its own cosigned release or pay its own disputed request (`RefusedPayee`); the release waits for the next Resolver or the long stop, and the request for the owner's `approve_request`, the next Resolver or the long stop. The admin still checks off chain that a new Resolver holds no award, as it does for the fee account (section 6).
30. A request may be made while a settlement is pending, and an open request holds a settlement `Cancel` back until it ends. Refusing requests during the notice would let a settlement reduce money that was due without the recipient having asked for it.
31. `withdraw_settlement` works on a Cancelled pool, where a cancel left the settlement Proposed, and clears `pending_settlement` only when it names that settlement.
32. The payout procedure asks the token's `authorized` before each transfer and holds a payee it refuses without trying one (section 9). `try_transfer` stays as the fallback for what `authorized` can't see. `claim` doesn't ask: its refusal fails the call anyway.
33. The Resolver declines an owner's request with its own call rather than an empty settlement that blocks the pool for the notice. It is refused while any settlement is pending (`SettlementPending`), rather than clearing both: clearing both would have to withdraw a settlement on another ground too, or leave one on `OwnerRequest` whose ground is gone. The refusal reuses the existing check and error, and the Resolver withdraws first.
34. `withdraw` takes up to `withdrawable`, which leaves backers covered, instead of refusing every pool a backer paid into (3.1.0). Goal pools follow the same rule rather than staying refused. The limit is the owner's own money nobody was awarded, which backers never had a claim on: the goal counts `backer_funded` only, so a withdrawal can't change `goal_met`; nothing is awarded before the goal is met, so until then the limit is what the owner put in; and `withdraw_contribution` lowers `backer_funded` and `unallocated` by the same amount, so it can't leave another backer short. Refusing goal pools would keep an owner's own contribution stuck until a cancel, and a goal pool can't be locked (item 13). A withdrawal over the limit fails `InsufficientFunds`, as one over `unallocated` did; `WrongState` is left for a locked pool.
35. `withdraw` is refused while a settlement is pending (`SettlementPending`, the check `raise` and `schedule` use), rather than letting a settlement's `Award` cap itself at `unallocated - backer_funded`. The owner's money is what the Resolver proposed to pay from; capping the award instead would change what a proposed settlement pays after its hash was published, and an owner with no backers could still empty the pool under it. Paying awards at once stays open during the notice, as before. A locked pool still fails `WrongState` first, since only a locked pool can carry a requested settlement.
36. The Resolver's `extend_settle_by` is capped at `RESOLVER_SETTLE_EXTENSION_MAX`, 365 days past `settle_by_original`, and refused during a stop. Without a cap one Resolver call could set `settle_by` to the largest `u64`, which puts the long stop out of reach and takes away the wind-down invariant 16 gives funders when no role acts. With it, the long stop of a pool is at most 365 days plus its `long_stop` window (730 days at most) after `settle_by_original`. A stop blocks the exits, so an extension during one would move the long stop while funders can't act; the Resolver waits until the stop ends. The owner's path is unchanged and stays open during a pause and a stop, so an owner can still end an overdue ground during a notice (TEST-PLAN S10). The cap only refuses new extensions: a `settle_by` the Resolver set under an earlier version stays.
37. `create_pool` refuses a `settle_by` more than `SETTLE_BY_MAX_AHEAD`, 3 years, ahead (`InvalidArgument`). Every deadline of a pool counts from `settle_by`, so without a bound an owner could create a pool whose long stop saturates at the largest `u64` and never comes. With item 36, a new pool's latest long stop is 2,190 days after its creation, and no sum of its times saturates. A later version can change the bound for new pools only, as with the window bounds (Q5).
38. A settlement executes only within `SETTLEMENT_EXECUTE_WINDOW`, 30 days after its notice ends, and from then anyone can mark it Withdrawn with `expire_settlement`. A Proposed settlement holds its pool's `SettlementPending` refusals (`raise`, `schedule`, an `award` not paid at once, `withdraw`, a decline, a second proposal), so without the window the Resolver could leave a proposal in place, by choice or by losing its key, and block those calls until the long stop, then execute months later against a pool the owner had since changed. The window is computed from the stored `executable_at`, so `Settlement` keeps its shape, and a settlement proposed under an earlier version has the same window: one whose window has passed when this version is applied can't execute, and anyone may expire it at once. A pause or a stop doesn't lengthen the window; a settlement it outlasts is proposed again, with a new notice. `expire_settlement` needs no signature and moves no money, so like `withdraw_settlement` it runs during a pause and a stop and on a Cancelled pool, where a cancel left its settlement Proposed.
39. A fee added to `FeeOwed` emits `fee_deferred { token, amount }`. Before, a deferral showed only as a fee in `funded` or a payout event with no matching transfer, so an indexer had to infer it, and `FeeOwed` changed with no event of its own. Now `FeeOwed(token)` is the sum of `fee_deferred` amounts since the last `fees_swept`. The topic is the token, as in `fees_swept`, because `FeeOwed` is kept per token, not per pool; the pool and step are those of the `funded` or payout event that follows it in the same call.
40. Registration checks the issuer the admin passes against the SAC's `name()`, rather than trusting it (Q15). The registered issuer decides three checks: no pool owner may be it, the fee account may not be it at registration, and every pool in the token copies it at create and refuses it as a payee, since a SAC transfer to the issuer burns the money while `try_transfer` still returns Ok (section 6, rule 3). A wrong issuer would leave the real one open to an award whose payout is burned, and a live pool keeps its copy for good (item 18). The host builds a SAC's name from its asset, so the name is the authority on the issuer. It is read only after `executable()` shows a SAC, so the only code a registration runs is the host's token code (invariant 21). The address check for the native SAC stays as it was.
41. A `testnet` build carries `contractmeta` `network` = `testnet`, and a second `bldopt` entry names the feature, `--features=testnet`: SEP-58 reads each `bldopt` entry as one flag, so the flags can't share an entry. Before, both builds had the same meta, `bldopt` `--locked` included, so a SEP-58 verifier rebuilding a testnet Wasm got the mainnet one and a mismatch, and a testnet Wasm, whose timelocks are 0, could pass for a release unless someone compared its hash. The mainnet build gets no `network` key and keeps its one `bldopt`: its meta, and its hash, stay as they were, so the absence of the key is what marks it. The testnet entries are set by `cfg` on the feature, so the mainnet build can't carry them.
42. Refunds, the owner residual and fees ask the token's `authorized` about their receiver before the transfer, as payouts do (item 32, Q18). Before, a refused one was tried, and the token debited the pool before the host rolled it back, so the pool's balance entry sat in the footprint as written; with nothing else in the transaction writing it, a transaction built from simulation failed on chain. One helper makes every transfer that must not fail its call, so a new path can't leave the question out. Asking costs one call to the token per transfer and emits nothing, and XLM, which has no authorization flags, always says yes. The calls that fail with their transfer still don't ask (item 32).
43. Award ids whose first byte is `0xFF` are reserved for settlements. A settlement's actions, with their award ids, are published with their hash at proposal, and execution skips an `Award` whose id exists, so the owner's payouts during the notice can't fail it (section 8.5). Before, an owner could also create an award under an id the settlement named, and that `Award` was skipped, so the payee the Resolver chose got nothing from it. Now `award` refuses those ids (`InvalidArgument`), and a settlement proposed from 3.4.0 must award under them and is refused one that is taken (`SettlementNotAllowed`), which leaves the skip to a repeated id within one settlement. The proposal records that it follows the rule in a new key, `SettlementAwardIds`, so `Settlement` keeps its shape and a settlement proposed before 3.4.0 executes with its ordinary ids as proposed. One byte leaves each side at least 248 bits of id; the platform sets it on a settlement's award ids and regenerates an ordinary id that starts with it.
44. The first `fund` sets an instance flag, `Funded`, and from then the upgrade calls refuse 1.8.0's Wasm hash. Before, the rule that there is no rollback after the first fund rested on the admin (section 12.5), and the replay showed that pool v1 applied the rollback and left the money where 1.8.0 can't see it. The flag is one new key, written once, rather than a count of pools, since the contract keeps no counters (section 1); later funds read it and write nothing. The hash is a compiled constant, checked against the replay's 1.8.0 fixture, not configuration an admin could change. The mainnet build refuses only 1.8.0's hash, the one Wasm this address ran before pool v1. The `testnet` build also refuses events 2.1.0's, which the testnet events contract runs before pool v1 (section 12.7); that constant is compiled only into it, so the mainnet Wasm is the same without it.

45. A guardian, a third role beside the admin and the Resolver, has four calls: cancel the pending upgrade, lift a renewed stop, cancel a pending admin rotation and cancel a pending Resolver change. Each only undoes or ends something the admin started, so the guardian moves no money and changes no configuration, and a wrong call by it only delays: the admin proposes again, or stops again after the gap (Q7). With it, every change that waits (an upgrade, an admin rotation, a Resolver change) and every renewal of a stop can be undone by an address other than the admin. The guardian is not on the refused-payee list (section 6): it has no power over a pool, so paying it gives it nothing a payee doesn't have.
46. A guardian change waits at least one timelock in force, as an upgrade does (item 54 says when it waits longer), and `apply_upgrade` is refused while one is pending. Otherwise the guardian could change and an upgrade land within one timelock, and no single guardian would have watched that upgrade's whole notice. Only the admin cancels a pending guardian change; a guardian that could cancel its own replacement could keep the role whatever the admin decides. A guardian is replaced, never removed, so once one is in force there always is one. Naming the guardian in force is refused (`InvalidArgument`): it would change nothing and only hold upgrades back while it waits, and `cancel_guardian` already drops a change the admin no longer wants.
47. Admin rotation waits one timelock in force. `propose_admin` writes the earliest acceptance time in a new key, `AdminPendingFrom`, and the 7-day acceptance window starts there, so `AdminProposal` and `admin_proposed` keep their shape and `expires_at` still ends the window; a reader finds the earliest acceptance as `expires_at - ADMIN_PENDING_WINDOW`. A rotation proposed before 3.4.0 has no `AdminPendingFrom` and is accepted as it was proposed, until its `expires_at`; proposing it again puts it under the wait. The guardian can cancel a pending rotation.
48. A Resolver change waits `RESOLVER_CHANGE_DELAY`, 48 hours, not a timelock: the Resolver approves cosigned releases and settles pools, and a wait of a week or more would hold that work back whenever its address has to change. `set_resolver` keeps its signature and its event, `resolver_set { resolver }`, which now means that Resolver from the ledger's time plus the delay; `resolver_pending()` gives the time. Naming the Resolver in force drops a pending change, so the admin undoes its own change with the call it already has, and the guardian can cancel one too. The `testnet` build sets the delay to 0, as it does the timelocks.
49. A Resolver or guardian change takes effect at its `effective_at` with no call: reads take the pending entry from then, and the next change to that role moves it into `Resolver` or `Guardian` before writing its own. `apply_upgrade` moves it too, so when the code changes the stored keys name the roles in force, for the next version and for anything that reads storage. A call at `effective_at` would need someone to send it and could come late; comparing the time costs nothing. Every check and read of the Resolver, `config()` included, goes through one function, and so does every check of the guardian, so no path reads the stored entry alone.
50. A stop renews only while a guardian is in force. A renewal is how a stop outlasts `STOP_MAX`, up to the upgrade it waits for, so it is the longest the exits can be held; with a guardian in force, an address other than the admin can lift it and cancel that upgrade. Without a guardian a stop still opens and lasts up to `STOP_MAX`. The refusal is `LimitExceeded`, the error of every other renewal limit, so no error is added. The guardian lifts only a renewed stop, and the admin's first stop of an incident runs its course: a lift ends the incident and a new one waits the gap of Q7, so a lift of the first stop would leave the exits open for at least that long, whatever the incident needs. What the guardian bounds is the renewal, the one way a stop lasts past `STOP_MAX`, and its `guardian_cancel_upgrade` covers the pending upgrade at any time, during a stop or not. A lift of a stop not renewed fails `WrongState`, as a lift with no stop does.
51. The admin, the Resolver and the guardian are three addresses, and each change checks its address against the other two roles, in force and pending. With delays, checking only the roles in force would let two changes in waiting, or a change in waiting and an acceptance, land on one address; checking the pending ones too keeps them apart with no check needed at `effective_at`. So `propose_admin` also refuses a pending Resolver, and `set_resolver` a pending admin, besides the guardian. `accept_admin` checks again, which covers a rotation proposed before 3.4.0.
52. Each guardian call has its own event (`guardian_upgrade_cancelled`, `guardian_stop_lifted`, `guardian_admin_cancelled`, `guardian_resolver_cancelled`) rather than the admin's event with a new field, so no existing event changes shape and an indexer tells the two apart by topic. The guardian's calls need init, since a guardian exists only after it, and run during a pause and a stop, like the admin's configuration calls. The new keys are instance keys like the other roles', and no stored or returned type changes, so `config()` keeps its type and the pending changes and the guardian have reads of their own.
53. The shortest timelock is 2 days, down from 7 in 3.4.0. A fix for a bug in an exit path waits the timelock while a stop holds the exits, and a stop without a renewal lasts at most `STOP_MAX`, 72 hours. At 7 days the fix outlasted that stop: with no guardian to allow a renewal the exits opened again about four days before it could land, and with one everyone's money was held for up to eight days. At 2 days the first stop covers the whole wait. The same is true of a hostile upgrade: an admin whose key is stolen can stop the exits and have its code land before they open, so at 2 days the timelock is notice and not an exit window, even for unlocked pools, whenever the admin stops the contract. What stands against that is the guardian, which can cancel the upgrade at any time during the stop, and which can't be replaced while a stop holds the exits (item 54). So the guardian must be in force before the contract holds money (section 4, rule 8) and able to act within 2 days. The admin can raise the timelock at any time, up to 30 days. The gap between two stops had been the timelock, and is now never under `MIN_STOP_GAP`, 7 days, so a shorter timelock doesn't let stops follow each other sooner.
54. Replacing a guardian in force waits at least `MIN_GUARDIAN_CHANGE_DELAY`, 7 days. With a timelock's wait alone, a timelock under `STOP_MAX` would let someone with the admin's keys stop the exits, name a guardian of their own, have it in force before that stop ended, and then propose their code, renew the stop and apply, with the exits closed from the first call to the last. At 7 days a stop called with the proposal ends four days before the new guardian is in force, and the next one waits `MIN_STOP_GAP`. A stop called late enough to be renewed by the new guardian can't start until four days after the proposal. So a replacement always leaves the exits open for `MIN_GUARDIAN_CHANGE_DELAY - STOP_MAX`, four days, after `guardian_proposed` announces it, and the guardian it replaces can cancel any upgrade until it is in force. The first guardian waits only the timelock: it replaces nobody, and it is in force before the contract holds money (section 4, rule 8). The cost is that a lost or hostile guardian also takes 7 days to replace, and no upgrade applies in that time, so a routine replacement shouldn't start while a fix is waiting.

## 16. Appendix: 1.8.0 key names and event topics

The disjointness test holds these lists, taken from tag `events-v1.8.0` (`contracts/events/src/types.rs` and `events.rs`); 2.1.0 adds none.

Storage key names (41): `Admin`, `PendingAdmin`, `FeeAccount`, `FeeBps`, `Paused`, `DeploymentSeq`, `ProfileContract`, `SupportedToken`, `NextEventId`, `Event`, `EventManager`, `EventWinnerCount`, `EventWinnerAt`, `ContributorAmount`, `ContributorCount`, `ContributorAt`, `ContributorSlot`, `MilestoneClaimed`, `CrowdfundingMilestonesClaimed`, `CancellationState`, `Version`, `PendingUpgrade`, `MigratedToVersion`, `OpSeen`, `SupportedTokenCount`, `SupportedTokenAt`, `SupportedTokenSlot`, `NonOwnerContributionTotal`, `EventPrizeAward`, `EventUnclaimedPrizes`, `EventPrizeClaimExpiry`, `PendingManager`, `EventOwedTotal`, `MigrationCursor`, `GrantRoster`, `GrantProgress`, `UnclaimedRefund`, `PausedAt`, `PausedSeconds`, `ReleaseValidator`, `PendingReleaseValidator`.

Pool v1 shares `Admin` and checks the presence of `Version`; it uses no other name on this list.

Event topics (34): `event_created`, `event_cancelled`, `manager_proposed`, `manager_changed`, `pending_manager_cancelled`, `funds_added`, `contributor_refunded`, `winner_awarded`, `cancellation_started`, `milestone_fee_charged`, `milestone_forfeited`, `refund_deferred`, `owner_residual_refunded`, `winners_selected`, `winner_paid`, `milestone_claimed`, `token_registered`, `token_deregistered`, `admin_updated`, `pending_admin_set`, `fee_account_updated`, `release_validator_proposed`, `validator_proposal_cancelled`, `release_validator_updated`, `management_reclaimed`, `fee_bps_updated`, `profile_contract_updated`, `paused`, `unpaused`, `upgraded`, `pending_upgrade_proposed`, `pending_upgrade_cancelled`, `upgrade_applied`, `migrated`.

Pool v1 uses none of these.
