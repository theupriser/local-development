#!/bin/sh
# Builds the release binaries with zig (no native toolchains needed): Linux (glibc 2.17+), Windows, macOS arm64.
# Runs inside the ghcr.io/rust-cross/cargo-zigbuild image, started by package.sh.
set -e
ROOT=$(cd "$(dirname "$0")/.." && pwd)
export CARGO_TARGET_DIR="$ROOT/target-cross"
# files made here stay owned by the person who started the build (local docker runs as root)
trap 'if [ -n "$HOST_UID" ]; then chown -R "$HOST_UID:${HOST_GID:-$HOST_UID}" "$CARGO_TARGET_DIR" 2>/dev/null || true; fi' EXIT
rustup toolchain install stable --profile minimal >/dev/null 2>&1; rustup default stable >/dev/null 2>&1
cd "$ROOT"
for t in ${TARGETS:-x86_64-unknown-linux-gnu x86_64-pc-windows-gnu aarch64-apple-darwin}; do
  echo "=== $t"
  rustup target add "$t" >/dev/null 2>&1
  if [ "$t" = x86_64-unknown-linux-gnu ]; then spec="$t.2.17"; else spec="$t"; fi
  cargo zigbuild --profile dist --target "$spec"
done
