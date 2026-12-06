// SPDX-License-Identifier: MIT
//! Archived entries (spec 5.4, Q8). The SDK 30 host archives a persistent
//! entry once the ledger passes its TTL and, as the network does since
//! Protocol 23, restores it when a call reads it. Each test moves the ledger
//! past an entry's TTL and then uses it.
use std::rc::Rc;

use soroban_sdk::testutils::Ledger as _;
use soroban_sdk::xdr::{
    ContractDataDurability, LedgerKey, LedgerKeyContractData, ScAddress, ScVal,
};
use soroban_sdk::{Address, BytesN, IntoVal, MuxedAddress, TryFromVal, Val};

use crate::storage::PoolKey;
use crate::testutils::fixtures::{muxed, plain, trustline, Fixture, DEFAULT_FEE_BPS};
use crate::types::AwardItem;

fn ledger_key(contract: &Address, key: ScVal) -> Rc<LedgerKey> {
    Rc::new(LedgerKey::ContractData(LedgerKeyContractData {
        contract: ScAddress::from(contract),
        key,
        durability: ContractDataDurability::Persistent,
    }))
}

fn pool_entry(fixture: &Fixture, key: PoolKey) -> Rc<LedgerKey> {
    let val: Val = key.into_val(&fixture.env);
    let key = ScVal::try_from_val(&fixture.env, &val).unwrap();
    ledger_key(&fixture.pool, key)
}

fn instance(contract: &Address) -> Rc<LedgerKey> {
    ledger_key(contract, ScVal::LedgerKeyContractInstance)
}

// Read from the stored entries: a read through the host would restore an
// archived entry, as a call does.
fn live_until(fixture: &Fixture, key: &Rc<LedgerKey>) -> u32 {
    let entries = fixture.env.host().get_stored_entries().unwrap();
    let (_, entry) = entries.iter().find(|(stored, _)| stored == key).unwrap();
    let (_, live_until) = entry.as_ref().unwrap();
    live_until.unwrap()
}

fn archived(fixture: &Fixture, key: &Rc<LedgerKey>) -> bool {
    live_until(fixture, key) < fixture.env.ledger().sequence()
}

fn sequence(fixture: &Fixture) -> u32 {
    fixture.env.ledger().sequence()
}

// Moves the ledger one past `key`'s TTL. A configuration call just before
// keeps the instance live, as the keeper does, so only the pool's own
// entries written before it, and the token's, are archived.
fn archive(fixture: &Fixture, key: &Rc<LedgerKey>) {
    let until = live_until(fixture, key);
    fixture.env.ledger().set_sequence_number(until - 1);
    fixture
        .client
        .set_default_fee(&fixture.admin, &DEFAULT_FEE_BPS);
    fixture.env.ledger().set_sequence_number(until + 1);
    assert!(archived(fixture, key));
    assert!(!archived(fixture, &instance(&fixture.pool)));
}

struct Resources {
    disk_read_entries: u32,
    write_entries: u32,
}

fn resources(fixture: &Fixture) -> Resources {
    let resources = fixture.env.cost_estimate().resources();
    Resources {
        disk_read_entries: resources.disk_read_entries,
        write_entries: resources.write_entries,
    }
}

fn funded_pool(fixture: &Fixture) -> (Address, BytesN<32>) {
    let owner = fixture.holder(10_000);
    let pid = fixture.create(&owner, &fixture.terms());
    fixture.fund(&pid, &owner, 1_000);
    (owner, pid)
}

#[test]
fn an_archived_pool_is_restored_by_the_call_that_reads_it() {
    let fixture = Fixture::unpaused();
    let (_, archived_pid) = funded_pool(&fixture);
    // A second pool, written later, is still live when the first is archived.
    fixture.env.ledger().set_sequence_number(20_000);
    let (_, live_pid) = funded_pool(&fixture);
    let key = pool_entry(&fixture, PoolKey::Pool(archived_pid.clone()));
    archive(&fixture, &key);
    assert!(!archived(
        &fixture,
        &pool_entry(&fixture, PoolKey::Pool(live_pid.clone()))
    ));
    let backer = fixture.holder(2_000);

    // The live pool first, twice: the first restores the token's archived
    // entries, so the second and the call on the archived pool differ by the
    // pool entry alone.
    fixture.fund(&live_pid, &backer, 500);
    fixture.fund(&live_pid, &backer, 500);
    let live = resources(&fixture);
    fixture.fund(&archived_pid, &backer, 500);
    let restored = resources(&fixture);

    assert_eq!(restored.disk_read_entries, live.disk_read_entries + 1);
    assert_eq!(restored.write_entries, live.write_entries);
    let pool = fixture.client.get_pool(&archived_pid).unwrap();
    assert_eq!((pool.owner_funded, pool.backer_funded), (1_000, 500));
    assert_eq!(
        live_until(&fixture, &key),
        sequence(&fixture) + fixture.env.storage().max_ttl()
    );
    fixture.assert_books();
}

#[test]
fn an_archived_award_is_restored_and_released() {
    let fixture = Fixture::unpaused();
    let (owner, pid) = funded_pool(&fixture);
    let winner = fixture.holder(0);
    let item = fixture.item(&winner, 400);
    fixture.award(&owner, &pid, [item.clone()]);
    let key = pool_entry(&fixture, PoolKey::Award(pid.clone(), item.award.clone()));
    archive(&fixture, &key);

    fixture
        .client
        .release(&owner, &pid, &item.award, &fixture.hash(), &400, &0);

    assert_eq!(fixture.balance(&winner), 400);
    assert_eq!(
        fixture
            .client
            .get_award(&pid, &item.award)
            .unwrap()
            .released,
        400
    );
    assert!(!archived(&fixture, &key));
    fixture.assert_books();
}

#[test]
fn an_archived_award_holding_a_payment_is_restored_and_claimed() {
    let fixture = Fixture::unpaused();
    let (owner, pid) = funded_pool(&fixture);
    // A G with no trustline: the payment is held.
    let winner = fixture.account();
    let item = fixture.paid_item(&winner, 400);
    fixture.award(&owner, &pid, [item.clone()]);
    let award = item.award;
    assert_eq!(fixture.client.get_award(&pid, &award).unwrap().held, 400);
    let key = pool_entry(&fixture, PoolKey::Award(pid.clone(), award.clone()));
    archive(&fixture, &key);
    trustline(&fixture.env, &winner, &fixture.usdc, true);

    fixture.client.claim(&pid, &award);

    assert_eq!(fixture.balance(&winner), 400);
    assert_eq!(fixture.client.get_award(&pid, &award).unwrap().held, 0);
    assert!(!archived(&fixture, &key));
    fixture.assert_books();
}

// An award paid at once to `recipient`, with the resources of the call.
fn pay(
    fixture: &Fixture,
    owner: &Address,
    pid: &BytesN<32>,
    recipient: &MuxedAddress,
) -> Resources {
    let item = AwardItem {
        pay_now: true,
        ..fixture.item_to(recipient, 100)
    };
    fixture.award(owner, pid, [item]);
    resources(fixture)
}

#[test]
fn a_contract_payee_whose_instance_is_archived_is_restored_and_paid() {
    let fixture = Fixture::unpaused();
    let (owner, pid) = funded_pool(&fixture);
    let archived_wallet = fixture.deployed_contract();
    let vault = fixture.deployed_contract();
    // A test contract's instance starts with the shortest TTL, so it is
    // archived well before the pool's entries.
    let wallet_instance = instance(&archived_wallet);
    fixture
        .env
        .ledger()
        .set_sequence_number(live_until(&fixture, &wallet_instance) + 1);
    assert!(archived(&fixture, &wallet_instance));
    assert!(archived(&fixture, &instance(&vault)));
    // A fresh one, deployed now, is live.
    let fresh = fixture.deployed_contract();

    // The refused list asks `exists()` of the payee, which reads its instance
    // and so restores it: an archived C is paid, not refused.
    let live = pay(&fixture, &owner, &pid, &plain(&fresh));
    let restored = pay(&fixture, &owner, &pid, &plain(&archived_wallet));
    let through_w = pay(&fixture, &owner, &pid, &muxed(&vault));

    // The call that pays it reads the instance from disk and writes it back.
    assert_eq!(restored.disk_read_entries, live.disk_read_entries + 1);
    assert_eq!(restored.write_entries, live.write_entries + 1);
    assert_eq!(through_w.disk_read_entries, live.disk_read_entries + 1);
    for wallet in [&fresh, &archived_wallet, &vault] {
        assert_eq!(fixture.balance(wallet), 100);
    }
    assert!(!archived(&fixture, &wallet_instance));
    assert!(!archived(&fixture, &instance(&vault)));
    fixture.assert_books();
}
