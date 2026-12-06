// SPDX-License-Identifier: MIT
use std::vec::Vec as StdVec;

use boundless_pool::errors::PoolError;
use boundless_pool::limits::VERSION;
use boundless_pool::testutils::fixtures::{account, EventsV1, EventsV1Client};
use boundless_pool::testutils::pre_init::assert_every_entrypoint_but_version_and_upgrades_needs_init;
use boundless_pool::types::PoolConfig;
use boundless_pool::PoolContractClient;
use soroban_sdk::testutils::Events as _;
use soroban_sdk::xdr::{ContractEventBody, ScVal};
use soroban_sdk::{Executable, String, Val};

use crate::ceremony::refusal;
use crate::entries::{self, pool_entries};
use crate::events_v1_8_0::Error as EventsError;
use crate::mainnet::{release_wasm, Replay, EVENTS_UPGRADE_TIMELOCK_LEDGERS, POOL_LABEL};

const NEXT_LABEL: &str = "3.3.1";

fn topics_from(replay: &Replay) -> StdVec<std::string::String> {
    replay
        .env
        .events()
        .all()
        .filter_by_contract(&replay.events)
        .events()
        .iter()
        .map(|event| {
            let ContractEventBody::V0(body) = &event.body;
            match body.topics.first() {
                Some(ScVal::Symbol(name)) => name.to_utf8_string_lossy(),
                other => panic!("unexpected topic {other:?}"),
            }
        })
        .collect()
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn an_apply_through_1_8_0_before_its_timelock_is_refused() {
    let (replay, _) = Replay::drained();

    let pending = replay.propose_through_events(&release_wasm(), POOL_LABEL);

    assert_eq!(pending.proposed_at_ledger, replay.ledger());
    assert_eq!(
        pending.available_at_ledger - pending.proposed_at_ledger,
        EVENTS_UPGRADE_TIMELOCK_LEDGERS
    );
    replay.go_to_ledger(pending.available_at_ledger - 1);
    assert_eq!(
        refusal(replay.events_v1().try_apply_upgrade()),
        EventsError::UpgradeTimelockNotElapsed
    );
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn an_apply_through_1_8_0_installs_pool_v1_uninitialized() {
    let (replay, _) = Replay::drained();
    let pending = replay.propose_through_events(&release_wasm(), POOL_LABEL);

    replay.apply_through_events(&pending);

    assert_eq!(topics_from(&replay), ["upgrade_applied", "upgraded"]);
    assert_eq!(
        replay.events.executable(),
        Some(Executable::Wasm(pending.wasm_hash))
    );
    let env = &replay.env;
    assert_eq!(replay.pool().version(), String::from_str(env, VERSION));
    assert_eq!(
        replay.legacy::<String>("Version", &[]),
        Some(String::from_str(env, POOL_LABEL))
    );
    assert!(replay.legacy::<Val>("PendingUpgrade", &[]).is_none());
    assert_eq!(replay.pool().upgrade_proposal(), None);
    assert_every_entrypoint_but_version_and_upgrades_needs_init(&replay.fixture());
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn init_from_events_v1_refuses_a_stranger_a_pending_proposal_a_repeat_and_a_missing_version() {
    let (replay, _) = Replay::upgraded();
    let env = &replay.env;
    let pool = replay.pool();
    let config = replay.config();
    let stranger = PoolConfig {
        admin: account(env),
        ..config.clone()
    };

    assert_eq!(
        refusal(pool.try_init_from_events_v1(&stranger)),
        PoolError::Unauthorized
    );
    let label = String::from_str(env, NEXT_LABEL);
    pool.propose_upgrade(&replay.admin, &replay.events_code, &label);
    assert_eq!(
        refusal(pool.try_init_from_events_v1(&config)),
        PoolError::UpgradeNotAllowed
    );
    pool.cancel_upgrade(&replay.admin);
    replay.init();
    assert_eq!(
        refusal(pool.try_init_from_events_v1(&config)),
        PoolError::AlreadyInitialized
    );

    let release = env
        .deployer()
        .upload_contract_wasm(release_wasm().as_slice());
    let unversioned = env.register(EventsV1, (replay.admin.clone(), None::<String>));
    EventsV1Client::new(env, &unversioned).install(&release);
    assert_eq!(
        refusal(PoolContractClient::new(env, &unversioned).try_init_from_events_v1(&config)),
        PoolError::NotUpgradedFromEvents
    );
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn the_ceremony_keeps_every_1_8_0_entry_but_version_and_writes_only_pool_keys() {
    let (replay, drained) = Replay::drained();
    let check = || {
        entries::assert_legacy_kept(
            &drained,
            &entries::of(&replay.env, &replay.events),
            &["Version"],
        )
    };

    let pending = replay.propose_through_events(&release_wasm(), POOL_LABEL);
    replay.apply_through_events(&pending);
    check();
    let applied = entries::of(&replay.env, &replay.events);
    assert_eq!(pool_entries(&applied), pool_entries(&drained));

    replay.init();
    check();
    replay.unpause();
    check();
}

#[test]
#[ignore = "needs the release Wasm; run scripts/replay.sh"]
fn the_ceremony_keeps_the_balance_at_the_listed_surplus() {
    let (replay, _) = Replay::drained();

    let pending = replay.propose_through_events(&release_wasm(), POOL_LABEL);
    replay.assert_balances_are_the_listed_surplus();
    replay.apply_through_events(&pending);
    replay.assert_balances_are_the_listed_surplus();
    replay.init();
    replay.assert_balances_are_the_listed_surplus();
    replay.unpause();
    replay.assert_balances_are_the_listed_surplus();
    assert_eq!(replay.pool().fee_owed(&replay.usdc()), 0);
}
