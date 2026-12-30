#!/usr/bin/env bash
# Runs the Host's connection tests (real sign-ins, pictures, input, copies,
# several devices, sound) many times at once on a machine that is kept busy.
#   bash scripts/stress.sh [rounds, default 2] [suites at once, default 3]
# Tests that compare speeds are left out: nothing is fast on such a machine.
set -euo pipefail
cd "$(dirname "$0")/.."
ROUNDS=${1:-2}; AT_ONCE=${2:-3}
OUT=$(mktemp -d)
cargo test --locked -p rdpv-host --test loopback --test sound --no-run
suite() {
  cargo test --locked -p rdpv-host --test "$1" --no-run --message-format=json 2>/dev/null |
    sed -n 's/.*"executable":"\([^"]*'"$1"'-[^"]*\)".*/\1/p' | tail -1
}
SUITE=$(suite loopback); SOUND=$(suite sound)
busy=()
trap 'kill "${busy[@]}" 2>/dev/null || true' EXIT
for _ in $(seq "$(nproc)"); do (while :; do :; done) & busy+=($!); done
failed=0
for round in $(seq "$ROUNDS"); do
  runs=()
  for n in $(seq "$AT_ONCE"); do
    { timeout 600 "$SUITE" --skip mouse_movements_do_not_wait > "$OUT/$round-$n.txt" 2>&1; } & runs+=($!)
    { for _ in 1 2 3; do timeout 300 "$SOUND" || exit 1; done > "$OUT/$round-$n-sound.txt" 2>&1; } & runs+=($!)
  done
  for run in "${runs[@]}"; do wait "$run" || failed=$((failed + 1)); done
done
grep -h "^test result\|\.\.\. FAILED\|panicked at" "$OUT"/*.txt
echo "stress: $failed of $((ROUNDS * AT_ONCE * 2)) runs failed (logs: $OUT)"
[ "$failed" -eq 0 ]
