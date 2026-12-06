// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, Env, TryFromVal, Val};

use crate::errors::PoolError;
use crate::events;
use crate::limits::{
    DAY, EVENTS_V1_8_0_WASM_HASH, MAX_TIMELOCK, MIN_TIMELOCK, RESOLVER_CHANGE_DELAY,
    UPGRADE_APPLY_WINDOW, VERSION,
};
use crate::storage::PoolKey;
use crate::testutils::fixtures::{contract_error, Fixture, START, SUCCESSOR_VERSION};
use crate::types::{GuardianPending, ResolverPending, TimelockChange, UpgradeProposal};

fn stored<T: TryFromVal<Env, Val>>(fixture: &Fixture, key: PoolKey) -> Option<T> {
    fixture
        .env
        .as_contract(&fixture.pool, || fixture.env.storage().instance().get(&key))
}

#[test]
fn a_proposal_waits_for_the_timelock_in_force() {
    let fixture = Fixture::deployed();

    let wasm_hash = fixture.propose_successor();

    let version = fixture.text(SUCCESSOR_VERSION);
    let executable_at = START + MIN_TIMELOCK;
    let expires_at = executable_at + UPGRADE_APPLY_WINDOW;
    fixture.assert_signed_only_by(
        &fixture.admin,
        "propose_upgrade",
        (fixture.admin.clone(), wasm_hash.clone(), version.clone()),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::UpgradeProposed {
            wasm_hash: wasm_hash.clone(),
            version: version.clone(),
            executable_at,
            expires_at,
        })]
    );
    assert_eq!(
        fixture.client.upgrade_proposal(),
        Some(UpgradeProposal {
            wasm_hash,
            version,
            proposed_at: START,
            executable_at,
            expires_at,
            stop_renewed: false,
        })
    );
}

#[test]
fn proposal_refusals() {
    let fixture = Fixture::deployed();
    let propose = |admin: &Address, version: &str| {
        contract_error(fixture.client.try_propose_upgrade(
            admin,
            &fixture.hash(),
            &fixture.text(version),
        ))
    };

    assert_eq!(
        propose(&fixture.account(), SUCCESSOR_VERSION),
        PoolError::Unauthorized
    );
    assert_eq!(propose(&fixture.admin, ""), PoolError::InvalidArgument);
    fixture.propose_successor();
    assert_eq!(
        propose(&fixture.admin, SUCCESSOR_VERSION),
        PoolError::UpgradeNotAllowed
    );
}

// Events 2.1.0's Wasm hash, which only the testnet build refuses.
const EVENTS_V2_1_0: [u8; 32] = [
    0xc7, 0x42, 0xcb, 0x96, 0xe0, 0xa9, 0x2f, 0x10, 0x24, 0x1c, 0xe3, 0xd3, 0x5c, 0xd2, 0x1b, 0x09,
    0xb2, 0xf3, 0x82, 0xfc, 0x4f, 0x46, 0x96, 0xa1, 0xb5, 0xfa, 0xc2, 0x90, 0xd1, 0xb9, 0xcd, 0x38,
];

fn funded(fixture: &Fixture) -> Option<bool> {
    fixture.env.as_contract(&fixture.pool, || {
        fixture.env.storage().instance().get(&PoolKey::Funded)
    })
}

// 1.8.0 can't see pool v1's entries, so once a pool holds money the code
// can't go back to it.
#[test]
fn events_1_8_0_is_refused_once_a_pool_is_funded() {
    let fixture = Fixture::unpaused();
    let events = BytesN::from_array(&fixture.env, &EVENTS_V1_8_0_WASM_HASH);
    let label = fixture.text("1.8.0");
    let propose = || {
        contract_error(
            fixture
                .client
                .try_propose_upgrade(&fixture.admin, &events, &label),
        )
    };
    fixture
        .client
        .propose_upgrade(&fixture.admin, &events, &label);
    assert_eq!(funded(&fixture), None);

    let owner = fixture.holder(2_050);
    let pid = fixture.create(&owner, &fixture.terms());
    fixture.fund(&pid, &owner, 1_000);
    assert_eq!(funded(&fixture), Some(true));
    fixture.set_time(START + MIN_TIMELOCK);
    assert_eq!(
        contract_error(fixture.client.try_apply_upgrade(&fixture.admin)),
        PoolError::UpgradeNotAllowed
    );
    assert_eq!(fixture.client.upgrade_proposal().unwrap().wasm_hash, events);
    fixture.client.cancel_upgrade(&fixture.admin);
    assert_eq!(propose(), PoolError::UpgradeNotAllowed);
    assert_eq!(fixture.client.upgrade_proposal(), None);

    // Every other Wasm still goes forward.
    let mut near = EVENTS_V1_8_0_WASM_HASH;
    near[31] ^= 1;
    fixture.client.propose_upgrade(
        &fixture.admin,
        &BytesN::from_array(&fixture.env, &near),
        &label,
    );
    fixture.client.cancel_upgrade(&fixture.admin);
    fixture.propose_successor();
}

// The mainnet build refuses only 1.8.0's Wasm once a pool is funded. The
// testnet build also refuses events 2.1.0's, which `tests/testnet.rs` checks.
#[test]
fn the_mainnet_build_still_takes_events_2_1_0_once_funded() {
    let fixture = Fixture::unpaused();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let events = BytesN::from_array(&fixture.env, &EVENTS_V2_1_0);
    let label = fixture.text("2.1.0");
    let owner = fixture.holder(2_050);
    let pid = fixture.create(&owner, &fixture.terms());
    fixture.fund(&pid, &owner, 1_000);
    assert_eq!(funded(&fixture), Some(true));

    client.propose_upgrade(admin, &events, &label);

    assert_eq!(client.upgrade_proposal().unwrap().wasm_hash, events);
}

// The flag is written once, so later funds don't rewrite the instance; an
// instance funded before it existed gets it on its next fund.
#[test]
fn the_first_fund_marks_the_instance_funded_once() {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let owner = fixture.holder(4_100);
    let pid = fixture.create(&owner, &fixture.terms());
    let written = || fixture.env.cost_estimate().resources().write_entries;

    fixture.fund(&pid, &owner, 1_000);
    let first = written();
    fixture.fund(&pid, &owner, 1_000);
    assert_eq!(written(), first - 1);
    assert_eq!(funded(&fixture), Some(true));

    fixture.env.as_contract(&fixture.pool, || {
        fixture.env.storage().instance().remove(&PoolKey::Funded);
    });
    let events = BytesN::from_array(&fixture.env, &EVENTS_V1_8_0_WASM_HASH);
    fixture
        .client
        .propose_upgrade(&fixture.admin, &events, &fixture.text("1.8.0"));
    fixture.fund(&pid, &owner, 1_000);
    assert_eq!(written(), first);
    assert_eq!(funded(&fixture), Some(true));
    fixture.set_time(START + MIN_TIMELOCK);
    assert_eq!(
        contract_error(fixture.client.try_apply_upgrade(&fixture.admin)),
        PoolError::UpgradeNotAllowed
    );
}

#[test]
fn apply_opens_at_executable_at_and_installs_the_wasm() {
    let fixture = Fixture::deployed();
    let wasm_hash = fixture.propose_successor();
    let executable_at = START + MIN_TIMELOCK;

    fixture.set_time(executable_at - 1);
    assert_eq!(
        contract_error(fixture.client.try_apply_upgrade(&fixture.admin)),
        PoolError::TooEarly
    );
    assert_eq!(
        contract_error(fixture.client.try_apply_upgrade(&fixture.account())),
        PoolError::Unauthorized
    );

    fixture.set_time(executable_at);
    fixture.client.apply_upgrade(&fixture.admin);

    fixture.assert_signed_only_by(&fixture.admin, "apply_upgrade", (fixture.admin.clone(),));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::UpgradeCompleted {
            wasm_hash,
            version: fixture.text(SUCCESSOR_VERSION),
        })]
    );
    assert_eq!(fixture.client.version(), fixture.text(SUCCESSOR_VERSION));
}

#[test]
fn apply_closes_at_expires_at() {
    let fixture = Fixture::deployed();
    fixture.propose_successor();
    let expires_at = START + MIN_TIMELOCK + UPGRADE_APPLY_WINDOW;

    fixture.set_time(expires_at);
    assert_eq!(
        contract_error(fixture.client.try_apply_upgrade(&fixture.admin)),
        PoolError::TooLate
    );

    fixture.set_time(expires_at - 1);
    fixture.client.apply_upgrade(&fixture.admin);
    assert_eq!(fixture.client.version(), fixture.text(SUCCESSOR_VERSION));
}

// The code changes when apply ends, so a Resolver or guardian change in force
// is written into its key first; one still waiting stays pending.
#[test]
fn applying_an_upgrade_stores_the_roles_in_force() {
    let fixture = Fixture::deployed();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let (resolver, guardian) = (fixture.account(), fixture.account());
    client.propose_guardian(admin, &guardian);
    client.set_resolver(admin, &resolver);
    let wasm_hash = fixture.propose_successor();
    fixture.set_time(START + MIN_TIMELOCK);
    assert_eq!(client.config().resolver, resolver);
    assert_eq!(client.guardian(), Some(guardian.clone()));
    assert_eq!(
        stored::<Address>(&fixture, PoolKey::Resolver),
        Some(fixture.resolver.clone())
    );
    assert_eq!(stored::<Address>(&fixture, PoolKey::Guardian), None);

    client.apply_upgrade(admin);

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::UpgradeCompleted {
            wasm_hash,
            version: fixture.text(SUCCESSOR_VERSION),
        })]
    );
    assert_eq!(stored(&fixture, PoolKey::Resolver), Some(resolver));
    assert_eq!(
        stored::<ResolverPending>(&fixture, PoolKey::ResolverPending),
        None
    );
    assert_eq!(stored(&fixture, PoolKey::Guardian), Some(guardian));
    assert_eq!(
        stored::<GuardianPending>(&fixture, PoolKey::GuardianPending),
        None
    );

    let fixture = Fixture::deployed();
    let waiting = ResolverPending {
        resolver: fixture.account(),
        effective_at: START + MIN_TIMELOCK - 1 + RESOLVER_CHANGE_DELAY,
    };
    fixture.propose_successor();
    fixture.set_time(START + MIN_TIMELOCK - 1);
    fixture
        .client
        .set_resolver(&fixture.admin, &waiting.resolver);
    fixture.set_time(START + MIN_TIMELOCK);
    fixture.client.apply_upgrade(&fixture.admin);
    assert_eq!(
        stored(&fixture, PoolKey::Resolver),
        Some(fixture.resolver.clone())
    );
    assert_eq!(stored(&fixture, PoolKey::ResolverPending), Some(waiting));
}

#[test]
fn apply_and_cancel_need_a_proposal() {
    let fixture = Fixture::deployed();

    assert_eq!(
        contract_error(fixture.client.try_apply_upgrade(&fixture.admin)),
        PoolError::UpgradeNotAllowed
    );
    assert_eq!(
        contract_error(fixture.client.try_cancel_upgrade(&fixture.admin)),
        PoolError::UpgradeNotAllowed
    );
}

#[test]
fn cancel_removes_the_proposal() {
    let fixture = Fixture::deployed();
    let wasm_hash = fixture.propose_successor();

    assert_eq!(
        contract_error(fixture.client.try_cancel_upgrade(&fixture.account())),
        PoolError::Unauthorized
    );
    fixture.client.cancel_upgrade(&fixture.admin);

    fixture.assert_signed_only_by(&fixture.admin, "cancel_upgrade", (fixture.admin.clone(),));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::UpgradeCancelled { wasm_hash })]
    );
    assert_eq!(fixture.client.upgrade_proposal(), None);
    fixture.set_time(START + MIN_TIMELOCK);
    assert_eq!(
        contract_error(fixture.client.try_apply_upgrade(&fixture.admin)),
        PoolError::UpgradeNotAllowed
    );
    assert_eq!(fixture.client.version(), fixture.text(VERSION));
}

#[test]
fn timelock_stays_within_its_bounds() {
    let fixture = Fixture::deployed();
    let set =
        |admin: &Address, secs: u64| contract_error(fixture.client.try_set_timelock(admin, &secs));

    assert_eq!(
        set(&fixture.account(), MIN_TIMELOCK),
        PoolError::Unauthorized
    );
    assert_eq!(
        set(&fixture.admin, MIN_TIMELOCK - 1),
        PoolError::InvalidArgument
    );
    assert_eq!(
        set(&fixture.admin, MAX_TIMELOCK + 1),
        PoolError::InvalidArgument
    );
}

#[test]
fn raising_the_timelock_applies_at_once() {
    let fixture = Fixture::deployed();

    fixture.client.set_timelock(&fixture.admin, &MAX_TIMELOCK);

    fixture.assert_signed_only_by(
        &fixture.admin,
        "set_timelock",
        (fixture.admin.clone(), MAX_TIMELOCK),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::TimelockSet {
            secs: MAX_TIMELOCK,
            effective_at: START,
        })]
    );
    assert_eq!(fixture.client.timelock(), MAX_TIMELOCK);
    fixture.propose_successor();
    assert_eq!(
        fixture.client.upgrade_proposal().unwrap().executable_at,
        START + MAX_TIMELOCK
    );
}

#[test]
fn lowering_the_timelock_waits_out_the_current_one() {
    let fixture = Fixture::deployed();
    fixture.client.set_timelock(&fixture.admin, &MAX_TIMELOCK);
    let lowered = TimelockChange {
        secs: MIN_TIMELOCK,
        effective_at: START + MAX_TIMELOCK,
    };

    fixture.client.set_timelock(&fixture.admin, &MIN_TIMELOCK);

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::TimelockSet {
            secs: lowered.secs,
            effective_at: lowered.effective_at,
        })]
    );
    assert_eq!(fixture.client.timelock_pending(), Some(lowered.clone()));

    fixture.set_time(lowered.effective_at - 1);
    assert_eq!(fixture.client.timelock(), MAX_TIMELOCK);
    fixture.propose_successor();
    assert_eq!(
        fixture.client.upgrade_proposal().unwrap().executable_at,
        lowered.effective_at - 1 + MAX_TIMELOCK
    );
    fixture.client.cancel_upgrade(&fixture.admin);

    fixture.set_time(lowered.effective_at);
    assert_eq!(fixture.client.timelock(), MIN_TIMELOCK);
    assert_eq!(fixture.client.timelock_pending(), None);
    fixture.propose_successor();
    assert_eq!(
        fixture.client.upgrade_proposal().unwrap().executable_at,
        lowered.effective_at + MIN_TIMELOCK
    );
}

#[test]
fn raising_the_timelock_drops_a_pending_lowering() {
    let fixture = Fixture::deployed();
    fixture.client.set_timelock(&fixture.admin, &MAX_TIMELOCK);
    fixture.client.set_timelock(&fixture.admin, &MIN_TIMELOCK);

    fixture.client.set_timelock(&fixture.admin, &MAX_TIMELOCK);

    assert_eq!(fixture.client.timelock_pending(), None);
    fixture.set_time(START + MAX_TIMELOCK);
    assert_eq!(fixture.client.timelock(), MAX_TIMELOCK);
}

#[test]
fn a_lowering_that_took_effect_is_the_base_for_the_next_change() {
    let fixture = Fixture::deployed();
    fixture.client.set_timelock(&fixture.admin, &MAX_TIMELOCK);
    fixture
        .client
        .set_timelock(&fixture.admin, &(MIN_TIMELOCK + DAY));
    fixture.set_time(START + MAX_TIMELOCK);

    fixture.client.set_timelock(&fixture.admin, &MIN_TIMELOCK);

    let now = fixture.now();
    assert_eq!(fixture.client.timelock(), MIN_TIMELOCK + DAY);
    assert_eq!(
        fixture.client.timelock_pending(),
        Some(TimelockChange {
            secs: MIN_TIMELOCK,
            effective_at: now + MIN_TIMELOCK + DAY,
        })
    );
}

#[test]
fn renouncing_needs_paused_entries_and_no_proposal() {
    let fixture = Fixture::deployed();

    assert_eq!(
        contract_error(fixture.client.try_renounce_upgrades(&fixture.account())),
        PoolError::Unauthorized
    );
    fixture.propose_successor();
    assert_eq!(
        contract_error(fixture.client.try_renounce_upgrades(&fixture.admin)),
        PoolError::UpgradeNotAllowed
    );
    fixture.client.cancel_upgrade(&fixture.admin);
    fixture.client.unpause(&fixture.admin);
    assert_eq!(
        contract_error(fixture.client.try_renounce_upgrades(&fixture.admin)),
        PoolError::WrongState
    );
}

#[test]
fn renouncing_ends_upgrades_and_unpausing() {
    let fixture = Fixture::deployed();

    fixture.client.renounce_upgrades(&fixture.admin);

    fixture.assert_signed_only_by(
        &fixture.admin,
        "renounce_upgrades",
        (fixture.admin.clone(),),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::UpgradesRenounced {})]
    );
    assert!(fixture.client.config().upgrades_renounced);
    assert_eq!(
        contract_error(fixture.client.try_propose_upgrade(
            &fixture.admin,
            &fixture.hash(),
            &fixture.text(SUCCESSOR_VERSION)
        )),
        PoolError::UpgradeNotAllowed
    );
    assert_eq!(
        contract_error(fixture.client.try_unpause(&fixture.admin)),
        PoolError::UpgradeNotAllowed
    );
    assert_eq!(
        contract_error(fixture.client.try_renounce_upgrades(&fixture.admin)),
        PoolError::UpgradeNotAllowed
    );
}

#[test]
fn exits_stay_open_after_renouncing() {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let owner = fixture.holder(1_000);
    let pid = fixture.create(&owner, &fixture.terms());
    fixture.fund(&pid, &owner, 800);
    let winner = fixture.holder(0);
    let item = fixture.item(&winner, 300);
    fixture.award(&owner, &pid, [item.clone()]);
    fixture.client.pause_entries(&fixture.admin);
    fixture.client.renounce_upgrades(&fixture.admin);

    fixture
        .client
        .release(&owner, &pid, &item.award, &fixture.hash(), &300, &0);
    fixture.client.withdraw(&pid, &500);

    assert_eq!(fixture.balance(&winner), 300);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn upgrades_install_only_wasm_and_no_entrypoint_comes_from_a_trait() {
    let sources: std::string::String =
        std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
            .map(|path| std::fs::read_to_string(path).unwrap())
            .collect();

    assert!(sources
        .match_indices("ContractExecutable::")
        .all(|(at, _)| sources[at..].starts_with("ContractExecutable::Wasm")));
    assert_eq!(sources.matches("#[contractimpl]").count(), 1);
    assert!(!sources.contains(" for PoolContract"));
}
