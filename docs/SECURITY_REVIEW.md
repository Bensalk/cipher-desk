# Security Verification (Stage 9)

Each security requirement from the approved plan, with how it was verified. Status:
✅ verified here · 🟡 verified in part (rest needs a device or CI) · ⏳ belongs to a
later stage · ❗ open. Threats and accepted risks: `docs/THREAT_MODEL.md`.

## Findings from this stage

| # | Finding | Severity | Status |
|---|---------|----------|--------|
| R32 | The written threat model (SA-2) and the host-hardening checklist (SA-4) did not exist | Medium (process) | ✅ `docs/THREAT_MODEL.md`, `docs/HOST_SETUP.md` |
| R33 | A hostile server could announce a 65535 × 65535 desktop; the app would try to allocate ~17 GB and crash | Medium (denial of service) | ✅ sizes over 8K refused (`check_desktop_size`, unit test, fuzz target) |
| R34 | The pin file was read without a size limit (every other data file has one) | Low | ✅ 4 MB limit like the rest |
| R35 | Frame rectangles sent to the UI were not clamped like the pixels copied for them | Low (wrong drawing, no crash) | ✅ one clamped rectangle for both |
| R36 | The Reconnect-button rule existed only in Dart, separate from the Rust error catalogue | Low (could drift) | ✅ moved to Rust (`user_can_reconnect`) with an error-matrix test |
| R37 | Android: a session that finished connecting while the app was already in the background got no 5-minute limit | Medium | ✅ timer armed when the connection completes in the background |
| R38 | After an automatic reconnect, this device's clipboard was not offered again until it changed | Low | ✅ offered again after reconnecting |
| R39 | One way of noticing a vanished network (the 10 s limit during a server "reactivation") was not logged | Low (diagnostics) | ✅ logged; explained the 10 s / 30 s detection times |

No critical or high-severity issue is open.

## Requirements

### From the plan's security list (S1–S13)

| Req | Requirement | Status | Evidence |
|-----|-------------|--------|----------|
| S1 | NLA + TLS 1.2+ only, no fallback | ✅ | Live T8 (no-NLA host refused); `connector_config`; `tls.rs` (TLS 1.2/1.3 only) |
| S2 | Certificate pinning, warning on change | ✅ | Live T1, T4, L2; unit tests in `pins.rs`, reconnect rules |
| S3 | Drive/printer/USB redirection off, never a microphone; clipboard and the shared computer's sound opt-in | ✅ | `connector_config` (no such channels); live C3; `rust/host/tests/sound.rs` (nothing is recorded until both sides want it); `check-policy.sh` |
| S4 | Passwords only in the OS vault; wiped; redacted from logs | 🟡 | Linux vault live (T11, vault tests); live T7 and L7 (no password in logs, three encodings); Windows vault in CI; Android Keystore needs a device |
| S5 | OS confirmation before a saved password is used | 🟡 | Windows Hello, every time unless the user chooses otherwise, with warning; Android BiometricPrompt; Linux keyring (unlocked at login; it asks for its password when locked). Needs devices |
| S6 | Clipboard limit, indicator, one direction, sensitive on Android | 🟡 | Live C1–C6 (engine); indicator and Android flag need Flutter/device |
| S7 | Idle disconnect | 🟡 | Engine timer (bridge `drive`); setting saved; UI needs Flutter |
| S8 | Signed releases, checksums, SBOM, `SECURITY.md` | 🟡 (Stage 10) | Release workflow: APK signature verified (never the debug key), Authenticode when a certificate is configured, `SHA256SUMS`, CycloneDX SBOM with local paths removed (SBOM tested here). Packages are built in CI only |
| S9 | Linux files private (0600) in the user's folders | ✅ | `fsutil::files_are_private`; files in the XDG data folder chosen by `path_provider` (`~/.local/share/...`) |
| S10 | Android `FLAG_SECURE` on by default | 🟡 | `MainActivity.kt`; needs a device |
| S11 | Android: no backup/transfer; minimal permissions | ✅ (code) | `allowBackup=false`, extraction rules; permissions: network, network state (Wi-Fi or mobile data, for the Report Problem log), foreground service (special use), notifications |
| S12 | Signing key offline, separate from authentication | ✅ (code) | Signing only from environment or untracked `key.properties` (gitignored) |
| S13 | Unattended: dedicated non-admin account; S5 and S7 on by default | ✅ | `docs/HOST_SETUP.md` §4; confirmation and 30-minute idle are the defaults |

### Added by the security review (SA-1 – SA-10)

| Req | Requirement | Status | Evidence |
|-----|-------------|--------|----------|
| SA-1 | VPN with two-factor for outside access; no public 3389 | ✅ (documented) | `docs/HOST_SETUP.md` §7–8; `SECURITY.md` |
| SA-2 | Written STRIDE threat model | ✅ | `docs/THREAT_MODEL.md` (late: R32) |
| SA-3 | Fuzzing of what the server sends us, plus our parsers | ✅ | `rust/fuzz`: 6 targets, 10 minutes each here (≈1.05 billion inputs, no crashes) and weekly in CI |
| SA-4 | Host-hardening checklist | ✅ | `docs/HOST_SETUP.md` |
| SA-5 | Independent security review before the first public release | ❗ | Must be done by someone other than the author before release |
| SA-6 | Never accept any certificate | ✅ | `scripts/check-policy.sh` (pre-commit and CI); live T1 |
| SA-7 | Logs capped at info in release; `sspi` off; password-in-logs test | ✅ | `logging.rs`; live T7 (with control) and L7 |
| SA-8 | Never retry after an authentication failure | ✅ | Unit tests (reconnect rules, error matrix); live L5 |
| SA-9 | No secrets or personal data in the source | ✅ | gitleaks on every commit and full history (clean); noreply identity; `.gitignore`; path remapping (rule order fixed in Stage 10, R41), checked by `scripts/check-binaries.sh` on every release file and the SBOM |
| SA-10 | Portable mode rules | 🟡 (Stage 10) | `portable.rs` (unit tests): data next to the app only with `portable.txt` (Windows ZIP) or a `.data` folder (AppImage); passwords never there; warning when saving one; a pin mismatch still blocks. App UI needs Flutter |

### Share screen and the sign-in-screen service (H1–H5, V1–V2)

Added when the three connection methods and the Host service were built. Covered in
`docs/THREAT_MODEL.md` §5a. The service is Windows-only and the most sensitive part
of the app.

| Req | Requirement | Status | Evidence |
|-----|-------------|--------|----------|
| H1 | Share screen uses NLA + a pinned certificate, with a wrong-password lockout | ✅ | `rust/host` (`limiter.rs`, `identity.rs`); loopback test (sign-in, pinning, lockout) |
| H2 | The sharing password is strong and not in the clear | ✅ | Generated from the OS RNG; in-session: OS vault; service: DPAPI machine scope under ProgramData |
| H3 | The viewer can't read the password off the shared screen | ✅ | The Cipher Desk window is excluded from capture while sharing (`flutter_window.cpp`) |
| H4 | The service needs admin only to install/remove, runs least-privilege otherwise | 🟡 | Installed/removed with a one-time UAC prompt; runs as LocalSystem (needed for the Winlogon desktop). **Needs on-device testing and the SA-5 review before release** |
| H5 | The user is in control: opt-in, visible, removable | ✅ (code) | Off by default; a banner shows while viewing; turned on/off from the Share screen page |
| V1 | VNC only on the own network or Tailscale (it isn't encrypted) | ✅ | `rust/core/src/vnc.rs` `is_private_address`; unit tests; refused before connecting |
| V2 | VNC has no server identity | 🟡 | Accepted; documented; Tailscale authenticates the device (R8) |

The sign-in-screen service (H4) is **not yet tested on real Windows** and **must have
the SA-5 independent review** before it ships in a release.

### Findings from the Stage 1 spike (SF-1 – SF-6)

| Req | Finding | Status |
|-----|---------|--------|
| SF-1 | IronRDP's default accepts any certificate | ✅ own verifier with pinning; SA-6 check |
| SF-2 | `sspi` logs the password (hex) at debug level | ✅ worked around (SA-7). Re-confirmed in sspi 0.23.0 and still present in 0.23.1 (latest): the `encrypt_message` debug span records the credentials buffer before encryption. Reported privately to Devolutions on 30 Oct 2026. They classified it as hardening (it needs opt-in debug logging), not a vulnerability: no advisory or CVE, and a public fix is welcome. Cipher Desk keeps `sspi` logging off regardless. |
| SF-3 | No connect timeout | ✅ timeouts on every step; keepalive (Stage 8) |
| SF-4 | Mid-session reactivation | ✅ handled (live T10) |
| SF-5 | No Android clipboard backend | ✅ Kotlin bridge (device test pending) |
| SF-6 | Windows Home cannot host RDP | ✅ error message and `docs/HOST_SETUP.md` §1 |

## Static analysis and audits

| Check | Result |
|-------|--------|
| clippy with `-D warnings` (project lints: no `unwrap`/`expect`/print/`dbg`) | ✅ clean |
| clippy `pedantic` (review only) | Only style notes in our code; all 24 integer-cast warnings are in generated FFI glue (list lengths), not reachable with real data |
| `unsafe` code | None in our crates (`forbid`); only the generated FFI module, the Host's Windows capture/input module and the Media Foundation video module (`rust/media/src/mf.rs`, with its Direct3D 11 device for decoding on the graphics chip, and `rust/media/src/chip.rs`, for the Host's screen pictures that stay on the graphics chip; Android's decoder, `rust/media/src/android.rs`, uses safe wrappers only) and the sound devices (`rust/sound/src/win.rs`, and one call in `android.rs`), explicitly allowed, each call with a SAFETY comment |
| cargo-deny (advisories, bans, licences, sources) | ✅ clean, no ignored advisories. RUSTSEC-2023-0071 (`rsa` timing attack) is fixed since v1.1.1: the sign-in libraries were moved to sspi 0.24 / picky 7.0.0-rc.31, which use the fixed rsa 0.10.0. Since v1.2.16 this comes from the published IronRDP releases (ironrdp-connector / ironrdp-acceptor 0.13), no patched copies |
| OSV-Scanner | CI only (could not be installed here) |
| CodeQL (Rust, Actions) | CI only |
| Licences | Rust: allow-list enforced by cargo-deny. Dart packages used: flutter_rust_bridge (MIT), path_provider, local_auth, file_selector (BSD-3-Clause); full list shown in the app's licence page. Android: androidx.biometric (Apache-2.0). Test/dev tools (not shipped): tree-sitter checker (MIT, Unlicense), libFuzzer (Apache-2.0 with LLVM exception) |
| Supply chain | `Cargo.lock` with `--locked`; actions pinned to commits; Dart packages locked in `app/pubspec.lock` (from the v0.1.0 build) |
