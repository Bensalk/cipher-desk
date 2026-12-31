<h1 align="center">
  <a href="https://github.com/Bensalk/cipher-desk"><img src="docs/logo.svg" alt="Cipher Desk" width="140"></a>
  <br>
  Cipher Desk
  <br>
</h1>

<h4 align="center">A security-focused, open-source remote desktop app for Windows, Linux and Android: screen sharing, Remote Desktop (RDP) and VNC.</h4>

<p align="center">
  <a href="https://github.com/Bensalk/cipher-desk/releases"><img src="https://img.shields.io/badge/release-v1.4.0-00796B?style=flat-square" alt="Release v1.4.0"></a>
  <img src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20Android%2010%2B-00796B?style=flat-square" alt="Windows, Linux, Android 10+">
  <img src="https://img.shields.io/badge/Rust-1.97-B7410E?style=flat-square&logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/Flutter-stable-02569B?style=flat-square&logo=flutter&logoColor=white" alt="Flutter">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-004D40?style=flat-square" alt="Apache-2.0"></a>
  <a href="https://github.com/Bensalk/cipher-desk/actions"><img src="https://img.shields.io/badge/build-GitHub%20Actions-2D6BFF?style=flat-square" alt="Built on GitHub Actions"></a>
  <a href="docs/SECURITY_REVIEW.md"><img src="https://img.shields.io/badge/security%20review-self--reviewed%2C%20not%20yet%20independent-E65100?style=flat-square" alt="Self-reviewed, not yet independently reviewed"></a>
</p>

<p align="center">
  <a href="#key-features">Key Features</a> •
  <a href="#screenshots">Screenshots</a> •
  <a href="#how-to-use">How To Use</a> •
  <a href="#download">Download</a> •
  <a href="#building">Building</a> •
  <a href="CHANGELOG.md">Changelog</a> •
  <a href="#privacy--security">Privacy &amp; Security</a> •
  <a href="#related">Related</a> •
  <a href="#license">License</a>
</p>

<p align="center"><img src="docs/hero.png" alt="Cipher Desk on a desktop and a phone"></p>

Cipher Desk connects to your own computers from a PC, a Linux machine or an Android phone or tablet, in three ways: privately with Windows Remote Desktop, by sharing a Windows computer's screen with Cipher Desk itself, or with VNC. Made by **Bensal** with security first: it encrypts every connection (VNC is used only on your own network or Tailscale), checks the computer's identity, and never stores a password anywhere except your device's own secure storage. New to Cipher Desk? Follow the [step-by-step guide](docs/HOW-TO-USE.md).

> [!NOTE]
> Every release passes all automated tests, including live connections to test computers, and the security-sensitive code (permissions, path handling, the sign-in lockout, and more) has gone through a thorough self-review. It has not yet had an **independent** security review by someone other than the author — see [docs/SECURITY_REVIEW.md](docs/SECURITY_REVIEW.md) for exactly what was and wasn't checked.

## Key Features

- **Three connection methods** – [Share screen](docs/methods/SHARE-SCREEN.md) (the screen stays on and usable at the computer; any Windows edition), [Private Remote Desktop](docs/methods/PRIVATE-REMOTE-DESKTOP.md) (the computer's screen locks) and [VNC](docs/methods/VNC.md) (own network or Tailscale only). A two-question helper picks the right one. See [which one to use](docs/CONNECTION-METHODS.md).
- **Secure connections only** – Network Level Authentication (NLA) and TLS 1.2 / 1.3. Older, unprotected connections are refused, not downgraded.
- **Certificate check and pinning** – the first time, you compare the computer's fingerprint before anything is sent. If it ever changes, the connection is blocked before your password leaves the device.
- **Saved passwords, safely** – optional, and only in Windows Credential Manager, the Linux keyring or the Android Keystore, confirmed with Windows Hello or your screen lock. Never in the app's files, exports or logs.
- **Copy and paste files** (Share screen) – copy files in File Explorer with Ctrl+C on either computer, Ctrl+V in a folder on the other. Works both ways with the window minimised; folders and files of any size included. A progress bar (with a cancel button) shows while a file is arriving; received files are also saved to a *Received* folder (on Android: *Download/Cipher Desk*) and listed in the app.
- **Send a file to the computer** (Private Remote Desktop) – drag a file onto the session or use the **Send file** button in the toolbar. One-way only, up to 256 MB, one file at a time, to a Windows host.
- **Sound of the shared computer** (Share screen; Windows and Android viewers, off by default) – allow it on the shared computer's Share screen page and turn it on in *Settings → Sound* on the device you connect from. A speaker button in the session silences it. Never a microphone.
- **Ask to connect** (Share screen, off by default) – connect without a password: a popup on the other computer shows who's asking, and the screen appears only after they click *Yes*. Tick *Always allow this device* to skip the popup next time; *Trusted devices* shows these devices and removes them. Connecting with the password still goes straight in. The always-on service accepts connections over Tailscale only unless you change it.
- **Two-step verification** (Share screen) – add Google Authenticator to the shared computer's password door. Scan the QR code, enter a 6-digit code once, and the device is remembered for 30 days, or until you remove it under *Trusted devices*.
- **Wrong-password protection that doesn't punish typos** (Share screen) – five wrong passwords in a row from one device locks out *that device* for 15 minutes; everyone else can still connect. A flood of wrong passwords from many different devices at once locks out everyone, as a separate safety net against a real attack.
- **Exit, right from the tray icon** (Share screen) – stops sharing and removes the icon until you reopen Cipher Desk or restart. Reopening the app turns sharing back on with no prompt.
- **Picture quality** per connection – *Smooth* (Share screen; Windows and Android viewers: sharp text, and smooth video and scrolling, made by the graphics chip; the start for new Share screen connections there), *Best quality* (exact picture at all times), *Balanced* (default for other connections) or *Speed* (least data). Change it live from the session toolbar; switches without disconnecting.
- **View modes** – *Original size* (one remote pixel per screen pixel), *Shrink to fit* (never enlarged), *Fit to screen* (as large as it goes; the default on phones and tablets) and *Stretch to fill*, switchable from the session toolbar and remembered for each connection.
- **Watch or take over** (Share screen) – if another device is connected to the shared computer, you can watch beside it (screen only) and take control with one tap, or take over; nobody has to be at the computer.
- **Online / offline dot** on each saved connection – a green dot means the computer answers right now, red means it doesn't. Checked every 15 seconds.
- **Always-on sharing** – Share screen keeps working in the background as a Windows service, even when no one is signed in. Set it to start when Windows starts; approve trusted devices to connect without being asked each time.
- **Clipboard sharing** – two-way, on for new Share screen connections and off for others until you turn it on (in Settings or per connection); it can be limited to one direction.
- **Works on touch screens** – tap to click, long-press to right-click, two-finger scroll, pinch to zoom up to 4×, and a touch pointer (an arrow that follows your finger, size in Settings), a keyboard button that opens the device keyboard on Android, and a built-in Windows-style keyboard (on every device) with Ctrl, Alt and Shift that stay held (for Ctrl+C or Alt+Tab), Windows key, Esc, F1–F12, arrows and a number pad.
- **Saved connections** – search, Wake-on-LAN, a *Check readiness* test, connection history, and export / import without passwords.
- **Reliable** – reconnects by itself after a network drop (retries for about 1.5 minutes before giving up), and never retries a wrong password, so accounts don't get locked.
- **Clear errors** – every message says what happened and what to do next; *Settings → What error messages mean* lists them all.
- **Idle protection** – sessions end after 30 minutes without input (adjustable); on Android, 5 minutes after you leave the app.
- **Portable** – a Windows ZIP and a Linux AppImage that keep everything on a USB drive, except passwords.
- **Light and dark themes**, a side rail on tablets and desktops, and a bottom bar on phones.

## Screenshots

**Phone**

| Connections | New connection | Check the certificate | Remote session |
|:---:|:---:|:---:|:---:|
| <img src="docs/screenshots/phone-connections.png" width="230"> | <img src="docs/screenshots/phone-new-connection.png" width="230"> | <img src="docs/screenshots/phone-certificate.png" width="230"> | <img src="docs/screenshots/phone-session.png" width="230"> |
| **Settings** | **Clear errors** | **Error help** | **Dark theme** |
| <img src="docs/screenshots/phone-settings.png" width="230"> | <img src="docs/screenshots/phone-wrong-password.png" width="230"> | <img src="docs/screenshots/phone-error-help.png" width="230"> | <img src="docs/screenshots/phone-connections-dark.png" width="230"> |

**Share screen: two devices and a smooth picture**

| Another device is connected: watch or take over | Watching, with *Take control* |
|:---:|:---:|
| <img src="docs/screenshots/desktop-computer-in-use.png" width="420"> | <img src="docs/screenshots/desktop-watching.png" width="420"> |
| **Asked before giving control** (optional) | **Smooth and the other picture levels** |
| <img src="docs/screenshots/desktop-give-control.png" width="420"> | <img src="docs/screenshots/desktop-smooth.png" width="420"> |

| Trusted devices | Received files |
|:---:|:---:|
| <img src="docs/screenshots/phone-trusted-devices.png" width="230"> | <img src="docs/screenshots/phone-received-files.png" width="230"> |

**Desktop and tablet**

| Connected to a computer | Connections on a tablet |
|:---:|:---:|
| <img src="docs/screenshots/desktop-session.png" width="420"> | <img src="docs/screenshots/tablet-connections.png" width="300"> |

**Built-in keyboard** (every device: Ctrl, Alt and Shift stay held, Windows key, F-keys, arrows, number pad)

| Desktop | Phone |
|:---:|:---:|
| <img src="docs/screenshots/desktop-keyboard.png" width="420"> | <img src="docs/screenshots/phone-keyboard.png" width="230"> |

> Screenshots are taken automatically from the real app by the [Screenshots workflow](.github/workflows/screenshots.yml), on Linux at phone, tablet and desktop sizes. The remote desktop shown is the project's local test computer; the Share screen pictures use the app's own pages with a drawn sample desktop instead of a second computer. Only sample names and documentation addresses (`example.com`, `192.0.2.x`) are used. Run it again from the Actions tab after UI changes.

## How To Use

> 📖 **Full guide:** [docs/HOW-TO-USE.md](docs/HOW-TO-USE.md) covers installing, adding a computer, checking the certificate, sessions, settings, portable copies, uninstalling and troubleshooting.

**Quick start**

1. Choose a [connection method](docs/CONNECTION-METHODS.md) and set up the computer you want to reach with its tutorial: [Share screen](docs/methods/SHARE-SCREEN.md), [Private Remote Desktop](docs/methods/PRIVATE-REMOTE-DESKTOP.md) or [VNC](docs/methods/VNC.md).
2. Install Cipher Desk and tap **New connection**. Choose the method, then enter the computer's name or IP address and your username.
3. Tap the connection and type your password (or tick **Save password** to keep it in this device's secure storage).
4. The first time, **compare the certificate fingerprint** with the one on the computer. Only trust it if they match.
5. Use the keyboard icon (built-in keyboard) for the Windows key, F-keys and shortcuts. Tap the link icon to disconnect.

> [!TIP]
> Only connect over your own network or a VPN such as Tailscale. Never open Remote Desktop (3389), Share screen (3395 / 3396) or VNC (5900) to the internet.

## Download

Latest: **v1.4.0** – all files and checksums are on the [Releases page](https://github.com/Bensalk/cipher-desk/releases). Release notes are in [CHANGELOG.md](CHANGELOG.md).

| System | Download | |
|---|---|---|
| **Android 10+** | [cipher-desk-1.4.0-android.apk](https://github.com/Bensalk/cipher-desk/releases/download/v1.4.0/cipher-desk-1.4.0-android.apk) | Allow installing from your browser or file manager when asked |
| **Windows 10/11** (installer) | [cipher-desk-1.4.0-windows-x64.msi](https://github.com/Bensalk/cipher-desk/releases/download/v1.4.0/cipher-desk-1.4.0-windows-x64.msi) | Installs for your user only; no administrator rights needed |
| **Windows** (portable) | [cipher-desk-1.4.0-windows-x64-portable.zip](https://github.com/Bensalk/cipher-desk/releases/download/v1.4.0/cipher-desk-1.4.0-windows-x64-portable.zip) | Unzip anywhere and run `cipher_desk.exe` |
| **Debian / Ubuntu** | [cipher-desk_1.4.0_amd64.deb](https://github.com/Bensalk/cipher-desk/releases/download/v1.4.0/cipher-desk_1.4.0_amd64.deb) | `sudo apt install ./cipher-desk_1.4.0_amd64.deb` |
| **Other Linux** | [cipher-desk-1.4.0-x86_64.AppImage](https://github.com/Bensalk/cipher-desk/releases/download/v1.4.0/cipher-desk-1.4.0-x86_64.AppImage) | Make it executable and run it |

- Check a download with `SHA256SUMS.txt` from the same release (`sha256sum -c --ignore-missing SHA256SUMS.txt`, or `Get-FileHash` on Windows).
- Updates install over the existing app and keep your connections. On a computer that shares its screen, press **Update** on the *Share screen* page afterwards.

### Windows says "unknown publisher"

Windows may show *Windows protected your PC* or *Unknown publisher* when you open the installer. That is because the Windows files are **not code-signed**: a signing certificate costs money every year, and Cipher Desk is a free project. The warning means that Windows doesn't know who made the file, not that it found something bad. Check yourself that your download is the real file:

1. Download only from this repository's [Releases page](https://github.com/Bensalk/cipher-desk/releases), and open `SHA256SUMS.txt` from the same release.
2. In the folder with the download, open PowerShell and run:
   ```powershell
   Get-FileHash .\cipher-desk-1.4.0-windows-x64.msi
   ```
3. Compare the long number with the one beside the same file name in `SHA256SUMS.txt`. Capital or small letters don't matter.
4. If they are the same, open the file and choose **More info → Run anyway**. If they differ, delete the file and download it again.

## Building

Every push is built and tested on GitHub Actions (Windows, Linux and Android), including live tests against local RDP test computers, fuzzing and security scans.

```bash
# Requirements: Rust 1.97.0 (pinned in rust-toolchain.toml), Flutter stable,
# and for Android the Android SDK + NDK with Java 17
$ sh scripts/install-hooks.sh                # secret-scanning pre-commit hook
$ cargo test --workspace                     # Rust core tests
$ cargo install flutter_rust_bridge_codegen --version 2.13.0 --locked
$ cd app
$ flutter_rust_bridge_codegen generate --no-add-mod-to-lib
$ flutter pub get
$ flutter run -d linux                       # or: -d windows, or an Android device
```

- Shared Rust core: `rust/core` (built on [IronRDP](https://github.com/Devolutions/IronRDP) and rustls); bridge to Flutter: `rust/bridge`.
- Flutter app for every platform: `app/`. Installers and portable packages: `packaging/`.
- Live tests, fuzzing and release builds: see [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/RELEASING.md](docs/RELEASING.md).

<details>
<summary>Repository layout</summary>

| Path | Contents |
|------|----------|
| `rust/core` | Shared Rust core: connection engine (TLS + NLA, certificate pinning, input, reactivation), security and logging policy, secrets handling, form validation, status and error messages |
| `rust/bridge` | flutter_rust_bridge API layer used by the Flutter UI |
| `app/` | Flutter app (Windows, Linux, Android) |
| `app/rust_builder` | Builds the Rust library for each platform (Cargokit, from flutter_rust_bridge) |
| `scripts/` | Git hooks, security policy checks, test hosts, release build helper |
| `rust/fuzz` | Fuzzers for our parsers of untrusted input (test-only, separate workspace) |
| `tools/rdp-test-host` | Test-only RDP host (NLA + scriptable clipboard) for live tests; never shipped |
| `tools/icon` | Draws the app icon (original artwork) for every platform |
| `tools/syntax-check` | Syntax-only Dart/Kotlin checker for machines without Flutter (optional) |
| `packaging/` | Installers and portable packages: Linux `.deb`/AppImage, Windows MSI (WiX)/portable ZIP, icons |
| `docs/` | How-to-use guide, host setup, threat model, security review, releasing, progress record, plan |

</details>

## Privacy & Security

- **No accounts, no tracking.** Cipher Desk has no analytics, telemetry or ads, and there is no Cipher Desk server: it talks to your computers directly.
- **Passwords stay on your device.** Saved connection passwords live only in the operating system's secure storage. They are never written to the app's files, never exported, and never logged. Setting up or changing Share screen's own sharing password briefly uses a short-lived handoff file in your own app folder instead, locked to your account and deleted right after use (see `docs/THREAT_MODEL.md`).
- **Identity checked every time.** Each computer's certificate is pinned after you approve it; a changed certificate blocks the connection.
- **Clipboard per connection**: on for new Share screen connections, off for others until you turn it on; easy to turn off, or to limit to one direction. Screenshots of the app are blocked on Android and Windows by default. While sharing its screen, the Cipher Desk window is always hidden from the viewer.
- **VNC only where it is safe.** VNC isn't encrypted, so it is used only with addresses on your own network or Tailscale.
- **Android permissions, and why:**

  | Permission | Why |
  |---|---|
  | Internet | Connects to your computers |
  | View network connections | Says in a problem report how the device is connected (Wi-Fi or mobile data, never the network's name) |
  | Notifications / foreground service | Keeps a session open while you switch apps, and shows that a session is open |

  Windows and Linux need no special permissions; Windows Hello is used only to confirm a saved password.
- **Only install from this repo's [Releases](https://github.com/Bensalk/cipher-desk/releases).** Each release lists the SHA-256 of every file and the Android signing certificate, so you can check your download. The official Android signing certificate SHA-256 is:
  `B3:30:E4:86:BD:9A:5D:4C:D7:C3:1B:BF:72:54:E2:B3:09:DD:8C:05:23:81:07:42:79:E4:E9:3B:91:D4:14:CE`
  Android refuses updates signed with any other key, so a fake APK can't replace the real app.
- How it was checked: [threat model](docs/THREAT_MODEL.md) and [security review](docs/SECURITY_REVIEW.md). Setting up the remote computer safely: [docs/HOST_SETUP.md](docs/HOST_SETUP.md).
- Found a security problem? Report it privately, see [SECURITY.md](SECURITY.md).

## Related

- [Crosshair](https://github.com/Bensalk/crosshair) – Bensal's light crosshair overlay for FPS games on Android.
- [GST Calculator](https://github.com/Bensalk/gst-calculator) – Bensal's offline GST calculator for Android and Windows.

## License

Open source under the [Apache-2.0](LICENSE) licence. Third-party components are listed in [NOTICE](NOTICE).
