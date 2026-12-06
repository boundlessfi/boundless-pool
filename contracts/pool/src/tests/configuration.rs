// SPDX-License-Identifier: MIT
use soroban_sdk::{Address, BytesN};

use crate::errors::PoolError;
use crate::events;
use crate::limits::{
    ADMIN_PENDING_WINDOW, FEE_GRANT_MAX, MAX_FEE_BPS, MIN_TIMELOCK, RESOLVER_CHANGE_DELAY,
};
use crate::storage::PoolKey;
use crate::testutils::fixtures::{
    contract_error, missing_account, Fixture, DEFAULT_FEE_BPS, START, SUCCESSOR_VERSION,
};
use crate::types::{AdminProposal, FeeGrant, ResolverPending, TokenInfo};

fn fee_grant(fixture: &Fixture, pid: &BytesN<32>) -> Option<FeeGrant> {
    fixture.env.as_contract(&fixture.pool, || {
        fixture
            .env
            .storage()
            .persistent()
            .get(&PoolKey::FeeGrant(pid.clone()))
    })
}

#[test]
fn admin_change_takes_a_proposal_and_an_acceptance() {
    let fixture = Fixture::deployed();
    let new_admin = fixture.account();
    let from = START + MIN_TIMELOCK;
    let expires_at = from + ADMIN_PENDING_WINDOW;

    fixture.client.propose_admin(&fixture.admin, &new_admin);
    fixture.assert_signed_only_by(
        &fixture.admin,
        "propose_admin",
        (fixture.admin.clone(), new_admin.clone()),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::AdminProposed {
            admin: new_admin.clone(),
            expires_at,
        })]
    );
    assert_eq!(
        fixture.client.admin_pending(),
        Some(AdminProposal {
            admin: new_admin.clone(),
            expires_at,
        })
    );

    fixture.set_time(from - 1);
    assert_eq!(
        contract_error(fixture.client.try_accept_admin(&new_admin)),
        PoolError::TooEarly
    );
    fixture.set_time(from);
    fixture.client.accept_admin(&new_admin);
    fixture.assert_signed_only_by(&new_admin, "accept_admin", (new_admin.clone(),));
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::AdminChanged {
            admin: new_admin.clone(),
        })]
    );
    assert_eq!(fixture.client.config().admin, new_admin);
    assert_eq!(fixture.client.admin_pending(), None);
    assert_eq!(
        contract_error(fixture.client.try_set_default_fee(&fixture.admin, &0)),
        PoolError::Unauthorized
    );
    fixture.client.set_default_fee(&new_admin, &0);
}

#[test]
fn admin_change_refuses_the_wrong_parties() {
    let fixture = Fixture::deployed();
    let new_admin = fixture.account();
    let stranger = fixture.account();

    assert_eq!(
        contract_error(fixture.client.try_propose_admin(&stranger, &new_admin)),
        PoolError::Unauthorized
    );
    assert_eq!(
        contract_error(fixture.client.try_accept_admin(&new_admin)),
        PoolError::Unauthorized
    );
    fixture.client.propose_admin(&fixture.admin, &new_admin);
    assert_eq!(
        contract_error(fixture.client.try_accept_admin(&stranger)),
        PoolError::Unauthorized
    );
}

#[test]
fn admin_change_expires() {
    let fixture = Fixture::deployed();
    let new_admin = fixture.account();
    fixture.client.propose_admin(&fixture.admin, &new_admin);

    fixture.set_time(START + MIN_TIMELOCK + ADMIN_PENDING_WINDOW);

    assert_eq!(
        contract_error(fixture.client.try_accept_admin(&new_admin)),
        PoolError::TooLate
    );
}

#[test]
fn admin_change_keeps_the_admin_apart_from_the_resolver() {
    let fixture = Fixture::deployed();
    let new_admin = fixture.account();

    assert_eq!(
        contract_error(
            fixture
                .client
                .try_propose_admin(&fixture.admin, &fixture.resolver)
        ),
        PoolError::InvalidArgument
    );
    fixture.client.propose_admin(&fixture.admin, &new_admin);
    assert_eq!(
        contract_error(fixture.client.try_set_resolver(&fixture.admin, &new_admin)),
        PoolError::InvalidArgument
    );
}

#[test]
fn admin_change_needs_an_existing_address() {
    let fixture = Fixture::deployed();

    assert_eq!(
        contract_error(
            fixture
                .client
                .try_propose_admin(&fixture.admin, &missing_account(&fixture.env))
        ),
        PoolError::InvalidArgument
    );
}

#[test]
fn a_new_admin_proposal_replaces_the_last() {
    let fixture = Fixture::deployed();
    let first = fixture.account();
    let second = fixture.account();
    fixture.client.propose_admin(&fixture.admin, &first);

    fixture.client.propose_admin(&fixture.admin, &second);

    fixture.set_time(START + MIN_TIMELOCK);
    assert_eq!(
        contract_error(fixture.client.try_accept_admin(&first)),
        PoolError::Unauthorized
    );
    fixture.client.accept_admin(&second);
    assert_eq!(fixture.client.config().admin, second);
}

#[test]
fn default_fee_is_admin_set_up_to_the_cap() {
    let fixture = Fixture::deployed();

    assert_eq!(
        contract_error(fixture.client.try_set_default_fee(&fixture.account(), &100)),
        PoolError::Unauthorized
    );
    assert_eq!(
        contract_error(
            fixture
                .client
                .try_set_default_fee(&fixture.admin, &(MAX_FEE_BPS + 1))
        ),
        PoolError::InvalidArgument
    );

    fixture.client.set_default_fee(&fixture.admin, &MAX_FEE_BPS);

    fixture.assert_signed_only_by(
        &fixture.admin,
        "set_default_fee",
        (fixture.admin.clone(), MAX_FEE_BPS),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::DefaultFeeSet {
            fee_bps: MAX_FEE_BPS,
        })]
    );
    assert_eq!(fixture.client.config().default_fee_bps, MAX_FEE_BPS);
}

#[test]
fn fee_account_must_be_able_to_receive() {
    let fixture = Fixture::deployed();
    let account = fixture.account();
    let refused = |candidate: &Address| {
        contract_error(
            fixture
                .client
                .try_set_fee_account(&fixture.admin, candidate),
        )
    };

    assert_eq!(
        contract_error(
            fixture
                .client
                .try_set_fee_account(&fixture.account(), &account)
        ),
        PoolError::Unauthorized
    );
    assert_eq!(
        refused(&missing_account(&fixture.env)),
        PoolError::InvalidArgument
    );
    assert_eq!(refused(&fixture.usdc.address()), PoolError::InvalidArgument);
    assert_eq!(refused(&fixture.pool), PoolError::InvalidArgument);

    fixture.client.set_fee_account(&fixture.admin, &account);

    fixture.assert_signed_only_by(
        &fixture.admin,
        "set_fee_account",
        (fixture.admin.clone(), account.clone()),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::FeeAccountSet {
            account: account.clone(),
        })]
    );
    assert_eq!(fixture.client.config().fee_account, account);
}

#[test]
fn fee_authority_is_admin_set_and_must_exist() {
    let fixture = Fixture::deployed();
    let authority = fixture.deployed_contract();

    assert_eq!(
        contract_error(
            fixture
                .client
                .try_set_fee_authority(&fixture.account(), &authority)
        ),
        PoolError::Unauthorized
    );
    assert_eq!(
        contract_error(
            fixture
                .client
                .try_set_fee_authority(&fixture.admin, &missing_account(&fixture.env))
        ),
        PoolError::InvalidArgument
    );

    fixture.client.set_fee_authority(&fixture.admin, &authority);

    fixture.assert_signed_only_by(
        &fixture.admin,
        "set_fee_authority",
        (fixture.admin.clone(), authority.clone()),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::FeeAuthoritySet {
            authority: authority.clone(),
        })]
    );
    assert_eq!(fixture.client.config().fee_authority, authority);
}

#[test]
fn resolver_is_admin_set_and_differs_from_the_admin() {
    let fixture = Fixture::deployed();
    let resolver = fixture.account();

    assert_eq!(
        contract_error(
            fixture
                .client
                .try_set_resolver(&fixture.account(), &resolver)
        ),
        PoolError::Unauthorized
    );
    assert_eq!(
        contract_error(
            fixture
                .client
                .try_set_resolver(&fixture.admin, &fixture.admin)
        ),
        PoolError::InvalidArgument
    );
    assert_eq!(
        contract_error(
            fixture
                .client
                .try_set_resolver(&fixture.admin, &missing_account(&fixture.env))
        ),
        PoolError::InvalidArgument
    );

    fixture.client.set_resolver(&fixture.admin, &resolver);

    fixture.assert_signed_only_by(
        &fixture.admin,
        "set_resolver",
        (fixture.admin.clone(), resolver.clone()),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::ResolverSet {
            resolver: resolver.clone(),
        })]
    );
    let effective_at = START + RESOLVER_CHANGE_DELAY;
    assert_eq!(
        fixture.client.resolver_pending(),
        Some(ResolverPending {
            resolver: resolver.clone(),
            effective_at,
        })
    );
    fixture.set_time(effective_at - 1);
    assert_eq!(fixture.client.config().resolver, fixture.resolver);
    fixture.set_time(effective_at);
    assert_eq!(fixture.client.config().resolver, resolver);
}

#[test]
fn fee_grant_is_written_for_the_pool_key() {
    let fixture = Fixture::deployed();
    let owner = fixture.account();
    let pool_id = fixture.hash();
    let pid = fixture.client.pool_key(&owner, &pool_id);
    let expires_at = START + FEE_GRANT_MAX;

    fixture
        .client
        .grant_fee(&fixture.fee_authority, &owner, &pool_id, &100, &expires_at);

    fixture.assert_signed_only_by(
        &fixture.fee_authority,
        "grant_fee",
        (
            fixture.fee_authority.clone(),
            owner,
            pool_id,
            100u32,
            expires_at,
        ),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::FeeGranted {
            pid: pid.clone(),
            fee_bps: 100,
            expires_at,
        })]
    );
    assert_eq!(
        fee_grant(&fixture, &pid),
        Some(FeeGrant {
            fee_bps: 100,
            expires_at,
        })
    );
}

#[test]
fn a_new_fee_grant_replaces_the_last() {
    let fixture = Fixture::deployed();
    let owner = fixture.account();
    let pool_id = fixture.hash();
    let pid = fixture.client.pool_key(&owner, &pool_id);
    fixture
        .client
        .grant_fee(&fixture.fee_authority, &owner, &pool_id, &100, &(START + 1));

    fixture
        .client
        .grant_fee(&fixture.fee_authority, &owner, &pool_id, &0, &(START + 2));

    assert_eq!(
        fee_grant(&fixture, &pid),
        Some(FeeGrant {
            fee_bps: 0,
            expires_at: START + 2,
        })
    );
}

#[test]
fn fee_grant_refusals() {
    let fixture = Fixture::deployed();
    let owner = fixture.account();
    let pool_id = fixture.hash();
    let grant = |authority: &Address, fee_bps: u32, expires_at: u64| {
        contract_error(fixture.client.try_grant_fee(
            authority,
            &owner,
            &pool_id,
            &fee_bps,
            &expires_at,
        ))
    };

    assert_eq!(
        grant(&fixture.admin, 100, START + 1),
        PoolError::Unauthorized
    );
    assert_eq!(
        grant(&fixture.fee_authority, DEFAULT_FEE_BPS, START + 1),
        PoolError::InvalidArgument
    );
    assert_eq!(
        grant(&fixture.fee_authority, 100, START),
        PoolError::InvalidArgument
    );
    assert_eq!(
        grant(&fixture.fee_authority, 100, START + FEE_GRANT_MAX + 1),
        PoolError::InvalidArgument
    );

    fixture.store_pool(&owner, &pool_id);
    assert_eq!(
        grant(&fixture.fee_authority, 100, START + 1),
        PoolError::AlreadyExists
    );
}

#[test]
fn tokens_are_registered_with_their_issuer() {
    let fixture = Fixture::deployed();
    let token = fixture.issued_token();
    let issuer = Some(token.issuer().address());

    assert_eq!(
        contract_error(
            fixture
                .client
                .try_add_token(&fixture.account(), &token.address(), &issuer)
        ),
        PoolError::Unauthorized
    );

    fixture
        .client
        .add_token(&fixture.admin, &token.address(), &issuer);

    fixture.assert_signed_only_by(
        &fixture.admin,
        "add_token",
        (fixture.admin.clone(), token.address(), issuer.clone()),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::TokenAdded {
            token: token.address(),
            issuer: issuer.clone(),
        })]
    );
    assert_eq!(
        fixture.client.token_info(&token.address()),
        Some(TokenInfo { issuer })
    );
}

#[test]
fn token_registration_refusals() {
    let fixture = Fixture::deployed();
    let token = fixture.issued_token();
    let add = |token: &Address, issuer: Option<Address>| {
        contract_error(fixture.client.try_add_token(&fixture.admin, token, &issuer))
    };

    assert_eq!(
        add(&fixture.deployed_contract(), Some(fixture.account())),
        PoolError::InvalidArgument
    );
    assert_eq!(add(&token.address(), None), PoolError::InvalidArgument);
    assert_eq!(
        add(&fixture.native, Some(fixture.account())),
        PoolError::InvalidArgument
    );
    assert_eq!(
        add(&fixture.usdc.address(), Some(fixture.usdc_issuer())),
        PoolError::AlreadyExists
    );
    assert_eq!(add(&fixture.native, None), PoolError::AlreadyExists);

    fixture
        .client
        .set_fee_account(&fixture.admin, &token.issuer().address());
    assert_eq!(
        add(&token.address(), Some(token.issuer().address())),
        PoolError::InvalidArgument
    );
}

#[test]
fn a_token_is_registered_only_with_the_issuer_its_name_gives() {
    let fixture = Fixture::deployed();
    let issuer = fixture.account();
    let token = fixture.asset_contract("ABCDEFGHIJKL", &issuer);
    let add = |token: &Address, issuer: Option<Address>| {
        contract_error(fixture.client.try_add_token(&fixture.admin, token, &issuer))
    };

    assert_eq!(
        add(&token, Some(fixture.account())),
        PoolError::InvalidArgument
    );
    assert_eq!(
        add(&token, Some(fixture.usdc_issuer())),
        PoolError::InvalidArgument
    );
    assert_eq!(fixture.client.token_info(&token), None);
    fixture
        .client
        .add_token(&fixture.admin, &token, &Some(issuer.clone()));
    assert_eq!(
        fixture.client.token_info(&token),
        Some(TokenInfo {
            issuer: Some(issuer.clone())
        })
    );

    fixture.client.remove_token(&fixture.admin, &fixture.native);
    assert_eq!(
        add(&fixture.native, Some(issuer)),
        PoolError::InvalidArgument
    );
    fixture
        .client
        .add_token(&fixture.admin, &fixture.native, &None);
    assert_eq!(
        fixture.client.token_info(&fixture.native),
        Some(TokenInfo { issuer: None })
    );
}

#[test]
fn tokens_can_be_removed() {
    let fixture = Fixture::deployed();
    let usdc = fixture.usdc.address();

    assert_eq!(
        contract_error(fixture.client.try_remove_token(&fixture.account(), &usdc)),
        PoolError::Unauthorized
    );

    fixture.client.remove_token(&fixture.admin, &usdc);

    fixture.assert_signed_only_by(
        &fixture.admin,
        "remove_token",
        (fixture.admin.clone(), usdc.clone()),
    );
    assert_eq!(
        fixture.emitted(),
        [fixture.event(events::TokenRemoved {
            token: usdc.clone(),
        })]
    );
    assert_eq!(fixture.client.token_info(&usdc), None);
    assert_eq!(
        contract_error(fixture.client.try_remove_token(&fixture.admin, &usdc)),
        PoolError::TokenNotSupported
    );
    fixture
        .client
        .add_token(&fixture.admin, &usdc, &Some(fixture.usdc_issuer()));
}

#[test]
fn role_calls_need_the_role_signature() {
    let fixture = Fixture::deployed();
    fixture.env.set_auths(&[]);

    assert!(matches!(
        fixture.client.try_set_default_fee(&fixture.admin, &0),
        Err(Err(_))
    ));
    assert!(matches!(
        fixture.client.try_grant_fee(
            &fixture.fee_authority,
            &fixture.account(),
            &fixture.hash(),
            &0,
            &(START + 1)
        ),
        Err(Err(_))
    ));
    assert!(matches!(
        fixture.client.try_propose_upgrade(
            &fixture.admin,
            &fixture.hash(),
            &fixture.text(SUCCESSOR_VERSION)
        ),
        Err(Err(_))
    ));
    assert_eq!(fixture.client.config().default_fee_bps, DEFAULT_FEE_BPS);
}
