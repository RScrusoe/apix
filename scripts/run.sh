#!/bin/sh
set -eu

project_root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
app_bundle="$project_root/.build/apix.app"
contents="$app_bundle/Contents"
bundle_id="dev.apix.app"
binary="$project_root/target/release/apix"

# Ask LaunchServices to quit this exact bundle; never signal processes by a broad name.
osascript -e "tell application id \"$bundle_id\" to quit" >/dev/null 2>&1 || true

cd "$project_root"
cargo build --release -p apix

mkdir -p "$contents/MacOS"
cp "$binary" "$contents/MacOS/apix"
cat > "$contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleExecutable</key>
	<string>apix</string>
	<key>CFBundleIdentifier</key>
	<string>dev.apix.app</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>apix</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>0.1.0</string>
	<key>CFBundleVersion</key>
	<string>1</string>
	<key>LSMinimumSystemVersion</key>
	<string>13.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSPrincipalClass</key>
	<string>NSApplication</string>
</dict>
</plist>
PLIST

open -n "$app_bundle"
