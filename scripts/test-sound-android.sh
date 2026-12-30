#!/usr/bin/env bash
# Plays a moment of sound through the real AAudio of the running emulator (or a
# connected device): the Rust tests of rust/sound that only Android can run.
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "${1:-}" = run ]; then # called by cargo: copies the test program there and runs it
  to=/data/local/tmp/cipher-desk-sound-test
  adb push "$2" "$to" >/dev/null
  shift 2
  adb shell chmod 755 "$to"
  adb shell "$to" "$@"
  exit
fi
bin=$(ls -d "${ANDROID_HOME:?}"/ndk/*/toolchains/llvm/prebuilt/linux-x86_64/bin | sort -V | tail -1)
export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="$bin/x86_64-linux-android29-clang"
export CARGO_TARGET_X86_64_LINUX_ANDROID_RUNNER="bash $PWD/scripts/test-sound-android.sh run"
cargo test --locked -p rdpv-sound --lib --target x86_64-linux-android
