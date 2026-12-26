// SPDX-License-Identifier: MIT
//! Fresh instances of earlier releases, upgraded in place to this build
//! through their own `propose_upgrade` and `apply_upgrade`, as the testnet pool
//! is: 3.1.0 with pools of every kind (TEST-PLAN R13), 3.2.0 with grant pools
//! under a pending settlement (R14), 3.2.1 with a pool at the default fee
//! before one above it (R15), and 3.3.0 with an award under a reserved id, a
//! settlement and an admin rotation that predate 3.4.0 (R16), and 3.4.0 with a
//! guardian, a stop behind it and the 7-day timelock it could not go under (R17).

use std::vec::Vec as StdVec;

use boundless_pool::errors::PoolError;
use boundless_pool::limits::{
    DAY, MIN_GUARDIAN_CHANGE_DELAY, MIN_STOP_GAP, MIN_TIMELOCK, SETTLEMENT_EXECUTE_WINDOW,
};
use boundless_pool::testutils::fixtures::{
    contract_error, plain, windows, Fixture, DEFAULT_FEE_BPS, GOAL_BY, SETTLE_BY,
};
use boundless_pool::types::{
    Award, AwardItem, ConfigView, Contribution, FeeMode, Ground, GuardianPending, Pool, PoolConfig,
    PoolTerms, RefundItem, Settlement, SettlementAction, SettlementState,
};
use soroban_sdk::{vec, Address, BytesN, Executable, String, Vec};

use crate::mainnet::{release_wasm, released_wasm, POOL_LABEL};

struct Pools {
    grant: BytesN<32>,
    prize: BytesN<32>,
    crowdfund: BytesN<32>,
    plain: BytesN<32>,
    award: (BytesN<32>, BytesN<32>),
    backers: StdVec<(BytesN<32>, Address, BytesN<32>)>,
}

#[derive(Debug, PartialEq)]
struct Reads {
    pools: StdVec<Option<Pool>>,
    award: Option<Award>,
    contributions: StdVec<Option<Contribution>>,
    balance: i128,
}

impl Pools {
    fn create(fixture: &Fixture) -> Pools {
        fixture.accept_fees();
        let owner = fixture.holder(10_000);
        let grant = fixture.create(&owner, &fixture.terms());
        let prize = fixture.create(
            &owner,
            &PoolTerms {
                locked: true,
                ..fixture.terms()
            },
        );
        let crowdfund = fixture.create(
            &owner,
            &PoolTerms {
                fee_mode: FeeMode::OnTop,
                ..fixture.goal_terms(5_000)
            },
        );
        let plain = fixture.create(&owner, &fixture.terms());
        for pid in [&grant, &prize, &crowdfund, &plain] {
            fixture.fund(pid, &owner, 1_000);
        }
        let mut backers = StdVec::new();
        for (pid, amount) in [
            (&grant, 1_000),
            (&grant, 1),
            (&prize, 500),
            (&crowdfund, 3_000),
        ] {
            let backer = fixture.holder(amount * 2);
            let contribution = fixture.fund(pid, &backer, amount);
            backers.push((pid.clone(), backer, contribution));
        }
        let item = fixture.item(&fixture.holder(0), 200);
        fixture.award(&owner, &grant, [item.clone()]);
        Pools {
            award: (grant.clone(), item.award),
            grant,
            prize,
            crowdfund,
            plain,
            backers,
        }
    }

    fn read(&self, fixture: &Fixture) -> Reads {
        let client = &fixture.client;
        let (pid, award) = &self.award;
        Reads {
            pools: [&self.grant, &self.prize, &self.crowdfund, &self.plain]
                .iter()
                .map(|pid| client.get_pool(pid))
                .collect(),
            award: client.get_award(pid, award),
            contributions: self
                .backers
                .iter()
                .map(|(pid, from, id)| client.get_contribution(pid, from, id))
                .collect(),
            balance: fixture.balance(&fixture.pool),
        }
    }

    fn refund_backers(&self, fixture: &Fixture, pid: &BytesN<32>) {
        let mut items = vec![&fixture.env];
        for (of, from, contribution) in &self.backers {
            if of == pid {
                items.push_back(RefundItem {
                    from: from.clone(),
                    contribution: contribution.clone(),
                });
            }
        }
        fixture.client.refund(pid, &items);
    }
}

fn withdraw_refusal(fixture: &Fixture, pid: &BytesN<32>, amount: i128) -> PoolError {
    contract_error(fixture.client.try_withdraw(pid, &amount))
}

/// The shortest timelock releases up to 3.4.0 accept.
const PREVIOUS_MIN_TIMELOCK: u64 = 7 * DAY;

/// Deploys `version` fresh with the fixtures' roles, unpaused.
fn deploy(fixture: &Fixture, version: &str) {
    let env = &fixture.env;
    let config = PoolConfig {
        timelock_secs: PREVIOUS_MIN_TIMELOCK,
        ..fixture.config()
    };
    env.register_at(&fixture.pool, released_wasm(version).as_slice(), (config,));
    fixture.client.unpause(&fixture.admin);
    assert_eq!(fixture.client.version(), String::from_str(env, version));
}

/// Proposes the release through the instance's own `propose_upgrade`.
fn propose_release(fixture: &Fixture) -> BytesN<32> {
    let release = fixture
        .env
        .deployer()
        .upload_contract_wasm(release_wasm().as_slice());
    let label = String::from_str(&fixture.env, POOL_LABEL);
    fixture
        .client
        .propose_upgrade(&fixture.admin, &release, &label);
    release
}

/// Applies the proposed release once the timelock has passed.
fn apply_release(fixture: &Fixture, release: BytesN<32>) {
    let client = &fixture.client;
    fixture.set_time(client.upgrade_proposal().unwrap().executable_at);
    client.apply_upgrade(&fixture.admin);
    assert_eq!(fixture.pool.executable(), Some(Executable::Wasm(release)));
    assert_eq!(client.version(), String::from_str(&fixture.env, POOL_LABEL));
}

/// Proposes the release and applies it once the timelock has passed; returns
/// the time it applied at and the configuration read before.
fn upgrade_to_release(fixture: &Fixture) -> (u64, ConfigView) {
    let config = fixture.client.config();
    let release = propose_release(fixture);
    apply_release(fixture, release);
    (fixture.now(), config)
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn a_previous_release_upgrades_in_place_and_withdraws_what_backers_do_not_need() {
    let fixture = Fixture::unregistered();
    deploy(&fixture, "3.1.0");
    let client = &fixture.client;
    let pools = Pools::create(&fixture);
    client.withdraw(&pools.plain, &300);
    assert_eq!(
        withdraw_refusal(&fixture, &pools.grant, 1),
        PoolError::WrongState,
        "the previous release refuses any pool a backer paid into"
    );
    let before = pools.read(&fixture);

    let (at, config) = upgrade_to_release(&fixture);

    assert_eq!(pools.read(&fixture), before);
    assert_eq!(client.config(), config);
    fixture.assert_books();

    // The grant holds 2,001 from the owner and two backers, 200 of it awarded.
    assert_eq!(
        withdraw_refusal(&fixture, &pools.grant, 801),
        PoolError::InsufficientFunds
    );
    client.withdraw(&pools.grant, &800);
    assert_eq!(
        withdraw_refusal(&fixture, &pools.prize, 1),
        PoolError::WrongState
    );
    assert_eq!(
        withdraw_refusal(&fixture, &pools.crowdfund, 1_001),
        PoolError::InsufficientFunds
    );
    client.withdraw(&pools.crowdfund, &1_000);
    client.withdraw(&pools.plain, &700);
    fixture.assert_books();

    let (pid, award) = &pools.award;
    let owner = client.get_pool(pid).unwrap().owner;
    client.release(&owner, pid, award, &fixture.hash(), &200, &0);
    client.cancel(&pools.grant);
    pools.refund_backers(&fixture, &pools.grant);
    fixture.set_time(GOAL_BY.max(at));
    client.cancel(&pools.crowdfund);
    pools.refund_backers(&fixture, &pools.crowdfund);
    for (pid, from, id) in &pools.backers {
        if *pid != pools.prize {
            let record = client.get_contribution(pid, from, id).unwrap();
            assert_eq!(record.refunded, Some(record.amount));
        }
    }
    fixture.assert_books();
}

/// A grant pool of the owner's 1,000 and a co-funder's 1,000, past its grace,
/// where the Resolver proposes to award a builder 1,000 and then cancel.
struct Overdue {
    pid: BytesN<32>,
    cofunder: (Address, BytesN<32>),
    builder: Address,
    award: BytesN<32>,
    actions: Vec<SettlementAction>,
    settlement: Option<BytesN<32>>,
}

#[derive(Debug, PartialEq)]
struct OverdueReads {
    pool: Option<Pool>,
    settlement: Option<Settlement>,
    contribution: Option<Contribution>,
}

impl Overdue {
    fn fund(fixture: &Fixture, owner: &Address) -> Overdue {
        let pid = fixture.create(owner, &fixture.terms());
        fixture.fund(&pid, owner, 1_000);
        let cofunder = fixture.holder(1_025);
        let contribution = fixture.fund(&pid, &cofunder, 1_000);
        let builder = fixture.holder(0);
        // An ordinary id, as settlements used before 3.4.0 reserved one; the
        // settlement keeps it after the upgrade.
        let award = fixture.award_id();
        let actions = fixture.actions([
            SettlementAction::Award(award.clone(), plain(&builder), 1_000),
            SettlementAction::Cancel,
        ]);
        Overdue {
            pid,
            cofunder: (cofunder, contribution),
            builder,
            award,
            actions,
            settlement: None,
        }
    }

    fn propose(&mut self, fixture: &Fixture) {
        self.settlement =
            Some(fixture.propose_settlement(&self.pid, &Ground::Overdue, &self.actions));
    }

    fn read(&self, fixture: &Fixture) -> OverdueReads {
        let client = &fixture.client;
        let (from, contribution) = &self.cofunder;
        OverdueReads {
            pool: client.get_pool(&self.pid),
            settlement: client.get_settlement(&self.pid, self.settlement.as_ref().unwrap()),
            contribution: client.get_contribution(&self.pid, from, contribution),
        }
    }

    /// Executes the settlement and refunds the co-funder; returns what the
    /// builder and the co-funder were paid.
    fn settle(&self, fixture: &Fixture) -> (i128, i128) {
        let settlement = self.settlement.as_ref().unwrap();
        let executable_at = fixture
            .client
            .get_settlement(&self.pid, settlement)
            .unwrap()
            .executable_at;
        fixture.set_time(fixture.now().max(executable_at));
        fixture
            .client
            .execute_settlement(&fixture.resolver, &self.pid, settlement, &self.actions);
        fixture.track_award(&self.pid, &self.award);
        let (from, contribution) = &self.cofunder;
        let item = RefundItem {
            from: from.clone(),
            contribution: contribution.clone(),
        };
        fixture.client.refund(&self.pid, &vec![&fixture.env, item]);
        (fixture.balance(&self.builder), fixture.balance(from))
    }
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn a_3_2_0_instance_upgrades_in_place_and_withdraw_waits_for_a_pending_settlement() {
    let fixture = Fixture::unregistered();
    deploy(&fixture, "3.2.0");
    fixture.accept_fees();
    let owner = fixture.holder(4_000);
    let mut taken = Overdue::fund(&fixture, &owner);
    let mut kept = Overdue::fund(&fixture, &owner);
    fixture.set_time(SETTLE_BY + windows().settle_grace);
    taken.propose(&fixture);
    kept.propose(&fixture);
    // 3.2.0 lets the owner take its own 1,000 during the notice.
    fixture.client.withdraw(&taken.pid, &1_000);
    let before = (taken.read(&fixture), kept.read(&fixture));
    let balance = fixture.balance(&fixture.pool);

    let (_, config) = upgrade_to_release(&fixture);

    assert_eq!((taken.read(&fixture), kept.read(&fixture)), before);
    assert_eq!(fixture.client.config(), config);
    assert_eq!(fixture.balance(&fixture.pool), balance);
    fixture.assert_books();
    assert_eq!(
        withdraw_refusal(&fixture, &kept.pid, 1),
        PoolError::SettlementPending
    );
    assert_eq!(
        withdraw_refusal(&fixture, &taken.pid, 1),
        PoolError::SettlementPending
    );

    // Under 3.2.0 the award spent the co-funder's money and the cancel refunded
    // nothing; from this build the co-funder is refunded in full.
    assert_eq!(taken.settle(&fixture), (1_000, 0));
    assert_eq!(kept.settle(&fixture), (1_000, 1_000));
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn a_3_2_1_instance_upgrades_in_place_and_takes_a_fee_above_the_default() {
    let fixture = Fixture::unregistered();
    deploy(&fixture, "3.2.1");
    fixture.accept_fees();
    let client = &fixture.client;
    let owner = fixture.holder(2_000);
    let at_default = PoolTerms {
        fee_mode: FeeMode::FromRelease,
        ..fixture.terms()
    };
    let above = PoolTerms {
        fee_bps: 2 * DEFAULT_FEE_BPS,
        ..at_default.clone()
    };
    // 3.2.1 takes the default, or a granted fee below it, and nothing above.
    assert_eq!(
        contract_error(client.try_create_pool(&owner, &fixture.hash(), &above)),
        PoolError::FeeNotAllowed
    );
    let live = fixture.create(&owner, &at_default);
    fixture.fund(&live, &owner, 1_000);
    let before = client.get_pool(&live);
    let balance = fixture.balance(&fixture.pool);

    let (_, config) = upgrade_to_release(&fixture);

    assert_eq!(client.get_pool(&live), before);
    assert_eq!(client.config(), config);
    assert_eq!(fixture.balance(&fixture.pool), balance);
    let raised = fixture.create(&owner, &above);
    fixture.fund(&raised, &owner, 1_000);
    assert_eq!(
        client.get_pool(&raised).unwrap().fee_bps,
        2 * DEFAULT_FEE_BPS
    );

    // Each pool pays out at the fee it was created with.
    let paid_at_default = fixture.pay_winner(&live, 1_000);
    let paid_above = fixture.pay_winner(&raised, 1_000);
    assert_eq!(fixture.balance(&paid_at_default), 975);
    assert_eq!(fixture.balance(&paid_above), 950);
    assert_eq!(fixture.balance(&fixture.fee_account), 75);
    fixture.assert_books();
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn a_3_3_0_instance_upgrades_in_place_and_takes_up_the_guardian_the_window_and_reserved_ids() {
    let fixture = Fixture::unregistered();
    deploy(&fixture, "3.3.0");
    fixture.accept_fees();
    let client = &fixture.client;
    let owner = fixture.holder(2_000);
    let pid = fixture.create(&owner, &fixture.terms());
    fixture.fund(&pid, &owner, 1_000);
    // 3.3.0 lets the owner award under an id whose first byte is 0xFF.
    let early = AwardItem {
        award: fixture.settlement_award_id(),
        ..fixture.item(&fixture.holder(0), 100)
    };
    fixture.award(&owner, &pid, [early.clone()]);
    fixture.set_time(SETTLE_BY + windows().settle_grace);
    let actions = fixture.actions([SettlementAction::Award(
        fixture.award_id(),
        plain(&fixture.holder(0)),
        100,
    )]);
    let settlement = fixture.propose_settlement(&pid, &Ground::Overdue, &actions);
    let release = propose_release(&fixture);
    // A rotation proposed under 3.3.0, a day before the upgrade applies.
    fixture.advance(PREVIOUS_MIN_TIMELOCK - DAY);
    let admin = fixture.account();
    client.propose_admin(&fixture.admin, &admin);
    let before = (
        client.get_pool(&pid),
        client.get_award(&pid, &early.award),
        client.get_settlement(&pid, &settlement),
        client.admin_pending(),
        client.config(),
        fixture.balance(&fixture.pool),
    );

    apply_release(&fixture, release);

    let after = (
        client.get_pool(&pid),
        client.get_award(&pid, &early.award),
        client.get_settlement(&pid, &settlement),
        client.admin_pending(),
        client.config(),
        fixture.balance(&fixture.pool),
    );
    assert_eq!(after, before);
    fixture.assert_books();
    // The rotation has no earliest acceptance written, so it is taken as
    // 3.3.0 proposed it.
    client.accept_admin(&admin);
    assert_eq!(client.config().admin, admin);

    // Award ids whose first byte is 0xFF are left to settlements; the award
    // 3.3.0 made under one stays and pays. With the settlement pending, an
    // award is paid at once.
    let refused = AwardItem {
        award: fixture.settlement_award_id(),
        ..fixture.paid_item(&fixture.holder(0), 100)
    };
    assert_eq!(
        contract_error(client.try_award(&owner, &pid, &fixture.batch([refused]))),
        PoolError::InvalidArgument
    );
    fixture.award(&owner, &pid, [fixture.paid_item(&fixture.holder(0), 100)]);
    client.release(&owner, &pid, &early.award, &fixture.hash(), &100, &0);

    // The settlement 3.3.0 proposed runs out 30 days after its notice ended;
    // then anyone expires it, and the owner may withdraw again.
    let expires_at = client
        .get_settlement(&pid, &settlement)
        .unwrap()
        .executable_at
        + SETTLEMENT_EXECUTE_WINDOW;
    fixture.set_time(expires_at);
    assert_eq!(
        contract_error(client.try_execute_settlement(
            &fixture.resolver,
            &pid,
            &settlement,
            &actions
        )),
        PoolError::TooLate
    );
    client.expire_settlement(&pid, &settlement);
    assert_eq!(
        client.get_settlement(&pid, &settlement).unwrap().state,
        SettlementState::Withdrawn
    );
    assert_eq!(client.get_pool(&pid).unwrap().pending_settlement, None);
    client.withdraw(&pid, &100);

    // A guardian takes effect one timelock after the new admin proposes it,
    // and can then cancel the upgrade the admin proposes.
    let guardian = fixture.account();
    client.propose_guardian(&admin, &guardian);
    let effective_at = fixture.now() + PREVIOUS_MIN_TIMELOCK;
    assert_eq!(
        client.guardian_pending(),
        Some(GuardianPending {
            guardian: guardian.clone(),
            effective_at,
        })
    );
    client.propose_upgrade(&admin, &fixture.hash(), &fixture.text("next"));
    fixture.set_time(effective_at - 1);
    assert_eq!(client.guardian(), None);
    assert_eq!(
        contract_error(client.try_guardian_cancel_upgrade(&guardian)),
        PoolError::Unauthorized
    );
    fixture.set_time(effective_at);
    assert_eq!(client.guardian(), Some(guardian.clone()));
    client.guardian_cancel_upgrade(&guardian);
    assert_eq!(client.upgrade_proposal(), None);
    fixture.assert_books();
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn a_3_4_0_instance_upgrades_in_place_and_lowers_its_timelock() {
    let fixture = Fixture::unregistered();
    deploy(&fixture, "3.4.0");
    let (admin, client) = (&fixture.admin, &fixture.client);
    assert_eq!(
        contract_error(client.try_set_timelock(admin, &MIN_TIMELOCK)),
        PoolError::InvalidArgument
    );
    let guardian = fixture.account();
    client.propose_guardian(admin, &guardian);
    fixture.advance(PREVIOUS_MIN_TIMELOCK);
    client.stop(admin, &(fixture.now() + DAY));
    client.lift_stop(admin);
    let lifted = fixture.now();

    let (upgraded_at, before) = upgrade_to_release(&fixture);

    assert_eq!(upgraded_at, lifted + PREVIOUS_MIN_TIMELOCK);
    assert_eq!(client.config(), before);
    assert_eq!(client.guardian(), Some(guardian));
    assert_eq!(client.timelock(), PREVIOUS_MIN_TIMELOCK);

    // The lowering waits out the 7 days in force.
    client.set_timelock(admin, &MIN_TIMELOCK);
    let effective_at = upgraded_at + PREVIOUS_MIN_TIMELOCK;
    fixture.set_time(effective_at - 1);
    assert_eq!(client.timelock(), PREVIOUS_MIN_TIMELOCK);
    fixture.set_time(effective_at);
    assert_eq!(client.timelock(), MIN_TIMELOCK);
    client.propose_upgrade(admin, &fixture.hash(), &fixture.text("next"));
    assert_eq!(
        client.upgrade_proposal().unwrap().executable_at,
        effective_at + MIN_TIMELOCK
    );

    // Replacing the guardian still takes a week.
    client.propose_guardian(admin, &fixture.account());
    assert_eq!(
        client.guardian_pending().unwrap().effective_at,
        effective_at + MIN_GUARDIAN_CHANGE_DELAY
    );
    client.cancel_guardian(admin);

    // A stop still leaves exits open for a week after the last one.
    client.cancel_upgrade(admin);
    client.stop(admin, &(effective_at + DAY));
    client.lift_stop(admin);
    fixture.advance(MIN_STOP_GAP - 1);
    assert_eq!(
        contract_error(client.try_stop(admin, &(fixture.now() + DAY))),
        PoolError::LimitExceeded
    );
    fixture.advance(1);
    client.stop(admin, &(fixture.now() + DAY));
}
