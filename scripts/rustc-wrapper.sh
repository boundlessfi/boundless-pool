#!/bin/sh
# RUSTC_WRAPPER for scripts/reproducible-build.sh. It replaces the -C metadata
# cargo passes to rustc with one that does not depend on the build host, so
# amd64 and arm64 build the same Wasm.
#
# Cargo mixes the metadata of every dependency into a crate's metadata, and
# proc-macros and build scripts are built for the host: their metadata covers
# the host line of `rustc -vV` and host-only dependencies (cpufeatures pulls in
# libc only on aarch64). Through soroban-sdk-macros that reaches the contract,
# changes the symbol hashes rustc orders functions by, and so the function
# order in the Wasm. The replacement hashes the package name and version, the
# crate name and type, the features and the --target, which are the same on
# every host.
set -eu
rustc=$1
shift

key="${CARGO_PKG_NAME:-}@${CARGO_PKG_VERSION:-}"
prev=
for arg do
  case $prev in --crate-name | --crate-type | --target) key="$key $prev=$arg" ;; esac
  case $prev$arg in --cfgfeature=*) key="$key --cfg=$arg" ;; esac
  case $arg in --crate-name=* | --crate-type=* | --target=* | --cfg=feature=*) key="$key $arg" ;; esac
  prev=$arg
done
meta=$(printf '%s' "$key" | sha256sum | cut -c 1-16)

prev=
for arg do
  shift
  if [ "$prev" = -C ]; then
    case $arg in metadata=*) arg=metadata=$meta ;; esac
  fi
  case $arg in -Cmetadata=*) arg=-Cmetadata=$meta ;; esac
  set -- "$@" "$arg"
  prev=$arg
done
exec "$rustc" "$@"
