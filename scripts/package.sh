#!/usr/bin/env bash
# Builds all release packages into dist/ on your machine:
#   local-development_<ver>_amd64.deb | local-development-<ver>-1-x86_64.pkg.tar.zst
#   local-development-<ver>-macos-arm64.zip | local-development-<ver>-windows-x86_64.exe
# Usage: scripts/package.sh [linux]   (no argument: all four; `linux`: only the .deb and the pacman package)
# Needs: docker, makepkg (Arch). Uses at most 8 CPUs at low priority. Icons are committed (scripts/make_icons.py renews them).
set -euo pipefail
cd "$(dirname "$0")/.."
IMG=ghcr.io/rust-cross/cargo-zigbuild
RUN=(nice -n 10 docker run --rm --cpus 8 -e CARGO_BUILD_JOBS=8 -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" -v "$PWD":/io -w /io -v cargo-cross-cache:/usr/local/cargo/registry "$IMG")
if [ "${1:-all}" = linux ]; then
  # Linux only: .deb + pacman package
  RUN=(nice -n 10 docker run --rm --cpus 8 -e CARGO_BUILD_JOBS=8 -e TARGETS=x86_64-unknown-linux-gnu -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" -v "$PWD":/io -w /io -v cargo-cross-cache:/usr/local/cargo/registry "$IMG")
  "${RUN[@]}" sh scripts/cross-build.sh </dev/null
  "${RUN[@]}" scripts/pack.sh deb </dev/null
  scripts/pack.sh pacman
else
  "${RUN[@]}" sh scripts/cross-build.sh </dev/null
  "${RUN[@]}" scripts/pack.sh deb macos windows </dev/null
  scripts/pack.sh pacman
fi
echo; ls -lh dist
