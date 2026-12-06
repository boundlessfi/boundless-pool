// SPDX-License-Identifier: MIT
// Scenarios shared with the backend's fake pool, which runs the same files and
// must reach the same events and balances (TEST-PLAN section 1, spike S13).
use std::string::String;
use std::vec::Vec;

use serde_json::Value;
use soroban_sdk::token::TokenClient;
use soroban_sdk::xdr::{
    ContractEventBody, Limits, ReadXdr, ScSpecEntry, ScSpecEventParamLocationV0, ScVal,
};
use soroban_sdk::Address;

use super::storage::pool_event_specs;
use crate::testutils::fixtures::{trustline, Fixture};
use crate::types::{AwardItem, FeeMode};

const B2: &str = include_str!("../../scenarios/b2-held-payee-claims.json");

type Fields = Vec<(String, i128)>;

fn amount(value: &Value) -> i128 {
    i128::from(value.as_i64().expect("an amount"))
}

fn amounts(value: &Value) -> Vec<i128> {
    value
        .as_array()
        .expect("a list")
        .iter()
        .map(amount)
        .collect()
}

/// The names of an event's data fields, in order, from the contract spec.
fn data_names(name: &str) -> Vec<String> {
    pool_event_specs()
        .iter()
        .find_map(|spec| {
            let ScSpecEntry::EventV0(event) = ScSpecEntry::from_xdr(spec, Limits::none()).unwrap()
            else {
                return None;
            };
            (event.prefix_topics[0].to_utf8_string_lossy() == name).then(|| {
                event
                    .params
                    .iter()
                    .filter(|param| param.location == ScSpecEventParamLocationV0::Data)
                    .map(|param| param.name.to_utf8_string_lossy())
                    .collect()
            })
        })
        .expect("a pool event")
}

fn int(value: &ScVal) -> Option<i128> {
    match value {
        ScVal::I128(parts) => Some((i128::from(parts.hi) << 64) | i128::from(parts.lo)),
        _ => None,
    }
}

/// Each pool event of the last invocation as its name and its i128 data fields.
fn events(fixture: &Fixture) -> Vec<(String, Fields)> {
    fixture
        .emitted()
        .events()
        .iter()
        .map(|event| {
            let ContractEventBody::V0(body) = &event.body;
            let ScVal::Symbol(name) = &body.topics[0] else {
                panic!("an event named by a symbol");
            };
            let name = name.to_utf8_string_lossy();
            let fields = match &body.data {
                ScVal::Map(Some(map)) => map
                    .iter()
                    .filter_map(|entry| match &entry.key {
                        ScVal::Symbol(key) => Some((key.to_utf8_string_lossy(), int(&entry.val)?)),
                        _ => None,
                    })
                    .collect(),
                ScVal::Vec(Some(values)) => data_names(&name)
                    .into_iter()
                    .zip(values.iter())
                    .filter_map(|(key, value)| Some((key, int(value)?)))
                    .collect(),
                _ => Vec::new(),
            };
            (name, fields)
        })
        .collect()
}

/// The scenario's events, each with only the fields it names, sorted by name.
fn expected(scenario: &Value) -> Vec<(String, Fields)> {
    let events = scenario["expect"]["events"].as_array().unwrap();
    events
        .iter()
        .map(|pair| {
            let mut fields: Fields = pair[1]
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, value)| (key.clone(), amount(value)))
                .collect();
            fields.sort();
            (pair[0].as_str().unwrap().into(), fields)
        })
        .collect()
}

fn only_named(seen: Vec<(String, Fields)>, want: &[(String, Fields)]) -> Vec<(String, Fields)> {
    seen.into_iter()
        .zip(want)
        .map(|((name, fields), (_, wanted))| {
            let mut kept: Fields = fields
                .into_iter()
                .filter(|(key, _)| wanted.iter().any(|(named, _)| named == key))
                .collect();
            kept.sort();
            (name, kept)
        })
        .collect()
}

#[test]
fn b2_a_held_payee_is_paid_when_a_stranger_claims() {
    let scenario: Value = serde_json::from_str(B2).unwrap();
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let mut terms = fixture.terms();
    terms.fee_bps = u32::try_from(scenario["pool"]["fee_bps"].as_u64().unwrap()).unwrap();
    terms.fee_mode = match scenario["pool"]["fee_mode"].as_str().unwrap() {
        "OnTop" => FeeMode::OnTop,
        _ => FeeMode::FromRelease,
    };
    let owner = fixture.holder(amount(&scenario["owner_balance"]));
    let awards = scenario["awards"].as_array().unwrap();
    let can_receive = |i: usize| awards[i]["can_receive"].as_bool().unwrap();
    let payees: Vec<Address> = (0..awards.len())
        .map(|i| match can_receive(i) {
            true => fixture.holder(0),
            false => fixture.account(),
        })
        .collect();
    let items: Vec<AwardItem> = (0..awards.len())
        .map(|i| fixture.paid_item(&payees[i], amount(&awards[i]["amount"])))
        .collect();
    // A G with no trustline holds nothing, which the token reports as an error.
    let token = TokenClient::new(&fixture.env, &fixture.usdc.address());
    let balances = || -> Vec<i128> {
        payees
            .iter()
            .map(|payee| {
                token
                    .try_balance(payee)
                    .map_or(0, |balance| balance.unwrap())
            })
            .collect()
    };
    let held = |pid| -> Vec<i128> {
        items
            .iter()
            .map(|item| fixture.client.get_award(pid, &item.award).unwrap().held)
            .collect()
    };
    let mut seen = Vec::new();

    let pid = fixture.create(&owner, &terms);
    seen.extend(events(&fixture));
    fixture.fund(&pid, &owner, amount(&scenario["fund"]));
    seen.extend(events(&fixture));
    fixture.award(&owner, &pid, &items);
    seen.extend(events(&fixture));

    let after = &scenario["expect"]["after_award"];
    let pool = fixture.client.get_pool(&pid).unwrap();
    assert_eq!(fixture.balance(&owner), amount(&after["owner"]));
    assert_eq!(
        fixture.balance(&fixture.fee_account),
        amount(&after["fee_account"])
    );
    assert_eq!(fixture.balance(&fixture.pool), amount(&after["contract"]));
    assert_eq!(balances(), amounts(&after["payees"]));
    assert_eq!(held(&pid), amounts(&after["held"]));
    assert_eq!(pool.allocated, amount(&after["allocated"]));
    assert_eq!(pool.released, amount(&after["released"]));

    for i in (0..awards.len()).filter(|&i| !can_receive(i)) {
        trustline(&fixture.env, &payees[i], &fixture.usdc, true);
        fixture.client.claim(&pid, &items[i].award);
        seen.extend(events(&fixture));
    }

    let after = &scenario["expect"]["after_claim"];
    assert_eq!(fixture.balance(&fixture.pool), amount(&after["contract"]));
    assert_eq!(balances(), amounts(&after["payees"]));
    assert_eq!(held(&pid), amounts(&after["held"]));
    fixture.assert_books();
    let want = expected(&scenario);
    assert_eq!(seen.len(), want.len());
    assert_eq!(only_named(seen, &want), want);
}
