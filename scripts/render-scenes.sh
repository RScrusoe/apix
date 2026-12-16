#!/bin/sh
# Render every scene at both sizes and both themes, as PNG + element tree JSON.
# Usage: sh scripts/render-scenes.sh <outdir>
set -u

if [ "$#" -ne 1 ]; then
    echo "usage: sh scripts/render-scenes.sh <outdir>" >&2
    exit 2
fi

cd "$(dirname "$0")/.." || exit 1
out=$1
mkdir -p "$out" || exit 1

cargo build -p apix || exit 1

scenes=$(grep -oE '\("[a-z0-9-]+", scenes::' app/src/main.rs | cut -d'"' -f2)

rendered=0
failed=0
while IFS= read -r scene; do
    [ -n "$scene" ] || continue
    for size in 1280x820 900x620; do
        for theme in dark light; do
            name="$scene-$size-$theme"
            if target/debug/apix --scene "$scene" --chrome --size "$size" --theme "$theme" \
                --snap "$out/$name.png" --tree "$out/$name.json" >/dev/null; then
                rendered=$((rendered + 1))
            else
                echo "FAILED $name" >&2
                failed=$((failed + 1))
            fi
        done
    done
done <<EOF
$scenes
EOF

echo "rendered $rendered PNGs to $out"
[ "$failed" -eq 0 ] || exit 1
