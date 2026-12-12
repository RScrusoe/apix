#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
rev=f73f72cdc563534e4f7de9f5a79bed007ac42384
[ -d "$root/rune/.git" ] || git clone -q https://github.com/anomalyco/rune.git "$root/rune"
[ "$(git -C "$root/rune" rev-parse HEAD)" = "$rev" ] || git -C "$root/rune" checkout -q "$rev"
for patch in "$root"/patches/*.patch; do
    git -C "$root/rune" apply --reverse --check "$patch" 2>/dev/null && continue
    git -C "$root/rune" apply "$patch"
done
