#!/bin/sh
# Compare two render-scenes.sh output directories, PNG by PNG.
# Usage: sh scripts/diff-scenes.sh <before> <after>
set -u

if [ "$#" -ne 2 ]; then
    echo "usage: sh scripts/diff-scenes.sh <before> <after>" >&2
    exit 2
fi

before=$1
after=$2
for dir in "$before" "$after"; do
    if [ ! -d "$dir" ]; then
        echo "not a directory: $dir" >&2
        exit 2
    fi
done

has_compare=0
if command -v compare >/dev/null 2>&1; then
    has_compare=1
fi

changed=0
added=0
removed=0

for a in "$before"/*.png; do
    [ -e "$a" ] || continue
    name=$(basename "$a")
    b="$after/$name"
    if [ ! -e "$b" ]; then
        echo "REMOVED $name"
        removed=$((removed + 1))
    elif cmp -s "$a" "$b"; then
        continue
    else
        pixels=""
        if [ "$has_compare" -eq 1 ]; then
            pixels=$(compare -metric AE "$a" "$b" null: 2>&1)
            pixels=" ($pixels px)"
        fi
        echo "CHANGED $name$pixels"
        changed=$((changed + 1))
    fi
done

for b in "$after"/*.png; do
    [ -e "$b" ] || continue
    name=$(basename "$b")
    if [ ! -e "$before/$name" ]; then
        echo "ADDED $name"
        added=$((added + 1))
    fi
done

echo "$changed changed, $added added, $removed removed"
