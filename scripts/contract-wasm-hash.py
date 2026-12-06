#!/usr/bin/env python3
"""Prints the Wasm hash a contract runs, read from its instance entry over Stellar RPC.

    scripts/contract-wasm-hash.py <contract-id> <rpc-url> [<rpc-url> ...]

Tries each RPC in turn until one answers. Standard library only.
"""
import base64
import json
import struct
import sys
import urllib.request

LEDGER_ENTRY_CONTRACT_DATA = 6
SC_ADDRESS_CONTRACT = 1
SCV_CONTRACT_INSTANCE = 19
SCV_LEDGER_KEY_CONTRACT_INSTANCE = 20
PERSISTENT = 1
EXECUTABLE_WASM = 0


def u32(value: int) -> bytes:
    return struct.pack(">I", value)


def contract_id(strkey: str) -> bytes:
    raw = base64.b32decode(strkey)
    if len(raw) != 35 or raw[0] != 2 << 3:
        sys.exit(f"not a contract id: {strkey}")
    return raw[1:33]


def wasm_hash(entry: bytes, cid: bytes) -> str:
    # LedgerEntryData: CONTRACT_DATA, ext v0, contract address, instance key,
    # persistent, then the instance value whose executable is a Wasm hash.
    expected = (
        u32(LEDGER_ENTRY_CONTRACT_DATA) + u32(0) + u32(SC_ADDRESS_CONTRACT) + cid
        + u32(SCV_LEDGER_KEY_CONTRACT_INSTANCE) + u32(PERSISTENT)
        + u32(SCV_CONTRACT_INSTANCE) + u32(EXECUTABLE_WASM)
    )
    if entry[: len(expected)] != expected or len(entry) < len(expected) + 32:
        sys.exit("the instance entry is not a Wasm contract instance")
    return entry[len(expected) : len(expected) + 32].hex()


def main() -> None:
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    cid = contract_id(sys.argv[1])
    key = (
        u32(LEDGER_ENTRY_CONTRACT_DATA) + u32(SC_ADDRESS_CONTRACT) + cid
        + u32(SCV_LEDGER_KEY_CONTRACT_INSTANCE) + u32(PERSISTENT)
    )
    body = json.dumps({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "getLedgerEntries",
        "params": {"keys": [base64.b64encode(key).decode()]},
    }).encode()
    for url in sys.argv[2:]:
        request = urllib.request.Request(
            url, data=body, headers={"Content-Type": "application/json", "User-Agent": "contract-wasm-hash"}
        )
        try:
            with urllib.request.urlopen(request, timeout=20) as response:
                entries = json.load(response)["result"]["entries"]
        except Exception as error:  # try the next RPC
            print(f"{url}: {error}", file=sys.stderr)
            continue
        if len(entries) != 1:
            sys.exit(f"{sys.argv[1]} has no instance entry")
        print(wasm_hash(base64.b64decode(entries[0]["xdr"]), cid))
        return
    sys.exit("no RPC answered")


if __name__ == "__main__":
    main()
