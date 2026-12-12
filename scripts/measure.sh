#!/bin/sh
# Cold start (median of 5), idle CPU (10 x 1 s samples after 3 s) and RSS of the release app.
set -eu

project_root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
binary="$project_root/target/release/apix"
cold_runs=5

cd "$project_root"
cargo build --release -p apix --quiet

echo "cold start (ms to first frame):"
timings=$(for _ in $(seq "$cold_runs"); do APIX_EXIT_AFTER_FIRST_FRAME=1 "$binary"; done)
echo "$timings" | tr '\n' ' '; echo
echo "$timings" | sort -n | awk '{v[NR]=$1} END {printf "median: %.1f ms\n", v[int((NR+1)/2)]}'

"$binary" &
pid=$!
trap 'kill "$pid" 2>/dev/null || true' EXIT INT TERM
sleep 3

rss_kb=$(ps -o rss= -p "$pid" | tr -d ' ')
awk -v kb="$rss_kb" 'BEGIN {printf "rss after 3 s idle: %.1f MB\n", kb / 1024}'

cpu_seconds() {
    ps -o time= -p "$pid" | awk -F'[:.]' '{print $1 * 60 + $2 + $3 / 100}'
}

# macOS %cpu is a decaying average that still carries the startup burst, so the true idle
# figure is the CPU-time delta over the sampling window.
cpu_before=$(cpu_seconds)
samples=$(for _ in $(seq 10); do ps -o %cpu= -p "$pid" | tr -d ' '; sleep 1; done)
echo "$samples" | awk '{sum += $1; if ($1 > max) max = $1} END {printf "idle cpu: avg %.2f%%  max %.2f%%\n", sum / NR, max}'
cpu_after=$(cpu_seconds)
awk -v before="$cpu_before" -v after="$cpu_after" -v window=10 \
    'BEGIN {printf "idle cpu (cpu-time delta over %d s): %.2f%%\n", window, (after - before) / window * 100}'
