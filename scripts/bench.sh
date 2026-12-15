#!/bin/sh
# Benchmark the current checkout: startup, idle, endpoint latency, big-body formatting and size.
# Run it before and after every feature change, on each branch you want to compare:
#   scripts/bench.sh            # benchmarks the checkout containing this script
#   scripts/bench.sh /path/to/other/checkout
set -eu

root=${1:-$(pwd)}
cd "$root"
binary="$root/target/release/apix"
runs=${RUNS:-7}
home=$(mktemp -d)
pid=

cleanup() {
    [ -n "$pid" ] && kill "$pid" 2>/dev/null || true
    rm -rf "$home"
}
trap cleanup EXIT INT TERM

echo "repo $root"
echo "commit $(git rev-parse --short HEAD) dirty $(git status --porcelain | wc -l | tr -d ' ')"

cargo build --release -p apix --quiet

echo
echo "== startup (ms to first frame, $runs runs) =="
timings=$(for _ in $(seq "$runs"); do HOME="$home" APIX_EXIT_AFTER_FIRST_FRAME=1 "$binary"; done)
echo "$timings" | tr '\n' ' '
echo
echo "$timings" | sort -n | awk '{v[NR]=$1} END {printf "median %.1f\n", v[int((NR+1)/2)]}'

echo
echo "== idle (10 s window after 3 s) =="
HOME="$home" "$binary" &
pid=$!
sleep 3
rss_kb=$(ps -o rss= -p "$pid" | tr -d ' ')
awk -v kb="$rss_kb" 'BEGIN {printf "rss %.1f MB\n", kb / 1024}'
cpu_seconds() {
    ps -o time= -p "$pid" | awk -F'[:.]' '{print $1 * 60 + $2 + $3 / 100}'
}
before=$(cpu_seconds)
sleep 10
after=$(cpu_seconds)
awk -v b="$before" -v a="$after" 'BEGIN {printf "cpu %.2f%%\n", (a - b) / 10 * 100}'
kill "$pid" 2>/dev/null || true
pid=

echo
echo "== endpoint (local server, release) =="
cargo test -p apix-http --release --test perf -- --ignored --nocapture 2>&1 | grep '^perf ' || true

echo
echo "== format (50 MB JSON, release) =="
cargo test -p apix-format --release --test perf -- --ignored --nocapture 2>&1 | grep 'prepared' || true

echo
echo "== binary =="
bytes=$(stat -f%z "$binary")
awk -v b="$bytes" 'BEGIN {printf "size %.2f MB (%d bytes)\n", b / 1048576, b}'
