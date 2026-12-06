// SPDX-License-Identifier: MIT
use soroban_sdk::testutils::BytesN as _;
use soroban_sdk::{Address, BytesN, IntoVal};

use crate::entries::{self, name};
use crate::events_v1_8_0::{EventStatus, ReleaseKind};
use crate::mainnet::{Replay, NATIVE, USDC};

const REFUND_BATCH: u32 = 15;

impl Replay {
    /// The drain through 1.8.0's own entrypoints, in the runbook's order:
    /// ceremony 0 deregisters every token, then each winner claims its prize,
    /// each owner cancels what is left of its event, the crank refunds
    /// partners, each contributor claims a held refund, and ceremony 1 pauses.
    /// On a capture taken after the drain on chain, every step finds nothing
    /// to do.
    pub fn drain(&self) {
        let env = &self.env;
        let v1 = self.events_v1();

        let tokens: std::vec::Vec<Address> = (0..v1.supported_token_count())
            .filter_map(|index| v1.supported_token_at(&index))
            .collect();
        for token in tokens {
            self.signed(
                &self.admin,
                &self.events,
                "deregister_supported_token",
                (token.clone(),),
                || v1.deregister_supported_token(&token),
            );
        }

        for (event, winners, _) in self.views() {
            let id = event.id;
            if event.status == EventStatus::Active && event.release_kind == ReleaseKind::Single {
                for winner in winners.iter().filter(|winner| winner.paid_at.is_none()) {
                    self.open_payee(&winner.recipient, &event.token);
                    let op: BytesN<32> = BytesN::random(env);
                    self.signed(
                        &winner.recipient,
                        &self.events,
                        "claim_prize",
                        (id, winner.position, op.clone()),
                        || v1.claim_prize(&id, &winner.position, &op),
                    );
                }
            }
            if v1.get_event(&id).status == EventStatus::Active {
                let manager = v1.get_manager(&id);
                self.open_payee(&event.owner, &event.token);
                let op: BytesN<32> = BytesN::random(env);
                self.signed(
                    &manager,
                    &self.events,
                    "start_cancel",
                    (id, op.clone()),
                    || v1.start_cancel(&id, &op),
                );
            }
            if v1.get_event(&id).status == EventStatus::Cancelling {
                for (contributor, _, _) in &self.views_of(id) {
                    self.open_payee(contributor, &event.token);
                }
                while v1.process_cancel_batch(&id, &REFUND_BATCH, &BytesN::random(env)) > 0 {}
                v1.finalize_cancel(&id, &BytesN::random(env));
            }
            for (contributor, _, held) in self.views_of(id) {
                if held > 0 {
                    self.open_payee(&contributor, &event.token);
                    let op: BytesN<32> = BytesN::random(env);
                    self.signed(
                        &contributor,
                        &self.events,
                        "claim_refund",
                        (id, contributor.clone(), op.clone()),
                        || v1.claim_refund(&id, &contributor, &op),
                    );
                }
            }
        }

        if !v1.is_paused() {
            self.signed(&self.admin, &self.events, "pause", (), || v1.pause());
        }
    }

    fn views_of(&self, id: u64) -> std::vec::Vec<(Address, i128, i128)> {
        self.views()
            .into_iter()
            .find(|(event, _, _)| event.id == id)
            .map(|(_, _, contributors)| contributors)
            .unwrap_or_default()
    }

    /// R1: the conditions of spec section 12.4, read through 1.8.0.
    pub fn assert_drained(&self) {
        let env = &self.env;
        let v1 = self.events_v1();
        assert_eq!(v1.supported_token_count(), 0);
        for token in [USDC, NATIVE] {
            assert!(!v1.is_supported_token(&Address::from_str(env, token)));
        }
        assert!(v1.is_paused());
        for (event, _, contributors) in self.views() {
            let id = event.id;
            assert!(Replay::is_terminal(&event.status), "event {id} is open");
            assert_eq!(event.remaining_escrow, 0, "event {id} holds escrow");
            let owed: Option<i128> = self.legacy("EventOwedTotal", &[id.into_val(env)]);
            assert_eq!(owed.unwrap_or(0), 0, "event {id} owes prizes");
            assert!(
                contributors.iter().all(|(_, _, held)| *held == 0),
                "event {id} holds refunds"
            );
        }
        for ((_, key), _) in entries::of(env, &self.events) {
            let name = name(&key);
            assert!(
                name != "CancellationState" && name != "UnclaimedRefund",
                "the drain left a {name} entry"
            );
        }
        self.assert_balances_are_the_listed_surplus();
    }
}

#[test]
fn the_drain_through_1_8_0_leaves_what_the_upgrade_needs() {
    let replay = Replay::load();

    replay.drain();

    replay.assert_drained();
    replay.drain();
    replay.assert_drained();
}
