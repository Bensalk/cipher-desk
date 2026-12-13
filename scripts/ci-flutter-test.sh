#!/usr/bin/env bash
# Runs a Flutter test command on the CI emulator and retries ONLY when the test
# machine itself fails to get the tests started (a hang, the test tool not
# starting, a download limit). A test that really fails is never retried.
#
# Every retry is shown as a warning in the run, so nothing is hidden.
#
# Usage:
#   bash scripts/ci-flutter-test.sh "<title>" <attempt-seconds> <start-seconds> <command> [args...]
#     attempt-seconds  hard limit for one attempt
#     start-seconds    if no test progress line appears within this time, the
#                      attempt counts as a hang and is stopped
set -uo pipefail

title=$1
limit=$2
start_limit=$3
shift 3

max_attempts=${CI_FLUTTER_TEST_ATTEMPTS:-3}

# Output that means "the test machine did not get the tests going", not "a test failed".
infra_pattern='Failed to start Dart Development Service|No tests ran|Error waiting for a debug connection|Unable to start the app|device offline|no devices/emulators found|Received status code 429|Too Many Requests'
# A test progress line from Flutter's expanded reporter, e.g. "00:03 +1: some test".
progress_pattern='^[0-9]{2,}:[0-9]{2} \+[0-9]+'

for attempt in $(seq 1 "$max_attempts"); do
  log=$(mktemp)
  echo "== $title: attempt $attempt of $max_attempts =="

  # Own process group, so a hung attempt can be stopped completely.
  setsid timeout "$limit" "$@" >"$log" 2>&1 &
  pid=$!
  tail -n +1 -f "$log" --pid="$pid" 2>/dev/null &
  tailpid=$!

  started=0
  hung=0
  elapsed=0
  while kill -0 "$pid" 2>/dev/null; do
    sleep 5
    elapsed=$((elapsed + 5))
    if [ "$started" -eq 0 ]; then
      if grep -q -E "$progress_pattern" "$log"; then
        started=1
      elif [ "$elapsed" -ge "$start_limit" ]; then
        hung=1
        echo "No test progress after ${start_limit}s: treating this attempt as a hung start."
        kill -TERM -- "-$pid" 2>/dev/null
        sleep 5
        kill -KILL -- "-$pid" 2>/dev/null
        break
      fi
    fi
  done
  wait "$pid" 2>/dev/null
  status=$?
  wait "$tailpid" 2>/dev/null

  if [ "$hung" -eq 0 ] && [ "$status" -eq 0 ]; then
    if [ "$attempt" -gt 1 ]; then
      echo "::warning title=${title}::Passed on attempt ${attempt} after the test machine failed to start the tests earlier."
    fi
    rm -f "$log"
    exit 0
  fi

  # Decide whether this was the machine (retry) or a real test failure (stop).
  retry=0
  reason=""
  if [ "$hung" -eq 1 ]; then
    retry=1
    reason="no test progress within ${start_limit}s"
  elif [ "$status" -eq 124 ]; then
    retry=1
    reason="attempt hit its ${limit}s limit"
  elif grep -q -E "$infra_pattern" "$log"; then
    retry=1
    reason="test machine problem ($(grep -o -E "$infra_pattern" "$log" | head -n 1))"
  fi

  if [ "$retry" -eq 1 ] && [ "$attempt" -lt "$max_attempts" ]; then
    echo "::warning title=${title}::Attempt ${attempt} failed to get the tests going (${reason}). Trying again."
    rm -f "$log"
    sleep 10
    continue
  fi

  # A real failure, or out of attempts: fail, with the error as an annotation.
  if [ "$retry" -eq 1 ]; then
    echo "Out of attempts (${reason})."
  fi
  # Shows the log once more and adds the key lines as an annotation on the run.
  bash "$(dirname "$0")/ci-run.sh" "$title" bash -c 'cat "$1"; exit 1' _ "$log" || true
  rm -f "$log"
  exit "${status:-1}"
done
