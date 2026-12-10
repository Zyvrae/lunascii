#!/usr/bin/env bash
# Measures lunascii on the running Wayland session: RSS / PSS and CPU of one
# core over a window after a warm-up (the intro takes ~6 s).
#
#   scripts/measure.sh <clip.luna | look:name> [warmup-secs=8] [window-secs=20]
#
# It replaces any running lunascii for the duration and stops it afterwards.
set -euo pipefail
bin=${BIN:-$(dirname "$0")/../target/release/lunascii}
what=${1:?usage: $0 <clip.luna|look:name> [warmup] [window]}
warm=${2:-8}
win=${3:-20}
log=$(mktemp)
LUNASCII_STATS=1 "$bin" run --foreground "$what" >"$log" 2>&1 &
pid=$!
trap 'kill $pid 2>/dev/null || true; rm -f "$log"' EXIT
hz=$(getconf CLK_TCK)
ticks() { awk '{print $14+$15}' /proc/$pid/stat; }
sleep "$warm"
kill -0 $pid 2>/dev/null || { cat "$log"; exit 1; }
a=$(ticks); t0=$(date +%s.%N)
sleep "$win"
b=$(ticks); t1=$(date +%s.%N)
rss=$(awk '/VmRSS/{print $2}' /proc/$pid/status)
hwm=$(awk '/VmHWM/{print $2}' /proc/$pid/status)
pss=$(awk '/^Pss:/{s+=$2} END{print s}' /proc/$pid/smaps_rollup)
cpu=$(awk -v d=$((b - a)) -v hz="$hz" -v t="$(echo "$t1 - $t0" | bc)" 'BEGIN{printf "%.1f", d / hz / t * 100}')
grep -m1 output "$log" || true
tail -n1 "$log"
echo "$what: RSS $((rss / 1024)) MiB (peak $((hwm / 1024)) MiB, PSS $((pss / 1024)) MiB), CPU $cpu % of one core over ${win}s"
