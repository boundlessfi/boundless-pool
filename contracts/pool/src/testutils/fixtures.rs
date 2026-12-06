// SPDX-License-Identifier: MIT
use core::cell::RefCell;
use core::fmt::Debug;
use std::rc::Rc;

use soroban_sdk::testutils::{
    Address as _, AuthorizedFunction, AuthorizedInvocation, BytesN as _, ContractEvents,
    Events as _, IssuerFlags, Ledger, MockAuth, MockAuthInvoke, MuxedAddress as _,
    StellarAssetContract,
};
use soroban_sdk::token::{StellarAssetClient, TokenClient};
use soroban_sdk::xdr::{
    AccountEntry, AccountEntryExt, AccountId, AlphaNum12, AlphaNum4, Asset, AssetCode12,
    AssetCode4, ContractEvent, ContractEventBody, ContractEventType, LedgerEntry, LedgerEntryData,
    LedgerEntryExt, LedgerKey, LedgerKeyAccount, LedgerKeyTrustLine, Limits, PublicKey, ScAddress,
    ScVal, SequenceNumber, Thresholds, TrustLineAsset, TrustLineEntry, TrustLineEntryExt,
    TrustLineFlags, Uint256, WriteXdr,
};
use soroban_sdk::{
    contract, contractimpl, contracttype, vec, Address, Bytes, BytesN, ContractExecutable, Env,
    Event, IntoVal, InvokeError, MuxedAddress, String, Symbol, TryFromVal, Val, Vec,
};

use super::auth::{recorded, AuthCheck};
use super::books::Books;
use crate::errors::PoolError;
use crate::limits::{DAY, MIN_TIMELOCK, RESOLVER_CHANGE_DELAY, SETTLEMENT_AWARD_ID_BYTE};
use crate::storage::PoolKey;
use crate::types::{
    AwardItem, FeeMode, Ground, Pool, PoolConfig, PoolStatus, PoolTerms, PoolWindows,
    SettlementAction, TokenRegistration,
};
use crate::{PoolContract, PoolContractClient};

pub const START: u64 = 1_800_000_000;
pub const DEFAULT_FEE_BPS: u32 = 250;
pub const SUCCESSOR_VERSION: &str = "3.3.1";
pub const GOAL_BY: u64 = START + 30 * DAY;
pub const SETTLE_BY: u64 = START + 90 * DAY;
pub const MUX_ID: u64 = 7;

#[contracttype]
pub enum DataKey {
    Admin,
    Version,
    Paused,
}

#[contract]
pub struct EventsV1;

#[contractimpl]
impl EventsV1 {
    pub fn __constructor(env: Env, admin: Address, version: Option<String>) {
        env.storage().instance().set(&DataKey::Admin, &admin);
        if let Some(version) = version {
            env.storage().instance().set(&DataKey::Version, &version);
        }
        env.storage().instance().set(&DataKey::Paused, &true);
    }

    pub fn install(env: Env, wasm_hash: BytesN<32>) {
        env.deployer()
            .update_current_contract(ContractExecutable::Wasm(wasm_hash));
    }
}

#[contract]
pub struct Successor;

#[contractimpl]
impl Successor {
    pub fn version(env: Env) -> String {
        String::from_str(&env, SUCCESSOR_VERSION)
    }
}

pub struct Fixture {
    pub env: Env,
    pub pool: Address,
    pub client: PoolContractClient<'static>,
    pub admin: Address,
    pub resolver: Address,
    pub fee_authority: Address,
    pub fee_account: Address,
    pub usdc: StellarAssetContract,
    pub native: Address,
    pub books: RefCell<Books>,
    // Checks the recorded authorization of every pool call (TEST-PLAN
    // section 2).
    pub auth: AuthCheck,
}

impl Fixture {
    pub fn deployed() -> Fixture {
        let fixture = Fixture::unregistered();
        fixture
            .env
            .register_at(&fixture.pool, PoolContract, (fixture.config(),));
        fixture
    }

    pub fn unpaused() -> Fixture {
        Fixture::unpaused_in(Env::default())
    }

    pub fn unpaused_in(env: Env) -> Fixture {
        let fixture = Fixture::unregistered_in(env);
        fixture
            .env
            .register_at(&fixture.pool, PoolContract, (fixture.config(),));
        fixture.client.unpause(&fixture.admin);
        fixture
    }

    pub fn upgraded_from_events() -> Fixture {
        Fixture::upgraded_from(Some("3.3.0"))
    }

    pub fn upgraded_from(legacy_version: Option<&str>) -> Fixture {
        let fixture = Fixture::unregistered();
        let env = &fixture.env;
        let version = legacy_version.map(|version| String::from_str(env, version));
        env.register_at(&fixture.pool, EventsV1, (fixture.admin.clone(), version));
        EventsV1Client::new(env, &fixture.pool).install(&env.upload(PoolContract));
        fixture
    }

    /// A fixture over a pool already running at `pool` with the roles of
    /// `config`, paying in `usdc`, which the caller has registered.
    pub fn attach(
        env: Env,
        pool: Address,
        config: &PoolConfig,
        usdc: StellarAssetContract,
    ) -> Fixture {
        env.mock_all_auths();
        let native = env
            .deployer()
            .with_stellar_asset(Bytes::from_array(&env, &[0; 4]))
            .deployed_address();
        Fixture {
            client: PoolContractClient::new(&env, &pool),
            auth: AuthCheck::install(&env, &pool),
            pool,
            admin: config.admin.clone(),
            resolver: config.resolver.clone(),
            fee_authority: config.fee_authority.clone(),
            fee_account: config.fee_account.clone(),
            usdc,
            native,
            books: RefCell::default(),
            env,
        }
    }

    pub fn unregistered() -> Fixture {
        Fixture::unregistered_in(Env::default())
    }

    fn unregistered_in(env: Env) -> Fixture {
        env.mock_all_auths();
        env.ledger().set_timestamp(START);
        let pool = Address::generate(&env);
        let usdc = env.register_stellar_asset_contract_v2(account(&env));
        usdc.issuer().set_flag(IssuerFlags::RevocableFlag);
        let native = env
            .deployer()
            .with_stellar_asset(Bytes::from_array(&env, &[0; 4]))
            .deploy();
        Fixture {
            client: PoolContractClient::new(&env, &pool),
            auth: AuthCheck::install(&env, &pool),
            pool,
            admin: account(&env),
            resolver: account(&env),
            fee_authority: account(&env),
            fee_account: account(&env),
            usdc,
            native,
            books: RefCell::default(),
            env,
        }
    }

    pub fn config(&self) -> PoolConfig {
        PoolConfig {
            admin: self.admin.clone(),
            fee_account: self.fee_account.clone(),
            default_fee_bps: DEFAULT_FEE_BPS,
            fee_authority: self.fee_authority.clone(),
            resolver: self.resolver.clone(),
            timelock_secs: MIN_TIMELOCK,
            tokens: vec![
                &self.env,
                TokenRegistration {
                    token: self.usdc.address(),
                    issuer: Some(self.usdc_issuer()),
                },
                TokenRegistration {
                    token: self.native.clone(),
                    issuer: None,
                },
            ],
        }
    }

    pub fn usdc_issuer(&self) -> Address {
        self.usdc.issuer().address()
    }

    pub fn now(&self) -> u64 {
        self.env.ledger().timestamp()
    }

    pub fn set_time(&self, timestamp: u64) {
        self.env.ledger().set_timestamp(timestamp);
    }

    pub fn advance(&self, secs: u64) {
        self.set_time(self.now() + secs);
    }

    pub fn account(&self) -> Address {
        account(&self.env)
    }

    pub fn holder(&self, amount: i128) -> Address {
        let holder = self.account();
        trustline(&self.env, &holder, &self.usdc, true);
        self.mint(&holder, amount);
        holder
    }

    pub fn mint(&self, to: &Address, amount: i128) {
        StellarAssetClient::new(&self.env, &self.usdc.address()).mint(to, &amount);
    }

    pub fn balance(&self, holder: &Address) -> i128 {
        TokenClient::new(&self.env, &self.usdc.address()).balance(holder)
    }

    pub fn deauthorize(&self, holder: &Address) {
        self.authorize(holder, false);
    }

    pub fn reauthorize(&self, holder: &Address) {
        self.authorize(holder, true);
    }

    fn authorize(&self, holder: &Address, authorized: bool) {
        match ScAddress::from(holder) {
            ScAddress::Contract(_) => StellarAssetClient::new(&self.env, &self.usdc.address())
                .set_authorized(holder, &authorized),
            _ => set_authorized(&self.env, holder, &self.usdc, authorized),
        }
    }

    /// A G holding `amount` of XLM, in stroops.
    pub fn native_holder(&self, amount: i64) -> Address {
        let holder = missing_account(&self.env);
        write_account(&self.env, &holder, 0, amount);
        holder
    }

    pub fn accept_fees(&self) {
        trustline(&self.env, &self.fee_account, &self.usdc, true);
    }

    pub fn deployed_contract(&self) -> Address {
        self.env.register(Successor, ())
    }

    pub fn issued_token(&self) -> StellarAssetContract {
        self.env.register_stellar_asset_contract_v2(self.account())
    }

    /// Deploys the Stellar Asset Contract of the asset `code`, of 1 to 12
    /// letters, issued by `issuer`.
    pub fn asset_contract(&self, code: &str, issuer: &Address) -> Address {
        let issuer = AccountId::try_from(issuer).unwrap();
        let asset = if code.len() <= 4 {
            let mut asset_code = [0; 4];
            asset_code[..code.len()].copy_from_slice(code.as_bytes());
            Asset::CreditAlphanum4(AlphaNum4 {
                asset_code: AssetCode4(asset_code),
                issuer,
            })
        } else {
            let mut asset_code = [0; 12];
            asset_code[..code.len()].copy_from_slice(code.as_bytes());
            Asset::CreditAlphanum12(AlphaNum12 {
                asset_code: AssetCode12(asset_code),
                issuer,
            })
        };
        let xdr = asset.to_xdr(Limits::none()).unwrap();
        self.env
            .deployer()
            .with_stellar_asset(Bytes::from_slice(&self.env, &xdr))
            .deploy()
    }

    pub fn hash(&self) -> BytesN<32> {
        BytesN::random(&self.env)
    }

    /// An id `award` takes: its first byte is never the one settlements
    /// reserve.
    pub fn award_id(&self) -> BytesN<32> {
        let mut id = self.hash().to_array();
        if id[0] == SETTLEMENT_AWARD_ID_BYTE {
            id[0] = 0;
        }
        BytesN::from_array(&self.env, &id)
    }

    /// An id for a settlement `Award` action, under the reserved first byte.
    pub fn settlement_award_id(&self) -> BytesN<32> {
        let mut id = self.hash().to_array();
        id[0] = SETTLEMENT_AWARD_ID_BYTE;
        BytesN::from_array(&self.env, &id)
    }

    pub fn text(&self, text: &str) -> String {
        String::from_str(&self.env, text)
    }

    pub fn pool_record(&self, owner: &Address, pool_id: &BytesN<32>) -> Pool {
        Pool {
            owner: owner.clone(),
            pool_id: pool_id.clone(),
            token: self.usdc.address(),
            token_issuer: Some(self.usdc_issuer()),
            fee_bps: DEFAULT_FEE_BPS,
            fee_mode: FeeMode::OnTop,
            goal: None,
            goal_by: None,
            goal_extended: false,
            settle_by: SETTLE_BY,
            settle_by_original: SETTLE_BY,
            windows: windows(),
            locked: false,
            review_secs: 0,
            cosign: false,
            manager: None,
            manager_allowance: 0,
            manager_allocated: 0,
            owner_funded: 0,
            backer_funded: 0,
            allocated: 0,
            released: 0,
            withdrawn: 0,
            refundable: 0,
            residual_held: 0,
            settlement_requested: false,
            pending_settlement: None,
            status: PoolStatus::Open,
        }
    }

    pub fn terms(&self) -> PoolTerms {
        PoolTerms {
            token: self.usdc.address(),
            fee_bps: DEFAULT_FEE_BPS,
            fee_mode: FeeMode::OnTop,
            goal: None,
            goal_by: None,
            settle_by: SETTLE_BY,
            windows: windows(),
            locked: false,
            review_secs: 0,
            manager: None,
            manager_allowance: 0,
        }
    }

    pub fn goal_terms(&self, goal: i128) -> PoolTerms {
        PoolTerms {
            fee_mode: FeeMode::FromRelease,
            goal: Some(goal),
            goal_by: Some(GOAL_BY),
            ..self.terms()
        }
    }

    pub fn create(&self, owner: &Address, terms: &PoolTerms) -> BytesN<32> {
        let pid = self.client.create_pool(owner, &self.hash(), terms);
        self.books.borrow_mut().track_pool(&pid);
        pid
    }

    pub fn fund(&self, pid: &BytesN<32>, from: &Address, amount: i128) -> BytesN<32> {
        let contribution = self.hash();
        self.client.fund(pid, &contribution, from, &amount);
        self.track_contribution(pid, from, &contribution);
        contribution
    }

    pub fn track_contribution(&self, pid: &BytesN<32>, from: &Address, contribution: &BytesN<32>) {
        self.books
            .borrow_mut()
            .track_contribution(pid, from, contribution);
    }

    pub fn item(&self, recipient: &Address, amount: i128) -> AwardItem {
        self.item_to(&plain(recipient), amount)
    }

    pub fn item_to(&self, recipient: &MuxedAddress, amount: i128) -> AwardItem {
        AwardItem {
            award: self.award_id(),
            recipient: recipient.clone(),
            amount,
            pay_now: false,
            expires_at: None,
            due: Vec::new(&self.env),
        }
    }

    pub fn paid_item(&self, recipient: &Address, amount: i128) -> AwardItem {
        AwardItem {
            pay_now: true,
            ..self.item(recipient, amount)
        }
    }

    pub fn batch(&self, items: impl AsRef<[AwardItem]>) -> Vec<AwardItem> {
        Vec::from_slice(&self.env, items.as_ref())
    }

    pub fn award(&self, by: &Address, pid: &BytesN<32>, items: impl AsRef<[AwardItem]>) {
        self.client.award(by, pid, &self.batch(&items));
        for item in items.as_ref() {
            self.track_award(pid, &item.award);
        }
    }

    pub fn track_award(&self, pid: &BytesN<32>, award: &BytesN<32>) {
        self.books.borrow_mut().track_award(pid, award);
    }

    pub fn track_release(&self, pid: &BytesN<32>, award: &BytesN<32>, release: &BytesN<32>) {
        self.books.borrow_mut().track_release(pid, award, release);
    }

    pub fn pay_winner(&self, pid: &BytesN<32>, amount: i128) -> Address {
        let owner = self.client.get_pool(pid).unwrap().owner;
        let winner = self.holder(0);
        self.award(&owner, pid, [self.paid_item(&winner, amount)]);
        winner
    }

    pub fn actions(&self, actions: impl AsRef<[SettlementAction]>) -> Vec<SettlementAction> {
        Vec::from_slice(&self.env, actions.as_ref())
    }

    pub fn actions_hash(&self, actions: &Vec<SettlementAction>) -> BytesN<32> {
        let actions: Val = actions.into_val(&self.env);
        let xdr = ScVal::try_from_val(&self.env, &actions)
            .unwrap()
            .to_xdr(Limits::none())
            .unwrap();
        self.env
            .crypto()
            .sha256(&Bytes::from_slice(&self.env, &xdr))
            .to_bytes()
    }

    pub fn propose_settlement(
        &self,
        pid: &BytesN<32>,
        ground: &Ground,
        actions: &Vec<SettlementAction>,
    ) -> BytesN<32> {
        let settlement = self.hash();
        self.client.propose_settlement(
            &self.resolver,
            pid,
            &settlement,
            ground,
            &self.actions_hash(actions),
        );
        settlement
    }

    pub fn store_pool(&self, owner: &Address, pool_id: &BytesN<32>) {
        let pid = self.client.pool_key(owner, pool_id);
        self.auth.learn_owner(&pid, owner);
        let key = PoolKey::Pool(pid);
        let pool = self.pool_record(owner, pool_id);
        self.env.as_contract(&self.pool, || {
            self.env.storage().persistent().set(&key, &pool)
        });
    }

    pub fn propose_successor(&self) -> BytesN<32> {
        let wasm_hash = self.env.upload(Successor);
        self.client
            .propose_upgrade(&self.admin, &wasm_hash, &self.text(SUCCESSOR_VERSION));
        wasm_hash
    }

    /// Sets the Resolver and waits until the change is in force.
    pub fn change_resolver(&self, resolver: &Address) {
        self.client.set_resolver(&self.admin, resolver);
        self.advance(RESOLVER_CHANGE_DELAY);
    }

    /// Writes a guardian in force, as a change that has taken effect leaves
    /// one, for tests that need a guardian but not the wait for it.
    pub fn install_guardian(&self) -> Address {
        let guardian = self.account();
        self.env.as_contract(&self.pool, || {
            self.env
                .storage()
                .instance()
                .set(&PoolKey::Guardian, &guardian)
        });
        guardian
    }

    /// The authorizations the host recorded for the last call, which
    /// `Env::auths` gives when no check is installed.
    pub fn auths(&self) -> std::vec::Vec<(Address, AuthorizedInvocation)> {
        recorded(&self.env)
    }

    pub fn emitted(&self) -> ContractEvents {
        self.env.events().all().filter_by_contract(&self.pool)
    }

    /// The arguments of each call the last invocation made to the pool token's
    /// `function`. The host records a call before it runs, so a call the token
    /// refused and rolled back is listed too.
    pub fn token_calls(&self, function: &str) -> std::vec::Vec<std::vec::Vec<ScVal>> {
        self.calls_to(&self.usdc.address(), function)
    }

    /// The arguments of each call the last invocation made to `token`'s
    /// `function`, a refused one included.
    pub fn calls_to(&self, token: &Address, function: &str) -> std::vec::Vec<std::vec::Vec<ScVal>> {
        let ScAddress::Contract(token) = ScAddress::from(token) else {
            panic!("not a contract");
        };
        let events = self.env.host().get_events().unwrap().0;
        events
            .into_iter()
            .filter(|event| event.event.type_ == ContractEventType::Diagnostic)
            .filter_map(|event| {
                let ContractEventBody::V0(body) = event.event.body;
                let [ScVal::Symbol(kind), ScVal::Bytes(called), ScVal::Symbol(name)] =
                    body.topics.as_slice()
                else {
                    return None;
                };
                let call = kind.to_utf8_string_lossy() == "fn_call"
                    && called.as_slice() == token.0 .0.as_slice()
                    && name.to_utf8_string_lossy() == function;
                call.then(|| match body.data {
                    ScVal::Vec(Some(args)) => args.to_vec(),
                    arg => std::vec![arg],
                })
            })
            .collect()
    }

    /// The pool's questions to `token` and its transfers out of the pool in
    /// the last invocation, whether or not a transfer landed.
    pub fn asked_and_tried(&self, token: &Address) -> (usize, usize) {
        let pool = ScVal::Address(ScAddress::from(&self.pool));
        let tried = self
            .calls_to(token, "transfer")
            .iter()
            .filter(|args| args[0] == pool)
            .count();
        (self.calls_to(token, "authorized").len(), tried)
    }

    pub fn event(&self, event: impl Event) -> ContractEvent {
        event.to_xdr(&self.env, &self.pool)
    }

    pub fn signed_by_stranger<T>(
        &self,
        function: &str,
        args: impl IntoVal<Env, Vec<Val>>,
        call: impl FnOnce() -> T,
    ) -> T {
        self.env.mock_auths(&[MockAuth {
            address: &Address::generate(&self.env),
            invoke: &MockAuthInvoke {
                contract: &self.pool,
                fn_name: function,
                args: args.into_val(&self.env),
                sub_invokes: &[],
            },
        }]);
        let outcome = call();
        self.env.mock_all_auths();
        outcome
    }

    pub fn assert_signed_only_by(
        &self,
        signer: &Address,
        function: &str,
        args: impl IntoVal<Env, Vec<Val>>,
    ) {
        self.assert_authorized(signer, function, args, std::vec![]);
    }

    pub fn assert_signed_with_transfer(
        &self,
        signer: &Address,
        function: &str,
        args: impl IntoVal<Env, Vec<Val>>,
        amount: i128,
    ) {
        let transfer = AuthorizedInvocation {
            function: AuthorizedFunction::Contract((
                self.usdc.address(),
                Symbol::new(&self.env, "transfer"),
                (signer.clone(), self.pool.clone(), amount).into_val(&self.env),
            )),
            sub_invocations: std::vec![],
        };
        self.assert_authorized(signer, function, args, std::vec![transfer]);
    }

    fn assert_authorized(
        &self,
        signer: &Address,
        function: &str,
        args: impl IntoVal<Env, Vec<Val>>,
        sub_invocations: std::vec::Vec<AuthorizedInvocation>,
    ) {
        assert_eq!(
            self.auths(),
            std::vec![(
                signer.clone(),
                AuthorizedInvocation {
                    function: AuthorizedFunction::Contract((
                        self.pool.clone(),
                        Symbol::new(&self.env, function),
                        args.into_val(&self.env),
                    )),
                    sub_invocations,
                }
            )]
        );
    }
}

pub fn plain(address: &Address) -> MuxedAddress {
    MuxedAddress::from(address)
}

pub fn muxed(address: &Address) -> MuxedAddress {
    MuxedAddress::new(address.clone(), MUX_ID)
}

pub fn windows() -> PoolWindows {
    PoolWindows {
        settle_grace: 14 * DAY,
        settlement_notice: 7 * DAY,
        goal_extension_max: 30 * DAY,
        owner_settle_extension_max: 90 * DAY,
        long_stop: 365 * DAY,
    }
}

pub fn account(env: &Env) -> Address {
    let account = missing_account(env);
    open_account(env, &account, 0);
    account
}

pub fn open_account(env: &Env, account: &Address, flags: u32) {
    write_account(env, account, flags, 0);
}

fn write_account(env: &Env, account: &Address, flags: u32, balance: i64) {
    let account_id = AccountId::try_from(account).unwrap();
    add_entry(
        env,
        LedgerKey::Account(LedgerKeyAccount {
            account_id: account_id.clone(),
        }),
        LedgerEntryData::Account(AccountEntry {
            account_id,
            balance,
            seq_num: SequenceNumber(0),
            num_sub_entries: 0,
            inflation_dest: None,
            flags,
            home_domain: Default::default(),
            thresholds: Thresholds([1; 4]),
            signers: Default::default(),
            ext: AccountEntryExt::V0,
        }),
    );
}

pub fn missing_account(env: &Env) -> Address {
    Address::try_from_val(env, &ScAddress::Account(account_id(env))).unwrap()
}

pub fn missing_contract(env: &Env) -> Address {
    Address::generate(env)
}

pub fn trustline(env: &Env, holder: &Address, token: &StellarAssetContract, authorized: bool) {
    open_trustline(env, holder, trustline_asset(token), authorized);
}

pub fn open_trustline(env: &Env, holder: &Address, asset: TrustLineAsset, authorized: bool) {
    let account_id = AccountId::try_from(holder).unwrap();
    add_entry(
        env,
        LedgerKey::Trustline(LedgerKeyTrustLine {
            account_id: account_id.clone(),
            asset: asset.clone(),
        }),
        LedgerEntryData::Trustline(TrustLineEntry {
            account_id,
            asset,
            balance: 0,
            limit: i64::MAX,
            flags: trustline_flags(authorized),
            ext: TrustLineEntryExt::V0,
        }),
    );
}

pub fn set_authorized(env: &Env, holder: &Address, token: &StellarAssetContract, authorized: bool) {
    edit_trustline(env, holder, token, |line| {
        line.flags = trustline_flags(authorized)
    });
}

pub fn edit_trustline(
    env: &Env,
    holder: &Address,
    token: &StellarAssetContract,
    edit: impl FnOnce(&mut TrustLineEntry),
) {
    let key = Rc::new(LedgerKey::Trustline(LedgerKeyTrustLine {
        account_id: AccountId::try_from(holder).unwrap(),
        asset: trustline_asset(token),
    }));
    let (entry, live_until) = env.host().get_ledger_entry(&key).unwrap().unwrap();
    let mut entry = (*entry).clone();
    let LedgerEntryData::Trustline(line) = &mut entry.data else {
        panic!("not a trustline");
    };
    edit(line);
    env.host()
        .add_ledger_entry(&key, &Rc::new(entry), live_until)
        .unwrap();
}

fn trustline_asset(token: &StellarAssetContract) -> TrustLineAsset {
    match token.asset() {
        Asset::CreditAlphanum4(asset) => TrustLineAsset::CreditAlphanum4(asset),
        Asset::CreditAlphanum12(asset) => TrustLineAsset::CreditAlphanum12(asset),
        Asset::Native => TrustLineAsset::Native,
    }
}

fn trustline_flags(authorized: bool) -> u32 {
    if authorized {
        TrustLineFlags::AuthorizedFlag as u32
    } else {
        0
    }
}

fn account_id(env: &Env) -> AccountId {
    let key: BytesN<32> = BytesN::random(env);
    AccountId(PublicKey::PublicKeyTypeEd25519(Uint256(key.to_array())))
}

fn add_entry(env: &Env, key: LedgerKey, data: LedgerEntryData) {
    env.host()
        .add_ledger_entry(
            &Rc::new(key),
            &Rc::new(LedgerEntry {
                last_modified_ledger_seq: 0,
                data,
                ext: LedgerEntryExt::V0,
            }),
            None,
        )
        .unwrap();
}

pub fn contract_error<T: Debug, C: Debug>(
    outcome: Result<Result<T, C>, Result<PoolError, InvokeError>>,
) -> PoolError {
    match outcome {
        Err(Ok(error)) => error,
        other => panic!("expected a contract error, got {other:?}"),
    }
}
