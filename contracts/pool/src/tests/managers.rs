// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN};

use crate::errors::PoolError;
use crate::events;
use crate::limits::STOP_MAX;
use crate::testutils::fixtures::{contract_error, missing_account, Fixture, START};
use crate::types::{AwardItem, PoolTerms};

struct Quest {
    fixture: Fixture,
    owner: Address,
    manager: Address,
    pid: BytesN<32>,
}

impl Quest {
    fn new(locked: bool) -> Quest {
        let fixture = Fixture::unpaused();
        fixture.accept_fees();
        let manager = fixture.account();
        let owner = fixture.holder(2_000);
        let pid = fixture.create(
            &owner,
            &PoolTerms {
                locked,
                manager: Some(manager.clone()),
                manager_allowance: 600,
                ..fixture.terms()
            },
        );
        fixture.fund(&pid, &owner, 1_000);
        Quest {
            fixture,
            owner,
            manager,
            pid,
        }
    }

    fn paid_by(&self, by: &Address, amount: i128) -> AwardItem {
        let item = self.fixture.paid_item(&self.fixture.holder(0), amount);
        self.fixture.award(by, &self.pid, [item.clone()]);
        item
    }

    fn award_refusal(&self, by: &Address, amount: i128) -> PoolError {
        let batch = self
            .fixture
            .batch([self.fixture.paid_item(&self.fixture.holder(0), amount)]);
        contract_error(self.fixture.client.try_award(by, &self.pid, &batch))
    }

    fn set_refusal(&self, manager: Option<Address>, allowance: i128) -> PoolError {
        contract_error(
            self.fixture
                .client
                .try_set_manager(&self.pid, &manager, &allowance),
        )
    }
}

#[test]
fn the_owner_replaces_the_manager() {
    let quest = Quest::new(true);
    let fixture = &quest.fixture;
    quest.paid_by(&quest.manager, 500);
    let successor = fixture.account();

    fixture
        .client
        .set_manager(&quest.pid, &Some(successor.clone()), &800);

    fixture.assert_signed_only_by(
        &quest.owner,
        "set_manager",
        (quest.pid.clone(), Some(successor.clone()), 800i128),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::ManagerSet {
            pid: quest.pid.clone(),
            manager: Some(successor.clone()),
            allowance: 800,
        })]
    );
    let pool = fixture.client.get_pool(&quest.pid).unwrap();
    assert_eq!(pool.manager, Some(successor.clone()));
    assert_eq!((pool.manager_allowance, pool.manager_allocated), (800, 500));
    assert_eq!(
        quest.award_refusal(&quest.manager, 100),
        PoolError::Unauthorized
    );
    assert_eq!(
        quest.award_refusal(&successor, 301),
        PoolError::AllowanceExceeded
    );
    quest.paid_by(&successor, 300);
    assert_eq!(
        fixture
            .client
            .get_pool(&quest.pid)
            .unwrap()
            .manager_allocated,
        800
    );
    fixture.assert_books();
}

#[test]
fn the_owner_removes_the_manager() {
    let quest = Quest::new(true);
    let fixture = &quest.fixture;

    fixture.client.set_manager(&quest.pid, &None, &500);

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::ManagerSet {
            pid: quest.pid.clone(),
            manager: None,
            allowance: 500,
        })]
    );
    let pool = fixture.client.get_pool(&quest.pid).unwrap();
    assert_eq!((pool.manager, pool.manager_allowance), (None, 500));
    assert_eq!(
        quest.award_refusal(&quest.manager, 100),
        PoolError::Unauthorized
    );
    quest.paid_by(&quest.owner, 100);
    fixture.assert_books();
}

#[test]
fn a_new_manager_acts_on_the_awards_managers_made() {
    let quest = Quest::new(false);
    let fixture = &quest.fixture;
    let by_manager = fixture.item(&fixture.holder(0), 200);
    let by_owner = fixture.item(&fixture.holder(0), 200);
    fixture.award(&quest.manager, &quest.pid, [by_manager.clone()]);
    fixture.award(&quest.owner, &quest.pid, [by_owner.clone()]);
    let successor = fixture.account();
    fixture
        .client
        .set_manager(&quest.pid, &Some(successor.clone()), &600);
    let release = |by: &Address, item: &AwardItem| {
        fixture
            .client
            .try_release(by, &quest.pid, &item.award, &fixture.hash(), &100, &0)
    };

    assert_eq!(
        contract_error(release(&quest.manager, &by_manager)),
        PoolError::Unauthorized
    );
    assert_eq!(
        contract_error(release(&successor, &by_owner)),
        PoolError::Unauthorized
    );
    assert!(release(&successor, &by_manager).is_ok());
    assert_eq!(fixture.balance(&by_manager.recipient.address()), 100);
    fixture.assert_books();
}

#[test]
fn set_manager_refusals() {
    let quest = Quest::new(true);
    let fixture = &quest.fixture;
    quest.paid_by(&quest.manager, 500);
    let refused = PoolError::InvalidArgument;

    assert_eq!(quest.set_refusal(None, 499), refused);
    assert_eq!(quest.set_refusal(Some(quest.owner.clone()), 600), refused);
    assert_eq!(quest.set_refusal(Some(fixture.pool.clone()), 600), refused);
    assert_eq!(
        quest.set_refusal(Some(missing_account(&fixture.env)), 600),
        refused
    );
    assert_eq!(
        contract_error(fixture.client.try_set_manager(&fixture.hash(), &None, &600)),
        PoolError::NotFound
    );
    let signed_by_stranger = fixture.signed_by_stranger(
        "set_manager",
        (quest.pid.clone(), None::<Address>, 600i128),
        || fixture.client.try_set_manager(&quest.pid, &None, &600),
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));

    fixture.client.set_manager(&quest.pid, &None, &500);
    assert_eq!(
        fixture
            .client
            .get_pool(&quest.pid)
            .unwrap()
            .manager_allowance,
        500
    );

    let cancelled = Quest::new(false);
    cancelled.fixture.client.cancel(&cancelled.pid);
    assert_eq!(cancelled.set_refusal(None, 0), PoolError::WrongState);
}

#[test]
fn set_manager_is_open_during_the_pause_and_the_stop() {
    let quest = Quest::new(true);
    let fixture = &quest.fixture;
    let successor = fixture.account();

    fixture.client.pause_entries(&fixture.admin);
    fixture.client.set_manager(&quest.pid, &None, &600);
    fixture.client.unpause(&fixture.admin);
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));
    fixture
        .client
        .set_manager(&quest.pid, &Some(successor.clone()), &600);
    fixture.client.lift_stop(&fixture.admin);

    assert_eq!(
        fixture.client.get_pool(&quest.pid).unwrap().manager,
        Some(successor.clone())
    );
    quest.paid_by(&successor, 100);
    fixture.assert_books();
}
