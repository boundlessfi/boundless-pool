# Contributing

Thanks for helping. This contract holds funds, so every change is held to the specification and the test plan. Everyone who takes part follows the [code of conduct](CODE_OF_CONDUCT.md).

## Before you start

- Open an issue first for anything beyond a small fix, so the design can be agreed before code.
- Read [docs/SPEC.md](docs/SPEC.md). A change in behaviour starts as a change to the spec, and the code follows it.
- Report security issues privately, as [SECURITY.md](SECURITY.md) describes, never in an issue.

## Making a change

1. Branch from `testnet`.
2. Keep each pull request to one change, with tests that show it. Update `docs/SPEC.md`, `docs/TEST-PLAN.md` and `CHANGELOG.md` when behaviour changes.
3. Start every new Rust file with `// SPDX-License-Identifier: MIT`.
4. Run the checks before you push:

   ```bash
   cargo fmt --all -- --check
   cargo clippy --locked --all-targets -- -D warnings
   cargo test --locked
   ```

5. Open the pull request against `testnet`. CI runs the same checks, and a maintainer reviews it.

Commit messages use a short type prefix and an imperative summary, for example `fix: refuse withdraw while a settlement is pending`. The types in use are `feat`, `fix`, `test`, `docs` and `build`.

## Releases

Maintainers bump the version, tag `vX.Y.Z` on `testnet` and upgrade testnet. A release reaches `mainnet` by pull request once it has been upgraded on mainnet.

## License

By contributing, you agree that your contributions are licensed under the [MIT License](LICENSE).
