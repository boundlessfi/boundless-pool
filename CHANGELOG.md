# Changelog

All notable changes to this contract. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/). Each version is an in-place upgrade at the same address; storage keys are only ever added.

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
