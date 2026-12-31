# Threat Model (STRIDE)

Required by SA-2. Checked against the code as it is now.
Every mitigation names the code or test that implements it. Anything not mitigated
is listed under **Accepted risks**.

## 1. What we protect

| Asset | Why it matters |
|-------|----------------|
| **A1** RDP passwords (typed or saved) | Give full access to the remote computer's account |
| **A2** Session content: screen, keystrokes, clipboard | May contain anything the user works on |
| **A3** Connection list and history (computer names, addresses, usernames) | Personal data; a map of the user's computers |
| **A4** Trusted certificate fingerprints (pins) | If changed silently, an attacker's computer could be trusted |
| **A5** The remote computer's account | Repeated wrong passwords can lock it |
| **A6** The user's device and the app's integrity | A crash or code execution caused by a hostile server |
| **A7** The source code and its history | Must not leak the owner's data (SA-9) |

## 2. Who might attack, and from where

| Attacker | Can |
|----------|-----|
| **T1** Someone on the network path (public Wi-Fi, compromised router, DNS spoofing) | Read, change, block or redirect traffic; answer instead of the real computer |
| **T2** A hostile or compromised remote computer | Send any RDP data, any desktop size, any clipboard text; end sessions |
| **T3** Another app on the same Android phone | Read the clipboard or screen if allowed; send intents to exported components |
| **T4** Someone with the unlocked phone or computer for a moment | Open the app, look at notifications and the recent-apps view |
| **T5** Someone who finds a lost or copied portable drive, a backup, or an exported file | Read files the app wrote |
| **T6** A malicious or compromised dependency, build tool or CI step | Change what is built |
| **T7** Anyone reading the public repository | Read every committed file and the full history |

Out of scope: malware already running as the same user on the desktop (it can read the
OS vault and log keystrokes regardless of this app), a rooted/jailbroken phone, and
attacks on the remote computer itself (see `docs/HOST_SETUP.md` for hardening it).

## 3. Trust boundaries

```
 [User] ──UI── [Flutter app] ──FFI── [Rust core] ──TLS 1.2+/NLA── network ── [Remote computer]
                    │                    │
         Android: Keystore,       OS vault (Windows Credential Manager,
         clipboard, notification  Linux Secret Service); app data files
```

B1 network · B2 remote computer · B3 OS (vault, clipboard, notifications, files) ·
B4 other apps on the device · B5 build and release pipeline · B6 public repository.

## 4. Threats and mitigations

### Spoofing

| # | Threat | Mitigation | Evidence |
|---|--------|-----------|----------|
| S1 | T1 impersonates the computer to steal the password | TLS with SHA-256 certificate pinning (trust on first use). A changed certificate blocks the connection **before** NLA, so no password is sent. The "accept any certificate" option is never used | `core/src/tls.rs`, `pins.rs`; live T1 and T4; `scripts/check-policy.sh` (SA-6) |
| S2 | T1 answers instead of the real computer **after a network drop** | Reconnect requires the same pinned certificate; an unpinned one is refused without prompting | Live **L2**; unit `changed_certificate_while_reconnecting_is_blocked`, `unpinned_certificate_while_reconnecting_never_prompts` |
| S3 | First connection to a new computer (no pin yet) | The user must compare the fingerprint; the dialog says nothing has been sent yet | `session_screen.dart` approval dialog; accepted risk R-1 |
| S4 | Downgrade to legacy RDP security without NLA/TLS | Only NLA (CredSSP) over TLS 1.2+ is accepted | Live T8 (xrdp without NLA refused) |
| S5 | An imported connections file pretends to be a trusted setup | Import validates every field, gives new ids, never imports passwords, turns clipboard **off** | `profiles.rs` `import`; unit tests |

### Tampering

| # | Threat | Mitigation | Evidence |
|---|--------|-----------|----------|
| T-1 | T1 changes traffic in transit | TLS (rustls, ring provider; TLS 1.2/1.3 only) | `tls.rs` |
| T-2 | T5 edits the pin file on a portable drive to trust a new server | A pin mismatch still blocks; a missing pin causes a visible first-connection prompt (SA-10) | `pins.rs`; live T4 |
| T-3 | Damaged or hostile app data files (connections, settings, pins) | Size limit 4 MB, strict parsing, invalid entries skipped, damaged files set aside not deleted, atomic writes with backup; an unreadable file is never overwritten | `fsutil.rs`, `profiles.rs`, `settings.rs`; `persistence.dart` (R29) |
| T-4 | T6 tampers with dependencies, build tools or releases | `Cargo.lock` with `--locked`; cargo-deny; OSV-Scanner; GitHub Actions pinned to commit hashes; CodeQL; the AppImage tool pinned by SHA-256; releases are drafts the owner reviews; `SHA256SUMS`, SBOM, signed APK (and Authenticode when configured) | `.github/workflows/*.yml`, `deny.toml`, `docs/RELEASING.md` |

### Repudiation

Not a significant concern for a single-user client. The app keeps a local history of
connection outcomes (no content, no passwords) for the user's own reference.

### Information disclosure

| # | Threat | Mitigation | Evidence |
|---|--------|-----------|----------|
| I1 | Password in logs (SF-2: `sspi` logs it hex-encoded at debug level) | `sspi`/`picky` logs always off; release builds capped at info | Live **T7** (with a control proving the check works) and **L7** (reconnect and wrong-password paths) |
| I2 | Password in files, exports, error messages or the command line | Only in the OS vault / Android Keystore; exports contain no passwords; error text is fixed; no CLI password flag | `vault.rs`, `PasswordVault.kt`, `profiles.rs` export tests, `status.rs` `every_error_has_safe_text` |
| I3 | Password left in memory | Wiped on drop (`SecretString`, zeroize). Kept during a session to allow reconnecting; copies inside libraries and, on Android, in Dart cannot be wiped at once | `secret.rs`; accepted risk R-4 |
| I4 | Screen visible to screenshots, screen recording, recent-apps (T3, T4) | Android `FLAG_SECURE` on by default | `MainActivity.kt` |
| I5 | Computer name visible on the lock screen (T4) | The session notification is generic and private | `SessionService.kt` |
| I6 | Clipboard leaks (T2 reads what you copy; T3 reads what the host copies) | Clipboard on for new Share screen connections (owner's choice, for convenience) and off for others, can be turned off per connection; text up to 1 MB and copied files (file and folder names checked, see H12); one-direction options; host text marked sensitive on Android; Android reads only in the foreground | `clipboard.rs`; live C1–C6 |
| I7 | Backups or device transfer copy app data (T5) | `allowBackup=false` and data-extraction rules exclude everything | `AndroidManifest.xml`, `data_extraction_rules.xml` |
| I8 | Other local users read app data on Linux | Files written with mode 0600 | `fsutil.rs` `files_are_private` |
| I9 | Owner's data in the public repository or release files (T7) | SA-9: gitleaks pre-commit and CI over full history, noreply identity, `.gitignore`, local paths removed from release builds and the SBOM and checked | `scripts/hooks/pre-commit`, `.gitleaks.toml`, `release-build.sh`, `check-binaries.sh`, `make-sbom.sh` |

### Denial of service

| # | Threat | Mitigation | Evidence |
|---|--------|-----------|----------|
| D1 | Account lockout through automatic retries (A5) | Never retry after a password or account error (SA-8); at most 6 network retries | Unit `wrong_password_while_reconnecting_stops_at_once`, `error_matrix`; live **L5** |
| D2 | T2 announces a huge desktop (e.g. 65535 × 65535 = 17 GB) to crash the app | Desktop sizes over 8K are refused | `session.rs` `check_desktop_size` (**R33**, found by this review) |
| D3 | T2 sends huge clipboard text | 1 MB limit; oversized text dropped with a notice | Live C5 |
| D4 | T2 sends malformed protocol data | IronRDP parsing (upstream fuzzed); errors end the session cleanly | SA-3 fuzzing of our own parsers (Stage 9) |
| D5 | Network vanishes silently; app hangs | Keepalive + `TCP_USER_TIMEOUT`; every network step has a timeout (SF-3) | Live **L3** (30.6 s) |
| D6 | Hostile import or data file exhausts memory | 4 MB file limit, 500 connections, 100 history entries | `fsutil.rs`, `profiles.rs` |

### Elevation of privilege

| # | Threat | Mitigation | Evidence |
|---|--------|-----------|----------|
| E1 | Memory-safety bug exploited by T2 | Rust; `unsafe_code` forbidden in our crates (only the generated FFI module, the Host's Windows capture/input module `rust/host/src/win.rs` and the Windows Media Foundation video module `rust/media/src/mf.rs`, which also opens a Direct3D 11 device so video is decoded on the graphics chip, with `rust/media/src/chip.rs` for the Host's screen pictures that stay on the graphics chip, and `rust/media/src/device.rs` and `cpu.rs` for hardware facts and processor times in the log, and `rust/sound/src/win.rs` and `android.rs` for the sound devices, are allowed it, each block with a safety comment) | `Cargo.toml` lints; Stage 9 unsafe audit |
| E2 | T2 reaches local files or devices | No drive, printer, USB or smart-card channel exists in the app; there is no way for this device's sound (a microphone) to another computer; besides the clipboard channel, added only when sharing is on, Share screen has a channel for the shared computer's sound (see R-26); the device's own name is not sent; server redirection is refused | `session.rs` `connector_config` |
| E3 | T3 sends intents to the app | Only the launcher activity is exported; the session service is not; the notification uses an immutable `PendingIntent` | `AndroidManifest.xml`, `SessionService.kt` |

## 5. Accepted risks

| # | Risk | Why accepted / what the user can do |
|---|------|-------------------------------------|
| R-1 | First connection trusts what the user approves | Inherent to trust-on-first-use; the dialog explains what to compare |
| R-2 | A compromised remote computer sees everything typed and shared | Use the clipboard only with computers you trust |
| R-3 | Same-user malware on the desktop can read the OS vault | Outside the app's control; don't save passwords on shared or untrusted computers |
| R-4 | Some password copies stay in memory until freed | Library and platform limitations (Dart strings, platform channels, the reconnect copy) |
| R-5 | IronRDP is younger than FreeRDP | Fuzzing, pinned versions, advisory scanning, independent review before release (SA-5) |
| R-6 | The app cannot make the remote computer secure | `docs/HOST_SETUP.md` (SA-4) |
| R-7 | Android accessibility malware or a rooted phone can read the screen | Platform limitation |
| R-8 | VNC has no encryption beyond the password check and no server identity, and passwords are limited to 8 characters | Only allowed on the own network or Tailscale; Share screen is recommended instead |
| R-9 | A computer left signed in for unattended Share screen can be used by anyone at it | The tutorial explains the trade-off; Private Remote Desktop keeps the screen locked |
| R-10 | The sign-in-screen service runs as LocalSystem (unavoidable: only the system account may attach to the Winlogon desktop) | Opt-in per computer with a UAC prompt; minimal supervisor + one worker; tested on real Windows by the owner; still awaits the SA-5 independent review |
| R-11 | Setting up Share screen's sharing password, or turning on two-step verification, briefly writes the password or the two-step setup key to `service-result.txt`, because a command run through the Windows admin prompt cannot hand its output back directly | Written only to an exact, non-link path (named "Cipher Desk" folder, fixed file name) and deleted the moment the app reads it, whether that succeeds or fails — also swept at app startup in case a previous run closed or crashed first. Relies on `%LOCALAPPDATA%\Cipher Desk`'s own permissions (private to the signed-in user, Windows itself and administrators by Windows' default inheritance) rather than an extra lock on the file itself: an earlier version locked the file to Windows itself and administrators only, which left the signed-in user's own non-elevated process unable to read back the file the elevated admin command had just written for it |
| R-12 | A password the user types in is handed to the service through `pending-password.bin` in the same app folder, DPAPI-encrypted at machine scope | Machine scope means any process on this computer could decrypt it — the real protection is the file's short lifetime (deleted by the service immediately after reading it, whether that succeeds or fails, and swept at app startup) and its folder's normal per-account permissions, not the encryption itself |
| R-13 | Confirming two-step verification's setup passes the 6-digit code on the elevated command line (`twostep-finish <code>`), where another process on this computer could briefly see it | The code is single-use and expires in well under a minute, so the exposure is small — but this does not follow the project's own rule against secrets on command lines. Moving it to the same pending-file handoff `pending-password.bin` uses is possible but untried as of v1.0.0; **owner decision** on whether to accept this as-is or have it changed |
| R-14 | VNC's "private address" check trusts the whole IPv4 100.64.0.0/10 block, which some ISPs also use for ordinary carrier-grade NAT; an address in that block is not proof a connection actually goes over Tailscale | The Share screen host side of this is now fixed (see below): "Only over Tailscale" also checks which of this computer's own network interfaces the connection actually arrived on, not just what the peer's address looks like. The VNC client side (connecting *out* to an address that merely looks private) is harder to fix the same way and is still open — **owner decision** on whether and how to pursue it for a future release |
| R-15 | With the always-on service, files sent from the viewer are kept in `ProgramData\Cipher Desk\host-service\Received`, which every user of that computer may read (the signed-in person's own File Explorer has to read them to paste them) | They are deleted one hour after the last file arrived, as soon as something else replaces them on the clipboard, and at the next connection; a copy that broke off half-way is kept for up to 30 minutes, for the same viewer address only; on a computer shared with people you don't trust, don't send private files to it |
| R-16 | The connection library keeps every message a viewer sends while sign-in is finishing in memory, without a limit of its own | The sign-in must finish within 30 seconds, which caps how much can pile up; the viewer first needs the password or, with "Ask to connect" on, the public ask sign-in; the worst case is that sharing restarts. Fixing it needs a change in the upstream library |
| R-17 | "Always allow this device" (ask to connect) recognises a device by its Tailscale address | Offered only for Tailscale addresses, which Tailscale ties to one device's keys; it can be removed under *Trusted devices* on the Share screen page (which also disconnects it), and all are forgotten when "Ask to connect" is turned off |
| R-18 | On Android, files copied from the remote computer are kept in `Download/Cipher Desk`, where other apps the person has allowed to see their files can read them | That is what makes them usable (the app's own folder can't be opened on the device). Only finished files from the Received folder go there, nothing is opened without a tap, and they stay until the person deletes them |
| R-19 | The list of received files keeps the names of the last 100 files, with date and connection name, in the app's private data folder | Names only, never contents; it is not part of exports or problem reports, and *Clear this list* empties it |
| R-20 | On Android a confirmation for saved passwords can last up to 8 hours if the user chooses that (default: 30 seconds); meanwhile anyone holding the unlocked device can connect | The user's own choice, with that warning beside it; changing it needs a confirmation; Android's key store enforces the time, a restart ends it, and the device's own screen lock still applies |
| R-21 | Someone who knows the sharing password (and passes two-step verification) can disconnect the viewer who is connected and take its place | They could connect anyway once that viewer has left. Nothing about the session is told before all sign-in checks have passed, wrong passwords count towards the lockout as always, the disconnected viewer is told why, and the history shows both. Not possible with "Ask to connect" |
| R-22 | On Windows a confirmation for saved passwords can last up to 8 hours, or never be asked for, if the user chooses that (default: every time); meanwhile anyone using the unlocked computer can connect | The user's own choice, with that warning beside it; only the time of the last confirmation is kept (never a PIN or password), and it stops counting after a restart, a new sign-in to Windows or a change of the clock; a program that could change that file already runs as that user; the passwords stay in Windows Credential Manager, which only that Windows account can open |
| R-23 | If the app is installed for one user only, a program running as that user could replace the sharing service's program file before the person presses *Update*, which then runs it with administrator rights | Such a program already controls everything that user does. The running service itself is started from `Program Files`, which only administrators can change. Installing for all users closes this |
| R-24 | A device remembered after the authenticator code needs no new code for 30 days | It still needs the password. *Trusted devices* shows each one with the address it connected from last, and removes and disconnects it. Only a hash of the device's id is kept, in the service's locked folder |
| R-25 | A second device that knows the sharing password (and passes two-step verification) can watch the screen while another one is in control | It passes the same checks as any viewer, so it could also take over (R-21). It is served without input, clipboard and files, whatever it sends. The shared computer shows a message and its name, and the history lists it; only one device can watch. With *Take control* it changes places with the device in control, which sees that and goes on watching: each change is a new connection that passes all sign-in checks, and only the device in control is served with input. *Ask before another device takes control* (off by default) asks its user first; that is a courtesy between people who know the password, not a lock: when the device in control leaves, the next one gets in with the password as always. Removing it under *Trusted devices* disconnects it. Not possible with "Ask to connect" |
| R-26 | The device in control can hear what the shared computer plays | Off by default on both sides: the person at the shared computer allows it on the Share screen page (for always-on sharing with an administrator's approval), and the viewer's user turns it on in the app's settings. Only what the computer plays is recorded, never a microphone, and only while both are on and a viewer is in control; a device that only watches gets none. The sound goes through the same encrypted connection as the picture. The viewer takes only one kind of sound (Opus, 20 ms a piece, at most 1500 bytes) and refuses the rest (fuzzed) |

## 5a. Share screen (Cipher Desk Host) and VNC

| # | Threat | Mitigation | Evidence |
|---|--------|-----------|----------|
| H1 | Password guessing against a sharing computer | NLA (CredSSP/NTLM) with a generated 16-character password from the OS random generator, kept in the OS vault; 5 failures in 10 minutes refuse new connections for 15 minutes | `rust/host` `limiter.rs`, `generate_password`; loopback test |
| H2 | A fake Host in the middle | TLS with the Host's own certificate (ECDSA P-256, created on first use in the app's data folder); the viewer pins its fingerprint like any RDP computer | `identity.rs`, `tests/loopback.rs` |
| H3 | The viewer reads the sharing password off the shared screen | The Cipher Desk window is excluded from screen capture on Windows while sharing, whatever the screenshot setting | `flutter_window.cpp`, `secure_window.dart` |
| H4 | Sharing goes on without the user knowing | Sharing starts only from the Share page or the user's own auto-start setting; a banner shows while someone is viewing, with Stop | `share_screen.dart` |
| H5 | Someone at the computer sees the session | By design (that is the method's purpose); the method choice and tutorial say so | `docs/methods/SHARE-SCREEN.md` |
| H6 | The sign-in-screen service (LocalSystem) is abused to run code as system | Installed/removed only with a one-time UAC prompt; it launches one worker into the active console session and does nothing else privileged; its own password is DPAPI machine-encrypted; a `ProgramData\Cipher Desk` folder that someone else made before installation is moved aside unused (see H11). Tested on real Windows by the owner; still awaits the SA-5 independent review | `rust/host-service` (`service.rs`, `launch.rs`, `config.rs`), R-10 |
| H7 | "Only over Tailscale" is bypassed by a peer whose address happens to fall in the same IPv4 block Tailscale uses | **Fixed.** The listener still binds to all interfaces, but each accepted connection is now also checked against which local interface actually received it (`local_address_allowed`) — a connection that physically arrives on a plain LAN or public interface is refused in Tailscale-only mode even if the peer's claimed address looks like Tailscale's. A connection reaching this computer through a Tailscale subnet router onto its LAN address is refused too; see `docs/HOST_SETUP.md` | `rust/host/src/limiter.rs` `is_tailnet_or_local`, `local_address_allowed`; `rust/third_party/ironrdp-server/src/server.rs` (`ConnectionHandler::on_accept` now also receives the connection's local address); unit tests |
| H8 | "Ask to connect" uses a public sign-in; a viewer sends keystrokes while sign-in is finishing, before the person at the computer has answered "Allow?" | **Fixed.** Input sent before the session starts (the acceptor's input backlog) is dropped, never applied; the person must allow the viewer before any of its input reaches the computer | `rust/third_party/ironrdp-server/src/server.rs` (`client_accepted`); `scripts/check-policy.sh` fails if the backlog handling comes back |
| H9 | Someone who learns the password gets past two-step verification | Constant-time code check; 5 wrong codes lock code entry for 15 minutes; each code is accepted only once (a code seen while typed cannot be reused); a remembered device's id is kept in the OS vault on Windows and Linux (a copy of the app's folder does not carry it) and only its hash on the computer | `rust/host/src/totp.rs` (`a_code_is_accepted_only_once`), `rust/core/src/second_factor.rs` |
| H10 | The wrong-password block is lifted by someone other than the person at the computer | "Unblock" exists only in the tray menu, over the local tray link (this computer, same Windows session, no remote clients); nothing a viewer can reach can trigger it | `rust/host-service/src/link.rs` (`UNBLOCK`), `rust/host/src/limiter.rs` (`unblock_clears_device_and_everyone_blocks_once`) |
| H11 | Another person with an ordinary account on the computer creates `ProgramData\Cipher Desk` (with files of their own: settings, always-allowed devices, the Received folder) before the service is installed, and keeps control of them | Cipher Desk's own folder is always owned by SYSTEM or Administrators, which an ordinary account cannot fake; a folder with any other owner is moved aside unused, with everything in it, before anything is read, and a fresh one is made | `rust/host-service/src/secure.rs` (`move_aside_if_made_by_someone_else`) |
| H12 | A hostile computer sends a file whose name hides its real type (`invoice<RLO>fdp.exe` shown as `invoiceexe.pdf`) or points outside the Received folder | Names and folder parts are reduced to plain names; `..`, drive letters, device names, characters Windows refuses and invisible text-direction characters are refused; the result must stay inside the folder | `rust/core/src/xfer.rs` (`safe_file_name`, `stays_inside`); fuzz target `safe_file_name` |
| H13 | Someone who can reach the port opens connections and sends nothing, so the one-at-a-time server keeps everyone else waiting (no password needed) | A new connection must start talking within 10 seconds; one that stays silent is closed and counted like a wrong password (5 in 10 minutes block that device for 15 minutes). A connection that closes at once (the app's "is it online?" check) is ignored. Every later step still has the 30-second limit | `rust/third_party/ironrdp-server/src/server.rs` (`FIRST_BYTES_TIMEOUT`), `rust/host/src/limiter.rs` (`only_wrong_passwords_and_silent_connections_count`) |
| V1 | VNC traffic read or changed on the network | VNC is used only with loopback, private and link-local addresses, plus the IPv4 100.64.0.0/10 block (Tailscale and carrier-grade NAT) and Tailscale's own IPv6 prefix (fd7a:115c:a1e0::/48); every resolved address is checked before connecting. The IPv4 block also covers ordinary mobile/broadband carrier-grade NAT, so it is a best-effort filter (not on its face a public address), not proof the connection goes over Tailscale — see R-14 | `rust/core/src/vnc.rs` `is_private_address`; unit tests |
| V2 | A fake VNC server | VNC has no server identity; accepted on the own network, and Tailscale authenticates devices | R-8 |

## 6. Open items

- **SA-5:** an independent security review, not done by the author of the code. Still
  open; the README and `SECURITY.md` say so.
