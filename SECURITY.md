# Security Policy

## Reporting a vulnerability

Please **do not** open a public issue for security problems.

Report privately using GitHub's **"Report a vulnerability"** button on the
repository's *Security* tab (GitHub private vulnerability reporting).

Include, if you can:
- affected version and platform (Windows, Linux, Android),
- steps to reproduce,
- impact (what an attacker could do).

We aim to acknowledge reports within 7 days and to agree a disclosure date
with the reporter.

## Supported versions

Only the latest release receives security fixes.

## Security design summary

- Connections use RDP's established security only: **NLA (CredSSP) over TLS 1.2+**.
  Legacy RDP security is refused. No custom cryptography.
- **Server certificates are pinned** (SHA-256 fingerprint) after the user
  approves them on first connection. A changed certificate blocks the
  connection before any credentials are sent. The IronRDP option that accepts
  any certificate is never used (checked in CI by `scripts/check-policy.sh`).
- **Saved connection passwords are stored only in the operating system's
  vault** (Windows Credential Manager, Linux Secret Service, Android
  Keystore), never in files, logs or error messages. If no vault exists, the
  password is not saved. Using a saved password needs Windows Hello on
  Windows, the fingerprint/face/screen-lock prompt on Android, and an
  unlocked keyring on Linux. Setting up or changing Share screen's own
  sharing password is a separate, short handoff (see R-11 in
  `docs/THREAT_MODEL.md`): the password briefly sits in a locked-down,
  short-lived file in your own app folder, not the OS vault.
- **Logging is capped at `info` in release builds** and the authentication
  library's (`sspi`) logs are always disabled, because at debug level it
  records credential buffers.
- Drive, printer and USB redirection are **off**, and no microphone is ever used.
  A shared computer's sound (Share screen) is **off until both sides turn it on**.
  Clipboard sharing is **chosen per connection**, in both or one direction: text up
  to 1 MB, and copied files. It is on for new Share screen connections and off for
  others until you turn it on. When it is off, the clipboard channel is not offered
  to the host at all. On Android, text from the host is marked sensitive.
- **Automatic reconnect** after a network drop: at most 6 attempts, only to a
  computer presenting the same trusted certificate, and **never after a wrong
  password or account problem** (to avoid locking the account). To reconnect
  without asking again, the password is kept in the app's memory (wiped when
  the session ends) for the length of the session.
- **Android:** while a session is open the app shows a notification (it never
  names the computer) and keeps the session for at most 5 minutes in the
  background, then disconnects. Permissions: network (and whether it is Wi-Fi
  or mobile data), foreground service and notifications only.
- Outside access is intended **only through a VPN** (e.g. WireGuard or
  Tailscale). Never expose RDP port 3389 to the internet.
- **File transfer** (Share screen's copy-paste, Private Remote Desktop's
  "Send file") reads the file names and data sent by whoever is on the other
  end of the connection. That data is treated as untrusted: file names are
  checked against path traversal and reserved names before anything is
  written to disk, and the binary file list the remote side sends is
  bounds-checked before it is parsed.

See also `docs/THREAT_MODEL.md` (threats and accepted risks),
`docs/SECURITY_REVIEW.md` (verification of each requirement) and
`docs/HOST_SETUP.md` (securing the remote computer).

## Known limitations

- A compromised host can read anything you send through the shared clipboard,
  and sees everything you type in the session.
- An independent security review (SA-5) has not been done yet. The author's own
  review is in `docs/SECURITY_REVIEW.md`.
- The first connection to a host relies on you checking the certificate
  fingerprint shown by the app against the host.
- Malware on your own device (for example an Android app with accessibility
  permission) can read the screen.
- On Linux the keyring is usually unlocked when you log in, so saved passwords
  can be used without a new prompt. Don't save passwords there if you want to be
  asked every time.
- Some password copies (inside the RDP library, and on Android inside the app's
  UI layer) cannot be wiped from memory immediately; they are freed when no
  longer used.

## Repository hygiene

This repository must never contain passwords, keys, real hostnames, IP
addresses or personal data. Secret scanning (gitleaks) runs as a pre-commit
hook and in CI. See `CONTRIBUTING.md`.
