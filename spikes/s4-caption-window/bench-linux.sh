#!/usr/bin/env bash
# Run inside an X session (real or `xvfb-run -a -s "-screen 0 1920x1080x24"`).
# Usage: bench-linux.sh <out-dir> [secs] [hz]
set -euo pipefail

out=${1:?out dir}
secs=${2:-60}
hz=${3:-10}
bin=$(dirname "$0")/target/release/s4-caption-window
mkdir -p "$out"

tree_ticks() {
  local pids=("$1") i=0
  while [ $i -lt ${#pids[@]} ]; do
    for c in $(pgrep -P "${pids[$i]}" || true); do pids+=("$c"); done
    i=$((i + 1))
  done
  local total=0
  for p in "${pids[@]}"; do
    read -r ut st < <(awk '{print $14, $15}' "/proc/$p/stat" 2>/dev/null || echo "0 0")
    total=$((total + ut + st))
  done
  echo "$total"
}

PARLEY_S4_BENCH_SECS=$secs PARLEY_S4_HZ=$hz PARLEY_S4_BENCH_OUT="$out/report.json" \
  "$bin" >"$out/app.log" 2>&1 &
app=$!

sleep 2
t0=$(tree_ticks "$app")
sleep $((secs / 2))
xid=$(xdotool search --name "Parley captions" | head -1 || true)
if [ -n "$xid" ]; then
  xprop -id "$xid" _NET_WM_STATE >"$out/wm_state.txt" 2>&1 || true
  import -window root "$out/screen.png" 2>/dev/null || true
fi
sleep $((secs / 2 - 1))
t1=$(tree_ticks "$app")
hzclk=$(getconf CLK_TCK)
wait "$app" || true

awk -v d=$((t1 - t0)) -v hz="$hzclk" -v s=$((secs - 1)) \
  'BEGIN { printf "{\"cpuPercentOfOneCore\": %.1f, \"windowSecs\": %d}\n", (d / hz) / s * 100, s }' \
  >"$out/cpu.json"
cat "$out/report.json" "$out/cpu.json"
