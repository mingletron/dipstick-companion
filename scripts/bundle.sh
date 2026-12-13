#!/usr/bin/env bash
# Build "DipStick Companion.app" in dist/ (an unsigned bundle, for your own Mac).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release
APP="dist/DipStick Companion.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/dipstick-companion "$APP/Contents/MacOS/"
VERSION=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="dipstick-companion"))')
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>DipStick Companion</string>
  <key>CFBundleDisplayName</key><string>DipStick Companion</string>
  <key>CFBundleIdentifier</key><string>org.dipstick.companion</string>
  <key>CFBundleExecutable</key><string>dipstick-companion</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
codesign --force --sign - "$APP" 2>/dev/null || true   # ad-hoc, so Apple silicon will run it
echo "Built $APP"
