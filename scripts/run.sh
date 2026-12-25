#!/bin/sh
set -eu

project_root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
app_bundle="$project_root/.build/apix.app"
contents="$app_bundle/Contents"
app_executable="$contents/MacOS/apix"
bundle_id="dev.apix.app"
binary="$project_root/target/release/apix"
mode=${1:-reopen}

open_existing() {
    if [ ! -x "$app_executable" ]; then
        echo "No built apix.app found. Run 'make reopen' once to build it." >&2
        exit 1
    fi
    open -n "$app_bundle"
}

close_previous() {
    # Ask LaunchServices to quit this exact bundle; never signal by a broad process name.
    osascript -e "tell application id \"$bundle_id\" to quit" >/dev/null 2>&1 || true
    attempt=0
    while [ "$(osascript -e "tell application id \"$bundle_id\" to get running" 2>/dev/null || true)" = "true" ]; do
        attempt=$((attempt + 1))
        if [ "$attempt" -eq 30 ]; then
            # A stuck instance: signal only processes running this exact executable path.
            pkill -f "$app_executable" 2>/dev/null || true
        fi
        if [ "$attempt" -ge 80 ]; then
            echo "apix.app did not quit after the close request." >&2
            exit 1
        fi
        sleep 0.1
    done
}

rebuild() {
    cd "$project_root"
    sh "$project_root/scripts/prepare-rune.sh"
    # Release binaries are published, so keep local paths out of panic messages.
    RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/home --remap-path-prefix=$project_root=/src" \
        cargo build --locked --release -p apix

    mkdir -p "$contents/MacOS"
    cp "$binary" "$app_executable"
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
    chmod 755 "$app_executable"
    codesign --force --sign - "$app_bundle" >/dev/null 2>&1
}

case "$mode" in
    open)
        open_existing
        ;;
    reopen)
        close_previous
        rebuild
        open_existing
        ;;
    package)
        rebuild
        ditto -c -k --keepParent "$app_bundle" "$project_root/.build/apix-macos-arm64.zip"
        ;;
    *)
        echo "Usage: $0 [open|reopen|package]" >&2
        exit 2
        ;;
esac
