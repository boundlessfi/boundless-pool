#!/bin/sh
# Builds the release Wasm of a commit (default HEAD) in a pinned Linux image
# and prints the sha256 of the source archive and of the Wasm. Both land in
# target/reproducible.
set -eu

commit=${1:-HEAD}
# amd64 is the attested build; arm64 only cross-checks it
platform=${BUILD_PLATFORM:-linux/amd64}
case $platform in
  linux/amd64) base=sha256:5c5066e3f3bdd22a5cec7ba22ef0ee6e0bf6eaf63b65b63c9bf25f6f69a5e26a ;;
  linux/arm64) base=sha256:9a94ba32757132618f161731e0b93b8bbd5a34c10f256a1d883ca50ff4f422f2 ;;
  *) echo "unsupported BUILD_PLATFORM $platform" >&2; exit 1 ;;
esac
image=boundless-pool-build:stellar-30.0.1-rust-1.93.0
repo=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

docker build --quiet --platform "$platform" --build-arg "BASE=$base" --tag "$image" -f - "$repo/scripts" >/dev/null <<'DOCKERFILE'
ARG BASE
FROM docker.io/library/rust:1.93.0-slim-bookworm@${BASE}
RUN apt-get update \
 && apt-get install -y --no-install-recommends g++ pkg-config libdbus-1-dev libudev-dev \
 && rm -rf /var/lib/apt/lists/* \
 && rustup target add wasm32v1-none \
 && cargo install --locked --jobs 2 stellar-cli --version 30.0.1 \
 && rm -rf /usr/local/cargo/registry
# the same Wasm on amd64 and arm64, see scripts/rustc-wrapper.sh
COPY rustc-wrapper.sh /usr/local/bin/rustc-wrapper
ENV RUSTC_WRAPPER=/usr/local/bin/rustc-wrapper
WORKDIR /source
ENTRYPOINT ["stellar"]
DOCKERFILE

git -C "$repo" archive --format=tar --prefix=boundless-pool/ "$commit" >"$work/source.tar"
tar -x -C "$work" -f "$work/source.tar"
docker run --rm --platform "$platform" --user "$(id -u):$(id -g)" -e HOME=/tmp -e CARGO_HOME=/tmp/cargo \
  -e RUSTUP_TOOLCHAIN=1.93.0 -v "$work/boundless-pool:/source" "$image" contract build --locked >&2
docker run --rm --platform "$platform" --entrypoint sha256sum -v "$work:/work" -w /work "$image" \
  source.tar boundless-pool/target/wasm32v1-none/release/boundless_pool.wasm
mkdir -p "$repo/target/reproducible"
cp "$work/boundless-pool/target/wasm32v1-none/release/boundless_pool.wasm" "$repo/target/reproducible/"
cp "$work/source.tar" "$repo/target/reproducible/boundless-pool-source.tar"
