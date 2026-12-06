// SPDX-License-Identifier: MIT
use soroban_sdk::testutils::Events as _;
use soroban_sdk::xdr::{ContractEventBody, ScVal, TrustLineFlags};
use soroban_sdk::{contracttype, vec, Address, BytesN, MuxedAddress};

use crate::errors::PoolError;
use crate::events;
use crate::limits::{DAY, MAX_BATCH, STOP_MAX};
use crate::testutils::fixtures::{
    contract_error, edit_trustline, muxed, plain, trustline, Fixture, MUX_ID, START,
};
use crate::types::{AwardItem, FeeMode, PoolTerms, RefundItem};

struct Prizes {
    fixture: Fixture,
    owner: Address,
    pid: BytesN<32>,
}

impl Prizes {
    fn new(change: impl FnOnce(&mut PoolTerms)) -> Prizes {
        let fixture = Fixture::unpaused();
        fixture.accept_fees();
        let mut terms = fixture.terms();
        change(&mut terms);
        let owner = fixture.holder(2_000);
        let pid = fixture.create(&owner, &terms);
        fixture.fund(&pid, &owner, 1_000);
        Prizes {
            fixture,
            owner,
            pid,
        }
    }

    fn on_top() -> Prizes {
        Prizes::new(|_| {})
    }

    fn from_release() -> Prizes {
        Prizes::new(|terms| terms.fee_mode = FeeMode::FromRelease)
    }

    fn award(&self, items: impl AsRef<[AwardItem]>) {
        self.fixture.award(&self.owner, &self.pid, items);
    }

    fn release(&self, item: &AwardItem, amount: i128) {
        let expected_released = self.record_released(item);
        self.fixture.client.release(
            &self.owner,
            &self.pid,
            &item.award,
            &self.fixture.hash(),
            &amount,
            &expected_released,
        );
    }

    fn record_released(&self, item: &AwardItem) -> i128 {
        self.fixture
            .client
            .get_award(&self.pid, &item.award)
            .unwrap()
            .released
    }

    fn held(&self, item: &AwardItem) -> i128 {
        self.fixture
            .client
            .get_award(&self.pid, &item.award)
            .unwrap()
            .held
    }

    fn claim_unsigned(&self, item: &AwardItem) {
        self.fixture.env.set_auths(&[]);
        self.fixture.client.claim(&self.pid, &item.award);
        self.fixture.env.mock_all_auths();
    }

    fn claim_refusal(&self, item: &AwardItem) -> PoolError {
        contract_error(self.fixture.client.try_claim(&self.pid, &item.award))
    }
}

fn paid_to(fixture: &Fixture, recipient: &MuxedAddress, amount: i128) -> AwardItem {
    AwardItem {
        pay_now: true,
        ..fixture.item_to(recipient, amount)
    }
}

fn awarded(prizes: &Prizes, item: &AwardItem, fee: i128, paid: i128) -> events::Awarded {
    events::Awarded {
        pid: prizes.pid.clone(),
        award: item.award.clone(),
        to: item.recipient.address(),
        to_muxed_id: item.recipient.id(),
        amount: item.amount,
        released: item.amount,
        fee,
        paid,
    }
}

fn deferred(prizes: &Prizes, item: &AwardItem, held: i128) -> events::PaymentDeferred {
    events::PaymentDeferred {
        pid: prizes.pid.clone(),
        award: item.award.clone(),
        held,
    }
}

fn claimed(prizes: &Prizes, item: &AwardItem, paid: i128) -> events::Claimed {
    events::Claimed {
        pid: prizes.pid.clone(),
        award: item.award.clone(),
        to: item.recipient.address(),
        to_muxed_id: item.recipient.id(),
        paid,
    }
}

// The pool's questions to the token and its transfer attempts in the last
// call, whether or not a transfer landed.
fn asked_and_tried(fixture: &Fixture) -> (usize, usize) {
    fixture.asked_and_tried(&fixture.usdc.address())
}

// The Stellar Asset Contract's key for a contract's balance.
#[contracttype]
enum TokenKey {
    Balance(Address),
}

fn has_balance_entry(fixture: &Fixture, holder: &Address) -> bool {
    let key = TokenKey::Balance(holder.clone());
    fixture.env.as_contract(&fixture.usdc.address(), || {
        fixture.env.storage().persistent().has(&key)
    })
}

fn token_muxed_ids(fixture: &Fixture) -> std::vec::Vec<Option<u64>> {
    let transfers = fixture
        .env
        .events()
        .all()
        .filter_by_contract(&fixture.usdc.address());
    transfers
        .events()
        .iter()
        .map(|event| {
            let ContractEventBody::V0(body) = &event.body;
            let ScVal::Map(Some(data)) = &body.data else {
                return None;
            };
            data.iter()
                .find_map(|entry| match (&entry.key, &entry.val) {
                    (ScVal::Symbol(key), ScVal::U64(id))
                        if key.to_utf8_string_lossy() == "to_muxed_id" =>
                    {
                        Some(*id)
                    }
                    _ => None,
                })
        })
        .collect()
}

#[test]
fn pay_now_reaches_g_m_c_and_w_recipients() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let account = fixture.holder(0);
    let exchange = fixture.holder(0);
    let wallet = fixture.deployed_contract();
    let vault = fixture.deployed_contract();
    let items = [
        paid_to(fixture, &plain(&account), 100),
        paid_to(fixture, &muxed(&exchange), 200),
        paid_to(fixture, &plain(&wallet), 300),
        paid_to(fixture, &muxed(&vault), 400),
    ];

    prizes.award(&items);

    assert_eq!(
        fixture.emitted(),
        items
            .clone()
            .map(|item| fixture.event(awarded(&prizes, &item, 0, item.amount)))
    );
    assert_eq!(
        token_muxed_ids(fixture),
        [None, Some(MUX_ID), None, Some(MUX_ID)]
    );
    assert_eq!(
        [&account, &exchange, &wallet, &vault].map(|payee| fixture.balance(payee)),
        [100, 200, 300, 400]
    );
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn a_payee_without_a_trustline_is_held_until_claimed() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let newcomer = fixture.account();
    let items = [
        fixture.paid_item(&fixture.holder(0), 500),
        fixture.paid_item(&newcomer, 300),
        fixture.paid_item(&fixture.holder(0), 200),
    ];

    prizes.award(&items);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(awarded(&prizes, &items[0], 0, 500)),
            fixture.event(deferred(&prizes, &items[1], 300)),
            fixture.event(awarded(&prizes, &items[1], 0, 0)),
            fixture.event(awarded(&prizes, &items[2], 0, 200)),
        ]
    );
    assert_eq!(prizes.held(&items[1]), 300);
    assert_eq!(fixture.balance(&fixture.pool), 300);
    fixture.assert_books();
    assert_eq!(prizes.claim_refusal(&items[1]), PoolError::TransferFailed);
    assert_eq!(prizes.held(&items[1]), 300);
    trustline(&fixture.env, &newcomer, &fixture.usdc, true);

    prizes.claim_unsigned(&items[1]);

    assert_eq!(fixture.env.auths(), []);
    assert_eq!(
        fixture.emitted(),
        [fixture.event(claimed(&prizes, &items[1], 300))]
    );
    assert_eq!(fixture.balance(&newcomer), 300);
    assert_eq!(prizes.held(&items[1]), 0);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
    assert_eq!(prizes.claim_refusal(&items[1]), PoolError::WrongState);
}

#[test]
fn a_payee_at_its_limit_or_held_to_its_liabilities_is_held() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let capped = fixture.holder(0);
    edit_trustline(&fixture.env, &capped, &fixture.usdc, |line| {
        line.limit = 100
    });
    let restricted = fixture.holder(0);
    edit_trustline(&fixture.env, &restricted, &fixture.usdc, |line| {
        line.flags = TrustLineFlags::AuthorizedToMaintainLiabilitiesFlag as u32
    });
    let items = [
        fixture.paid_item(&capped, 300),
        fixture.paid_item(&restricted, 200),
    ];

    prizes.award(&items);

    assert_eq!(items.clone().map(|item| prizes.held(&item)), [300, 200]);
    assert_eq!(fixture.balance(&fixture.pool), 1_000);
    fixture.assert_books();
}

#[test]
fn one_deauthorized_payee_in_a_full_batch_is_held() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let winners: std::vec::Vec<Address> = (0..MAX_BATCH).map(|_| fixture.holder(0)).collect();
    fixture.deauthorize(&winners[7]);
    let items: std::vec::Vec<AwardItem> = winners
        .iter()
        .map(|winner| fixture.paid_item(winner, 25))
        .collect();
    // The harness records auths on a shadow budget that a full batch paid at
    // once runs out of; the host still meters the call itself.
    fixture.env.cost_estimate().budget().reset_unlimited();

    prizes.award(&items);

    let batch = MAX_BATCH as usize;
    assert_eq!(asked_and_tried(fixture), (batch, batch - 1));

    let mut expected = std::vec::Vec::new();
    for (index, item) in items.iter().enumerate() {
        if index == 7 {
            expected.push(fixture.event(deferred(&prizes, item, 25)));
            expected.push(fixture.event(awarded(&prizes, item, 0, 0)));
        } else {
            expected.push(fixture.event(awarded(&prizes, item, 0, 25)));
        }
    }
    assert_eq!(fixture.emitted(), expected);
    assert_eq!(fixture.balance(&winners[7]), 0);
    assert_eq!(fixture.balance(&winners[8]), 25);
    assert_eq!(fixture.balance(&fixture.pool), 575);
    fixture.assert_books();
}

#[test]
fn a_muxed_payee_deauthorized_after_award_is_held_and_claimed_with_its_id() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let exchange = fixture.holder(0);
    let item = fixture.item_to(&muxed(&exchange), 300);
    prizes.award([item.clone()]);
    fixture.deauthorize(&exchange);
    let release = fixture.hash();

    fixture
        .client
        .release(&prizes.owner, &prizes.pid, &item.award, &release, &300, &0);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(deferred(&prizes, &item, 300)),
            fixture.event(events::Released {
                pid: prizes.pid.clone(),
                award: item.award.clone(),
                release,
                to: exchange.clone(),
                to_muxed_id: Some(MUX_ID),
                released: 300,
                fee: 0,
                paid: 0,
            }),
        ]
    );
    fixture.assert_books();
    assert_eq!(prizes.claim_refusal(&item), PoolError::TransferFailed);
    fixture.reauthorize(&exchange);

    prizes.claim_unsigned(&item);

    assert_eq!(
        fixture.emitted(),
        [fixture.event(claimed(&prizes, &item, 300))]
    );
    assert_eq!(token_muxed_ids(fixture), [Some(MUX_ID)]);
    assert_eq!(fixture.balance(&exchange), 300);
    fixture.assert_books();
}

#[test]
fn a_contract_payee_the_issuer_deauthorized_is_held_at_execute() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let wallet = fixture.deployed_contract();
    let item = fixture.item(&wallet, 400);
    prizes.award([item.clone()]);
    let release = fixture.hash();
    fixture.client.schedule(
        &prizes.owner,
        &prizes.pid,
        &item.award,
        &release,
        &400,
        &(START + DAY),
    );
    fixture.track_release(&prizes.pid, &item.award, &release);
    fixture.deauthorize(&wallet);
    fixture.set_time(START + DAY);

    fixture.client.execute(&prizes.pid, &item.award, &release);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(deferred(&prizes, &item, 400)),
            fixture.event(events::Executed {
                pid: prizes.pid.clone(),
                award: item.award.clone(),
                release,
                to: wallet.clone(),
                to_muxed_id: None,
                released: 400,
                fee: 0,
                paid: 0,
            }),
        ]
    );
    assert_eq!(prizes.held(&item), 400);
    fixture.assert_books();
    fixture.reauthorize(&wallet);
    prizes.claim_unsigned(&item);
    assert_eq!(fixture.balance(&wallet), 400);
    fixture.assert_books();
}

#[test]
fn from_release_fees_are_floored_and_paid_to_the_fee_account() {
    let prizes = Prizes::from_release();
    let fixture = &prizes.fixture;
    let builder = fixture.holder(0);
    let item = fixture.item(&builder, 1_000);
    prizes.award([item.clone()]);

    for (gross, fee) in [(399, 9), (40, 1), (39, 0), (522, 13)] {
        let builder_before = fixture.balance(&builder);
        let fees_before = fixture.balance(&fixture.fee_account);
        let expected_released = prizes.record_released(&item);
        let release = fixture.hash();

        fixture.client.release(
            &prizes.owner,
            &prizes.pid,
            &item.award,
            &release,
            &gross,
            &expected_released,
        );

        assert_eq!(
            fixture.emitted(),
            [fixture.event(events::Released {
                pid: prizes.pid.clone(),
                award: item.award.clone(),
                release,
                to: builder.clone(),
                to_muxed_id: None,
                released: gross,
                fee,
                paid: gross - fee,
            })]
        );
        assert_eq!(fixture.balance(&builder) - builder_before, gross - fee);
        assert_eq!(fixture.balance(&fixture.fee_account) - fees_before, fee);
        fixture.assert_books();
    }
    assert_eq!(fixture.balance(&builder), 977);
    assert_eq!(fixture.balance(&fixture.pool), 0);
}

#[test]
fn on_top_pools_take_no_fee_at_release() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let builder = fixture.holder(0);
    let item = fixture.item(&builder, 1_000);
    prizes.award([item.clone()]);
    let fees_before = fixture.balance(&fixture.fee_account);

    prizes.release(&item, 1_000);

    assert_eq!(fixture.balance(&builder), 1_000);
    assert_eq!(fixture.balance(&fixture.fee_account), fees_before);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn a_release_fee_the_fee_account_cannot_take_is_owed() {
    let prizes = Prizes::from_release();
    let fixture = &prizes.fixture;
    let usdc = fixture.usdc.address();
    let fee_account = fixture.account();
    fixture.client.set_fee_account(&fixture.admin, &fee_account);
    let builder = fixture.holder(0);
    let item = fixture.item(&builder, 1_000);
    prizes.award([item.clone()]);

    prizes.release(&item, 1_000);

    assert_eq!(fixture.balance(&builder), 975);
    assert_eq!(fixture.client.fee_owed(&usdc), 25);
    assert_eq!(fixture.balance(&fixture.pool), 25);
    fixture.assert_books();
    trustline(&fixture.env, &fee_account, &fixture.usdc, true);
    fixture.client.sweep_fees(&usdc);
    assert_eq!(fixture.balance(&fee_account), 25);
    fixture.assert_books();
}

#[test]
fn a_held_payment_is_net_and_its_claim_takes_no_fee() {
    let prizes = Prizes::from_release();
    let fixture = &prizes.fixture;
    let newcomer = fixture.account();
    let item = fixture.paid_item(&newcomer, 1_000);

    prizes.award([item.clone()]);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(deferred(&prizes, &item, 975)),
            fixture.event(awarded(&prizes, &item, 25, 0)),
        ]
    );
    assert_eq!(fixture.balance(&fixture.fee_account), 25);
    assert_eq!(prizes.held(&item), 975);
    fixture.assert_books();
    trustline(&fixture.env, &newcomer, &fixture.usdc, true);
    prizes.claim_unsigned(&item);
    assert_eq!(fixture.balance(&newcomer), 975);
    assert_eq!(fixture.balance(&fixture.fee_account), 25);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn held_payments_survive_a_cancel_and_stay_claimable() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let backer = fixture.holder(1_000);
    let contribution = fixture.fund(&prizes.pid, &backer, 500);
    let newcomer = fixture.account();
    let item = fixture.paid_item(&newcomer, 600);
    prizes.award([item.clone()]);
    let owner_before = fixture.balance(&prizes.owner);

    fixture.client.cancel(&prizes.pid);
    fixture.assert_books();
    fixture.client.refund(
        &prizes.pid,
        &vec![
            &fixture.env,
            RefundItem {
                from: backer.clone(),
                contribution,
            },
        ],
    );

    let pool = fixture.client.get_pool(&prizes.pid).unwrap();
    assert_eq!((pool.refundable, pool.residual_held), (500, 0));
    assert_eq!(fixture.balance(&prizes.owner) - owner_before, 400);
    assert_eq!(fixture.balance(&backer), 488 + 500);
    assert_eq!(prizes.held(&item), 600);
    fixture.assert_books();
    trustline(&fixture.env, &newcomer, &fixture.usdc, true);

    prizes.claim_unsigned(&item);

    assert_eq!(fixture.balance(&newcomer), 600);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn claim_is_open_during_the_pause_and_blocked_by_the_stop() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let newcomer = fixture.account();
    let item = fixture.paid_item(&newcomer, 100);
    prizes.award([item.clone()]);
    trustline(&fixture.env, &newcomer, &fixture.usdc, true);

    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    assert_eq!(prizes.claim_refusal(&item), PoolError::Stopped);
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.pause_entries(&fixture.admin);
    prizes.claim_unsigned(&item);

    assert_eq!(fixture.balance(&newcomer), 100);
    fixture.assert_books();
}

#[test]
fn claim_refusals() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let item = fixture.paid_item(&fixture.holder(0), 100);
    prizes.award([item.clone()]);

    assert_eq!(prizes.claim_refusal(&item), PoolError::WrongState);
    assert_eq!(
        prizes.claim_refusal(&fixture.item(&fixture.holder(0), 1)),
        PoolError::NotFound
    );
    assert_eq!(
        contract_error(fixture.client.try_claim(&fixture.hash(), &item.award)),
        PoolError::NotFound
    );
}

#[test]
fn a_g_without_a_trustline_is_held_without_a_transfer() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let newcomer = fixture.account();
    let item = fixture.paid_item(&newcomer, 300);

    prizes.award([item.clone()]);

    assert_eq!(asked_and_tried(fixture), (1, 0));
    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(deferred(&prizes, &item, 300)),
            fixture.event(awarded(&prizes, &item, 0, 0)),
        ]
    );
    assert_eq!(prizes.held(&item), 300);
    assert_eq!(fixture.balance(&fixture.pool), 1_000);
    fixture.assert_books();
    trustline(&fixture.env, &newcomer, &fixture.usdc, true);

    prizes.claim_unsigned(&item);

    assert_eq!(asked_and_tried(fixture), (0, 1));
    assert_eq!(fixture.balance(&newcomer), 300);
    assert_eq!(prizes.held(&item), 0);
    fixture.assert_books();
}

// A transfer the token refuses is rolled back, but the pool's own balance it
// debited stays in the footprint as written, and simulation leaves its bytes
// out. A held payout writes nothing an award paid later doesn't.
#[test]
fn a_held_payout_writes_only_what_an_unpaid_award_writes() {
    let written = |pay_now: bool| {
        let prizes = Prizes::on_top();
        let fixture = &prizes.fixture;
        let item = AwardItem {
            pay_now,
            ..fixture.item(&fixture.account(), 300)
        };
        prizes.award([item.clone()]);
        let resources = fixture.env.cost_estimate().resources();
        assert_eq!(prizes.held(&item), if pay_now { 300 } else { 0 });
        (resources.write_entries, resources.write_bytes)
    };

    assert_eq!(written(true), written(false));
}

#[test]
fn a_deauthorized_g_is_held_without_a_transfer() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let revoked = fixture.holder(0);
    fixture.deauthorize(&revoked);
    let restricted = fixture.holder(0);
    edit_trustline(&fixture.env, &restricted, &fixture.usdc, |line| {
        line.flags = TrustLineFlags::AuthorizedToMaintainLiabilitiesFlag as u32
    });

    for (payee, amount) in [(&revoked, 300), (&restricted, 200)] {
        let item = fixture.paid_item(payee, amount);
        prizes.award([item.clone()]);

        assert_eq!(asked_and_tried(fixture), (1, 0));
        assert_eq!(
            fixture.emitted(),
            [
                fixture.event(deferred(&prizes, &item, amount)),
                fixture.event(awarded(&prizes, &item, 0, 0)),
            ]
        );
        assert_eq!(prizes.held(&item), amount);
        fixture.assert_books();
    }
    fixture.reauthorize(&revoked);
    let item = fixture.paid_item(&revoked, 100);
    prizes.award([item.clone()]);
    assert_eq!(asked_and_tried(fixture), (1, 1));
    assert_eq!(fixture.balance(&revoked), 100);
    fixture.assert_books();
}

#[test]
fn a_c_the_issuer_deauthorized_is_held_without_a_transfer() {
    let prizes = Prizes::from_release();
    let fixture = &prizes.fixture;
    let wallet = fixture.deployed_contract();
    fixture.deauthorize(&wallet);
    assert!(has_balance_entry(fixture, &wallet));
    let item = fixture.paid_item(&wallet, 400);

    prizes.award([item.clone()]);

    // The token is asked about the fee account and the wallet, and the one
    // transfer is the fee's.
    assert_eq!(asked_and_tried(fixture), (2, 1));
    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(deferred(&prizes, &item, 390)),
            fixture.event(awarded(&prizes, &item, 10, 0)),
        ]
    );
    assert_eq!(prizes.held(&item), 390);
    assert_eq!(fixture.balance(&wallet), 0);
    fixture.assert_books();
    fixture.reauthorize(&wallet);
    prizes.claim_unsigned(&item);
    assert_eq!(fixture.balance(&wallet), 390);
    fixture.assert_books();
}

#[test]
fn a_c_with_no_balance_yet_is_paid() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let wallet = fixture.deployed_contract();
    let vault = fixture.deployed_contract();
    assert!(!has_balance_entry(fixture, &wallet));
    let items = [
        paid_to(fixture, &plain(&wallet), 300),
        paid_to(fixture, &muxed(&vault), 200),
    ];

    prizes.award(&items);

    assert_eq!(asked_and_tried(fixture), (2, 2));
    assert_eq!(
        fixture.emitted(),
        items
            .clone()
            .map(|item| fixture.event(awarded(&prizes, &item, 0, item.amount)))
    );
    assert!(has_balance_entry(fixture, &wallet));
    assert_eq!(fixture.balance(&wallet), 300);
    assert_eq!(fixture.balance(&vault), 200);
    assert_eq!(items.clone().map(|item| prizes.held(&item)), [0, 0]);
    fixture.assert_books();
}

#[test]
fn a_g_with_a_trustline_is_paid_after_the_token_is_asked() {
    let prizes = Prizes::from_release();
    let fixture = &prizes.fixture;
    let winner = fixture.holder(0);
    let item = fixture.paid_item(&winner, 400);

    prizes.award([item.clone()]);

    // The fee account is asked before the fee, and the winner before its pay.
    assert_eq!(asked_and_tried(fixture), (2, 2));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(awarded(&prizes, &item, 10, 390))]
    );
    assert_eq!(fixture.balance(&winner), 390);
    assert_eq!(prizes.held(&item), 0);
    fixture.assert_books();
}

#[test]
fn a_g_at_its_limit_is_held_after_the_token_refuses_the_transfer() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let capped = fixture.holder(0);
    edit_trustline(&fixture.env, &capped, &fixture.usdc, |line| {
        line.limit = 100
    });
    let item = fixture.paid_item(&capped, 300);

    prizes.award([item.clone()]);

    // The trustline is authorized, so only the transfer finds the limit.
    assert_eq!(asked_and_tried(fixture), (1, 1));
    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(deferred(&prizes, &item, 300)),
            fixture.event(awarded(&prizes, &item, 0, 0)),
        ]
    );
    assert_eq!(prizes.held(&item), 300);
    assert_eq!(fixture.balance(&capped), 0);
    fixture.assert_books();
}

#[test]
fn every_payout_path_asks_the_token_before_paying() {
    let prizes = Prizes::on_top();
    let fixture = &prizes.fixture;
    let newcomer = fixture.account();
    let item = fixture.item(&newcomer, 900);
    prizes.award([item.clone()]);
    assert_eq!(asked_and_tried(fixture), (0, 0));

    prizes.release(&item, 300);
    assert_eq!(asked_and_tried(fixture), (1, 0));

    let release = fixture.hash();
    fixture.client.schedule(
        &prizes.owner,
        &prizes.pid,
        &item.award,
        &release,
        &300,
        &(START + DAY),
    );
    fixture.track_release(&prizes.pid, &item.award, &release);
    fixture.set_time(START + DAY);
    fixture.client.execute(&prizes.pid, &item.award, &release);
    assert_eq!(asked_and_tried(fixture), (1, 0));
    assert_eq!(prizes.held(&item), 600);
    fixture.assert_books();

    trustline(&fixture.env, &newcomer, &fixture.usdc, true);
    prizes.release(&item, 300);
    assert_eq!(asked_and_tried(fixture), (1, 1));
    assert_eq!(fixture.balance(&newcomer), 300);
    assert_eq!(prizes.held(&item), 600);
    fixture.assert_books();
}
