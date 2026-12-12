#!/usr/bin/env bash
# Reminder check for the temporary IronRDP copies in rust/third_party/
# (ironrdp-connector and ironrdp-acceptor 0.12.0, patched to sspi 0.24 to fix
# RUSTSEC-2023-0071; see their README-CIPHER-DESK.md).
#
# Fails as soon as crates.io has an ironrdp-connector release that itself uses
# sspi 0.24 or newer: then the copies should be removed and the real release
# used instead. Runs in the weekly security workflow and on every push.
set -euo pipefail

python3 - <<'EOF'
import json, sys, urllib.request

def releases(name):
    url = f"https://index.crates.io/{name[:2]}/{name[2:4]}/{name}"
    with urllib.request.urlopen(url, timeout=30) as r:
        return [json.loads(l) for l in r.read().decode().splitlines() if l.strip()]

def minor(req):
    # "^0.24" / "0.24.1" / ">=0.24" -> 24 (sspi is still 0.x)
    v = req.lstrip("^~=>< ").split(",")[0].strip()
    parts = v.split(".")
    return int(parts[1]) if len(parts) > 1 and parts[0] == "0" else 999

good = []
for rel in releases("ironrdp-connector"):
    if rel.get("yanked"):
        continue
    for dep in rel["deps"]:
        if dep["name"] == "sspi" and dep.get("kind") != "dev" and minor(dep["req"]) >= 24:
            good.append(rel["vers"])
            break

if good:
    print(f"::error title=IronRDP release available::ironrdp-connector {', '.join(good)} "
          "uses sspi 0.24+. Remove rust/third_party/ironrdp-connector and "
          "rust/third_party/ironrdp-acceptor and their [patch.crates-io] entries "
          "(Cargo.toml, rust/fuzz, tools/rdp-test-host), then move to that release.")
    sys.exit(1)
print("check-ironrdp-copies: OK (no ironrdp-connector release with sspi 0.24 yet; keep the copies).")
EOF
