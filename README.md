# boundless-pool

The Soroban escrow contract that holds and pays out program funds on [Boundless](https://www.boundlessfi.xyz): hackathon prizes, bounties, grants and crowdfunding.

Each program gets its own pool. Funders deposit into it, the owner awards recipients, and every payment follows the pool's terms. Refunds, settlements and a long stop make sure money in a pool always has a way out.

| | |
|---|---|
| Version | 3.4.0 |
| Testnet | [`CAG37NQNP6RY7X5PFTZQWAVTJN4FF4QWXZABOIL546VLGKE264GHZF6G`](https://stellar.expert/explorer/testnet/contract/CAG37NQNP6RY7X5PFTZQWAVTJN4FF4QWXZABOIL546VLGKE264GHZF6G), running 3.4.0 (the `testnet` feature build) |
| Mainnet | Not yet deployed. It ships as an in-place upgrade of [`CCFVEGOQJEM47LRAJU2LHEK4KTL5VYN7AOGZ2HH2GNHAMXTILNMMJGQZ`](https://stellar.expert/explorer/public/contract/CCFVEGOQJEM47LRAJU2LHEK4KTL5VYN7AOGZ2HH2GNHAMXTILNMMJGQZ), which runs the events contract 1.8.0 today. |
| Audit | Not audited |

## Documentation

- [Specification](docs/SPEC.md): roles, storage, entrypoints, events, invariants and the upgrade path
- [Test plan](docs/TEST-PLAN.md): scenarios, the address matrix, property tests and the upgrade replay
- [Changelog](CHANGELOG.md)

## Requirements

- Rust 1.93.0 with the `wasm32v1-none` target, pinned in `rust-toolchain.toml`
- [Stellar CLI](https://developers.stellar.org/docs/tools/cli) 30 or later
- Docker, for reproducible builds

## Build

```bash
stellar contract build --locked
```

## Test

```bash
cargo test --locked
PROPTEST_CASES=10000 cargo test --locked props
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
```

`scripts/replay.sh` replays the upgrade from the mainnet events contract (1.8.0) to this contract on a protocol 30 host, using the fixtures in `contracts/replay/fixtures`.

## Verified builds

Releases are built in a pinned Linux image and attested on GitHub (SEP-55), so the Wasm on chain can be traced to a commit in this repository.

```bash
scripts/reproducible-build.sh [commit]
```

Pushing a `vX.Y.Z` tag runs `.github/workflows/release.yml`, which builds, attests and publishes the release.

## Branches

- `testnet` is what runs on Stellar testnet. It is the default branch, and changes land on it by pull request.
- `mainnet` is what runs on mainnet. A release moves from `testnet` to `mainnet` by pull request when it is upgraded on mainnet.

## Security

Please report vulnerabilities privately. See [SECURITY.md](SECURITY.md).

## License

[MIT](LICENSE)
