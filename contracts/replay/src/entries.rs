// SPDX-License-Identifier: MIT
use std::collections::BTreeMap;
use std::string::String;
use std::vec::Vec;

use boundless_pool::storage::PoolKey;
use soroban_sdk::xdr::{
    ContractDataDurability, LedgerEntryData, Limits, ReadXdr, ScAddress, ScSpecEntry,
    ScSpecUdtUnionCaseV0, ScVal,
};
use soroban_sdk::{Address, Env};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Storage {
    Instance,
    Persistent,
    Temporary,
}

/// Every contract data entry of a contract, with the instance's storage map
/// spread into its own entries and its executable left out.
pub type Entries = BTreeMap<(Storage, ScVal), ScVal>;

pub fn of(env: &Env, contract: &Address) -> Entries {
    let contract = ScAddress::from(contract);
    let mut entries = Entries::new();
    for (_, (entry, _)) in env.to_ledger_snapshot().ledger_entries {
        let LedgerEntryData::ContractData(data) = entry.data else {
            continue;
        };
        if data.contract != contract {
            continue;
        }
        if let ScVal::ContractInstance(instance) = data.val {
            for item in instance.storage.iter().flat_map(|map| map.iter()) {
                entries.insert((Storage::Instance, item.key.clone()), item.val.clone());
            }
        } else {
            let storage = match data.durability {
                ContractDataDurability::Persistent => Storage::Persistent,
                ContractDataDurability::Temporary => Storage::Temporary,
            };
            entries.insert((storage, data.key), data.val);
        }
    }
    entries
}

/// The variant name a `#[contracttype]` enum key starts with.
pub fn name(key: &ScVal) -> String {
    match key {
        ScVal::Vec(Some(items)) => match items.first() {
            Some(ScVal::Symbol(symbol)) => symbol.to_utf8_string_lossy(),
            _ => panic!("unexpected key {key:?}"),
        },
        _ => panic!("unexpected key {key:?}"),
    }
}

pub fn pool_key_names() -> Vec<String> {
    let ScSpecEntry::UdtUnionV0(union) =
        ScSpecEntry::from_xdr(PoolKey::spec_xdr(), Limits::none()).unwrap()
    else {
        panic!("PoolKey is not a union");
    };
    union
        .cases
        .iter()
        .map(|case| match case {
            ScSpecUdtUnionCaseV0::VoidV0(case) => case.name.to_utf8_string_lossy(),
            ScSpecUdtUnionCaseV0::TupleV0(case) => case.name.to_utf8_string_lossy(),
        })
        .collect()
}

/// Pool v1's entries: those under a `PoolKey`.
pub fn pool_entries(entries: &Entries) -> Entries {
    let names = pool_key_names();
    entries
        .iter()
        .filter(|((_, key), _)| names.contains(&name(key)))
        .map(|(slot, val)| (slot.clone(), val.clone()))
        .collect()
}

/// R8: every entry of `before`, the drained 1.8.0 state, is still there byte
/// for byte, except the entries named in `changed`; every entry added since is
/// pool v1's, under a `PoolKey` other than the shared `Admin`.
pub fn assert_legacy_kept(before: &Entries, after: &Entries, changed: &[&str]) {
    let pool_names = pool_key_names();
    for (slot, val) in before {
        let name = name(&slot.1);
        if changed.contains(&name.as_str()) {
            continue;
        }
        assert_eq!(after.get(slot), Some(val), "1.8.0's {name} entry changed");
    }
    for slot in after.keys() {
        if before.contains_key(slot) {
            continue;
        }
        let name = name(&slot.1);
        assert!(
            pool_names.contains(&name) && name != "Admin",
            "a {name} entry was written that is not pool v1's"
        );
    }
}
