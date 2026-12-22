# apix

A native macOS API client — a Postman alternative written in Rust on the Rune UI framework. Built for speed and keyboard-first use: collections, environments, request tabs, curl paste, Postman import, response folding and find, and an AI assistant panel.

## Install

Download the latest `apix-<version>-macos-arm64.zip` from [Releases](https://github.com/RScrusoe/apix/releases), unzip it, and drag `apix.app` into `/Applications`.

The app is ad-hoc signed and not notarized, so Gatekeeper asks the first time: right-click the app and choose **Open** (or run `xattr -cr /Applications/apix.app`).

Requires an Apple Silicon Mac on macOS 15 or newer.

## Build and run

```sh
make run      # build the release bundle and launch it
make reopen   # close the running app, rebuild, relaunch
make open     # launch the last build without rebuilding
```

The bundle is written to `.build/apix.app`.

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

## Documentation

- [AGENTS.md](AGENTS.md) — how the project is structured and how to develop it
- [PLAN.md](PLAN.md) — roadmap
- [UI_POLISH_REPORT.md](UI_POLISH_REPORT.md) and [UI_POLISH_TASKS.md](UI_POLISH_TASKS.md) — the ongoing UI polish record
