// SPDX-License-Identifier: MIT
use soroban_sdk::Vec;

use super::fixtures::{contract_error, Fixture};
use crate::errors::PoolError;
use crate::limits::PRE_INIT_TIMELOCK;
use crate::types::Ground;

pub fn assert_every_entrypoint_but_version_and_upgrades_needs_init(fixture: &Fixture) {
    let client = &fixture.client;
    let admin = &fixture.admin;
    let other = fixture.account();
    let token = fixture.usdc.address();
    let hash = fixture.hash();
    let refused = PoolError::NotInitialized;

    assert_eq!(
        contract_error(client.try_propose_admin(admin, &other)),
        refused
    );
    assert_eq!(contract_error(client.try_accept_admin(&other)), refused);
    assert_eq!(
        contract_error(client.try_set_default_fee(admin, &0)),
        refused
    );
    assert_eq!(
        contract_error(client.try_set_fee_account(admin, &other)),
        refused
    );
    assert_eq!(
        contract_error(client.try_set_fee_authority(admin, &other)),
        refused
    );
    assert_eq!(
        contract_error(client.try_grant_fee(&other, &other, &hash, &0, &(fixture.now() + 1))),
        refused
    );
    assert_eq!(
        contract_error(client.try_set_resolver(admin, &other)),
        refused
    );
    assert_eq!(
        contract_error(client.try_propose_guardian(admin, &other)),
        refused
    );
    assert_eq!(contract_error(client.try_cancel_guardian(admin)), refused);
    assert_eq!(
        contract_error(client.try_guardian_cancel_upgrade(&other)),
        refused
    );
    assert_eq!(
        contract_error(client.try_guardian_lift_stop(&other)),
        refused
    );
    assert_eq!(
        contract_error(client.try_guardian_cancel_admin(&other)),
        refused
    );
    assert_eq!(
        contract_error(client.try_guardian_cancel_resolver(&other)),
        refused
    );
    assert_eq!(
        contract_error(client.try_add_token(admin, &token, &None)),
        refused
    );
    assert_eq!(
        contract_error(client.try_remove_token(admin, &token)),
        refused
    );
    assert_eq!(contract_error(client.try_pause_entries(admin)), refused);
    assert_eq!(contract_error(client.try_unpause(admin)), refused);
    assert_eq!(
        contract_error(client.try_stop(admin, &(fixture.now() + 1))),
        refused
    );
    assert_eq!(contract_error(client.try_lift_stop(admin)), refused);
    assert_eq!(
        contract_error(client.try_set_timelock(admin, &PRE_INIT_TIMELOCK)),
        refused
    );
    assert_eq!(contract_error(client.try_renounce_upgrades(admin)), refused);
    assert_eq!(
        contract_error(client.try_create_pool(&other, &hash, &fixture.terms())),
        refused
    );
    assert_eq!(
        contract_error(client.try_fund(&hash, &hash, &other, &1)),
        refused
    );
    assert_eq!(
        contract_error(client.try_extend_settle_by(&other, &hash, &1)),
        refused
    );
    assert_eq!(
        contract_error(client.try_extend_goal_by(&other, &hash, &1)),
        refused
    );
    assert_eq!(contract_error(client.try_withdraw(&hash, &1)), refused);
    assert_eq!(
        contract_error(client.try_withdraw_contribution(&hash, &other, &hash)),
        refused
    );
    assert_eq!(contract_error(client.try_cancel(&hash)), refused);
    assert_eq!(
        contract_error(client.try_refund(&hash, &Vec::new(&fixture.env))),
        refused
    );
    assert_eq!(contract_error(client.try_claim_residual(&hash)), refused);
    assert_eq!(contract_error(client.try_sweep_fees(&token)), refused);
    assert_eq!(
        contract_error(client.try_award(&other, &hash, &Vec::new(&fixture.env))),
        refused
    );
    assert_eq!(
        contract_error(client.try_raise(&other, &hash, &hash, &1)),
        refused
    );
    assert_eq!(contract_error(client.try_reduce(&hash, &hash, &1)), refused);
    assert_eq!(
        contract_error(client.try_release(&other, &hash, &hash, &hash, &1, &0)),
        refused
    );
    assert_eq!(
        contract_error(client.try_approve_release(&other, &hash, &hash, &hash)),
        refused
    );
    assert_eq!(
        contract_error(client.try_schedule(&other, &hash, &hash, &hash, &1, &1)),
        refused
    );
    assert_eq!(
        contract_error(client.try_execute(&hash, &hash, &hash)),
        refused
    );
    assert_eq!(
        contract_error(client.try_cancel_scheduled(&hash, &hash, &hash)),
        refused
    );
    assert_eq!(contract_error(client.try_expire(&hash, &hash)), refused);
    assert_eq!(contract_error(client.try_claim(&hash, &hash)), refused);
    assert_eq!(
        contract_error(client.try_set_manager(&hash, &None, &0)),
        refused
    );
    assert_eq!(
        contract_error(client.try_request_payment(&hash, &hash, &hash, &1)),
        refused
    );
    assert_eq!(
        contract_error(client.try_approve_request(&hash, &hash, &hash)),
        refused
    );
    assert_eq!(
        contract_error(client.try_dispute(&hash, &hash, &hash)),
        refused
    );
    assert_eq!(
        contract_error(client.try_request_settlement(&hash)),
        refused
    );
    assert_eq!(
        contract_error(client.try_decline_settlement_request(&other, &hash)),
        refused
    );
    assert_eq!(
        contract_error(client.try_propose_settlement(
            &other,
            &hash,
            &hash,
            &Ground::Overdue,
            &hash
        )),
        refused
    );
    assert_eq!(
        contract_error(client.try_execute_settlement(
            &other,
            &hash,
            &hash,
            &Vec::new(&fixture.env)
        )),
        refused
    );
    assert_eq!(
        contract_error(client.try_withdraw_settlement(&other, &hash, &hash)),
        refused
    );
    assert_eq!(
        contract_error(client.try_expire_settlement(&hash, &hash)),
        refused
    );
    assert_eq!(contract_error(client.try_config()), refused);
    assert_eq!(contract_error(client.try_admin_pending()), refused);
    assert_eq!(contract_error(client.try_resolver_pending()), refused);
    assert_eq!(contract_error(client.try_guardian()), refused);
    assert_eq!(contract_error(client.try_guardian_pending()), refused);
    assert_eq!(contract_error(client.try_pool_key(&other, &hash)), refused);
    assert_eq!(contract_error(client.try_token_info(&token)), refused);
    assert_eq!(contract_error(client.try_stop_state()), refused);
    assert_eq!(contract_error(client.try_timelock()), refused);
    assert_eq!(contract_error(client.try_timelock_pending()), refused);
    assert_eq!(contract_error(client.try_get_pool(&hash)), refused);
    assert_eq!(
        contract_error(client.try_get_contribution(&hash, &other, &hash)),
        refused
    );
    assert_eq!(contract_error(client.try_fee_owed(&token)), refused);
    assert_eq!(contract_error(client.try_get_award(&hash, &hash)), refused);
    assert_eq!(
        contract_error(client.try_get_release(&hash, &hash, &hash)),
        refused
    );
    assert_eq!(
        contract_error(client.try_get_settlement(&hash, &hash)),
        refused
    );
}
