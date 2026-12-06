// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, String};

use crate::errors::PoolError;
use crate::events;
use crate::limits::{CONFIG_VERSION, MAX_FEE_BPS, MAX_TIMELOCK, MIN_TIMELOCK, VERSION};
use crate::testutils::fixtures::{
    account, contract_error, missing_account, DataKey, Fixture, DEFAULT_FEE_BPS, START,
};
use crate::types::{ConfigV1, ConfigView, PoolConfig, TokenInfo, TokenRegistration};
use crate::PoolContract;

fn expected_view(fixture: &Fixture) -> ConfigView {
    ConfigView {
        config: ConfigV1 {
            version: CONFIG_VERSION,
            initialized_at: START,
        },
        admin: fixture.admin.clone(),
        fee_account: fixture.fee_account.clone(),
        default_fee_bps: DEFAULT_FEE_BPS,
        fee_authority: fixture.fee_authority.clone(),
        resolver: fixture.resolver.clone(),
        entries_paused: true,
        upgrades_renounced: false,
    }
}

fn legacy_entries(fixture: &Fixture) -> (Option<Address>, Option<String>, Option<bool>) {
    fixture.env.as_contract(&fixture.pool, || {
        let instance = fixture.env.storage().instance();
        (
            instance.get(&DataKey::Admin),
            instance.get(&DataKey::Version),
            instance.get(&DataKey::Paused),
        )
    })
}

fn refusal(change: impl FnOnce(&Fixture, &mut PoolConfig)) -> PoolError {
    let fixture = Fixture::upgraded_from_events();
    let mut config = fixture.config();
    change(&fixture, &mut config);
    contract_error(fixture.client.try_init_from_events_v1(&config))
}

#[test]
fn constructor_configures_a_fresh_deploy_with_entries_paused() {
    let fixture = Fixture::deployed();

    assert_eq!(fixture.client.config(), expected_view(&fixture));
    assert_eq!(fixture.client.timelock(), MIN_TIMELOCK);
    assert_eq!(
        fixture.client.token_info(&fixture.usdc.address()),
        Some(TokenInfo {
            issuer: Some(fixture.usdc_issuer()),
        })
    );
    assert_eq!(
        fixture.client.token_info(&fixture.native),
        Some(TokenInfo { issuer: None })
    );
}

#[test]
#[should_panic(expected = "Error(Contract, #6)")]
fn constructor_refuses_an_invalid_configuration() {
    let fixture = Fixture::unregistered();
    let mut config = fixture.config();
    config.default_fee_bps = MAX_FEE_BPS + 1;
    fixture
        .env
        .register_at(&fixture.pool, PoolContract, (config,));
}

#[test]
#[should_panic(expected = "Error(Contract, #6)")]
fn constructor_refuses_an_admin_that_does_not_exist() {
    let fixture = Fixture::unregistered();
    let mut config = fixture.config();
    config.admin = missing_account(&fixture.env);
    fixture
        .env
        .register_at(&fixture.pool, PoolContract, (config,));
}

#[test]
fn init_from_events_v1_configures_the_upgraded_instance() {
    let fixture = Fixture::upgraded_from_events();
    let config = fixture.config();

    fixture.client.init_from_events_v1(&config);

    fixture.assert_signed_only_by(&fixture.admin, "init_from_events_v1", (config,));
    assert_eq!(
        fixture.emitted(),
        [
            fixture.event(events::Initialized {
                version: fixture.text(VERSION),
                admin: fixture.admin.clone(),
                fee_account: fixture.fee_account.clone(),
                default_fee_bps: DEFAULT_FEE_BPS,
                fee_authority: fixture.fee_authority.clone(),
                resolver: fixture.resolver.clone(),
                timelock_secs: MIN_TIMELOCK,
            }),
            fixture.event(events::TokenAdded {
                token: fixture.usdc.address(),
                issuer: Some(fixture.usdc_issuer()),
            }),
            fixture.event(events::TokenAdded {
                token: fixture.native.clone(),
                issuer: None,
            }),
        ]
    );
    assert_eq!(fixture.client.config(), expected_view(&fixture));
}

#[test]
fn init_from_events_v1_leaves_the_legacy_entries_untouched() {
    let fixture = Fixture::upgraded_from_events();
    let before = legacy_entries(&fixture);

    fixture.client.init_from_events_v1(&fixture.config());

    assert_eq!(legacy_entries(&fixture), before);
    assert_eq!(before.0, Some(fixture.admin.clone()));
}

#[test]
fn init_from_events_v1_runs_once() {
    let fixture = Fixture::upgraded_from_events();
    fixture.client.init_from_events_v1(&fixture.config());
    fixture.advance(1);

    assert_eq!(
        contract_error(fixture.client.try_init_from_events_v1(&fixture.config())),
        PoolError::AlreadyInitialized
    );
    assert_eq!(fixture.client.config(), expected_view(&fixture));
}

#[test]
fn init_from_events_v1_refuses_a_fresh_deploy() {
    let fixture = Fixture::deployed();

    assert_eq!(
        contract_error(fixture.client.try_init_from_events_v1(&fixture.config())),
        PoolError::AlreadyInitialized
    );
}

#[test]
fn init_from_events_v1_needs_the_events_version_entry() {
    let fixture = Fixture::upgraded_from(None);

    assert_eq!(
        contract_error(fixture.client.try_init_from_events_v1(&fixture.config())),
        PoolError::NotUpgradedFromEvents
    );
}

#[test]
fn init_from_events_v1_needs_the_stored_admin() {
    assert_eq!(
        refusal(|fixture, config| config.admin = fixture.account()),
        PoolError::Unauthorized
    );
}

#[test]
fn init_from_events_v1_refuses_while_an_upgrade_is_pending() {
    let fixture = Fixture::upgraded_from_events();
    fixture.propose_successor();

    assert_eq!(
        contract_error(fixture.client.try_init_from_events_v1(&fixture.config())),
        PoolError::UpgradeNotAllowed
    );
}

#[test]
fn init_refuses_out_of_range_fees_and_timelocks() {
    assert_eq!(
        refusal(|_, config| config.default_fee_bps = MAX_FEE_BPS + 1),
        PoolError::InvalidArgument
    );
    assert_eq!(
        refusal(|_, config| config.timelock_secs = MIN_TIMELOCK - 1),
        PoolError::InvalidArgument
    );
    assert_eq!(
        refusal(|_, config| config.timelock_secs = MAX_TIMELOCK + 1),
        PoolError::InvalidArgument
    );
}

#[test]
fn init_accepts_the_fee_and_timelock_bounds() {
    let fixture = Fixture::upgraded_from_events();
    let mut config = fixture.config();
    config.default_fee_bps = MAX_FEE_BPS;
    config.timelock_secs = MAX_TIMELOCK;

    fixture.client.init_from_events_v1(&config);

    assert_eq!(fixture.client.config().default_fee_bps, MAX_FEE_BPS);
    assert_eq!(fixture.client.timelock(), MAX_TIMELOCK);
}

#[test]
fn init_refuses_invalid_role_addresses() {
    assert_eq!(
        refusal(|fixture, config| config.resolver = fixture.admin.clone()),
        PoolError::InvalidArgument
    );
    assert_eq!(
        refusal(|fixture, config| config.resolver = missing_account(&fixture.env)),
        PoolError::InvalidArgument
    );
    assert_eq!(
        refusal(|fixture, config| config.fee_authority = missing_account(&fixture.env)),
        PoolError::InvalidArgument
    );
    assert_eq!(
        refusal(|fixture, config| config.fee_account = missing_account(&fixture.env)),
        PoolError::InvalidArgument
    );
    assert_eq!(
        refusal(|fixture, config| config.fee_account = fixture.usdc.address()),
        PoolError::InvalidArgument
    );
    assert_eq!(
        refusal(|fixture, config| config.fee_account = fixture.pool.clone()),
        PoolError::InvalidArgument
    );
    assert_eq!(
        refusal(|fixture, config| config.fee_account = fixture.usdc_issuer()),
        PoolError::InvalidArgument
    );
}

#[test]
fn init_refuses_invalid_token_registrations() {
    let registration =
        |token: Address, issuer: Option<Address>| TokenRegistration { token, issuer };

    assert_eq!(
        refusal(|fixture, config| config.tokens.push_back(registration(
            fixture.deployed_contract(),
            Some(account(&fixture.env))
        ))),
        PoolError::InvalidArgument
    );
    assert_eq!(
        refusal(|fixture, config| config
            .tokens
            .push_back(registration(fixture.issued_token().address(), None))),
        PoolError::InvalidArgument
    );
    assert_eq!(
        refusal(|fixture, config| {
            config.tokens = soroban_sdk::vec![
                &fixture.env,
                registration(fixture.native.clone(), Some(account(&fixture.env)))
            ]
        }),
        PoolError::InvalidArgument
    );
    assert_eq!(
        refusal(|fixture, config| config.tokens.push_back(registration(
            fixture.issued_token().address(),
            Some(account(&fixture.env))
        ))),
        PoolError::InvalidArgument
    );
    assert_eq!(
        refusal(|fixture, config| config.tokens.push_back(registration(
            fixture.issued_token().address(),
            Some(fixture.usdc_issuer())
        ))),
        PoolError::InvalidArgument
    );
    assert_eq!(
        refusal(|fixture, config| config.tokens.push_back(registration(
            fixture.usdc.address(),
            Some(fixture.usdc_issuer())
        ))),
        PoolError::AlreadyExists
    );
}
