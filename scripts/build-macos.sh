#!/bin/sh
# Builds "dist/Local Development.app" and a disk image of it for this Mac with the local Rust toolchain.
set -e
cd "$(dirname "$0")/.."
VER=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo build --profile dist
APP="dist/Local Development.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/dist/local-development "$APP/Contents/MacOS/"
sed "s/@VERSION@/$VER/" packaging/macos/Info.plist > "$APP/Contents/Info.plist"
cp packaging/macos/AppIcon.icns "$APP/Contents/Resources/"
codesign --force --sign - "$APP"
echo "built $APP"
# disk image: the app next to a link to /Applications, to drag it onto
STAGE=target/dmg
DMG="dist/local-development-$VER-macos-$(uname -m).dmg"
rm -rf "$STAGE" "$DMG"
mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -quiet -volname "Local Development" -srcfolder "$STAGE" -format UDZO "$DMG"
echo "built $DMG"
