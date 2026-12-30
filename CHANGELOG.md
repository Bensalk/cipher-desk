# Changelog

Download any version from the [Releases page](https://github.com/Bensalk/cipher-desk/releases).

## v1.2.75 (30 Dec 2026) — test build

### Fixed
- Smooth: when only a part of the screen moved, the shared computer sometimes thought it was too slow for 60 pictures a second and stayed at 30 for a while. It now looks at how busy it really is.

### Changed
- Shorter logs: one line a minute about the picture instead of one every 5 seconds, and only what matters about copy and paste. A log covers a much longer time now.

## v1.2.74 (30 Dec 2026) — test build

### Added
- **Ask before another device takes control** (Share screen page of the shared computer, off by default): whoever is in control is asked "Give control?" before another device takes control or takes over. No answer in 30 seconds means No. The shared computer and all devices need this version (press Update on the sharing PC).

### Changed
- **Smooth: 60 pictures a second are steadier and tried more often**, also on busy Wi-Fi where pictures take a little longer. If it doesn't work, it goes back to 30 by itself. Resolution and sharpness stay the same. This needs only the shared computer to be updated.
- A device that watches and is the only one left can get 60 pictures a second too.
- A device that watches gets fewer pictures only when that really helps the one in control.

## v1.2.73 (29 Dec 2026) — test build

### Added
- **Take control** (Share screen with the password): while you watch, one tap gives you the mouse and keyboard, and the other device goes on watching. It can take control back the same way, without signing in again. The shared computer and both devices need this version (press Update on the sharing PC); an older device in control is disconnected instead.

### Changed
- **The device in control comes first.** When the network or the shared computer is too busy for two devices, the one that watches gets fewer pictures for a while (never softer ones).

## v1.2.72 (29 Dec 2026) — test build

### Added
- **Watch** (Share screen with the password): if another device is connected to the shared computer, you can now also watch. You see the screen while the other device stays in control and goes on as before; your mouse, keyboard, copy and paste and files do nothing there. One device can watch at a time. The shared computer shows who watches, and its history lists it. The shared computer and the watching device need this version (press Update on the sharing PC).

### Changed
- **Windows: the time before Windows Hello is asked again now goes on while Cipher Desk is closed.** After a restart, a new sign-in to Windows or a change of the clock it asks once again. Only the time is saved, never a PIN or password.
- Several devices that connect to a computer in use get their answer at the same time instead of one after the other.

### Fixed
- **Smooth: the picture could stand still after the shared computer's screen changed its resolution during a session**, mostly on slow connections (press Update on the sharing PC).

## v1.2.71 (29 Dec 2026) — test build

### Changed
- **Trusted computers** (Settings) shows the names of your saved connections, and each computer only once with all its addresses. *Forget* forgets all of them.

## v1.2.70 (29 Dec 2026) — test build

### Added
- **Trusted devices** (Share screen page): shows the devices that may connect without asking and the ones remembered after the authenticator code, with name and date, and removes one or all of them. A removed device is disconnected. Entries from older versions may show an address only, or no name until the device connects again.
- **Windows: choose when to ask again for saved passwords** (Settings): every time, after 15 minutes, 1 hour or 8 hours, or never on a computer only you use. It replaces the on/off switch for Windows Hello; if that was off, it is now *Never*. Except with *Never*, it asks once again after the app was closed.

### Changed
- **Windows: received files are deleted from Cipher Desk's Received folder one hour after the last one arrived.** What you have pasted stays where you put it.

### Security
- A sharing password you make up yourself needs at least 10 characters. One you set earlier keeps working.
- The names of the files copied last from a shared computer are kept in the sharing service's locked folder (press Update on the sharing PC).
- The reader for the header of the video stream is now part of the automatic tests with random damaged data.

## v1.2.69 (28 Dec 2026) — test build

### Added
- **Take over from another device** (Share screen with the password): if another device is connected to the shared computer, you are asked whether to take over instead of waiting without an answer. The other device is disconnected, is told why, and doesn't reconnect by itself. The question only comes after the password and the authenticator code were right. The shared computer and both devices need this version (press Update on the sharing PC). *Ask to connect* works as before.
- **Android: choose when to ask again for saved passwords** (Settings): every time as before, or after 15 minutes, 1 hour or 8 hours. The passwords stay encrypted with a key that Android only opens after your fingerprint, face or screen lock.

### Changed
- After the connection broke, a device gets its place on the shared computer back at once, even if that computer hasn't noticed the break yet.

## v1.2.68 (28 Dec 2026) — test build

### Added
- **The view is remembered for each connection** (*Fit to screen*, *Original size* and so on), on every device separately.
- **A list of received files**: the last 100 files copied from other computers, with date and connection. The button is beside the search box and in the session's panel. On Android a tap opens a file, and it can be shared; on Windows it can be put on the clipboard again until a newer copy replaces it. Clearing the list deletes no files.

## v1.2.67 (27 Dec 2026) — test build

### Added
- **A notice when the shared computer has an older Cipher Desk** than this device (Share screen), once per session. Computers before v1.2.67 can't say which version they have.

### Changed
- **The mouse of the shared computer itself no longer runs behind on the viewing device.** Since v1.2.65 its movements were shown up to 0.3 seconds later to hide gaps of the line, so the pointer still moved after the hand had stopped. Now it goes straight to the newest place; on an uneven line it can jump a little.
- **Copying files from the shared computer no longer holds up its picture and pointer** (needs Update there): files are read beside the connection. The sharing service's log gets one line every 10 seconds of copying instead of two for each piece.

### Security
- Linux: updated the part that talks to the system's password store (zbus 6.9, RUSTSEC-2026-0724): another program on the same computer could cut Cipher Desk off from the store until it was restarted.

## v1.2.66 (27 Dec 2026) — test build

### Added
- **A file copy goes on after the connection broke** (Share screen, both directions). The unfinished file is kept, and after connecting again the copy goes on from where it stopped; files that were already finished are not copied again. It checks first that the files are still the same (name, size, date and the last part already copied) and starts again if not. The unfinished file is deleted when you cancel, copy something else, or don't come back within 30 minutes. Works while Cipher Desk stays open; both sides need this version (press Update on the sharing PC).

## v1.2.65 (27 Dec 2026) — test build

### Changed
- **The mouse of the shared computer itself moves more evenly on the viewing device.** While it moves, the viewing device sends tiny messages, so its Wi-Fi or mobile line doesn't rest and hand over the movements in bunches. This ends 2 seconds after the last movement and only happens with Share screen. On an uneven line the pointer is also shown a little later (up to about 0.2 seconds), which hides the gaps. Only the viewing device needs this version; your own mouse, touch and typing are unchanged.

### Removed
- Android: the request to keep the Wi-Fi awake from v1.2.64, and its permission (WAKE_LOCK). It didn't help.

## v1.2.64 (27 Dec 2026) — test build

### Changed
- **Android: the Wi-Fi stays awake while someone moves the mouse at the shared computer itself**, so its pointer no longer lags and jumps now and then. It may rest again a few seconds later, to save battery. Android needs a new permission for it (WAKE_LOCK); nothing is asked. Only the Android device needs this version.

## v1.2.63 (27 Dec 2026) — test build

### Changed
- **Smoother video when other parts of the screen stand still.** With many still spots in or beside a video, the viewing device's processor had to make the colours of the whole picture; now its graphics chip keeps making the video's colours, and the processor only those of the still spots. Sharpness is unchanged.

### Fixed
- **The mouse of the shared computer itself, seen on the viewing device, no longer stops and jumps** (needs Update on the sharing PC too). Slow movements were sent in steps of a few pixels; now every step is. And places that arrive in bunches, as over Wi-Fi or mobile data, are shown in the rhythm they were made in, a moment later.
- That mouse no longer makes the viewing device draw a kept video picture again and again.
- **Android: at least 120 Hz while a mouse moves, where the device allows it.** Devices that don't give their fastest speed are asked for 120 Hz instead, also while only the shared computer's own mouse moves. Report Problem shows the real speed.

## v1.2.62 (27 Dec 2026) — test build

### Changed
- **The sharing PC sends small changes at once** (needs Update there): typed letters, small screen changes and the pointer moved at the shared computer itself no longer wait until the viewing device has confirmed the change before. It should help most over the internet. Viewing devices can stay on v1.2.61.

## v1.2.61 (27 Dec 2026) — test build

### Fixed
- **The pointer moves smoothly when someone uses the mouse at the shared computer itself.** Since v1.2.58 its places were shown in bunches, about 18 times a second, so it jerked; now each one is shown at once and the pointer glides between them. Only the viewing device needs this version.

## v1.2.60 (26 Dec 2026) — test build

### Fixed
- **Android: the screen stays on during a session**, from the moment you connect until it ends, whatever the device's own time limit is. If a device still turns it off, Report Problem now shows it.

## v1.2.59 (26 Dec 2026) — test build

### Changed
- **Android: smoother pointer with a real mouse.** While you move a mouse during a session, the app asks for the screen's full speed (for example 144 Hz). Some devices decide differently; Report Problem now shows the real speed.
- **The pointer glides on the sharing PC's own monitor** (needs Update there): it moves in small even steps between your movements instead of jumping. Clicks and drags stay exact.

## v1.2.58 (26 Dec 2026) — test build

### Changed
- **One mouse pointer instead of two, without any delay** (needs Update on the sharing PC too): with a real mouse, your own pointer now takes the shape of the other computer's (arrow, hand, text, resize arrows), and the picture no longer shows a second one that follows behind. With Windows Remote Desktop connections your pointer takes those shapes too. If either side is older, everything stays as it was.
- Touch works as before: tap, long-press, drag, two-finger scroll, pinch, the touch pointer and the keyboards.
- **Android: movements of a real mouse are sent as they happen**, not once per screen refresh.

## v1.2.57 (26 Dec 2026) — test build

### Fixed
- **The mouse on the other computer follows without waiting** (viewer): movements, clicks and keys now go out at once. Before, they waited for the next picture, so the pointer moved in small steps.
- **60 pictures a second come back sooner** (host: needs Update on the sharing PC): after a busy scene they are tried again after about 10 seconds where they had worked, instead of after up to 10 minutes. One bad start no longer keeps the picture at 30, and another screen size no longer makes the sharing PC forget that 60 works. The picture stays as sharp as before.

## v1.2.56 (26 Dec 2026) — test build

### Added
- **See what you get:** with Smooth, the top bar shows the picture's size and the pictures per second (on phones: tap *Smooth*).

### Changed
- **Smooth is first in the quality list, and new Share screen connections start with it** (Windows and Android; saved connections keep their level).
- The view menu starts with the default view.
- **Android: the screen stays on** while a session is open and the app is in front.
- **60 pictures a second are used more often** (host: needs Update on the sharing PC): short network hiccups no longer end them, they come back sooner, and fast viewers get a try at larger sizes such as 2K too.

### Fixed
- At 60 pictures a second, two that arrived close together were shown as one.
- After a passing trouble with the graphics driver, the sharing PC goes back to the fast way of making video instead of staying with the slower one.

## v1.2.55 (25 Dec 2026) — test build

### Changed (Android viewer)
- **Files copied to a phone or tablet go to Download/Cipher Desk.** Before, they stayed in the app's private folder, where nothing could open them. The message now has buttons to open or share the file, and a file with the same name is never replaced. No extra permission is needed.
- **The remote picture fills the screen.** The new view "Fit to screen" enlarges it evenly, without changing its shape, and is the default on phones and tablets.

### Added
- **"Fit to screen" in the view menu on Windows and Linux.** The default there stays "Shrink to fit", which never enlarges and so keeps text sharp.

## v1.2.54 (25 Dec 2026) — test build

### Fixed (Android viewer)
- **The device's graphics chip can make the colours of Smooth pictures on newer devices too.** Some of them keep every picture slightly compressed, and the check before the first use took that for wrong colours, so the processor had to do the work. The check now tells the two apart, and the Report Problem log gives its numbers.

### Changed (host: needs Update on the sharing PC)
- **60 pictures a second come back sooner.** Where they had worked for at least 10 seconds before a harder moment, they are tried again after a minute instead of ten. Viewers that never managed them keep the long wait.

## v1.2.53 (25 Dec 2026) — test build

### Added (Android viewer)
- **Smooth on Android phones and tablets.** The device's own graphics chip unpacks the video, as on Windows: sharp text, and smooth video and scrolling, with a Cipher Desk Share screen on the other side. Before it is used, the graphics chip has to show a small built-in test film correctly; a device that can't gets Best quality, as before. Settings says which one it is.
- **The Report Problem log says how the device is connected** (Wi-Fi or mobile data, its speed and signal; never the network's name). This needs Android's "view network connections" permission, which Android grants without asking.

## v1.2.52 (25 Dec 2026) — test build

### Changed
- **"Video (test)" is now called "Smooth"**, and every picture quality level says in one line what it is for. Saved connections keep their choice.
- **Private things stay out of the logs.** Network addresses show as "device 1", "device 2", your user name in folder paths as "(user)", and copied files only as a number and size. This holds for the Report Problem log and for the sharing PC's logs from now on; older log files are not changed.

### Added
- **The logs say what they come from**: processor, graphics chips, memory, screens, Windows version, and the connection (Ethernet or Wi-Fi, its speed and signal, and whether Tailscale is direct or relayed). Never the Wi-Fi's name or your location.
- **The sharing PC's log says why 60 pictures a second are not used** when the screen shows that many (needs Update on the sharing PC).

## v1.2.51 (25 Dec 2026) — test build

### Fixed (host: needs Update on the sharing PC)
- **The fast screen capture is let go when a viewer disconnects.** After a connection through "Ask to connect", one with the password (or the other way round) got the slower capture until the service restarted, because Windows gives it to a program only once.
- **The picture stays sharp when the sharing PC itself is overloaded.** Slow answers were taken for a full line, and the picture quality went down although the line had room.

### Changed (host)
- **The sharing PC's service goes before ordinary programs when that PC is fully busy**, so pictures, typing and the mouse wait less.
- **60 pictures a second are tried only when the viewer is fast enough** (seen while it runs at 30), and not again soon after a viewer or line couldn't take them. Each try cost a slow viewer a short freeze.

## v1.2.50 (25 Dec 2026) — test build

### Added (host: needs Update on the sharing PC)
- **Automatic 30 or 60 pictures a second.** At the Video level, when the screen really shows about 60 new pictures a second (a 60 fps video, scrolling) and the sharing PC, the line and the viewer all keep up, video goes out at 60 a second. If one of them can't keep up, it returns to 30 by itself, before the picture gets less sharp, and tries again later. There is nothing to set. The log says when it changes and why.

### Changed
- **Moving pictures no longer get smaller on a full line** (added in v1.2.49): on a real mobile line it made them smaller too early, didn't return to full size, and hardly more pictures arrived.

## v1.2.49 (24 Dec 2026) — test build

### Improved (host: needs Update on the sharing PC)
- **Smoother and quicker over a weak internet line.** At the Video level, when the line was full, the sharing PC went on making pictures at full size, so few of them arrived and typing and clicks waited behind them. Now moving pictures get smaller while the line is full, so more of them arrive, sooner. They look slightly softer meanwhile; still text and icons stay exact. It goes back to full size when the line allows, and undoes itself if smaller pictures don't help. Good lines are not affected.

## v1.2.48 (24 Dec 2026) — test build

### Improved (host: needs Update on the sharing PC)
- **The sharing PC keeps video pictures on its graphics chip.** At the Video level, each screen picture was copied from the graphics chip to memory, compared and recoloured by the processor, and copied back to be compressed. Now the graphics chip does all of that itself, and only parts that need an exact copy (small changes, still text) are read into memory. Cipher Desk first checks the graphics chip with a small test picture; if it can't do this, pictures come through memory as before. Picture quality is unchanged. The log says how many pictures stayed on the graphics chip.

## v1.2.47 (24 Dec 2026) — test build

### Improved (viewer)
- **The graphics chip now does nearly every video picture.** Until now, a few still squares inside a video, or a video in only part of the screen, sent the whole picture back to the processor. Now the graphics chip does the video, and the processor only the squares left over. Both are shown together, and the picture is the same as before.

## v1.2.46 (24 Dec 2026) — test build

### Improved (viewer)
- **Smoother full-screen video on slower computers.** At the Video level, the viewer's graphics chip now turns video pictures into screen colours, which the processor did before, and less than half as much data goes to the screen. Colours are the same. Cipher Desk first checks the graphics chip with a small test picture; if the result is not right, the processor does it as before. The Report Problem log says which one is used.

## v1.2.45 (24 Dec 2026) — test build

### Improved (host: needs Update on the sharing PC)
- **Smoother video and quicker typing at the Video level.** The sharing PC now acts as soon as Windows says the screen changed, instead of looking again after a fixed rest. A playing video loses fewer pictures, a key press shows sooner on a quiet screen, and a still screen takes less work. Picture quality is unchanged.

## v1.2.44 (23 Dec 2026) — test build

### Improved (host: needs Update on the sharing PC)
- **Smoother full-screen video.** At the Video level, the sharing PC now prepares the colours of the next picture while the current one is still being compressed, instead of doing one after the other. Picture quality is unchanged. The log also records how many new pictures the screen itself showed and where the sharing PC waited.

## v1.2.43 (23 Dec 2026) — test build

### Improved (viewer and host: needs Update on the sharing PC)
- **Sharp when still, at the Video level.** Parts of the screen that stop moving are sent once more as an exact copy, so text and icons look as sharp as with Best while a video plays smoothly beside them. Small changes, such as typing, arrive exact right away. The copies go out a few at a time and follow the speed of the line, so typing and video do not wait for them.

## v1.2.42 (23 Dec 2026) — test build

### Improved (viewer)
- **Less work per video picture.** At the Video level, a picture is kept as it was unpacked and turned into screen colours only once, when the screen is ready for it, instead of being copied several times on the way. Colours and sharpness are unchanged. The log also records how long this step takes.

## v1.2.41 (23 Dec 2026) — test build

### Improved (viewer)
- **Smoother video on slower computers.** Each new screen picture is handed to the app in one go instead of piece by piece, so fewer pictures are skipped. The log also records how long this step takes.

## v1.2.40 (23 Dec 2026) — test build

### Added (viewer and host: needs Update on the sharing PC)
- **More detail in the video timing lines of the log:** how busy the processor is (Cipher Desk and the whole computer) and how long more of the steps take. Nothing else changes.

## v1.2.39 (22 Dec 2026) — test build

### Improved (viewer)
- **Smoother video and quicker typing while something moves.** Pictures are handed to the screen on the side again (as in v1.2.37), so the viewer goes straight back to reading and confirming the next ones.

### Improved (host: needs Update on the sharing PC)
- **Less delay on slower lines and computers.** The number of pictures on their way now follows how fast the viewer really takes them, so fewer of them wait in a queue. Fast computers on fast lines get as many as before.

## v1.2.38 (22 Dec 2026) — test build

### Fixed (viewer)
- **No more dropped pictures or short freezes on the screen while video plays.** The viewer is back to handing each picture to the screen itself, as in v1.2.36. In v1.2.37 the hand-over on a helper thread let pictures pile up, and some were skipped.

## v1.2.37 (22 Dec 2026) — test build

### Improved (viewer)
- **Smoother video and quicker typing while something moves.** Pictures are now handed to the screen on the side, so the viewer goes straight back to reading and confirming the next pictures instead of waiting. The other computer can then send more pictures per second, and fewer of them queue up on the way.
- The log's timing line now shows the time spent copying each picture for the screen.

## v1.2.36 (22 Dec 2026) — test build

### Improved (viewer)
- **The log shows where the viewer's time goes during video.** A summary line every 5 seconds splits each picture's time into waiting for the network, working through what arrived (unpacking and colour conversion), and handing the picture to the screen. Nothing else changes: this build only measures, so the next fix can target the slowest part.

## v1.2.35 (22 Dec 2026) — test build

### Improved (viewer, GPU video)
- **Less work per video picture.** Each decoded picture is now read straight from the graphics chip in its own layout, instead of Windows first copying the whole picture into a second plain block. This removes one full-picture copy per frame, which matters most on older laptops during video.
- **The viewer's log shows how many pictures were read this way** ("read in place"), next to the existing timing, so the before and after can be compared.

## v1.2.34 (22 Dec 2026) — test build

### Fixed (sharing computer)
- **Blurry picture on a good connection.** The picture-size change in v1.2.33 could mistake a large screen refresh, or a quiet moment with little to send, for a full line, and then lowered the picture quality to its minimum even on a fast connection. That change is removed: picture quality is set exactly as in v1.2.31 again. The measurements it added stay in the sharing computer's log (how long pictures waited on the way, how much got through), but nothing is decided from them.

## v1.2.33 (22 Dec 2026) — test build

### Fixed (sharing computer)
- **Video froze and text blurred on a slow internet line.** v1.2.32 kept fewer pictures on the way whenever they waited, assuming a slow viewer. On a slow line that only made the sharing computer skip most pictures, while each picture stayed too big for the line. The number of pictures on the way is back to what it was before.

### Improved (sharing computer)
- **Picture size follows what the line really carries.** The sharing computer now measures how much of the video actually reaches the viewer each second, and how long pictures wait on the way. When they wait too long, it makes the pictures a little smaller, to just under what got through, then checks two seconds later. If the waiting went down, the line was full and the smaller size stays. If not, the delay came from elsewhere (for example a busy viewer), so the full quality comes straight back and the next try waits longer. A good line keeps full quality; a weak line gets a slightly softer but moving picture instead of freezes.
- **The sharing computer's log shows how long pictures waited on the way** and how much got through each second.

## v1.2.32 (21 Dec 2026) — test build

### Improved (sharing computer)
- **Smooth on any viewer, fast or slow.** The sharing computer now times how long each viewer takes to confirm every video picture. When pictures start waiting at the viewer, it keeps fewer of them on the way; when the viewer keeps up, it allows more again. A slower computer gets as many pictures as it can show without a queue building up, so typing, clicks and closing windows show up quickly and the picture no longer freezes and then jumps to catch up. A fast computer still gets the full frame rate. Nothing is guessed from the hardware: it follows what each viewer actually manages, and adjusts as that changes.
- **The sharing computer's log shows how many pictures are on the way** and how long they waited at the viewer.

## v1.2.31 (21 Dec 2026) — test build

### Improved (viewer)
- **Faster colour conversion for video.** Each video picture is turned from video colours into screen colours two pixels at a time, and big pictures are split between the processor's cores. The colours are exactly the same as before. This takes about half the time on one core and less with more cores, so slower computers keep up with more of the video, and big screens (2K, 4K) gain the most.
- **Report Problem shows where video pictures wait.** The video timing line now shows separately how long fetching each picture out of the graphics chip takes, and how long rearranging it takes.

## v1.2.30 (21 Dec 2026) — test build

### Fixed (sharing computer)
- **Typing lagged while a video played.** When the viewer was slower than the video, the sharing computer let more and more pictures queue up for it, up to about a second's worth, and every key press waited behind them. It also took the longer delay as a slow line and lowered the picture quality. The queue now follows the line's own delay and stays short, so keys show up quickly and quality stays up.

### Improved (viewer)
- **Less work per picture.** Each changed part goes to the graphics chip as it arrives, instead of first being copied into a full-screen picture and copied out again. Slower computers keep up with more of the video.

## v1.2.29 (21 Dec 2026) — test build

### Fixed (viewer)
- **Video was shown at only about 4 pictures a second.** The viewer waited for a quiet moment in the incoming pictures before showing one, and video never goes quiet, so most pictures were never shown even though they arrived and were unpacked in time. Each finished video picture is now shown right away. Video plays smoothly and typing shows up faster.

## v1.2.28 (20 Dec 2026) — test build

### Improved (viewer)
- **Report Problem now shows what reaches this device's screen.** Every 5 seconds while the picture changes, the log notes how many pictures arrived and how many were shown, how long each took to get ready, how long the graphics chip took per screen frame, and how long a key press took to show. Numbers only: never what was on the screen or what was typed.

## v1.2.27 (20 Dec 2026) — test build

### Improved (viewer)
- **Smoother picture on big screens.** The viewer used to hand the whole remote picture to the graphics chip after every change (14 MB each time at 2560 x 1440). Now only the part that changed goes, and the graphics chip draws it over the picture already shown, so slower graphics chips keep up on big screens.
- **Faster file copies from this device.** A file sent to the remote computer went one piece at a time, only between batches of pictures, so when pictures took long to show the copy crawled. Pieces are now read from the disk on a helper thread, with the file kept open, and each piece is sent as soon as it is ready, between the pictures.
- **Slightly less work per video picture.** Each picture is read straight from the graphics chip's buffer, without copying it out first.
- **Report Problem stays available after a normal disconnect**, so the log of the session just ended can still be saved.

## v1.2.26 (20 Dec 2026) — test build

### Improved (Video test level)
- **Less work per picture on the sharing PC.** Each new screen picture used to be copied in full several times, each time into newly set aside memory. Now only the parts of the screen that changed are copied, and the memory is reused, so a busy PC with little free memory keeps up better at high resolutions.
- **Sharper picture on a fast line.** The highest video rate is higher (about 20 Mbit/s at 2560 x 1440, 11 Mbit/s at 1920 x 1080) and the encoder may blur less. On a slower line the rate still goes down by itself.
- The sharing PC needs **Update** on its Share screen page.

## v1.2.25 (20 Dec 2026) — test build

### Fixed (Video test level)
- **Smoother video over the internet.** The sharing PC allowed only a few pictures on their way at once and then waited for the viewer to confirm them. Over a longer round trip that limit was reached all the time, so pictures were skipped and video ran well below its frame rate, on fast and slow viewers alike. The number of pictures on the way now follows the line's usual round trip.
- **The picture no longer stays blurry after skipped pictures.** Skipped pictures counted as a full line, which pushed the quality down to its lowest and kept it there. Now only a round trip that really grows while the line is in full use lowers the quality, and it climbs back when the line is calm.
- **Copying a file no longer freezes the video.** A copy kept up to half a megabyte of file data on its way. Over a slow upload that took seconds to pass, and the video confirmations sent behind it waited just as long, so the picture froze and the copy itself could fail. A copy now keeps only about a fifth of a second of data on its way, measured from how fast its pieces really arrive.
- **Steadier picture quality.** The video encoder now aims for a steady quality instead of the lowest possible delay (encoders that don't offer this keep the old mode; the log shows which).
- The sharing PC needs **Update** on its Share screen page for these changes; the viewer needs this version too for the file copy fix.

## v1.2.24 (19 Dec 2026) — test build

### Changed (Video test level)
- **The picture no longer turns blurry when the viewer is busy.** The sharing PC lowered the picture quality whenever pictures queued up, even when the line had plenty of room and the viewer was simply slow to show them. Now the quality only goes down when the line itself is full (or answers very slowly); otherwise fewer pictures are sent and each one stays sharp.
- **Sharper picture when the line has room.** The limit on how rough the encoder may make a picture is stricter.
- The viewer's timing summary now shows where each picture's time goes (handing it to the decoder, taking it out of the graphics chip, rearranging it), to find the cause of slow stretches on some graphics cards.
- The sharing PC needs **Update** on its Share screen page for these changes.

## v1.2.23 (19 Dec 2026) — test build

### Changed (Video test level)
- **More pictures per second on the sharing PC.** It now reads the next screen while the last one is being encoded, instead of one after the other, and turns each picture into the encoder's colours using several processor cores. On a big screen (1440p) this should lift the picture rate well above the 12 per second seen before.
- **Sharper picture.** When the line has room, the encoder may no longer make pictures rougher than a set limit, so text and backgrounds stay sharp instead of the encoder saving bits it was allowed to use. On a slow line the limit is lifted, so the line is not overrun.
- **Faster unpacking on the viewer.** When the decoder holds a picture back, the viewer first looks again for a moment before asking for it, which is slow.
- The timing summaries in both logs now show more detail: how long the colour step takes on the sharing PC, and how often the viewer's decoder held a picture back.

### Fixed
- **Copying files a second time works.** After the sharing PC had received files once, new files copied on the viewer were ignored until reconnecting. Now a new copy is taken, as long as it comes a few seconds after the last one.
- **A dropped connection is noticed sooner.** When the network between the two PCs drops for a moment, the viewer notices in about 11 seconds (was 20 to 30) and reconnects by itself.
- **Updating the background service works when an old copy is still running.** The update now ends leftover copies itself, and if the file still can't be replaced it is moved aside. When an update or setup does fail, the Share screen page now shows the reason instead of only "Please try again".
- The sharing PC needs **Update** on its Share screen page for these changes.

## v1.2.22 (18 Dec 2026) — test build

### Changed (Video test level)
- **Smoother over the internet.** Video pictures are now much smaller: a full HD screen starts at about 2.5 Mbit/s (was about 12), close to what other remote-access apps use. Before, pictures queued on the way and the viewer showed them up to a second late, with freezes.
- **Quality follows the line.** When pictures start to queue, the sharing PC lowers the quality at once; when the line is calm again, it raises it step by step (up to about 6 Mbit/s for full HD). Moving pictures may look a little softer on a busy line; still pictures sharpen again.
- Fewer pictures on the way at once (6, was 12), so what the viewer shows stays current.
- The timing summary in the sharing PC's log now also shows the rate it aims for.

### Changed
- File copies use smaller pieces (128 KB, was 512 KB), so video confirmations are not held up behind them on a slow upload.
- The sharing PC needs **Update** on its Share screen page for these changes.

## v1.2.21 (18 Dec 2026) — test build

### Changed
- **Faster file copies.** Several pieces of a file are now on their way at once, instead of one piece and then a wait for the answer. Copies over the internet should be much quicker.
- **The picture keeps moving during a copy.** The PC sending the file now sends one piece at a time in between picture updates, so video and its confirmations are not held up.

### Changed (Video test level)
- **More pictures per second.** Up to 12 pictures can now be on their way at once (was 4). Over the internet the sharing PC no longer spends most of its time waiting for the viewer's "got it". When the viewer is briefly behind, the sharing PC waits a moment for it instead of skipping a whole picture.
- **Video catches every picture.** While video runs, the sharing PC reads the whole screen each time, even with "Smoother capture" on. Windows reports changes in a playing video only now and then, so pictures were missed before.
- The video timing summary in the sharing PC's log now also shows how long reading the screen takes and the average round trip. Only counts and times are written.
- The sharing PC needs **Update** on its Share screen page for these changes.

## v1.2.20 (18 Dec 2026) — test build

### Fixed
- **Copying a big file no longer freezes the session.** Files now travel in smaller pieces, so the picture (and video) keeps moving during a copy, even on a slow upload.
- **A stuck or vanished viewer no longer blocks the sharing PC for minutes.** The sharing PC notices within about 30 seconds and is free for the next connection. The sharing PC needs **Update** on its Share screen page for this.
- Graphics chip names with a garbled ® or ™ sign (for example "Intel® Quick Sync") are shown correctly.

### Changed (Video test level)
- **Smoother video.** Each video picture now repaints only the part of the screen that changed, so a moving mouse pointer or a small change no longer redraws the whole screen. The whole picture is still refreshed every 2 seconds. Up to 4 pictures can be on their way at once, and the last movement is no longer left one step behind.
- Both sides write a short video timing summary to their log every 5 seconds (pictures per second, encode and unpack times). Only counts and times are written.

## v1.2.19 (17 Dec 2026) — test build

### New (test)
- **"Video (test)" picture level.** A new choice between Best quality and Balanced. With a Share screen PC, the screen is sent as video made by the sharing PC's graphics chip (its video engine) and shown with the viewing PC's graphics chip. Moving pictures, scrolling and videos should look smoother and use less data. Text with fine colours can look a little softer than with Best quality, which stays exactly as it was.
- **Graphics chip only.** If either PC has no graphics chip that can do it, or anything goes wrong, the picture uses Best quality by itself. The processor is never used for video.
- **You can see what is happening.** During a connection, a small sign next to "Connected" says "GPU video" or "Video off" (tap or point at it for the reason and the graphics chip's name). Settings shows what this PC can do for video.
- **Choose the encoder.** The Share screen page has a "Video encoder" choice: Automatic, or one of this PC's graphics chips.
- Works from a **Windows viewer** to a **Share screen PC** with this version. On Android and Linux viewers, "Video (test)" works exactly like Best quality for now.
- The sharing PC needs **Update** on its Share screen page to send video.
- v1.2.18 was an earlier test build of this and was not published.

### Changed
- The About page now names the remote-desktop engine versions correctly (connector 0.13, session 0.14).

## v1.2.17 (15 Dec 2026)

### Security
- **Updated the viewer's screen-drawing and clipboard parts of the remote-desktop engine (IronRDP).** A malformed picture update from a remote computer can no longer crash the viewer, and the clipboard now limits how many entries the other side can announce. Nothing changes in how Cipher Desk looks or works. The sharing PC needs **Update** on its Share screen page to get the clipboard part.

## v1.2.16 (15 Dec 2026)

### Changed
- **Updated the remote-desktop engine (IronRDP) to its latest published release.** The sign-in security fix that Cipher Desk carried in its own patched copies is now part of the official IronRDP release, so those copies are gone. Nothing changes in how Cipher Desk looks or works. The sharing PC needs **Update** on its Share screen page to get it.

## v1.2.15 (14 Dec 2026)

### Changed
- **Timing notes for slow picture updates.** When a big part of the screen changes at once (for example when an app opens for the first time) and the picture takes 40 ms or more, both sides now write a short note to their log: how long reading the screen, comparing, encoding, sending and drawing took, and how much changed. This helps find what causes the short pause on big changes. Only sizes and times are written, at most a few lines a second. The notes on the sharing PC need **Update** there.

## v1.2.14 (14 Dec 2026)

### Changed
- **Smoother capture is now on by default** and no longer marked "(new)". In testing it used far less processor time on large screens (2K and 4K) and made the picture smoother. PCs that start sharing with this version have it on; on a PC that was already sharing with v1.2.13, turn it on yourself on the Share screen page. Turn it off there if the picture ever looks wrong.

### Fixed
- **Leaving full screen no longer leaves a panel open.** The clipboard, file and Report Problem panel (with its round close button) opened by itself after full screen ended, and had to be closed every time.

## v1.2.13 (14 Dec 2026)

### New
- **Smoother capture (new, off by default)** on the Share screen page, for always-on sharing with "Use graphics for screen capture" on. The Host waits for Windows to say the screen changed and checks only the parts that changed, instead of comparing the whole screen about 30 times a second. It should use less processor time on slower PCs. It is being tried out: turn it on to compare, and off again if the picture looks wrong. Needs **Update** on the PC that shares its screen.
- **Stop a copy while sending.** The X on the copy progress now also works for files going to the remote computer: the half-copied file there is deleted right away, files that already finished are kept.
- **"Send a file" stays visible** when Copy and paste is off for a connection. It is greyed out, and tapping it explains how to turn it on.

### Changed
- **The copy progress is a small see-through box** instead of a bar across the whole screen. Drag it anywhere; it folds into a smaller chip that can be dragged too. Tapping or dragging it no longer reaches the remote computer.
- **A copy that is cut off when the connection drops** no longer leaves a half-written file on the sharing PC; it is deleted at once (needs **Update** on that PC).

## v1.2.12 (14 Dec 2026)

### New
- **The file progress bar can be made smaller.** While files are copying, tap the small arrows button on the bar to fold it into a little see-through chip in the top-left corner that shows only the percentage, so it no longer covers the remote screen. Tap the chip to open the bar again (the Cancel button for incoming files is there). The bar is also a little more see-through.

## v1.2.11 (14 Dec 2026)

### Changed
- **"Use graphics for screen capture" is now on by default** for always-on sharing (it is no longer marked as a test). It made the picture noticeably smoother in testing. Turn it off on the Share screen page if the picture looks wrong; it also switches back to the usual way by itself when the graphics chip can't be used.
- **New Share screen connections start at Best quality** (exact pixels, the same as the other computer's screen). Existing connections keep the quality you chose.

### New
- **A progress bar when you send files to the remote computer** (Send a file, or copy on this device and paste there). It shows how much the remote computer has taken so far, and a short message when it is done. Before, only files coming from the remote computer showed a bar. Works with any Share screen or Windows Remote Desktop computer; nothing to update there.

## v1.2.10 (13 Dec 2026)

### Fix
- **Smoother picture with Share screen when the screen changes a lot** (opening an app or a folder, minimising a window). The computer you connect to now compresses the picture on all its processor cores instead of one, and sends each screen change as one piece, so you no longer see it drawn strip by strip (half old picture, half new). Update the always-on sharing on that computer (the **Update** button on its Share screen page) to get this.
- **Speed quality looks better with Share screen.** It still sends less data than Balanced, but no longer blurs fine detail as much.

### New
- **Use graphics for screen capture (test)** on the Share screen page of always-on sharing (Windows). Grabs the screen with the computer's graphics chip (also the one built into the processor, no graphics card needed) instead of the usual way. Off by default; turn it on to compare. The sign-in and lock screens always use the usual way, and if the graphics chip can't be used it switches back by itself.

## v1.2.9 (13 Dec 2026)

### Fix
- **The small floating panel (Send clipboard, Send a file, Report Problem) can be closed again on phones and tablets.** When its button sat near the bottom of the screen, opening the panel pushed the close button (✕) off the screen, so the only way to hide it was to disconnect. The button now stays where it is and the panel opens beside it.
- **The floating panel is only as wide as its buttons** instead of a wide, mostly empty bar.

### Removed
- **Ctrl+Alt+Del is no longer on the built-in keyboard.** Windows ignores Ctrl+Alt+Del sent by another program when you share a screen, so the key did nothing. Use Ctrl+Shift+Esc for Task Manager, or the Start menu to lock or sign out.

## v1.2.8 (13 Dec 2026)

### New
- **Settings → Touch pointer now has an Off choice** (Off, Normal, Larger). If the other computer already shows its own pointer where you touch, the two pointers sit almost on top of each other; choose Off to see only the real one. Normal is still the default, and your choice from v1.2.7 is kept.
- **The built-in keyboard now works on Windows and Linux too.** The keyboard icon in the top bar (or in the full-screen controls) opens the same Windows-style keyboard as on Android, with Ctrl+Alt+Del, Win, F-keys, arrows and the number pad. A real keyboard keeps working while it is open.

### Removed
- **The row of key buttons is gone from the floating panel** (Ctrl, Alt, Shift, Esc, Tab, Win, Ctrl+Alt+Del, arrows, F1 to F12 and Type text). All of these keys are on the built-in keyboard. The floating button stays (it is how you reach these in full screen) and opens Send clipboard (Android), Send a file and Report Problem.
- **Pointer (trackpad) mode and its button are gone.** On a touch screen you tap where you want to click, as before. The Windows-style arrow under your finger and its Off / Normal / Larger setting stay.

## v1.2.7 (13 Dec 2026)

### Changed
- **The touch pointer now looks like the Windows pointer** (white arrow with a black outline and a tail) and is the same size as the Windows pointer in the picture. Zooming in makes it bigger, like the real one.

### New
- **Settings → Touch pointer: Normal or Larger (1.5×).** The app remembers your choice.

## v1.2.6 (13 Dec 2026)

### New
- **A pointer under your finger on touch screens.** While you touch the remote picture, a small mouse pointer shows exactly where your finger is, with its tip on the spot the click goes to. It follows your finger when you drag, and goes about a second after you lift it (or after about five seconds if your finger rests without moving). It is drawn by your phone or tablet, so it shows at once whatever the remote computer does with its own pointer. Clicks and double-taps work exactly as before. In Pointer (trackpad) mode the usual pointer is shown instead.

### Changed
- **The built-in keyboard opens with its number pad showing, and the number-pad button now has three steps:** keyboard and number pad → **number pad only** (a small floating pad you can drag anywhere) → keyboard only → back to both.

## v1.2.5 (13 Dec 2026)

### Fix
- **Share screen: with "Ask to connect", a change of the shared computer's screen size no longer asks again or cuts the viewer off.** After you allowed a viewer, a later resolution change restarted the picture and asked "Allow the connection?" a second time. The viewer stayed black until someone answered, and answering No (or not answering) ended the session. The question is now asked once per connection; a screen size change just resizes the picture. It also no longer adds an extra "Connected" line to the connection history.

## v1.2.4 (13 Dec 2026)

### Fix
- **Share screen: a screen resolution change while a viewer is connecting is now passed on.** If the shared computer's resolution changed while the viewer was being set up (for example while the "Ask to connect" question was still open), the viewer kept the old size and showed a cut-off picture. The shared computer now starts from the size the viewer agreed to and sends the new size straight away.

## v1.2.3 (12 Dec 2026)

### Fix
- **Caps Lock, Num Lock and the number pad now match your keyboard's lights on a Windows viewer.** The app took the lights from a copy that could say "off" until a lock key was pressed inside the app, so if Caps Lock or Num Lock was already on when you connected, the remote computer was set the opposite way and the number pad did the opposite. The app now asks Windows for the real lights.
- **Report Problem's log shows the lock lights** at connect and at each lock key, as Windows and as the app saw them (on/off only).

## v1.2.2 (12 Dec 2026)

### Fix
- **The number pad types numbers again** when you connect from a Windows or Linux computer. It now follows the Num Lock light on your own keyboard, like a normal keyboard: light on types numbers, light off gives arrows, Home, End, Page Up and Page Down. The remote computer's Num Lock no longer matters.
- **Pressing Num Lock, Caps Lock or Scroll Lock changes it on the remote computer again.** Since v1.2.0 these presses were not passed on, so you could not correct a lock that was wrong.
- **Num Lock follows your keyboard** when connected to Cipher Desk's Share screen on Windows. The shared computer pressed Num Lock in a way Windows ignored, so its Num Lock never changed.

### New
- **Report Problem while connected**: a bug button saves the session log at any time, not only after a connection fails. It is at the top on Windows and Linux, and at the end of the keys bar in full screen on every device.

## v1.2.1 (12 Dec 2026)

### Fix
- **Double-tap now opens files and folders** on touch screens. Two finger taps never land on exactly the same spot, and Windows only counts a double-click when both clicks are within a few pixels, so it saw two single clicks (and sometimes started renaming the file). A quick second tap near the first now goes to exactly the same spot.
- **Caps Lock and Num Lock follow your keyboard again** when connected to Cipher Desk's Share screen on Windows. The shared computer read its own lock state wrongly, so it could stay opposite to your keyboard.
- **Moving the built-in keyboard keeps up with your finger** instead of lagging behind.

### Changed
- **The built-in keyboard starts at the second smallest size.**
- **The Pointer button** (trackpad mode on touch screens) is now the first button in the bar at the bottom, with a label, so it is easy to find.
- **Report Problem's log lists recent taps and lock-key changes** on this device (screen positions and on/off only, never typed text), to help find touch and keyboard problems.

## v1.2.0 (12 Dec 2026)

### New
- **Number pad on the built-in keyboard (Android).** A new button next to the size button shows a number pad beside the keyboard: digits, + − * /, =, Tab, Enter and arrows, handy for spreadsheets. Tap it again to hide it. The number pad always types numbers, whatever Num Lock is set to on the remote computer.
- **A fourth, smaller keyboard size** for large tablets.

### Fix
- **Num Lock and Caps Lock stay in step** (Windows and Linux). If the two computers started with a different Num Lock or Caps Lock, every press flipped both and they stayed opposite. The remote computer now follows your keyboard's lights, including after you switch to another app and back.

### Security
- **A memory-clearing helper library is updated** (zeroize 1.9.2) to its latest release.

## v1.1.1 (12 Dec 2026)

### New
- **Built-in Windows-style keyboard on Android.** The keyboard icon next to *Full screen* now opens Cipher Desk's own floating keyboard with every PC key (Esc, F1–F12, Ctrl, Win, Alt, arrows, Del, Home, End, PgUp, PgDn, Ctrl+Alt+Del). It floats over the picture instead of shrinking it; drag it anywhere and change its size. Ctrl, Alt, Shift and Win stay held until the next key, like the Windows on-screen keyboard. Some phones show a "secure keyboard" for Cipher Desk because the app blocks screenshots; this keyboard avoids that. The phone's own keyboard is still one tap away for other languages, voice or emoji.

### Security
- **The sign-in libraries are updated** so the app no longer includes a version of an encryption helper with a known timing weakness (RUSTSEC-2023-0071). Cipher Desk never used the affected part, so it was not exploitable, but it is now removed rather than just noted. Password sign-in, wrong-password blocking, two-step verification and "Ask to connect" are unchanged.

## v1.1.0 (12 Dec 2026)

### New
- **On-screen keyboard on Android.** A keyboard icon next to *Full screen* (and in the full-screen controls) opens your phone's or tablet's own keyboard. Letters, Backspace and Enter go straight to the remote computer. With Ctrl, Alt or Shift held on the key bar, letters work as shortcuts (for example Ctrl+C). The keyboard only opens when you tap the icon; tap it again or press Back to close it. A physical keyboard keeps working as before.
- **Report Problem log says why a connection was blocked** (for example after too many wrong passwords), and always shows the right app version.

### Security
- **Several built-in helper libraries are updated** after newly published flaws, including the one that reads settings and messages and two used for encryption. Some library versions withdrawn by their makers were replaced too. Found by routine automated scanning, not by any report of misuse.

## v1.0.3 (28 Nov 2026)

### Fix
- **Hive launcher now correctly detects Cipher Desk as installed.** The Windows installer was writing the wrong publisher name to the registry, so Hive showed the app as not installed even after a fresh install. Reinstall this version to fix the detection.

## v1.0.2 (25 Nov 2026)

### Security
- **A web-address-parsing helper is updated.** A newly published flaw could make it crash by overflowing memory when fed a very specially crafted address. No other changes in this release.

## v1.0.1 (21 Nov 2026)

### Security
- **A built-in connection-compression helper is updated.** A flaw was found in it after v1.0.0 shipped — it could corrupt memory in rare conditions during a connection. Found by routine automated scanning, not by any report of misuse. No other changes in this release.

## v1.0.0 (17 Nov 2026)

**The first stable release.** It contains everything from the v0.3.33 and v0.3.34 test builds below. What changed since v0.3.31:

### Security
- **"Ask to connect" can no longer be typed into before you press Allow.** Keys sent by a specially made viewer while sign-in was finishing are now thrown away.
- **The background service's folder can't be set up by someone else first** on a computer with several accounts; such a folder is moved aside unused.
- **Two-step verification:** each code works only once, and the "remember this device" key is kept in Windows Credential Manager (or the Linux keyring), not in a file.
- **File names that disguise their real type are refused.**
- **A connection that opens and stays silent can no longer hold the computer up.** Connections are served one at a time; a silent one used to block everyone for 30 seconds, again and again. It is now closed after 10 seconds and counted like a wrong password, so a device that keeps doing it is blocked for 15 minutes. Quick "is it online?" checks are not counted.

### Added
- **Unblock from the tray** after too many wrong passwords, with a pop-up when a device is blocked.
- **The viewer shows how long it is blocked**, and warns when only one or two tries are left.
- **Cancel button** on the file-copy progress bar.
- **Received files no longer linger**: they are deleted once something else replaces them on the clipboard.

### Fixed
- The "everyone blocked" safety net no longer trips from one device's own wrong passwords.
- The sharing password is read back reliably right after setting up the always-on service.
- The "Set your own password" box no longer risks an error while closing.

### Known limits
- The security review was done by the project itself (with AI help); no independent audit yet. See [SECURITY_REVIEW](https://github.com/Bensalk/cipher-desk/blob/main/docs/SECURITY_REVIEW.md) and [THREAT_MODEL](https://github.com/Bensalk/cipher-desk/blob/main/docs/THREAT_MODEL.md), including the risks kept on purpose (R-15 to R-17).

## v0.3.34 (17 Nov 2026, pre-release)

Test build with the results of a security review.

### Security
- **"Ask to connect" could be typed into before you allowed it.** Keys and mouse moves a specially made viewer sent while sign-in was finishing reached the computer before the "Allow?" question was answered. They are now thrown away.
- **The background service's folder is protected against being set up by someone else first.** On a computer with several accounts, another person could create Cipher Desk's folder in ProgramData before the service was installed and keep control of what they put in it. Such a folder is now moved aside unused and a fresh one is made.
- **Two-step verification:** each code now works only once, and the "remember this device" key is kept in Windows Credential Manager (or the Linux keyring) instead of a file, so a copy of the app's folder cannot skip the code.
- **File names that hide their real type are refused**, for example a program whose name uses invisible characters to look like a PDF.

### Added
- **Unblock from the tray.** When a device is blocked after too many wrong passwords, the tray icon says so; right-click it and choose **Unblock** to let the device try again at once.
- **The viewer says how long it is blocked**, and warns when only one or two tries are left before Share screen blocks this device for 15 minutes.
- On the Share screen page, a blocked-device message now says that turning sharing off and on lets devices try again.
- **Received files no longer linger.** Files sent to this computer are deleted from the Received folder as soon as something else replaces them on the clipboard (they can't be pasted any more by then). They were already cleared at the next connection.

## v0.3.33 (17 Nov 2026, pre-release)

Test build before the first stable release.

### Added
- **Cancel button on the file-transfer progress bar.** Stops the copy from the remote computer right away; the file still being written is deleted, anything already fully received is kept.

### Fixed
- **The "everyone blocked" safety net could trip from one device's own repeated wrong passwords**, even with successful sign-ins in between, instead of only from a flood of different addresses guessing together as intended. It now counts how many *different* devices tried a wrong password, not how many attempts happened — so retrying from the same PC never locks out both PCs for 15 minutes on its own.
- **Sharing password after setting up the always-on service.** The app could fail to read back the password (and the service status) right after setup, so setup looked like it had failed.
- **"Set your own password" box** could, in rare cases, cause an error while closing.

### Changed
- The documentation now says what the app already does: clipboard sharing is on by default for new connections, and can be turned off in Settings or per connection.

## v0.3.31 (16 Nov 2026)

### Added
- **Opening Cipher Desk turns sharing back on** after "Exit" or "Go offline" in the tray icon, with no prompt. "Go online" from the tray no longer asks for an administrator either. (Press **Update** on the Share screen page once after installing, so the background service gets this.)
- **Progress bar for files arriving on the viewer**, with percent and size.
- **"Ask to connect" shows who is asking** (device name and address), on the background service's question and on the Share screen page.
- **Always allow this device:** after allowing a device on your Tailscale network, you can choose to always allow it without asking. Turning "Ask to connect" off forgets these devices.
- **Clearer message when the sharing port is taken by the always-on background sharing.**

### Fixed
- **Copied files could still arrive again** after sharing was turned off and on, or after an update. Files already sent are remembered until something new is copied.
- **Received files piled up as "name (2)", "name (3)"…** A new copy now clears the files from earlier copies in the Received folder, so names stay plain.

## v0.3.30 (16 Nov 2026)

### Security
- **The background service is better protected on the shared computer.** Its program now runs from the Program Files folder, which only administrators can change. Its folder can be read but not changed by other people on that computer, and the sharing password, the two-step key and the certificate's private key are kept where only Windows and administrators can open them. The sharing password is no longer left in a result file. After installing this version, open Cipher Desk on the shared computer, go to **Share screen** and press **Update** once (administrator approval).
- **Only connections over Tailscale are accepted by default** (and from the computer itself). Turn "Only over Tailscale" off on the Share screen page to allow other networks.
- **"Ask to connect" is now off by default**, because it lets anyone who reaches the computer ask without a password. Turn it on from the Share screen page when you need it.
- **A connection that stops responding before signing in is closed after 30 seconds**, so it cannot keep others from connecting.
- **Only administrators can start, stop or send commands to the service.**

### Changed
- **Wrong passwords now block only the device that typed them.** After 5 wrong passwords in 10 minutes that device waits 15 minutes; your other devices can still connect, and a successful sign-in forgets earlier typos. If wrong passwords come from many devices at once (20 in 10 minutes), everyone waits 15 minutes.
- **The tray icon is green when online** (amber when someone is connected, grey when offline).
- **Logs stay small:** each log is limited to about 1 MB, and entries older than about three weeks are removed, including in the connection history. The tray icon's own log is now in your user folder (`%LOCALAPPDATA%\Cipher Desk\tray.log`).

### Added
- **Exit in the tray menu:** turns sharing off and removes the icon. Turn it back on with **Cipher Desk - Go online** in the Start menu, or restart the computer.
- **Missed wrong passwords are shown:** the tray menu lists wrong password attempts, and the next "Connected" pop-up mentions any made while you were away.
- **Ask to connect** and **Only over Tailscale** switches on the Share screen page.

### Fixed
- **A file copied before reconnecting arrived again on the viewer.** After reconnecting, files already sent are not sent again; copy them again if you want another copy.

## v0.3.29 (16 Nov 2026)

### Security
- **Fixed: a crafted file name could place a received file outside the Received folder** (for example into the Windows system folder on the shared computer). Received names are now checked much more strictly, received files never replace existing ones, and the background service works only in its own folder.

### Added
- **See who connects to the shared computer.** The pop-up and the tray icon show the connecting device's name and address, for example "Office-PC.your-network.ts.net (100.64.0.2)". The name is looked up on the network: inside your Tailscale network it is the device name from your Tailscale account. A device from outside usually has no name, which is worth noticing, and the owner of an internet address can choose its name, so treat names as a hint, not proof.
- **Warning when someone tries a wrong password.** A warning pop-up shows the device and address that tried. After 5 wrong attempts in 10 minutes, new connections are blocked for 15 minutes (as before), and that is recorded too.
- **Connection history.** Right-click the tray icon and choose "Connection history" to see every connection, disconnection, wrong password and block, with date and time. It is kept in `connections.log` beside the service logs and holds no passwords.

## v0.3.28 (16 Nov 2026)

### Added
- **A Windows pop-up on the shared computer when someone connects or disconnects**, so you know without looking at the tray icon.

### Fixed
- **One copy on the shared computer could reach the viewer two or three times.** Windows sometimes announces a single Ctrl+C more than once; the same files are now sent only once.
- **Messages at the bottom of the viewer could keep appearing long after a transfer.** Each received file queued its own message; a new message now replaces the one on screen.

## v0.3.27 (16 Nov 2026)

### Added
- **Cipher Desk icon next to the clock on the shared computer** (Windows, when the background sharing service is installed). Teal: online, waiting for a connection. Amber: someone is connected. Grey: offline. Right-click it for:
  - **Disconnect viewer**: ends the current connection.
  - **Go offline**: drops any connection and closes both connection ports, so nobody can connect. Sharing comes back on by itself when the computer restarts.
  - **Go online…**: turns sharing back on (asks for an administrator's OK).

### Changed
- **Copying files from the shared computer to the viewer**: the background service runs under the Windows system account, and Windows does not let that account see what the signed-in person copies in File Explorer. The new icon runs as the signed-in person, reads the copied files for the service, and does so only while a viewer is connected.
- **Files sent to the viewer are opened with the signed-in person's own rights**, never with the system account's. With nobody signed in, no files are sent.
- **Host logs keep working if a log file is deleted or moved** while the service runs. A new file is started within a few seconds.

## v0.3.26 (15 Nov 2026)

### Changed
- **Copied files are now also read through Windows' OLE clipboard on the viewer** — on Windows 11, File Explorer can put copied files on the clipboard in a way the basic clipboard check cannot see. The viewer now also asks the OLE clipboard for the file list, as the host already does.
- **Host tries one more file format** — the host now also asks the OLE clipboard for File Explorer's own file-list format ("Shell IDList Array").

### Diagnostic
- The host log now lists every format the OLE clipboard offers, by name.

## v0.3.25 (15 Nov 2026)

### Changed
- **Host files copied in File Explorer are now also read through Windows' OLE clipboard** — on recent Windows 11, File Explorer can put copied files on the clipboard in a way the basic clipboard check cannot see. The host now also asks the OLE clipboard for the file list.

### Diagnostic
- The host log now shows whether the OLE clipboard is reachable and whether it offers text or files.

## v0.3.24 (15 Nov 2026)

### Changed
- **Host clipboard text now also read through Windows' OLE clipboard** — some programs put copied text on the clipboard in a way the basic Windows clipboard check cannot see at all (it only ever showed a private placeholder format, never the text). The host now also asks Windows' OLE clipboard interface for the text, which can see it regardless of how the source program copied it.

## v0.3.23 (15 Nov 2026)

### Changed
- **Host clipboard text is read sooner** — the host now checks for newly copied text every 15 ms instead of every 400 ms, and keeps a copy for the viewer.

### Diagnostic
- **Host log shows what is on the clipboard** — when no text is found after a copy, the host log now lists each clipboard format by name and the program that owns the clipboard. Clipboard contents are never logged.

## v0.3.22 (15 Nov 2026)

### Fixed
- **Host→viewer file transfer** — files copied on the host PC before (or at the moment) the viewer connects were invisible to the viewer because the clipboard poller only detects changes after the connection is established. The host now checks the clipboard for files at connection time and offers them immediately.

## v0.3.21 (15 Nov 2026)

### Improved
- **Host clipboard quiet-window narrowed** — after the viewer sent files to the host, the host's clipboard poller suppressed ALL clipboard changes for 5 seconds (including genuine text copies by the user). Now the suppression only applies to file-clipboard echoes; if the clipboard holds text during the quiet window, the viewer is notified immediately.

### Diagnostic
- **Host clipboard advertising is now logged** — the host log now shows every time it tells the viewer what is on the clipboard (`has_text=true` or `has_text=false`). Previously `advertise()` was completely silent; this made it impossible to tell from logs whether text was ever sent to the viewer.

## v0.3.20 (15 Nov 2026)

### Diagnostic
- **Host→viewer clipboard — deeper diagnostics** — the session log now records every step of the host→viewer text paste path: whether the FormatDataRequest was sent, whether the host responded with data (and how many bytes), whether unicode decoding succeeded, and whether the host returned an error response. This pinpoints exactly where the flow breaks when copying text on the host PC and pasting on the viewer.

## v0.3.19 (15 Nov 2026)

### Diagnostic
- **Clipboard direction diagnostic** — the session log now records which clipboard policy is active at connect time (`local_to_host`, `host_to_local`) and logs every host clipboard change event with whether it was processed or skipped by the policy. Use **Export session log** to capture this after a failed host→viewer paste so the cause can be pinpointed.

## v0.3.18 (15 Nov 2026)

### Fixed
- **Viewer→host file paste — CF_HDROP wiped before you could paste** — after the received files were written to the Windows clipboard (CF_HDROP), the RDP CLIPRDR protocol was triggering a round-trip that called `EmptyClipboard` and replaced CF_HDROP with the viewer's format before you could press Ctrl+V in Explorer. The 5-second quiet window in v0.3.16 suppressed the log but did not stop the overwrite. The real fix: when CF_HDROP has just been written, the host worker now blocks the CLIPRDR callback (`on_remote_copy`) from starting a new paste from the viewer. The block is lifted as soon as you copy something new on the host, so normal clipboard use is not affected.

## v0.3.17 (15 Nov 2026)

### Fixed
- **CapsLock desync on Windows** — if your keyboard had CapsLock **on** before connecting, the viewer was sending an extra synchronise signal to the host at connect time. This caused the host's CapsLock state to get out of step with the viewer, so pressing CapsLock once more would leave them in opposite states (viewer off, host on). The sync-at-connect call has been removed; both sides now track CapsLock independently through the normal key presses, which is the standard RDP behaviour. Use the **Caps** button in the key bar if you need to toggle CapsLock on the host from a touchscreen.

## v0.3.16 (15 Nov 2026)

### Fixed
- **CapsLock toggle from Android / touch keyboards** — a **Caps** button has been added to the key bar so you can toggle CapsLock on the remote PC even when your device has no physical CapsLock key (phone, tablet, Chromebook touchscreen).
- **Host→viewer file clipboard — files overwritten after paste** — after Cipher Desk writes the received files to the Windows clipboard (CF_HDROP), a cascade of internal clipboard notifications was overwriting the entry before you could paste. The host worker now ignores all clipboard changes for 5 seconds after writing CF_HDROP, so the file remains available for pasting.

## v0.3.15 (14 Nov 2026)

### Fixed
- **Paste to host (viewer→host file clipboard) — "Access is denied." fix** — the Windows host worker retries opening the clipboard for up to 4 seconds now (up from 0.5 s). Windows Clipboard History, clipboard managers, and antivirus software can hold the clipboard lock for over 500 ms; the old limit caused `OpenClipboard` to give up and silently discard the pasted files. The error `write_files (CF_HDROP) FAILED — Access is denied.` should no longer appear.

## v0.3.14 (14 Nov 2026)

### Fixed
- **CapsLock / NumLock / ScrollLock sync** — when you connect to a remote PC, Cipher Desk now sends your keyboard's current lock-key state to the host immediately. The host adjusts its own lock keys to match, so typing is correct from the first keystroke. Previously the host ignored the viewer's lock state, causing CapsLock or NumLock to appear active on the remote even when it was off locally (or vice versa).

## v0.3.13 (14 Nov 2026)

Fix Windows build: correct `ILCombine` and `SHGetPathFromIDListW` call signatures for
`windows` crate 0.62 — `ILCombine` takes `Option<*const ITEMIDLIST>` (not bare pointer),
`SHGetPathFromIDListW` takes `&mut [u16; 260]` (not `PWSTR`). This should make
host→viewer file clipboard work on Windows.

## v0.3.12 (14 Nov 2026)

Diagnostic build: adds a direct `cargo build` step before the Flutter build so the actual
Rust compile error is visible in CI annotations (Cargokit/MSBuild previously swallowed it).
No functional change.

## v0.3.11 (14 Nov 2026)

Builds on v0.3.10. The About screen shows **0.3.11**.

- **Fix Windows build** (Shell IDList Array code now compiles on the Windows runner — corrected `SHGetPathFromIDListW` return-type handling and `ILFree` argument; added `Win32_UI_Shell_Common` feature).

## v0.3.10 (14 Nov 2026)

Builds on v0.3.9. The About screen shows **0.3.10**.

- **Fix host→viewer file clipboard (second attempt).** Windows 11 Explorer
  puts files on the clipboard using the Shell IDList Array format
  (`CFSTR_SHELLIDLIST`) rather than `CF_HDROP`. The host poller now reads
  the Shell IDList Array as a fallback: each item is a PIDL that
  `SHGetPathFromIDListW` converts to a full path. `CF_HDROP` is still tried
  first for compatibility with older Windows versions. When `CF_HDROP` is
  absent the log now lists every format that *is* on the clipboard, which
  confirmed the root cause and will help diagnose edge cases.

---

## v0.3.9 (14 Nov 2026)

Builds on v0.3.8. The About screen shows **0.3.9**.

- **Fix host→viewer file clipboard.** On modern Windows (10 22H2+ / 11),
  Explorer stores copied files using virtual clipboard formats; CF_HDROP
  is synthesised on demand the first time `GetClipboardData` is called.
  The host clipboard poller was checking `IsClipboardFormatAvailable(CF_HDROP)`
  first and exiting early when it returned false, so it never triggered the
  synthesis and always missed host-side file copies. Fixed by opening the
  clipboard and calling `GetClipboardData(CF_HDROP)` directly, which causes
  Windows to synthesise CF_HDROP from the shell format.
- **Auto-clean Received folder.** Files received from the viewer are now
  deleted at the start of each new session, so the Received folder no longer
  accumulates duplicates across connections.

## v0.3.8 (14 Nov 2026)

Builds on v0.3.7. The About screen shows **0.3.8**.

- **More host clipboard diagnostics.** Adds detailed logging to the host-side
  clipboard poller to show exactly whether the poller starts, detects the
  clipboard change, finds CF_HDROP files, and sends them to the viewer.
  Needed to pinpoint the host→viewer file clipboard failure.

## v0.3.7 (13 Nov 2026)

Builds on v0.3.6. The About screen shows **0.3.7**.

- **File clipboard diagnostics.** Adds detailed logging throughout the
  clipboard file-transfer path (both directions) to identify why
  Explorer Ctrl+C → Ctrl+V between two Windows PCs is not working.
  Check the WORKER.LOG on both the viewer and host after attempting a
  file copy to see which step is failing.

## v0.3.6 (9 Nov 2026, pre-release)

Builds on v0.3.5. The About screen shows **0.3.6**.

- **Copy and paste on by default.** New connections now have clipboard sharing
  enabled (both directions) out of the box. Existing connections that were
  saved with it off still need a one-time "Turn on now" tap — a banner appears
  at the top of the session screen for 60 seconds with that button.

- **Clearer file-send message.** After tapping "Send a file to the remote
  computer", the app now says "ready — press Ctrl+V in a folder on the remote
  computer to paste it there", so you know exactly what to do next on the
  remote side.

- **Received-file location shown.** When a file arrives from the remote
  computer, the notification now shows the full path where it was saved (on
  Android and Linux). On Windows it still says "press Ctrl+V in any folder"
  because the file is put on the clipboard.

## v0.3.5 (9 Nov 2026, test release)

Builds on v0.3.4. The About screen shows **0.3.5**.

- **Report Problem button.** After a connection error or disconnect, a new
  "Report Problem" button appears on the error screen. Tapping it exports a
  plain-text log of the session — connection events, errors, reconnect attempts,
  quality switches and clipboard events. On Android the OS share sheet opens so
  you can send it anywhere; on Windows and Linux a save dialog lets you pick
  where it goes. No passwords or screen content are ever included.

- **Floating control button fades when idle.** The overlay button shown in
  full-screen mode is now 25 % opaque when you are not interacting with it, so
  it does not cover what you are looking at. It snaps back to full brightness
  when you hover over it, drag it, or tap it to open the panel.

## v0.3.4 (9 Nov 2026, test release)

Builds on v0.3.3. The About screen shows **0.3.4**.

- **Fixed: Password door locks out from Tailscale reconnect floods.** When
  Tailscale uses a relay (both devices behind hard NAT), rapid reconnect
  attempts caused TLS-layer errors that counted as failed sign-in attempts.
  Five of them in a row triggered the 15-minute lockout even when no wrong
  password was ever entered. Now only a real wrong-password error (NLA
  credential failure) counts toward lockout.

## v0.3.3 (8 Nov 2026, test release)

Builds on v0.3.2. The About screen shows **0.3.3**.

- **The app now stays with it for longer when the network drops**, instead
  of giving up after about 17 seconds. A relayed connection (for example
  over Tailscale when it can't connect the two computers directly) can take
  longer than that to recover, even though the computer is reachable a
  moment later by other means. Now retries for about 1.5 minutes before
  showing "Connection lost."
- **Fixed a file copy-paste error:** pasting a folder or several files
  copied from the host could show Windows' own "Error Copying File or
  Folder: The object invoked has disconnected from its clients." Each file
  was being put on the clipboard separately as it arrived, which could land
  mid-paste. Now waits for the whole batch to finish arriving before
  putting it on the clipboard once.

## v0.3.2 (8 Nov 2026, test release)

Builds on v0.3.1. The About screen shows **0.3.2**.

- **Fixed: turning on "Copy and paste for new connections" in Settings did
  nothing for a connection you had saved earlier.** That setting only
  applies to connections created after it — each existing connection keeps
  its own copy-and-paste setting. If it's off when you connect, there's
  now a **"Turn on"** button right on the notice, which turns it on for
  that connection and reconnects immediately — no need to find the
  connection's edit screen.
- **Online / offline dot on each saved connection.** A small green dot on
  its icon means the computer answers right now; red means it doesn't
  (off, asleep, not sharing, or not reachable from here). Checked every
  15 seconds; nothing is sent to the computer besides the same quick
  connection check "Check readiness" already did.

## v0.3.1 (8 Nov 2026, test release)

Builds on v0.3.0. The About screen shows **0.3.1**.

- **Keyboard shortcuts and full-screen controls no longer sit fixed on top of
  the screen.** Each is now a small round button you can drag anywhere;
  tap it to open the keys (or the full-screen/view buttons), tap again to
  close them. The button itself always stays reachable, so full screen and
  disconnect are never blocked off.

## v0.3.0 (8 Nov 2026, test release)

Builds on v0.2.9. The About screen shows **0.3.0**.

- **Any Windows display scale on the shared computer.** The always-on sharing
  service now knows about display scaling (125 %, 150 %, ...). Before, the
  shared picture could be cut off (the taskbar missing) and clicks could land
  in the wrong place on such a screen.
- **Copy and paste is easier to find and turn on.** The connection setting is
  now called *Copy and paste (text and files)* (it was "Share clipboard (text
  only)", although it also controls files). A new *Share screen* connection
  starts with it on, and a connection that has it off says how to turn it on.
- **More reliable file copy.** Right after Ctrl+C, File Explorer can hold the
  clipboard for a moment; Cipher Desk now waits for it instead of missing the
  copy, on both computers.

## v0.2.9 (7 Nov 2026, test release)

Builds on v0.2.8. The About screen shows **0.2.9**.

- File copy and paste now handles **folders** (with everything inside them)
  and **files of any size**. Files travel in small pieces written straight to
  disk, so large downloads and .zip files work too. The viewer
  shows "Receiving … from the remote computer" with the number and size of the
  files; paste with Ctrl+V once they have arrived. An unfinished file is never
  left behind if the copy stops half-way.
- Two-step verification setup shows a **QR code**: scan it with Google
  Authenticator ("Scan a QR code") instead of typing the key.

## v0.2.8 (7 Nov 2026, test release)

Builds on v0.2.7. The About screen shows **0.2.8**.

- **Copy and paste files** (Share screen, Windows): copy files in
  File Explorer with **Ctrl+C** on either computer, then press **Ctrl+V** in a
  folder on the other one. Works both ways while a session is open, also with
  the Cipher Desk window minimised. The connection's *Clipboard* setting must
  allow the direction (*Both ways* for both). Files only (not folders), up to
  100 MB each; a copy of each file is also kept in the *Received* folder.
- **Two-step verification with Google Authenticator** for always-on sharing:
  on the computer being shared, open *Share screen* and turn on **Two-step
  verification**, add the key to Google Authenticator, and confirm with a code.
  After that, a device connecting with the password is asked once for the
  6-digit code, then remembered for 30 days. Five wrong codes block code entry
  for 15 minutes. *Ask to connect* is not affected (someone at the computer
  accepts instead).

## v0.2.7 (7 Nov 2026, test release)

Builds on v0.2.6. The About screen shows **0.2.7**.

- **Ask to connect (no password)**: for a *Share screen*
  connection, choose **Ask to connect** in its ⋮ menu. On the other computer,
  where always-on sharing is turned on, a popup asks whether to allow it. The
  screen appears only after someone there clicks **Yes**; **No**, or no answer
  within 30 seconds, refuses it and the viewer shows "The other computer didn't
  allow it". Connecting with the password still goes straight in.
- Uses the port after the sharing port (3396 with the default 3395).

## v0.2.6 (7 Nov 2026, test release)

Builds on v0.2.5. The About screen shows **0.2.6**.

- Share screen on Windows: the Cipher Desk window on the shared computer now
  really shows up for the viewer. In v0.2.4 and v0.2.5 it could still stay
  hidden from the picture (while taking clicks) when the app had just started.

## v0.2.5 (7 Nov 2026, test release)

Builds on v0.2.4. The About screen shows **0.2.5**.

- **Smoother picture**: when a large part of the remote screen changes at once
  (a window opening, a page loading), the change now appears in one go instead
  of being drawn in bands from top to bottom. Most noticeable with *Best
  quality*. Video and scrolling keep moving as before.

## v0.2.4 (7 Nov 2026, test release)

Builds on v0.2.3. The About screen shows **0.2.4**.

- **Picture quality** setting per connection: *Best quality*,
  *Balanced* (the default) or *Speed*. Change it in the connection's settings or
  from the quality button in the session toolbar (changing it reconnects).
  - *Best quality* with Share screen is lossless: every pixel arrives exactly
    as on the other computer, so small text is perfectly sharp. It uses the most
    data, so it suits a fast connection.
  - *Balanced* is much sharper than before.
  - *Speed* sends the least data for slow connections; the picture is softer.
- **Less lag** with Share screen: the host always sends the newest picture
  instead of a queue of older ones, so a slow connection lowers the frame rate
  rather than adding delay. Up to about 30 pictures a second.
- **View modes** in the session toolbar: *Original size* (sharpest, one remote
  pixel per screen pixel; move the mouse to an edge to see more), *Shrink to
  fit* and *Stretch to fill*.
- **Full screen** now really fills the screen: on Windows the taskbar is hidden,
  and on Android the status and navigation bars are hidden.
- Share screen: the Cipher Desk window on the shared computer is now visible
  to the viewer and can be used. Before, it was hidden from the picture but still
  took clicks, so it could block the viewer without them seeing it. The sharing
  password is masked while someone is viewing. (*Block screenshots* on Windows
  now protects the remote screen you are viewing.)

## v0.2.3 (7 Nov 2026, test release)

Builds on v0.2.2. The About screen shows **0.2.3**.

- Share screen: keyboard and mouse now work when you connect through the
  always-on background mode. Windows was refusing every key and click
  ("access denied") even though the screen was showing.
- Share screen: *Start sharing* no longer fails with "port in use" while
  always-on sharing is running. It now says that always-on sharing is already
  on, so viewers can connect straight away.
- The diagnostic log now says which screen (desktop or sign-in screen) keys and
  clicks go to, and reports refused input once instead of once per key.

## v0.2.2 (5 Nov 2026, test release)

Builds on v0.2.1. The About screen shows **0.2.2**.

**Always-allow connections** — a connection can now be set to *Always allow* so the
Share screen host accepts it without asking for approval each time. Toggle it on the
connection's detail page. Use this for a phone or computer you own; keep the default
*Ask each time* for other devices.

**Custom Share screen password** — you can now replace the generated password on the
Share screen page with one you choose. Tap *Change password*; the new password is
saved in Windows Credential Manager like the generated one. Tap *Reset to generated*
to go back.

**Approval prompt on the host** — when a new device connects to Share screen in *Ask
each time* mode, a prompt now appears on the host computer asking whether to allow
it. If nobody answers within 30 seconds the connection is refused. The viewer sees a
clear "waiting for approval" message while this is happening.

**Clipboard** (Private Remote Desktop) — clipboard sharing is now fully two-way:
text you copy on the remote computer appears in this device's clipboard too. The
direction icons in the title bar show which way copying is active.

**File transfer** (Private Remote Desktop, Windows host) — drag a file onto the
session window, or use the new *Send file* button in the toolbar, to copy it to the
remote computer's desktop. Progress is shown in the toolbar. Files up to 256 MB; one
at a time. This is a first version — please test it and report any issues.

## v0.2.1 (31 Oct 2026, test release)

Supersedes the v0.2.0 test drafts. If you tested v0.2.0 and found Share screen
laggy or unresponsive to mouse/keyboard, that was the older draft — this build
fixes it. The About screen shows **0.2.1**.

- Share screen: the host now services mouse and keyboard **before** encoding each
  screen frame, so control works (it was being starved by the screen video)
- Much smoother picture: the viewer requests **RemoteFX**, so both Share screen and
  Private Remote Desktop send compact whole-frame updates instead of large bitmaps
  (no more pixel-by-pixel painting), at ~20 frames a second
- Viewer: **stretch to fill** the window (or keep aspect) and an **immersive
  fullscreen** mode with a floating exit button
- A privacy-safe Share screen diagnostic log (no passwords, keystrokes or screen
  content) to help track down any remaining input issues

## v0.2.0 (30 Oct 2026, test release)

Not yet independently security-reviewed; see [docs/RELEASING.md](docs/RELEASING.md).

- Three connection methods, chosen per connection, with a two-question helper: **Private Remote Desktop**, **Share screen** and **VNC** ([which one to use](docs/CONNECTION-METHODS.md))
- **Share screen** (Windows): a new *Share screen* page lets your phone or another computer see and control this computer's screen while it stays visible here, on any Windows edition. Encrypted, with an identity code to check, a generated password kept in Windows' secure storage, and a 15-minute pause after 5 wrong passwords
- Share screen options: start sharing when Cipher Desk opens, open Cipher Desk when you sign in to Windows, and a "Your screen is being shared" banner with Stop
- **VNC**: connect to computers running a VNC program such as TightVNC, only on your own network or Tailscale, because VNC isn't encrypted
- Windows: the Cipher Desk window is now hidden from screenshots and screen sharing (setting *Block screenshots*, on by default), and always while sharing
- Step-by-step tutorials for each method: [Private Remote Desktop](docs/methods/PRIVATE-REMOTE-DESKTOP.md), [Share screen](docs/methods/SHARE-SCREEN.md), [VNC](docs/methods/VNC.md)

## v0.1.0 (30 Oct 2026, test release)

Not yet independently security-reviewed; see [docs/RELEASING.md](docs/RELEASING.md).

- First version: a secure Remote Desktop (RDP) viewer for Windows, Linux and Android, with one shared Rust core built on IronRDP
- Secure connections only: Network Level Authentication (NLA) and TLS 1.2 or 1.3; older, unprotected connections are refused
- Certificate check on the first connection, then the certificate is pinned; a changed certificate blocks the connection before any password is sent
- Optional saved passwords, kept only in Windows Credential Manager, the Linux keyring or the Android Keystore, with Windows Hello or the Android screen lock before use
- Optional two-way text clipboard, off by default, with a one-direction choice per connection
- Keyboard and mouse, touch gestures, trackpad mode, pinch to zoom up to 4×, two-finger scrolling, and a key bar with Ctrl+Alt+Del, Windows key, arrows and F1–F12
- Saved connections with search, Wake-on-LAN, a readiness check, connection history, and export / import without passwords
- Reconnects by itself after a network drop (up to 3 tries, same certificate); never retries a wrong password
- Disconnects when idle (30 minutes by default) and, on Android, 5 minutes after you leave the app
- Clear error messages that say what to do next, with a help page listing all of them
- Light and dark themes; screenshots blocked on Android by default
- Packages: Windows MSI and portable ZIP, Linux .deb and AppImage, Android APK
- Ctrl, Alt and Shift on the key bar stay held until tapped again, for key combinations on touch screens
- Phones and tablets get a landscape remote desktop (up to 1920×1080)
- Asks before disconnecting when you press Back during a session
- A password is only asked for in the connection form when you choose to save it
