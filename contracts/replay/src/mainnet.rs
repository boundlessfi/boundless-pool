// SPDX-License-Identifier: MIT
use std::rc::Rc;
use std::vec::Vec as StdVec;

use boundless_pool::limits::MIN_TIMELOCK;
use boundless_pool::testutils::auth::recorded;
use boundless_pool::testutils::fixtures::{account, open_account, open_trustline};
use boundless_pool::types::{PoolConfig, TokenRegistration};
use boundless_pool::PoolContractClient;
use soroban_ledger_snapshot::LedgerSnapshot;
use soroban_sdk::testutils::{
    AuthorizedFunction, AuthorizedInvocation, EnvTestConfig, Ledger as _,
};
use soroban_sdk::token::{StellarAssetClient, TokenClient};
use soroban_sdk::xdr::{
    AccountFlags, AccountId, AlphaNum4, Asset, AssetCode4, LedgerKey, LedgerKeyTrustLine, Limits,
    ScAddress, TrustLineAsset, WriteXdr,
};
use soroban_sdk::{
    vec, Address, Bytes, BytesN, Env, Executable, IntoVal, String, Symbol, TryFromVal, Val, Vec,
};

use crate::events_v1_8_0::{self, EventRecord, EventStatus, Winner};

pub const EVENTS: &str = "CCFVEGOQJEM47LRAJU2LHEK4KTL5VYN7AOGZ2HH2GNHAMXTILNMMJGQZ";
pub const PROFILE: &str = "CD3KH4OE7HDHHHUYFX3U4L7NLIILMXAY6HM5FEH2UH6UBOKX4HDNE3PC";
pub const USDC: &str = "CCW67TSZV3SSS2HXMBQ5JFGCKJNXKZM7UQUWUZPUTHXSTZLEO7SJMI75";
pub const USDC_ISSUER: &str = "GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN";
pub const NATIVE: &str = "CAS3J7GYLGXMF6TDJBBYYSE3HQ6BBSMLNUQ34T6TZMYMW2EVH34XOWMA";
const PROTOCOL: u32 = 30;
pub const EVENTS_UPGRADE_TIMELOCK_LEDGERS: u32 = 17_280;
pub const POOL_LABEL: &str = "3.4.0";
const LEDGER_SECS: u64 = 5;
const PAGE: u32 = 90;

/// One 1.8.0 event as 1.8.0 reads it: the record, every winner row and every
/// contributor with its amount and any refund it holds.
pub type EventView = (EventRecord, StdVec<Winner>, StdVec<(Address, i128, i128)>);

#[derive(Clone)]
pub struct Replay {
    pub env: Env,
    pub events: Address,
    pub events_code: BytesN<32>,
    pub admin: Address,
    pub fee_account: Address,
    pub fee_bps: u32,
    pub resolver: Address,
    pub fee_authority: Address,
    pub surplus: StdVec<(Address, i128)>,
}

fn fixture_path(name: &str) -> std::string::String {
    format!("{}/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn wasm(variable: &str, default: &str) -> StdVec<u8> {
    let path = std::env::var(variable)
        .unwrap_or_else(|_| format!("{}/../../target/{default}", env!("CARGO_MANIFEST_DIR")));
    std::fs::read(&path)
        .unwrap_or_else(|_| panic!("{path} is missing; run scripts/replay.sh, which builds it"))
}

/// The release Wasm, read from the build output so the replay installs the
/// exact artifact that would be proposed on chain.
pub fn release_wasm() -> StdVec<u8> {
    wasm("POOL_WASM", "wasm32v1-none/release/boundless_pool.wasm")
}

/// An earlier pool v1 release, `fixtures/pool-<version>.wasm` as
/// `fixtures/manifest.json` lists it, for the in-place upgrade of an instance
/// that runs it (TEST-PLAN R13 and R14).
pub fn released_wasm(version: &str) -> StdVec<u8> {
    std::fs::read(fixture_path(&format!("pool-{version}.wasm"))).unwrap()
}

/// The test V2 of TEST-PLAN U6, built with `--features upgrade-test`.
pub fn next_wasm() -> StdVec<u8> {
    wasm(
        "POOL_NEXT_WASM",
        "upgrade-test/wasm32v1-none/release/boundless_pool.wasm",
    )
}

fn usdc_asset(env: &Env) -> AlphaNum4 {
    let issuer = Address::from_str(env, USDC_ISSUER);
    AlphaNum4 {
        asset_code: AssetCode4(*b"USDC"),
        issuer: AccountId::try_from(&issuer).unwrap(),
    }
}

impl Replay {
    /// Loads the capture on the protocol 30 host, with 1.8.0's code under the
    /// captured instance and stand-ins for what the capture lacks.
    pub fn load() -> Replay {
        let mut snapshot = LedgerSnapshot::read_file(fixture_path("mainnet-state.json")).unwrap();
        // The SDK 30 host refuses an older ledger protocol, and nothing 1.8.0
        // stores depends on it.
        snapshot.protocol_version = PROTOCOL;
        let mut env = Env::from_ledger_snapshot(snapshot);
        env.set_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        env.mock_all_auths();

        let events_code = env.deployer().upload_contract_wasm(events_v1_8_0::WASM);
        let events = Address::from_str(&env, EVENTS);
        assert_eq!(
            events.executable(),
            Some(Executable::Wasm(events_code.clone())),
            "the captured instance must run the 1.8.0 fixture"
        );
        let v1 = events_v1_8_0::Client::new(&env, &events);
        assert_eq!(v1.version(), String::from_str(&env, "1.8.0"));

        let admin = v1.get_admin();
        let fee_account = v1.get_fee_account();
        open_account(&env, &admin, 0);
        open_account(&env, &fee_account, 0);
        let replay = Replay {
            fee_bps: v1.get_fee_bps(),
            fee_account,
            resolver: account(&env),
            fee_authority: account(&env),
            surplus: read_surplus(&env),
            env,
            events,
            events_code,
            admin,
        };
        replay.stand_in_tokens();
        replay
    }

    /// The capture holds only contract data of the events and profile
    /// contracts. Each token 1.8.0 registered is a stand-in deployed from its
    /// real asset, so its address must come out as the registered one, and the
    /// events contract's balance in it is minted from 1.8.0's books plus the
    /// listed surplus. A capture that carries the token keeps its own.
    fn stand_in_tokens(&self) {
        let env = &self.env;
        let usdc = Address::from_str(env, USDC);
        if usdc.executable().is_none() {
            let issuer = Address::from_str(env, USDC_ISSUER);
            open_account(env, &issuer, AccountFlags::RevocableFlag as u32);
            let asset = Asset::CreditAlphanum4(usdc_asset(env));
            let xdr = asset.to_xdr(Limits::none()).unwrap();
            let deployed = env
                .deployer()
                .with_stellar_asset(Bytes::from_slice(env, &xdr))
                .deploy();
            assert_eq!(deployed, usdc);
            let balance = self.books(&usdc) + self.listed_surplus(&usdc);
            if balance > 0 {
                StellarAssetClient::new(env, &usdc).mint(&self.events, &balance);
            }
        }
        let native = Address::from_str(env, NATIVE);
        if native.executable().is_none() {
            let deployed = env
                .deployer()
                .with_stellar_asset(Bytes::from_array(env, &[0; 4]))
                .deploy();
            assert_eq!(deployed, native);
            assert_eq!(
                self.books(&native) + self.listed_surplus(&native),
                0,
                "a native balance stand-in is not supported"
            );
        }
    }

    /// This replay over `env`, a copy of its ledger. Host objects belong to
    /// one Env, so every address is carried over by value.
    pub fn in_env(&self, env: Env) -> Replay {
        let address =
            |address: &Address| Address::try_from_val(&env, &ScAddress::from(address)).unwrap();
        Replay {
            events: address(&self.events),
            events_code: BytesN::from_array(&env, &self.events_code.to_array()),
            admin: address(&self.admin),
            fee_account: address(&self.fee_account),
            fee_bps: self.fee_bps,
            resolver: address(&self.resolver),
            fee_authority: address(&self.fee_authority),
            surplus: self
                .surplus
                .iter()
                .map(|(token, amount)| (address(token), *amount))
                .collect(),
            env,
        }
    }

    pub fn events_v1(&self) -> events_v1_8_0::Client<'static> {
        events_v1_8_0::Client::new(&self.env, &self.events)
    }

    pub fn pool(&self) -> PoolContractClient<'static> {
        PoolContractClient::new(&self.env, &self.events)
    }

    pub fn usdc(&self) -> Address {
        Address::from_str(&self.env, USDC)
    }

    pub fn native(&self) -> Address {
        Address::from_str(&self.env, NATIVE)
    }

    pub fn config(&self) -> PoolConfig {
        PoolConfig {
            admin: self.admin.clone(),
            fee_account: self.fee_account.clone(),
            default_fee_bps: self.fee_bps,
            fee_authority: self.fee_authority.clone(),
            resolver: self.resolver.clone(),
            timelock_secs: MIN_TIMELOCK,
            tokens: vec![
                &self.env,
                TokenRegistration {
                    token: self.usdc(),
                    issuer: Some(Address::from_str(&self.env, USDC_ISSUER)),
                },
                TokenRegistration {
                    token: self.native(),
                    issuer: None,
                },
            ],
        }
    }

    pub fn listed_surplus(&self, token: &Address) -> i128 {
        self.surplus
            .iter()
            .find(|(listed, _)| listed == token)
            .map_or(0, |(_, amount)| *amount)
    }

    pub fn balance(&self, token: &Address) -> i128 {
        TokenClient::new(&self.env, token).balance(&self.events)
    }

    pub fn assert_balances_are_the_listed_surplus(&self) {
        for (token, surplus) in &self.surplus {
            assert_eq!(self.balance(token), *surplus, "balance of {token:?}");
        }
    }

    /// What 1.8.0 owes in `token`: the escrow of its events and the refunds it
    /// holds for their contributors.
    pub fn books(&self, token: &Address) -> i128 {
        self.views()
            .iter()
            .filter(|(event, _, _)| event.token == *token)
            .map(|(event, _, contributors)| {
                event.remaining_escrow + contributors.iter().map(|(_, _, held)| *held).sum::<i128>()
            })
            .sum()
    }

    pub fn legacy<V: TryFromVal<Env, Val>>(&self, name: &str, args: &[Val]) -> Option<V> {
        let env = &self.env;
        let mut key: Vec<Val> = vec![env, Symbol::new(env, name).into_val(env)];
        for arg in args {
            key.push_back(*arg);
        }
        env.as_contract(&self.events, || {
            if args.is_empty() {
                env.storage().instance().get(&key)
            } else {
                env.storage().persistent().get(&key)
            }
        })
    }

    pub fn event_ids(&self) -> std::ops::Range<u64> {
        let first = self.events_v1().id_base() + 1;
        let next = self.legacy::<u64>("NextEventId", &[]).unwrap_or(first);
        first..next
    }

    pub fn views(&self) -> StdVec<EventView> {
        let v1 = self.events_v1();
        self.event_ids()
            .map(|id| {
                let event = v1.get_event(&id);
                let winners = pages(v1.get_winner_count(&id), |start| {
                    v1.get_winners_page(&id, &start, &PAGE)
                });
                let contributors = pages(v1.get_contributor_count(&id), |start| {
                    v1.get_contributors_page(&id, &start, &PAGE)
                })
                .into_iter()
                .map(|contributor| {
                    let amount = v1.get_contributor_amount(&id, &contributor);
                    let held = v1.get_unclaimed_refund(&id, &contributor);
                    (contributor, amount, held)
                })
                .collect();
                (event, winners, contributors)
            })
            .collect()
    }

    pub fn is_terminal(status: &EventStatus) -> bool {
        matches!(status, EventStatus::Completed | EventStatus::Cancelled)
    }

    /// Opens a payee's account and its trustline, as mainnet holds them, so a
    /// payout the drain makes to it can land.
    pub fn open_payee(&self, payee: &Address, token: &Address) {
        let Ok(account_id) = AccountId::try_from(payee) else {
            return;
        };
        if !payee.exists() {
            open_account(&self.env, payee, 0);
        }
        if *token != self.usdc() {
            return;
        }
        let asset = TrustLineAsset::CreditAlphanum4(usdc_asset(&self.env));
        let key = Rc::new(LedgerKey::Trustline(LedgerKeyTrustLine {
            account_id,
            asset: asset.clone(),
        }));
        if self.env.host().get_ledger_entry(&key).unwrap().is_none() {
            open_trustline(&self.env, payee, asset, true);
        }
    }

    /// Runs `call` and requires that it was authorized by `signer` alone, for
    /// exactly this invocation.
    pub fn signed<T>(
        &self,
        signer: &Address,
        contract: &Address,
        function: &str,
        args: impl IntoVal<Env, Vec<Val>>,
        call: impl FnOnce() -> T,
    ) -> T {
        let args = args.into_val(&self.env);
        let outcome = call();
        assert_eq!(
            recorded(&self.env),
            std::vec![(
                signer.clone(),
                AuthorizedInvocation {
                    function: AuthorizedFunction::Contract((
                        contract.clone(),
                        Symbol::new(&self.env, function),
                        args,
                    )),
                    sub_invocations: std::vec![],
                }
            )],
            "{function} must be signed by {signer:?} alone"
        );
        outcome
    }

    pub fn now(&self) -> u64 {
        self.env.ledger().timestamp()
    }

    pub fn ledger(&self) -> u32 {
        self.env.ledger().sequence()
    }

    /// Moves to `sequence`, with time passing at mainnet's ledger pace.
    pub fn go_to_ledger(&self, sequence: u32) {
        self.env.ledger().with_mut(|ledger| {
            ledger.timestamp += u64::from(sequence - ledger.sequence_number) * LEDGER_SECS;
            ledger.sequence_number = sequence;
        });
    }

    /// Moves to `timestamp`, with ledgers closing at mainnet's pace.
    pub fn go_to_time(&self, timestamp: u64) {
        self.env.ledger().with_mut(|ledger| {
            let ledgers = (timestamp - ledger.timestamp).div_ceil(LEDGER_SECS);
            ledger.sequence_number += u32::try_from(ledgers).unwrap();
            ledger.timestamp = timestamp;
        });
    }

    /// Opens a holder of USDC with `amount` minted to it.
    pub fn usdc_holder(&self, amount: i128) -> Address {
        let holder = account(&self.env);
        self.open_payee(&holder, &self.usdc());
        StellarAssetClient::new(&self.env, &self.usdc()).mint(&holder, &amount);
        holder
    }
}

fn pages<T: IntoVal<Env, Val> + TryFromVal<Env, Val>>(
    count: u32,
    page: impl Fn(u32) -> Vec<T>,
) -> StdVec<T> {
    (0..count)
        .step_by(PAGE as usize)
        .flat_map(|start| page(start).into_iter())
        .collect()
}

fn read_surplus(env: &Env) -> StdVec<(Address, i128)> {
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/manifest.json")).unwrap();
    manifest["surplus"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(token, amount)| {
            (
                Address::from_str(env, token),
                amount.as_str().unwrap().parse().unwrap(),
            )
        })
        .collect()
}
