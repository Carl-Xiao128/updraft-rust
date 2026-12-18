#!/bin/sh
# Builds dist/Updraft Rust.app (the side panel) and signs it with the local certificate when
# there is one (packaging/make_signing_identity.sh in the checkout makes it). It has its own name
# and identifier, so it sits next to the Python version's Updraft.app and macOS keeps their
# permissions apart. Run from the repository root with sh packaging/build_mac.sh.
set -eu
cd "$(dirname "$0")/.."
NAME="${UPDRAFT_SIGN_IDENTITY:-Updraft Local Signing}"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# Rust is often installed where a plain terminal does not look: Homebrew's rustup, or ~/.cargo.
if ! command -v cargo >/dev/null 2>&1; then
    for dir in /opt/homebrew/opt/rustup/bin /usr/local/opt/rustup/bin "$HOME/.cargo/bin"; do
        if [ -x "$dir/cargo" ]; then PATH="$dir:$PATH"; export PATH; break; fi
    done
fi
command -v cargo >/dev/null 2>&1 || { echo "cargo was not found: install Rust (brew install rustup, then rustup default stable)" >&2; exit 1; }
cargo build --release -p updraft-app -p updraft-cli
APP="dist/Updraft Rust.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/updraft-app "$APP/Contents/MacOS/updraft-app"
cp target/release/updraft-rs "$APP/Contents/MacOS/updraft-rs"
cp packaging/icons/updraft.icns "$APP/Contents/Resources/updraft.icns"
cp LICENSE "$APP/Contents/Resources/LICENSE"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Updraft Rust</string>
    <key>CFBundleDisplayName</key><string>Updraft Rust</string>
    <key>CFBundleIdentifier</key><string>app.updraft.UpdraftRust</string>
    <key>CFBundleExecutable</key><string>updraft-app</string>
    <key>CFBundleIconFile</key><string>updraft.icns</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleVersion</key><string>$VERSION</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>LSMinimumSystemVersion</key><string>12.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSMicrophoneUsageDescription</key><string>Updraft listens when you hold the talk key, and the whole time Live is on.</string>
</dict>
</plist>
PLIST
plutil -lint "$APP/Contents/Info.plist" >/dev/null
if security find-certificate -c "$NAME" >/dev/null 2>&1; then
    codesign --force --deep --sign "$NAME" "$APP"
    codesign --verify --deep --strict "$APP"
    echo "signed with: $NAME"
else
    codesign --force --deep --sign - "$APP"      # ad hoc: runs here, but macOS asks for the permissions again after each build
    echo "signed ad hoc: no certificate named '$NAME' (sh packaging/make_signing_identity.sh makes one)"
fi
echo "built: $(pwd)/$APP ($(du -sh "$APP" | cut -f1))"
