#!/usr/bin/env bash
# Makes the packages from the binaries built by cross-build.sh:  scripts/pack.sh deb|macos|windows|pacman ...
#   deb (needs dpkg-deb), macos, windows: run in the cargo-zigbuild image.  pacman: needs makepkg (Arch image, not root).
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$PWD
VER=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
DIST=$ROOT/dist
LIN=$ROOT/target-cross/x86_64-unknown-linux-gnu/dist/local-development
mkdir -p "$DIST" "$ROOT/target"

for what in "$@"; do
  case $what in
  windows)
    cp target-cross/x86_64-pc-windows-gnu/dist/local-development.exe "$DIST/local-development-$VER-windows-x86_64.exe" ;;
  macos)
    APP="$ROOT/target/app-stage/Local Development.app"
    rm -rf "$ROOT/target/app-stage"; mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
    install -m755 target-cross/aarch64-apple-darwin/dist/local-development "$APP/Contents/MacOS/local-development"
    sed "s/@VERSION@/$VER/" packaging/macos/Info.plist > "$APP/Contents/Info.plist"
    cp packaging/macos/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
    rm -f "$DIST/local-development-$VER-macos-arm64.zip"
    python3 scripts/zipdir.py "$DIST/local-development-$VER-macos-arm64.zip" "$ROOT/target/app-stage" "Local Development.app" ;;
  deb)
    S=$ROOT/target/stage-deb; rm -rf "$S"
    install -Dm755 "$LIN" "$S/usr/bin/local-development"
    install -Dm644 packaging/linux/local-development.desktop "$S/usr/share/applications/local-development.desktop"
    install -Dm644 packaging/icons/icon-256.png "$S/usr/share/icons/hicolor/256x256/apps/local-development.png"
    install -Dm644 README.md "$S/usr/share/doc/local-development/README.md"
    install -Dm755 packaging/linux/local-development-admin "$S/usr/libexec/local-development/admin-run"
    install -Dm644 packaging/linux/local.local-development.policy "$S/usr/share/polkit-1/actions/local.local-development.policy"
    mkdir -p "$S/DEBIAN"
    cat > "$S/DEBIAN/control" <<EOF
Package: local-development
Conflicts: traefik-installer
Replaces: traefik-installer
Version: $VER
Section: devel
Priority: optional
Architecture: amd64
Depends: libc6, libxkbcommon0, libegl1 | libgl1, docker.io | docker-ce | docker-ce-cli, docker-compose-v2 | docker-compose-plugin | docker-ce-cli
Recommends: mkcert, libnss3-tools, policykit-1 | polkitd, xdg-desktop-portal
Maintainer: local-development <noreply@localhost>
Description: Local Traefik + dnsmasq dev environment installer
 Installs a local Traefik with a trusted mkcert certificate and resolves the
 dev hostnames through dnsmasq. Includes a GUI.
EOF
    dpkg-deb --root-owner-group --build "$S" "$DIST/local-development_${VER}_amd64.deb"
    [ -n "${HOST_UID:-}" ] && chown "$HOST_UID:${HOST_GID:-$HOST_UID}" "$DIST/local-development_${VER}_amd64.deb" || true ;;
  pacman)
    P=$ROOT/target/stage-pacman; rm -rf "$P"; mkdir -p "$P"
    install -m755 "$LIN" "$P/local-development"
    cp packaging/linux/local-development.desktop "$P/"
    cp packaging/icons/icon-256.png "$P/local-development.png"
    cp README.md "$P/README.md"
    cp packaging/linux/local-development-admin packaging/linux/local.local-development.policy "$P/"
    sed "s/@VERSION@/$VER/" packaging/PKGBUILD > "$P/PKGBUILD"
    (cd "$P" && PKGDEST="$DIST" makepkg -f --nodeps --skipinteg --nocheck) ;;
  *) echo "unknown package type $what" >&2; exit 1 ;;
  esac
done
# built inside docker as root: hand the files to the person who started the build
if [ -n "${HOST_UID:-}" ]; then chown -R "$HOST_UID:${HOST_GID:-$HOST_UID}" "$DIST" "$ROOT/target" 2>/dev/null || true; fi
