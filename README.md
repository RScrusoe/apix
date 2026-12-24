# apix

A native macOS API client — a Postman alternative written in Rust on the [Rune](https://github.com/anomalyco/rune) UI framework. Built for speed and keyboard-first use: HTTP requests, collections, environments, curl paste, Postman import and an AI assistant panel.

## Install

Download the latest `apix-<version>-macos-arm64.zip` from [Releases](https://github.com/RScrusoe/apix/releases), unzip it, and drag `apix.app` into `/Applications`.

The app is ad-hoc signed and not notarized, so Gatekeeper asks the first time: right-click the app and choose **Open** (or run `xattr -cr /Applications/apix.app`).

## Requirements

- Apple Silicon Mac, macOS 15 or newer
- Rust stable with `rustfmt` and `clippy`

## Build and run

```sh
sh scripts/prepare-rune.sh   # first time: clone the pinned Rune checkout and apply patches/
make run                     # build the release bundle and launch it
make reopen                  # close the running app, rebuild, relaunch
make open                    # launch the last build without rebuilding
```

The bundle is written to `.build/apix.app`.

## Test

```sh
make check    # fmt, clippy with -D warnings, and the whole test suite
```

## License

[MIT](LICENSE)
