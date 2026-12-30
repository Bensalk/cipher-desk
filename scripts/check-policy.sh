#!/bin/sh
# Security policy checks (SA-6 / SA-7). Fails if forbidden patterns appear in our code.
set -eu
fail=0
# SA-6: never accept arbitrary server certificates.
if grep -rn --include='*.rs' --include='*.dart' --include='*.kt' \
     -e 'DangerouslyAcceptInvalidCertificate' -e 'danger_accept_invalid' \
     -e 'NoCertificateVerification' rust app 2>/dev/null; then
  echo "policy: forbidden 'accept any certificate' code found (SA-6)." >&2
  fail=1
fi
# SA-7: never enable sspi logging (it records credential buffers at debug level).
if grep -rn --include='*.rs' --include='*.dart' --include='*.yml' --include='*.yaml' \
     -E 'sspi=(trace|debug|info|warn)' rust app .github 2>/dev/null; then
  echo "policy: sspi logging must stay off (SA-7)." >&2
  fail=1
fi
# Host: input sent before the session starts must never be applied (it would run
# before "ask to connect" is answered). Guards against a re-base onto upstream
# ironrdp-server bringing the backlog handling back.
if grep -n -e 'handle_input_backlog' -e 'result.input_events,' \
     rust/third_party/ironrdp-server/src/server.rs 2>/dev/null; then
  echo "policy: early input must be dropped, not applied, in ironrdp-server (finding 1)." >&2
  fail=1
fi
# Video is graphics chip only in the app: the processor stand-in for test
# machines may only be turned on by the Host's tests (dev-dependencies).
if grep -rn --include='Cargo.toml' 'test-without-graphics-chip' rust 2>/dev/null \
     | grep -v -e '^rust/media/Cargo.toml:' -e '^rust/host/Cargo.toml:' ; then
  echo "policy: the test-only video feature may only be used by the Host's tests." >&2
  fail=1
fi
if awk '/^\[dev-dependencies\]/{d=1;next} /^\[/{d=0} !d && /test-without-graphics-chip/' \
     rust/host/Cargo.toml | grep -q .; then
  echo "policy: the test-only video feature must stay in the Host's [dev-dependencies]." >&2
  fail=1
fi
# Logs get attached to public problem reports: names and paths of files are not
# logged (counts and sizes are fine). Addresses and user folders are taken out
# of every line by rust/core/src/private.rs.
if grep -rnE --include='*.rs' '(^|[(,])[[:space:]]*[?%](paths?|names?|file_name|files|host|username)[[:space:]]*,' \
     rust/core/src rust/host/src rust/host-service/src rust/bridge/src rust/media/src rust/sound/src 2>/dev/null; then
  echo "policy: file names, paths, hosts and user names must not be logged." >&2
  fail=1
fi
if grep -rn --include='*.rs' 'with_writer(' rust/host-service/src rust/bridge/src/api/*.rs \
     | grep -v 'private::Scrubbed'; then
  echo "policy: every log must be written through rdpv_core::private::Scrubbed." >&2
  fail=1
fi
# Sound goes one way only: what the shared computer plays. Nothing may open a
# microphone (S3).
if grep -rnE --include='*.rs' '\b(eCapture|eAll|eCommunications|AudioDirection::Input)\b' \
     rust/sound rust/host/src rust/core/src rust/bridge/src 2>/dev/null \
   || grep -n 'RECORD_AUDIO' app/android/app/src/main/AndroidManifest.xml; then
  echo "policy: no microphone (S3)." >&2
  fail=1
fi
[ "$fail" -eq 0 ] && echo "policy: OK"
exit "$fail"
