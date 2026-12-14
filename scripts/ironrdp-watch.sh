#!/usr/bin/env bash
# Looks for newer releases of the IronRDP parts Cipher Desk uses.
# Reports only; it never changes any code. Run monthly by
# .github/workflows/ironrdp-watch.yml.
#
# Usage: scripts/ironrdp-watch.sh <report-file>
# Writes the report to <report-file> only when something is newer than what
# we run and newer than what was already reviewed (scripts/ironrdp-reviewed.txt).
# Exit code is 0 either way; a missing report file means "nothing to do".
set -euo pipefail
cd "$(dirname "$0")/.."

report="${1:?usage: ironrdp-watch.sh <report-file>}"
rm -f "$report"
body=$(mktemp)
trap 'rm -f "$body"' EXIT

# The newest of two versions, by version order.
newest() { printf '%s\n%s\n' "$1" "$2" | sort -V | tail -1; }

# Crates we run: (name, version) from Cargo.lock. Our copy of the host engine
# is "<upstream version>-cipherdesk.N"; compare it by its upstream version.
mapfile -t used < <(
  awk '/^name = "ironrdp-/{n=$3; gsub(/"/,"",n)} /^version = /{if(n!=""){v=$3; gsub(/"/,"",v); sub(/-cipherdesk\.[0-9]+$/,"",v); print n" "v; n=""}}' Cargo.lock | sort -u
)

for entry in "${used[@]}"; do
  name=${entry% *}
  have=${entry#* }
  # crates.io sparse index path for names of 4+ letters: first two, next two.
  idx="https://index.crates.io/${name:0:2}/${name:2:2}/${name}"
  latest=$(curl -sSf -m 30 "$idx" | jq -r 'select(.yanked==false) | .vers' | grep -v -- '-' | sort -V | tail -1)
  [ -n "$latest" ] || { echo "ironrdp-watch: no version found for $name" >&2; exit 1; }
  [ "$(newest "$have" "$latest")" = "$latest" ] && [ "$have" != "$latest" ] || continue

  # Skip what a person already looked at (see ironrdp-reviewed.txt).
  reviewed=$(awk -v n="$name" '$1==n{print $2}' scripts/ironrdp-reviewed.txt | sort -V | tail -1)
  if [ -n "$reviewed" ] && [ "$(newest "$reviewed" "$latest")" = "$reviewed" ]; then
    continue
  fi
  echo "- **$name**: we run $have, newest is **$latest** — [release notes](https://docs.rs/crate/$name/$latest/source/CHANGELOG.md), [crates.io](https://crates.io/crates/$name/$latest)" >> "$body"
done

if [ -s "$body" ]; then
  {
    echo "Newer IronRDP releases are available than the ones Cipher Desk runs."
    echo
    cat "$body"
    echo
    echo "What to do: read the **Security** items in each release note and check them against our host. Nothing is changed automatically."
    echo "When a release has been reviewed, add its line to \`scripts/ironrdp-reviewed.txt\` and close this issue."
  } > "$report"
  echo "ironrdp-watch: newer releases found:"; cat "$body"
else
  echo "ironrdp-watch: nothing new."
fi
