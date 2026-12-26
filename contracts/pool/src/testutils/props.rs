// SPDX-License-Identifier: MIT
use core::cell::RefCell;
use core::cmp::max;
use core::fmt::Debug;
use std::string::String;
use std::vec;
use std::vec::Vec;

use proptest::prelude::*;
use proptest::sample::Index;
use proptest::test_runner::{Config, TestRunner};
use soroban_sdk::testutils::Events as _;
use soroban_sdk::token::TokenClient;
use soroban_sdk::xdr::{ContractEvent, ContractEventBody, ScAddress, ScVal};
use soroban_sdk::{
    Address, BytesN, Env, InvokeError, MuxedAddress, TryFromVal, Val, Vec as HostVec,
};

use super::events_v1_8_0;
use super::fixtures::{missing_account, muxed, plain, trustline, Fixture, DEFAULT_FEE_BPS};
use crate::awards;
use crate::errors::PoolError;
use crate::governance;
use crate::limits::{
    ADMIN_PENDING_WINDOW, BPS_DENOMINATOR, DAY, HOUR, MAX_BATCH, MAX_REVIEW, MAX_TIMELOCK,
    MIN_GUARDIAN_CHANGE_DELAY, MIN_STOP_GAP, MIN_TIMELOCK, RESOLVER_CHANGE_DELAY,
    RESOLVER_SETTLE_EXTENSION_MAX, SETTLEMENT_EXECUTE_WINDOW, STOP_MAX, STOP_RENEWAL_SLACK,
};
use crate::releases;
use crate::storage;
use crate::types::{
    AdminProposal, Award, AwardItem, Contribution, DueItem, EntryKind, EntryState, FeeMode, Ground,
    GuardianPending, Pool, PoolStatus, PoolTerms, RefundItem, ReleaseEntry, ResolverPending,
    SettlementAction, StopIncident, TimelockChange, UpgradeProposal,
};
use crate::upgrade;

const STEPS: usize = 64;
const FUNDS: i128 = 1_000_000;
const NOTICE: u64 = 7 * DAY;

type Outcome = Result<(), PoolError>;
type Target = (bool, Index);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Grant,
    Prize,
    Crowdfund,
    Discounted,
}

#[derive(Clone, Debug)]
enum Jump {
    By(u64),
    Pool(Index, u8, u64),
    Entry(Target),
    Notice(Index),
    // To a second before, at or after when a role change, a lowering of the
    // timelock or the pending upgrade can take effect, or a new stop open.
    Role(Index, u64),
}

#[derive(Clone, Debug)]
enum Portion {
    All,
    Half,
    One,
    Exactly(i128),
}

impl Portion {
    fn of(&self, available: i128) -> i128 {
        match self {
            Portion::All => available,
            Portion::Half => available / 2,
            Portion::One => 1,
            Portion::Exactly(amount) => *amount,
        }
    }
}

#[derive(Clone, Debug)]
enum Op {
    Create(Kind),
    Fund {
        pool: Index,
        funder: Index,
        amount: i128,
        reuse: bool,
    },
    Award {
        pool: Index,
        payee: (bool, Index),
        amount: Portion,
        by_manager: bool,
        pay_now: bool,
        due: bool,
        expires: bool,
        reuse: bool,
    },
    Raise {
        award: Target,
        amount: Portion,
        by_manager: bool,
    },
    Reduce {
        award: Target,
        amount: Portion,
    },
    Release {
        award: Target,
        amount: Portion,
        by_manager: bool,
        stale: bool,
    },
    Schedule {
        award: Target,
        amount: Portion,
        delay: u64,
        reuse: bool,
    },
    Execute(Target),
    ApproveRelease(Target),
    Request {
        award: Target,
        amount: Portion,
    },
    Dispute(Target),
    ApproveRequest(Target),
    CancelScheduled(Target),
    Expire(Target),
    Claim(Target),
    Cancel(Index),
    Refund(Target),
    ClaimResidual(Index),
    Withdraw {
        pool: Index,
        amount: Portion,
        past: bool,
    },
    WithdrawContribution(Target),
    ExtendGoalBy {
        pool: Index,
        days: u64,
    },
    ExtendSettleBy {
        pool: Index,
        days: u64,
        by_resolver: bool,
    },
    SetManager {
        pool: Index,
        remove: bool,
        allowance: i128,
    },
    RequestSettlement(Index),
    DeclineSettlementRequest(Index),
    ProposeSettlement {
        pool: Index,
        ground: (bool, u8, Index),
        actions: Vec<(u8, Index, i128)>,
    },
    ExecuteSettlement(Index),
    WithdrawSettlement(Index),
    ExpireSettlement(Index),
    SetResolver(Option<Target>),
    ProposeGuardian(Index),
    CancelGuardian,
    Guardian(GuardianAct, bool),
    ProposeAdmin(Index),
    AcceptAdmin(bool),
    ProposeUpgrade,
    CancelUpgrade,
    SetTimelock(u64),
    Break(Index),
    Fix(Target),
    SweepFees,
    Pause,
    Unpause,
    Stop(u64),
    Renew(u64),
    LiftStop,
    Advance(Jump),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum GuardianAct {
    CancelUpgrade,
    LiftStop,
    CancelAdmin,
    CancelResolver,
}

impl Op {
    fn open_during_pause(&self) -> bool {
        !matches!(
            self,
            Op::Create(_)
                | Op::Fund { .. }
                | Op::Award { .. }
                | Op::Raise { .. }
                | Op::Schedule { .. }
                | Op::ProposeSettlement { .. }
                | Op::ExecuteSettlement(_)
        )
    }
}

fn amount() -> impl Strategy<Value = i128> {
    prop_oneof![
        12 => 1i128..=3_000,
        1 => Just(1i128),
        1 => Just(0i128),
        1 => Just(-1i128),
        1 => Just(i128::MAX),
        1 => Just(i128::MIN),
    ]
}

fn kind() -> impl Strategy<Value = Kind> {
    prop_oneof![
        Just(Kind::Grant),
        Just(Kind::Prize),
        Just(Kind::Crowdfund),
        Just(Kind::Discounted),
    ]
}

fn portion() -> impl Strategy<Value = Portion> {
    prop_oneof![
        2 => Just(Portion::All),
        2 => Just(Portion::Half),
        1 => Just(Portion::One),
        3 => amount().prop_map(Portion::Exactly),
    ]
}

// Mostly an entity the call can act on, sometimes any.
fn target() -> impl Strategy<Value = Target> {
    (prop::bool::weighted(0.8), any::<Index>())
}

fn jump() -> impl Strategy<Value = Jump> {
    prop_oneof![
        6 => prop::sample::select(vec![1, HOUR, DAY, 7 * DAY, 15 * DAY, 40 * DAY]).prop_map(Jump::By),
        3 => (any::<Index>(), prop::sample::select(vec![0, 0, 1, 1, 2]), 0u64..3)
            .prop_map(|(pool, at, offset)| Jump::Pool(pool, at, offset)),
        2 => target().prop_map(Jump::Entry),
        2 => any::<Index>().prop_map(Jump::Notice),
        4 => (any::<Index>(), 0u64..3).prop_map(|(role, offset)| Jump::Role(role, offset)),
    ]
}

fn op() -> impl Strategy<Value = Op> {
    let index = any::<Index>;
    let rare = || prop::bool::weighted(0.1);
    let payee = || (prop::bool::weighted(0.2), any::<Index>());
    prop_oneof![
        2 => kind().prop_map(Op::Create),
        12 => (index(), index(), amount(), rare())
            .prop_map(|(pool, funder, amount, reuse)| Op::Fund { pool, funder, amount, reuse }),
        16 => (index(), payee(), portion(), prop::bool::weighted(0.25), any::<bool>(), any::<bool>(), rare(), rare())
            .prop_map(|(pool, payee, amount, by_manager, pay_now, due, expires, reuse)| Op::Award {
                pool, payee, amount, by_manager, pay_now, due, expires, reuse,
            }),
        2 => (target(), portion(), prop::bool::weighted(0.25))
            .prop_map(|(award, amount, by_manager)| Op::Raise { award, amount, by_manager }),
        2 => (target(), portion()).prop_map(|(award, amount)| Op::Reduce { award, amount }),
        6 => (target(), portion(), prop::bool::weighted(0.25), rare())
            .prop_map(|(award, amount, by_manager, stale)| Op::Release { award, amount, by_manager, stale }),
        3 => (target(), portion(), prop::sample::select(vec![1, DAY, 10 * DAY, 200 * DAY]), rare())
            .prop_map(|(award, amount, delay, reuse)| Op::Schedule { award, amount, delay, reuse }),
        5 => target().prop_map(Op::Execute),
        3 => target().prop_map(Op::ApproveRelease),
        5 => (target(), portion()).prop_map(|(award, amount)| Op::Request { award, amount }),
        2 => target().prop_map(Op::Dispute),
        2 => target().prop_map(Op::ApproveRequest),
        1 => target().prop_map(Op::CancelScheduled),
        2 => target().prop_map(Op::Expire),
        2 => target().prop_map(Op::Claim),
        1 => index().prop_map(Op::Cancel),
        2 => target().prop_map(Op::Refund),
        1 => index().prop_map(Op::ClaimResidual),
        2 => (index(), portion(), prop::bool::weighted(0.25))
            .prop_map(|(pool, amount, past)| Op::Withdraw { pool, amount, past }),
        2 => target().prop_map(Op::WithdrawContribution),
        2 => (index(), 0u64..40).prop_map(|(pool, days)| Op::ExtendGoalBy { pool, days }),
        1 => (index(), 0u64..120, any::<bool>())
            .prop_map(|(pool, days, by_resolver)| Op::ExtendSettleBy { pool, days, by_resolver }),
        1 => (index(), rare(), amount())
            .prop_map(|(pool, remove, allowance)| Op::SetManager { pool, remove, allowance }),
        2 => index().prop_map(Op::RequestSettlement),
        1 => index().prop_map(Op::DeclineSettlementRequest),
        4 => (index(), (prop::bool::weighted(0.8), 0u8..3, index()), prop::collection::vec((0u8..5, index(), amount()), 1..=3))
            .prop_map(|(pool, ground, actions)| Op::ProposeSettlement { pool, ground, actions }),
        4 => index().prop_map(Op::ExecuteSettlement),
        1 => index().prop_map(Op::WithdrawSettlement),
        1 => index().prop_map(Op::ExpireSettlement),
        2 => prop::option::of(target()).prop_map(Op::SetResolver),
        1 => index().prop_map(Op::ProposeGuardian),
        1 => Just(Op::CancelGuardian),
        4 => (prop::sample::select(vec![
                GuardianAct::CancelUpgrade,
                GuardianAct::LiftStop,
                GuardianAct::CancelAdmin,
                GuardianAct::CancelResolver,
            ]), rare())
            .prop_map(|(act, stranger)| Op::Guardian(act, stranger)),
        1 => index().prop_map(Op::ProposeAdmin),
        3 => rare().prop_map(Op::AcceptAdmin),
        2 => Just(Op::ProposeUpgrade),
        1 => Just(Op::CancelUpgrade),
        2 => prop::sample::select(vec![MIN_TIMELOCK, 10 * DAY, 14 * DAY, MAX_TIMELOCK, MAX_TIMELOCK + 1])
            .prop_map(Op::SetTimelock),
        1 => index().prop_map(Op::Break),
        4 => target().prop_map(Op::Fix),
        1 => Just(Op::SweepFees),
        1 => Just(Op::Pause),
        10 => Just(Op::Unpause),
        3 => (1u64..=72).prop_map(Op::Stop),
        2 => (0u64..3).prop_map(Op::Renew),
        10 => Just(Op::LiftStop),
        6 => jump().prop_map(Op::Advance),
    ]
}

#[derive(Clone, Copy, PartialEq)]
enum Repair {
    None,
    Trustline,
    Authorization,
}

struct Payee {
    to: MuxedAddress,
    refused: bool,
    repair: Repair,
}

struct Case {
    pid: BytesN<32>,
    owner: Address,
    manager: Option<Address>,
}

struct Proposal {
    pool: usize,
    id: BytesN<32>,
    actions: HostVec<SettlementAction>,
    proposed_at: u64,
}

enum Track {
    Pool(Case),
    Award(usize, BytesN<32>),
    Entry(usize, usize, BytesN<32>),
    Contribution(usize, Address, BytesN<32>),
    Proposal(Proposal),
    SettledAwards(usize, Vec<BytesN<32>>),
}

// Calls on the roles, each checked against its delay (invariant 17) and the
// guardian's against invariant 26.
#[derive(Clone, PartialEq)]
enum Gov {
    SetResolver(Address),
    ProposeGuardian(Address),
    ProposeAdmin(Address),
    AcceptAdmin,
    Guardian(GuardianAct),
    SetTimelock(u64),
}

#[derive(Clone, PartialEq)]
enum Act {
    Admin,
    Govern(Gov),
    Fund(usize),
    Allocate(usize, MuxedAddress, i128),
    Claim,
    Execute,
    ApproveRelease(usize),
    Release(usize),
    Settle(usize),
    Decline(usize),
    Expire(usize),
    Other,
}

#[derive(Clone, PartialEq)]
struct Snapshot {
    now: u64,
    pools: Vec<Pool>,
    awards: Vec<Award>,
    entries: Vec<ReleaseEntry>,
    contributions: Vec<Contribution>,
    fee_owed: i128,
    balance: i128,
    stopped_until: u64,
    incident: Option<StopIncident>,
    gov: Governance,
}

// The roles and the configuration as the spec defines them, computed from the
// stored entries rather than through the contract's own reads.
#[derive(Clone, PartialEq)]
struct Governance {
    admin: Address,
    admin_pending: Option<AdminProposal>,
    admin_from: Option<u64>,
    resolver: Address,
    resolver_pending: Option<ResolverPending>,
    guardian: Option<Address>,
    guardian_pending: Option<GuardianPending>,
    proposal: Option<UpgradeProposal>,
    timelock: u64,
    timelock_pending: Option<TimelockChange>,
    settings: (Address, Address, u32, bool, bool),
}

struct World {
    fixture: Fixture,
    stranger: Address,
    backers: Vec<Address>,
    payees: Vec<Payee>,
    pools: Vec<Case>,
    awards: Vec<(usize, BytesN<32>)>,
    entries: Vec<(usize, usize, BytesN<32>)>,
    contributions: Vec<(usize, Address, BytesN<32>)>,
    proposals: Vec<Proposal>,
    guardians: Vec<Address>,
    admins: Vec<Address>,
    upgrade: BytesN<32>,
    cache: RefCell<Option<Snapshot>>,
}

fn pick<T>(items: &[T], index: &Index) -> Option<usize> {
    (!items.is_empty()).then(|| index.index(items.len()))
}

fn outcome<T, C: Debug>(result: Result<Result<T, C>, Result<PoolError, InvokeError>>) -> Outcome {
    match result {
        Ok(Ok(_)) => Ok(()),
        Err(Ok(error)) => Err(error),
        Ok(Err(error)) => panic!("the result did not convert: {error:?}"),
        Err(Err(error)) => panic!("the host aborted the call: {error:?}"),
    }
}

fn fee_of(pool: &Pool, amount: i128) -> i128 {
    amount * i128::from(pool.fee_bps) / BPS_DENOMINATOR
}

fn symbol(value: &ScVal) -> String {
    match value {
        ScVal::Symbol(symbol) => symbol.to_utf8_string_lossy(),
        other => panic!("not a symbol: {other:?}"),
    }
}

fn int(value: &ScVal) -> i128 {
    match value {
        ScVal::I128(parts) => (i128::from(parts.hi) << 64) | i128::from(parts.lo),
        other => panic!("not an i128: {other:?}"),
    }
}

fn bytes(value: &ScVal) -> [u8; 32] {
    match value {
        ScVal::Bytes(bytes) => bytes.as_slice().try_into().unwrap(),
        other => panic!("not 32 bytes: {other:?}"),
    }
}

fn address(value: &ScVal) -> ScAddress {
    match value {
        ScVal::Address(address) => address.clone(),
        other => panic!("not an address: {other:?}"),
    }
}

fn muxed_id(value: &ScVal) -> Option<u64> {
    match value {
        ScVal::Void => None,
        ScVal::U64(id) => Some(*id),
        other => panic!("not a muxed id: {other:?}"),
    }
}

fn items(value: &ScVal) -> &[ScVal] {
    match value {
        ScVal::Vec(Some(items)) => items.as_slice(),
        other => panic!("not a vec: {other:?}"),
    }
}

fn field<'a>(value: &'a ScVal, name: &str) -> &'a ScVal {
    let ScVal::Map(Some(map)) = value else {
        panic!("not a map: {value:?}");
    };
    map.iter()
        .find(|entry| symbol(&entry.key) == name)
        .map(|entry| &entry.val)
        .unwrap_or_else(|| panic!("no {name} field"))
}

#[derive(PartialEq)]
struct Flow {
    to: ScAddress,
    id: Option<u64>,
    amount: i128,
}

struct Step<'a> {
    exit: bool,
    act: &'a Act,
    result: &'a Outcome,
    before: &'a Snapshot,
    after: &'a Snapshot,
    events: &'a [ContractEvent],
    tried: &'a [ScAddress],
    auths: usize,
}

#[derive(Default)]
struct Payouts {
    transfers_out: usize,
    expected: Vec<Flow>,
    paid: Vec<Flow>,
    fees: i128,
    fees_paid: i128,
    fees_deferred: i128,
    fees_swept: i128,
    released: Vec<i128>,
    unpaid: Vec<i128>,
    deferred: Vec<i128>,
    claimed: Vec<i128>,
}

impl World {
    fn new(fixture: Fixture, kinds: &[Kind], guarded: bool, timelock: u64) -> World {
        // Two payees the issuer can deauthorize also back pools, so a refund
        // can meet a receiver the token refuses.
        let contract = fixture.deployed_contract();
        fixture.mint(&contract, FUNDS);
        let flaky = fixture.holder(FUNDS);
        let usable = |to: MuxedAddress, repair: Repair| Payee {
            to,
            refused: false,
            repair,
        };
        let refused = |to: MuxedAddress| Payee {
            to,
            refused: true,
            repair: Repair::None,
        };
        let mut payees = vec![
            usable(plain(&fixture.holder(0)), Repair::None),
            usable(plain(&fixture.account()), Repair::Trustline),
            usable(muxed(&fixture.holder(0)), Repair::None),
            usable(plain(&contract), Repair::Authorization),
            usable(muxed(&contract), Repair::None),
            usable(plain(&flaky), Repair::Authorization),
            usable(plain(&fixture.resolver), Repair::None),
            refused(plain(&fixture.usdc_issuer())),
            refused(plain(&fixture.pool)),
            refused(plain(&fixture.usdc.address())),
            refused(plain(&missing_account(&fixture.env))),
        ];
        payees.push(Payee {
            to: plain(&fixture.fee_account),
            refused: true,
            repair: Repair::Trustline,
        });
        let backers = vec![
            fixture.holder(FUNDS),
            fixture.holder(FUNDS),
            flaky,
            contract,
        ];
        let mut world = World {
            stranger: fixture.account(),
            guardians: vec![fixture.account(), fixture.account()],
            admins: vec![fixture.admin.clone(), fixture.account(), fixture.account()],
            upgrade: fixture.hash(),
            fixture,
            backers,
            payees,
            pools: Vec::new(),
            awards: Vec::new(),
            entries: Vec::new(),
            contributions: Vec::new(),
            proposals: Vec::new(),
            cache: RefCell::default(),
        };
        // Some cases start with the timelock raised, so every delay counted
        // in timelocks, and the gap between stops, differs from the minimum.
        if timelock != world.snapshot().gov.timelock {
            assert_eq!(world.apply(&Op::SetTimelock(timelock)), Some(Ok(())));
        }
        // A guardian proposed at the start. Most cases begin once it is in
        // force; the rest reach it with the first jump of a timelock or more.
        let guardian = world.guardians[0].clone();
        assert_eq!(world.propose_guardian(false, guardian), Ok(()));
        if guarded {
            let change = world.snapshot().gov.guardian_pending.unwrap();
            world.set_time(change.effective_at);
        }
        for kind in kinds {
            world.apply(&Op::Create(*kind));
            let pool = world.pools.len() - 1;
            let goal_met = pool % 2 == 1;
            if *kind == Kind::Crowdfund {
                let backer = world.backers[0].clone();
                world.fund(pool, &backer, if goal_met { 2_500 } else { 1_500 });
            } else {
                let owner = world.pools[pool].owner.clone();
                world.fund(pool, &owner, 5_000);
            }
            if *kind != Kind::Crowdfund || goal_met {
                world.seed_award(pool);
            }
        }
        world
    }

    fn propose_guardian(&mut self, exit: bool, guardian: Address) -> Outcome {
        let admin = self.admin_address();
        let act = Act::Govern(Gov::ProposeGuardian(guardian.clone()));
        self.step(exit, act, Vec::new(), |fixture| {
            outcome(fixture.client.try_propose_guardian(&admin, &guardian))
        })
    }

    fn seed_award(&mut self, pool: usize) {
        let recipient = self.payees[pool % 3].to.clone();
        let item = AwardItem {
            award: self.fixture.award_id(),
            recipient: recipient.clone(),
            amount: 2_000,
            pay_now: false,
            expires_at: None,
            due: HostVec::new(self.env()),
        };
        let (pid, owner) = (self.pools[pool].pid.clone(), self.pools[pool].owner.clone());
        let track = Track::Award(pool, item.award.clone());
        let items = self.fixture.batch([item]);
        let result = self.step(
            false,
            Act::Allocate(pool, recipient, 0),
            vec![track],
            |fixture| outcome(fixture.client.try_award(&owner, &pid, &items)),
        );
        assert_eq!(result, Ok(()));
    }

    fn fund(&mut self, pool: usize, from: &Address, amount: i128) {
        let (pid, id) = (self.pools[pool].pid.clone(), self.fixture.hash());
        let track = Track::Contribution(pool, from.clone(), id.clone());
        let result = self.step(false, Act::Fund(pool), vec![track], |fixture| {
            outcome(fixture.client.try_fund(&pid, &id, from, &amount))
        });
        assert_eq!(result, Ok(()));
    }

    fn env(&self) -> &Env {
        &self.fixture.env
    }

    // The base address of each transfer out of the pool the last call asked
    // the token for, whether or not it landed.
    fn transfers_tried(&self) -> Vec<ScAddress> {
        let pool = ScVal::Address(ScAddress::from(&self.fixture.pool));
        self.fixture
            .token_calls("transfer")
            .iter()
            .filter(|args| args[0] == pool)
            .map(|args| {
                let to = Val::try_from_val(self.env(), &args[1]).unwrap();
                let to = MuxedAddress::try_from_val(self.env(), &to).unwrap();
                ScAddress::from(&to.address())
            })
            .collect()
    }

    fn now(&self) -> u64 {
        self.fixture.now()
    }

    fn snapshot(&self) -> Snapshot {
        if let Some(snapshot) = self.cache.borrow().as_ref() {
            return snapshot.clone();
        }
        let snapshot = self.read();
        self.cache.replace(Some(snapshot.clone()));
        snapshot
    }

    fn set_time(&self, timestamp: u64) {
        self.fixture.set_time(timestamp);
        self.cache.take();
    }

    fn read(&self) -> Snapshot {
        let env = self.env();
        let token = self.fixture.usdc.address();
        let mut snapshot = env.as_contract(&self.fixture.pool, || Snapshot {
            now: env.ledger().timestamp(),
            pools: self
                .pools
                .iter()
                .map(|case| storage::pool(env, &case.pid).unwrap())
                .collect(),
            awards: self
                .awards
                .iter()
                .map(|(pool, award)| storage::award(env, &self.pools[*pool].pid, award).unwrap())
                .collect(),
            entries: self
                .entries
                .iter()
                .map(|(pool, award, release)| {
                    let award = &self.awards[*award].1;
                    storage::release(env, &self.pools[*pool].pid, award, release).unwrap()
                })
                .collect(),
            contributions: self
                .contributions
                .iter()
                .map(|(pool, from, id)| {
                    storage::contribution(env, &self.pools[*pool].pid, from, id).unwrap()
                })
                .collect(),
            fee_owed: storage::fee_owed(env, &token),
            balance: 0,
            stopped_until: storage::stopped_until(env),
            incident: storage::stop_incident(env),
            gov: Self::governance(env),
        });
        snapshot.balance = TokenClient::new(env, &token).balance(&self.fixture.pool);
        snapshot
    }

    fn governance(env: &Env) -> Governance {
        let now = env.ledger().timestamp();
        let resolver_pending = storage::resolver_pending(env);
        let guardian_pending = storage::guardian_pending(env);
        let resolver = match &resolver_pending {
            Some(change) if now >= change.effective_at => change.resolver.clone(),
            _ => storage::resolver(env).unwrap(),
        };
        let guardian = match &guardian_pending {
            Some(change) if now >= change.effective_at => Some(change.guardian.clone()),
            _ => storage::guardian(env),
        };
        // Every check of a role goes through the contract's reads, which must
        // agree with the spec's rule (section 4, rule 7).
        assert_eq!(governance::resolver_in_force(env), Some(resolver.clone()));
        assert_eq!(governance::guardian_in_force(env), guardian);
        let timelock_pending = storage::timelock_pending(env);
        let timelock = match &timelock_pending {
            Some(change) if now >= change.effective_at => change.secs,
            _ => storage::timelock_secs(env).unwrap(),
        };
        // The stop's gap and every delay counted in timelocks read the one in
        // force through the contract, which must agree (section 8.6).
        assert_eq!(upgrade::timelock_in_force(env), Ok(timelock));
        Governance {
            admin: storage::admin(env).unwrap(),
            admin_pending: storage::admin_pending(env),
            admin_from: storage::admin_pending_from(env),
            resolver,
            resolver_pending: resolver_pending.filter(|change| now < change.effective_at),
            guardian,
            guardian_pending: guardian_pending.filter(|change| now < change.effective_at),
            proposal: storage::upgrade_proposal(env),
            timelock,
            timelock_pending: timelock_pending.filter(|change| now < change.effective_at),
            settings: (
                storage::fee_account(env).unwrap(),
                storage::fee_authority(env).unwrap(),
                storage::default_fee_bps(env).unwrap(),
                storage::entries_paused(env),
                storage::upgrades_renounced(env),
            ),
        }
    }

    fn resolver(&self) -> Address {
        self.snapshot().gov.resolver
    }

    fn admin_address(&self) -> Address {
        self.snapshot().gov.admin
    }

    fn pool_awards(&self, pool: usize) -> Vec<usize> {
        (0..self.awards.len())
            .filter(|award| self.awards[*award].0 == pool)
            .collect()
    }

    fn pool_entries(&self, pool: usize) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|entry| self.entries[*entry].0 == pool)
            .collect()
    }

    fn award_index(&self, pool: usize, award: &[u8; 32]) -> usize {
        self.awards
            .iter()
            .position(|(of, id)| *of == pool && id.to_array() == *award)
            .unwrap()
    }

    fn pool_index(&self, pid: &[u8; 32]) -> usize {
        self.pools
            .iter()
            .position(|case| case.pid.to_array() == *pid)
            .unwrap()
    }

    // The Resolver in force and one a pending change names.
    fn resolvers(&self) -> [Option<Address>; 2] {
        let gov = self.snapshot().gov;
        [
            Some(gov.resolver),
            gov.resolver_pending.map(|change| change.resolver),
        ]
    }

    fn refused(&self, pool: &Pool, recipient: &MuxedAddress, manager_refused: bool) -> bool {
        let base = recipient.address();
        let payee = self.payees.iter().find(|payee| payee.to == *recipient);
        payee.is_some_and(|payee| payee.refused)
            || self.resolvers().contains(&Some(base.clone()))
            || (base == pool.owner && !pool.cosign)
            || (manager_refused && pool.manager.as_ref() == Some(&base))
    }

    fn run(
        &mut self,
        op: &Op,
        act: Act,
        tracks: Vec<Track>,
        call: impl FnOnce(&Fixture) -> Outcome,
    ) -> Outcome {
        self.step(op.open_during_pause(), act, tracks, call)
    }

    // Runs one call, tracks what it created, then checks every invariant
    // against the state before and after it.
    fn step(
        &mut self,
        exit: bool,
        act: Act,
        tracks: Vec<Track>,
        call: impl FnOnce(&Fixture) -> Outcome,
    ) -> Outcome {
        let before = self.snapshot();
        let result = call(&self.fixture);
        self.cache.take();
        let events = self.env().events().all().events().to_vec();
        let tried = self.transfers_tried();
        let auths = self.fixture.auths().len();
        if result.is_ok() {
            for track in tracks {
                self.track(track);
            }
        }
        let after = self.snapshot();
        self.check(&Step {
            exit,
            act: &act,
            result: &result,
            before: &before,
            after: &after,
            events: &events,
            tried: &tried,
            auths,
        });
        result
    }

    fn track(&mut self, track: Track) {
        match track {
            Track::Pool(case) => self.pools.push(case),
            Track::Award(pool, id) => {
                assert!(!awards::is_settlement_award_id(&id), "invariant 7");
                self.awards.push((pool, id));
            }
            Track::Entry(pool, award, id) => self.entries.push((pool, award, id)),
            Track::Contribution(pool, from, id) => self.contributions.push((pool, from, id)),
            Track::Proposal(proposal) => self.proposals.push(proposal),
            Track::SettledAwards(pool, ids) => {
                let pid = self.pools[pool].pid.clone();
                for id in ids {
                    let exists = self.env().as_contract(&self.fixture.pool, || {
                        storage::award_exists(self.env(), &pid, &id)
                    });
                    if exists && !self.awards.contains(&(pool, id.clone())) {
                        assert!(awards::is_settlement_award_id(&id), "invariant 7");
                        self.awards.push((pool, id));
                    }
                }
            }
        }
    }

    fn apply(&mut self, op: &Op) -> Option<Outcome> {
        let now = self.now();
        Some(match op.clone() {
            Op::Create(kind) => self.create(op, kind),
            Op::Fund {
                pool,
                funder,
                amount,
                reuse,
            } => {
                let pool = pick(&self.pools, &pool)?;
                let funders: Vec<Address> = core::iter::once(self.pools[pool].owner.clone())
                    .chain(self.backers.iter().cloned())
                    .collect();
                let from = funders[funder.index(funders.len())].clone();
                let earlier = self
                    .contributions
                    .iter()
                    .find(|(of, by, _)| *of == pool && *by == from)
                    .map(|(_, _, id)| id.clone());
                let (id, tracks) = match earlier.filter(|_| reuse) {
                    Some(id) => (id, Vec::new()),
                    None => {
                        let id = self.fixture.hash();
                        let track = Track::Contribution(pool, from.clone(), id.clone());
                        (id, vec![track])
                    }
                };
                let pid = self.pools[pool].pid.clone();
                self.run(op, Act::Fund(pool), tracks, |fixture| {
                    outcome(fixture.client.try_fund(&pid, &id, &from, &amount))
                })
            }
            Op::Award {
                pool,
                payee,
                amount,
                by_manager,
                pay_now,
                due,
                expires,
                reuse,
            } => {
                let pool = pick(&self.pools, &pool)?;
                let by = self.by(pool, by_manager);
                let recipient = self.recipient(pool, &payee);
                let pay_now = pay_now && !(self.snapshot().pools[pool].cosign && payee.0);
                let amount = amount.of(self.snapshot().pools[pool].unallocated().unwrap());
                let earlier = self.pool_awards(pool).first().copied();
                let reused = earlier
                    .filter(|_| reuse && !due)
                    .map(|award| self.awards[award].1.clone());
                // Rarely an id the pool has, or one settlements reserve.
                let award = match &reused {
                    Some(id) => id.clone(),
                    None if reuse && due => self.fixture.settlement_award_id(),
                    None => self.fixture.award_id(),
                };
                let schedule = if due && amount > 1 && amount < FUNDS {
                    let first = amount / 2;
                    soroban_sdk::vec![
                        self.env(),
                        DueItem {
                            amount: first,
                            due_at: now + DAY,
                        },
                        DueItem {
                            amount: amount - first,
                            due_at: now + 20 * DAY,
                        },
                    ]
                } else {
                    HostVec::new(self.env())
                };
                let item = AwardItem {
                    award: award.clone(),
                    recipient: recipient.clone(),
                    amount,
                    pay_now,
                    expires_at: expires.then_some(now + 10 * DAY),
                    due: schedule,
                };
                let tracks = if reused.is_some() {
                    Vec::new()
                } else {
                    vec![Track::Award(pool, award)]
                };
                let (pid, items) = (self.pools[pool].pid.clone(), self.fixture.batch([item]));
                let by_manager = (by_manager && by != self.stranger).then_some(amount);
                let act = Act::Allocate(pool, recipient, by_manager.unwrap_or(0));
                self.run(op, act, tracks, |fixture| {
                    outcome(fixture.client.try_award(&by, &pid, &items))
                })
            }
            Op::Raise {
                award,
                amount,
                by_manager,
            } => {
                let award = self.award_target(&award, |pool, _| pool.status == PoolStatus::Open)?;
                let (pool, id) = self.awards[award].clone();
                let by = self.by(pool, by_manager);
                let snapshot = self.snapshot();
                let recipient = snapshot.awards[award].recipient.clone();
                let amount = amount.of(snapshot.pools[pool].unallocated().unwrap());
                let pid = self.pools[pool].pid.clone();
                let by_manager = (by_manager && by != self.stranger).then_some(amount);
                let act = Act::Allocate(pool, recipient, by_manager.unwrap_or(0));
                self.run(op, act, Vec::new(), |fixture| {
                    outcome(fixture.client.try_raise(&by, &pid, &id, &amount))
                })
            }
            Op::Reduce { award, amount } => {
                let award =
                    self.award_target(&award, |_, award| award.releasable().unwrap() > 0)?;
                let amount = amount.of(self.releasable(award));
                let (pid, id) = self.award_ids(award);
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_reduce(&pid, &id, &amount))
                })
            }
            Op::Release {
                award,
                amount,
                by_manager,
                stale,
            } => {
                let award =
                    self.award_target(&award, |_, award| award.releasable().unwrap() > 0)?;
                let pool = self.awards[award].0;
                let (pid, id) = self.award_ids(award);
                let by = self.by(pool, by_manager);
                let amount = amount.of(self.releasable(award));
                let released = self.snapshot().awards[award].released + i128::from(stale);
                let release = self.fixture.hash();
                let tracks = vec![Track::Entry(pool, award, release.clone())];
                let tracks = if self.snapshot().pools[pool].cosign {
                    tracks
                } else {
                    Vec::new()
                };
                self.run(op, Act::Release(pool), tracks, |fixture| {
                    outcome(
                        fixture
                            .client
                            .try_release(&by, &pid, &id, &release, &amount, &released),
                    )
                })
            }
            Op::Schedule {
                award,
                amount,
                delay,
                reuse,
            } => {
                let award = self.award_target(&award, |pool, award| {
                    !pool.cosign && award.releasable().unwrap() > 0
                })?;
                let pool = self.awards[award].0;
                let (pid, id) = self.award_ids(award);
                let amount = amount.of(self.releasable(award));
                let owner = self.pools[pool].owner.clone();
                let earlier = self
                    .entries
                    .iter()
                    .find(|(_, of, _)| *of == award)
                    .map(|(_, _, release)| release.clone());
                let (release, tracks) = match earlier.filter(|_| reuse) {
                    Some(release) => (release, Vec::new()),
                    None => {
                        let release = self.fixture.hash();
                        let track = Track::Entry(pool, award, release.clone());
                        (release, vec![track])
                    }
                };
                self.run(op, Act::Other, tracks, |fixture| {
                    outcome(fixture.client.try_schedule(
                        &owner,
                        &pid,
                        &id,
                        &release,
                        &amount,
                        &(now + delay),
                    ))
                })
            }
            Op::Execute(entry) => {
                let (pid, id, release) = self.entry_ids(self.entry_target(&entry, |entry| {
                    entry.state == EntryState::Pending && entry.kind != EntryKind::AwaitingApproval
                })?);
                self.run(op, Act::Execute, Vec::new(), |fixture| {
                    outcome(fixture.client.try_execute(&pid, &id, &release))
                })
            }
            Op::ApproveRelease(entry) => {
                let entry = self.entry_target(&entry, |entry| {
                    entry.state == EntryState::Pending && entry.kind == EntryKind::AwaitingApproval
                })?;
                let (pid, id, release) = self.entry_ids(entry);
                let resolver = self.resolver();
                let award = self.entries[entry].1;
                self.run(op, Act::ApproveRelease(award), Vec::new(), |fixture| {
                    outcome(
                        fixture
                            .client
                            .try_approve_release(&resolver, &pid, &id, &release),
                    )
                })
            }
            Op::Request { award, amount } => {
                let award = self.award_target(&award, |pool, award| {
                    pool.review_secs > 0
                        && award.open_request.is_none()
                        && award.recipient.id().is_none()
                        && award.requestable(now).unwrap() > 0
                })?;
                let pool = self.awards[award].0;
                let (pid, id) = self.award_ids(award);
                let amount = amount.of(self.snapshot().awards[award].requestable(now).unwrap());
                let release = self.fixture.hash();
                let tracks = vec![Track::Entry(pool, award, release.clone())];
                self.run(op, Act::Other, tracks, |fixture| {
                    outcome(
                        fixture
                            .client
                            .try_request_payment(&pid, &id, &release, &amount),
                    )
                })
            }
            Op::Dispute(entry) => {
                let (pid, id, release) = self.entry_ids(self.entry_target(&entry, |entry| {
                    entry.state == EntryState::Pending && entry.kind == EntryKind::Requested
                })?);
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_dispute(&pid, &id, &release))
                })
            }
            Op::ApproveRequest(entry) => {
                let (pid, id, release) = self.entry_ids(self.entry_target(&entry, |entry| {
                    entry.kind == EntryKind::Requested && entry.state == EntryState::Disputed
                })?);
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_approve_request(&pid, &id, &release))
                })
            }
            Op::CancelScheduled(entry) => {
                let (pid, id, release) = self.entry_ids(self.entry_target(&entry, |entry| {
                    entry.state == EntryState::Pending && entry.kind != EntryKind::Requested
                })?);
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_cancel_scheduled(&pid, &id, &release))
                })
            }
            Op::Expire(award) => {
                let (pid, id) = self
                    .award_ids(self.award_target(&award, |_, award| award.expires_at.is_some())?);
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_expire(&pid, &id))
                })
            }
            Op::Claim(award) => {
                let (pid, id) =
                    self.award_ids(self.award_target(&award, |_, award| award.held > 0)?);
                self.run(op, Act::Claim, Vec::new(), |fixture| {
                    outcome(fixture.client.try_claim(&pid, &id))
                })
            }
            Op::Cancel(pool) => {
                let pid = self.pools[pick(&self.pools, &pool)?].pid.clone();
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_cancel(&pid))
                })
            }
            Op::Refund(pool) => {
                let snapshot = self.snapshot();
                let cancelled: Vec<usize> = (0..self.pools.len())
                    .filter(|pool| snapshot.pools[*pool].status == PoolStatus::Cancelled)
                    .collect();
                let pool = self.choose(&pool, &cancelled, self.pools.len())?;
                let refunds: Vec<RefundItem> = self
                    .contributions
                    .iter()
                    .filter(|(of, _, _)| *of == pool)
                    .take(MAX_BATCH as usize)
                    .map(|(_, from, contribution)| RefundItem {
                        from: from.clone(),
                        contribution: contribution.clone(),
                    })
                    .collect();
                if refunds.is_empty() {
                    return None;
                }
                let items = HostVec::from_slice(self.env(), &refunds);
                let pid = self.pools[pool].pid.clone();
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_refund(&pid, &items))
                })
            }
            Op::ClaimResidual(pool) => {
                let pid = self.pools[pick(&self.pools, &pool)?].pid.clone();
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_claim_residual(&pid))
                })
            }
            Op::Withdraw { pool, amount, past } => {
                let pool = pick(&self.pools, &pool)?;
                let state = &self.snapshot().pools[pool];
                // Mostly a part of what the owner may take; sometimes a part of
                // all unallocated money, which can reach into the backers'.
                let limit = if past {
                    state.unallocated()
                } else {
                    state.withdrawable()
                };
                let amount = amount.of(limit.unwrap());
                let pid = self.pools[pool].pid.clone();
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_withdraw(&pid, &amount))
                })
            }
            Op::WithdrawContribution(contribution) => {
                let snapshot = self.snapshot();
                let open: Vec<usize> = (0..self.contributions.len())
                    .filter(|index| {
                        let (pool, from, _) = &self.contributions[*index];
                        let state = &snapshot.pools[*pool];
                        state.goal_extended
                            && *from != state.owner
                            && snapshot.contributions[*index].refunded.is_none()
                    })
                    .collect();
                let contribution = self.choose(&contribution, &open, self.contributions.len())?;
                let (pool, from, id) = self.contributions[contribution].clone();
                let pid = self.pools[pool].pid.clone();
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_withdraw_contribution(&pid, &from, &id))
                })
            }
            Op::ExtendGoalBy { pool, days } => {
                let pool = pick(&self.pools, &pool)?;
                let goal_by = self.snapshot().pools[pool].goal_by?;
                let (pid, resolver) = (self.pools[pool].pid.clone(), self.resolver());
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_extend_goal_by(
                        &resolver,
                        &pid,
                        &(goal_by + days * DAY),
                    ))
                })
            }
            Op::ExtendSettleBy {
                pool,
                days,
                by_resolver,
            } => {
                let pool = pick(&self.pools, &pool)?;
                let settle_by = self.snapshot().pools[pool].settle_by;
                let by = if by_resolver {
                    self.resolver()
                } else {
                    self.pools[pool].owner.clone()
                };
                let pid = self.pools[pool].pid.clone();
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_extend_settle_by(
                        &by,
                        &pid,
                        &(settle_by + days * DAY),
                    ))
                })
            }
            Op::SetManager {
                pool,
                remove,
                allowance,
            } => {
                let pool = pick(&self.pools, &pool)?;
                let manager = (!remove).then(|| self.fixture.account());
                let pid = self.pools[pool].pid.clone();
                let chosen = manager.clone();
                let result = self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_set_manager(&pid, &chosen, &allowance))
                });
                if result.is_ok() {
                    self.pools[pool].manager = manager;
                }
                result
            }
            Op::RequestSettlement(pool) => {
                let pid = self.pools[pick(&self.pools, &pool)?].pid.clone();
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_request_settlement(&pid))
                })
            }
            Op::DeclineSettlementRequest(pool) => {
                let pool = pick(&self.pools, &pool)?;
                let (pid, resolver) = (self.pools[pool].pid.clone(), self.resolver());
                self.run(op, Act::Decline(pool), Vec::new(), |fixture| {
                    outcome(
                        fixture
                            .client
                            .try_decline_settlement_request(&resolver, &pid),
                    )
                })
            }
            Op::ProposeSettlement {
                pool,
                ground,
                actions,
            } => self.propose(op, pick(&self.pools, &pool)?, ground, &actions),
            Op::ExecuteSettlement(proposal) => {
                let snapshot = self.snapshot();
                let pending: Vec<usize> = (0..self.proposals.len())
                    .filter(|index| {
                        let proposal = &self.proposals[*index];
                        snapshot.pools[proposal.pool].pending_settlement.as_ref()
                            == Some(&proposal.id)
                    })
                    .collect();
                let proposal = match pick(&pending, &proposal) {
                    Some(index) => {
                        let executable_at = self.proposals[pending[index]].proposed_at + NOTICE;
                        if self.now() < executable_at {
                            self.set_time(executable_at);
                        }
                        pending[index]
                    }
                    None => pick(&self.proposals, &proposal)?,
                };
                let Proposal {
                    pool, id, actions, ..
                } = &self.proposals[proposal];
                let (pool, id, actions) = (*pool, id.clone(), actions.clone());
                let awards = actions
                    .iter()
                    .filter_map(|action| match action {
                        SettlementAction::Award(award, ..) => Some(award),
                        _ => None,
                    })
                    .collect();
                let (pid, resolver) = (self.pools[pool].pid.clone(), self.resolver());
                let tracks = vec![Track::SettledAwards(pool, awards)];
                self.run(op, Act::Settle(proposal), tracks, |fixture| {
                    outcome(
                        fixture
                            .client
                            .try_execute_settlement(&resolver, &pid, &id, &actions),
                    )
                })
            }
            Op::WithdrawSettlement(proposal) => {
                let proposal = &self.proposals[pick(&self.proposals, &proposal)?];
                let (pid, id) = (self.pools[proposal.pool].pid.clone(), proposal.id.clone());
                let resolver = self.resolver();
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_withdraw_settlement(&resolver, &pid, &id))
                })
            }
            Op::ExpireSettlement(proposal) => {
                let index = pick(&self.proposals, &proposal)?;
                let proposal = &self.proposals[index];
                let (pid, id) = (self.pools[proposal.pool].pid.clone(), proposal.id.clone());
                self.run(op, Act::Expire(index), Vec::new(), |fixture| {
                    outcome(fixture.client.try_expire_settlement(&pid, &id))
                })
            }
            Op::SetResolver(award) => {
                let resolver = match award {
                    Some(award) => {
                        let snapshot = self.snapshot();
                        let waiting: Vec<usize> = self
                            .entries
                            .iter()
                            .zip(&snapshot.entries)
                            .filter(|(_, entry)| releases::needs_resolver(entry))
                            .map(|((_, award, _), _)| *award)
                            .collect();
                        let award = self.choose(&award, &waiting, self.awards.len())?;
                        snapshot.awards[award].recipient.address()
                    }
                    None => self.fixture.resolver.clone(),
                };
                let admin = self.admin_address();
                let act = Act::Govern(Gov::SetResolver(resolver.clone()));
                self.run(op, act, Vec::new(), |fixture| {
                    outcome(fixture.client.try_set_resolver(&admin, &resolver))
                })
            }
            Op::ProposeGuardian(index) => {
                // A fresh guardian, or one of the roles it must differ from.
                let gov = self.snapshot().gov;
                let candidates: Vec<Address> = self
                    .guardians
                    .iter()
                    .cloned()
                    .chain([gov.admin.clone(), gov.resolver.clone()])
                    .collect();
                let guardian = candidates[index.index(candidates.len())].clone();
                self.propose_guardian(op.open_during_pause(), guardian)
            }
            Op::CancelGuardian => {
                let admin = self.admin_address();
                self.admin(op, |fixture| {
                    outcome(fixture.client.try_cancel_guardian(&admin))
                })
            }
            Op::Guardian(act, stranger) => {
                // Only a renewed stop lifts, so while a stop holds the admin
                // first proposes an upgrade if none is pending and renews the
                // stop to its cap, each a step of its own.
                if act == GuardianAct::LiftStop && !stranger {
                    let snapshot = self.snapshot();
                    if now < snapshot.stopped_until {
                        if snapshot.gov.proposal.is_none() {
                            self.apply(&Op::ProposeUpgrade);
                        }
                        self.apply(&Op::Renew(1));
                    }
                }
                let guardian = match self.snapshot().gov.guardian {
                    Some(guardian) if !stranger => guardian,
                    _ => self.stranger.clone(),
                };
                self.run(op, Act::Govern(Gov::Guardian(act)), Vec::new(), |fixture| {
                    let client = &fixture.client;
                    outcome(match act {
                        GuardianAct::CancelUpgrade => client.try_guardian_cancel_upgrade(&guardian),
                        GuardianAct::LiftStop => client.try_guardian_lift_stop(&guardian),
                        GuardianAct::CancelAdmin => client.try_guardian_cancel_admin(&guardian),
                        GuardianAct::CancelResolver => {
                            client.try_guardian_cancel_resolver(&guardian)
                        }
                    })
                })
            }
            Op::ProposeAdmin(index) => {
                let gov = self.snapshot().gov;
                let candidates: Vec<Address> = self
                    .admins
                    .iter()
                    .cloned()
                    .chain([gov.resolver.clone()])
                    .chain(gov.guardian.clone())
                    .collect();
                let new_admin = candidates[index.index(candidates.len())].clone();
                let act = Act::Govern(Gov::ProposeAdmin(new_admin.clone()));
                self.run(op, act, Vec::new(), |fixture| {
                    outcome(fixture.client.try_propose_admin(&gov.admin, &new_admin))
                })
            }
            Op::AcceptAdmin(stranger) => {
                let new_admin = match self.snapshot().gov.admin_pending {
                    Some(proposal) if !stranger => proposal.admin,
                    _ => self.stranger.clone(),
                };
                self.run(op, Act::Govern(Gov::AcceptAdmin), Vec::new(), |fixture| {
                    outcome(fixture.client.try_accept_admin(&new_admin))
                })
            }
            // Proposed and cancelled, never applied: the proposal is what a
            // stop renews against and what the guardian cancels.
            Op::ProposeUpgrade => {
                let (admin, wasm_hash) = (self.admin_address(), self.upgrade.clone());
                let version = self.fixture.text("next");
                self.admin(op, |fixture| {
                    outcome(
                        fixture
                            .client
                            .try_propose_upgrade(&admin, &wasm_hash, &version),
                    )
                })
            }
            Op::CancelUpgrade => {
                let admin = self.admin_address();
                self.admin(op, |fixture| {
                    outcome(fixture.client.try_cancel_upgrade(&admin))
                })
            }
            // A raise, a lowering, the timelock in force again or one out of
            // bounds.
            Op::SetTimelock(secs) => {
                let admin = self.admin_address();
                let act = Act::Govern(Gov::SetTimelock(secs));
                self.run(op, act, Vec::new(), |fixture| {
                    outcome(fixture.client.try_set_timelock(&admin, &secs))
                })
            }
            Op::Break(payee) => {
                // A payee, which may also back a pool, or a pool's owner.
                let breakable = self.breakable();
                let holder = breakable[pick(&breakable, &payee)?].clone();
                self.fixture.deauthorize(&holder);
                return None;
            }
            Op::Fix(payee) => {
                let snapshot = self.snapshot();
                let payees = self.payees.len();
                let count = payees + self.pools.len();
                let waiting: Vec<usize> =
                    (0..count)
                        .filter(|index| match index.checked_sub(payees) {
                            None => {
                                let base = self.payees[*index].to.address();
                                snapshot.awards.iter().any(|award| {
                                    award.held > 0 && award.recipient.address() == base
                                }) || self.awaits_refund(&snapshot, &base)
                            }
                            Some(pool) => snapshot.pools[pool].residual_held > 0,
                        })
                        .collect();
                let index = self.choose(&payee, &waiting, count)?;
                if let Some(pool) = index.checked_sub(payees) {
                    self.fixture.reauthorize(&self.pools[pool].owner);
                    return None;
                }
                let holder = self.payees[index].to.address();
                match self.payees[index].repair {
                    Repair::None => {}
                    Repair::Trustline => {
                        trustline(self.env(), &holder, &self.fixture.usdc, true);
                        self.payees[index].repair = Repair::None;
                    }
                    Repair::Authorization => self.fixture.reauthorize(&holder),
                }
                return None;
            }
            Op::SweepFees => {
                let token = self.fixture.usdc.address();
                self.run(op, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_sweep_fees(&token))
                })
            }
            Op::Pause => {
                let admin = self.admin_address();
                self.admin(op, |fixture| {
                    outcome(fixture.client.try_pause_entries(&admin))
                })
            }
            Op::Unpause => {
                let admin = self.admin_address();
                self.admin(op, |fixture| outcome(fixture.client.try_unpause(&admin)))
            }
            Op::Stop(hours) => {
                let admin = self.admin_address();
                self.admin(op, |fixture| {
                    outcome(fixture.client.try_stop(&admin, &(now + hours * HOUR)))
                })
            }
            // A stop renewed to a second before, at or after its cap.
            Op::Renew(offset) => {
                let snapshot = self.snapshot();
                let proposal = snapshot.gov.proposal.as_ref()?;
                if now >= snapshot.stopped_until {
                    return None;
                }
                let until =
                    (proposal.executable_at + STOP_RENEWAL_SLACK + offset).checked_sub(1)?;
                let admin = snapshot.gov.admin.clone();
                self.admin(op, |fixture| {
                    outcome(fixture.client.try_stop(&admin, &until))
                })
            }
            Op::LiftStop => {
                let admin = self.admin_address();
                self.admin(op, |fixture| outcome(fixture.client.try_lift_stop(&admin)))
            }
            Op::Advance(jump) => {
                let to = self.jump_target(&jump)?;
                if to <= now {
                    return None;
                }
                self.set_time(to);
                return None;
            }
        })
    }

    fn admin(&mut self, op: &Op, call: impl FnOnce(&Fixture) -> Outcome) -> Outcome {
        self.run(op, Act::Admin, Vec::new(), call)
    }

    fn by(&self, pool: usize, by_manager: bool) -> Address {
        if !by_manager {
            return self.pools[pool].owner.clone();
        }
        self.pools[pool]
            .manager
            .clone()
            .unwrap_or_else(|| self.stranger.clone())
    }

    fn recipient(&self, pool: usize, (refused, index): &(bool, Index)) -> MuxedAddress {
        let owner = plain(&self.pools[pool].owner);
        let resolvers = self.resolvers();
        let candidates: Vec<MuxedAddress> = self
            .payees
            .iter()
            .filter(|payee| {
                let resolver = resolvers.contains(&Some(payee.to.address()));
                (payee.refused || resolver) == *refused
            })
            .map(|payee| payee.to.clone())
            .chain(refused.then_some(owner))
            .collect();
        candidates[index.index(candidates.len())].clone()
    }

    fn breakable(&self) -> Vec<Address> {
        self.payees
            .iter()
            .filter(|payee| payee.repair == Repair::Authorization)
            .map(|payee| payee.to.address())
            .chain(self.pools.iter().map(|case| case.owner.clone()))
            .collect()
    }

    fn awaits_refund(&self, snapshot: &Snapshot, holder: &Address) -> bool {
        self.contributions
            .iter()
            .zip(&snapshot.contributions)
            .any(|((pool, from, _), record)| {
                from == holder
                    && record.refunded.is_none()
                    && snapshot.pools[*pool].status == PoolStatus::Cancelled
            })
    }

    fn choose(&self, (guided, index): &Target, fitting: &[usize], all: usize) -> Option<usize> {
        match pick(fitting, index).filter(|_| *guided) {
            Some(chosen) => Some(fitting[chosen]),
            None => (all > 0).then(|| index.index(all)),
        }
    }

    fn award_target(&self, target: &Target, fit: impl Fn(&Pool, &Award) -> bool) -> Option<usize> {
        let snapshot = self.snapshot();
        let fitting: Vec<usize> = (0..self.awards.len())
            .filter(|award| {
                fit(
                    &snapshot.pools[self.awards[*award].0],
                    &snapshot.awards[*award],
                )
            })
            .collect();
        self.choose(target, &fitting, self.awards.len())
    }

    fn entry_target(&self, target: &Target, fit: impl Fn(&ReleaseEntry) -> bool) -> Option<usize> {
        let snapshot = self.snapshot();
        let fitting: Vec<usize> = (0..self.entries.len())
            .filter(|entry| fit(&snapshot.entries[*entry]))
            .collect();
        self.choose(target, &fitting, self.entries.len())
    }

    fn releasable(&self, award: usize) -> i128 {
        self.snapshot().awards[award].releasable().unwrap()
    }

    fn award_ids(&self, award: usize) -> (BytesN<32>, BytesN<32>) {
        let (pool, id) = &self.awards[award];
        (self.pools[*pool].pid.clone(), id.clone())
    }

    fn entry_ids(&self, entry: usize) -> (BytesN<32>, BytesN<32>, BytesN<32>) {
        let (pool, award, release) = &self.entries[entry];
        (
            self.pools[*pool].pid.clone(),
            self.awards[*award].1.clone(),
            release.clone(),
        )
    }

    fn jump_target(&self, jump: &Jump) -> Option<u64> {
        let snapshot = self.snapshot();
        let offset = |at: u64, offset: u64| (at + offset).checked_sub(1);
        match jump {
            Jump::By(secs) => Some(self.now() + secs),
            Jump::Pool(pool, at, by) => {
                let pool = &snapshot.pools[pick(&snapshot.pools, pool)?];
                let at = match at {
                    0 => pool.goal_by?,
                    1 => pool.settle_by + pool.windows.settle_grace,
                    _ => pool.long_stop(),
                };
                offset(at, *by)
            }
            Jump::Notice(proposal) => {
                let proposal = &self.proposals[pick(&self.proposals, proposal)?];
                Some(proposal.proposed_at + NOTICE)
            }
            Jump::Entry(entry) => {
                let entry = &snapshot.entries
                    [self.entry_target(entry, |entry| entry.state == EntryState::Pending)?];
                Some(entry.not_before)
            }
            Jump::Role(role, by) => {
                let gov = &snapshot.gov;
                let times: Vec<u64> = [
                    gov.admin_from,
                    gov.guardian_pending
                        .as_ref()
                        .map(|change| change.effective_at),
                    gov.resolver_pending
                        .as_ref()
                        .map(|change| change.effective_at),
                    gov.timelock_pending
                        .as_ref()
                        .map(|change| change.effective_at),
                    gov.proposal.as_ref().map(|proposal| proposal.executable_at),
                    // When the gap after the last stop ends.
                    snapshot
                        .incident
                        .as_ref()
                        .map(|_| snapshot.stopped_until + max(gov.timelock, MIN_STOP_GAP)),
                ]
                .into_iter()
                .flatten()
                .collect();
                offset(times[pick(&times, role)?], *by)
            }
        }
    }

    fn create(&mut self, op: &Op, kind: Kind) -> Outcome {
        let fixture = &self.fixture;
        let now = fixture.now();
        let owner = match kind {
            Kind::Discounted => {
                let owner = fixture.deployed_contract();
                fixture.mint(&owner, FUNDS);
                owner
            }
            _ => fixture.holder(FUNDS),
        };
        let manager = matches!(kind, Kind::Grant | Kind::Prize).then(|| fixture.account());
        let base = PoolTerms {
            settle_by: now + 90 * DAY,
            manager: manager.clone(),
            manager_allowance: if manager.is_some() { 3_000 } else { 0 },
            ..fixture.terms()
        };
        let terms = match kind {
            Kind::Grant => PoolTerms {
                review_secs: 14 * DAY,
                ..base
            },
            Kind::Prize => PoolTerms {
                locked: true,
                fee_mode: FeeMode::FromRelease,
                ..base
            },
            // a crowdfund takes a fee above the default, as Boundless campaigns do
            Kind::Crowdfund => PoolTerms {
                fee_mode: FeeMode::FromRelease,
                fee_bps: 2 * DEFAULT_FEE_BPS,
                goal: Some(2_000),
                goal_by: Some(now + 30 * DAY),
                ..base
            },
            Kind::Discounted => PoolTerms {
                fee_mode: FeeMode::FromRelease,
                fee_bps: 100,
                review_secs: 7 * DAY,
                ..base
            },
        };
        let pool_id = fixture.hash();
        if kind == Kind::Discounted {
            fixture
                .client
                .grant_fee(&fixture.fee_authority, &owner, &pool_id, &100, &(now + DAY));
        }
        let pid = fixture.client.pool_key(&owner, &pool_id);
        let case = Case {
            pid,
            owner: owner.clone(),
            manager,
        };
        self.run(op, Act::Other, vec![Track::Pool(case)], |fixture| {
            outcome(fixture.client.try_create_pool(&owner, &pool_id, &terms))
        })
    }

    fn propose(
        &mut self,
        op: &Op,
        pool: usize,
        (guided, ground, index): (bool, u8, Index),
        choices: &[(u8, Index, i128)],
    ) -> Outcome {
        let state = self.snapshot().pools[pool].clone();
        let grace_end = state.settle_by + state.windows.settle_grace;
        if guided && !state.settlement_requested && self.now() < grace_end {
            self.set_time(grace_end);
        }
        let snapshot = self.snapshot();
        let mut entries = self.pool_entries(pool);
        let disputed: Vec<usize> = entries
            .iter()
            .copied()
            .filter(|entry| releases::needs_resolver(&snapshot.entries[*entry]))
            .collect();
        if !disputed.is_empty() {
            entries.clone_from(&disputed);
        }
        let awards = self.pool_awards(pool);
        let entry_ids = |index: &Index| {
            pick(&entries, index).map(|entry| {
                let (_, award, release) = &self.entries[entries[entry]];
                (self.awards[*award].1.clone(), release.clone())
            })
        };
        let state = &snapshot.pools[pool];
        let disputed_entry = disputed
            .first()
            .filter(|entry| snapshot.entries[**entry].state == EntryState::Disputed);
        let holds = [
            state.overdue(self.now()).unwrap(),
            disputed_entry.is_some(),
            state.locked && state.settlement_requested,
        ];
        let ground = (0..3)
            .map(|offset| (ground + offset) % 3)
            .find(|ground| !guided || holds[usize::from(*ground)])
            .unwrap_or(ground);
        let ground = match ground {
            0 => Ground::Overdue,
            1 => match entry_ids(&index) {
                Some((award, release)) => Ground::Disputed(award, release),
                None => Ground::Overdue,
            },
            _ => Ground::OwnerRequest,
        };
        let mut actions = HostVec::new(self.env());
        let mut cancel = false;
        for (kind, index, amount) in choices {
            if guided {
                if let Ground::Disputed(award, release) = &ground {
                    actions.push_back(match kind % 3 {
                        0 => SettlementAction::PayRequest(award.clone(), release.clone()),
                        1 => SettlementAction::Drop(award.clone(), release.clone()),
                        _ => SettlementAction::Reduce(award.clone(), *amount),
                    });
                    continue;
                }
                if *kind == 4 {
                    cancel = true;
                    continue;
                }
            }
            let action = match kind {
                0 => {
                    // Mostly a fresh reserved id; rarely one the pool's awards
                    // have, which execution refuses, or this settlement's
                    // last, which it skips.
                    let id = match index.index(8) {
                        0 => pick(&awards, index).map(|award| self.awards[awards[award]].1.clone()),
                        1 => actions.iter().rev().find_map(|action| match action {
                            SettlementAction::Award(id, ..) => Some(id),
                            _ => None,
                        }),
                        _ => None,
                    };
                    Some(SettlementAction::Award(
                        id.unwrap_or_else(|| self.fixture.settlement_award_id()),
                        self.recipient(pool, &(false, *index)),
                        *amount,
                    ))
                }
                1 => entry_ids(index)
                    .map(|(award, release)| SettlementAction::PayRequest(award, release)),
                2 => {
                    entry_ids(index).map(|(award, release)| SettlementAction::Drop(award, release))
                }
                3 => pick(&awards, index).map(|award| {
                    SettlementAction::Reduce(self.awards[awards[award]].1.clone(), *amount)
                }),
                _ => Some(SettlementAction::Cancel),
            };
            if let Some(action) = action {
                actions.push_back(action);
            }
        }
        if cancel {
            actions.push_back(SettlementAction::Cancel);
        }
        let id = self.fixture.hash();
        let hash = self.fixture.actions_hash(&actions);
        let (pid, resolver) = (self.pools[pool].pid.clone(), self.resolver());
        let proposal = Proposal {
            pool,
            id: id.clone(),
            actions,
            proposed_at: self.now(),
        };
        self.run(op, Act::Other, vec![Track::Proposal(proposal)], |fixture| {
            outcome(
                fixture
                    .client
                    .try_propose_settlement(&resolver, &pid, &id, &ground, &hash),
            )
        })
    }
}

impl World {
    fn check(&self, step: &Step) {
        let (before, after) = (step.before, step.after);
        self.check_books(after);
        let roles = &after.gov;
        assert!(
            roles.admin != roles.resolver
                && roles.guardian.as_ref() != Some(&roles.admin)
                && roles.guardian.as_ref() != Some(&roles.resolver),
            "invariant 26"
        );
        if let Some(incident) = &after.incident {
            let last = before.incident.as_ref();
            let same = last.is_some_and(|last| last.started_at == incident.started_at);
            if same && after.stopped_until > before.stopped_until {
                // A renewal: once per incident and per proposal, while an
                // upgrade is pending and a guardian is in force.
                let proposal = before.gov.proposal.as_ref().expect("invariant 17");
                assert!(
                    !last.unwrap().renewed
                        && incident.renewed
                        && !proposal.stop_renewed
                        && before.gov.guardian.is_some()
                        && after.stopped_until <= proposal.executable_at + STOP_RENEWAL_SLACK,
                    "invariant 17"
                );
            } else if !incident.renewed {
                assert!(
                    after.stopped_until <= incident.started_at + STOP_MAX,
                    "invariant 17"
                );
            }
            if let Some(last) = before.incident.as_ref() {
                // MIN_STOP_GAP, or the timelock in force at the new incident's
                // start if longer, which a raise lengthens and a lowering
                // shortens once in force.
                assert!(
                    incident.started_at == last.started_at
                        || incident.started_at
                            >= before.stopped_until + max(before.gov.timelock, MIN_STOP_GAP),
                    "invariant 17"
                );
            }
        }
        if step.exit {
            assert_ne!(*step.result, Err(PoolError::EntriesPaused), "invariant 17");
        }
        if step.result.is_err() {
            assert!(before == after, "a refused call changed state");
            return;
        }
        assert!(step.auths <= 1, "invariant 18");
        self.check_governance(step);
        if matches!(step.act, Act::Admin | Act::Govern(_)) {
            assert!(
                before.pools == after.pools
                    && before.awards == after.awards
                    && before.entries == after.entries
                    && before.contributions == after.contributions
                    && before.balance == after.balance,
                "invariant 14"
            );
        }
        self.check_history(step);
        self.check_events(step);
    }

    fn check_governance(&self, step: &Step) {
        let (before, after) = (&step.before.gov, &step.after.gov);
        let now = step.after.now;
        // Only an acceptance changes the admin, and no call changes the
        // Resolver or the guardian in force: each change waits its delay.
        if after.admin != before.admin {
            assert!(*step.act == Act::Govern(Gov::AcceptAdmin), "invariant 17");
        }
        assert!(
            after.resolver == before.resolver && after.guardian == before.guardian,
            "invariant 17"
        );
        let Act::Govern(gov) = step.act else {
            return;
        };
        match gov {
            Gov::SetResolver(resolver) => {
                let change = (*resolver != before.resolver).then(|| ResolverPending {
                    resolver: resolver.clone(),
                    effective_at: now + RESOLVER_CHANGE_DELAY,
                });
                assert_eq!(after.resolver_pending, change, "invariant 17");
            }
            Gov::ProposeGuardian(guardian) => {
                // The first guardian waits the timelock, and a replacement
                // at least MIN_GUARDIAN_CHANGE_DELAY.
                let delay = match before.guardian {
                    Some(_) => max(before.timelock, MIN_GUARDIAN_CHANGE_DELAY),
                    None => before.timelock,
                };
                let change = GuardianPending {
                    guardian: guardian.clone(),
                    effective_at: now + delay,
                };
                assert_eq!(after.guardian_pending, Some(change), "invariant 17");
            }
            Gov::ProposeAdmin(admin) => {
                let from = now + before.timelock;
                let proposal = AdminProposal {
                    admin: admin.clone(),
                    expires_at: from + ADMIN_PENDING_WINDOW,
                };
                assert_eq!(after.admin_from, Some(from), "invariant 17");
                assert_eq!(after.admin_pending, Some(proposal), "invariant 17");
            }
            Gov::AcceptAdmin => {
                let proposal = before.admin_pending.as_ref().unwrap();
                assert!(
                    before.admin_from.is_some_and(|from| now >= from)
                        && now < proposal.expires_at
                        && after.admin == proposal.admin,
                    "invariant 17"
                );
            }
            Gov::SetTimelock(secs) => {
                // A raise is in force at once and drops a lowering; a
                // lowering waits out the timelock in force.
                if *secs >= before.timelock {
                    assert!(
                        after.timelock == *secs && after.timelock_pending.is_none(),
                        "invariant 17"
                    );
                } else {
                    let change = TimelockChange {
                        secs: *secs,
                        effective_at: now + before.timelock,
                    };
                    assert!(
                        after.timelock == before.timelock && after.timelock_pending == Some(change),
                        "invariant 17"
                    );
                }
            }
            Gov::Guardian(act) => {
                // Money stays where it was and nothing changes but the one
                // thing the call ends.
                assert!(before.guardian.is_some(), "invariant 26");
                let mut expected = step.before.clone();
                match act {
                    GuardianAct::CancelUpgrade => expected.gov.proposal = None,
                    GuardianAct::LiftStop => {
                        // Only a renewed stop: the admin's first runs its
                        // course.
                        let incident = step.before.incident.as_ref();
                        assert!(
                            incident.is_some_and(|incident| incident.renewed),
                            "invariant 26"
                        );
                        expected.stopped_until = now;
                    }
                    GuardianAct::CancelAdmin => {
                        expected.gov.admin_pending = None;
                        expected.gov.admin_from = None;
                    }
                    GuardianAct::CancelResolver => expected.gov.resolver_pending = None,
                }
                assert!(*step.after == expected, "invariant 26");
            }
        }
    }

    fn check_history(&self, step: &Step) {
        let (before, after) = (step.before, step.after);
        for (old, new) in before.pools.iter().zip(&after.pools) {
            let fixed = |pool: &Pool| {
                (
                    pool.owner.clone(),
                    pool.token.clone(),
                    pool.goal,
                    pool.windows.clone(),
                    (pool.locked, pool.cosign, pool.review_secs),
                    pool.settle_by_original,
                )
            };
            assert!(fixed(old) == fixed(new), "terms fixed at create");
            assert!(
                (old.fee_bps, old.fee_mode) == (new.fee_bps, new.fee_mode),
                "invariant 13"
            );
            assert!(new.settle_by >= old.settle_by, "invariant 10");
            if new.settle_by != old.settle_by {
                assert!(
                    new.settle_by <= new.settle_by_original + RESOLVER_SETTLE_EXTENSION_MAX,
                    "invariant 10"
                );
                // Never from the long stop, which stays where it was reached.
                assert!(before.now < old.long_stop(), "invariant 16");
            }
            assert!(new.goal_by >= old.goal_by, "invariant 10");
            assert!(new.manager_allocated >= old.manager_allocated);
            if new.locked {
                assert_eq!(new.withdrawn, 0, "invariant 9");
            }
            if new.withdrawn != old.withdrawn {
                assert!(old.pending_settlement.is_none(), "invariant 25");
            }
        }
        for (old, new) in before.entries.iter().zip(&after.entries) {
            let ended = matches!(
                old.state,
                EntryState::Executed | EntryState::Cancelled | EntryState::Voided
            );
            assert!(!ended || old == new, "invariant 7");
            let paid = new.state == EntryState::Executed && old.state != EntryState::Executed;
            if paid && (*step.act == Act::Execute || new.kind == EntryKind::Scheduled) {
                assert!(after.now >= new.not_before, "invariant 7");
            }
        }
        match step.act {
            Act::Fund(pool) => {
                let goal_by = before.pools[*pool].goal_by;
                assert!(
                    goal_by.is_none_or(|goal_by| before.now < goal_by),
                    "invariant 5"
                );
            }
            Act::Decline(index) => {
                let pool = &before.pools[*index];
                assert!(
                    pool.settlement_requested && pool.pending_settlement.is_none(),
                    "a decline needs a request and no pending settlement"
                );
                let mut declined = before.pools.clone();
                declined[*index].settlement_requested = false;
                assert!(
                    after.pools == declined
                        && before.awards == after.awards
                        && before.entries == after.entries
                        && before.contributions == after.contributions
                        && before.balance == after.balance,
                    "invariant 14"
                );
            }
            Act::Settle(proposal) => {
                let Proposal {
                    pool,
                    actions,
                    proposed_at,
                    ..
                } = &self.proposals[*proposal];
                let executable_at = proposed_at + NOTICE;
                assert!(
                    after.now >= executable_at
                        && after.now < executable_at + SETTLEMENT_EXECUTE_WINDOW,
                    "invariant 14"
                );
                // Awards made before the call are those made before the
                // proposal: only a settlement makes one under a reserved id.
                let earlier = &self.awards[..before.awards.len()];
                for action in actions.iter() {
                    if let SettlementAction::Award(id, ..) = action {
                        assert!(
                            awards::is_settlement_award_id(&id)
                                && !earlier.contains(&(*pool, id.clone())),
                            "invariant 7"
                        );
                    }
                }
            }
            Act::Expire(proposal) => {
                let Proposal { pool, id, .. } = &self.proposals[*proposal];
                let executable_at = self.proposals[*proposal].proposed_at + NOTICE;
                assert!(
                    after.now >= executable_at + SETTLEMENT_EXECUTE_WINDOW,
                    "an expiry waits out the execution window"
                );
                let mut expired = before.pools.clone();
                if expired[*pool].pending_settlement.as_ref() == Some(id) {
                    expired[*pool].pending_settlement = None;
                }
                assert!(
                    after.pools == expired
                        && before.awards == after.awards
                        && before.entries == after.entries
                        && before.contributions == after.contributions
                        && before.balance == after.balance,
                    "an expiry moves no money and only clears its pending settlement"
                );
            }
            Act::Release(index) => {
                // A cosign release opens an entry awaiting the Resolver,
                // which a pending settlement couldn't name.
                let pool = &before.pools[*index];
                assert!(
                    !pool.cosign || pool.pending_settlement.is_none(),
                    "invariant 25"
                );
            }
            Act::Allocate(index, recipient, by_manager) => {
                let pool = &before.pools[*index];
                assert!(pool.goal.is_none() || pool.goal_met(), "invariant 5");
                assert!(!self.refused(pool, recipient, true), "invariant 11");
                assert_eq!(
                    after.pools[*index].manager_allocated,
                    pool.manager_allocated + by_manager,
                    "invariant 4"
                );
            }
            _ => {}
        }
    }

    fn check_events(&self, step: &Step) {
        let (before, after) = (step.before, step.after);
        let pool_address = ScAddress::from(&self.fixture.pool);
        let token = ScAddress::from(&self.fixture.usdc.address());
        let fee_account = ScAddress::from(&self.fixture.fee_account);
        let awards = after.awards.len();
        let mut payouts = Payouts {
            released: vec![0; awards],
            unpaid: vec![0; awards],
            deferred: vec![0; awards],
            claimed: vec![0; awards],
            ..Payouts::default()
        };
        for event in step.events {
            let ContractEventBody::V0(body) = &event.body;
            let emitter = event.contract_id.clone().map(ScAddress::Contract);
            assert!(
                emitter == Some(pool_address.clone()) || emitter == Some(token.clone()),
                "invariant 21"
            );
            let name = symbol(&body.topics[0]);
            if emitter == Some(token.clone()) {
                if name == "transfer" && address(&body.topics[1]) == pool_address {
                    let to = address(&body.topics[2]);
                    let (amount, id) = match &body.data {
                        ScVal::I128(_) => (int(&body.data), None),
                        data => (
                            int(field(data, "amount")),
                            muxed_id(field(data, "to_muxed_id")),
                        ),
                    };
                    payouts.transfers_out += 1;
                    if to == fee_account {
                        payouts.fees_paid += amount;
                    } else {
                        payouts.paid.push(Flow { to, id, amount });
                    }
                }
                continue;
            }
            assert!(
                !events_v1_8_0::TOPICS.contains(&name.as_str()),
                "invariant 20"
            );
            match name.as_str() {
                "fee_deferred" => payouts.fees_deferred += int(field(&body.data, "amount")),
                "fees_swept" => payouts.fees_swept += int(field(&body.data, "amount")),
                _ => {}
            }
            let Some(pid) = body
                .topics
                .get(1)
                .filter(|_| name != "fees_swept" && name != "fee_deferred")
            else {
                continue;
            };
            let pool = self.pool_index(&bytes(pid));
            self.read_event(step, &mut payouts, pool, &name, &body.data);
        }
        for (award, record) in after.awards.iter().enumerate() {
            let old = before.awards.get(award);
            let held = old.map_or(0, |old| old.held);
            let released = old.map_or(0, |old| old.released);
            assert_eq!(
                record.held - held,
                payouts.deferred[award] - payouts.claimed[award],
                "invariant 12"
            );
            assert_eq!(
                payouts.deferred[award], payouts.unpaid[award],
                "invariant 19"
            );
            assert_eq!(
                record.released - released,
                payouts.released[award],
                "invariant 19"
            );
        }
        // Nobody here is at a trustline limit, so in a call that lands every
        // transfer the pool tries, to a payee, a funder, an owner or the fee
        // account, is one the token accepts: the token is asked first.
        assert_eq!(step.tried.len(), payouts.transfers_out, "invariant 23");
        for flow in payouts.expected {
            let matched = payouts.paid.iter().position(|paid| *paid == flow);
            payouts.paid.remove(matched.expect("invariant 19"));
        }
        assert!(payouts.paid.is_empty(), "invariant 6");
        assert_eq!(
            payouts.fees_paid,
            payouts.fees + before.fee_owed - after.fee_owed,
            "invariant 6"
        );
        assert_eq!(
            payouts.fees_deferred - payouts.fees_swept,
            after.fee_owed - before.fee_owed,
            "every fee owed is announced by fee_deferred"
        );
    }

    fn read_event(
        &self,
        step: &Step,
        payouts: &mut Payouts,
        pool: usize,
        name: &str,
        data: &ScVal,
    ) {
        let after = step.after;
        let record = &after.pools[pool];
        let owner = ScAddress::from(&record.owner);
        match name {
            "awarded" => {
                let fields = items(data);
                self.read_payout(step, payouts, pool, &fields[0], &fields[1..]);
            }
            "released" | "executed" => {
                let fields = items(data);
                self.read_payout(step, payouts, pool, &fields[0], &fields[2..]);
            }
            "claimed" => {
                let fields = items(data);
                let award = self.award_index(pool, &bytes(&fields[0]));
                assert!(*step.act == Act::Claim, "invariant 12");
                let paid = int(&fields[3]);
                payouts.claimed[award] += paid;
                payouts.expected.push(Flow {
                    to: address(&fields[1]),
                    id: muxed_id(&fields[2]),
                    amount: paid,
                });
            }
            "payment_deferred" => {
                let award = self.award_index(pool, &bytes(field(data, "award")));
                payouts.deferred[award] += int(field(data, "held"));
            }
            "funded" => {
                let (amount, fee) = (int(field(data, "amount")), int(field(data, "fee")));
                let charged = match record.fee_mode {
                    FeeMode::OnTop => fee_of(record, amount),
                    FeeMode::FromRelease => 0,
                };
                assert_eq!(fee, charged, "invariant 13");
                payouts.fees += fee;
            }
            "withdrawn" => {
                // What is left covers every open backer contribution, so a
                // cancel now would refund each in full.
                let unallocated = record.owner_funded + record.backer_funded
                    - record.withdrawn
                    - record.allocated;
                assert!(unallocated >= record.backer_funded, "invariant 24");
                payouts.expected.push(Flow {
                    to: owner,
                    id: None,
                    amount: int(field(data, "amount")),
                });
            }
            "contribution_withdrawn" => payouts.expected.push(Flow {
                to: address(field(data, "from")),
                id: None,
                amount: int(field(data, "amount")),
            }),
            "refunded" => {
                let fields = items(data);
                let (from, id, paid) = (address(&fields[0]), bytes(&fields[1]), int(&fields[2]));
                let contribution = self
                    .contributions
                    .iter()
                    .position(|(of, by, contribution)| {
                        *of == pool && ScAddress::from(by) == from && contribution.to_array() == id
                    })
                    .unwrap();
                let amount = after.contributions[contribution].amount;
                assert_eq!(
                    paid,
                    amount * record.refundable / record.backer_funded,
                    "invariant 15"
                );
                assert_eq!(
                    step.before.contributions[contribution].refunded, None,
                    "invariant 15"
                );
                if paid > 0 {
                    payouts.expected.push(Flow {
                        to: from,
                        id: None,
                        amount: paid,
                    });
                }
            }
            "cancelled" => {
                let unallocated = record.unallocated().unwrap();
                let refundable = int(field(data, "refundable"));
                assert_eq!(
                    refundable,
                    unallocated.min(record.backer_funded),
                    "invariant 15"
                );
                assert_eq!(
                    int(field(data, "residual")),
                    unallocated - refundable,
                    "invariant 15"
                );
                let reason = symbol(&items(field(data, "reason"))[0]);
                if record.locked {
                    assert!(
                        reason == "LongStop" || reason == "Settlement",
                        "invariant 9"
                    );
                }
                let paid = int(field(data, "residual_paid"));
                if paid > 0 {
                    payouts.expected.push(Flow {
                        to: owner,
                        id: None,
                        amount: paid,
                    });
                }
            }
            "residual_claimed" => payouts.expected.push(Flow {
                to: owner,
                id: None,
                amount: int(field(data, "paid")),
            }),
            _ => {}
        }
    }

    // Reads a payout event's award id and its fields from `to` on: to,
    // to_muxed_id, released, fee, paid.
    fn read_payout(
        &self,
        step: &Step,
        payouts: &mut Payouts,
        pool: usize,
        award: &ScVal,
        fields: &[ScVal],
    ) {
        let award = self.award_index(pool, &bytes(award));
        let record = &step.after.awards[award];
        let terms = &step.after.pools[pool];
        let (to, id) = (address(&fields[0]), muxed_id(&fields[1]));
        let offset = fields.len() - 3;
        let (gross, fee, paid) = (
            int(&fields[offset]),
            int(&fields[offset + 1]),
            int(&fields[offset + 2]),
        );
        assert!(
            to == ScAddress::from(&record.recipient.address()) && id == record.recipient.id(),
            "invariant 6"
        );
        let charged = match terms.fee_mode {
            FeeMode::FromRelease => fee_of(terms, gross),
            FeeMode::OnTop => 0,
        };
        assert_eq!(fee, charged, "invariant 13");
        assert!(paid == 0 || paid == gross - fee, "invariant 19");
        if let Act::ApproveRelease(_) | Act::Settle(_) = step.act {
            assert!(
                record.recipient.address() != self.resolver(),
                "invariant 14"
            );
        }
        if let Act::Settle(proposal) = step.act {
            assert!(
                step.after.now >= self.proposals[*proposal].proposed_at + NOTICE,
                "invariant 14"
            );
            let before = &step.before.pools[pool];
            if step.before.awards.get(award).is_none() {
                assert!(before.goal.is_none() || before.goal_met(), "invariant 5");
                assert!(
                    !self.refused(before, &record.recipient, false),
                    "invariant 11"
                );
            }
        }
        payouts.released[award] += gross;
        payouts.unpaid[award] += gross - fee - paid;
        payouts.fees += fee;
        if paid > 0 {
            payouts.expected.push(Flow {
                to,
                id,
                amount: paid,
            });
        }
    }

    fn check_books(&self, snapshot: &Snapshot) {
        let mut liabilities = 0;
        for (index, pool) in snapshot.pools.iter().enumerate() {
            let records: Vec<(&Address, &Contribution)> = self
                .contributions
                .iter()
                .zip(&snapshot.contributions)
                .filter(|((of, _, _), _)| *of == index)
                .map(|((_, from, _), record)| (from, record))
                .collect();
            let credited: i128 = records.iter().map(|(_, record)| record.amount).sum();
            let by_owner: i128 = records
                .iter()
                .filter(|(from, _)| **from == pool.owner)
                .map(|(_, record)| record.amount)
                .sum();
            let refunded: i128 = records
                .iter()
                .filter_map(|(_, record)| record.refunded)
                .sum();
            let withdrawn_back = credited - by_owner - pool.backer_funded;
            let funded = pool.owner_funded + pool.backer_funded - pool.withdrawn;
            assert_eq!(pool.owner_funded, by_owner);
            assert!(pool.allocated <= funded, "invariant 2");
            assert!(
                pool.manager_allocated <= pool.manager_allowance,
                "invariant 4"
            );
            let awards: Vec<&Award> = self
                .awards
                .iter()
                .zip(&snapshot.awards)
                .enumerate()
                .filter(|(_, ((of, _), _))| *of == index)
                .map(|(award, (_, record))| self.check_award(snapshot, award, record))
                .collect();
            let held: i128 = awards.iter().map(|award| award.held).sum();
            assert_eq!(
                pool.allocated,
                awards.iter().map(|award| award.amount).sum::<i128>()
            );
            assert_eq!(
                pool.released,
                awards.iter().map(|award| award.released).sum::<i128>()
            );
            let (liability, residual_paid) = match pool.status {
                PoolStatus::Open => {
                    assert_eq!(refunded, withdrawn_back);
                    (funded - pool.released + held, 0)
                }
                PoolStatus::Cancelled => {
                    let refunds = refunded - withdrawn_back;
                    let residual = funded - pool.allocated - pool.refundable;
                    assert!(refunds <= pool.refundable, "invariant 15");
                    (
                        pool.refundable - refunds + pool.residual_held + held,
                        residual - pool.residual_held,
                    )
                }
            };
            let paid_out = pool.withdrawn + pool.released - held + refunded + residual_paid;
            assert!(paid_out + held <= credited, "invariant 1");
            liabilities += liability;
        }
        let surplus = snapshot.balance - liabilities - snapshot.fee_owed;
        let contributions = i128::try_from(self.contributions.len()).unwrap();
        assert!(surplus >= 0, "invariant 8");
        assert!(
            surplus <= contributions,
            "only refund rounding stays behind"
        );
    }

    fn check_award<'a>(&self, snapshot: &Snapshot, award: usize, record: &'a Award) -> &'a Award {
        assert!(
            record.released + record.scheduled <= record.amount,
            "invariant 3"
        );
        assert!(0 <= record.held && record.held <= record.released);
        let open: i128 = self
            .entries
            .iter()
            .zip(&snapshot.entries)
            .filter(|((_, of, _), entry)| {
                *of == award && matches!(entry.state, EntryState::Pending | EntryState::Disputed)
            })
            .map(|(_, entry)| entry.amount)
            .sum();
        assert_eq!(record.scheduled, open);
        if !record.due.is_empty() {
            let due: Vec<DueItem> = record.due.iter().collect();
            assert_eq!(
                due.iter().map(|item| item.amount).sum::<i128>(),
                record.amount
            );
            assert!(due.iter().all(|item| item.amount > 0));
            assert!(due.windows(2).all(|pair| pair[0].due_at < pair[1].due_at));
        }
        record
    }

    // From the latest long stop, calls that need no signature must cancel
    // every pool and refund every backer.
    fn wind_down(&mut self) {
        let snapshot = self.snapshot();
        let Some(end) = snapshot.pools.iter().map(Pool::long_stop).max() else {
            return;
        };
        let end = (end + MAX_REVIEW).max(snapshot.stopped_until);
        self.set_time(self.now().max(end));
        self.env().set_auths(&[]);
        for entry in 0..self.entries.len() {
            let record = self.snapshot().entries[entry].clone();
            let (pid, award, release) = self.entry_ids(entry);
            let void = record.state == EntryState::Disputed
                || (record.state == EntryState::Pending
                    && record.kind == EntryKind::AwaitingApproval);
            let result = if void {
                self.step(true, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_cancel_scheduled(&pid, &award, &release))
                })
            } else if record.state == EntryState::Pending {
                self.step(true, Act::Execute, Vec::new(), |fixture| {
                    outcome(fixture.client.try_execute(&pid, &award, &release))
                })
            } else {
                Ok(())
            };
            assert_eq!(result, Ok(()), "invariant 16");
        }
        for award in 0..self.awards.len() {
            let snapshot = self.snapshot();
            let open = snapshot.pools[self.awards[award].0].status == PoolStatus::Open;
            if open && snapshot.awards[award].releasable().unwrap() > 0 {
                let (pid, id) = self.award_ids(award);
                let result = self.step(true, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_expire(&pid, &id))
                });
                assert_eq!(result, Ok(()), "invariant 16");
            }
        }
        for pool in 0..self.pools.len() {
            let pid = self.pools[pool].pid.clone();
            if self.snapshot().pools[pool].status == PoolStatus::Open {
                let result = self.step(true, Act::Other, Vec::new(), |fixture| {
                    outcome(fixture.client.try_cancel(&pid))
                });
                assert_eq!(result, Ok(()), "invariant 16");
            }
            self.refund_all(pool);
        }
        // A backer the issuer deauthorized is left open, with no transfer
        // tried, and takes its refund once the issuer restores it; nobody with
        // a role is needed either way.
        self.env().mock_all_auths();
        for holder in self.breakable() {
            self.fixture.reauthorize(&holder);
        }
        self.env().set_auths(&[]);
        for pool in 0..self.pools.len() {
            self.refund_all(pool);
        }
        let snapshot = self.snapshot();
        for ((pool, from, _), record) in self.contributions.iter().zip(&snapshot.contributions) {
            assert_eq!(
                snapshot.pools[*pool].status,
                PoolStatus::Cancelled,
                "invariant 16"
            );
            if *from != self.pools[*pool].owner {
                assert!(record.refunded.is_some(), "invariant 16");
            }
        }
    }

    fn refund_all(&mut self, pool: usize) {
        let pid = self.pools[pool].pid.clone();
        let refunds: Vec<RefundItem> = self
            .contributions
            .iter()
            .filter(|(of, _, _)| *of == pool)
            .map(|(_, from, contribution)| RefundItem {
                from: from.clone(),
                contribution: contribution.clone(),
            })
            .collect();
        for batch in refunds.chunks(MAX_BATCH as usize) {
            let items = HostVec::from_slice(self.env(), batch);
            let result = self.step(true, Act::Other, Vec::new(), |fixture| {
                outcome(fixture.client.try_refund(&pid, &items))
            });
            assert_eq!(result, Ok(()), "invariant 16");
        }
    }
}

/// Runs `cases` random call sequences, each on a fresh unpaused fixture, and
/// checks every invariant after every call. `end_of_case` sees the fixture once
/// the sequence has wound every pool down.
pub fn check_random_call_sequences(
    cases: u32,
    fixture: impl Fn() -> Fixture,
    end_of_case: impl Fn(&Fixture),
) {
    let mut config = Config {
        failure_persistence: None,
        ..Config::default()
    };
    if std::env::var_os("PROPTEST_CASES").is_none() {
        config.cases = cases;
    }
    let cases = (
        prop::collection::vec(kind(), 1..=3),
        prop::collection::vec(op(), STEPS / 2..=STEPS),
        prop::bool::weighted(0.75),
        prop::sample::select(vec![MIN_TIMELOCK, MIN_TIMELOCK, 14 * DAY]),
    );
    let outcome = TestRunner::new(config).run(&cases, |(kinds, ops, guarded, timelock)| {
        let mut world = World::new(fixture(), &kinds, guarded, timelock);
        for op in &ops {
            world.apply(op);
        }
        world.wind_down();
        end_of_case(&world.fixture);
        Ok(())
    });
    if let Err(error) = outcome {
        panic!("{error}");
    }
}
