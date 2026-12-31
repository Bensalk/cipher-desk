# How to use Cipher Desk

A step-by-step guide, from installing the app to your first secure connection. Back to the [README](../README.md).

- [1. Install](#1-install)
- [2. Add a computer](#2-add-a-computer)
- [Share this screen (Windows)](#share-this-screen-windows)
- [3. The first connection: check the certificate](#3-the-first-connection-check-the-certificate)
- [4. During a session](#4-during-a-session)
- [5. Settings](#5-settings)
- [6. Portable copies](#6-portable-copies)
- [7. Uninstall](#7-uninstall)
- [8. Troubleshooting](#8-troubleshooting)

---

Before you start, choose a [connection method](CONNECTION-METHODS.md) and follow
its tutorial to set up the computer you want to connect to:
[Share screen](methods/SHARE-SCREEN.md) ·
[Private Remote Desktop](methods/PRIVATE-REMOTE-DESKTOP.md) · [VNC](methods/VNC.md).
Only connect over your own network or a VPN such as Tailscale.

## 1. Install

Download from the project's **Releases** page and check the file against
`SHA256SUMS.txt` (`sha256sum -c --ignore-missing SHA256SUMS.txt` on Linux, `Get-FileHash` on Windows).

| System | File | Notes |
|--------|------|-------|
| Windows 10/11 (64-bit) | `cipher-desk-<version>-windows-x64.msi` | Installs for your user only (no administrator rights), adds a Start-menu entry and, if you keep it ticked, a desktop shortcut. Installing a newer version upgrades in place. |
| Windows, no install | `cipher-desk-<version>-windows-x64-portable.zip` | Unzip anywhere (e.g. a USB drive) and run `cipher_desk.exe`. See *Portable copies*. |
| Debian / Ubuntu | `cipher-desk_<version>_amd64.deb` | `sudo apt install ./cipher-desk_<version>_amd64.deb`. Adds an app-menu entry. |
| Other Linux | `cipher-desk-<version>-x86_64.AppImage` | Make it executable and run it. |
| Android 10+ | `cipher-desk-<version>-android.apk` | Allow installing from this source when asked. Compare the signing certificate with the one in the release notes. |

The Windows files are **not code-signed**, so Windows may warn you about an unknown
publisher; the [README](../README.md#windows-says-unknown-publisher) explains why and how to
check the file first.

**Updating a computer that shares its screen:** after installing the new version, open the
**Share screen** page there and press **Update**. A device connected to it at that moment is
disconnected and comes back by itself.

## 2. Add a computer

**New connection** → choose the **method** (*Which method should I use?* helps),
then enter a name (optional), the computer's name or IP address, the port (leave
empty for the method's usual port) and the username (`user`, `DOMAIN\user` or
`user@domain`; VNC has none). Optional:

- **Save password** — tick it and type the password to keep it in this device's secure
  storage (Windows Credential Manager, the Linux keyring, the Android Keystore), never
  in the app's files. Windows asks for Windows Hello and Android for your
  fingerprint/face/screen lock before it is used; Settings has a choice for how often. Without it, you type the password
  each time you connect.
- **Copy and paste (text and files)** (Share screen and Private Remote Desktop) — off by
  default, except that a new Share screen connection starts with it on. When it is on,
  text you copy on this device is sent to the remote computer and text the remote
  computer copies appears on this device, and files and folders copied in File Explorer
  can be pasted on the other computer (Windows). You can allow one direction only.
- **Send files** (Private Remote Desktop, Windows host only) — drag a file onto the
  session window or tap the *Send file* button in the toolbar to copy it to the remote
  computer's desktop. Files up to 256 MB; one at a time.
- **Wake-on-LAN MAC address** — lets you wake the computer from the connection's menu
  (same local network only).

**Check readiness** in the connection's menu tests whether the computer answers and
whether everything is set up.

| New connection | Connection menu | Check readiness |
|:---:|:---:|:---:|
| <img src="screenshots/phone-new-connection.png" width="230"> | <img src="screenshots/phone-connection-menu.png" width="230"> | <img src="screenshots/phone-readiness.png" width="230"> |

## Share this screen (Windows)

The **Share screen** tab lets your phone or another computer see and control this
Windows computer's screen while it stays visible here. Tap **Start sharing**, then
connect from the other device with the method **Share screen** and the details the
page shows. The full tutorial: [methods/SHARE-SCREEN.md](methods/SHARE-SCREEN.md).

## 3. The first connection: check the certificate

The first time, the app shows the computer's **certificate fingerprint** and has not
sent anything yet. Compare it with the fingerprint shown on that computer
(`HOST_SETUP.md` §2, or the *identity code* on the Share screen page). Only trust
it if they match. VNC has no certificate; use it through Tailscale.

If a computer you trusted later shows **"Warning: computer identity changed"**, the
connection is blocked and no password is sent. This can follow a Windows reinstall,
but it can also mean someone is intercepting the connection. Only use **"I know why
it changed — trust the new certificate"** after checking the new fingerprint on the
computer itself.

<p align="center"><img src="screenshots/desktop-certificate.png" width="640" alt="Check this computer's identity"></p>

## 4. During a session

- **Keyboard and mouse** work as usual on a computer. The **keyboard icon** in the top bar
  opens Cipher Desk's own Windows-style keyboard on every device, with
  Windows, Esc, F1–F12, arrows and a number pad; Ctrl, Alt, Shift and Win stay held for
  the next key (Ctrl+C, Alt+Tab). The small floating button (drag it anywhere, also there
  in full screen) opens **Send clipboard** (Android), **Send a file** and **Report Problem**.
- **Keyboard:** tap the keyboard icon next to *Full screen* to open Cipher Desk's
  own Windows-style keyboard. It floats over the picture (so the picture never gets
  smaller): drag it by the dots on its top strip, and change its size with the size
  button (four sizes; it starts at the second smallest). A number pad shows beside it (digits,
  + − * /, =, Tab, Enter and arrows); the number-pad button switches between keyboard and number pad, the number pad
  alone (a small pad you can drag anywhere), and the keyboard alone. The number pad always
  types numbers, whatever Num Lock is set to. It has every PC key: Esc, F1–F12, Tab, Caps, Ctrl, Win, Alt, arrows, Del, and
  Ins/Home/End/PgUp/PgDn and PrtSc on the top strip. Ctrl+Alt+Del is not on it: Windows
  ignores it when sent by another program (use Ctrl+Shift+Esc for Task Manager). Ctrl, Alt, Shift and Win
  stay held until the next key (tap one again to let go), so Ctrl+C or Alt+Tab work.
  Backspace and the arrows repeat while held. For other languages, voice or emoji,
  the globe button switches to your phone's own keyboard. Tap the keyboard icon again
  to close any keyboard. In full screen, the icon is in the controls button.
- **Caps Lock, Num Lock and Scroll Lock** (Windows and Linux): pressing them changes
  them on the remote computer too, and from the first key you press the remote
  computer follows the lights on your keyboard, so the two stay in step.
- **Number pad** (Windows and Linux): follows the Num Lock light on **your** keyboard,
  like a normal keyboard. Light on: it types numbers. Light off: it works as arrows,
  Home, End, Page Up and Page Down.
- **Report Problem** (the bug button, while connected: at the top on Windows and
  Linux, and at the end of the keys bar in full screen everywhere): saves a log of
  this session to send to the developer. It says what kind of device and network
  connection was used (processor, graphics chip, Wi-Fi signal and the like). Never contains
  passwords, typed or copied text, network addresses, the Wi-Fi's name, your user name or
  the names of copied files.
- **Picture quality** (in the top bar, or when you edit a connection):
  *Best quality* shows the exact picture at all times, but video and scrolling can be jerky.
  *Smooth* (Share screen; Windows and Android viewers) has sharp text and smooth video and scrolling, made
  by the graphics chips; where that can't be used you get Best quality. Tap *Smooth* in the top bar to see the picture's size and
  how many pictures a second arrive right now. *Balanced* is slightly
  softer and uses less data. *Speed* is for very slow connections.
- **Touch screens:** tap to click, **double-tap to double-click** (open a file or folder),
  long-press to right-click, drag to drag, and move **two fingers up or down to scroll**.
  While you touch, a small Windows-style pointer shows exactly where your finger is (its
  tip is where the click goes); it goes about a second after you lift your finger. It is
  the size of the Windows pointer in the picture; **Settings → Touch pointer → Larger**
  makes it 1.5 times bigger, and **Off** turns it off (use this if the other computer
  already shows its own pointer where you touch, so you do not see two).
  Pinch to zoom up to 4×; the zoom button shows the
  whole screen again.
- **Mouse** (also one connected to a tablet): your own pointer takes the shape of the other
  computer's, so you see one pointer that moves without delay. With *Share this screen* both
  sides need version 1.2.58 or newer for this; otherwise the picture shows a second pointer.
- **Phones and tablets** get a landscape desktop (up to 1920×1080); turn the device
  sideways for the biggest view. The picture is enlarged to fit the screen; the view
  button in the top bar has the other sizes.
- **View:** the size you choose with the view button is remembered for each connection.
- **Clipboard** (if allowed): icons in the title bar show the active direction. On
  Android, text you copy on the phone is sent when you return to the app or tap *Send
  clipboard*. Text copied on the remote computer appears in this device's clipboard too.
- **File transfer** (Private Remote Desktop, Windows host): drag a file onto the window
  or tap *Send file* in the toolbar. A bar at the top shows the progress, for files
  sent to the remote computer and for files coming from it; one file at a time, up
  to 256 MB. The progress shows in a small see-through box you can drag anywhere;
  tap its arrows button to fold it into a smaller chip (tap the chip to open it
  again). The X stops the copy in either direction; the half-copied file is
  deleted and files that already finished are kept.
- **When the connection breaks during a copy** (Share screen), the copy goes on by itself
  after connecting again, from where it stopped, as long as Cipher Desk stays open. If
  the file changed meanwhile, it starts again. A copy nobody comes back for is deleted
  after 30 minutes. Both computers need version 1.2.66 or newer.
- **Files copied to an Android device** (Share screen) go to **Download/Cipher Desk**, where
  the Files app shows them; the message has buttons to open or share them. A file with
  the same name is never replaced: the new one gets a number.
- **List of received files:** the button with the tick over a line, beside the search box on
  the first page and in the session's panel, shows the last 100 files with date and
  connection. On Android tap one to open it; on Windows *Copy* puts it on the clipboard
  again while Cipher Desk still has it. *Clear this list* deletes no files.
- **Files copied to a Windows computer** wait in Cipher Desk's Received folder until you
  paste them. They are deleted there one hour after the last file arrived, or when a newer
  copy replaces them. What you have pasted stays where you put it.
- **Computer in use** (Share screen, password): if another device is connected to the shared
  computer, you are asked what to do. *Watch* shows you the screen while that device stays in
  control: your mouse, keyboard, copy and paste and files do nothing there. One device can
  watch at a time, and it may go on when the other one leaves. *Take control* (at the top
  while you watch, and in the full-screen controls) gives you the mouse and keyboard, and the
  other device goes on watching; it can take control back the same way, as often as you like.
  Both screens stand still for a moment then, nobody signs in again, and a file being copied
  stops. If the network or the shared computer is too busy for two, the device that watches
  gets fewer pictures, never softer ones. *Take over* disconnects the device in control, which is told
  so and doesn't come back by itself; a file being copied there stops. *Cancel* leaves
  everything as it is. The shared computer and your device need version 1.2.72 or newer to
  watch and 1.2.73 or newer for *Take control* (an older device in control is disconnected
  instead), all of them 1.2.69 or newer to take over. With *Ask to connect*, the person at the
  computer decides, so nobody can watch or take over.
  <p align="center"><img src="screenshots/desktop-computer-in-use.png" width="480" alt="Watch, take over or cancel"> <img src="screenshots/desktop-watching.png" width="480" alt="Watching, with Take control"></p>
- **Ask before another device takes control** (switch on the Share screen page, off at
  first): whoever is in control is asked *Give control?* before another device takes control
  or takes over. No answer in 30 seconds means No. Meant for several people; leave it off if
  you use the computer alone from several devices, because nobody can answer on a device you
  left connected. The shared computer and all devices need version 1.2.74.
- **Sound of the shared computer** (Share screen; Windows and Android viewers, off at first):
  on the shared computer turn on *Let the other device hear this PC* on its Share screen page,
  and on the device you connect from *Settings → Sound → Play sound from the other computer*.
  A **speaker button** in the session (on phones in the panel of the small floating button; in
  full screen in the controls button) silences it until you tap it again or connect anew. The
  shared computer's own speakers stay on, and no microphone is ever used.
  On a slow line the sound gives way to the picture and the mouse. A device that only watches
  hears nothing. Always-on sharing and sharing started by hand each have their own switch.
  Both sides need version 1.4 or newer.
- **Network drops:** the app reconnects by itself (up to 6 tries in about 1.5 minutes) to the same computer
  with the same certificate. It never retries a wrong password.
- **Idle:** sessions end after 30 minutes without input (change it in Settings).
- **Android:** the screen stays on from connecting until the session ends, while the app is in front. A notification shows while a session is open. If you leave the app for
  5 minutes, the session ends; tap **Reconnect** when you come back.

<p align="center"><img src="screenshots/desktop-session.png" width="640" alt="A remote session with the key bar"></p>

## 5. Settings

Theme · hide the status bar (Android, off by default; swipe down from the top edge to see it for a moment) · touch pointer (Off, Normal or Larger) · block screenshots (Android and Windows, on by default) · share clipboard for new
connections · when to ask again for Windows Hello, the fingerprint or the screen lock for
saved passwords (every time, or after 15 minutes, 1 hour or 8 hours; on Windows also never, for a
computer only you use; the time also goes on while Cipher Desk is closed, until you restart
or sign in to Windows again) · idle disconnect · **trusted
computers** (the computers you have approved, with the names of your connections; view or forget fingerprints) · **remove all saved passwords** ·
connection history · export / import · what each error message means.

**Export** contains names, addresses, ports and usernames, never passwords. Imported
connections always start with clipboard sharing off.

| Settings | About | Connection history |
|:---:|:---:|:---:|
| <img src="screenshots/phone-settings.png" width="230"> | <img src="screenshots/phone-settings-about.png" width="230"> | <img src="screenshots/phone-history.png" width="230"> |

## 6. Portable copies

- **Windows portable ZIP:** the `portable.txt` file next to the app keeps your
  connections, settings and trusted certificates in a `data` folder beside it.
- **Linux AppImage:** create a folder named like the AppImage plus `.data` (for example
  `cipher-desk-1.3.1-x86_64.AppImage.data`) next to it to do the same.

Passwords are never written to the drive. "Save password" is off by default; if you
turn it on, the password is stored on the computer you are using, not on the drive,
and the app tells you so. Use **Settings → Remove all saved passwords** before leaving
a computer that isn't yours. Anyone who finds the drive can see your computer names and
usernames, so keep it safe.

## 7. Uninstall

| System | How | Saved passwords |
|--------|-----|-----------------|
| Windows (MSI) | *Settings → Apps → Cipher Desk → Uninstall* | Removed automatically for your user |
| Windows portable | Delete the folder | Use *Remove all saved passwords* first |
| Debian / Ubuntu | `sudo apt remove cipher-desk` | Use *Remove all saved passwords* **before** uninstalling (a package cannot reach your keyring) |
| AppImage | Delete the file (and its `.data` folder) | Use *Remove all saved passwords* first |
| Android | Uninstall the app | Removed automatically by Android |

Connections and settings are kept after uninstalling on Windows and Linux, so a
reinstall finds them. To remove them too, delete the app's folder:
`%APPDATA%\Cipher Desk contributors\Cipher Desk` on Windows, or
`~/.local/share/io.github.bensalk.cipherdesk` on Linux.

## 8. Troubleshooting

Every error message says what to do next; *Settings → What error messages mean*
lists them all. Common ones:

| An error with advice | All error messages |
|:---:|:---:|
| <img src="screenshots/phone-wrong-password.png" width="230"> | <img src="screenshots/phone-error-help.png" width="230"> |


- **Computer didn't respond** — it is off or asleep, you are not on the same network or
  VPN, or a firewall blocks the port (3389, 3395 for Share screen, 5900 for VNC).
- **VNC works only on your own network** — use the computer's local or Tailscale
  (`100.`) address.
- **Secure connection not supported** — turn on Network Level Authentication on the
  computer (`HOST_SETUP.md` §2).
- **Remote Desktop isn't available** — Windows Home cannot accept connections.
- **Wrong username or password** — saved passwords are not retried automatically, to
  avoid locking the account.
