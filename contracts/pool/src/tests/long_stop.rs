// SPDX-License-Identifier: MIT
use soroban_sdk::{BytesN, Vec};

use crate::errors::PoolError;
use crate::events;
use crate::limits::DAY;
use crate::testutils::fixtures::{contract_error, trustline, Fixture, SETTLE_BY};
use crate::types::{
    AwardItem, CancelReason, EntryState, Ground, PoolStatus, PoolTerms, RefundItem,
    SettlementAction, SettlementState,
};

const REVIEW: u64 = 14 * DAY;

#[test]
fn a_grant_winds_down_from_the_long_stop_with_no_role() {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let owner = fixture.holder(20_000);
    let pid = fixture.create(
        &owner,
        &PoolTerms {
            review_secs: REVIEW,
            ..fixture.terms()
        },
    );
    fixture.fund(&pid, &owner, 6_000);
    let backers = [fixture.holder(2_000), fixture.holder(4_000)];
    let contributions = [
        fixture.fund(&pid, &backers[0], 1_000),
        fixture.fund(&pid, &backers[1], 3_000),
    ];
    let newcomer = fixture.account();
    let disputed_award = fixture.item(&fixture.holder(0), 2_000);
    let requested_award = fixture.item(&fixture.holder(0), 1_000);
    let late_award = fixture.item(&fixture.holder(0), 700);
    let held_award = fixture.paid_item(&newcomer, 500);
    fixture.award(
        &owner,
        &pid,
        [
            disputed_award.clone(),
            requested_award.clone(),
            late_award.clone(),
            held_award.clone(),
        ],
    );
    let request = |item: &AwardItem, amount: i128| {
        let release = fixture.hash();
        fixture
            .client
            .request_payment(&pid, &item.award, &release, &amount);
        fixture.track_release(&pid, &item.award, &release);
        release
    };
    let disputed = request(&disputed_award, 500);
    fixture
        .client
        .dispute(&pid, &disputed_award.award, &disputed);
    let requested = request(&requested_award, 300);
    let scheduled: BytesN<32> = fixture.hash();
    fixture.client.schedule(
        &owner,
        &pid,
        &requested_award.award,
        &scheduled,
        &200,
        &SETTLE_BY,
    );
    fixture.track_release(&pid, &requested_award.award, &scheduled);
    fixture.set_time(SETTLE_BY + 14 * DAY);
    let settlement = fixture.propose_settlement(
        &pid,
        &Ground::Overdue,
        &fixture.actions([SettlementAction::Cancel]),
    );
    let long_stop = fixture.client.get_pool(&pid).unwrap().long_stop();
    fixture.set_time(long_stop - DAY);
    let late = request(&late_award, 700);
    fixture.assert_books();

    fixture.env.set_auths(&[]);
    fixture.set_time(long_stop - 1);
    assert_eq!(
        contract_error(fixture.client.try_expire(&pid, &disputed_award.award)),
        PoolError::TooEarly
    );
    assert!(fixture
        .client
        .try_cancel_scheduled(&pid, &disputed_award.award, &disputed)
        .is_err());
    assert!(fixture.client.try_cancel(&pid).is_err());
    fixture.set_time(long_stop);

    fixture
        .client
        .cancel_scheduled(&pid, &disputed_award.award, &disputed);
    fixture
        .client
        .execute(&pid, &requested_award.award, &requested);
    fixture
        .client
        .execute(&pid, &requested_award.award, &scheduled);
    fixture.assert_books();
    for item in [&disputed_award, &requested_award] {
        fixture.client.expire(&pid, &item.award);
    }
    assert_eq!(
        contract_error(fixture.client.try_expire(&pid, &late_award.award)),
        PoolError::WrongState
    );
    assert_eq!(
        contract_error(fixture.client.try_cancel(&pid)),
        PoolError::WrongState
    );
    assert_eq!(
        contract_error(fixture.client.try_execute(&pid, &late_award.award, &late)),
        PoolError::TooEarly
    );
    fixture.set_time(long_stop - DAY + REVIEW);
    fixture.client.execute(&pid, &late_award.award, &late);
    fixture.assert_books();
    let owner_before = fixture.balance(&owner);

    fixture.client.cancel(&pid);

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Cancelled {
            pid: pid.clone(),
            reason: CancelReason::LongStop,
            refundable: 4_000,
            residual: 4_300,
            residual_paid: 4_300,
        })]
    );
    let mut items = Vec::new(&fixture.env);
    for (from, contribution) in backers.iter().zip(&contributions) {
        items.push_back(RefundItem {
            from: from.clone(),
            contribution: contribution.clone(),
        });
    }
    fixture.client.refund(&pid, &items);
    trustline(&fixture.env, &newcomer, &fixture.usdc, true);
    fixture.client.claim(&pid, &held_award.award);
    assert_eq!(fixture.env.auths(), []);
    fixture.env.mock_all_auths();

    let entry = |item: &AwardItem, release: &BytesN<32>| {
        fixture
            .client
            .get_release(&pid, &item.award, release)
            .unwrap()
            .state
    };
    assert_eq!(entry(&disputed_award, &disputed), EntryState::Voided);
    assert_eq!(entry(&requested_award, &requested), EntryState::Executed);
    assert_eq!(entry(&late_award, &late), EntryState::Executed);
    let pool = fixture.client.get_pool(&pid).unwrap();
    assert_eq!(pool.status, PoolStatus::Cancelled);
    assert_eq!((pool.allocated, pool.released), (1_700, 1_700));
    assert_eq!(pool.pending_settlement, None);
    assert_eq!(fixture.balance(&owner) - owner_before, 4_300);
    assert_eq!(
        backers.map(|backer| fixture.balance(&backer)),
        [2_000 - 25, 4_000 - 75]
    );
    assert_eq!(fixture.balance(&newcomer), 500);
    fixture.assert_books();
    fixture
        .client
        .withdraw_settlement(&fixture.resolver, &pid, &settlement);
    assert_eq!(
        fixture
            .client
            .get_settlement(&pid, &settlement)
            .unwrap()
            .state,
        SettlementState::Withdrawn
    );
}
