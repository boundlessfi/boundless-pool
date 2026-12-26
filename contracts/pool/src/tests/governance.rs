// SPDX-License-Identifier: MIT
use soroban_sdk::{vec, Address, Env, TryFromVal, Val};

use crate::errors::PoolError;
use crate::events;
use crate::limits::{
    ADMIN_PENDING_WINDOW, DAY, MIN_GUARDIAN_CHANGE_DELAY, MIN_TIMELOCK, RESOLVER_CHANGE_DELAY,
    STOP_MAX, STOP_RENEWAL_SLACK,
};
use crate::storage::PoolKey;
use crate::testutils::fixtures::{
    contract_error, missing_account, Fixture, SETTLE_BY, START, SUCCESSOR_VERSION,
};
use crate::types::{
    AdminProposal, Ground, GuardianPending, ResolverPending, SettlementAction, StopState,
};

fn stored<T: TryFromVal<Env, Val>>(fixture: &Fixture, key: PoolKey) -> Option<T> {
    fixture
        .env
        .as_contract(&fixture.pool, || fixture.env.storage().instance().get(&key))
}

// The admin stops, proposes a fix a day later, renews the stop to its cap,
// lifts it and applies the upgrade. The renewal needs a guardian in force.
#[test]
fn the_stop_and_upgrade_sequence() {
    let fixture = Fixture::deployed();
    let (admin, client) = (&fixture.admin, &fixture.client);
    client.stop(admin, &(START + STOP_MAX));
    fixture.advance(DAY);
    let wasm_hash = fixture.propose_successor();
    let executable_at = START + DAY + MIN_TIMELOCK;
    let cap = executable_at + STOP_RENEWAL_SLACK;

    assert_eq!(
        contract_error(client.try_stop(admin, &cap)),
        PoolError::LimitExceeded
    );
    fixture.install_guardian();
    assert_eq!(
        contract_error(client.try_stop(admin, &(cap + 1))),
        PoolError::LimitExceeded
    );
    client.stop(admin, &cap);
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::Stopped {
            until: cap,
            renewal: true,
        })]
    );
    assert_eq!(
        client.stop_state(),
        Some(StopState {
            until: cap,
            started_at: START,
            renewed: true,
        })
    );

    fixture.set_time(executable_at);
    client.lift_stop(admin);
    assert_eq!(fixture.emitted(), [fixture.event(events::StopLifted {})]);
    assert_eq!(client.stop_state().unwrap().until, executable_at);

    client.apply_upgrade(admin);
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::UpgradeCompleted {
            wasm_hash,
            version: fixture.text(SUCCESSOR_VERSION),
        })]
    );
    assert_eq!(client.version(), fixture.text(SUCCESSOR_VERSION));
}

// A new Resolver is in force RESOLVER_CHANGE_DELAY after it is set, and a new
// admin accepts one timelock in force after it was proposed.
#[test]
fn role_changes_wait_their_delays() {
    let fixture = Fixture::deployed();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let resolver = fixture.account();
    let new_admin = fixture.account();

    client.set_resolver(admin, &resolver);
    assert_eq!(client.config().resolver, fixture.resolver);
    assert_eq!(
        client.resolver_pending(),
        Some(ResolverPending {
            resolver: resolver.clone(),
            effective_at: START + RESOLVER_CHANGE_DELAY,
        })
    );
    fixture.set_time(START + RESOLVER_CHANGE_DELAY);
    assert_eq!(client.config().resolver, resolver);
    assert_eq!(client.resolver_pending(), None);

    client.propose_admin(admin, &new_admin);
    assert_eq!(
        contract_error(client.try_accept_admin(&new_admin)),
        PoolError::TooEarly
    );
    fixture.advance(MIN_TIMELOCK);
    client.accept_admin(&new_admin);
    assert_eq!(client.config().admin, new_admin);
    assert_eq!(client.admin_pending(), None);
}

#[test]
fn the_first_guardian_takes_effect_one_timelock_after_its_proposal() {
    let fixture = Fixture::deployed();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let guardian = fixture.account();
    let effective_at = START + MIN_TIMELOCK;
    assert_eq!(client.guardian(), None);

    client.propose_guardian(admin, &guardian);

    fixture.assert_signed_only_by(admin, "propose_guardian", (admin.clone(), guardian.clone()));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::GuardianProposed {
            guardian: guardian.clone(),
            effective_at,
        })]
    );
    let pending = GuardianPending {
        guardian: guardian.clone(),
        effective_at,
    };
    assert_eq!(client.guardian_pending(), Some(pending.clone()));
    assert_eq!(client.guardian(), None);

    fixture.set_time(effective_at - 1);
    client.stop(admin, &(effective_at - 1 + DAY));
    fixture.propose_successor();
    assert_eq!(
        contract_error(client.try_guardian_lift_stop(&guardian)),
        PoolError::Unauthorized
    );

    fixture.set_time(effective_at);
    assert_eq!(client.guardian(), Some(guardian.clone()));
    assert_eq!(client.guardian_pending(), None);
    // The stop renews with the guardian in force, which then lifts it.
    client.stop(
        admin,
        &(effective_at - 1 + MIN_TIMELOCK + STOP_RENEWAL_SLACK),
    );
    client.guardian_lift_stop(&guardian);
    // In force with no write: the next change to the role moves it in.
    assert_eq!(stored::<Address>(&fixture, PoolKey::Guardian), None);
    assert_eq!(
        stored::<GuardianPending>(&fixture, PoolKey::GuardianPending),
        Some(pending)
    );

    let next = fixture.account();
    client.propose_guardian(admin, &next);
    assert_eq!(stored(&fixture, PoolKey::Guardian), Some(guardian.clone()));
    assert_eq!(client.guardian(), Some(guardian));
    assert_eq!(
        client.guardian_pending(),
        Some(GuardianPending {
            guardian: next,
            effective_at: effective_at + MIN_GUARDIAN_CHANGE_DELAY,
        })
    );
}

#[test]
fn a_replacement_guardian_waits_a_week_or_a_longer_timelock() {
    for timelock in [MIN_TIMELOCK, MIN_GUARDIAN_CHANGE_DELAY + DAY] {
        let fixture = Fixture::deployed();
        let (admin, client) = (&fixture.admin, &fixture.client);
        let (guardian, next) = (fixture.install_guardian(), fixture.account());
        client.set_timelock(admin, &timelock);
        client.propose_guardian(admin, &next);
        let effective_at = START + timelock.max(MIN_GUARDIAN_CHANGE_DELAY);

        // Until then the one it replaces still cancels an upgrade.
        fixture.propose_successor();
        fixture.set_time(effective_at - 1);
        client.guardian_cancel_upgrade(&guardian);

        fixture.set_time(effective_at);
        assert_eq!(client.guardian(), Some(next));
        assert_eq!(
            contract_error(client.try_guardian_lift_stop(&guardian)),
            PoolError::Unauthorized
        );
    }
}

// Someone holding the admin's keys names a guardian of their own, then stops
// the exits late enough for that guardian to be in force before the stop ends,
// so it renews and their code lands inside it. That leaves the exits open for
// four days first; a second earlier and the stop ends too soon to renew.
#[test]
fn a_stop_cannot_hide_the_replacement_of_the_guardian() {
    let in_force = START + MIN_GUARDIAN_CHANGE_DELAY;
    let earliest = in_force - STOP_MAX + 1;
    assert!(earliest - START > 4 * DAY);
    for (stopped_at, hidden) in [(START, false), (earliest - 1, false), (earliest, true)] {
        let fixture = Fixture::deployed();
        let (admin, client) = (&fixture.admin, &fixture.client);
        fixture.install_guardian();
        client.propose_guardian(admin, &fixture.account());
        fixture.set_time(stopped_at);
        client.stop(admin, &(stopped_at + STOP_MAX));

        fixture.set_time(client.guardian_pending().unwrap().effective_at);
        fixture.propose_successor();
        let cap = fixture.now() + MIN_TIMELOCK + STOP_RENEWAL_SLACK;
        let renewed = client.try_stop(admin, &cap);
        if hidden {
            assert_eq!(renewed, Ok(Ok(())));
        } else {
            assert_eq!(contract_error(renewed), PoolError::LimitExceeded);
            assert_eq!(
                contract_error(client.try_stop(admin, &(fixture.now() + 1))),
                PoolError::LimitExceeded
            );
            assert!(client.stop_state().unwrap().until <= fixture.now());
        }
    }
}

#[test]
fn only_the_admin_cancels_a_guardian_change_and_a_guardian_is_only_replaced() {
    let fixture = Fixture::deployed();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let guardian = fixture.account();
    assert_eq!(
        contract_error(client.try_cancel_guardian(admin)),
        PoolError::WrongState
    );
    client.propose_guardian(admin, &guardian);

    assert_eq!(
        contract_error(client.try_propose_guardian(&guardian, &fixture.account())),
        PoolError::Unauthorized
    );
    assert_eq!(
        contract_error(client.try_cancel_guardian(&guardian)),
        PoolError::Unauthorized
    );
    client.cancel_guardian(admin);
    fixture.assert_signed_only_by(admin, "cancel_guardian", (admin.clone(),));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::GuardianProposalCancelled {
            guardian: guardian.clone(),
        })]
    );
    assert_eq!(client.guardian_pending(), None);
    fixture.set_time(START + MIN_TIMELOCK);
    assert_eq!(client.guardian(), None);

    client.propose_guardian(admin, &guardian);
    fixture.advance(MIN_TIMELOCK);
    // In force, so nothing is pending to cancel, and naming it again changes
    // nothing.
    assert_eq!(
        contract_error(client.try_cancel_guardian(admin)),
        PoolError::WrongState
    );
    assert_eq!(
        contract_error(client.try_propose_guardian(admin, &guardian)),
        PoolError::InvalidArgument
    );
    let next = fixture.account();
    client.propose_guardian(admin, &next);
    client.cancel_guardian(admin);
    assert_eq!(client.guardian(), Some(guardian));
}

// No address holds two of the admin, the Resolver and the guardian, counting
// each one's change in waiting.
#[test]
fn the_admin_the_resolver_and_the_guardian_stay_three_addresses() {
    let fixture = Fixture::deployed();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let refused = PoolError::InvalidArgument;
    let guardian = fixture.account();
    let resolver = fixture.account();
    let new_admin = fixture.account();

    for taken in [admin, &fixture.resolver, &missing_account(&fixture.env)] {
        assert_eq!(
            contract_error(client.try_propose_guardian(admin, taken)),
            refused
        );
    }
    client.set_resolver(admin, &resolver);
    client.propose_admin(admin, &new_admin);
    for taken in [&resolver, &new_admin] {
        assert_eq!(
            contract_error(client.try_propose_guardian(admin, taken)),
            refused
        );
    }
    assert_eq!(
        contract_error(client.try_set_resolver(admin, &new_admin)),
        refused
    );
    assert_eq!(
        contract_error(client.try_propose_admin(admin, &resolver)),
        refused
    );

    client.propose_guardian(admin, &guardian);
    assert_eq!(
        contract_error(client.try_set_resolver(admin, &guardian)),
        refused
    );
    assert_eq!(
        contract_error(client.try_propose_admin(admin, &guardian)),
        refused
    );
    fixture.set_time(START + MIN_TIMELOCK);
    assert_eq!(client.guardian(), Some(guardian.clone()));
    assert_eq!(
        contract_error(client.try_set_resolver(admin, &guardian)),
        refused
    );
    assert_eq!(
        contract_error(client.try_propose_admin(admin, &guardian)),
        refused
    );
}

#[test]
fn an_upgrade_is_not_applied_while_a_guardian_change_waits() {
    for cancelled in [false, true] {
        let fixture = Fixture::deployed();
        let (admin, client) = (&fixture.admin, &fixture.client);
        fixture.propose_successor();
        fixture.advance(1);
        let effective_at = fixture.now() + MIN_TIMELOCK;
        client.propose_guardian(admin, &fixture.account());

        fixture.set_time(START + MIN_TIMELOCK);
        assert_eq!(
            contract_error(client.try_apply_upgrade(admin)),
            PoolError::UpgradeNotAllowed
        );
        assert!(client.upgrade_proposal().is_some());

        if cancelled {
            client.cancel_guardian(admin);
        } else {
            fixture.set_time(effective_at);
        }
        client.apply_upgrade(admin);
        assert_eq!(client.version(), fixture.text(SUCCESSOR_VERSION));
    }
}

#[test]
fn a_renewal_needs_a_guardian_in_force() {
    let fixture = Fixture::deployed();
    let (admin, client) = (&fixture.admin, &fixture.client);
    client.propose_guardian(admin, &fixture.account());
    client.stop(admin, &(START + STOP_MAX));
    fixture.advance(DAY);
    fixture.propose_successor();
    let cap = START + DAY + MIN_TIMELOCK + STOP_RENEWAL_SLACK;

    assert_eq!(
        contract_error(client.try_stop(admin, &cap)),
        PoolError::LimitExceeded
    );
    fixture.install_guardian();
    client.stop(admin, &cap);
    assert!(client.stop_state().unwrap().renewed);
}

#[test]
fn the_guardian_cancels_the_pending_upgrade() {
    let fixture = Fixture::deployed();
    let client = &fixture.client;
    let guardian = fixture.install_guardian();
    assert_eq!(
        contract_error(client.try_guardian_cancel_upgrade(&guardian)),
        PoolError::UpgradeNotAllowed
    );
    let wasm_hash = fixture.propose_successor();
    for other in [&fixture.admin, &fixture.account()] {
        assert_eq!(
            contract_error(client.try_guardian_cancel_upgrade(other)),
            PoolError::Unauthorized
        );
    }

    client.guardian_cancel_upgrade(&guardian);

    fixture.assert_signed_only_by(&guardian, "guardian_cancel_upgrade", (guardian.clone(),));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::GuardianUpgradeCancelled { wasm_hash })]
    );
    assert_eq!(client.upgrade_proposal(), None);
}

#[test]
fn the_guardian_lifts_only_a_renewed_stop() {
    let fixture = Fixture::deployed();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let guardian = fixture.install_guardian();
    assert_eq!(
        contract_error(client.try_guardian_lift_stop(&guardian)),
        PoolError::WrongState
    );
    client.stop(admin, &(START + STOP_MAX));
    fixture.advance(DAY);
    fixture.propose_successor();
    for other in [admin, &fixture.account()] {
        assert_eq!(
            contract_error(client.try_guardian_lift_stop(other)),
            PoolError::Unauthorized
        );
    }
    assert_eq!(
        contract_error(client.try_guardian_lift_stop(&guardian)),
        PoolError::WrongState
    );
    let cap = START + DAY + MIN_TIMELOCK + STOP_RENEWAL_SLACK;
    client.stop(admin, &cap);
    fixture.advance(60);

    client.guardian_lift_stop(&guardian);

    fixture.assert_signed_only_by(&guardian, "guardian_lift_stop", (guardian.clone(),));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::GuardianStopLifted {})]
    );
    assert_eq!(
        client.stop_state(),
        Some(StopState {
            until: START + DAY + 60,
            started_at: START,
            renewed: true,
        })
    );
    // The gap before a new incident runs from the guardian's lift too.
    assert_eq!(
        contract_error(client.try_stop(admin, &(START + DAY + 61))),
        PoolError::LimitExceeded
    );
}

// The admin's first stop of an incident runs its course: the guardian can't
// lift it, and cancelling the upgrade it waits for leaves it in place.
#[test]
fn the_admins_first_stop_runs_its_course() {
    let fixture = Fixture::deployed();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let guardian = fixture.install_guardian();
    fixture.propose_successor();
    let until = START + STOP_MAX;
    client.stop(admin, &until);

    assert_eq!(
        contract_error(client.try_guardian_lift_stop(&guardian)),
        PoolError::WrongState
    );
    client.guardian_cancel_upgrade(&guardian);

    fixture.set_time(until - 1);
    assert_eq!(
        contract_error(client.try_guardian_lift_stop(&guardian)),
        PoolError::WrongState
    );
    assert_eq!(
        client.stop_state(),
        Some(StopState {
            until,
            started_at: START,
            renewed: false,
        })
    );
    assert_eq!(
        contract_error(client.try_sweep_fees(&fixture.usdc.address())),
        PoolError::Stopped
    );
    fixture.set_time(until);
    assert_eq!(
        contract_error(client.try_sweep_fees(&fixture.usdc.address())),
        PoolError::WrongState
    );
}

#[test]
fn the_guardian_cancels_an_admin_rotation() {
    let fixture = Fixture::deployed();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let guardian = fixture.install_guardian();
    let new_admin = fixture.account();
    assert_eq!(
        contract_error(client.try_guardian_cancel_admin(&guardian)),
        PoolError::WrongState
    );
    client.propose_admin(admin, &new_admin);
    assert_eq!(
        stored(&fixture, PoolKey::AdminPendingFrom),
        Some(START + MIN_TIMELOCK)
    );
    assert_eq!(
        contract_error(client.try_guardian_cancel_admin(admin)),
        PoolError::Unauthorized
    );

    client.guardian_cancel_admin(&guardian);

    fixture.assert_signed_only_by(&guardian, "guardian_cancel_admin", (guardian.clone(),));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::GuardianAdminCancelled {
            admin: new_admin.clone(),
        })]
    );
    assert_eq!(client.admin_pending(), None);
    assert_eq!(stored::<u64>(&fixture, PoolKey::AdminPendingFrom), None);
    fixture.set_time(START + MIN_TIMELOCK);
    assert_eq!(
        contract_error(client.try_accept_admin(&new_admin)),
        PoolError::Unauthorized
    );
    assert_eq!(client.config().admin, *admin);
}

#[test]
fn the_guardian_cancels_a_resolver_change() {
    let fixture = Fixture::deployed();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let guardian = fixture.install_guardian();
    let resolver = fixture.account();
    assert_eq!(
        contract_error(client.try_guardian_cancel_resolver(&guardian)),
        PoolError::WrongState
    );
    client.set_resolver(admin, &resolver);
    assert_eq!(
        contract_error(client.try_guardian_cancel_resolver(admin)),
        PoolError::Unauthorized
    );

    client.guardian_cancel_resolver(&guardian);

    fixture.assert_signed_only_by(&guardian, "guardian_cancel_resolver", (guardian.clone(),));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::GuardianResolverCancelled {
            resolver: resolver.clone(),
        })]
    );
    assert_eq!(client.resolver_pending(), None);
    fixture.set_time(START + RESOLVER_CHANGE_DELAY);
    assert_eq!(client.config().resolver, fixture.resolver);

    // A change in force is past cancelling.
    client.set_resolver(admin, &resolver);
    fixture.advance(RESOLVER_CHANGE_DELAY);
    assert_eq!(
        contract_error(client.try_guardian_cancel_resolver(&guardian)),
        PoolError::WrongState
    );
    assert_eq!(client.config().resolver, resolver);
}

#[test]
fn the_resolver_in_force_acts_until_its_change_takes_effect() {
    let fixture = Fixture::unpaused();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let owner = fixture.holder(0);
    let pid = fixture.create(&owner, &fixture.terms());
    let resolver = fixture.account();
    let other = fixture.account();

    client.set_resolver(admin, &resolver);
    assert_eq!(
        contract_error(client.try_extend_settle_by(&resolver, &pid, &(SETTLE_BY + 1))),
        PoolError::Unauthorized
    );
    client.extend_settle_by(&fixture.resolver, &pid, &(SETTLE_BY + 1));

    // Naming the Resolver in force drops the change; a new one restarts the
    // delay.
    client.set_resolver(admin, &fixture.resolver);
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::ResolverSet {
            resolver: fixture.resolver.clone(),
        })]
    );
    assert_eq!(client.resolver_pending(), None);
    client.set_resolver(admin, &resolver);
    fixture.advance(DAY);
    client.set_resolver(admin, &other);
    assert_eq!(
        client.resolver_pending(),
        Some(ResolverPending {
            resolver: other.clone(),
            effective_at: START + DAY + RESOLVER_CHANGE_DELAY,
        })
    );

    fixture.advance(RESOLVER_CHANGE_DELAY);
    assert_eq!(
        contract_error(client.try_extend_settle_by(&fixture.resolver, &pid, &(SETTLE_BY + 2))),
        PoolError::Unauthorized
    );
    client.extend_settle_by(&other, &pid, &(SETTLE_BY + 2));
    assert_eq!(client.config().resolver, other);
    // The next change moves the one in force into place first.
    client.set_resolver(admin, &resolver);
    assert_eq!(stored(&fixture, PoolKey::Resolver), Some(other.clone()));
    assert_eq!(client.config().resolver, other);
}

// A rotation proposed before 3.4.0 has no AdminPendingFrom: it is taken as it
// was proposed, and still never makes the Resolver the admin.
#[test]
fn a_rotation_proposed_before_3_4_0_is_taken_as_proposed() {
    let fixture = Fixture::deployed();
    let client = &fixture.client;
    let propose = |admin: &Address| {
        fixture.env.as_contract(&fixture.pool, || {
            fixture.env.storage().instance().set(
                &PoolKey::AdminPending,
                &AdminProposal {
                    admin: admin.clone(),
                    expires_at: START + ADMIN_PENDING_WINDOW,
                },
            )
        })
    };

    propose(&fixture.resolver);
    assert_eq!(
        contract_error(client.try_accept_admin(&fixture.resolver)),
        PoolError::InvalidArgument
    );
    let new_admin = fixture.account();
    propose(&new_admin);
    client.accept_admin(&new_admin);
    assert_eq!(client.config().admin, new_admin);
}

// The guardian holds no admin or Resolver power, so it can move no money and
// change no configuration.
#[test]
fn the_guardian_holds_no_other_role() {
    let fixture = Fixture::unpaused();
    let client = &fixture.client;
    let guardian = fixture.install_guardian();
    let other = fixture.account();
    let owner = fixture.holder(0);
    let pid = fixture.create(&owner, &fixture.terms());
    let hash = fixture.hash();
    let token = fixture.usdc.address();
    let version = fixture.text(SUCCESSOR_VERSION);
    let refused = PoolError::Unauthorized;
    fixture.propose_successor();

    let refusals = [
        contract_error(client.try_propose_admin(&guardian, &other)),
        contract_error(client.try_set_default_fee(&guardian, &0)),
        contract_error(client.try_set_fee_account(&guardian, &other)),
        contract_error(client.try_set_fee_authority(&guardian, &other)),
        contract_error(client.try_set_resolver(&guardian, &other)),
        contract_error(client.try_propose_guardian(&guardian, &other)),
        contract_error(client.try_cancel_guardian(&guardian)),
        contract_error(client.try_add_token(&guardian, &token, &Some(fixture.usdc_issuer()))),
        contract_error(client.try_remove_token(&guardian, &token)),
        contract_error(client.try_pause_entries(&guardian)),
        contract_error(client.try_unpause(&guardian)),
        contract_error(client.try_stop(&guardian, &(START + 1))),
        contract_error(client.try_lift_stop(&guardian)),
        contract_error(client.try_set_timelock(&guardian, &MIN_TIMELOCK)),
        contract_error(client.try_propose_upgrade(&guardian, &hash, &version)),
        contract_error(client.try_cancel_upgrade(&guardian)),
        contract_error(client.try_apply_upgrade(&guardian)),
        contract_error(client.try_renounce_upgrades(&guardian)),
        contract_error(client.try_grant_fee(&guardian, &other, &hash, &0, &(START + 1))),
        contract_error(client.try_extend_settle_by(&guardian, &pid, &(SETTLE_BY + 1))),
        contract_error(client.try_decline_settlement_request(&guardian, &pid)),
        contract_error(client.try_propose_settlement(
            &guardian,
            &pid,
            &hash,
            &Ground::OwnerRequest,
            &hash,
        )),
        contract_error(client.try_execute_settlement(
            &guardian,
            &pid,
            &hash,
            &vec![&fixture.env, SettlementAction::Cancel],
        )),
        contract_error(client.try_approve_release(&guardian, &pid, &hash, &hash)),
        contract_error(client.try_withdraw_settlement(&guardian, &pid, &hash)),
    ];

    assert!(
        refusals.iter().all(|error| *error == refused),
        "{refusals:?}"
    );
}
