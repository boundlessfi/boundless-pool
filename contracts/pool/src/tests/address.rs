// SPDX-License-Identifier: MIT
use soroban_sdk::{vec, Address, MuxedAddress};

use crate::address::{
    check_fee_account, check_funder, check_issuer, check_manager, check_owner, check_payee,
    check_role, check_token, PayeeContext,
};
use crate::errors::PoolError;
use crate::limits::DAY;
use crate::testutils::fixtures::{
    contract_error, missing_account, missing_contract, muxed, plain, trustline, Fixture, SETTLE_BY,
};
use crate::types::{Ground, SettlementAction};

struct Payees {
    fixture: Fixture,
    owner: Address,
    manager: Address,
}

impl Payees {
    fn new() -> Payees {
        let fixture = Fixture::deployed();
        let owner = fixture.account();
        let manager = fixture.account();
        Payees {
            fixture,
            owner,
            manager,
        }
    }

    fn context(&self, cosign: bool) -> PayeeContext {
        let fixture = &self.fixture;
        PayeeContext {
            token: fixture.usdc.address(),
            token_issuer: Some(fixture.usdc_issuer()),
            owner: self.owner.clone(),
            cosign,
            roles: vec![
                &fixture.env,
                fixture.fee_account.clone(),
                fixture.resolver.clone(),
                fixture.admin.clone(),
                fixture.fee_authority.clone(),
                self.manager.clone(),
            ],
        }
    }

    fn check(&self, recipient: &MuxedAddress) -> Result<(), PoolError> {
        self.check_in(&self.context(false), recipient)
    }

    fn check_in(&self, context: &PayeeContext, recipient: &MuxedAddress) -> Result<(), PoolError> {
        let fixture = &self.fixture;
        fixture.env.as_contract(&fixture.pool, || {
            check_payee(&fixture.env, context, recipient)
        })
    }

    fn holder(&self, authorized: bool) -> Address {
        let holder = self.fixture.account();
        trustline(&self.fixture.env, &holder, &self.fixture.usdc, authorized);
        holder
    }
}

fn in_pool<T>(fixture: &Fixture, check: impl FnOnce() -> T) -> T {
    fixture.env.as_contract(&fixture.pool, check)
}

#[test]
fn accepted_payees() {
    let payees = Payees::new();
    let contract = payees.fixture.deployed_contract();

    assert_eq!(payees.check(&plain(&payees.holder(true))), Ok(()));
    assert_eq!(payees.check(&plain(&payees.fixture.account())), Ok(()));
    assert_eq!(payees.check(&plain(&payees.holder(false))), Ok(()));
    assert_eq!(payees.check(&muxed(&payees.holder(true))), Ok(()));
    assert_eq!(payees.check(&plain(&contract)), Ok(()));
    assert_eq!(payees.check(&muxed(&contract)), Ok(()));
}

#[test]
fn a_muxed_account_needs_an_authorized_trustline() {
    let payees = Payees::new();

    assert_eq!(
        payees.check(&muxed(&payees.fixture.account())),
        Err(PoolError::RefusedPayee)
    );
    assert_eq!(
        payees.check(&muxed(&payees.holder(false))),
        Err(PoolError::RefusedPayee)
    );
}

#[test]
fn a_muxed_account_is_accepted_for_the_native_token() {
    let payees = Payees::new();
    let mut context = payees.context(false);
    context.token = payees.fixture.native.clone();
    context.token_issuer = None;

    assert_eq!(
        payees.check_in(&context, &muxed(&payees.fixture.account())),
        Ok(())
    );
}

#[test]
fn payees_that_would_lose_the_payment_are_refused() {
    let payees = Payees::new();
    let fixture = &payees.fixture;
    let issuer = fixture.usdc_issuer();
    let refused = Err(PoolError::RefusedPayee);

    assert_eq!(payees.check(&plain(&fixture.pool)), refused);
    assert_eq!(payees.check(&muxed(&fixture.pool)), refused);
    assert_eq!(payees.check(&plain(&fixture.usdc.address())), refused);
    assert_eq!(
        payees.check(&plain(&fixture.issued_token().address())),
        refused
    );
    assert_eq!(payees.check(&plain(&fixture.native)), refused);
    assert_eq!(payees.check(&plain(&issuer)), refused);
    assert_eq!(payees.check(&muxed(&issuer)), refused);
    assert_eq!(
        payees.check(&plain(&missing_account(&fixture.env))),
        refused
    );
    assert_eq!(
        payees.check(&muxed(&missing_account(&fixture.env))),
        refused
    );
    assert_eq!(
        payees.check(&plain(&missing_contract(&fixture.env))),
        refused
    );
    assert_eq!(
        payees.check(&muxed(&missing_contract(&fixture.env))),
        refused
    );
}

#[test]
fn role_addresses_are_refused() {
    let payees = Payees::new();
    let fixture = &payees.fixture;
    let refused = Err(PoolError::RefusedPayee);

    assert_eq!(payees.check(&plain(&fixture.fee_account)), refused);
    assert_eq!(payees.check(&plain(&fixture.resolver)), refused);
    assert_eq!(payees.check(&plain(&fixture.admin)), refused);
    assert_eq!(payees.check(&plain(&fixture.fee_authority)), refused);
    assert_eq!(payees.check(&plain(&payees.manager)), refused);
}

// The address a Resolver change names is refused from set_resolver on, by
// award, raise and a settlement Award, not only once the change is in force.
#[test]
fn a_resolver_change_in_waiting_is_refused_as_a_payee() {
    let fixture = Fixture::unpaused();
    fixture.accept_fees();
    let (admin, client) = (&fixture.admin, &fixture.client);
    let owner = fixture.holder(3_000);
    let pid = fixture.create(&owner, &fixture.terms());
    fixture.fund(&pid, &owner, 2_000);
    let incoming = fixture.holder(0);
    let earlier = fixture.item(&incoming, 100);
    fixture.award(&owner, &pid, [earlier.clone()]);
    let refused = PoolError::RefusedPayee;

    client.set_resolver(admin, &incoming);
    assert_eq!(client.config().resolver, fixture.resolver);
    assert_eq!(
        contract_error(client.try_award(
            &owner,
            &pid,
            &fixture.batch([fixture.item(&incoming, 500)])
        )),
        refused
    );
    assert_eq!(
        contract_error(client.try_raise(&owner, &pid, &earlier.award, &100)),
        refused
    );
    // Naming the Resolver in force drops the change.
    client.set_resolver(admin, &fixture.resolver);
    fixture.award(&owner, &pid, [fixture.item(&incoming, 500)]);
    client.raise(&owner, &pid, &earlier.award, &100);

    fixture.set_time(SETTLE_BY + 14 * DAY);
    let actions = fixture.actions([SettlementAction::Award(
        fixture.settlement_award_id(),
        plain(&incoming),
        100,
    )]);
    let settlement = fixture.propose_settlement(&pid, &Ground::Overdue, &actions);
    fixture.advance(7 * DAY);
    client.set_resolver(admin, &incoming);
    assert_eq!(
        contract_error(client.try_execute_settlement(
            &fixture.resolver,
            &pid,
            &settlement,
            &actions
        )),
        refused
    );
    fixture.assert_books();
}

#[test]
fn the_owner_is_a_payee_only_in_cosign_pools() {
    let payees = Payees::new();
    let owner = plain(&payees.owner);

    assert_eq!(payees.check(&owner), Err(PoolError::RefusedPayee));
    assert_eq!(payees.check_in(&payees.context(true), &owner), Ok(()));
}

#[test]
fn owner_rules() {
    let fixture = Fixture::deployed();
    let issuer = Some(fixture.usdc_issuer());
    let check = |owner: &Address| in_pool(&fixture, || check_owner(&fixture.env, owner, &issuer));
    let refused = Err(PoolError::InvalidArgument);

    assert_eq!(check(&fixture.account()), Ok(()));
    assert_eq!(check(&fixture.deployed_contract()), Ok(()));
    assert_eq!(check(&missing_account(&fixture.env)), refused);
    assert_eq!(check(&fixture.pool), refused);
    assert_eq!(check(&fixture.usdc.address()), refused);
    assert_eq!(check(&fixture.usdc_issuer()), refused);
}

#[test]
fn funder_rules() {
    let fixture = Fixture::deployed();
    let check = |funder: &Address| in_pool(&fixture, || check_funder(&fixture.env, funder));

    assert_eq!(check(&fixture.account()), Ok(()));
    assert_eq!(check(&fixture.deployed_contract()), Ok(()));
    assert_eq!(check(&fixture.pool), Err(PoolError::InvalidArgument));
}

#[test]
fn manager_rules() {
    let fixture = Fixture::deployed();
    let owner = fixture.account();
    let check =
        |manager: &Address| in_pool(&fixture, || check_manager(&fixture.env, manager, &owner));
    let refused = Err(PoolError::InvalidArgument);

    assert_eq!(check(&fixture.account()), Ok(()));
    assert_eq!(check(&owner), refused);
    assert_eq!(check(&missing_account(&fixture.env)), refused);
    assert_eq!(check(&fixture.pool), refused);
}

#[test]
fn role_and_fee_account_rules() {
    let fixture = Fixture::deployed();
    let fee_account =
        |account: &Address| in_pool(&fixture, || check_fee_account(&fixture.env, account));
    let refused = Err(PoolError::InvalidArgument);

    assert_eq!(check_role(&fixture.account()), Ok(()));
    assert_eq!(check_role(&fixture.deployed_contract()), Ok(()));
    assert_eq!(check_role(&missing_account(&fixture.env)), refused);
    assert_eq!(check_role(&missing_contract(&fixture.env)), refused);
    assert_eq!(fee_account(&fixture.account()), Ok(()));
    assert_eq!(fee_account(&fixture.deployed_contract()), Ok(()));
    assert_eq!(fee_account(&fixture.pool), refused);
    assert_eq!(fee_account(&fixture.usdc.address()), refused);
    assert_eq!(fee_account(&missing_account(&fixture.env)), refused);
}

#[test]
fn only_stellar_asset_contracts_are_tokens() {
    let fixture = Fixture::deployed();
    let refused = Err(PoolError::InvalidArgument);

    assert_eq!(check_token(&fixture.usdc.address()), Ok(()));
    assert_eq!(check_token(&fixture.native), Ok(()));
    assert_eq!(check_token(&fixture.deployed_contract()), refused);
    assert_eq!(check_token(&fixture.account()), refused);
    assert_eq!(check_token(&missing_contract(&fixture.env)), refused);
}

#[test]
fn a_token_takes_only_the_issuer_its_name_gives() {
    let fixture = Fixture::deployed();
    let env = &fixture.env;
    let refused = Err(PoolError::InvalidArgument);
    let issuer = fixture.account();
    let other = fixture.account();
    let usdc = fixture.usdc.address();

    assert_eq!(
        check_issuer(env, &usdc, &Some(fixture.usdc_issuer())),
        Ok(())
    );
    assert_eq!(check_issuer(env, &usdc, &Some(other.clone())), refused);
    assert_eq!(
        check_issuer(env, &usdc, &Some(fixture.pool.clone())),
        refused
    );
    assert_eq!(check_issuer(env, &usdc, &None), refused);
    assert_eq!(check_issuer(env, &fixture.native, &None), Ok(()));
    assert_eq!(
        check_issuer(env, &fixture.native, &Some(issuer.clone())),
        refused
    );
    for code in ["A", "USDC", "ABCDE", "ABCDEFGHIJKL"] {
        let token = fixture.asset_contract(code, &issuer);
        assert_eq!(
            check_issuer(env, &token, &Some(issuer.clone())),
            Ok(()),
            "{code}"
        );
        assert_eq!(
            check_issuer(env, &token, &Some(other.clone())),
            refused,
            "{code}"
        );
        assert_eq!(check_issuer(env, &token, &None), refused, "{code}");
    }
}
