#!/usr/bin/env bash
# Checks our copies of IronRDP crates (rust/third_party/ironrdp-server and
# rust/third_party/ironrdp-egfx) against the real crates.io releases they were copied from, and fails if anything beyond
# the changes README-CIPHER-DESK.md documents has drifted — a file nobody
# meant to touch, or a file that quietly appeared or disappeared. These are the
# dependencies `cargo deny`/OSV-Scanner cannot see, because they are local
# path dependencies, not something pulled from crates.io at build time.
#
# Usage: scripts/check-vendored-ironrdp.sh
set -euo pipefail
cd "$(dirname "$0")/.."

# Checks one copy: check_copy <folder> <crate> <version> <crate .crate SHA-256> <changed files...>
# The SHA-256 of each .crate file is pinned (as published on crates.io) so a
# compromised or re-published mirror can't swap in different source for us to
# "pass" against. Update a version and its SHA-256 only as part of deliberately
# re-basing that copy, and say so in its README-CIPHER-DESK.md change list.
# The changed files are the ones its README-CIPHER-DESK.md says we changed; if
# the real diff names any other file, that's undocumented drift and this fails.
check_copy() {
VENDOR_DIR="$1"
CRATE="$2"
UPSTREAM_VERSION="$3"
EXPECTED_SHA256="$4"
shift 4
EXPECTED_CHANGED=("$@")

work=$(mktemp -d)

crate_url="https://crates.io/api/v1/crates/$CRATE/${UPSTREAM_VERSION}/download"
echo "check-vendored-ironrdp: downloading $CRATE ${UPSTREAM_VERSION} from crates.io..."
if ! curl -sSL -o "$work/$CRATE.crate" "$crate_url"; then
  echo "check-vendored-ironrdp: could not download $crate_url (network unavailable?)." >&2
  rm -rf "$work"; exit 1
fi

actual_sha256=$(sha256sum "$work/$CRATE.crate" | awk '{print $1}')
if [ "$actual_sha256" != "$EXPECTED_SHA256" ]; then
  echo "check-vendored-ironrdp: SHA-256 mismatch for $CRATE ${UPSTREAM_VERSION}." >&2
  echo "  expected: $EXPECTED_SHA256" >&2
  echo "  got:      $actual_sha256" >&2
  echo "  Refusing to diff against it. If this is a deliberate version bump," >&2
  echo "  update EXPECTED_SHA256 by hand after checking the new hash yourself" >&2
  echo "  (e.g. against the hash crates.io's own web page shows for that version)." >&2
  rm -rf "$work"; exit 1
fi

tar -xzf "$work/$CRATE.crate" -C "$work"
upstream_src="$work/$CRATE-${UPSTREAM_VERSION}/src"
if [ ! -d "$upstream_src" ]; then
  echo "check-vendored-ironrdp: no src/ in the downloaded crate; layout changed?" >&2
  rm -rf "$work"; exit 1
fi

# Same set of .rs files on both sides (none added, none removed, no rename).
upstream_list=$(cd "$upstream_src" && find . -name '*.rs' | sed 's#^\./##' | sort)
ours_list=$(cd "$VENDOR_DIR/src" && find . -name '*.rs' | sed 's#^\./##' | sort)
if [ "$upstream_list" != "$ours_list" ]; then
  echo "check-vendored-ironrdp: the set of source files differs from upstream ${UPSTREAM_VERSION}:" >&2
  diff <(echo "$upstream_list") <(echo "$ours_list") >&2 || true
  echo "check-vendored-ironrdp: update README-CIPHER-DESK.md's change list, or restore the missing file." >&2
  rm -rf "$work"; exit 1
fi

# Every file that actually differs must be one of the documented ones.
changed=()
while IFS= read -r f; do
  if ! diff -q "$upstream_src/$f" "$VENDOR_DIR/src/$f" >/dev/null 2>&1; then
    changed+=("src/$f")
  fi
done <<<"$upstream_list"

undocumented=()
for f in "${changed[@]}"; do
  found=0
  for expected in "${EXPECTED_CHANGED[@]}"; do
    [ "$f" = "$expected" ] && found=1 && break
  done
  [ "$found" -eq 0 ] && undocumented+=("$f")
done

if [ "${#undocumented[@]}" -gt 0 ]; then
  echo "check-vendored-ironrdp: file(s) differ from upstream ${UPSTREAM_VERSION} that" >&2
  echo "README-CIPHER-DESK.md does not mention changing:" >&2
  for f in "${undocumented[@]}"; do
    echo "  $f" >&2
    diff -u "$upstream_src/${f#src/}" "$VENDOR_DIR/$f" >&2 || true
  done
  echo "check-vendored-ironrdp: either revert the unexpected change, or document it" >&2
  echo "in README-CIPHER-DESK.md's change list and add it to EXPECTED_CHANGED here." >&2
  rm -rf "$work"; exit 1
fi

for f in "${changed[@]}"; do
  echo "check-vendored-ironrdp: $f differs from upstream, as documented."
done
echo "check-vendored-ironrdp: OK (no undocumented drift from $CRATE ${UPSTREAM_VERSION})."
  rm -rf "$work"
}

check_copy rust/third_party/ironrdp-server ironrdp-server 0.13.0 \
  1d3922b23ad9f262b932d42fa37df87f7e45c2d12f45433c0cc084f8762fb09a \
  src/display.rs src/encoder/fast_path.rs src/encoder/mod.rs src/encoder/rfx.rs src/helper.rs \
  src/lib.rs src/server.rs
check_copy rust/third_party/ironrdp-egfx ironrdp-egfx 0.5.1 \
  e37c1bdd5558a43bd9dfe989b548dba66f15c533251ffbaf0e6ade44b238fd2a \
  src/client/mod.rs src/compositor.rs src/decode.rs src/server.rs
