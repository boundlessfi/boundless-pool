// SPDX-License-Identifier: MIT
use std::vec::Vec;

use soroban_sdk::token::TokenClient;
use soroban_sdk::{Address, BytesN};

use super::fixtures::Fixture;
use crate::types::{Award, Contribution, EntryState, PoolStatus, SettlementState};

#[derive(Default)]
pub struct Books {
    pools: Vec<BytesN<32>>,
    contributions: Vec<(BytesN<32>, Address, BytesN<32>)>,
    awards: Vec<(BytesN<32>, BytesN<32>)>,
    releases: Vec<(BytesN<32>, BytesN<32>, BytesN<32>)>,
}

struct TokenBooks {
    token: Address,
    liabilities: i128,
    contributions: i128,
}

impl Books {
    pub fn track_pool(&mut self, pid: &BytesN<32>) {
        self.pools.push(pid.clone());
    }

    pub fn track_contribution(
        &mut self,
        pid: &BytesN<32>,
        from: &Address,
        contribution: &BytesN<32>,
    ) {
        self.contributions
            .push((pid.clone(), from.clone(), contribution.clone()));
    }

    pub fn track_award(&mut self, pid: &BytesN<32>, award: &BytesN<32>) {
        self.awards.push((pid.clone(), award.clone()));
    }

    pub fn track_release(&mut self, pid: &BytesN<32>, award: &BytesN<32>, release: &BytesN<32>) {
        self.releases
            .push((pid.clone(), award.clone(), release.clone()));
    }
}

impl Fixture {
    pub fn assert_books(&self) {
        let books = self.books.borrow();
        let mut tokens: Vec<TokenBooks> = Vec::new();
        for pid in &books.pools {
            let pool = self.client.get_pool(pid).unwrap();
            let records: Vec<(Address, Contribution)> = books
                .contributions
                .iter()
                .filter(|(of, _, _)| of == pid)
                .map(|(_, from, id)| {
                    let record = self.client.get_contribution(pid, from, id).unwrap();
                    (from.clone(), record)
                })
                .collect();
            let credited: i128 = records.iter().map(|(_, record)| record.amount).sum();
            let by_owner: i128 = records
                .iter()
                .filter(|(from, _)| *from == pool.owner)
                .map(|(_, record)| record.amount)
                .sum();
            let refunded: i128 = records
                .iter()
                .filter_map(|(_, record)| record.refunded)
                .sum();
            let contributions_withdrawn = credited - by_owner - pool.backer_funded;
            let funded = pool.owner_funded + pool.backer_funded - pool.withdrawn;
            assert_eq!(pool.owner_funded, by_owner);
            if let Some(settlement) = &pool.pending_settlement {
                let record = self.client.get_settlement(pid, settlement).unwrap();
                assert_eq!(record.state, SettlementState::Proposed);
                assert_eq!(pool.status, PoolStatus::Open);
            }
            assert!(pool.allocated <= funded, "invariant 2");
            assert!(
                pool.manager_allocated <= pool.manager_allowance,
                "invariant 4"
            );

            let awards: Vec<Award> = books
                .awards
                .iter()
                .filter(|(of, _)| of == pid)
                .map(|(_, award)| self.assert_award(pid, award, &books))
                .collect();
            let held: i128 = awards.iter().map(|award| award.held).sum();
            assert_eq!(
                pool.allocated,
                awards.iter().map(|award| award.amount).sum::<i128>()
            );
            assert_eq!(
                pool.released,
                awards.iter().map(|award| award.released).sum::<i128>()
            );

            let (liability, residual_paid) = match pool.status {
                PoolStatus::Open => {
                    assert_eq!(refunded, contributions_withdrawn);
                    (funded - pool.released + held, 0)
                }
                PoolStatus::Cancelled => {
                    let refunds = refunded - contributions_withdrawn;
                    let residual = funded - pool.allocated - pool.refundable;
                    assert!(refunds <= pool.refundable, "invariant 15");
                    (
                        pool.refundable - refunds + pool.residual_held + held,
                        residual - pool.residual_held,
                    )
                }
            };
            let paid_out = pool.withdrawn + pool.released - held + refunded + residual_paid;
            assert!(paid_out + held <= credited, "invariant 1");

            let count = i128::try_from(records.len()).unwrap();
            match tokens.iter_mut().find(|books| books.token == pool.token) {
                Some(books) => {
                    books.liabilities += liability;
                    books.contributions += count;
                }
                None => tokens.push(TokenBooks {
                    token: pool.token.clone(),
                    liabilities: liability,
                    contributions: count,
                }),
            }
        }
        for books in tokens {
            let balance = TokenClient::new(&self.env, &books.token).balance(&self.pool);
            let surplus = balance - books.liabilities - self.client.fee_owed(&books.token);
            assert!(surplus >= 0, "invariant 8");
            assert!(
                surplus <= books.contributions,
                "only refund rounding stays behind"
            );
        }
    }

    fn assert_award(&self, pid: &BytesN<32>, award: &BytesN<32>, books: &Books) -> Award {
        let record = self.client.get_award(pid, award).unwrap();
        assert!(
            record.released + record.scheduled <= record.amount,
            "invariant 3"
        );
        assert!(0 <= record.held && record.held <= record.released);
        let open: i128 = books
            .releases
            .iter()
            .filter(|(of, id, _)| of == pid && id == award)
            .map(|(_, _, release)| self.client.get_release(pid, award, release).unwrap())
            .filter(|entry| matches!(entry.state, EntryState::Pending | EntryState::Disputed))
            .map(|entry| entry.amount)
            .sum();
        assert_eq!(record.scheduled, open);
        if !record.due.is_empty() {
            let due: Vec<_> = record.due.iter().collect();
            assert_eq!(
                due.iter().map(|item| item.amount).sum::<i128>(),
                record.amount
            );
            assert!(due.iter().all(|item| item.amount > 0));
            assert!(due.windows(2).all(|pair| pair[0].due_at < pair[1].due_at));
        }
        record
    }
}
