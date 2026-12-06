#!/usr/bin/env bash
# Replays the in-place upgrade of the mainnet events contract to pool v1 on a
# protocol 30 host (TEST-PLAN section 5). Checks the fixtures against their
# manifest, builds the release Wasm and runs the replay.
#
#   scripts/replay.sh
#
# POOL_WASM replays another build of the release Wasm, such as the output of
# scripts/reproducible-build.sh, instead of building one. The test V2 of U6 is
# always built from this tree, with --features upgrade-test, in its own target
# directory so it never overwrites the release Wasm.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FIXTURES="$ROOT/contracts/replay/fixtures"
MANIFEST="$FIXTURES/manifest.json"

hash_file() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    else
        shasum -a 256 "$1" | awk '{print $1}'
    fi
}

check_hash() {
    local file="$1" expected="$2" actual
    actual="$(hash_file "$file")"
    if [ "$actual" != "$expected" ]; then
        echo "hash mismatch for $file" >&2
        echo "expected: $expected" >&2
        echo "actual:   $actual" >&2
        exit 1
    fi
}

command -v jq >/dev/null 2>&1 || {
    echo "jq is required" >&2
    exit 1
}
stellar --version | head -n 1 | grep -Eq '^stellar (3[0-9]|[4-9][0-9])\.' || {
    echo "stellar CLI 30 or later is required" >&2
    exit 1
}

while IFS=$'\t' read -r file expected version; do
    check_hash "$FIXTURES/$file" "$expected"
    actual="$(
        stellar -q contract info meta --wasm "$FIXTURES/$file" --output json |
            jq -er '.[] | select(.sc_meta_v0.key == "version") | .sc_meta_v0.val'
    )"
    if [ "$actual" != "$version" ]; then
        echo "contractmeta version of $file is $actual, not $version" >&2
        exit 1
    fi
done < <(jq -r '.wasm[] | [.file, .sha256, .contractmeta_version] | @tsv' "$MANIFEST")

snapshot="$FIXTURES/$(jq -r '.snapshot.file' "$MANIFEST")"
check_hash "$snapshot" "$(jq -r '.snapshot.sha256' "$MANIFEST")"
jq -e --slurpfile manifest "$MANIFEST" '
    $manifest[0].snapshot as $s
    | .sequence_number == $s.ledger
    and .timestamp == $s.timestamp
    and .protocol_version == $s.protocol
    and .network_id == $s.network_id
    and (.ledger_entries | length > 0)
    and (.ledger_entries | all(
        .live_until == 4294967295
        and (.entry.data.contract_data.contract == $s.events_contract
            or .entry.data.contract_data.contract == $s.profile_contract)
    ))
    and ([.ledger_entries[]
        | select(.entry.data.contract_data.key == "ledger_key_contract_instance")]
        | length == 2)
' "$snapshot" >/dev/null || {
    echo "the snapshot's provenance or selection does not match the manifest" >&2
    exit 1
}

cd "$ROOT"
if [ -z "${POOL_WASM:-}" ]; then
    stellar contract build --locked
    POOL_WASM="$ROOT/target/wasm32v1-none/release/boundless_pool.wasm"
fi
POOL_WASM="$(cd "$(dirname "$POOL_WASM")" && pwd)/$(basename "$POOL_WASM")"
CARGO_TARGET_DIR="$ROOT/target/upgrade-test" stellar contract build --locked --features upgrade-test
POOL_NEXT_WASM="$ROOT/target/upgrade-test/wasm32v1-none/release/boundless_pool.wasm"
export POOL_WASM POOL_NEXT_WASM
echo "replaying $POOL_WASM ($(hash_file "$POOL_WASM"))"
cargo test --locked -p boundless-pool-replay -- --include-ignored
