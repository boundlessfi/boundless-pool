// SPDX-License-Identifier: MIT
use std::string::String;
use std::vec::Vec;

use soroban_sdk::testutils::cost_estimate::{
    InvocationResourceLimits, NetworkInvocationResourceLimits as _,
};
use soroban_sdk::xdr::{
    ContractEvent, ContractEventBody, Limits, ReadXdr, ScSpecEntry, ScSpecEventDataFormat,
    ScSpecEventParamLocationV0, ScSpecEventV0, ScSpecTypeDef, ScString, ScVal, WriteXdr,
};
use soroban_sdk::{Address, BytesN, MuxedAddress};

use super::storage::pool_event_specs;
use crate::limits::{DAY, MAX_BATCH};
use crate::testutils::fixtures::{muxed, plain, Fixture, SETTLE_BY};
use crate::types::{AwardItem, FeeMode, Ground, PoolTerms, SettlementAction};

struct Row {
    name: String,
    topics: Vec<String>,
    format: String,
    data: Vec<String>,
}

fn spec_event_rows() -> Vec<Row> {
    let spec = include_str!("../../../../docs/SPEC.md");
    let section = spec
        .split("## 10. Events")
        .nth(1)
        .and_then(|rest| rest.split("## 11.").next())
        .unwrap();
    section
        .lines()
        .filter(|line| line.starts_with("| `"))
        .map(|line| {
            let cells: Vec<&str> = line.split(" | ").collect();
            Row {
                name: code_spans(cells[0]).remove(0),
                topics: code_spans(cells[1]),
                format: String::from(cells[2]),
                data: code_spans(cells[3]),
            }
        })
        .collect()
}

fn code_spans(cell: &str) -> Vec<String> {
    cell.split('`')
        .skip(1)
        .step_by(2)
        .map(String::from)
        .collect()
}

fn type_name(type_def: &ScSpecTypeDef) -> String {
    match type_def {
        ScSpecTypeDef::Address => "Address".into(),
        ScSpecTypeDef::BytesN(bytes) => std::format!("BytesN<{}>", bytes.n),
        ScSpecTypeDef::I128 => "i128".into(),
        ScSpecTypeDef::U64 => "u64".into(),
        ScSpecTypeDef::U32 => "u32".into(),
        ScSpecTypeDef::Bool => "bool".into(),
        ScSpecTypeDef::String => "String".into(),
        ScSpecTypeDef::Option(option) => {
            std::format!("Option<{}>", type_name(&option.value_type))
        }
        ScSpecTypeDef::Udt(udt) => {
            let path = udt.name.to_utf8_string_lossy();
            path.rsplit("::").next().map(String::from).unwrap()
        }
        other => panic!("no name for {other:?}"),
    }
}

fn params(event: &ScSpecEventV0, location: ScSpecEventParamLocationV0) -> Vec<String> {
    event
        .params
        .iter()
        .filter(|param| param.location == location)
        .map(|param| {
            std::format!(
                "{}: {}",
                param.name.to_utf8_string_lossy(),
                type_name(&param.type_)
            )
        })
        .collect()
}

fn data_field(event: &ContractEvent, name: &str) -> Option<ScVal> {
    let ContractEventBody::V0(body) = &event.body;
    let ScVal::Map(Some(map)) = &body.data else {
        panic!("not a map event");
    };
    map.iter()
        .find(|entry| entry.key == ScVal::Symbol(name.try_into().unwrap()))
        .map(|entry| entry.val.clone())
}

fn event_bytes(fixture: &Fixture) -> u32 {
    fixture
        .env
        .cost_estimate()
        .resources()
        .contract_events_size_bytes
}

fn g(fixture: &Fixture) -> MuxedAddress {
    plain(&fixture.holder(0))
}

fn c(fixture: &Fixture) -> MuxedAddress {
    plain(&fixture.deployed_contract())
}

fn m(fixture: &Fixture) -> MuxedAddress {
    muxed(&fixture.holder(0))
}

fn w(fixture: &Fixture) -> MuxedAddress {
    muxed(&fixture.deployed_contract())
}

fn prize_pool(fee_mode: FeeMode) -> (Fixture, PoolTerms) {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let terms = PoolTerms {
        fee_mode,
        review_secs: 14 * DAY,
        ..fixture.terms()
    };
    (fixture, terms)
}

// The event bytes of one award batch paid at once. The host enforces the
// mainnet limits unless `metered_only`, so a batch over them fails the call.
fn paid_batch(
    fee_mode: FeeMode,
    count: u32,
    recipient: fn(&Fixture) -> MuxedAddress,
    metered_only: bool,
) -> u32 {
    let (fixture, terms) = prize_pool(fee_mode);
    let owner = fixture.holder(100_000);
    let pid = fixture.create(&owner, &terms);
    fixture.fund(&pid, &owner, 50_000);
    let items: Vec<AwardItem> = (0..count)
        .map(|_| AwardItem {
            pay_now: true,
            ..fixture.item_to(&recipient(&fixture), 1_000)
        })
        .collect();
    // The harness records auths on a shadow budget that a full batch with
    // fees runs out of; the host still enforces the mainnet limits.
    fixture.env.cost_estimate().budget().reset_unlimited();
    if metered_only {
        fixture.env.cost_estimate().disable_resource_limits();
    }
    fixture.client.award(&owner, &pid, &fixture.batch(&items));
    event_bytes(&fixture)
}

#[test]
fn the_spec_event_table_matches_every_event() {
    let rows = spec_event_rows();
    let specs = pool_event_specs();
    assert_eq!(rows.len(), specs.len());

    for spec in specs {
        let ScSpecEntry::EventV0(event) = ScSpecEntry::from_xdr(spec, Limits::none()).unwrap()
        else {
            panic!("not an event spec");
        };
        let name = event.prefix_topics[0].to_utf8_string_lossy();
        let row = rows
            .iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("{name} is not in the spec's table"));
        let format = match event.data_format {
            ScSpecEventDataFormat::Map => "map",
            ScSpecEventDataFormat::Vec => "vec",
            ScSpecEventDataFormat::SingleValue => "single-value",
        };
        assert_eq!(
            row.topics,
            params(&event, ScSpecEventParamLocationV0::TopicList),
            "{name}"
        );
        assert_eq!(row.format, format, "{name}");
        assert_eq!(
            row.data,
            params(&event, ScSpecEventParamLocationV0::Data),
            "{name}"
        );
    }
}

#[test]
fn a_none_field_is_written_as_void() {
    let fixture = Fixture::unpaused();
    let owner = fixture.holder(0);
    let pid = fixture.create(
        &owner,
        &PoolTerms {
            manager: Some(fixture.account()),
            manager_allowance: 100,
            ..fixture.terms()
        },
    );

    fixture.client.set_manager(&pid, &None, &100);
    assert_eq!(
        data_field(&fixture.emitted().events()[0], "manager"),
        Some(ScVal::Void)
    );
    fixture.client.remove_token(&fixture.admin, &fixture.native);
    fixture
        .client
        .add_token(&fixture.admin, &fixture.native, &None);
    assert_eq!(
        data_field(&fixture.emitted().events()[0], "issuer"),
        Some(ScVal::Void)
    );
}

#[test]
fn a_paid_award_costs_its_measured_event_bytes() {
    let recipients = [g, c, m, w];

    assert_eq!(
        recipients.map(|recipient| paid_batch(FeeMode::FromRelease, 1, recipient, false)),
        [768, 760, 836, 828]
    );
    assert_eq!(
        recipients.map(|recipient| paid_batch(FeeMode::OnTop, 1, recipient, false)),
        [528, 520, 596, 588]
    );
}

// The event bytes of one award paid at once in a FromRelease pool whose fee
// account can't take the fee, so the fee is deferred.
fn deferred_fee_award(recipient: fn(&Fixture) -> MuxedAddress) -> u32 {
    let fixture = Fixture::unpaused();
    let terms = PoolTerms {
        fee_mode: FeeMode::FromRelease,
        ..fixture.terms()
    };
    let owner = fixture.holder(1_000);
    let pid = fixture.create(&owner, &terms);
    fixture.fund(&pid, &owner, 1_000);
    let item = AwardItem {
        pay_now: true,
        ..fixture.item_to(&recipient(&fixture), 1_000)
    };
    fixture.client.award(&owner, &pid, &fixture.batch([item]));
    let bytes = event_bytes(&fixture);
    assert_eq!(fixture.client.fee_owed(&fixture.usdc.address()), 25);
    bytes
}

#[test]
fn a_deferred_fee_costs_less_than_the_fee_transfer_it_replaces() {
    let recipients = [g, c, m, w];
    let paid = recipients.map(|recipient| paid_batch(FeeMode::FromRelease, 1, recipient, false));

    let deferred = recipients.map(deferred_fee_award);

    assert_eq!(deferred, [688, 680, 756, 748]);
    for (deferred, paid) in deferred.iter().zip(paid) {
        assert_eq!(paid - deferred, 80);
    }
}

fn funded_prize_pool() -> (Fixture, PoolTerms, BytesN<32>, Address) {
    let (fixture, terms) = prize_pool(FeeMode::FromRelease);
    let owner = fixture.holder(10_000);
    let pid = fixture.create(&owner, &terms);
    fixture.fund(&pid, &owner, 1_000);
    (fixture, terms, pid, owner)
}

// The event bytes of executing an overdue settlement.
fn settled(
    fixture: &Fixture,
    terms: &PoolTerms,
    pid: &BytesN<32>,
    actions: Vec<SettlementAction>,
) -> u32 {
    let actions = fixture.actions(actions);
    fixture.set_time(SETTLE_BY + terms.windows.settle_grace);
    let settlement = fixture.propose_settlement(pid, &Ground::Overdue, &actions);
    fixture.advance(terms.windows.settlement_notice);
    fixture.env.cost_estimate().budget().reset_unlimited();
    fixture
        .client
        .execute_settlement(&fixture.resolver, pid, &settlement, &actions);
    event_bytes(fixture)
}

fn settled_awards(count: u32, recipient: fn(&Fixture) -> MuxedAddress) -> u32 {
    let (fixture, terms, pid, _) = funded_prize_pool();
    let actions = (0..count)
        .map(|_| SettlementAction::Award(fixture.settlement_award_id(), recipient(&fixture), 50))
        .collect();
    settled(&fixture, &terms, &pid, actions)
}

fn settled_requests(count: u32, recipient: fn(&Fixture) -> MuxedAddress) -> u32 {
    let (fixture, terms, pid, owner) = funded_prize_pool();
    let items: Vec<AwardItem> = (0..count)
        .map(|_| fixture.item_to(&recipient(&fixture), 50))
        .collect();
    fixture.award(&owner, &pid, &items);
    let mut actions = Vec::new();
    for item in &items {
        let release = fixture.hash();
        fixture
            .client
            .request_payment(&pid, &item.award, &release, &50);
        fixture.client.dispute(&pid, &item.award, &release);
        actions.push(SettlementAction::PayRequest(item.award.clone(), release));
    }
    settled(&fixture, &terms, &pid, actions)
}

// Test assets have the code `aaa`. A token's transfer event names its asset
// as `CODE:ISSUER` in a topic, so a twelve-letter code adds this to each one.
fn twelve_letter_code_bytes() -> u32 {
    let topic = |code: &str| {
        let asset = std::format!("{code}:{}", "G".repeat(56));
        let xdr = ScVal::String(ScString(asset.try_into().unwrap()))
            .to_xdr(Limits::none())
            .unwrap();
        u32::try_from(xdr.len()).unwrap()
    };
    topic("ABCDEFGHIJKL") - topic("aaa")
}

#[test]
fn a_full_batch_fits_the_event_limit_for_every_recipient_and_asset_code() {
    // An item makes at most two transfers: the fee's and the recipient's.
    let room = InvocationResourceLimits::mainnet().contract_events_size_bytes
        - MAX_BATCH * 2 * twelve_letter_code_bytes();

    for recipient in [g, c, m, w] {
        assert!(paid_batch(FeeMode::OnTop, MAX_BATCH, recipient, false) <= room);
        assert!(paid_batch(FeeMode::FromRelease, MAX_BATCH, recipient, false) <= room);
        assert!(settled_awards(MAX_BATCH, recipient) <= room);
    }
    // A muxed recipient can't request payment.
    for recipient in [g, c] {
        assert!(settled_requests(MAX_BATCH, recipient) <= room);
    }
}

#[test]
fn a_settlement_costs_its_measured_event_bytes() {
    assert_eq!(
        [g, c].map(|recipient| settled_requests(1, recipient)),
        [1028, 1020]
    );
    assert_eq!(
        [g, c, m, w].map(|recipient| settled_awards(1, recipient)),
        [1008, 1000, 1076, 1068]
    );
}
