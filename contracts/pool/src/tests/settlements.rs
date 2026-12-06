// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN, Vec};

use crate::errors::PoolError;
use crate::events;
use crate::limits::{DAY, MAX_BATCH, SETTLEMENT_EXECUTE_WINDOW, STOP_MAX};
use crate::storage::PoolKey;
use crate::testutils::fixtures::{
    contract_error, missing_account, muxed, plain, trustline, Fixture, MUX_ID, SETTLE_BY, START,
};
use crate::types::{
    AwardItem, CancelReason, EntryState, Ground, Pool, PoolStatus, PoolTerms, RefundItem,
    Settlement, SettlementAction, SettlementState,
};

const GRACE_END: u64 = SETTLE_BY + 14 * DAY;
const NOTICE: u64 = 7 * DAY;
const REVIEW: u64 = 14 * DAY;

struct Program {
    fixture: Fixture,
    owner: Address,
    pid: BytesN<32>,
}

impl Program {
    fn new(change: impl FnOnce(&mut PoolTerms)) -> Program {
        let fixture = Fixture::unpaused();
        fixture.accept_fees();
        let mut terms = fixture.terms();
        change(&mut terms);
        let owner = fixture.holder(20_000);
        let pid = fixture.create(&owner, &terms);
        fixture.fund(&pid, &owner, 1_000);
        Program {
            fixture,
            owner,
            pid,
        }
    }

    fn unlocked() -> Program {
        Program::new(|_| {})
    }

    fn hackathon() -> (Program, std::vec::Vec<(Address, BytesN<32>)>) {
        let program = Program::new(|terms| terms.locked = true);
        let fixture = &program.fixture;
        fixture.fund(&program.pid, &program.owner, 1_000);
        let partners = (0..2)
            .map(|_| {
                let partner = fixture.holder(1_000);
                let contribution = fixture.fund(&program.pid, &partner, 500);
                (partner, contribution)
            })
            .collect();
        (program, partners)
    }

    fn grant() -> (Program, AwardItem) {
        let program = Program::new(|terms| terms.review_secs = REVIEW);
        let item = program.fixture.item(&program.fixture.holder(0), 600);
        program.award([item.clone()]);
        (program, item)
    }

    fn award(&self, items: impl AsRef<[AwardItem]>) {
        self.fixture.award(&self.owner, &self.pid, items);
    }

    fn pool(&self) -> Pool {
        self.fixture.client.get_pool(&self.pid).unwrap()
    }

    fn settlement(&self, settlement: &BytesN<32>) -> Settlement {
        self.fixture
            .client
            .get_settlement(&self.pid, settlement)
            .unwrap()
    }

    fn request(&self, item: &AwardItem, amount: i128) -> BytesN<32> {
        let release = self.fixture.hash();
        self.fixture
            .client
            .request_payment(&self.pid, &item.award, &release, &amount);
        self.fixture.track_release(&self.pid, &item.award, &release);
        release
    }

    fn disputed(&self, item: &AwardItem, amount: i128) -> BytesN<32> {
        let release = self.request(item, amount);
        self.fixture
            .client
            .dispute(&self.pid, &item.award, &release);
        release
    }

    fn propose(
        &self,
        ground: &Ground,
        actions: impl AsRef<[SettlementAction]>,
    ) -> (BytesN<32>, Vec<SettlementAction>) {
        let actions = self.fixture.actions(actions);
        let settlement = self.fixture.propose_settlement(&self.pid, ground, &actions);
        (settlement, actions)
    }

    fn propose_refusal(&self, ground: &Ground) -> PoolError {
        contract_error(self.fixture.client.try_propose_settlement(
            &self.fixture.resolver,
            &self.pid,
            &self.fixture.hash(),
            ground,
            &self.fixture.hash(),
        ))
    }

    fn execute(&self, settlement: &BytesN<32>, actions: &Vec<SettlementAction>) {
        self.fixture.client.execute_settlement(
            &self.fixture.resolver,
            &self.pid,
            settlement,
            actions,
        );
    }

    fn execute_refusal(
        &self,
        settlement: &BytesN<32>,
        actions: &Vec<SettlementAction>,
    ) -> PoolError {
        contract_error(self.fixture.client.try_execute_settlement(
            &self.fixture.resolver,
            &self.pid,
            settlement,
            actions,
        ))
    }

    fn withdraw(&self, settlement: &BytesN<32>) {
        self.fixture
            .client
            .withdraw_settlement(&self.fixture.resolver, &self.pid, settlement);
    }

    fn expire_unsigned(&self, settlement: &BytesN<32>) {
        self.fixture.env.set_auths(&[]);
        self.fixture.client.expire_settlement(&self.pid, settlement);
        self.fixture.env.mock_all_auths();
    }

    fn expire_refusal(&self, settlement: &BytesN<32>) -> PoolError {
        contract_error(
            self.fixture
                .client
                .try_expire_settlement(&self.pid, settlement),
        )
    }

    fn refused_at_execute(
        &self,
        ground: &Ground,
        actions: impl AsRef<[SettlementAction]>,
    ) -> PoolError {
        let (settlement, actions) = self.propose(ground, actions);
        self.fixture.advance(NOTICE);
        let refusal = self.execute_refusal(&settlement, &actions);
        assert_eq!(
            self.settlement(&settlement).state,
            SettlementState::Proposed
        );
        self.withdraw(&settlement);
        refusal
    }

    fn refund(&self, backers: &[(Address, BytesN<32>)]) {
        let mut items = Vec::new(&self.fixture.env);
        for (from, contribution) in backers {
            items.push_back(RefundItem {
                from: from.clone(),
                contribution: contribution.clone(),
            });
        }
        self.fixture.client.refund(&self.pid, &items);
    }
}

fn cancelled(
    program: &Program,
    refundable: i128,
    residual: i128,
    residual_paid: i128,
) -> events::Cancelled {
    events::Cancelled {
        pid: program.pid.clone(),
        reason: CancelReason::Settlement,
        refundable,
        residual,
        residual_paid,
    }
}

fn executed(
    program: &Program,
    settlement: &BytesN<32>,
    applied: u32,
    skipped: u32,
) -> events::SettlementExecuted {
    events::SettlementExecuted {
        pid: program.pid.clone(),
        settlement: settlement.clone(),
        applied,
        skipped,
    }
}

fn awarded(program: &Program, award: &BytesN<32>, to: &Address, amount: i128) -> events::Awarded {
    events::Awarded {
        pid: program.pid.clone(),
        award: award.clone(),
        to: to.clone(),
        to_muxed_id: None,
        amount,
        released: amount,
        fee: 0,
        paid: amount,
    }
}

#[test]
fn the_owner_asks_and_the_resolver_cancels_a_locked_pool() {
    let (program, partners) = Program::hackathon();
    let fixture = &program.fixture;
    let owner_before = fixture.balance(&program.owner);

    fixture.client.request_settlement(&program.pid);

    fixture.assert_signed_only_by(&program.owner, "request_settlement", (program.pid.clone(),));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::SettlementRequested {
            pid: program.pid.clone(),
            owner: program.owner.clone(),
        })]
    );
    assert!(program.pool().settlement_requested);
    let actions = fixture.actions([SettlementAction::Cancel]);
    let actions_hash = fixture.actions_hash(&actions);
    let settlement = fixture.hash();

    fixture.client.propose_settlement(
        &fixture.resolver,
        &program.pid,
        &settlement,
        &Ground::OwnerRequest,
        &actions_hash,
    );

    fixture.assert_signed_only_by(
        &fixture.resolver,
        "propose_settlement",
        (
            fixture.resolver.clone(),
            program.pid.clone(),
            settlement.clone(),
            Ground::OwnerRequest,
            actions_hash.clone(),
        ),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::SettlementProposed {
            pid: program.pid.clone(),
            settlement: settlement.clone(),
            ground: Ground::OwnerRequest,
            actions_hash: actions_hash.clone(),
            executable_at: START + NOTICE,
        })]
    );
    assert_eq!(
        program.settlement(&settlement),
        Settlement {
            ground: Ground::OwnerRequest,
            actions_hash,
            proposed_at: START,
            executable_at: START + NOTICE,
            state: SettlementState::Proposed,
        }
    );
    assert_eq!(program.pool().pending_settlement, Some(settlement.clone()));
    fixture.assert_books();
    fixture.set_time(START + NOTICE - 1);
    assert_eq!(
        program.execute_refusal(&settlement, &actions),
        PoolError::TooEarly
    );
    fixture.set_time(START + NOTICE);

    program.execute(&settlement, &actions);

    fixture.assert_signed_only_by(
        &fixture.resolver,
        "execute_settlement",
        (
            fixture.resolver.clone(),
            program.pid.clone(),
            settlement.clone(),
            actions.clone(),
        ),
    );
    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(cancelled(&program, 1_000, 2_000, 2_000)),
            fixture.event(executed(&program, &settlement, 1, 0)),
        ]
    );
    assert_eq!(
        program.settlement(&settlement).state,
        SettlementState::Executed
    );
    let pool = program.pool();
    assert_eq!(pool.status, PoolStatus::Cancelled);
    assert_eq!(pool.pending_settlement, None);
    assert!(!pool.settlement_requested);
    assert_eq!(fixture.balance(&program.owner) - owner_before, 2_000);
    fixture.assert_books();
    program.refund(&partners);
    for (partner, _) in &partners {
        assert_eq!(fixture.balance(partner), 1_000 - 12);
    }
    fixture.assert_books();
    assert_eq!(
        program.execute_refusal(&settlement, &actions),
        PoolError::WrongState
    );
}

#[test]
fn a_settlement_cancel_covers_backers_before_the_owner() {
    let (program, partners) = Program::hackathon();
    let fixture = &program.fixture;
    fixture.pay_winner(&program.pid, 2_500);
    fixture.client.request_settlement(&program.pid);
    let (settlement, actions) = program.propose(&Ground::OwnerRequest, [SettlementAction::Cancel]);
    fixture.advance(NOTICE);

    program.execute(&settlement, &actions);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(cancelled(&program, 500, 0, 0)),
            fixture.event(executed(&program, &settlement, 1, 0)),
        ]
    );
    program.refund(&partners);
    for (partner, _) in &partners {
        assert_eq!(fixture.balance(partner), 1_000 - 512 + 250);
    }
    fixture.assert_books();
}

#[test]
fn the_overdue_ground_starts_after_the_pools_grace() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    fixture.set_time(GRACE_END - 1);
    assert_eq!(
        program.propose_refusal(&Ground::Overdue),
        PoolError::SettlementNotAllowed
    );
    fixture.set_time(GRACE_END);

    let (settlement, _) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);

    assert_eq!(
        program.settlement(&settlement).state,
        SettlementState::Proposed
    );
    let patient = Program::new(|terms| terms.windows.settle_grace = 90 * DAY);
    patient.fixture.set_time(GRACE_END);
    assert_eq!(
        patient.propose_refusal(&Ground::Overdue),
        PoolError::SettlementNotAllowed
    );
    patient.fixture.set_time(SETTLE_BY + 90 * DAY);
    patient.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    fixture.assert_books();
    patient.fixture.assert_books();
}

#[test]
fn the_overdue_ground_needs_money_left_to_settle() {
    let settled = Program::unlocked();
    settled.fixture.pay_winner(&settled.pid, 1_000);
    settled.fixture.set_time(GRACE_END);
    assert_eq!(
        settled.propose_refusal(&Ground::Overdue),
        PoolError::SettlementNotAllowed
    );

    let unreleased = Program::unlocked();
    let fixture = &unreleased.fixture;
    unreleased.award([fixture.item(&fixture.holder(0), 1_000)]);
    fixture.set_time(GRACE_END);
    let pool = unreleased.pool();
    assert_eq!(pool.unallocated().unwrap(), 0);

    unreleased.propose(&Ground::Overdue, [SettlementAction::Cancel]);

    assert!(unreleased.pool().pending_settlement.is_some());
    fixture.assert_books();
}

#[test]
fn request_settlement_refusals() {
    let unlocked = Program::unlocked();
    assert_eq!(
        contract_error(
            unlocked
                .fixture
                .client
                .try_request_settlement(&unlocked.pid)
        ),
        PoolError::WrongState
    );
    assert_eq!(
        unlocked.propose_refusal(&Ground::OwnerRequest),
        PoolError::SettlementNotAllowed
    );

    let locked = Program::new(|terms| terms.locked = true);
    let fixture = &locked.fixture;
    assert_eq!(
        locked.propose_refusal(&Ground::OwnerRequest),
        PoolError::SettlementNotAllowed
    );
    assert_eq!(
        contract_error(fixture.client.try_request_settlement(&fixture.hash())),
        PoolError::NotFound
    );
    let signed_by_stranger =
        fixture.signed_by_stranger("request_settlement", (locked.pid.clone(),), || {
            fixture.client.try_request_settlement(&locked.pid)
        });
    assert!(matches!(signed_by_stranger, Err(Err(_))));
    fixture.client.pause_entries(&fixture.admin);
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));

    fixture.client.request_settlement(&locked.pid);

    assert_eq!(
        contract_error(fixture.client.try_request_settlement(&locked.pid)),
        PoolError::WrongState
    );
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.unpause(&fixture.admin);
    locked.propose(&Ground::OwnerRequest, [SettlementAction::Cancel]);
    fixture.assert_books();
}

#[test]
fn the_resolver_declines_an_owners_request_and_the_owner_can_ask_again() {
    let program = Program::new(|terms| terms.locked = true);
    let fixture = &program.fixture;
    fixture.client.request_settlement(&program.pid);
    let before = program.pool();
    fixture.client.pause_entries(&fixture.admin);
    fixture.client.stop(&fixture.admin, &(START + STOP_MAX));

    fixture
        .client
        .decline_settlement_request(&fixture.resolver, &program.pid);

    fixture.assert_signed_only_by(
        &fixture.resolver,
        "decline_settlement_request",
        (fixture.resolver.clone(), program.pid.clone()),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::SettlementRequestDeclined {
            pid: program.pid.clone(),
        })]
    );
    assert_eq!(
        program.pool(),
        Pool {
            settlement_requested: false,
            ..before
        }
    );
    fixture.assert_books();
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.unpause(&fixture.admin);
    assert_eq!(
        program.propose_refusal(&Ground::OwnerRequest),
        PoolError::SettlementNotAllowed
    );

    fixture.client.request_settlement(&program.pid);

    assert!(program.pool().settlement_requested);
    let (settlement, actions) = program.propose(&Ground::OwnerRequest, [SettlementAction::Cancel]);
    fixture.advance(NOTICE);
    program.execute(&settlement, &actions);
    assert_eq!(program.pool().status, PoolStatus::Cancelled);
    fixture.assert_books();
}

#[test]
fn a_pending_settlement_is_withdrawn_before_the_request_is_declined() {
    let program = Program::new(|terms| terms.locked = true);
    let fixture = &program.fixture;
    fixture.client.request_settlement(&program.pid);
    let decline_refusal = || {
        contract_error(
            fixture
                .client
                .try_decline_settlement_request(&fixture.resolver, &program.pid),
        )
    };
    let (owner_request, _) = program.propose(&Ground::OwnerRequest, [SettlementAction::Cancel]);

    assert_eq!(decline_refusal(), PoolError::SettlementPending);

    program.withdraw(&owner_request);
    fixture.set_time(GRACE_END);
    let (overdue, _) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    assert_eq!(decline_refusal(), PoolError::SettlementPending);
    program.withdraw(&overdue);

    fixture
        .client
        .decline_settlement_request(&fixture.resolver, &program.pid);

    let pool = program.pool();
    assert!(!pool.settlement_requested);
    assert_eq!(pool.pending_settlement, None);
    assert_eq!(
        program.settlement(&owner_request).state,
        SettlementState::Withdrawn
    );
}

#[test]
fn decline_settlement_request_refusals() {
    let program = Program::new(|terms| terms.locked = true);
    let fixture = &program.fixture;
    let decline_by = |resolver: &Address, pid: &BytesN<32>| {
        contract_error(fixture.client.try_decline_settlement_request(resolver, pid))
    };

    assert_eq!(
        decline_by(&fixture.resolver, &program.pid),
        PoolError::WrongState
    );
    assert_eq!(
        decline_by(&fixture.resolver, &fixture.hash()),
        PoolError::NotFound
    );
    fixture.client.request_settlement(&program.pid);
    for impostor in [
        fixture.admin.clone(),
        program.owner.clone(),
        fixture.account(),
    ] {
        assert_eq!(decline_by(&impostor, &program.pid), PoolError::Unauthorized);
    }
    let signed_by_stranger = fixture.signed_by_stranger(
        "decline_settlement_request",
        (fixture.resolver.clone(), program.pid.clone()),
        || {
            fixture
                .client
                .try_decline_settlement_request(&fixture.resolver, &program.pid)
        },
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));
    assert!(program.pool().settlement_requested);
    fixture.set_time(program.pool().long_stop());
    fixture.client.cancel(&program.pid);

    assert_eq!(
        decline_by(&fixture.resolver, &program.pid),
        PoolError::WrongState
    );
    assert!(program.pool().settlement_requested);
    fixture.assert_books();
}

#[test]
fn the_disputed_ground_needs_a_disputed_request() {
    let (program, item) = Program::grant();
    let fixture = &program.fixture;
    let release = program.request(&item, 400);
    let ground = Ground::Disputed(item.award.clone(), release.clone());

    assert_eq!(
        program.propose_refusal(&ground),
        PoolError::SettlementNotAllowed
    );
    assert_eq!(
        program.propose_refusal(&Ground::Disputed(item.award.clone(), fixture.hash())),
        PoolError::SettlementNotAllowed
    );
    fixture.client.dispute(&program.pid, &item.award, &release);

    program.propose(&ground, [SettlementAction::PayRequest(item.award, release)]);

    assert!(program.pool().pending_settlement.is_some());
    fixture.assert_books();
}

#[test]
fn a_settlement_executes_from_the_end_of_its_notice() {
    let program = Program::new(|terms| terms.windows.settlement_notice = 30 * DAY);
    let fixture = &program.fixture;
    fixture.set_time(GRACE_END);
    let (settlement, actions) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    assert_eq!(
        program.settlement(&settlement).executable_at,
        GRACE_END + 30 * DAY
    );
    fixture.set_time(GRACE_END + 30 * DAY - 1);
    assert_eq!(
        program.execute_refusal(&settlement, &actions),
        PoolError::TooEarly
    );
    fixture.set_time(GRACE_END + 30 * DAY);
    let owner_before = fixture.balance(&program.owner);

    program.execute(&settlement, &actions);

    assert_eq!(fixture.balance(&program.owner) - owner_before, 1_000);
    assert_eq!(program.pool().status, PoolStatus::Cancelled);
    fixture.assert_books();
}

#[test]
fn a_settlement_executes_until_the_end_of_its_window() {
    let expires_at = GRACE_END + NOTICE + SETTLEMENT_EXECUTE_WINDOW;
    assert_eq!(SETTLEMENT_EXECUTE_WINDOW, 30 * DAY);
    let late = Program::unlocked();
    late.fixture.set_time(GRACE_END);
    let (settlement, actions) = late.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    assert_eq!(late.settlement(&settlement).expires_at(), expires_at);
    late.fixture.set_time(expires_at);

    assert_eq!(
        late.execute_refusal(&settlement, &actions),
        PoolError::TooLate
    );
    assert_eq!(
        late.settlement(&settlement).state,
        SettlementState::Proposed
    );
    assert_eq!(late.pool().pending_settlement, Some(settlement));

    let program = Program::unlocked();
    let fixture = &program.fixture;
    fixture.set_time(GRACE_END);
    let (settlement, actions) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    fixture.set_time(expires_at - 1);
    program.execute(&settlement, &actions);
    assert_eq!(
        program.settlement(&settlement).state,
        SettlementState::Executed
    );
    assert_eq!(program.pool().status, PoolStatus::Cancelled);
    fixture.assert_books();
}

#[test]
fn anyone_expires_a_settlement_after_its_window() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let item = fixture.item(&fixture.holder(0), 300);
    program.award([item.clone()]);
    fixture.set_time(GRACE_END);
    let (settlement, actions) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    let expires_at = program.settlement(&settlement).expires_at();
    fixture.set_time(expires_at - 1);
    assert_eq!(program.expire_refusal(&settlement), PoolError::TooEarly);
    fixture.set_time(expires_at);

    program.expire_unsigned(&settlement);

    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::SettlementExpired {
            pid: program.pid.clone(),
            settlement: settlement.clone(),
        })]
    );
    assert_eq!(
        program.settlement(&settlement).state,
        SettlementState::Withdrawn
    );
    assert_eq!(program.pool().pending_settlement, None);
    assert_eq!(
        program.execute_refusal(&settlement, &actions),
        PoolError::WrongState
    );
    assert_eq!(program.expire_refusal(&settlement), PoolError::WrongState);
    fixture
        .client
        .raise(&program.owner, &program.pid, &item.award, &100);
    let (next, _) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    assert_eq!(program.pool().pending_settlement, Some(next));
    fixture.assert_books();
}

#[test]
fn expire_settlement_runs_during_a_pause_and_a_stop_and_on_a_cancelled_pool() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    fixture.set_time(GRACE_END);
    let (settlement, _) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    fixture.set_time(program.settlement(&settlement).expires_at());
    fixture.client.pause_entries(&fixture.admin);
    fixture
        .client
        .stop(&fixture.admin, &(fixture.now() + STOP_MAX));

    program.expire_unsigned(&settlement);

    assert_eq!(program.pool().pending_settlement, None);
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.unpause(&fixture.admin);

    let cancelled = Program::unlocked();
    let fixture = &cancelled.fixture;
    fixture.set_time(GRACE_END);
    let (settlement, _) = cancelled.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    fixture.client.cancel(&cancelled.pid);
    let pool = cancelled.pool();
    fixture.set_time(cancelled.settlement(&settlement).expires_at());

    cancelled.expire_unsigned(&settlement);

    assert_eq!(
        cancelled.settlement(&settlement).state,
        SettlementState::Withdrawn
    );
    assert_eq!(cancelled.pool(), pool);
    fixture.assert_books();
}

#[test]
fn expire_settlement_refusals() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    fixture.set_time(GRACE_END);
    let (executed, actions) = program.propose(
        &Ground::Overdue,
        [SettlementAction::Reduce(fixture.hash(), 1)],
    );
    fixture.advance(NOTICE);
    program.execute(&executed, &actions);
    let (withdrawn, _) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    program.withdraw(&withdrawn);
    fixture.set_time(program.settlement(&withdrawn).expires_at());

    assert_eq!(program.expire_refusal(&executed), PoolError::WrongState);
    assert_eq!(program.expire_refusal(&withdrawn), PoolError::WrongState);
    assert_eq!(program.expire_refusal(&fixture.hash()), PoolError::NotFound);
    assert_eq!(
        contract_error(
            fixture
                .client
                .try_expire_settlement(&fixture.hash(), &withdrawn)
        ),
        PoolError::NotFound
    );
    assert_eq!(
        program.settlement(&executed).state,
        SettlementState::Executed
    );
    fixture.assert_books();
}

#[test]
fn execution_checks_the_actions_hash() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let winner = fixture.holder(0);
    let award = fixture.settlement_award_id();
    let pay = |amount: i128| SettlementAction::Award(award.clone(), plain(&winner), amount);
    fixture.set_time(GRACE_END);
    let (settlement, actions) =
        program.propose(&Ground::Overdue, [pay(500), SettlementAction::Cancel]);
    fixture.advance(NOTICE);

    for tampered in [
        [pay(501), SettlementAction::Cancel],
        [SettlementAction::Cancel, pay(500)],
        [
            SettlementAction::Award(award.clone(), plain(&fixture.holder(0)), 500),
            SettlementAction::Cancel,
        ],
    ] {
        assert_eq!(
            program.execute_refusal(&settlement, &fixture.actions(tampered)),
            PoolError::InvalidArgument
        );
    }

    program.execute(&settlement, &actions);
    fixture.track_award(&program.pid, &award);

    assert_eq!(fixture.balance(&winner), 500);
    assert_eq!(program.pool().status, PoolStatus::Cancelled);
    fixture.assert_books();
}

#[test]
fn an_owner_paying_out_during_the_notice_cannot_block_a_settlement() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    fixture.set_time(GRACE_END);
    let winners: std::vec::Vec<Address> = (0..4).map(|_| fixture.holder(0)).collect();
    let awards: std::vec::Vec<BytesN<32>> = (0..4).map(|_| fixture.settlement_award_id()).collect();
    let pay = |index: usize, amount: i128| {
        SettlementAction::Award(awards[index].clone(), plain(&winners[index]), amount)
    };
    let (settlement, actions) = program.propose(
        &Ground::Overdue,
        [
            pay(0, 400),
            pay(1, 600),
            pay(2, 600),
            pay(3, 100),
            SettlementAction::Cancel,
        ],
    );
    // The ids a settlement names are reserved, so the owner can't take one
    // first and have the settlement skip it.
    let squatted = fixture.batch([AwardItem {
        award: awards[0].clone(),
        ..fixture.paid_item(&fixture.holder(0), 1)
    }]);
    assert_eq!(
        contract_error(
            fixture
                .client
                .try_award(&program.owner, &program.pid, &squatted)
        ),
        PoolError::InvalidArgument
    );
    program.award([fixture.paid_item(&fixture.holder(0), 1)]);
    for _ in 0..7 {
        fixture.advance(DAY);
        program.award([fixture.paid_item(&fixture.holder(0), 1)]);
    }
    fixture.assert_books();

    program.execute(&settlement, &actions);
    fixture.track_award(&program.pid, &awards[0]);
    fixture.track_award(&program.pid, &awards[1]);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(awarded(&program, &awards[0], &winners[0], 400)),
            fixture.event(awarded(&program, &awards[1], &winners[1], 592)),
            fixture.event(cancelled(&program, 0, 0, 0)),
            fixture.event(executed(&program, &settlement, 3, 2)),
        ]
    );
    assert_eq!(
        winners
            .iter()
            .map(|winner| fixture.balance(winner))
            .collect::<std::vec::Vec<_>>(),
        [400, 592, 0, 0]
    );
    assert_eq!(fixture.client.get_award(&program.pid, &awards[2]), None);
    assert_eq!(fixture.client.get_award(&program.pid, &awards[3]), None);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

fn id_from(first: u8, rest: u8) -> [u8; 32] {
    let mut id = [rest; 32];
    id[0] = first;
    id
}

#[test]
fn a_settlement_awards_only_under_reserved_ids_no_award_has() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let id = |first: u8, rest: u8| BytesN::from_array(&fixture.env, &id_from(first, rest));
    let to = |amount: i128, id: BytesN<32>| {
        SettlementAction::Award(id, plain(&fixture.holder(0)), amount)
    };
    let ordinary = id(0xFE, 0xFF);
    fixture.set_time(GRACE_END);
    assert_eq!(
        program.refused_at_execute(&Ground::Overdue, [to(10, ordinary)]),
        PoolError::SettlementNotAllowed
    );

    let (lowest, highest) = (id(0xFF, 0x00), id(0xFF, 0xFF));
    let (settlement, actions) = program.propose(
        &Ground::Overdue,
        [
            to(100, lowest.clone()),
            to(200, highest.clone()),
            to(300, highest.clone()),
        ],
    );
    fixture.advance(NOTICE);
    program.execute(&settlement, &actions);
    fixture.track_award(&program.pid, &lowest);
    fixture.track_award(&program.pid, &highest);

    // A repeated id finds the award its first action made, and is skipped.
    assert_eq!(
        fixture.emitted().events().last(),
        Some(&fixture.event(executed(&program, &settlement, 2, 1)))
    );
    let amount = |award: &BytesN<32>| {
        fixture
            .client
            .get_award(&program.pid, award)
            .unwrap()
            .amount
    };
    assert_eq!((amount(&lowest), amount(&highest)), (100, 200));
    fixture.assert_books();

    // An id an earlier settlement awarded is taken, so a later one can't name it.
    assert_eq!(
        program.refused_at_execute(&Ground::Overdue, [to(10, lowest)]),
        PoolError::SettlementNotAllowed
    );
    fixture.assert_books();
}

// A settlement proposed before 3.4.0 has no record of the reserved ids, and
// executes under the rule it was proposed under.
#[test]
fn a_settlement_proposed_before_reserved_ids_keeps_its_ordinary_ids() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let winners = [fixture.holder(0), fixture.holder(0)];
    let (squatted, ordinary) = (fixture.award_id(), fixture.award_id());
    fixture.set_time(GRACE_END);
    let (settlement, actions) = program.propose(
        &Ground::Overdue,
        [
            SettlementAction::Award(squatted.clone(), plain(&winners[0]), 300),
            SettlementAction::Award(ordinary.clone(), plain(&winners[1]), 400),
        ],
    );
    let key = PoolKey::SettlementAwardIds(program.pid.clone(), settlement.clone());
    fixture.env.as_contract(&fixture.pool, || {
        fixture.env.storage().persistent().remove(&key);
    });
    program.award([AwardItem {
        award: squatted.clone(),
        ..fixture.paid_item(&fixture.holder(0), 1)
    }]);
    fixture.advance(NOTICE);

    program.execute(&settlement, &actions);
    fixture.track_award(&program.pid, &ordinary);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(awarded(&program, &ordinary, &winners[1], 400)),
            fixture.event(executed(&program, &settlement, 1, 1)),
        ]
    );
    assert_eq!(fixture.balance(&winners[0]), 0);
    fixture.assert_books();
}

#[test]
fn actions_that_find_nothing_to_do_are_skipped() {
    let (program, item) = Program::grant();
    let fixture = &program.fixture;
    let scheduled = fixture.hash();
    fixture.client.schedule(
        &program.owner,
        &program.pid,
        &item.award,
        &scheduled,
        &100,
        &SETTLE_BY,
    );
    fixture.track_release(&program.pid, &item.award, &scheduled);
    fixture.set_time(GRACE_END);
    let requested = program.request(&item, 200);
    let (settlement, actions) = program.propose(
        &Ground::Overdue,
        [
            SettlementAction::PayRequest(item.award.clone(), requested.clone()),
            SettlementAction::Drop(item.award.clone(), requested.clone()),
            SettlementAction::Drop(item.award.clone(), scheduled.clone()),
            SettlementAction::PayRequest(item.award.clone(), fixture.hash()),
            SettlementAction::Reduce(fixture.hash(), 5),
        ],
    );
    fixture.advance(NOTICE);

    program.execute(&settlement, &actions);

    assert_eq!(
        fixture.emitted(),
        [fixture.event(executed(&program, &settlement, 0, 5))]
    );
    let entry = |release: &BytesN<32>| {
        fixture
            .client
            .get_release(&program.pid, &item.award, release)
            .unwrap()
            .state
    };
    assert_eq!(entry(&requested), EntryState::Pending);
    assert_eq!(entry(&scheduled), EntryState::Pending);
    assert_eq!(program.pool().pending_settlement, None);
    fixture.assert_books();
}

#[test]
fn a_cancel_waits_for_a_request_in_review() {
    let (program, item) = Program::grant();
    let fixture = &program.fixture;
    fixture.set_time(GRACE_END);
    let requested = program.request(&item, 400);
    let (settlement, actions) = program.propose(
        &Ground::Overdue,
        [
            SettlementAction::Reduce(item.award.clone(), 600),
            SettlementAction::Cancel,
        ],
    );
    fixture.advance(NOTICE);

    assert_eq!(
        program.execute_refusal(&settlement, &actions),
        PoolError::WrongState
    );
    assert_eq!(
        program.settlement(&settlement).state,
        SettlementState::Proposed
    );
    assert_eq!(program.pool().pending_settlement, Some(settlement.clone()));
    fixture.set_time(GRACE_END + REVIEW);
    fixture
        .client
        .execute(&program.pid, &item.award, &requested);
    let owner_before = fixture.balance(&program.owner);

    program.execute(&settlement, &actions);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(events::Reduced {
                pid: program.pid.clone(),
                award: item.award.clone(),
                amount: 200,
            }),
            fixture.event(cancelled(&program, 0, 600, 600)),
            fixture.event(executed(&program, &settlement, 2, 0)),
        ]
    );
    assert_eq!(fixture.balance(&item.recipient.address()), 400);
    assert_eq!(fixture.balance(&program.owner) - owner_before, 600);
    fixture.assert_books();
}

#[test]
fn settlement_awards_refuse_role_payees_but_not_the_manager() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let manager = fixture.holder(0);
    fixture
        .client
        .set_manager(&program.pid, &Some(manager.clone()), &0);
    fixture.set_time(GRACE_END);
    let refused = [
        plain(&fixture.resolver),
        plain(&fixture.fee_account),
        plain(&program.owner),
        plain(&fixture.usdc_issuer()),
        plain(&fixture.admin),
        plain(&fixture.fee_authority),
        plain(&fixture.pool),
        plain(&fixture.usdc.address()),
        plain(&missing_account(&fixture.env)),
        muxed(&fixture.account()),
    ];

    for (index, recipient) in refused.into_iter().enumerate() {
        let action = SettlementAction::Award(fixture.settlement_award_id(), recipient, 100);
        assert_eq!(
            program.refused_at_execute(&Ground::Overdue, [action]),
            PoolError::RefusedPayee,
            "payee {index}"
        );
    }
    let award = fixture.settlement_award_id();
    let (settlement, actions) = program.propose(
        &Ground::Overdue,
        [SettlementAction::Award(award.clone(), plain(&manager), 100)],
    );
    fixture.advance(NOTICE);
    program.execute(&settlement, &actions);
    fixture.track_award(&program.pid, &award);

    assert_eq!(fixture.balance(&manager), 100);
    fixture.assert_books();
}

#[test]
fn a_settlement_award_needs_a_met_goal() {
    let fixture = Fixture::unpaused();
    let owner = fixture.account();
    let pid = fixture.create(&owner, &fixture.goal_terms(5_000));
    let backer = fixture.holder(3_000);
    let contribution = fixture.fund(&pid, &backer, 3_000);
    fixture.set_time(GRACE_END);
    let award = SettlementAction::Award(
        fixture.settlement_award_id(),
        plain(&fixture.holder(0)),
        100,
    );
    let actions = fixture.actions([award]);
    let settlement = fixture.propose_settlement(&pid, &Ground::Overdue, &actions);
    fixture.advance(NOTICE);

    assert_eq!(
        contract_error(fixture.client.try_execute_settlement(
            &fixture.resolver,
            &pid,
            &settlement,
            &actions
        )),
        PoolError::GoalNotMet
    );
    fixture
        .client
        .withdraw_settlement(&fixture.resolver, &pid, &settlement);
    let actions = fixture.actions([SettlementAction::Cancel]);
    let settlement = fixture.propose_settlement(&pid, &Ground::Overdue, &actions);
    fixture.advance(NOTICE);
    fixture
        .client
        .execute_settlement(&fixture.resolver, &pid, &settlement, &actions);
    fixture.client.refund(
        &pid,
        &soroban_sdk::vec![
            &fixture.env,
            RefundItem {
                from: backer.clone(),
                contribution,
            }
        ],
    );

    assert_eq!(fixture.balance(&backer), 3_000);
    fixture.assert_books();
}

#[test]
fn settlement_awards_reach_any_payee_the_rules_allow() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let newcomer = fixture.account();
    let exchange = fixture.holder(0);
    let vault = fixture.deployed_contract();
    let awards: std::vec::Vec<BytesN<32>> = (0..3).map(|_| fixture.settlement_award_id()).collect();
    fixture.set_time(GRACE_END);
    let (settlement, actions) = program.propose(
        &Ground::Overdue,
        [
            SettlementAction::Award(awards[0].clone(), plain(&newcomer), 100),
            SettlementAction::Award(awards[1].clone(), muxed(&exchange), 200),
            SettlementAction::Award(awards[2].clone(), muxed(&vault), 300),
        ],
    );
    fixture.advance(NOTICE);

    program.execute(&settlement, &actions);
    for award in &awards {
        fixture.track_award(&program.pid, award);
    }

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(events::PaymentDeferred {
                pid: program.pid.clone(),
                award: awards[0].clone(),
                held: 100,
            }),
            fixture.event(events::Awarded {
                paid: 0,
                ..awarded(&program, &awards[0], &newcomer, 100)
            }),
            fixture.event(events::Awarded {
                to_muxed_id: Some(MUX_ID),
                ..awarded(&program, &awards[1], &exchange, 200)
            }),
            fixture.event(events::Awarded {
                to_muxed_id: Some(MUX_ID),
                ..awarded(&program, &awards[2], &vault, 300)
            }),
            fixture.event(executed(&program, &settlement, 3, 0)),
        ]
    );
    assert_eq!(fixture.balance(&exchange), 200);
    assert_eq!(fixture.balance(&vault), 300);
    fixture.assert_books();
    trustline(&fixture.env, &newcomer, &fixture.usdc, true);
    fixture.client.claim(&program.pid, &awards[0]);
    assert_eq!(fixture.balance(&newcomer), 100);
    fixture.assert_books();
}

#[test]
fn settlements_are_blocked_by_the_pause_and_the_stop() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    fixture.set_time(GRACE_END);
    let actions = fixture.actions([SettlementAction::Cancel]);

    fixture.client.pause_entries(&fixture.admin);
    assert_eq!(
        program.propose_refusal(&Ground::Overdue),
        PoolError::EntriesPaused
    );
    fixture.client.unpause(&fixture.admin);
    fixture
        .client
        .stop(&fixture.admin, &(fixture.now() + STOP_MAX));
    assert_eq!(
        program.propose_refusal(&Ground::Overdue),
        PoolError::Stopped
    );
    fixture.client.lift_stop(&fixture.admin);
    let settlement = fixture.propose_settlement(&program.pid, &Ground::Overdue, &actions);
    fixture.advance(NOTICE);
    fixture.client.pause_entries(&fixture.admin);
    assert_eq!(
        program.execute_refusal(&settlement, &actions),
        PoolError::EntriesPaused
    );
    fixture.client.unpause(&fixture.admin);
    fixture
        .client
        .stop(&fixture.admin, &(fixture.now() + STOP_MAX));
    assert_eq!(
        program.execute_refusal(&settlement, &actions),
        PoolError::Stopped
    );
    fixture.client.lift_stop(&fixture.admin);

    program.execute(&settlement, &actions);

    assert_eq!(program.pool().status, PoolStatus::Cancelled);
    fixture.assert_books();
}

#[test]
fn one_settlement_at_a_time() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    fixture.set_time(GRACE_END);
    let (first, actions) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);

    assert_eq!(
        program.propose_refusal(&Ground::Overdue),
        PoolError::SettlementPending
    );
    program.withdraw(&first);
    assert_eq!(
        contract_error(fixture.client.try_propose_settlement(
            &fixture.resolver,
            &program.pid,
            &first,
            &Ground::Overdue,
            &fixture.actions_hash(&actions)
        )),
        PoolError::AlreadyExists
    );
    let (second, _) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    assert_eq!(program.pool().pending_settlement, Some(second));
    fixture.assert_books();
}

fn withdraw_refusal(program: &Program, amount: i128) -> PoolError {
    contract_error(program.fixture.client.try_withdraw(&program.pid, &amount))
}

#[test]
fn the_owner_cannot_withdraw_during_the_notice_and_backers_stay_whole() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let cofunder = fixture.holder(1_025);
    let contribution = fixture.fund(&program.pid, &cofunder, 1_000);
    let builder = fixture.holder(0);
    let award = fixture.settlement_award_id();
    fixture.set_time(GRACE_END);
    let (settlement, actions) = program.propose(
        &Ground::Overdue,
        [
            SettlementAction::Award(award.clone(), plain(&builder), 1_000),
            SettlementAction::Cancel,
        ],
    );
    assert_eq!(program.pool().withdrawable(), Ok(1_000));

    // Taken now, the owner's 1,000 would leave the award to spend the
    // co-funder's money and the cancel to refund nothing.
    assert_eq!(
        withdraw_refusal(&program, 1_000),
        PoolError::SettlementPending
    );
    assert_eq!(withdraw_refusal(&program, 1), PoolError::SettlementPending);
    assert_eq!(program.pool().withdrawn, 0);
    fixture.advance(NOTICE);
    program.execute(&settlement, &actions);
    fixture.track_award(&program.pid, &award);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(awarded(&program, &award, &builder, 1_000)),
            fixture.event(cancelled(&program, 1_000, 0, 0)),
            fixture.event(executed(&program, &settlement, 2, 0)),
        ]
    );
    program.refund(&[(cofunder.clone(), contribution)]);
    assert_eq!(fixture.balance(&builder), 1_000);
    assert_eq!(fixture.balance(&cofunder), 1_000);
    assert_eq!(fixture.balance(&fixture.pool), 0);
    fixture.assert_books();
}

#[test]
fn a_withdrawal_waits_until_the_settlement_is_withdrawn_or_executed() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    fixture.set_time(GRACE_END);
    let (settlement, _) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    fixture.client.pause_entries(&fixture.admin);
    assert_eq!(withdraw_refusal(&program, 1), PoolError::SettlementPending);

    program.withdraw(&settlement);
    fixture.client.withdraw(&program.pid, &400);
    assert_eq!(fixture.balance(&program.owner), 20_000 - 1_025 + 400);
    fixture.client.unpause(&fixture.admin);

    let (settlement, actions) = program.propose(
        &Ground::Overdue,
        [SettlementAction::Reduce(fixture.hash(), 1)],
    );
    assert_eq!(withdraw_refusal(&program, 1), PoolError::SettlementPending);
    fixture.advance(NOTICE);
    program.execute(&settlement, &actions);
    fixture.client.withdraw(&program.pid, &600);
    assert_eq!(fixture.balance(&program.owner), 20_000 - 1_025 + 1_000);
    fixture.assert_books();

    let (locked, _) = Program::hackathon();
    locked.fixture.client.request_settlement(&locked.pid);
    locked.propose(&Ground::OwnerRequest, [SettlementAction::Cancel]);
    assert_eq!(withdraw_refusal(&locked, 1), PoolError::WrongState);
}

#[test]
fn an_owner_extension_during_the_notice_defeats_the_overdue_ground() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    fixture.set_time(GRACE_END);
    let (settlement, actions) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    fixture
        .client
        .extend_settle_by(&program.owner, &program.pid, &(SETTLE_BY + 30 * DAY));
    fixture.advance(NOTICE);

    assert_eq!(
        program.execute_refusal(&settlement, &actions),
        PoolError::SettlementNotAllowed
    );
    program.withdraw(&settlement);
    let owner_cap = SETTLE_BY + 90 * DAY;
    fixture
        .client
        .extend_settle_by(&program.owner, &program.pid, &owner_cap);
    fixture.set_time(owner_cap + 14 * DAY);
    let (settlement, actions) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    assert_eq!(
        contract_error(fixture.client.try_extend_settle_by(
            &program.owner,
            &program.pid,
            &(owner_cap + 1)
        )),
        PoolError::LimitExceeded
    );
    fixture.advance(NOTICE);

    program.execute(&settlement, &actions);

    assert_eq!(program.pool().status, PoolStatus::Cancelled);
    fixture.assert_books();
}

#[test]
fn the_resolver_withdraws_a_proposal() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let item = fixture.item(&fixture.holder(0), 300);
    program.award([item.clone()]);
    fixture.set_time(GRACE_END);
    let (settlement, actions) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);
    assert_eq!(
        contract_error(
            fixture
                .client
                .try_raise(&program.owner, &program.pid, &item.award, &100)
        ),
        PoolError::SettlementPending
    );
    fixture.client.pause_entries(&fixture.admin);
    fixture
        .client
        .stop(&fixture.admin, &(fixture.now() + STOP_MAX));

    program.withdraw(&settlement);

    fixture.assert_signed_only_by(
        &fixture.resolver,
        "withdraw_settlement",
        (
            fixture.resolver.clone(),
            program.pid.clone(),
            settlement.clone(),
        ),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::SettlementWithdrawn {
            pid: program.pid.clone(),
            settlement: settlement.clone(),
        })]
    );
    assert_eq!(
        program.settlement(&settlement).state,
        SettlementState::Withdrawn
    );
    assert_eq!(program.pool().pending_settlement, None);
    fixture.client.lift_stop(&fixture.admin);
    fixture.client.unpause(&fixture.admin);
    fixture
        .client
        .raise(&program.owner, &program.pid, &item.award, &100);
    fixture.advance(NOTICE);
    assert_eq!(
        program.execute_refusal(&settlement, &actions),
        PoolError::WrongState
    );
    let withdraw_refusal = |settlement: &BytesN<32>| {
        contract_error(fixture.client.try_withdraw_settlement(
            &fixture.resolver,
            &program.pid,
            settlement,
        ))
    };
    assert_eq!(withdraw_refusal(&settlement), PoolError::WrongState);
    assert_eq!(withdraw_refusal(&fixture.hash()), PoolError::NotFound);
    assert_eq!(
        fixture.client.get_settlement(&program.pid, &fixture.hash()),
        None
    );
    fixture.assert_books();
}

#[test]
fn a_cancel_leaves_its_settlement_for_the_resolver_to_withdraw() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    fixture.set_time(GRACE_END);
    let (settlement, actions) = program.propose(&Ground::Overdue, [SettlementAction::Cancel]);

    fixture.client.cancel(&program.pid);

    let pool = program.pool();
    assert_eq!(pool.status, PoolStatus::Cancelled);
    assert_eq!(pool.pending_settlement, None);
    assert_eq!(
        program.settlement(&settlement).state,
        SettlementState::Proposed
    );
    fixture.assert_books();
    fixture.advance(NOTICE);
    assert_eq!(
        program.execute_refusal(&settlement, &actions),
        PoolError::WrongState
    );
    program.withdraw(&settlement);
    assert_eq!(
        program.settlement(&settlement).state,
        SettlementState::Withdrawn
    );
    assert_eq!(program.pool(), pool);
}

#[test]
fn only_the_resolver_settles() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    fixture.set_time(GRACE_END);
    let actions = fixture.actions([SettlementAction::Cancel]);
    let actions_hash = fixture.actions_hash(&actions);
    let impostors = [
        fixture.admin.clone(),
        program.owner.clone(),
        fixture.account(),
    ];

    for impostor in &impostors {
        assert_eq!(
            contract_error(fixture.client.try_propose_settlement(
                impostor,
                &program.pid,
                &fixture.hash(),
                &Ground::Overdue,
                &actions_hash
            )),
            PoolError::Unauthorized
        );
    }
    let settlement = fixture.propose_settlement(&program.pid, &Ground::Overdue, &actions);
    fixture.advance(NOTICE);
    for impostor in &impostors {
        assert_eq!(
            contract_error(fixture.client.try_execute_settlement(
                impostor,
                &program.pid,
                &settlement,
                &actions
            )),
            PoolError::Unauthorized
        );
        assert_eq!(
            contract_error(fixture.client.try_withdraw_settlement(
                impostor,
                &program.pid,
                &settlement
            )),
            PoolError::Unauthorized
        );
    }
    let signed_by_stranger = fixture.signed_by_stranger(
        "execute_settlement",
        (
            fixture.resolver.clone(),
            program.pid.clone(),
            settlement.clone(),
            actions.clone(),
        ),
        || {
            fixture.client.try_execute_settlement(
                &fixture.resolver,
                &program.pid,
                &settlement,
                &actions,
            )
        },
    );
    assert!(matches!(signed_by_stranger, Err(Err(_))));

    program.execute(&settlement, &actions);

    assert_eq!(program.pool().status, PoolStatus::Cancelled);
    fixture.assert_books();
}

#[test]
fn a_disputed_request_is_paid_by_settlement() {
    let (program, item) = Program::grant();
    let fixture = &program.fixture;
    let builder = item.recipient.address();
    let release = program.disputed(&item, 400);
    let (settlement, actions) = program.propose(
        &Ground::Disputed(item.award.clone(), release.clone()),
        [SettlementAction::PayRequest(
            item.award.clone(),
            release.clone(),
        )],
    );
    fixture.advance(NOTICE);

    program.execute(&settlement, &actions);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(events::Released {
                pid: program.pid.clone(),
                award: item.award.clone(),
                release: release.clone(),
                to: builder.clone(),
                to_muxed_id: None,
                released: 400,
                fee: 0,
                paid: 400,
            }),
            fixture.event(executed(&program, &settlement, 1, 0)),
        ]
    );
    let entry = fixture
        .client
        .get_release(&program.pid, &item.award, &release)
        .unwrap();
    assert_eq!(entry.state, EntryState::Executed);
    let record = fixture.client.get_award(&program.pid, &item.award).unwrap();
    assert_eq!((record.released, record.scheduled), (400, 0));
    assert_eq!(record.open_request, None);
    assert_eq!(fixture.balance(&builder), 400);
    fixture.assert_books();
}

#[test]
fn the_resolver_never_settles_a_request_to_itself() {
    let (program, item) = Program::grant();
    let fixture = &program.fixture;
    let builder = item.recipient.address();
    let release = program.disputed(&item, 400);
    fixture.change_resolver(&builder);
    let actions = fixture.actions([SettlementAction::PayRequest(
        item.award.clone(),
        release.clone(),
    )]);
    let settlement = fixture.hash();
    fixture.client.propose_settlement(
        &builder,
        &program.pid,
        &settlement,
        &Ground::Disputed(item.award.clone(), release.clone()),
        &fixture.actions_hash(&actions),
    );
    fixture.advance(NOTICE);

    assert_eq!(
        contract_error(fixture.client.try_execute_settlement(
            &builder,
            &program.pid,
            &settlement,
            &actions
        )),
        PoolError::RefusedPayee
    );
    assert_eq!(
        program.settlement(&settlement).state,
        SettlementState::Proposed
    );
    fixture.assert_books();
    fixture.change_resolver(&fixture.resolver);
    program.execute(&settlement, &actions);

    assert_eq!(fixture.balance(&builder), 400);
    fixture.assert_books();
}

#[test]
fn a_disputed_request_is_dropped_and_its_award_reduced() {
    let (program, item) = Program::grant();
    let fixture = &program.fixture;
    let release = program.disputed(&item, 400);
    let (settlement, actions) = program.propose(
        &Ground::Disputed(item.award.clone(), release.clone()),
        [
            SettlementAction::Drop(item.award.clone(), release.clone()),
            SettlementAction::Reduce(item.award.clone(), 500),
        ],
    );
    fixture.advance(NOTICE);

    program.execute(&settlement, &actions);

    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(events::ScheduleCancelled {
                pid: program.pid.clone(),
                award: item.award.clone(),
                release: release.clone(),
                amount: 400,
                voided: true,
            }),
            fixture.event(events::Reduced {
                pid: program.pid.clone(),
                award: item.award.clone(),
                amount: 500,
            }),
            fixture.event(executed(&program, &settlement, 2, 0)),
        ]
    );
    let entry = fixture
        .client
        .get_release(&program.pid, &item.award, &release)
        .unwrap();
    assert_eq!(entry.state, EntryState::Voided);
    let record = fixture.client.get_award(&program.pid, &item.award).unwrap();
    assert_eq!((record.amount, record.scheduled), (100, 0));
    assert_eq!(record.open_request, None);
    assert_eq!(program.pool().unallocated().unwrap(), 900);
    fixture.assert_books();
}

#[test]
fn the_disputed_ground_allows_only_its_own_entry() {
    let (program, item) = Program::grant();
    let fixture = &program.fixture;
    let other = fixture.item(&fixture.holder(0), 300);
    program.award([other.clone()]);
    let release = program.disputed(&item, 400);
    let elsewhere = program.disputed(&other, 300);
    let ground = Ground::Disputed(item.award.clone(), release.clone());

    for actions in [
        [SettlementAction::Award(
            fixture.settlement_award_id(),
            plain(&fixture.holder(0)),
            10,
        )],
        [SettlementAction::Cancel],
        [SettlementAction::PayRequest(
            item.award.clone(),
            elsewhere.clone(),
        )],
        [SettlementAction::Drop(
            other.award.clone(),
            elsewhere.clone(),
        )],
        [SettlementAction::Reduce(other.award.clone(), 10)],
    ] {
        assert_eq!(
            program.refused_at_execute(&ground, actions),
            PoolError::SettlementNotAllowed
        );
    }
    let (settlement, actions) = program.propose(
        &ground,
        [
            SettlementAction::Reduce(item.award.clone(), 10),
            SettlementAction::PayRequest(item.award.clone(), release.clone()),
        ],
    );
    fixture.advance(NOTICE);
    program.execute(&settlement, &actions);

    assert_eq!(fixture.balance(&item.recipient.address()), 400);
    fixture.assert_books();
}

#[test]
fn a_dispute_the_owner_settles_during_the_notice_ends_the_ground() {
    let (program, item) = Program::grant();
    let fixture = &program.fixture;
    let release = program.disputed(&item, 400);
    let (settlement, actions) = program.propose(
        &Ground::Disputed(item.award.clone(), release.clone()),
        [SettlementAction::PayRequest(
            item.award.clone(),
            release.clone(),
        )],
    );
    fixture
        .client
        .approve_request(&program.pid, &item.award, &release);
    fixture.advance(NOTICE);

    assert_eq!(
        program.execute_refusal(&settlement, &actions),
        PoolError::SettlementNotAllowed
    );
    assert_eq!(fixture.balance(&item.recipient.address()), 400);
    fixture.assert_books();
}

#[test]
fn an_overdue_settlement_pays_or_drops_any_disputed_request() {
    let (program, paid) = Program::grant();
    let fixture = &program.fixture;
    let dropped = fixture.item(&fixture.holder(0), 300);
    program.award([dropped.clone()]);
    let paid_release = program.disputed(&paid, 400);
    let dropped_release = program.disputed(&dropped, 300);
    fixture.set_time(GRACE_END);
    let (settlement, actions) = program.propose(
        &Ground::Overdue,
        [
            SettlementAction::PayRequest(paid.award.clone(), paid_release),
            SettlementAction::Reduce(paid.award.clone(), 600),
            SettlementAction::Drop(dropped.award.clone(), dropped_release),
            SettlementAction::Reduce(dropped.award.clone(), 300),
            SettlementAction::Cancel,
        ],
    );
    fixture.advance(NOTICE);
    let owner_before = fixture.balance(&program.owner);

    program.execute(&settlement, &actions);

    assert_eq!(fixture.balance(&paid.recipient.address()), 400);
    assert_eq!(fixture.balance(&dropped.recipient.address()), 0);
    assert_eq!(fixture.balance(&program.owner) - owner_before, 600);
    let pool = program.pool();
    assert_eq!((pool.allocated, pool.released), (400, 400));
    assert_eq!(pool.status, PoolStatus::Cancelled);
    fixture.assert_books();
}

#[test]
fn a_crowdfund_whose_builder_stopped_is_settled() {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let builder = fixture.holder(0);
    let pid = fixture.create(&builder, &fixture.goal_terms(5_000));
    let backers = [fixture.holder(2_000), fixture.holder(4_000)];
    let contributions = [
        fixture.fund(&pid, &backers[0], 2_000),
        fixture.fund(&pid, &backers[1], 4_000),
    ];
    let milestones: std::vec::Vec<AwardItem> =
        (0..3).map(|_| fixture.item(&builder, 2_000)).collect();
    fixture.award(&builder, &pid, &milestones);
    let release = |milestone: &AwardItem| {
        let id = fixture.hash();
        fixture
            .client
            .release(&builder, &pid, &milestone.award, &id, &2_000, &0);
        fixture.track_release(&pid, &milestone.award, &id);
        id
    };
    let first = release(&milestones[0]);
    fixture
        .client
        .approve_release(&fixture.resolver, &pid, &milestones[0].award, &first);
    let awaiting = release(&milestones[1]);
    fixture.set_time(GRACE_END);
    let actions = fixture.actions([
        SettlementAction::Drop(milestones[1].award.clone(), awaiting.clone()),
        SettlementAction::Reduce(milestones[1].award.clone(), 2_000),
        SettlementAction::Reduce(milestones[2].award.clone(), 2_000),
        SettlementAction::Cancel,
    ]);
    let settlement = fixture.propose_settlement(&pid, &Ground::Overdue, &actions);
    fixture.advance(NOTICE);

    fixture
        .client
        .execute_settlement(&fixture.resolver, &pid, &settlement, &actions);

    let schedule_cancelled = events::ScheduleCancelled {
        pid: pid.clone(),
        award: milestones[1].award.clone(),
        release: awaiting,
        amount: 2_000,
        voided: true,
    };
    let reduced = |milestone: &AwardItem| events::Reduced {
        pid: pid.clone(),
        award: milestone.award.clone(),
        amount: 2_000,
    };
    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(schedule_cancelled),
            fixture.event(reduced(&milestones[1])),
            fixture.event(reduced(&milestones[2])),
            fixture.event(events::Cancelled {
                pid: pid.clone(),
                reason: CancelReason::Settlement,
                refundable: 4_000,
                residual: 0,
                residual_paid: 0,
            }),
            fixture.event(events::SettlementExecuted {
                pid: pid.clone(),
                settlement,
                applied: 4,
                skipped: 0,
            }),
        ]
    );
    let mut items = Vec::new(&fixture.env);
    for (from, contribution) in backers.iter().zip(&contributions) {
        items.push_back(RefundItem {
            from: from.clone(),
            contribution: contribution.clone(),
        });
    }
    fixture.client.refund(&pid, &items);

    assert_eq!(
        backers.map(|backer| fixture.balance(&backer)),
        [1_333, 2_666]
    );
    assert_eq!(fixture.balance(&builder), 1_950);
    fixture.assert_books();
}

// A cosign release opens an entry the settlement's hashed actions can't name,
// so it waits until a pending settlement is executed or withdrawn.
#[test]
fn a_cosign_release_waits_until_a_pending_settlement_ends() {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let builder = fixture.holder(0);
    let pid = fixture.create(&builder, &fixture.goal_terms(5_000));
    let backer = fixture.holder(7_000);
    let contribution = fixture.fund(&pid, &backer, 6_000);
    let milestones: std::vec::Vec<AwardItem> =
        (0..2).map(|_| fixture.item(&builder, 2_000)).collect();
    fixture.award(&builder, &pid, &milestones);
    fixture.set_time(GRACE_END);
    let release = |milestone: &AwardItem, id: &BytesN<32>| {
        fixture
            .client
            .try_release(&builder, &pid, &milestone.award, id, &2_000, &0)
    };

    let first = fixture.propose_settlement(
        &pid,
        &Ground::Overdue,
        &fixture.actions([SettlementAction::Cancel]),
    );
    let fresh = fixture.hash();
    assert_eq!(
        contract_error(release(&milestones[0], &fresh)),
        PoolError::SettlementPending
    );
    assert_eq!(
        fixture
            .client
            .get_release(&pid, &milestones[0].award, &fresh),
        None
    );
    // Once the Resolver withdraws it, the release waits for its approval.
    fixture
        .client
        .withdraw_settlement(&fixture.resolver, &pid, &first);
    release(&milestones[0], &fresh).unwrap().unwrap();
    fixture.track_release(&pid, &milestones[0].award, &fresh);
    fixture
        .client
        .approve_release(&fixture.resolver, &pid, &milestones[0].award, &fresh);

    let actions = fixture.actions([
        SettlementAction::Reduce(milestones[1].award.clone(), 2_000),
        SettlementAction::Cancel,
    ]);
    let settlement = fixture.propose_settlement(&pid, &Ground::Overdue, &actions);
    assert_eq!(
        contract_error(release(&milestones[1], &fixture.hash())),
        PoolError::SettlementPending
    );
    fixture.advance(NOTICE);
    fixture
        .client
        .execute_settlement(&fixture.resolver, &pid, &settlement, &actions);

    let pool = fixture.client.get_pool(&pid).unwrap();
    assert_eq!(pool.status, PoolStatus::Cancelled);
    assert_eq!(pool.refundable, 4_000);
    fixture.client.refund(
        &pid,
        &soroban_sdk::vec![
            &fixture.env,
            RefundItem {
                from: backer.clone(),
                contribution,
            }
        ],
    );
    assert_eq!(fixture.balance(&backer), 5_000);
    fixture.assert_books();
}

#[test]
fn cancel_comes_last_and_amounts_are_positive() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let item = fixture.item(&fixture.holder(0), 300);
    program.award([item.clone()]);
    fixture.set_time(GRACE_END);
    let reduce = |amount: i128| SettlementAction::Reduce(item.award.clone(), amount);

    assert_eq!(
        program.refused_at_execute(&Ground::Overdue, [SettlementAction::Cancel, reduce(1)]),
        PoolError::SettlementNotAllowed
    );
    assert_eq!(
        program.refused_at_execute(
            &Ground::Overdue,
            [SettlementAction::Cancel, SettlementAction::Cancel]
        ),
        PoolError::SettlementNotAllowed
    );
    assert_eq!(
        program.refused_at_execute(&Ground::Overdue, [reduce(-1)]),
        PoolError::InvalidAmount
    );
    assert_eq!(
        program.refused_at_execute(
            &Ground::Overdue,
            [SettlementAction::Award(
                fixture.settlement_award_id(),
                plain(&fixture.holder(0)),
                0
            )]
        ),
        PoolError::InvalidAmount
    );
    let (settlement, actions) = program.propose(&Ground::Overdue, [reduce(300)]);
    fixture.advance(NOTICE);
    let oversized = fixture.actions(std::vec![reduce(1); MAX_BATCH as usize + 1]);
    assert_eq!(
        program.execute_refusal(&settlement, &Vec::new(&fixture.env)),
        PoolError::BatchSize
    );
    assert_eq!(
        program.execute_refusal(&settlement, &oversized),
        PoolError::BatchSize
    );

    program.execute(&settlement, &actions);

    assert_eq!(program.pool().allocated, 0);
    fixture.assert_books();
}

#[test]
fn a_resolver_named_after_its_award_is_paid_but_never_awarded() {
    let program = Program::unlocked();
    let fixture = &program.fixture;
    let colleague = fixture.holder(0);
    let item = fixture.item(&colleague, 300);
    program.award([item.clone()]);
    fixture.change_resolver(&colleague);

    fixture.client.release(
        &program.owner,
        &program.pid,
        &item.award,
        &fixture.hash(),
        &100,
        &0,
    );

    assert_eq!(fixture.balance(&colleague), 100);
    fixture.assert_books();
    assert_eq!(
        contract_error(
            fixture
                .client
                .try_raise(&program.owner, &program.pid, &item.award, &100)
        ),
        PoolError::RefusedPayee
    );
    assert_eq!(
        contract_error(fixture.client.try_award(
            &program.owner,
            &program.pid,
            &fixture.batch([fixture.item(&colleague, 100)])
        )),
        PoolError::RefusedPayee
    );
    fixture.set_time(GRACE_END);
    let actions = fixture.actions([SettlementAction::Award(
        fixture.settlement_award_id(),
        plain(&colleague),
        100,
    )]);
    let settlement = fixture.hash();
    fixture.client.propose_settlement(
        &colleague,
        &program.pid,
        &settlement,
        &Ground::Overdue,
        &fixture.actions_hash(&actions),
    );
    fixture.advance(NOTICE);
    assert_eq!(
        contract_error(fixture.client.try_execute_settlement(
            &colleague,
            &program.pid,
            &settlement,
            &actions
        )),
        PoolError::RefusedPayee
    );
    fixture.assert_books();
}
