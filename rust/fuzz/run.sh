#!/usr/bin/env bash
# Builds and runs the fuzzers with libFuzzer on the STABLE toolchain (coverage
# instrumentation through SanitizerCoverage LLVM flags; no sanitizer, but
# Rust's own bounds and overflow checks are on).
#   bash rust/fuzz/run.sh [seconds per target, default 60] [target ...]
#
# Without -Cpasses=sancov-module the other flags do nothing: the fuzzer then
# doesn't see what an input reaches, and only tries tiny random ones. The check
# below makes sure that this never goes unnoticed.
set -euo pipefail
cd "$(dirname "$0")"
SECS=${1:-60}; shift || true
TARGETS=("$@")
[ ${#TARGETS[@]} -eq 0 ] && TARGETS=(server_text clipboard_text certificate desktop_size files form_fields safe_file_name video_header sound)
TRIPLE=$(rustc -vV | sed -n 's/^host: //p')
export RUSTFLAGS="-Cpasses=sancov-module -Cllvm-args=-sanitizer-coverage-level=4 \
-Cllvm-args=-sanitizer-coverage-inline-8bit-counters -Cllvm-args=-sanitizer-coverage-pc-table \
-Cllvm-args=-sanitizer-coverage-trace-compares -Cdebug-assertions -Coverflow-checks"
cargo build --release --target "$TRIPLE" --bins
for t in "${TARGETS[@]}"; do
  mkdir -p "corpus/$t" "artifacts/$t"
  # Seeds (checked in) plus whatever earlier runs found (not checked in).
  "target/$TRIPLE/release/$t" "corpus/$t" "seeds/$t" \
    -artifact_prefix="artifacts/$t/" -max_total_time="$SECS" -max_len=65536 \
    -print_final_stats=1 2>&1 | grep -E "^(stat::number_of_executed_units|stat::new_units_added|#[0-9]+ +DONE)|panicked|ERROR|SUMMARY|instrumented for coverage" | tee "artifacts/$t.log" || true
  if compgen -G "artifacts/$t/crash-*" > /dev/null; then
    echo "fuzz: $t CRASHED; inputs in rust/fuzz/artifacts/$t/" >&2
    exit 1
  fi
  if grep -q "instrumented for coverage" "artifacts/$t.log"; then
    echo "fuzz: $t ran blind (no coverage instrumentation)" >&2
    exit 1
  fi
  echo "fuzz: $t ok (${SECS}s)"
done
