// SPDX-License-Identifier: MIT
//! The authorization of every call a fixture makes to the pool, checked
//! against the authorizer spec section 8 names for it (TEST-PLAN section 2).
//!
//! Fixtures run in the host's recording mode, as simulation does: every
//! `require_auth` passes and the host records it. After each call the pool
//! accepts, the authorizations the host recorded must be exactly the one the
//! spec names: none for a call anyone may make, otherwise one authorizer, the
//! pool function with all its arguments, and under `fund` the token transfer
//! of the amount and its fee. A fixture whose calls recorded anything else
//! fails its test when it is dropped.

use core::cell::RefCell;
use std::collections::BTreeMap;
use std::format;
use std::rc::Rc;
use std::string::String;
use std::vec;
use std::vec::Vec;

use soroban_sdk::testutils::AuthorizedInvocation;
use soroban_sdk::xdr::{
    ContractEvent, ContractEventBody, ContractEventType, ContractId, Hash, Int128Parts,
    InvokeContractArgs, ScAddress, ScMap, ScSymbol, ScVal, SorobanAuthorizedFunction,
    SorobanAuthorizedInvocation,
};
use soroban_sdk::{Address, BytesN, Env, TryFromVal};

type Recorded = (ScAddress, SorobanAuthorizedInvocation);

/// Who must authorize a pool call.
enum Signer {
    /// Nobody: the call is open to anyone, or a read.
    Nobody,
    /// The address passed as the argument at this index.
    Arg(usize),
    /// The admin field of the `PoolConfig` passed as the first argument.
    ConfigAdmin,
    /// The owner of the pool whose `pid` is the first argument.
    Owner,
    /// The owner, unless the call took the path open to anyone, which the
    /// call's own event tells.
    OwnerUnless(&'static str, &'static str, ScVal),
    /// The recipient of the award `(pid, award)`, the first two arguments.
    Recipient,
    /// Not a pool entrypoint: the events contract stand-in's `install`, or
    /// the constructor, which the host runs at deploy.
    Unchecked,
}

fn signer(function: &str) -> Option<Signer> {
    use Signer::*;
    Some(match function {
        "__constructor" | "install" => Unchecked,
        // Configuration, upgrades and the guardian take their role first.
        "propose_admin"
        | "set_default_fee"
        | "set_fee_account"
        | "set_fee_authority"
        | "grant_fee"
        | "set_resolver"
        | "propose_guardian"
        | "cancel_guardian"
        | "guardian_cancel_upgrade"
        | "guardian_lift_stop"
        | "guardian_cancel_admin"
        | "guardian_cancel_resolver"
        | "add_token"
        | "remove_token"
        | "pause_entries"
        | "unpause"
        | "stop"
        | "lift_stop"
        | "set_timelock"
        | "propose_upgrade"
        | "cancel_upgrade"
        | "apply_upgrade"
        | "renounce_upgrades"
        | "mark_upgraded" => Arg(0),
        "accept_admin" => Arg(0),
        "init_from_events_v1" => ConfigAdmin,
        // The owner, the manager or the Resolver, passed first.
        "create_pool"
        | "extend_settle_by"
        | "extend_goal_by"
        | "award"
        | "raise"
        | "release"
        | "approve_release"
        | "schedule"
        | "decline_settlement_request"
        | "propose_settlement"
        | "execute_settlement"
        | "withdraw_settlement" => Arg(0),
        "fund" => Arg(2),
        "withdraw_contribution" => Arg(1),
        "reduce" | "withdraw" | "set_manager" | "dispute" | "approve_request"
        | "request_settlement" => Owner,
        "cancel" => OwnerUnless("cancelled", "reason", owner_reason()),
        "cancel_scheduled" => OwnerUnless("schedule_cancelled", "voided", ScVal::Bool(false)),
        "request_payment" => Recipient,
        "execute" | "expire" | "claim" | "refund" | "claim_residual" | "sweep_fees"
        | "expire_settlement" => Nobody,
        "version" | "config" | "admin_pending" | "resolver_pending" | "guardian"
        | "guardian_pending" | "pool_key" | "token_info" | "stop_state" | "upgrade_proposal"
        | "timelock" | "timelock_pending" | "get_pool" | "get_award" | "get_contribution"
        | "get_release" | "get_settlement" | "fee_owed" | "upgraded_at" => Nobody,
        _ => return None,
    })
}

fn owner_reason() -> ScVal {
    ScVal::Vec(Some(vec![symbol("Owner")].try_into().unwrap()))
}

fn symbol(name: &str) -> ScVal {
    ScVal::Symbol(ScSymbol(name.try_into().unwrap()))
}

fn name(value: &ScVal) -> Option<String> {
    match value {
        ScVal::Symbol(symbol) => Some(symbol.to_utf8_string_lossy()),
        _ => None,
    }
}

fn bytes32(value: &ScVal) -> Option<[u8; 32]> {
    match value {
        ScVal::Bytes(bytes) => bytes.as_slice().try_into().ok(),
        _ => None,
    }
}

fn address(value: &ScVal) -> Option<ScAddress> {
    match value {
        ScVal::Address(address) => Some(address.clone()),
        _ => None,
    }
}

fn field<'a>(map: &'a ScVal, key: &str) -> Option<&'a ScVal> {
    let ScVal::Map(Some(ScMap(entries))) = map else {
        return None;
    };
    entries
        .iter()
        .find(|entry| name(&entry.key).as_deref() == Some(key))
        .map(|entry| &entry.val)
}

fn int(value: &ScVal) -> Option<i128> {
    match value {
        ScVal::I128(parts) => Some((i128::from(parts.hi) << 64) | i128::from(parts.lo)),
        _ => None,
    }
}

fn i128_val(value: i128) -> ScVal {
    ScVal::I128(Int128Parts {
        hi: (value >> 64) as i64,
        lo: value as u64,
    })
}

// The call's arguments as the host's `fn_call` diagnostic event carries them:
// a vector for two or more, the value itself for one, `Void` for none. No pool
// entrypoint takes a single vector.
fn arguments(data: &ScVal) -> Vec<ScVal> {
    match data {
        ScVal::Vec(Some(values)) => values.to_vec(),
        ScVal::Void => Vec::new(),
        value => vec![value.clone()],
    }
}

fn topics(event: &ContractEvent) -> &[ScVal] {
    let ContractEventBody::V0(body) = &event.body;
    body.topics.as_slice()
}

fn data(event: &ContractEvent) -> &ScVal {
    let ContractEventBody::V0(body) = &event.body;
    &body.data
}

/// A top-level call: the contract, the function and its arguments.
#[derive(Clone)]
struct Call {
    contract: [u8; 32],
    function: String,
    args: Vec<ScVal>,
}

impl Call {
    fn from_event(event: &ContractEvent) -> Option<Call> {
        let topics = topics(event);
        if event.type_ != ContractEventType::Diagnostic
            || topics.len() != 3
            || name(&topics[0]).as_deref() != Some("fn_call")
        {
            return None;
        }
        Some(Call {
            contract: bytes32(&topics[1])?,
            function: name(&topics[2])?,
            args: arguments(data(event)),
        })
    }
}

#[derive(Default)]
struct Log {
    pool: Option<[u8; 32]>,
    token_of: BTreeMap<[u8; 32], ScAddress>,
    owner_of: BTreeMap<[u8; 32], ScAddress>,
    recipient_of: BTreeMap<([u8; 32], [u8; 32]), ScAddress>,
    started: Option<Call>,
    failures: Vec<String>,
}

impl Log {
    fn pool_address(&self) -> ScAddress {
        ScAddress::Contract(ContractId(Hash(self.pool.unwrap())))
    }

    // A top-level invocation starts: a contract call opens with its own
    // `fn_call`, the only event recorded so far; a test frame records none.
    fn start(&mut self, events: &[ContractEvent]) {
        self.started = match events {
            [only] => Call::from_event(only),
            _ => None,
        };
    }

    fn finish(&mut self, events: &[(ContractEvent, bool)], recorded: Vec<Recorded>) {
        let Some(call) = self.started.take() else {
            return;
        };
        if Some(call.contract) != self.pool {
            return;
        }
        // A refused call rolls back the events it emitted, and every pool
        // call that changes state emits at least one.
        let emitted: Vec<&ContractEvent> = events
            .iter()
            .filter(|(event, failed)| {
                !failed
                    && event.type_ == ContractEventType::Contract
                    && event.contract_id.as_ref().map(|id| id.0 .0) == self.pool
            })
            .map(|(event, _)| event)
            .collect();
        self.learn(&emitted);
        match self.expected(&call, &emitted) {
            Ok(None) => {}
            Ok(Some(expected)) => {
                if recorded != expected {
                    self.failures.push(format!(
                        "{} recorded {recorded:?}, the spec names {expected:?}; arguments {:?}",
                        call.function, call.args
                    ));
                }
            }
            Err(error) => self.failures.push(format!("{}: {error}", call.function)),
        }
    }

    // What the pool's events tell about pools and awards, for the calls that
    // the owner or a recipient signs.
    fn learn(&mut self, emitted: &[&ContractEvent]) {
        for event in emitted {
            let topics = topics(event);
            let (Some(kind), Some(pid)) = (name(&topics[0]), topics.get(1).and_then(bytes32))
            else {
                continue;
            };
            match kind.as_str() {
                "pool_created" => {
                    let data = data(event);
                    if let Some(owner) = field(data, "owner").and_then(address) {
                        self.owner_of.insert(pid, owner);
                    }
                    if let Some(token) = field(data, "terms")
                        .and_then(|terms| field(terms, "token"))
                        .and_then(address)
                    {
                        self.token_of.insert(pid, token);
                    }
                }
                "awarded" => {
                    let ScVal::Vec(Some(values)) = data(event) else {
                        continue;
                    };
                    if let (Some(award), Some(to)) = (
                        values.first().and_then(bytes32),
                        values.get(1).and_then(address),
                    ) {
                        self.recipient_of.insert((pid, award), to);
                    }
                }
                _ => {}
            }
        }
    }

    fn arg(call: &Call, index: usize) -> Result<&ScVal, String> {
        call.args
            .get(index)
            .ok_or_else(|| format!("no argument {index}"))
    }

    fn pid(call: &Call) -> Result<[u8; 32], String> {
        bytes32(Self::arg(call, 0)?).ok_or_else(|| "the first argument is no pid".into())
    }

    fn owner(&self, call: &Call) -> Result<ScAddress, String> {
        self.owner_of
            .get(&Self::pid(call)?)
            .cloned()
            .ok_or_else(|| "a pool whose owner no `pool_created` named".into())
    }

    // The authorizations the spec names for an accepted call, or None for a
    // call this check leaves alone.
    fn expected(
        &self,
        call: &Call,
        emitted: &[&ContractEvent],
    ) -> Result<Option<Vec<Recorded>>, String> {
        let rule = signer(&call.function).ok_or("no authorizer rule for this entrypoint")?;
        // A call anyone may make never records an authorization; a signed
        // one is checked once the pool accepted it.
        match rule {
            Signer::Nobody => return Ok(Some(Vec::new())),
            Signer::Unchecked => return Ok(None),
            _ if emitted.is_empty() => return Ok(None),
            _ => {}
        }
        let signer = match rule {
            Signer::Nobody | Signer::Unchecked => unreachable!(),
            Signer::Arg(index) => {
                address(Self::arg(call, index)?).ok_or("the signer argument is no address")?
            }
            Signer::ConfigAdmin => field(Self::arg(call, 0)?, "admin")
                .and_then(address)
                .ok_or("a config with no admin")?,
            Signer::Owner => self.owner(call)?,
            Signer::OwnerUnless(event, key, owner_value) => {
                let value = emitted
                    .iter()
                    .find(|emitted| name(&topics(emitted)[0]).as_deref() == Some(event))
                    .and_then(|emitted| field(data(emitted), key))
                    .ok_or_else(|| format!("no `{event}` event"))?;
                if *value != owner_value {
                    return Ok(Some(Vec::new()));
                }
                self.owner(call)?
            }
            Signer::Recipient => {
                let award = bytes32(Self::arg(call, 1)?).ok_or("the second argument is no id")?;
                self.recipient_of
                    .get(&(Self::pid(call)?, award))
                    .cloned()
                    .ok_or("an award whose recipient no `awarded` named")?
            }
        };
        let mut sub_invocations = Vec::new();
        if call.function == "fund" {
            // The funder signs the transfer of the amount and the fee on top,
            // nested under its call.
            let funded = emitted
                .iter()
                .find(|emitted| name(&topics(emitted)[0]).as_deref() == Some("funded"))
                .ok_or("no `funded` event")?;
            let fee = field(data(funded), "fee")
                .and_then(int)
                .ok_or("no fee in `funded`")?;
            let amount = int(Self::arg(call, 3)?).ok_or("no amount")?;
            let token = self
                .token_of
                .get(&Self::pid(call)?)
                .cloned()
                .ok_or("a pool whose token no `pool_created` named")?;
            sub_invocations.push(SorobanAuthorizedInvocation {
                function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
                    contract_address: token,
                    function_name: ScSymbol("transfer".try_into().unwrap()),
                    args: vec![
                        ScVal::Address(signer.clone()),
                        ScVal::Address(self.pool_address()),
                        i128_val(amount + fee),
                    ]
                    .try_into()
                    .unwrap(),
                }),
                sub_invocations: Vec::new().try_into().unwrap(),
            });
        }
        Ok(Some(vec![(
            signer,
            SorobanAuthorizedInvocation {
                function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
                    contract_address: self.pool_address(),
                    function_name: ScSymbol(call.function.as_str().try_into().unwrap()),
                    args: call.args.clone().try_into().unwrap(),
                }),
                sub_invocations: sub_invocations.try_into().unwrap(),
            },
        )]))
    }
}

/// The authorizations the host recorded for the last top-level call, as
/// `Env::auths` gives them. `Env::auths` reads them through the hook that
/// `AuthCheck` takes the place of, so tests read them here.
pub fn recorded(env: &Env) -> Vec<(Address, AuthorizedInvocation)> {
    env.host()
        .get_authenticated_authorizations()
        .unwrap()
        .iter()
        .map(|(address, invocation)| {
            (
                Address::try_from_val(env, &ScVal::Address(address.clone())).unwrap(),
                AuthorizedInvocation::from_xdr(env, invocation),
            )
        })
        .collect()
}

/// Checks the authorization of every call to `pool` in `env`.
pub struct AuthCheck {
    log: Rc<RefCell<Log>>,
}

impl AuthCheck {
    pub fn install(env: &Env, pool: &Address) -> AuthCheck {
        let ScAddress::Contract(ContractId(Hash(id))) = ScAddress::from(pool) else {
            panic!("the pool is a contract");
        };
        let log = Rc::new(RefCell::new(Log {
            pool: Some(id),
            ..Log::default()
        }));
        let in_hook = log.clone();
        env.host()
            .set_invocation_hook(Some(Rc::new(move |host, event| {
                let events = host.get_events().unwrap().0;
                // The hook's event type isn't exported; its Debug name is.
                if format!("{event:?}") == "Start" {
                    let events: Vec<ContractEvent> =
                        events.into_iter().map(|event| event.event).collect();
                    in_hook.borrow_mut().start(&events);
                } else {
                    let events: Vec<(ContractEvent, bool)> = events
                        .into_iter()
                        .map(|event| (event.event, event.failed_call))
                        .collect();
                    let recorded = host.get_authenticated_authorizations().unwrap();
                    in_hook.borrow_mut().finish(&events, recorded);
                }
            })))
            .unwrap();
        AuthCheck { log }
    }

    /// Records the owner of a pool written straight to storage.
    pub fn learn_owner(&self, pid: &BytesN<32>, owner: &Address) {
        self.log
            .borrow_mut()
            .owner_of
            .insert(pid.to_array(), ScAddress::from(owner));
    }

    /// Fails with every call whose recorded authorization differs from the
    /// spec's.
    pub fn assert_clean(&self) {
        let failures = core::mem::take(&mut self.log.borrow_mut().failures);
        assert!(
            failures.is_empty(),
            "authorizations differ from the spec:\n{}",
            failures.join("\n")
        );
    }
}

impl Drop for AuthCheck {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.assert_clean();
        }
    }
}
