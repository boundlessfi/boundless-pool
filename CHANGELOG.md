# Changelog

All notable changes to this contract. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/). Each version is an in-place upgrade at the same address; storage keys are only ever added.

## 3.5.0 - 2026-12-26

### Changed

- The shortest upgrade timelock is 2 days, down from 7, so one 72-hour stop covers the whole wait for a fix. The longest is still 30 days, and an instance keeps the timelock it has until the admin changes it.
- After a stop ends, a new one waits at least 7 days, or the timelock if that is longer. It was the timelock alone.
- Replacing a guardian takes at least 7 days, or the timelock if that is longer, so a stop can't hide the change. The first guardian still waits the timelock.

## 3.4.0 - 2026-12-06

### Added

- A guardian, set by the admin after the timelock, that can cancel a pending upgrade, admin change or Resolver change, and lift a stop. It cannot move money or change configuration.
- `expire_settlement`: anyone can expire a settlement that was not executed within 30 days of becoming executable.
- A `fee_deferred` event when a fee is kept for the fee account instead of paid to it.
- Testnet builds carry `network` = `testnet` and a second `bldopt`, `--features=testnet`, in their meta.

### Changed

- A new admin can accept only after the timelock, and a Resolver change takes effect 48 hours after `set_resolver`.
- A stop can be renewed only while a guardian is in force.
- A settlement executes only within 30 days of its `executable_at`.
- `create_pool` refuses a `settle_by` more than three years ahead, and the Resolver can extend `settle_by` by at most a year past the original date, and not during a stop.
- Registering a token checks its issuer against the token's name.
- Refunds, the cancel residual and fees ask the token first whether the receiver can be paid, as payouts already did; one that can't be paid is held, kept open or deferred.
- Award ids whose first byte is `0xFF` are reserved for settlements.
- An upgrade back to events 1.8.0's Wasm is refused once the contract has been funded.
- The release Wasm is the same whether it is built on amd64 or arm64, and a release fails if the two differ. Releases up to 3.3.0 rebuild only with the build script at their own tag.
- The guardian can lift a stop only once the admin has renewed it; the admin's first stop of an incident runs its course.
- In a goal pool, `release` is refused while a settlement is pending.
- Applying an upgrade first writes a Resolver or guardian change that has taken effect into the `Resolver` or `Guardian` key.
- `extend_settle_by` is refused, for the owner and the Resolver, from the pool's long stop.
- The address a Resolver change names is a refused payee from `set_resolver`, not only once the change is in force.
- Testnet builds also refuse an upgrade to events 2.1.0's Wasm once the contract has been funded.

## 3.3.0 - 2026-12-05

### Added

- An owner can create a pool at a fee above the default, up to the contract's cap.

## 3.2.1 - 2026-12-03

### Fixed

- `withdraw` is refused while a settlement is pending.

## 3.2.0 - 2026-12-03

### Added

- `withdraw` can take what backers could not be refunded.

## 3.1.0 - 2026-12-01

### Added

- The Resolver can decline an owner's settlement request.

### Fixed

- The contract asks the token before each payout and holds a payment the token would refuse, instead of failing the batch.

## 3.0.0 - 2026-11-30

### Added

- First version of pool v1: pools with their own terms and windows, funding, batched awards and releases with due schedules, payment requests and disputes, refunds, cancel, settlements by the Resolver, pause and a time-limited stop, and timelocked upgrades.
- In-place upgrade from the events contract (1.8.0) through `init_from_events_v1`.
- Reproducible builds and SEP-55 release attestation.
