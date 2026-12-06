// SPDX-License-Identifier: MIT
use std::vec::Vec as StdVec;

use boundless_pool::errors::PoolError;
use boundless_pool::limits::{DAY, MIN_TIMELOCK, PRE_INIT_TIMELOCK};
use boundless_pool::testutils::fixtures::{account, windows, Fixture, SETTLE_BY};
use boundless_pool::types::{
    AdminProposal, Award, AwardItem, ConfigView, Contribution, DueItem, Ground, Pool, PoolTerms,
    PoolWindows, ReleaseEntry, Settlement, SettlementAction, StopState, TimelockChange, TokenInfo,
    UpgradeProposal,
};
use soroban_sdk::testutils::Ledger as _;
use soroban_sdk::xdr::ScVal;
use soroban_sdk::{vec, Address, BytesN, Executable, IntoVal, String, Symbol};

use crate::ceremony::refusal;
use crate::entries;
use crate::mainnet::{next_wasm, release_wasm, Replay, POOL_LABEL};

const NEXT_LABEL: &str = "3.3.1";

/// Pool v1 state of every kind pool v1 stores, and the ids that read it.
struct State {
    pools: StdVec<BytesN<32>>,
    awards: StdVec<(BytesN<32>, BytesN<32>)>,
    contributions: StdVec<(BytesN<32>, Address, BytesN<32>)>,
    releases: StdVec<(BytesN<32>, BytesN<32>, BytesN<32>)>,
    settlements: StdVec<(BytesN<32>, BytesN<32>)>,
    granted: (Address, BytesN<32>),
}

#[derive(Debug, PartialEq)]
struct Reads {
    config: ConfigView,
    admin_pending: Option<AdminProposal>,
    stop: Option<StopState>,
    timelock: u64,
    timelock_pending: Option<TimelockChange>,
    upgrade_proposal: Option<UpgradeProposal>,
    token: Option<TokenInfo>,
    fee_owed: i128,
    pools: StdVec<Option<Pool>>,
    awards: StdVec<Option<Award>>,
    contributions: StdVec<Option<Contribution>>,
    releases: StdVec<Option<ReleaseEntry>>,
    settlements: StdVec<Option<Settlement>>,
}

fn next_windows() -> PoolWindows {
    PoolWindows {
        settle_grace: 21 * DAY,
        ..windows()
    }
}

impl Reads {
    fn assert_every_entry_found(&self) {
        assert!(self.admin_pending.is_some() && self.stop.is_some());
        assert!(self.timelock_pending.is_some() && self.token.is_some());
        assert!(self.fee_owed > 0);
        assert!(self.pools.iter().all(Option::is_some));
        assert!(self.awards.iter().all(Option::is_some));
        assert!(self.contributions.iter().all(Option::is_some));
        assert!(self.releases.iter().all(Option::is_some));
        assert!(self.settlements.iter().all(Option::is_some));
    }
}

/// The fields of the stored `Config` entry.
fn config_fields(replay: &Replay) -> usize {
    let config = entries::of(&replay.env, &replay.events)
        .into_iter()
        .find(|((_, key), _)| entries::name(key) == "Config")
        .map(|(_, val)| val);
    match config {
        Some(ScVal::Map(Some(fields))) => fields.len(),
        other => panic!("unexpected Config entry {other:?}"),
    }
}

impl State {
    fn create(replay: &Replay, fixture: &Fixture) -> State {
        let env = &fixture.env;
        let client = &fixture.client;
        let admin = &fixture.admin;
        let now = replay.now();
        let owner = fixture.holder(10_000);
        let backer = fixture.holder(10_000);

        let grant = fixture.create(
            &owner,
            &PoolTerms {
                review_secs: 14 * DAY,
                ..fixture.terms()
            },
        );
        let owner_funds = fixture.fund(&grant, &owner, 5_000);
        let backer_funds = fixture.fund(&grant, &backer, 1_000);
        let milestones = AwardItem {
            due: vec![
                env,
                DueItem {
                    amount: 1_000,
                    due_at: now + 10 * DAY,
                },
                DueItem {
                    amount: 1_000,
                    due_at: now + 20 * DAY,
                },
            ],
            ..fixture.item(&fixture.holder(0), 2_000)
        };
        let open = fixture.item(&fixture.holder(0), 1_000);
        fixture.award(&owner, &grant, [milestones.clone(), open.clone()]);
        let scheduled = fixture.hash();
        client.schedule(
            &owner,
            &grant,
            &milestones.award,
            &scheduled,
            &500,
            &(now + DAY),
        );
        let requested = fixture.hash();
        client.request_payment(&grant, &open.award, &requested, &400);

        let locked = fixture.create(
            &owner,
            &PoolTerms {
                locked: true,
                ..fixture.terms()
            },
        );
        let locked_funds = fixture.fund(&locked, &owner, 1_000);
        client.request_settlement(&locked);
        let actions = fixture.actions([SettlementAction::Cancel]);
        let settlement = fixture.propose_settlement(&locked, &Ground::OwnerRequest, &actions);

        let granted = fixture.hash();
        client.grant_fee(
            &fixture.fee_authority,
            &owner,
            &granted,
            &100,
            &(now + 30 * DAY),
        );
        client.propose_admin(admin, &fixture.account());
        client.stop(admin, &(now + DAY));
        client.lift_stop(admin);
        client.set_timelock(admin, &(MIN_TIMELOCK + DAY));
        client.set_timelock(admin, &MIN_TIMELOCK);

        State {
            pools: std::vec![grant.clone(), locked.clone()],
            awards: std::vec![
                (grant.clone(), milestones.award.clone()),
                (grant.clone(), open.award.clone()),
            ],
            contributions: std::vec![
                (grant.clone(), owner.clone(), owner_funds),
                (grant.clone(), backer, backer_funds),
                (locked.clone(), owner.clone(), locked_funds),
            ],
            releases: std::vec![
                (grant.clone(), milestones.award, scheduled),
                (grant, open.award, requested),
            ],
            settlements: std::vec![(locked, settlement)],
            granted: (owner, granted),
        }
    }

    fn read(&self, fixture: &Fixture) -> Reads {
        let client = &fixture.client;
        Reads {
            config: client.config(),
            admin_pending: client.admin_pending(),
            stop: client.stop_state(),
            timelock: client.timelock(),
            timelock_pending: client.timelock_pending(),
            upgrade_proposal: client.upgrade_proposal(),
            token: client.token_info(&fixture.usdc.address()),
            fee_owed: client.fee_owed(&fixture.usdc.address()),
            pools: self.pools.iter().map(|pid| client.get_pool(pid)).collect(),
            awards: self
                .awards
                .iter()
                .map(|(pid, award)| client.get_award(pid, award))
                .collect(),
            contributions: self
                .contributions
                .iter()
                .map(|(pid, from, id)| client.get_contribution(pid, from, id))
                .collect(),
            releases: self
                .releases
                .iter()
                .map(|(pid, award, release)| client.get_release(pid, award, release))
                .collect(),
            settlements: self
                .settlements
                .iter()
                .map(|(pid, settlement)| client.get_settlement(pid, settlement))
                .collect(),
        }
    }
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn before_init_pool_v1_upgrades_on_the_stored_admin_and_the_pre_init_timelock() {
    let (replay, _) = Replay::upgraded();
    let env = &replay.env;
    let pool = replay.pool();
    let next = env.deployer().upload_contract_wasm(next_wasm().as_slice());
    let label = String::from_str(env, NEXT_LABEL);

    assert_eq!(
        refusal(pool.try_propose_upgrade(&account(env), &next, &label)),
        PoolError::Unauthorized
    );
    replay.signed(
        &replay.admin,
        &replay.events,
        "propose_upgrade",
        (replay.admin.clone(), next.clone(), label.clone()),
        || pool.propose_upgrade(&replay.admin, &next, &label),
    );
    let proposal = pool.upgrade_proposal().unwrap();
    assert_eq!(proposal.executable_at, replay.now() + PRE_INIT_TIMELOCK);
    replay.go_to_time(proposal.executable_at - 1);
    assert_eq!(
        refusal(pool.try_apply_upgrade(&replay.admin)),
        PoolError::TooEarly
    );
    replay.go_to_time(proposal.executable_at);
    replay.signed(
        &replay.admin,
        &replay.events,
        "apply_upgrade",
        (replay.admin.clone(),),
        || pool.apply_upgrade(&replay.admin),
    );

    assert_eq!(replay.events.executable(), Some(Executable::Wasm(next)));
    replay.init();
    assert_eq!(pool.config().admin, replay.admin);
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn pool_v1_state_reads_under_the_next_version_which_can_still_upgrade() {
    let (replay, _) = Replay::initialized();
    replay.unpause();
    let env = &replay.env;
    let fixture = replay.fixture();
    let client = &fixture.client;
    let state = State::create(&replay, &fixture);
    let at = replay.now();
    let before = state.read(&fixture);
    before.assert_every_entry_found();
    assert_eq!(config_fields(&replay), 2);
    let next = env.deployer().upload_contract_wasm(next_wasm().as_slice());

    replay.upgrade_through_pool(&replay.admin, &next, NEXT_LABEL);

    assert_eq!(replay.events.executable(), Some(Executable::Wasm(next)));
    let now = replay.now();
    // Some reads depend on the time, so both reads are taken at the same one.
    env.ledger().set_timestamp(at);
    assert_eq!(state.read(&fixture), before);
    env.ledger().set_timestamp(now);

    let (owner, granted) = &state.granted;
    let terms = PoolTerms {
        fee_bps: 100,
        windows: next_windows(),
        ..fixture.terms()
    };
    fixture.client.create_pool(owner, granted, &terms);
    let (pid, award, release) = &state.releases[0];
    client.execute(pid, award, release);
    assert_eq!(client.get_award(pid, award).unwrap().released, 500);

    let admin = replay.admin.clone();
    let mark = Symbol::new(env, "mark_upgraded");
    env.invoke_contract::<()>(&replay.events, &mark, vec![env, admin.into_val(env)]);
    let upgraded_at = Symbol::new(env, "upgraded_at");
    let marked: Option<u64> = env.invoke_contract(&replay.events, &upgraded_at, vec![env]);
    assert_eq!(marked, Some(now));
    assert_eq!(config_fields(&replay), 3);
    assert_eq!(client.config(), before.config);

    let release = env
        .deployer()
        .upload_contract_wasm(release_wasm().as_slice());
    replay.upgrade_through_pool(&admin, &release, POOL_LABEL);
    assert_eq!(replay.events.executable(), Some(Executable::Wasm(release)));
    assert_eq!(client.config(), before.config);
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn a_live_pool_keeps_its_windows_when_the_next_version_tightens_their_bounds() {
    let (replay, _) = Replay::initialized();
    replay.unpause();
    let env = &replay.env;
    let fixture = replay.fixture();
    let client = &fixture.client;
    let owner = fixture.holder(10_000);
    let terms = fixture.terms();
    let pid = fixture.create(&owner, &terms);
    fixture.fund(&pid, &owner, 1_000);
    let next = env.deployer().upload_contract_wasm(next_wasm().as_slice());

    replay.upgrade_through_pool(&replay.admin, &next, NEXT_LABEL);

    assert_eq!(client.get_pool(&pid).unwrap().windows, windows());
    assert_eq!(
        refusal(client.try_create_pool(&owner, &fixture.hash(), &terms)),
        PoolError::InvalidArgument
    );
    let tightened = PoolTerms {
        windows: next_windows(),
        ..terms
    };
    client.create_pool(&owner, &fixture.hash(), &tightened);

    let actions = fixture.actions([SettlementAction::Cancel]);
    let actions_hash = fixture.actions_hash(&actions);
    let grace_end = SETTLE_BY + windows().settle_grace;
    replay.go_to_time(grace_end - 1);
    assert_eq!(
        refusal(client.try_propose_settlement(
            &fixture.resolver,
            &pid,
            &fixture.hash(),
            &Ground::Overdue,
            &actions_hash
        )),
        PoolError::SettlementNotAllowed
    );
    replay.go_to_time(grace_end);
    client.propose_settlement(
        &fixture.resolver,
        &pid,
        &fixture.hash(),
        &Ground::Overdue,
        &actions_hash,
    );
}
