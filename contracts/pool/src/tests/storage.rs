// SPDX-License-Identifier: MIT
use std::string::String;
use std::vec::Vec;

use soroban_sdk::testutils::MuxedAddress as _;
use soroban_sdk::xdr::{
    Limits, ReadXdr, ScAddress, ScSpecEntry, ScSpecUdtUnionCaseV0, ScVal, WriteXdr,
};
use soroban_sdk::{vec, Bytes, IntoVal, MuxedAddress, TryFromVal, Val};

use crate::events;
use crate::storage::{LegacyKey, PoolKey};
use crate::testutils::events_v1_8_0;
use crate::testutils::fixtures::{DataKey, Fixture, START};
use crate::types::{Award, DueItem, Pool};

fn union_case_names(spec: &[u8]) -> Vec<String> {
    let ScSpecEntry::UdtUnionV0(union) = ScSpecEntry::from_xdr(spec, Limits::none()).unwrap()
    else {
        panic!("not a union spec");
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

fn event_topics(spec: &[u8]) -> Vec<String> {
    let ScSpecEntry::EventV0(event) = ScSpecEntry::from_xdr(spec, Limits::none()).unwrap() else {
        panic!("not an event spec");
    };
    event
        .prefix_topics
        .iter()
        .map(|topic| topic.to_utf8_string_lossy())
        .collect()
}

pub(super) fn pool_event_specs() -> Vec<Vec<u8>> {
    std::vec![
        events::Initialized::spec_xdr().to_vec(),
        events::AdminProposed::spec_xdr().to_vec(),
        events::AdminChanged::spec_xdr().to_vec(),
        events::DefaultFeeSet::spec_xdr().to_vec(),
        events::FeeAccountSet::spec_xdr().to_vec(),
        events::FeeAuthoritySet::spec_xdr().to_vec(),
        events::FeeGranted::spec_xdr().to_vec(),
        events::ResolverSet::spec_xdr().to_vec(),
        events::TokenAdded::spec_xdr().to_vec(),
        events::TokenRemoved::spec_xdr().to_vec(),
        events::EntriesPaused::spec_xdr().to_vec(),
        events::EntriesUnpaused::spec_xdr().to_vec(),
        events::Stopped::spec_xdr().to_vec(),
        events::StopLifted::spec_xdr().to_vec(),
        events::TimelockSet::spec_xdr().to_vec(),
        events::UpgradeProposed::spec_xdr().to_vec(),
        events::UpgradeCancelled::spec_xdr().to_vec(),
        events::UpgradeCompleted::spec_xdr().to_vec(),
        events::UpgradesRenounced::spec_xdr().to_vec(),
        events::GuardianProposed::spec_xdr().to_vec(),
        events::GuardianProposalCancelled::spec_xdr().to_vec(),
        events::GuardianUpgradeCancelled::spec_xdr().to_vec(),
        events::GuardianStopLifted::spec_xdr().to_vec(),
        events::GuardianAdminCancelled::spec_xdr().to_vec(),
        events::GuardianResolverCancelled::spec_xdr().to_vec(),
        events::PoolCreated::spec_xdr().to_vec(),
        events::Funded::spec_xdr().to_vec(),
        events::FeesSwept::spec_xdr().to_vec(),
        events::FeeDeferred::spec_xdr().to_vec(),
        events::SettleByExtended::spec_xdr().to_vec(),
        events::GoalExtended::spec_xdr().to_vec(),
        events::Withdrawn::spec_xdr().to_vec(),
        events::ContributionWithdrawn::spec_xdr().to_vec(),
        events::Cancelled::spec_xdr().to_vec(),
        events::Refunded::spec_xdr().to_vec(),
        events::ResidualClaimed::spec_xdr().to_vec(),
        events::Awarded::spec_xdr().to_vec(),
        events::Raised::spec_xdr().to_vec(),
        events::Reduced::spec_xdr().to_vec(),
        events::ReleaseRequested::spec_xdr().to_vec(),
        events::Released::spec_xdr().to_vec(),
        events::PaymentDeferred::spec_xdr().to_vec(),
        events::Claimed::spec_xdr().to_vec(),
        events::Scheduled::spec_xdr().to_vec(),
        events::Executed::spec_xdr().to_vec(),
        events::ScheduleCancelled::spec_xdr().to_vec(),
        events::Expired::spec_xdr().to_vec(),
        events::ManagerSet::spec_xdr().to_vec(),
        events::PaymentRequested::spec_xdr().to_vec(),
        events::Disputed::spec_xdr().to_vec(),
        events::SettlementRequested::spec_xdr().to_vec(),
        events::SettlementRequestDeclined::spec_xdr().to_vec(),
        events::SettlementProposed::spec_xdr().to_vec(),
        events::SettlementExecuted::spec_xdr().to_vec(),
        events::SettlementWithdrawn::spec_xdr().to_vec(),
        events::SettlementExpired::spec_xdr().to_vec(),
    ]
}

#[test]
fn pool_keys_share_only_admin_with_events_v1_8_0() {
    let shared: Vec<String> = union_case_names(&PoolKey::spec_xdr())
        .into_iter()
        .filter(|name| events_v1_8_0::KEYS.contains(&name.as_str()))
        .collect();

    assert_eq!(shared, ["Admin"]);
    assert_eq!(union_case_names(&LegacyKey::spec_xdr()), ["Version"]);
}

#[test]
fn pool_event_topics_are_disjoint_from_events_v1_8_0() {
    let declared = include_str!("../events.rs")
        .matches("#[contractevent")
        .count();
    let specs = pool_event_specs();
    assert_eq!(specs.len(), declared);

    for spec in specs {
        let topics = event_topics(&spec);
        assert_eq!(topics.len(), 1);
        assert!(
            !events_v1_8_0::TOPICS.contains(&topics[0].as_str()),
            "{} is an events v1.8.0 topic",
            topics[0]
        );
    }
}

#[test]
fn shared_keys_encode_as_the_events_keys() {
    let fixture = Fixture::deployed();
    let encode = |key: Val| ScVal::try_from_val(&fixture.env, &key).unwrap();

    assert_eq!(
        encode(PoolKey::Admin.into_val(&fixture.env)),
        encode(DataKey::Admin.into_val(&fixture.env))
    );
    assert_eq!(
        encode(LegacyKey::Version.into_val(&fixture.env)),
        encode(DataKey::Version.into_val(&fixture.env))
    );
}

#[test]
fn pool_key_is_the_sha256_of_the_owner_scval_and_pool_id() {
    let fixture = Fixture::deployed();
    let owner = fixture.account();
    let pool_id = fixture.hash();
    let owner_xdr = ScVal::Address(ScAddress::from(&owner))
        .to_xdr(Limits::none())
        .unwrap();
    let mut preimage = Bytes::from_slice(&fixture.env, &owner_xdr);
    preimage.append(&Bytes::from(&pool_id));

    assert_eq!(
        fixture.client.pool_key(&owner, &pool_id),
        fixture.env.crypto().sha256(&preimage).to_bytes()
    );
    assert_ne!(
        fixture.client.pool_key(&owner, &pool_id),
        fixture.client.pool_key(&fixture.account(), &pool_id)
    );
}

#[test]
fn awards_store_muxed_recipients_and_due_schedules() {
    let fixture = Fixture::deployed();
    let pid = fixture.hash();
    let env = &fixture.env;
    let award = |recipient: MuxedAddress| Award {
        recipient,
        amount: 300,
        released: 0,
        scheduled: 0,
        held: 0,
        due: vec![
            env,
            DueItem {
                amount: 100,
                due_at: START,
            },
            DueItem {
                amount: 200,
                due_at: START + 1,
            },
        ],
        expires_at: None,
        open_request: None,
        by_manager: false,
    };
    let awards = [
        award(MuxedAddress::new(fixture.account(), 7)),
        award(MuxedAddress::new(fixture.deployed_contract(), 7)),
    ];

    for (index, stored) in awards.iter().enumerate() {
        let key = PoolKey::Award(pid.clone(), fixture.hash());
        let read: Option<Award> = env.as_contract(&fixture.pool, || {
            env.storage().persistent().set(&key, stored);
            env.storage().persistent().get(&key)
        });
        assert_eq!(read.as_ref(), Some(stored), "award {index}");
    }
}

#[test]
fn pools_round_trip_through_storage() {
    let fixture = Fixture::deployed();
    let owner = fixture.account();
    let pool_id = fixture.hash();

    fixture.store_pool(&owner, &pool_id);

    let key = PoolKey::Pool(fixture.client.pool_key(&owner, &pool_id));
    let read: Option<Pool> = fixture.env.as_contract(&fixture.pool, || {
        fixture.env.storage().persistent().get(&key)
    });
    assert_eq!(read, Some(fixture.pool_record(&owner, &pool_id)));
}
