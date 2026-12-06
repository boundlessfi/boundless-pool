# Security policy

boundless-pool holds funds, so we take reports seriously and thank everyone who sends one.

## Reporting a vulnerability

Report it privately through GitHub: open the repository's **Security** tab and choose **Report a vulnerability**. Please don't open a public issue or pull request for it.

Include what you can of:

- the affected entrypoint, file or commit
- the impact, such as funds lost, locked or paid to the wrong party
- steps or a test that reproduces it

We will confirm we received it, keep you informed while we work on it, and credit you when the fix is published unless you ask us not to.

## Scope

In scope: the contract in `contracts/pool` at the commits on `testnet` and `mainnet`, and the build and verification scripts.

Out of scope: the replay and test harnesses, issues that need a compromised admin or Resolver key, and behaviour the [specification](docs/SPEC.md) documents as intended.

## Supported versions

The latest release on each network. Older releases are not patched; fixes ship as a new version through the contract's timelocked upgrade.
