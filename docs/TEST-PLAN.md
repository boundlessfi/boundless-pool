# boundless-pool v1 test plan

Version 3.3.0, against `SPEC.md` in this folder. Section and invariant numbers refer to the spec.

## 1. Layers

| Layer | What runs | Where |
|---|---|---|
| Unit | Each entrypoint's checks, effects, events and errors, with SDK 30 testutils | `contracts/pool/src/tests/` |
| Scenarios | The suite in section 3, on the release Wasm, on an instance first deployed from the 1.8.0 Wasm fixture and upgraded (section 5). Each scenario runs today as a unit test on the native contract, named in its Test column; on the upgraded mainnet address the property test stands in for them (R7) | `contracts/pool/tests/` |
| Properties | Random call sequences, with every invariant checked after every call (section 6) | `contracts/pool/src/testutils/props.rs`, with `proptest`, run on the native contract and on the upgraded mainnet address (R7) |
| Addresses | The matrix in section 4, through every payout path | unit and scenario |
| Upgrade replay | The cases in section 5, on a protocol 30 host | `contracts/replay`, run by `scripts/replay.sh` |
| Limits | Event bytes per batch on the SDK 30 host with mainnet limits; footprint and instructions per batch at mainnet settings | `contracts/pool/src/tests/events.rs`; a measurement test on testnet |
| Static | Scout and OpenZeppelin's detectors; the disjointness, call and upgrade checks in section 7 | By hand before each release |

The scenario suite is the sign-off artifact for each release, with the spec. `contracts/pool/scenarios` holds scenarios as data, with the events and balances they must reach; `tests::scenarios` runs each on the contract, and a client's own test suite can run the same files. B2 is the first.

## 2. Fixtures

- Tokens: a SAC for an issued asset with `auth_revocable` set and clawback off (like mainnet USDC), with a known issuer; the native SAC; a second issued asset that is not registered.
- Payees: a G with an authorized trustline; a G with none; a G deauthorized; a G in maintain-liabilities; a G with a low limit; an M over each of those; a custom-account test contract (a C whose `__check_auth` accepts one ed25519 key); a W over it; a never-created G; a C id that doesn't exist (a foreign network's contract); the issuer as G and as M; the token SAC; the contract itself.
- Roles: admin, Resolver, fee authority, fee account, owner as G and as a custom-account C, manager, two partners, three backers.
- Clock: helpers that advance seconds and ledgers separately, including two ledgers with the same timestamp (CAP-88), and that set `now` to exactly a boundary, one second before and one second after.
- Auth: every scenario runs with recorded auths, not `mock_all_auths`, and asserts the exact authorization tree of each call: at most one authorizer, with the full arguments (invariant 18).
- Balances: every scenario asserts the token balance of the contract, every recipient, every funder, the owner and the fee account after each step, and the pool's fields, against a model.

## 3. Scenarios by program

Each row is one scenario. "Expect" lists what the test asserts beyond the model's balances.

### Bounty

| ID | Steps | Expect | Test |
|---|---|---|---|
| B1 | Owner creates a locked OnTop pool at the default fee, funds 1,000; awards 3 winners `pay_now` | One `awarded` per winner with `paid = amount`; fee taken at fund, not at award; `allocated == released == 1,000` | `awards::pay_now_items_are_paid_at_award`, `funding::the_owner_funds_its_pool_and_pays_the_fee_on_top` |
| B2 | As B1, one winner is a G with no trustline | That winner's award is held with no transfer tried, `payment_deferred` emitted; winner adds a trustline; a stranger calls `claim`; `claimed` with `to` and the id | `scenarios::b2_a_held_payee_is_paid_when_a_stranger_claims` (shared), `payouts::a_payee_without_a_trustline_is_held_until_claimed`, `payouts::a_g_without_a_trustline_is_held_without_a_transfer`, `payouts::a_muxed_payee_deauthorized_after_award_is_held_and_claimed_with_its_id` |
| B3 | Owner tries `withdraw` and `cancel` on the funded locked pool | `withdraw` fails `WrongState`; `cancel` fails `Unauthorized` | `withdrawals::withdraw_needs_an_unlocked_pool`, `cancel::a_locked_pool_is_not_the_owners_to_cancel` |
| B4 | Award with `expires_at`, not paid; time passes it; anyone calls `expire` | Releasable rest returns to unallocated; `released` and `held` untouched | `awards::anyone_expires_an_award_from_its_expires_at` |
| B5 | A copy of the owner's `create_pool` arguments sent by a stranger as owner | The stranger's pool has a different `pid`; the owner's create still succeeds | `pools::a_copied_create_by_a_stranger_makes_its_own_pool` |
| B6 | Fee grant: fee authority grants 100 bps for (owner, id); owner creates with 100 | Pool fee 100; grant removed; a second create with the same grant fails `FeeNotAllowed` | `pools::a_grant_is_consumed_by_its_pool`, `fees::a_discounted_pool_charges_its_granted_rate` |
| B7 | `create_pool` with `fee_bps` 0 and one under the default with no grant; above `MAX_FEE_BPS`; with a grant of a different value; after the grant expired | `FeeNotAllowed` each time | `pools::fees_below_the_default_without_a_grant_or_above_the_cap_are_refused` |
| B7a | `create_pool` one above the default, at twice it and at `MAX_FEE_BPS`, with no grant; a FromRelease pool at twice the default paying 1,000; a grant left above a lowered default | Each pool keeps the fee it asked for; the payout pays the fee account 50 and the winner 950; the pool takes the grant's fee as one above the default and leaves the grant unused | `pools::an_owner_may_take_a_fee_above_the_default_up_to_the_cap`, `fees::a_pool_above_the_default_takes_its_own_rate_from_each_payout`, `pools::a_grant_above_a_lowered_default_is_a_fee_the_owner_takes_without_it` |
| B8 | Rounding: fund amounts that make the fee fractional | Fee is floored; the funder pays `amount + floor(fee)` exactly | `fees::on_top_fees_round_down_and_the_funder_pays_exactly_amount_plus_fee` |
| B9 | `create_pool` with each window one second outside its bounds; then a valid pool, followed by an upgrade whose defaults differ | `InvalidArgument` each time; the live pool keeps its windows (Q5) | `pools::each_window_lies_within_its_bounds`; the upgrade half, under the test V2 of U6 whose `settle_grace` minimum is 21 days, `replay::next::a_live_pool_keeps_its_windows_when_the_next_version_tightens_their_bounds` |
| B10 | `create_pool` with `settle_by` at now plus 1,095 days, one second later and at the largest `u64`; a pool at that limit with the longest long stop window, whose `settle_by` the Resolver extends to its cap | Accepted; `InvalidArgument` twice; that pool's long stop is exactly 2,190 days after its creation, with no sum saturated | `pools::settle_by_is_at_most_three_years_ahead`, `pools::the_latest_long_stop_of_a_new_pool_computes_without_saturating` |

### Testing quests with the manager

| ID | Steps | Expect | Test |
|---|---|---|---|
| Q1 | Owner creates a locked pool with a manager and allowance 600, funds 1,000; the manager awards 18 `pay_now` items of 25 | All paid; `manager_allocated` 450; 18 `awarded` events; event bytes within the limit (S2) | `awards::the_manager_awards_up_to_its_allowance`, `events::a_full_batch_fits_the_event_limit_for_every_recipient_and_asset_code` |
| Q2 | The manager awards 7 more of 25 | Fails `AllowanceExceeded`; nothing written; 6 of them then fill the allowance | `awards::the_manager_awards_up_to_its_allowance` |
| Q3 | Owner awards one award itself, not paid; the manager tries `release`, `raise` and `schedule` on it | Each fails `Unauthorized` | `awards::a_manager_acts_only_on_awards_it_made` |
| Q4 | Owner calls `set_manager(None, 500)`; the old manager awards | Fails `Unauthorized` | `managers::the_owner_removes_the_manager` |
| Q5 | `set_manager` with an allowance below `manager_allocated` | Fails `InvalidArgument` | `managers::set_manager_refusals` |
| Q6 | A batch of 18 where one recipient's trustline was deauthorized after selection | That item held with no transfer tried; the other 17 paid; one `payment_deferred` | `payouts::one_deauthorized_payee_in_a_full_batch_is_held` |
| Q7 | A batch where one recipient sits behind a frozen ledger entry (CAP-77, simulated by a failing footprint) | The whole transaction fails; the test documents that callers must leave frozen recipients out | not covered: the SDK 30 test host can't freeze an entry; left to the testnet runner (S13) |
| Q8 | A batch of 19; an empty batch; a batch with a duplicate award id | `BatchSize`, `BatchSize`, `AlreadyExists`; nothing written | `awards::an_award_batch_holds_one_to_max_batch_items`, `awards::award_refusals` |
| Q9 | Manager address passed as `by` that is not the stored manager | `Unauthorized` | `awards::only_the_owner_and_the_manager_award` |

### Hackathon with partners

| ID | Steps | Expect | Test |
|---|---|---|---|
| H1 | Owner creates a locked OnTop pool, funds 2,000; partners A and B fund 500 each during judging, after every program date | Funding accepted (no program dates on chain); `backer_funded` 1,000; each partner paid the fee on top | `funding::backers_are_credited_apart_from_the_owner`, `funding::the_owner_funds_its_pool_and_pays_the_fee_on_top` |
| H2 | Owner awards all 3,000 at announcement, `pay_now` | All paid; nothing left | `awards::pay_now_items_are_paid_at_award` |
| H3 | No valid submissions: owner calls `request_settlement`; the Resolver proposes `Cancel` on `OwnerRequest`; 7 days; executes | `refundable` 1,000 (partners first), residual 2,000 to the owner; refunds pay A and B 500 each, fee not refunded | `settlements::the_owner_asks_and_the_resolver_cancels_a_locked_pool` |
| H4 | As H3 but the owner awarded 2,500 before the request | `refundable` = min(500, 1,000) = 500; A and B get 250 each; residual 0 | `settlements::a_settlement_cancel_covers_backers_before_the_owner`, `cancel::refunds_are_pro_rata_once_awards_were_paid` |
| H5 | Owner's residual transfer fails (owner G removed its trustline) | `residual_held` set; backers' refunds unaffected; `claim_residual` pays after the trustline returns | `cancel::a_residual_the_owner_cannot_receive_is_held_until_claimed` |
| H6 | A partner funds with a contribution id already used by that partner; another partner uses the same id | `AlreadyExists`; accepted (ids are scoped by funder) | `funding::contribution_ids_are_scoped_by_funder` |

### Grant with payment requests and disputes

| ID | Steps | Expect | Test |
|---|---|---|---|
| G1 | Owner creates an unlocked OnTop pool with `review_secs` 14 days, funds 10,000; awards 3 builders 3,000 each, not paid | `allocated` 9,000 | `awards::the_owner_awards_a_batch_for_later_payment` |
| G2 | Owner releases 1,000 to builder 1 with `expected_released` 0; repeats the same call | First pays; second fails `StaleState` | `releases::the_owner_releases_part_of_an_award`, `releases::release_refusals` |
| G3 | Builder 2 calls `request_payment` for 1,500; 14 days pass; a stranger calls `execute` | Paid; entry Executed; `open_request` cleared | `requests::the_recipient_requests_and_anyone_executes_after_the_review` |
| G4 | Builder 3 requests 1,000; owner disputes on day 13; day 15 a stranger calls `execute` | `dispute` ok; `execute` fails `WrongState` | `requests::the_owner_disputes_a_request_within_its_review` |
| G5 | G4, then the Resolver proposes `PayRequest` on `Disputed(builder 3, r)`; 7 days; executes | Paid with a `released` event; settlement Executed | `settlements::a_disputed_request_is_paid_by_settlement` |
| G6 | G4, then the Resolver proposes `Drop` and `Reduce` of builder 3 by 1,000 | Entry Voided; award reduced; money unallocated | `settlements::a_disputed_request_is_dropped_and_its_award_reduced` |
| G7 | G4 settlement proposed with an `Award` action on the Disputed ground | Execute fails `SettlementNotAllowed` | `settlements::the_disputed_ground_allows_only_its_own_entry` |
| G8 | Owner approves a request early with `approve_request`; and approves one it disputed | Both paid with `released` | `requests::the_owner_approves_a_request_early_or_after_disputing_it` |
| G9 | Builder requests twice on one award; requests more than releasable; a builder whose recipient is an M or a W requests | `WrongState`, `InsufficientFunds`, `Unauthorized` (only G and C may request) | `requests::request_payment_refusals` |
| G10 | Owner tries `cancel_scheduled` on a builder's request | Fails `WrongState`: requests are disputed, not cancelled | `requests::the_owner_cannot_cancel_a_request` |
| G11 | Owner schedules 500 for day 30 with `not_before` after `settle_by` | Fails `InvalidArgument`; with a valid date, anyone executes it at `not_before`, not a second before | `releases::schedule_refusals`, `releases::anyone_executes_a_scheduled_release_from_not_before` |
| G12 | Owner withdraws unallocated money with no co-funders. In another pool the owner funds 1,000, a co-funder 100, and the owner awards 200; the owner asks to withdraw 801, then 800; releases the award and cancels | First ok; 801 fails `InsufficientFunds`; 800 lands, leaving `unallocated` equal to `backer_funded`; the co-funder gets its 100 back in full | `withdrawals::the_owner_withdraws_unallocated_money`, `withdrawals::the_owner_withdraws_only_what_backers_do_not_need` |
| G13 | Owner reduces an award below `released + scheduled` | `InsufficientFunds` | `awards::reduce_refusals` |
| G14 | Two ledgers share a timestamp exactly at `not_before` | `execute` succeeds in both orders of calls within that second; nothing assumes a unique timestamp | `releases::entries_due_together_execute_out_of_order_on_ledgers_sharing_a_timestamp` |
| G15 | Owner awards itself on the unlocked grant pool | `RefusedPayee` (Q14) | `address::the_owner_is_a_payee_only_in_cosign_pools` |
| G16 | Owner awards 3,000 due as 1,000 on days 10, 20 and 30; the builder requests on day 9, then 1,000 on day 10, then 1,500 on day 20 | `InsufficientFunds`; ok; `InsufficientFunds` (1,000 is due); the owner can still release early (Q4) | `requests::requests_follow_the_due_schedule` |
| G17 | A due schedule whose items don't sum to the amount, with a date out of order, with 21 items, or on a `pay_now` item | `InvalidArgument` each time | `awards::due_schedules_follow_the_rules` |
| G18 | A stranger funds 1 unit into a pool the owner funded with 1,000; the owner withdraws 1,001, then 1,000; the owner cancels | `InsufficientFunds`; ok; the stranger's unit is refunded | `withdrawals::a_stroop_from_a_stranger_leaves_the_rest_withdrawable` |
| G19 | Owner funds 1,000, a co-funder 500, and the owner awards 1,200; withdraw 1; reduce the award by 300; withdraw 101, then 100 | `InsufficientFunds` (the award reaches into the co-funder's money); `InsufficientFunds`; ok | `withdrawals::awards_count_against_the_owners_money_first` |
| G20 | A `FromRelease` pool with the owner's 1,000 and a co-funder's 100 pays an award of 400 at once to a G with no trustline; the owner withdraws 601, then 600 | `InsufficientFunds`; ok; the fee of 10 went to the fee account, and the held 390 and the co-funder's 100 stay in the contract | `withdrawals::fees_and_held_payouts_are_never_withdrawable` |

### Crowdfunding

| ID | Steps | Expect | Test |
|---|---|---|---|
| C1 goal hit | Builder creates a FromRelease goal pool (goal 5,000, `goal_by` day 30); backers fund 6,000 by day 20; builder awards itself 3 milestones; releases milestone 1 | `release_requested`; Resolver `approve_release`; builder paid gross minus fee; fee to the fee account | `releases::a_cosign_release_waits_for_the_resolver` |
| C2 goal hit, no cosign bypass | In C1, `award` with `pay_now`, `schedule`, and a pool created with `review_secs` | `InvalidArgument`, `WrongState`, `InvalidArgument` | `awards::a_goal_pool_awards_only_once_its_goal_is_met`, `releases::a_cosign_pool_refuses_schedule`, `pools::a_goal_pool_is_neither_locked_nor_reviewed` |
| C3 goal missed | Backers fund 3,000; day 30 passes; a stranger calls `cancel`; the keeper refunds in batches of 20 | Full refunds; no fee taken (FromRelease, nothing released); reason GoalMissed | `cancel::anyone_cancels_a_missed_goal_and_backers_get_everything_back` |
| C4 missed, failed refund | As C3, one backer's G lost its trustline | That contribution stays open, no `refunded` event; retried later and paid | `cancel::a_refund_the_backer_cannot_receive_stays_open_for_a_retry` |
| C5 award before goal | Builder awards before `backer_funded` reaches the goal | `GoalNotMet` | `awards::a_goal_pool_awards_only_once_its_goal_is_met` |
| C6 funding at the boundary | Fund at `goal_by - 1`, at `goal_by` | Accepted, `TooLate` | `funding::a_goal_pool_takes_funds_before_goal_by` |
| C7 extended | Day 25, goal unmet: Resolver extends `goal_by` by 30 days; a backer withdraws in full; new backers reach the goal on day 50 | `goal_extended`; `contribution_withdrawn`; `backer_funded` falls then rises; awards allowed after the goal is met | `withdrawals::a_backer_takes_its_contribution_back_after_an_extension`, `withdrawals::new_backers_can_still_meet_the_goal_after_one_leaves` |
| C8 extended, then missed | As C7 but the goal is still unmet at the new date | Anyone cancels; remaining backers refunded in full | `cancel::a_withdrawn_contribution_is_not_refunded_again` |
| C9 extension limits | A second extension; one of 31 days; one after `goal_by` passed; one with the goal met; one past `settle_by`; by the owner | `LimitExceeded`, `LimitExceeded`, `TooLate`, `WrongState`, `InvalidArgument`, `Unauthorized` | `deadlines::the_resolver_extends_goal_by_once`, `deadlines::a_goal_extension_stays_within_its_window_and_before_settle_by`, `deadlines::a_goal_extension_needs_an_unmet_goal_before_goal_by`, `deadlines::only_the_resolver_extends_goal_by` |
| C10 withdraw without extension | A backer calls `withdraw_contribution` before any extension | `WrongState` | `withdrawals::a_contribution_stays_until_the_goal_is_extended` |
| C11 builder stops | Goal hit, milestone 1 paid; `settle_by` plus 14 days passes with milestones 2 and 3 unreleased; Resolver proposes `Drop` of any awaiting release, `Reduce` of both, then `Cancel`; executes after 7 days | Overdue ground holds (allocated above released); backers get pro-rata refunds of what is left; builder residual 0 | `settlements::a_crowdfund_whose_builder_stopped_is_settled` |
| C12 FromRelease rounding | Releases whose fee is fractional | Fee floored; recipient gets the rest | `payouts::from_release_fees_are_floored_and_paid_to_the_fee_account` |
| C13 builder's own money | After an extension, the builder funds 1,000 beside a backer's 3,000; withdraws 1,001, then 400; the backer takes its contribution back; a new backer funds 2,000; the builder withdraws the other 600; the goal is missed and anyone cancels | `InsufficientFunds`, then each withdrawal lands; every backer gets its whole contribution back (spec section 15, item 34) | `withdrawals::a_goal_pool_owner_withdraws_its_own_money_and_backers_stay_whole` |

### Settlement

| ID | Steps | Expect | Test |
|---|---|---|---|
| S1 grounds | Propose on a pool not yet overdue; at `settle_by + 14 days - 1`; at `settle_by + 14 days` with money unallocated | `SettlementNotAllowed` twice, then Proposed | `settlements::the_overdue_ground_starts_after_the_pools_grace` |
| S2 notice | Execute at `executable_at - 1`, at `executable_at` | `TooEarly`, then executed | `settlements::a_settlement_executes_from_the_end_of_its_notice` |
| S3 hash | Execute with actions that differ from the proposed hash by one byte | `InvalidArgument` | `settlements::execution_checks_the_actions_hash` |
| S4 griefing | During the notice the owner pays one unit to a new winner each day, and creates an award id the settlement names | The settlement's `Award` with the same id is skipped; other `Award` amounts are capped at what is unallocated; execute succeeds; `settlement_executed` counts the skips | `settlements::an_owner_paying_out_during_the_notice_cannot_block_a_settlement`, `settlements::actions_that_find_nothing_to_do_are_skipped` |
| S5 blocking attempts | During the notice the owner tries `raise`, `schedule`, and an `award` without `pay_now` | Each fails `SettlementPending` | `awards::while_a_settlement_is_pending_awards_must_be_paid_at_once` |
| S6 cancel blocked | A request is in its review window when `Cancel` runs | Execute fails `WrongState`; the settlement stays Proposed; after `not_before` the request is executed and the settlement re-run succeeds | `settlements::a_cancel_waits_for_a_request_in_review` |
| S7 recipients | A settlement `Award` to the Resolver, the fee account, the owner, the issuer, the admin, the fee authority, the contract, a SAC, a missing account, an M with no trustline; then one to the pool's manager | Execute fails `RefusedPayee` each time; the manager is paid (spec section 6) | `settlements::settlement_awards_refuse_role_payees_but_not_the_manager` |
| S8 pause and stop | Propose and execute while entries are paused, and during a stop | `EntriesPaused`, `Stopped` | `settlements::settlements_are_blocked_by_the_pause_and_the_stop` |
| S9 one at a time | A second proposal while one is pending | `SettlementPending` | `settlements::one_settlement_at_a_time` |
| S10 owner extends | During the notice the owner extends `settle_by` within its 90-day cap | Execute fails `SettlementNotAllowed`; the Resolver withdraws; once the owner's 90-day cap is used, a later proposal can't be pushed off again | `settlements::an_owner_extension_during_the_notice_defeats_the_overdue_ground` |
| S11 withdraw | Resolver withdraws a proposal | `pending_settlement` cleared; the owner can `raise` again | `settlements::the_resolver_withdraws_a_proposal` |
| S12 not the Resolver | Admin or owner passed as `resolver` | `Unauthorized` | `settlements::only_the_resolver_settles` |
| S13 request flag | `request_settlement` on an unlocked pool; twice on a locked one | `WrongState`; second `WrongState` | `settlements::request_settlement_refusals` |
| S15 decline | The owner asks for a settlement on a locked pool; the Resolver declines it during a pause and a stop; the owner asks again; the Resolver proposes and executes a `Cancel` on `OwnerRequest` | Signed only by the Resolver; `settlement_request_declined`; only `settlement_requested` changes; an `OwnerRequest` proposal fails `SettlementNotAllowed` until the owner asks again | `settlements::the_resolver_declines_an_owners_request_and_the_owner_can_ask_again` |
| S16 decline with a pending settlement | The owner asks; the Resolver proposes on `OwnerRequest`, then (after withdrawing it) on `Overdue`, and tries to decline each time; withdraws and declines | `SettlementPending` twice, then declined with no settlement pending | `settlements::a_pending_settlement_is_withdrawn_before_the_request_is_declined` |
| S17 decline refusals | Decline with nothing requested; on an unknown pool; by the admin, the owner or a stranger; signed by a stranger; on a pool the long stop cancelled while the request stood | `WrongState`, `NotFound`, `Unauthorized`, auth failure, `WrongState` | `settlements::decline_settlement_request_refusals` |
| S18 withdraw during the notice | The owner funds 1,000 and a co-funder 1,000; past the grace the Resolver proposes `Overdue` with `Award(builder, 1,000)` then `Cancel`; the owner withdraws 1,000, then 1; the settlement executes. On another pool the owner withdraws during a pause while a `Cancel` is pending, after the Resolver withdraws it, while a `Reduce` is pending and after it executes; a locked pool with a pending `OwnerRequest` settlement | `SettlementPending` twice, nothing withdrawn; the builder is paid 1,000 from the owner's money, `cancelled` has `refundable` 1,000 and no residual, and the co-funder gets its 1,000 back; `SettlementPending` while each is pending, the withdrawals land once it is withdrawn or executed; the locked pool fails `WrongState` (spec section 15, item 35) | `settlements::the_owner_cannot_withdraw_during_the_notice_and_backers_stay_whole`, `settlements::a_withdrawal_waits_until_the_settlement_is_withdrawn_or_executed` |
| S19 execution window | The Resolver executes one settlement at `expires_at - 1` and another at `expires_at`, 30 days after its notice ended | Executed, then `TooLate` with the settlement still Proposed and pending | `settlements::a_settlement_executes_until_the_end_of_its_window` |
| S20 expiry | A stranger, with no signature, expires a settlement at `expires_at - 1`, then at `expires_at`; the Resolver then tries to execute it; the stranger expires it again; the owner raises an award and the Resolver proposes again | `TooEarly`; `settlement_expired`, the settlement Withdrawn and `pending_settlement` cleared; `WrongState`; `WrongState`; both land | `settlements::anyone_expires_a_settlement_after_its_window` |
| S21 expiry anywhere | Expire during a pause and a stop, and on a pool cancelled while its settlement was proposed; expire an executed and a withdrawn settlement, an unknown settlement and one on an unknown pool | Both expire, and the cancelled pool is unchanged; `WrongState` twice, `NotFound` twice | `settlements::expire_settlement_runs_during_a_pause_and_a_stop_and_on_a_cancelled_pool`, `settlements::expire_settlement_refusals` |
| S14 Resolver with an award | The admin names an award's recipient as Resolver; the owner releases, raises and awards it again; a settlement awards it; that Resolver approves a cosigned release to an M over it and settles its own disputed request | The release pays; `raise`, `award`, the settlement award, `approve_release` and `PayRequest` fail `RefusedPayee`; the next Resolver approves and settles both (invariant 14) | `settlements::a_resolver_named_after_its_award_is_paid_but_never_awarded`, `releases::the_resolver_never_approves_a_release_to_itself`, `settlements::the_resolver_never_settles_a_request_to_itself` |

### Long stop

| ID | Steps | Expect | Test |
|---|---|---|---|
| L1 | A grant pool with backers, awards never released, a Disputed request, a request whose review ends after the long stop, a scheduled release, a held payment and a settlement proposed but never executed; nobody with a role acts; `settle_by + 365 days` passes | A stranger voids the Disputed entry, executes the pending ones (the late request once its review ends), expires every award, cancels (reason LongStop) and refunds every backer; the held payment stays claimable (invariant 12); the Resolver can still withdraw the settlement. A goal pool has no requests, so its `AwaitingApproval` entries are L5's | `long_stop::a_grant_winds_down_from_the_long_stop_with_no_role` |
| L2 | At `long_stop - 1` | `expire` without `expires_at` fails `TooEarly`; voiding the Disputed entry and `cancel` still need the owner's signature | `long_stop::a_grant_winds_down_from_the_long_stop_with_no_role` |
| L3 | From the long stop: `fund`, `award`, `raise`, `schedule`, `request_payment` | Each fails `TooLate` | `funding::a_pool_without_a_goal_takes_funds_until_its_long_stop`, `awards::award_and_raise_are_blocked_by_the_pause_the_stop_and_the_long_stop`, `releases::schedule_is_blocked_by_the_pause_the_stop_and_the_long_stop`, `requests::requests_end_at_the_long_stop` |
| L4 | The owner extends `settle_by` by 30 days | The long stop moves with it | `deadlines::the_owner_extends_settle_by_and_the_long_stop_moves_with_it` |
| L5 | A crowdfunding pool whose builder and the Resolver are both gone | At the long stop anyone voids its `AwaitingApproval` entries, winds it down and backers are refunded | `releases::a_crowdfund_winds_down_from_the_long_stop_with_no_role` |
| L6 | The owner extends `settle_by` to its cap; the Resolver extends it to `settle_by_original + 365 days`, then asks for one second more and for the largest `u64`, and the owner asks for the same; on a locked pool the Resolver extends to its cap and the new long stop passes | Each extension lands; `LimitExceeded` four times and `settle_by` stays at the cap; the long stop is 365 days after it and a stranger cancels there with no signature (reason LongStop) | `deadlines::the_resolver_extensions_stop_a_year_past_the_original_settle_by`, `deadlines::the_long_stop_stays_in_reach_after_the_resolvers_longest_extension` |
| L7 | During a pause and a stop the owner and the Resolver extend `settle_by`; the stop is lifted, the pause stays, and the Resolver tries again | The owner's lands; the Resolver's fails `Stopped` and changes nothing, then lands once the stop is lifted | `deadlines::the_owner_extends_settle_by_during_a_pause_and_a_stop`, `deadlines::the_resolver_extends_settle_by_during_a_pause_but_not_a_stop` |

### Configuration, pause and stop

| ID | Steps | Expect | Test |
|---|---|---|---|
| A1 | Every entrypoint while entries are paused | Matches the table in spec 8.9 exactly | each entrypoint's pause test (`*_open_during_the_pause*`, `*_blocked_by_the_pause*`, `stop::configuration_and_upgrades_run_during_a_pause_and_a_stop`); `props::every_invariant_holds_after_every_step` (no exit is refused `EntriesPaused`) |
| A2 | Every entrypoint during a stop | Matches the table in spec 8.9 exactly | each entrypoint's stop test (`*_blocked_by_the_stop`, `*_blocked_only_by_the_stop`, `*_run_during_a_pause_and_a_stop`, `*_open_during_the_pause_and_the_stop`); `dispute`, `cancel_scheduled`, `request_settlement`, `decline_settlement_request` and `withdraw_settlement` in `requests::requests_are_open_during_the_pause_and_blocked_by_the_stop`, `releases::releases_and_executions_are_open_during_the_pause_and_blocked_by_the_stop`, `settlements::request_settlement_refusals`, `settlements::the_resolver_declines_an_owners_request_and_the_owner_can_ask_again`, `settlements::the_resolver_withdraws_a_proposal`; the owner's and the Resolver's `extend_settle_by` in `deadlines::the_owner_extends_settle_by_during_a_pause_and_a_stop` and `deadlines::the_resolver_extends_settle_by_during_a_pause_but_not_a_stop`; `expire_settlement` in `settlements::expire_settlement_runs_during_a_pause_and_a_stop_and_on_a_cancelled_pool` |
| A3 | Stop for 72 hours plus 1 second | `LimitExceeded` | `stop::a_stop_opens_an_incident_of_at_most_stop_max` |
| A4 | Renew with no upgrade pending; renew twice in one incident; renew past `executable_at + 24h`; renew after cancelling and re-proposing in the same incident; renew a later incident with a proposal that already carried a renewal | `LimitExceeded` each time; a later incident with a new proposal renews | `stop::a_renewal_needs_a_pending_upgrade`, `stop::an_incident_renews_once`, `stop::a_renewal_reaches_the_pending_upgrade_plus_slack`, `stop::a_re_proposal_gives_no_new_renewal`, `stop::a_proposal_renews_only_one_incident`, `stop::a_new_proposal_can_renew_a_later_incident` |
| A5 | Stop, propose a fix, renew to `executable_at + 24h`, apply | Stop cleared by apply | `stop::applying_the_upgrade_ends_the_stop` |
| A6 | A stop lapses or is lifted; a new stop just before and at one timelock in force after it ended | `LimitExceeded`, then a new incident with its own 72 hours (spec Q7) | `stop::a_stop_holds_until_its_end_and_not_at_it`, `stop::a_new_incident_waits_one_timelock_after_the_last_one_ends`, `stop::the_gap_runs_from_a_lift_for_the_timelock_in_force` |
| A7 | Admin change: propose, accept by a different address, accept after 7 days, accept the Resolver's address | Refused, refused, refused; a valid accept writes `Admin` | `configuration::admin_change_takes_a_proposal_and_an_acceptance`, `configuration::admin_change_refuses_the_wrong_parties`, `configuration::admin_change_expires`, `configuration::admin_change_keeps_the_admin_apart_from_the_resolver` |
| A8 | `set_resolver` to the admin; `set_default_fee(1,001)`; a fee account that is the issuer | Each refused | `configuration::resolver_is_admin_set_and_differs_from_the_admin`, `configuration::default_fee_is_admin_set_up_to_the_cap`, `configuration::token_registration_refusals`, `init::init_refuses_invalid_token_registrations` |
| A9 | `set_default_fee` while a pool is live | The live pool's fee is unchanged | `pools::a_live_pool_keeps_its_fee_when_the_default_changes` |
| A10 | Remove a token; create with it; fund a live pool in it | Create fails `TokenNotSupported`; funding the live pool works | `configuration::tokens_can_be_removed`, `funding::a_removed_token_still_funds_live_pools` |
| A11 | `sweep_fees` after a fee account that could not receive is fixed | `FeeOwed` paid out and zeroed | `fees::a_fee_the_fee_account_cannot_take_is_owed_then_swept` |
| A12 | A fee account with no trustline: a backer funds an `OnTop` pool; an owner pays two awards at once from a `FromRelease` pool, one to a G with no trustline. Then a fee that rounds to 0, a fee the fee account takes, and one after its trustline is deauthorized | `fee_deferred` with the token and the fee before `funded`; before each payout's `payment_deferred` and `awarded`; none, none, then one; `FeeOwed` rises by exactly the deferred fees. A deferred fee's event costs 80 bytes less than the fee transfer it replaces | `fees::a_fee_added_to_fee_owed_emits_fee_deferred_before_the_funding`, `fees::a_payout_fee_added_to_fee_owed_emits_fee_deferred_before_the_payout`, `fees::fee_deferred_is_emitted_only_when_a_fee_is_owed`, `events::a_deferred_fee_costs_less_than_the_fee_transfer_it_replaces` |
| A13 | Register a token with its issuer, another account, another token's issuer and none, for asset codes of 1, 3, 4, 5 and 12 letters; the native SAC with an issuer and with none; init with an issued token under a wrong issuer and another token's issuer | Only the issuer the SAC's `name()` gives is accepted, and none only for the native SAC; every other one fails `InvalidArgument` and registers nothing (Q15) | `address::a_token_takes_only_the_issuer_its_name_gives`, `configuration::a_token_is_registered_only_with_the_issuer_its_name_gives`, `init::init_refuses_invalid_token_registrations` |
| A14 | Build with `--features testnet` and without, and read each Wasm's meta | The testnet Wasm has `network` `testnet` and two `bldopt` entries, `--locked` and `--features=testnet`, each one flag as SEP-58 requires; the mainnet Wasm has one `bldopt`, `--locked`, no `network`, and the same hash as before the marking | by hand, section 7 |

### Upgrades of pool v1 itself

| ID | Steps | Expect | Test |
|---|---|---|---|
| U1 | Propose; apply one second early; apply at `executable_at`; apply after `expires_at` | `TooEarly`; success; `TooLate` | `upgrade::apply_opens_at_executable_at_and_installs_the_wasm`, `upgrade::apply_closes_at_expires_at` |
| U2 | Propose while a proposal is pending | `UpgradeNotAllowed` | `upgrade::proposal_refusals` |
| U3 | Raise the timelock, then lower it; propose before and after the lowering's `effective_at` | The longer timelock applies until `effective_at` | `upgrade::raising_the_timelock_applies_at_once`, `upgrade::lowering_the_timelock_waits_out_the_current_one`, `upgrade::a_lowering_that_took_effect_is_the_base_for_the_next_change` |
| U4 | Set the timelock below 7 days or above 30 days | Refused | `upgrade::timelock_stays_within_its_bounds` |
| U5 | Renounce with entries unpaused; renounce paused; then propose, unpause | Refused; ok; both refused; exits still work | `upgrade::renouncing_needs_paused_entries_and_no_proposal`, `upgrade::renouncing_ends_upgrades_and_unpausing`, `upgrade::exits_stay_open_after_renouncing` |
| U6 | V1 state under a test V2 Wasm that adds a struct field and a key | Every entry reads; the V2 still exposes `propose_upgrade` and `apply_upgrade` | `replay::next::pool_v1_state_reads_under_the_next_version_which_can_still_upgrade`, on the upgraded mainnet address. The V2 is this source built with `--features upgrade-test`: it reads the stored `Config` into a struct with one field more, writes that field and a new key, and upgrades back to the release Wasm, which then reads the wider `Config` |

## 4. Address matrix

Every case runs through `award` with `pay_now`, `execute` of a scheduled release, `approve_release` in a cosign pool, `claim`, a settlement `Award`, and `refund` (where the case can be a funder).

| Case | Award paths | Refund path | Test |
|---|---|---|---|
| G with authorized trustline | paid, after `authorized` | paid | `payouts::pay_now_reaches_g_m_c_and_w_recipients`, `payouts::a_g_with_a_trustline_is_paid_after_the_token_is_asked`, `cancel::anyone_cancels_a_missed_goal_and_backers_get_everything_back` |
| G with no trustline | held with no transfer tried, then claimed after a trustline | left open, then paid | `payouts::a_payee_without_a_trustline_is_held_until_claimed`, `payouts::a_g_without_a_trustline_is_held_without_a_transfer`, `payouts::a_held_payout_writes_only_what_an_unpaid_award_writes`, `payouts::every_payout_path_asks_the_token_before_paying`, `cancel::a_refund_the_backer_cannot_receive_stays_open_for_a_retry` |
| G deauthorized; G maintain-liabilities | held with no transfer tried | left open | `payouts::one_deauthorized_payee_in_a_full_batch_is_held`, `payouts::a_deauthorized_g_is_held_without_a_transfer`, `cancel::a_backer_at_its_limit_or_held_to_its_liabilities_is_refunded_later` |
| G low limit | held after the transfer fails (`authorized` can't see a limit) | left open | `payouts::a_g_at_its_limit_is_held_after_the_token_refuses_the_transfer`, `payouts::a_payee_at_its_limit_or_held_to_its_liabilities_is_held`, `cancel::a_backer_at_its_limit_or_held_to_its_liabilities_is_refunded_later` |
| C custom account | paid, no payee code run | paid | `payouts::pay_now_reaches_g_m_c_and_w_recipients`; refunds to a C in `props::every_invariant_holds_after_every_step`. The fixture C has no `__check_auth`; auth is mocked |
| C with no balance entry yet | paid; the token writes its balance | n/a | `payouts::a_c_with_no_balance_yet_is_paid` |
| C deauthorized by the issuer | held with no transfer tried | left open | `payouts::a_c_the_issuer_deauthorized_is_held_without_a_transfer`, `payouts::a_contract_payee_the_issuer_deauthorized_is_held_at_execute`, `cancel::a_contract_backer_the_issuer_deauthorized_is_refunded_later` |
| M over G with trustline | paid; `to` is the G, `to_muxed_id` the id, in both the pool's event and the SAC's | n/a (funders are `Address`) | `payouts::pay_now_reaches_g_m_c_and_w_recipients`, `payouts::a_muxed_payee_deauthorized_after_award_is_held_and_claimed_with_its_id` |
| M over G without trustline | refused at award | n/a | `address::a_muxed_account_needs_an_authorized_trustline` |
| W over C | paid; id in both events | n/a | `payouts::pay_now_reaches_g_m_c_and_w_recipients` |
| A G that doesn't exist; a C that doesn't exist | refused | n/a | `address::payees_that_would_lose_the_payment_are_refused` |
| Any SAC; the token's issuer as G and as M; the contract itself | refused | n/a | `address::payees_that_would_lose_the_payment_are_refused` |
| Fee account, Resolver, admin, fee authority, manager | refused | n/a | `address::role_addresses_are_refused` |
| Owner: locked; unlocked with backers; cosign | refused; refused; allowed | owner contributions skipped | `address::the_owner_is_a_payee_only_in_cosign_pools`, `cancel::refunds_skip_closed_owner_and_repeated_contributions` |
| M or W as `owner`, `from`, `manager` or a role | rejected by type | rejected by type | the types: those arguments are `Address`, which holds no M or W |
| An M recipient calling `request_payment` | refused | n/a | `requests::request_payment_refusals` |

A transfer the token refuses is rolled back, but the pool's balance entry it debited stays in the footprint as written, and simulation then declares fewer write bytes than the network charges (spec section 9). `payouts::a_held_payout_writes_only_what_an_unpaid_award_writes` holds the footprint of a held payout to that of an award not paid at once. On testnet on 1 Dec 2026, on fresh instances of the `--features testnet` builds paying a classic test asset, with each transaction assembled from public RPC's simulation and no resources added: an `award` of one place to a G with no trustline failed under 3.0.0 with `resource_limit_exceeded` (2,092 bytes written, 1,868 declared) and landed under 3.1.0 with `payment_deferred` and the amount held; after the payee added a trustline, `claim` paid it. The 3.0.0 instance, upgraded in place to 3.1.0 with `propose_upgrade` and `apply_upgrade`, kept its pool and then landed the same award. A batch of 18 awards paid at once to a G took 13.6M instructions, and `decline_settlement_request` cleared a request with `settlement_request_declined`. A payee at its trustline limit still reaches the refused transfer (spec Q18); the testnet runner (S13) is to cover it.

The property test sends G, M, C and W recipients, a G without a trustline and a G that is deauthorized and reauthorized through `award` with `pay_now`, `release`, `execute`, `approve_release`, `approve_request`, `claim` and settlement `Award` and `PayRequest`, and refunds G and C backers.

Still to cover on a live network: a smart-account wallet sending M and W strings for a `MuxedAddress` argument, and `fund` with its nested transfer; batches that are all G, all C, all M, and mixed, an owner as a passkey C versus a G, and an archived C balance; and payouts to each exchange's M address.

## 5. Upgrade replay cases

`contracts/replay` runs SDK 30 testutils at protocol 30. It loads the 1.8.0 Wasm fixture under the captured instance and the mainnet capture of 16 Oct 2026 (ledger 65,003,455), whose hashes `scripts/replay.sh` checks against `fixtures/manifest.json`. The SDK 30 host refuses a protocol 29 ledger, so the capture loads at protocol 30. The capture is not drained, so every case first runs the drain through 1.8.0's own entrypoints, in the order the upgrade runs it: deregister every token, each winner claims its prize, each owner cancels what is left, the crank refunds partners, each contributor claims a held refund, then the pause. Every signed call asserts its recorded authorization: one signer, the exact invocation. Each step is driven by what 1.8.0 reads, so a capture taken after the drain on chain drops in as the fixture with no code change and the drain finds nothing to do. Pool v1 is the release Wasm, read from the build output (`POOL_WASM` replays another build, such as the reproducible one), proposed and applied through 1.8.0 and set up by `init_from_events_v1`. Every case but R1 needs the release Wasm, so they are ignored by `cargo test` and run by the script.

The capture holds only the contract data of the events and profile contracts, so the replay uses these stand-ins, each named in `contracts/replay/src/mainnet.rs`:

- The USDC and XLM SACs, deployed from their real assets; their addresses must come out as the ones 1.8.0 registered, and do. The USDC issuer has mainnet USDC's revocable flag.
- The events contract's USDC balance, minted from 1.8.0's books (the escrow of its events plus the refunds it holds, 80 USDC in this capture) plus the surplus listed in the manifest (0). R1 and R9 therefore prove the drain moves exactly what 1.8.0 books and that pool v1 moves none of the surplus; they don't check the balance mainnet holds.
- Account entries for the admin, the fee account, the issuer and each payee of the drain, with USDC trustlines. The Resolver and the fee authority are test accounts.
- The profile contract's code is not loaded, so 1.8.0's best-effort profile calls in `claim_prize` fail and the payout still goes, as on chain once the profile is paused.

Gaps: the capture predates the events created since (15 on mainnet on 29 Nov against 8 here), and it sets every TTL to the largest `u32`, so archival and restores (spec 12.4 item 5, Q8) are not replayed.

R13 to R15 don't load the capture. Each deploys an earlier pool v1 release fresh with the fixtures' roles, as the testnet pool was deployed, and the script checks those Wasm files against the manifest the same way: their hash and their `version` meta. `fixtures/pool-3.1.0.wasm` was built at boundless-pool `a741e8b` with `stellar contract build --locked` and rebuilt from `8f45db6` (no contract change since) to the same hash. `fixtures/pool-3.2.0.wasm` was built at `b402f70` the same way and rebuilt from `3088c2d` (no contract change since) to the same hash. `fixtures/pool-3.2.1.wasm` was built at `a31ea0d` the same way and rebuilt from `7a65f40` (no contract change since) to the same hash, `1bc97ec7...`.

The testnet pool took the same path on 3 Dec 2026: a fresh 3.0.0 instance upgraded in place to 3.1.0 on 1 Dec, it was upgraded in place to the 3.2.0 `--features testnet` build with `propose_upgrade` and `apply_upgrade`, and `get_pool` of each of its 33 open pools read the same, field by field, before and after. On a grant pool then funded with the owner's 10 USDC, a co-funder's 10, an award of 2 and one base unit from an account with nothing to do with the grant, a `withdraw` of 9 and one of 8.0000001 failed `InsufficientFunds` in simulation and 8 landed, leaving `unallocated` equal to `backer_funded`. Once the award was paid and the owner cancelled, `refundable` was 10.0000001 with no residual, and one `refund` paid the co-funder its 10 and the other account its unit.

The same day it was upgraded in place again, to the 3.2.1 `--features testnet` build, and its 33 open pools read the same, field by field, before and after. On a grant pool holding 2 USDC unallocated, with a settlement proposed on the `Disputed` ground of an award's payment request, a `withdraw` of 1 and of 2 passed in simulation under 3.2.0 and failed `SettlementPending` under 3.2.1; nothing was sent to that pool.

On 5 Dec 2026 it was upgraded in place to the 3.3.0 `--features testnet` build (`05d4ed7b...`, built at `5d62e1a`; upload `7718cf10...`, `propose_upgrade` `e6475b23...`, `apply_upgrade` `ed940f10...`). `version()` read 3.3.0, `config()` read the same, and `get_pool` of each of its 85 pools (68 open, 17 cancelled; 84 at 250 bps and one at 100 from a fee grant) read the same, field by field, before and after. A `create_pool` at 1,001 bps failed `FeeNotAllowed` in simulation; one at 500 bps, `FromRelease`, with no grant landed (`c7a273b8...`), the owner funded it 1 USDC (`9d8b9515...`) and awarded it paid at once (`9940d13c...`): the fee account took 0.05 and the recipient 0.95.

| ID | Case | Expect | Test |
|---|---|---|---|
| R1 | Drained state read through 1.8.0: every event terminal, nothing owed, no `CancellationState` or `UnclaimedRefund`, token whitelist empty, paused | The section 12.4 conditions hold | `replay::drain::the_drain_through_1_8_0_leaves_what_the_upgrade_needs`, which also drains twice to show a drained capture needs nothing |
| R2 | Propose pool v1 on 1.8.0; apply before the 17,280-ledger timelock | Refused | `replay::upgrade::an_apply_through_1_8_0_before_its_timelock_is_refused` |
| R3 | Apply after it | `version()` "3.2.0" from pool v1's constant; `upgrade_applied` emitted by 1.8.0's code; every other entrypoint `NotInitialized` | `replay::upgrade::an_apply_through_1_8_0_installs_pool_v1_uninitialized`, which runs the native fixture's list of entrypoints on the Wasm |
| R4 | Apply, skip init, propose and apply a test Wasm through pool v1's pre-init path | Works on the stored `Admin` and `PRE_INIT_TIMELOCK` | `replay::next::before_init_pool_v1_upgrades_on_the_stored_admin_and_the_pre_init_timelock`, to the test V2 of U6, which then takes `init_from_events_v1` |
| R5 | Init by a non-admin; init twice; init on an instance with no `Version`; init while an upgrade is pending | Refused each time | `replay::upgrade::init_from_events_v1_refuses_a_stranger_a_pending_proposal_a_repeat_and_a_missing_version`; the instance with no `Version` is the native 1.8.0 stand-in running the release Wasm |
| R6 | Init on the replayed address and on a freshly deployed 1.8.0 instance upgraded the same way (the pilot path) | Identical pool v1 state | `replay::pilot::the_canonical_address_initializes_exactly_like_a_fresh_pilot`: every entry under a `PoolKey` and `config()` are equal |
| R7 | The full scenario suite (section 3) on the upgraded address | Passes | `replay::suite::every_invariant_holds_after_every_step_on_the_upgraded_address`: the property test of section 6, 256 cases, each on a copy of the upgraded, initialized and unpaused address, paying in a fresh token the admin adds with `add_token` (the fixtures need a token they can mint and whose trustlines they can edit). The section 3 scenarios themselves run on the native contract |
| R8 | 1.8.0's entries after init and after the suite | Byte-identical to the capture except `Version` and `PendingUpgrade`; no 1.8.0 key written but `Admin` | `replay::upgrade::the_ceremony_keeps_every_1_8_0_entry_but_version_and_writes_only_pool_keys` after apply, init and unpause, and the R7 test after every case. The drained state stands for the capture, and every new entry must be under a `PoolKey` |
| R9 | Token balance against liabilities | Balance equals the sum of liabilities plus the listed surplus, after every step | `replay::upgrade::the_ceremony_keeps_the_balance_at_the_listed_surplus` after each ceremony step; the R7 test checks USDC after every case and its own token through invariant 8 after every call |
| R10 | Rollback: from an initialized but never-funded state, propose 1.8.0's hash through pool v1 and apply | 1.8.0 comes back paused, reads every event, its admin intact | `replay::rollback::an_unfunded_pool_v1_rolls_back_to_a_paused_1_8_0_that_reads_every_event`, which then upgrades forward again and finds pool v1 initialized as it was left |
| R11 | Admin rotated on pool v1, then rollback | 1.8.0 sees the new admin | `replay::rollback::a_rollback_after_an_admin_change_hands_1_8_0_the_new_admin` |
| R12 | Rollback attempted after a `fund` | The test documents that 1.8.0 cannot see the pool, which is why the rule forbids it | `replay::rollback::a_rollback_after_a_fund_leaves_the_money_where_1_8_0_cannot_see_it`: pool v1 applies the rollback, and the funded USDC stays at the address while 1.8.0 books nothing and its events are unchanged |
| R13 | A fresh instance of 3.1.0 (`fixtures/pool-3.1.0.wasm`) with a grant holding two backers and an unpaid award, a locked prize pool with a partner, a goal pool and an owner-only pool, upgraded in place to the release Wasm through its own `propose_upgrade` and `apply_upgrade` | 3.1.0 refuses the grant's `withdraw`; after the upgrade every pool, award and contribution reads the same and so do `config()` and the balance; the grant and the goal pool withdraw exactly what backers don't need, the locked pool still refuses, and both cancels refund every backer in full | `replay::previous::a_previous_release_upgrades_in_place_and_withdraws_what_backers_do_not_need`, the path of the testnet pool, which was deployed fresh |
| R14 | A fresh instance of the previous release (3.2.0, `fixtures/pool-3.2.0.wasm`) with two grant pools, each the owner's 1,000 and a co-funder's 1,000, past their grace, each with a proposed `Overdue` settlement of `Award(builder, 1,000)` then `Cancel`; the owner withdraws 1,000 from one under 3.2.0; then upgraded in place to the release Wasm | 3.2.0 lets that withdrawal land during the notice; after the upgrade both pools, their settlements and contributions, `config()` and the balance read the same; both pools refuse `withdraw` with `SettlementPending`; the settlement on the pool 3.2.0 let the owner empty pays the builder from the co-funder's money and refunds nothing, while the other pays the builder from the owner's money and refunds the co-funder in full | `replay::previous::a_3_2_0_instance_upgrades_in_place_and_withdraw_waits_for_a_pending_settlement`, the path of the testnet pool |
| R15 | A fresh instance of the previous release (3.2.1, `fixtures/pool-3.2.1.wasm`), the fee account accepting fees, with a `FromRelease` pool at the default fee funded 1,000; upgraded in place to the release Wasm | 3.2.1 refuses a create at twice the default (`FeeNotAllowed`); after the upgrade the live pool, `config()` and the balance read the same, a create at twice the default lands, and paying 1,000 from each pool pays its winner 975 and 950, the fee account 75 | `replay::previous::a_3_2_1_instance_upgrades_in_place_and_takes_a_fee_above_the_default`, the path of the testnet pool |

The testnet rehearsal upgrades 2.1.0, with its grant state left in place, and runs R3 to R9 there.

## 6. Property tests

`check_random_call_sequences` in `contracts/pool/src/testutils/props.rs` runs `proptest` 1.12 without its fork and timeout features, on a fixture its caller supplies: `props::every_invariant_holds_after_every_step` gives it the native contract, and the replay gives it the upgraded mainnet address (R7). The `testutils` feature exposes it, and the fixtures, to the replay. proptest shrinks a failing call sequence to a short one and prints it, and `PROPTEST_CASES` scales a run without a code change.

Each case opens one to three pools of four kinds: a grant (unlocked, `OnTop`, a 14-day review, a manager), a prize pool (locked, `FromRelease`, a manager), a crowdfund (a goal, met or not, at twice the default fee), and a discounted grant (a C owner, `FromRelease`, a 100 bps fee grant, a 7-day review). It then runs 32 to 64 calls drawn from every entrypoint that moves money or changes a pool, plus `set_resolver` (to an award's recipient and back), pause and stop, fee sweeps, trustline and authorization breaks and repairs, and time jumps to random boundaries. Payees are a G, a G with no trustline until one is added, an M, a C, a W over it, a G that is deauthorized and reauthorized, and the refused ones: the Resolver, the issuer, the contract, a SAC, a missing account, the fee account and the owner. Amounts include 0, 1, -1 and the `i128` limits. Most calls pick an entity they can act on; one in five picks any.

After every call the checker reads the contract's state, the call's events and the token's transfers. Every refusal must be a contract error, never a host abort, and must leave the state as it was. Then:

| Invariant | Checked as |
|---|---|
| 1 | Per pool, payouts, fees, withdrawals, refunds and the residual paid, plus held money, are at most the contributions credited |
| 2 | `allocated <= owner_funded + backer_funded - withdrawn` |
| 3 | Every award has `released + scheduled <= amount`, `0 <= held <= released`, `scheduled` equal to its open entries, and a due schedule that sums to the amount |
| 4 | `manager_allocated <= manager_allowance`, and it rises by exactly what the manager awards or raises |
| 5 | A goal pool's accepted `fund` is before `goal_by`; an accepted `award`, `raise` or settlement `Award` in a goal pool had the goal met |
| 6 | Every token transfer out of the contract matches one recorded outflow: a payout to the award's stored recipient and muxed id, a funder's refund or withdrawn contribution, the owner's withdrawal or residual, or a fee to the fee account (fees taken equal fees paid plus the change in `FeeOwed`, and that change equals the `fee_deferred` amounts less the `fees_swept` amount) |
| 7 | An executed, cancelled or voided entry never changes; an entry `execute` pays, and any `Scheduled` entry, pays from `not_before` |
| 8 | Per token, the balance covers every pool's liability plus `FeeOwed`, and the surplus is at most one unit per contribution |
| 9 | A locked pool never withdraws, and cancels only with reason `LongStop` or `Settlement` |
| 10 | `settle_by` and `goal_by` never fall, and a `settle_by` that moves is at most `RESOLVER_SETTLE_EXTENSION_MAX` past `settle_by_original` |
| 11 | No `award` or `raise` is accepted for a refused payee, and no settlement `Award` either (the manager rule aside) |
| 12 | Each award's `held` changes by exactly its `payment_deferred` amounts less its `claimed` amounts, and only `claim` emits `claimed` |
| 13 | A pool's fee rate, mode and other terms never change; every fee in `funded` and in a payout event is the floor formula |
| 14 | Admin calls change no pool, award, entry, contribution or balance; `approve_release` and a settlement pay no award whose recipient is the Resolver; a settlement executes from its notice after its proposal and before `SETTLEMENT_EXECUTE_WINDOW` after that; an expiry comes after that window, moves no money and changes nothing but its pool's `pending_settlement`; a decline changes only its pool's `settlement_requested`, which was set with no settlement pending |
| 15 | `cancelled` sets `refundable = min(unallocated, backer_funded)` and the residual to the rest; each `refunded` pays the floor formula once; refunds sum to at most `refundable` |
| 16 | At the end of each case, from the latest long stop and with no signature at all, voiding, executing, expiring, cancelling and refunding closes every pool and refunds every backer |
| 17 | No call the pause leaves open is refused `EntriesPaused`; `StoppedUntil` stays within `STOP_MAX` of the incident's start; a new incident starts at least `MIN_TIMELOCK` after the last one ended |
| 18 | Every accepted call records at most one authorization |
| 19 | Each payout event's gross amount moves the award's `released` by the same amount, its held part is matched by a `payment_deferred`, and each transfer to a recipient is matched by exactly one payout event |
| 20 | No event topic is one of 1.8.0's |
| 21 | Every event comes from the pool or the token contract |
| 23 | Every transfer the pool tries to a payee lands, counted from the host's `fn_call` records, which list a refused call too. No payee in the test is at its trustline limit, so a payee with no trustline or a deauthorized balance is held without a transfer |
| 24 | After every `withdrawn`, `owner_funded + backer_funded - withdrawn - allocated >= backer_funded`, computed from the pool's fields rather than through `withdrawable`. Three in four withdrawals ask for a part of what the owner may take, the rest for a part of all unallocated money |
| 25 | A pool's `withdrawn` changes only in a call that found no settlement pending on it |

Not checked here: the storage half of 20 (the disjointness tests in `storage.rs` hold the key names), 22 (no upgrade is proposed; `upgrade.rs` holds it), and the renewal half of 17 (no stop renews without an upgrade; `stop.rs` holds it). 21 is checked through events only: a call to another contract that emits nothing would pass.

`cargo test` runs 256 cases in about 6 seconds. `PROPTEST_CASES=10000 cargo test props` is the heavier run (about 4 minutes; 3,000 cases took 68 seconds). The dev profile builds dependencies at `opt-level = 2`, which makes the run about ten times faster; the contract under test still builds unoptimised and the Wasm uses the release profile. The checker was proved against seeded bugs: dropping the Resolver guard, executing one second early, refunding all unallocated money, a fee rounded up, a claim that leaves money held, a manager allocation not counted and a refund paid twice each fail it.

## 7. CI checks

The repository has no remote yet, so nothing runs in CI. Each check runs locally today:

- Disjointness: `storage::pool_keys_share_only_admin_with_events_v1_8_0` and `storage::pool_event_topics_are_disjoint_from_events_v1_8_0` compare `PoolKey` variant names and every event topic against the lists in spec section 16, allowing only `Admin` and the `LegacyKey::Version` presence check.
- The event table: `events::the_spec_event_table_matches_every_event` fails unless spec section 10 matches the contract's events exactly.
- No cross-contract call but the token: the property test checks every event's emitter; the scenario runner's invocation trees are still needed.
- Upgrades take only a Wasm hash, and no inherent function shares a trait function's name (GHSA-4chv): `upgrade::upgrades_install_only_wasm_and_no_entrypoint_comes_from_a_trait` reads the sources.
- The next version keeps an upgrade entrypoint: U6, on the test V2.
- One authorizer: `assert_signed_only_by` in the unit tests and invariant 18 in the property test.
- Scout 0.3.17, run by hand with `STELLAR_CLI_VERSION=30.0.1` set so the SDK builds for Wasm. On 29 Nov 2026 its six critical findings were time sums that could in principle overflow; they now saturate. On 3.2.1 (4 Dec 2026) it reports 0 critical, 24 medium and 48 enhancement, none a fault: 16 role arguments it reads as unused (each is compared with the stored role before `require_auth`, rule 3 of section 4), four local `Vec` operations it takes for storage, three `Vec` arguments it thinks unchecked (each item is checked), `init_from_events_v1` beside the constructor (section 12.3), and 48 entrypoints that write storage without an event of their own (the entrypoint's module emits one; a fee added to `FeeOwed` emitted none then, and the payout or `funded` event carried it; from 3.4.0 it emits `fee_deferred`). The 48th since 29 Nov is 3.1.0's `decline_settlement_request`, which emits `settlement_request_declined`.
- OpenZeppelin's `soroban-scanner` 0.0.2 (`soroban-security-detectors-sdk` at f3888e0), run by hand on 3.2.1 (4 Dec 2026) over the crate without `tests`, `testutils` and `upgrade_test`. Of its five detectors, two fire and both are false: `contract-without-functions` on `PoolContract`, which it reports for any contract whose functions sit in a `#[contractimpl]` block, and `file-without-no-std` on the 25 module files (`#![no_std]` belongs at the crate root, and `lib.rs` has it). `contract-can-panic`, `extend-ttl-with-max-ttl` and `temporary-storage-value-used-as-condition` report nothing. This release of the scanner needed two local patches to finish (SDK 30's own tests hold an invalid UTF-8 byte string that crashes it, and it recursed without end when an entrypoint calls a module function of the same name), and it doesn't follow calls into modules, so a search of the source stands in for those two detectors: there is no `panic!`, `assert!`, `unreachable!`, `unwrap` or `expect`, no temporary storage, and the only `extend_ttl` calls, in `storage.rs`, extend to `max_ttl()` as section 5.4 of the spec requires.
- Limits, measured on testnet on 4 Dec 2026 with the 3.2.1 release Wasm, whose per-transaction limits equal mainnet's: `award` batches of 18 `pay_now` items to G, M, C, W and mixed payees, to G payees with no trustline (held) and unpaid, all sent and landed. The largest used 18.1M instructions (400M allowed), 60 footprint entries (400), 38 written entries (200), 36 classic entries read (200), 14,424 write bytes (132,096), a 15,268-byte transaction (132,096) and 10,728 event bytes (16,384, with M payees and a three-letter asset code; the unit test's worst case is 15,720). Events stay the binding limit, so `MAX_BATCH` 18 holds.
- Testnet marking, by hand, since the unit suite runs on the mainnet build only: `stellar contract build --locked --package boundless-pool --features testnet`, then `stellar contract info meta` on that Wasm shows `network` `testnet` and the `bldopt` entries `--locked` and `--features=testnet`, each matching SEP-58's `^--[A-Za-z][A-Za-z0-9_-]*(=.+)?$`, and on the mainnet build one `bldopt`, `--locked`, and no `network`. On 6 Dec 2026, with stellar CLI 30.0.1, both read so, and the mainnet Wasm a local `stellar contract build --locked` made before and after the marking was byte for byte the same.
- `scripts/reproducible-build.sh` builds the Wasm in a pinned image and prints its hash; `.github/workflows/release.yml` attests it (SEP-55) for each `v*.*.*` tag. `actionlint` 1.7.12 passes it.
- `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings` (and with `--features testnet`), `cargo test --locked`, and `scripts/replay.sh`.

## 8. Exit criteria

- Every scenario, the address matrix and the replay pass on the release build, on testnet, and on the pilot instance where mainnet allows.
- The property suite runs clean at the agreed number of cases.
- Event-byte measurements confirm `MAX_BATCH`.
- The spec and this suite are reviewed and signed off before a release goes to mainnet.

## 9. Coverage

As of 3 Dec 2026:

- Scenarios (section 3): 96 of 97 have a test. Q7 (a frozen entry) has none. U6 and the upgrade half of B9 run in the replay, on the test V2.
- Address matrix (section 4): every row has a test.
- Replay (section 5): all 14 run on the release Wasm, against the stand-ins listed there; R1 also runs in `cargo test`.
- Properties (section 6): invariants 1 to 21 and 23 to 25 are checked after every call, with the gaps listed there; 22 is held by unit tests.
- Unit tests mock all auths and assert the recorded authorization of each signed call, rather than running with recorded auths alone as section 2 asks of the scenario suite.
