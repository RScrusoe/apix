# apix

```sh
curl -fsSLo /tmp/apix-macos-arm64.zip https://github.com/RScrusoe/apix/releases/latest/download/apix-macos-arm64.zip && ditto -xk /tmp/apix-macos-arm64.zip /Applications && open /Applications/apix.app
```

A native macOS API client — a Postman alternative written in Rust on the [Rune](https://github.com/anomalyco/rune) UI framework. Built for speed and keyboard-first use: collections, environments, request tabs, curl paste, Postman import, response folding and find, and an AI assistant panel.

## Install

Run the command above, or download the latest `apix-macos-arm64.zip` from [Releases](https://github.com/RScrusoe/apix/releases), unzip it, and drag `apix.app` into `/Applications`.

The app is ad-hoc signed and not notarized, so Gatekeeper asks the first time: right-click the app and choose **Open** (or run `xattr -cr /Applications/apix.app`).

Requires an Apple Silicon Mac on macOS 15 or newer.

## Build and run

```sh
sh scripts/prepare-rune.sh   # first time: clone the pinned Rune checkout and apply patches/
make run      # build the release bundle and launch it
make reopen   # close the running app, rebuild, relaunch
make open     # launch the last build without rebuilding
```

The bundle is written to `.build/apix.app`. `make package` builds the release zip without launching the app.

## Test

```sh
make check    # fmt, clippy with -D warnings, and the whole test suite
```

The suite covers the engine crates, the UI state, headless end-to-end flows, and element-tree snapshots. UI scenes can be rendered to PNG and JSON without opening the app:

```sh
cargo run -p apix -- --scene success --chrome --snap /tmp/apix-out/success.png --tree /tmp/apix-out/success.json
```

## Requirements

- Apple Silicon Mac, macOS 15+
- Rust stable with `rustfmt` and `clippy`

## License

[MIT](LICENSE)
