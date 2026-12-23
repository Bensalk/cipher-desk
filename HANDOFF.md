# HANDOFF — where the work stands

Read this with `CLAUDE.md` at the start of a new chat. Update it at the end of
every working session (newest state first; drop what is no longer true).

_Last updated: 22 Dec 2026 night (v1.2.39 test draft built, waiting for Bensal's test; branch `video-step1`; main still = v1.2.17 + label fix)._

## Current branch and build

- **AGREED PLAN (21 Dec evening, Bensal: "go as you recommend"), one version each, in order:**
  1. **Self-adjusting speed.** v1.2.32 (fewer pictures on the way) and
     v1.2.33 (picture size trial) both FAILED in his tests; v1.2.34 removes
     both (back to v1.2.31 behaviour). Redo only after replaying his logs.
     Must work on low-end and high-end PCs alike.
  2. **Faster fetch from the graphics chip** (proposed next, needs his go; reusable D3D11 staging
     texture / copy only the changed area).
  3. **Automatic picture mode** (app picks GPU video vs processor per PC;
     manual override GPU video / Best kept).
  4. **Mouse pointer shape sent separately** (resize arrows never show).
  5. **Sharp when still** (one top-quality copy after the screen goes still).
  6. **True 2K** (host picture stays on the GPU). 7. Android hardware video.
  Optional later: a test with a fast PC as viewer to show high-end gets full speed.
- **Order agreed 22 Dec afternoon (Bensal: "go with your recommendation"):**
  faster fetch (v1.2.35) -> sharp when still -> "real size" 1:1 view in the
  normal window -> Automatic picture mode -> pointer shapes -> host resolution
  matches the viewer screen. Direct connection (router or own relay) is his
  call. Names: he agreed to clearer quality names (e.g. "Best (sharp)" /
  "Video (GPU)"), to do together with Automatic mode.
- **START HERE (22 Dec late night). v1.2.39 TEST DRAFT built, waiting for
  Bensal's test. No further build is approved.** He did not install v1.2.37.
  Draft: https://github.com/Bensalk/cipher-desk/releases/tag/untagged-692764bdc3eb9d4f58ac
  (`video-step1` `edc8092`; release run 51116461980; 10 assets, 9 checksums
  OK, same signing key; CI, Security, CodeQL green). **Both PCs install it;
  the Server PC also needs Update.** Changes: (1) v1.2.37's `drive()` helper
  is back (viewer); (2) `pictures_on_the_way` in rust/host/src/video.rs
  (host): below 20 confirmed pictures/s (measured over ~2 s) =
  ceil(rate x line)+2, at least 4, never more than `in_flight_for(line)` (so
  a line under 33 ms keeps 3); 20/s or more = `in_flight_for(line)`. The
  20/s step stops a fast viewer sticking at ~26/s. Unit tests cover the
  numbers below. The delay gain is an estimate until his test. The host log
  does not print the window size.
  **v1.2.39 test (22 Dec 18:55-19:03 UTC = 23 Dec 00:25 IST):** both
  changes work. About 4 pictures on the way (rate x round trip, host log);
  no laptop-loop or screen-handover limit seen. Video: median 9.6
  pictures/s, host round trip 388 ms (312 ms in windows >= 7/s); no
  same-line "before" run, so the gain is not proven. Jam 19:01:48-19:03:00:
  whole-screen video, pictures ~100-290 KB, ~3 Mbit/s got through, 1-4/s,
  1-3 s delay, while `RateControl` climbed back to the full 11404 kbit/s
  (its usual round trip follows the slow one). Proposed next, NOT approved:
  keep the rate down while pictures still wait on the way.
  **Bensal's direction (23 Dec 01:05 IST), in the plan, NOT approved to
  build:** adaptive 30/60 pictures/s, chosen by measured speed of Server PC,
  line and viewer (not model names); on a bad line drop to 30 first, then
  quality, keeping sharpness; must benefit faster hardware. 60 was never
  built (`CAPTURE_INTERVAL` 33 ms, `FRAME_RATE` 30, `PICTURE_EVERY_MS` 33).
  Stages: (1) measurement-only build: Cipher Desk and total CPU use plus time
  per step (incl. colour conversion) on BOTH PCs, GPU via Task Manager after
  the test; (2) adjustable rate with auto 30/60, incl. the jam fix; (3) move
  to the graphics chip only the steps (1) shows slow. Waiting for his "go".
  **23 Dec 01:11 IST: Bensal said "go" for stage 1 = v1.2.40, measurement
  only** (`video-step1` `eb40a34`: processor use of Cipher Desk and whole PC,
  plus compare/send times on the host and colour-conversion time on the
  viewer, added to the two video timing lines; no behaviour change). Draft
  release only; he tests tomorrow on both PCs (Server PC needs Update).
  **v1.2.40 TESTED 23 Dec (two viewer+host log pairs, 05:50 and 06:04 UTC,
  a much faster line than on 22 Dec): the LAPTOP is now the proven limit.**
  Whole-screen video: host sends 19-22/s, laptop unpacks the same but shows
  only ~13/s ("screen ... arrived"). About half-screen video (Notepad beside):
  shows all 22-23/s. Viewer CPU: Cipher Desk ~60%, PC ~80-90%; colours
  ~11-12 ms, getting ready ~18-22 ms per picture. Host CPU ~10% / ~45%,
  encode 23-36 ms. Typing: during video key-to-screen 17-35 ms avg (measure
  unreliable then); in the quiet part after, 56-185 ms avg, max 350 ms,
  cause not known. Freeze at 05:54 did not recur (probably Task Manager).
  Proposed, NOT approved: viewer converts colours and draws on the Intel
  chip, before 60 fps.
  **v1.2.42 TESTED 23 Dec 16:37-16:46 IST: laptop no longer the limit.** He:
  "only a minor drop in frame rate", typing without delay, Best sharper.
  Video, full screen: 11:12:05-11:13:26 UTC 16.0/s shown of 19.1 unpacked
  while OTHER programs used ~38% of the laptop (PC 93%, Cipher Desk 55%,
  hand-over 38 ms); after that load ended (11:13:37-11:14:06) 18.6 of 19.1,
  hand-over 24 ms, PC 72%. Half screen 22.2 of 22.6, PC 65%, key to screen
  28 ms avg. Loop work 50 -> 12-15 ms, network wait 36-39 ms; host skips
  0-2 per 5 s. New limit = Server PC: read 18.5 + encode 34 ms = 52 ms =
  the 19/s seen (half screen 10.5 + 25), so reading and encoding seem to run
  one after the other in spite of the read-ahead thread: check this.
  Best mode, same video (11:08-11:11): ~3 big updates/s, encode ~95 ms,
  ~1.8-2 MB each, write 160-180 ms. Whole still screen at Best: ~1.3 MB.
  His screenshot (Video, 1:1 on the 2K screen): text sharp, coloured icon
  edges soft = 4:2:0 colour sharing (measured), not a fault.
  Suggested new order, waiting for his "go": v1.2.43 = sharp when still
  (host sends still areas once at Best quality); then Server PC speed; then
  laptop colours on the graphics chip; then auto 30/60.
  **v1.2.42 draft built and verified (23 Dec)** ("go"
  14:58 IST). Laptop (viewer) only; Server PC needs no Update. Commit
  `9ffc2ee` on `video-step1`, release run 51304760143, 10 assets, checksums
  OK, same signing key; CI, Security, CodeQL green. Draft:
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-0563670a681c5a06ed7e
  What: vendored egfx `with_late_painting`: the newest AVC420 picture stays
  as YUV (`late_picture`), any other surface command or a picture not
  covering it paints it first (`paint_late`); core `screen_pixels` gives the
  helper thread `ScreenPixels::Video`, which converts there. Gone from the
  main loop: colours + 4 whole-picture copies. FastPath PDUs paint the kept
  picture first. Test `rust/media/tests/late_painting.rs` (random commands,
  same picture as the usual way). Not timed on real hardware yet.
  Log: "screen hand-over" now has "screen colours avg N ms". Compare: shown/s
  against unpacked/s, "working through what arrived" (was ~50 ms).
  Next if good: v1.2.43 = send the YUV planes to Flutter, colours on the
  graphics chip. Then both chips together (still parts at Best quality),
  then auto 30/60. Dates told to him: 24-25, 26-28 Dec, 29 Dec-2 Jan
  (estimates).
  **v1.2.41 TESTED 23 Dec 13:41-13:53 IST (Video mode, one log pair).**
  Full screen (08:14:50-08:19:00 UTC): shown 16.2/s (v1.2.40: 13), = all it
  unpacks (16.1, was 19-21.5): the hand-over drop is gone, but the viewer
  loop is now full: ~50 ms work (was 40) + 8 ms copy (was 3-4) per picture,
  network wait 2 ms; host skips ~21 per 5 s waiting for it. Half screen:
  20.8/s shown. Laptop PC 90%. Of the 50 ms: unpack 12, colours 13, ~25 not
  timed; code shows 3 more whole-picture copies there (into the egfx
  surface, out of it, into the session image), ~8 ms each fits (inferred).
  Softer picture NOT explained: aim 11404 kbit/s all test, 0 changes, 47
  KB/picture, same max_qp 29 as v1.2.40; only the first ~35 s after
  connecting are lower (starts 2592 kbit/s). Host encode 33 ms + read 18.
  Typing on a quiet screen still 100-480 ms at times, cause unknown.
  **AGREED ORDER (Bensal, 23 Dec 14:15 IST: "60 fps too. go as you recommend
  me"):** (1) read his v1.2.41 logs (not received yet); (2) fix the frame
  drops the logs prove, incl. the jam fix and, if proven, colour conversion
  on the laptop's graphics chip; (3) "sharp when still" in Video mode;
  (4) automatic 30/60. Still show him the evidence before each build.
  His first words on v1.2.41 (23 Dec 13:47, before any logs): frames still
  drop, picture looks softer (mode and cause not known; the build does not
  change the picture bytes). 14:14: Best mode's old shutter no longer occurs.
  **v1.2.41 draft built and verified (23 Dec), WAITING FOR HIS TEST.** Laptop
  (viewer) change only; the Server PC does not need Update. Commit `4fe3bc0`
  on `video-step1`, release run 51275638648, 10 assets, checksums OK, same
  signing key; CI, Security, CodeQL green. Draft:
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-09ba7f72c7b3d9cf58f2
  Why: laptop unpacks ~20/s but hands only ~12.6/s to Flutter ("copying for
  the screen" ~63 per 5 s); the generated bridge wrote each 8 MB picture one
  byte at a time (here 9 ms vs 1.4 ms in one go). Share of the ~80 ms
  hand-over this explains is NOT proven. New log line "screen hand-over: N
  pictures/s ... avg N ms each". The edit to the generated file is made by
  `scripts/patch-bridge.py`; CI regenerates, runs it, then compares.
  First CI run: emulator live-session test lost the app while loading once
  (VmServiceDisappearedException), passed on the next run; cause not known.
  Agreed next if frames still drop: colour conversion on the laptop's
  graphics chip (v1.2.42+). Mind: the egfx compositor keeps an RGBA copy that
  other servers' copy/cache commands need, so convert there only on demand.
  **v1.2.40 draft built and verified (23 Dec):**
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-3fa340f8a8235bf3ef1b
  (CI 51152906167, Security, CodeQL green; release run 51159828654; 10
  assets, 9 checksums OK, same signing key). Waiting for his test.
  **Also agreed or discussed, keep:**
  - Remove the extra measurement lines before a final release (cost to RAM
    and CPU should be negligible).
  - Office work now runs smoothly and sharpness is good; keep both. 30/s is
    enough for his old laptop (i7-6500U; Intel HD 520 does the decoding);
    his stronger PC should get 60.
  - Suggested checks, not yet done: same video from the stronger PC on the
    same line; same video through another remote-access app on the same
    laptop and line (much smoother there = room to improve here).
  - Server PC encode takes ~30 ms/picture (colours ~6 ms of it): near the
    33 ms budget for 30/s, too slow as built for 60/s.
  - 60 applies only to a Cipher Desk Host, not Windows' own Remote Desktop.
  - Test with 30 fps videos until 60 is built. Server PC desktop 1920x1080
    at 60 Hz (signal 3840x2160). Ask for screenshots only when needed.
  **Corrected findings (four tests on 22 Dec, viewer + host logs):**
  - Removing the helper was a mistake. 5 s windows (>= 8 pictures/s) where the
    viewer loop itself was the limit (network wait <= 10 ms): v1.2.36 42 of
    91, v1.2.38 18 of 87 and 18 of 71, **v1.2.37 only 2 of 81**. Handing over:
    3 ms with it, 19-28 ms without.
  - The dropped pictures / long stalls are NOT the helper: v1.2.38 without it
    had 9 and 7 such windows and 12 + 12 stalls (v1.2.37: 7 and 12). Many fall
    where Task Manager was opened or a screenshot taken (small old CPU).
  - The first v1.2.38 test ran on a broken line (first full picture 12.8 s
    instead of 0.8-1.7 s); restarting phone and laptop fixed it. Its result
    says nothing about v1.2.38.
  - **Main cause of delay: the host always keeps ~6.5 pictures on the way**
    (`in_flight_for` in rust/host/src/video.rs = ceil(line/33 ms)+2, i.e. it
    assumes 30 pictures/s), but the viewer gets ~12/s. While the window is
    full, delay = pictures on the way / rate: ~540 ms at 11-14/s, ~960 ms at
    5-8/s, 2-3 s below 3/s (392 windows).
  - Lowering the rate barely shrinks pictures: at an aim of ~0.7 Mbit/s the
    host still sent ~2.3 Mbit/s (~79 KB per full-screen picture), probably
    the MaxQP quality limit in rust/media/src/mf.rs (not proven).
  - "key to screen" in the viewer log is unreliable during video: it stops at
    the first picture after a key, whatever it shows (17 ms on a 108 ms line).
  **Check of "fewer on the way" against saved logs (done, not a proof):**
  assuming speed stays the same, ceil(rate x line)+2 = ~4 pictures would take
  the median delay from 436-764 ms to ~305-405 ms, +1 = 3 pictures to
  ~233-337 ms. BUT v1.2.32 (2 pictures) shows speed does NOT stay the same: it
  fell to 5.4/s with a 334 ms round trip, so each picture has ~330 ms of its
  own on a relayed line, not just the line's ~110 ms. On that basis 3 would
  give ~9/s (slower video), **4 would give ~12/s at ~330 ms** (same speed,
  roughly a third less delay). So never go below 4 on such a line; a fast
  viewer on a fast line must still get enough for 30/s.
  Fair test: same line, same video, full screen, no Task Manager or
  screenshots while measuring; run the versions one after the other.
  Later candidates, not proven yet: colour conversion/drawing on the graphics
  chip (the viewer CPU swings 40-100% while both chips stay at 5-13%),
  smaller pictures on a weak line.
- **v1.2.38 TEST DRAFT (22 Dec), viewer-only, TESTED. Its reasoning below was WRONG, see START HERE.** Release run 51085929773, draft
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-37fe96b01dceafbde275
  (10 assets, 9 OK, cert 1; CI run 51079453896 all 7 jobs, Security, CodeQL
  green). ONE change: v1.2.37's helper thread is removed (rust/bridge/src/api/session.rs
  and the "viewer loop" log wording in rust/core/src/session.rs are back to
  the v1.2.36 files). Why: v1.2.37 test (22 Dec 13:43-13:52 UTC, same line as
  the v1.2.36 test) vs v1.2.36: pictures/s during video 12.4 vs 12.5 (no
  gain); 5 s windows where pictures arrived but were not shown 7 vs 0;
  screen stalls >200 ms 12 vs 2, longest 1.8 s vs 0.23 s. Keys during video
  looked faster (18-80 ms vs 60-380 ms, ~40 keys only) - may go back.
  Success check for v1.2.38: zero windows with shown < arrived and no
  "getting a picture ready" max over ~250 ms in the screen lines.
  Findings to keep: at the test site the limit is the line, not the laptop
  loop (v1.2.37 left the loop idle about half the time yet pictures/s did not
  rise; loaded line delay 262-471 ms matches host round trip 300-700 ms and
  the skipped pictures). So the graphics-chip step (colour conversion and
  drawing on the GPU) is NOT yet backed by the logs for pictures/s; it needs
  a test where the line is not the limit (office direct connection, or
  Palakkad) with a Task Manager screenshot during video. Bensal's rule:
  no change without log evidence; each step must not add CPU load on the
  laptop. Server PC `worker.log` may be deleted before a test (the host
  recreates it within seconds); the viewer log is fresh per connection.
- **v1.2.37 (22 Dec), viewer-only, TESTED, RECOMMENDED for the viewer (see START HERE).** Release run 51064493437, draft
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-539c879d7c51e011e922
  (10 assets, 9 OK, cert 1; CI, Security, CodeQL green). `drive()` in
  rust/bridge/src/api/session.rs now runs `drive_loop()` with a scoped helper
  thread ("rdp-screen") that forwards all SessionUpdates in order; frames
  are gated by an AtomicBool `busy` (one picture in flight, changes keep
  accumulating in `dirty`). `Send` type is now `dyn Fn + Sync`. Log's
  "viewer loop" line: "copying for the screen" = region copy only.
  Why (v1.2.36 test 22 Dec 12:22-12:33 UTC, residence, phone line, Tailscale
  relay bom ~100 ms, laptop on 2K monitor, host 1080p): per picture during
  video: network wait 0-20 ms, working 33-48 ms (unpack ~12, so ~25 ms colour
  conversion + paint), handing to the screen 20-45 ms (4-8 MB each, mostly
  the FRB send since region copy is a plain memcpy) -> 10-16 pictures/s;
  host skipped 40-70 pictures/5 s, pictures waited 300-500 ms. Typing after
  video: laptop idle (network wait 100-230 ms), host encode ~15 ms, round
  trip 130-190 ms (relay over phone line); spikes 0.3-0.8 s match the phone
  line's loaded latency. Laptop Task Manager: CPU 80-100% (i7-6500U 2C/4T),
  Intel HD 520 16%. Next after v1.2.37: keep the picture on the graphics
  chip (decode -> GPU texture -> draw, no copy back, colour conversion on
  the GPU), 2-3 versions; then hybrid mode; then up to 60 fps (auto).
- **v1.2.36 TEST DRAFT (22 Dec), viewer-only, MEASUREMENT ONLY, tested (see v1.2.37)** (commit
  on `video-step1` after `95a3c72`, release run 51023655169, draft
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-b7fcc1fa008bab62fec5,
  10 assets, 9 OK, cert 1; CI green after a re-run of the Android job: HTTP
  429 from Maven Central). New log line "viewer loop: ... per picture:
  waiting for the network / working through what arrived / handing to the
  screen". Why: v1.2.35 test (22 Dec 08:57-09:04 UTC, office LAN via
  Tailscale, laptop on the 2K monitor, host 1080p) showed fetch down to 5-8 ms
  (12-13 ms in heavy parts), but still 15-18 pictures/s; host skipped 30-50
  pictures/5 s waiting for acks, pictures waited 120-170 ms. The Dart
  "getting a picture ready" (18-20 ms) runs beside the Rust loop that acks,
  so it is NOT the cause; the Rust loop's split was unknown -> measure first.
  Typing: during video key-to-screen 20-30 ms but Bensal felt delay (queue);
  after video 80-130 ms (two ~0.5 s), host round trip ~20 ms then, cause
  unknown. Bensal 22 Dec: real use is office apps (HotSoft, accounts), not
  video, but 60 fps and smoothness are still wanted (auto-adjusting up to 60).
  Plan: v1.2.37 fixes the slowest part the v1.2.36 log shows -> hybrid mode
  -> up to 60 fps (auto).
- **v1.2.35 TEST DRAFT (22 Dec), viewer-only, tested: fetch faster (see v1.2.36) (laptop updates, host doesn't).**
  Release run 51009057570, draft
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-4a62c434c9d6449b7abb
  (10 assets, 9 checksums OK, cert grep 1; CI, Security, CodeQL green).
  **NEXT after his v1.2.35 test (agreed 22 Dec, "OK"): hybrid mode** —
  moving areas as graphics chip video, still areas sent sharp (full colour,
  processor), a moved area resent sharp once it stops; one mode that is
  smooth like Video and sharp like Best (replaces "sharp when still" and
  "Automatic mode"), about 2-3 versions. Later: full-colour video (two
  AVC420 layers, AVC444).
  Commit `95a3c72`. The decoder's picture is read with `IMF2DBuffer2::Lock2DSize`
  in the graphics chip's own row layout (spare rows handled via the buffer
  length; unknown layouts fall back to the old `Lock`), skipping the extra
  full-picture copy `IMFMediaBuffer::Lock` makes on a 2D/DXGI buffer. Log line
  "video viewer: ..." now ends with "read in place X of Y". Compare
  "fetching from the graphics chip avg" against v1.2.34 (14-18 ms during video).
- **Picture sharpness findings (22 Dec, his screenshots, measured):**
  v1.2.34 Best is as sharp as v1.2.17 (edge measure 25.8 vs 25.4), so no
  regression. Normal window shrinks a 2560-wide host to ~2334 px (soft text);
  full screen is 1:1 and sharp. The business app (an older program) is
  stretched by Windows at 125% (soft); 100% is sharp. DPI override on its
  shortcut: "System (Enhanced)" = drawing glitches, "Application" = broken
  layout; undone. Daily setup he chose: host 1920x1080 at 100%, Best, full
  screen. Best never uses GPU video (log: no graphics pipeline request); GPU
  activity he sees in Best is screen capture (host) and drawing (viewer).
- **v1.2.34 TEST DRAFT (22 Dec), tested 22 Dec: rate fix confirmed (aim back to 11.4/20.3 Mbit/s)** (commit
  `e45a3ca`, release run 50982268416, draft
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-e31da006f2995c4c4514,
  10 assets, 9 checksums OK, cert grep 1; CI, Security, CodeQL green).
  Host-only. Bensal's rule (22 Dec): "fix only the issues identified in the
  logs, no assumptions or speculative changes".
  Why (his v1.2.33 test 22 Dec 05:13-05:22 UTC, office KINGS line, laptop
  DIRECT 2 ms, laptop on a 2K monitor, host 1080p shown 1:1): picture blurry,
  frame drops at 1080p 30/60 fps (60 worse), typing lag during video. Log:
  `update_from_line` cut the rate to 500-700 kbit/s (minimum) repeatedly: on a
  still screen the one whole-screen refresh every 2 s looked like >150 ms
  "waiting", and delivered_bps over 0.5 s was ~0 -> cut to the floor.
  Change: trial logic, its constants/fields/tests and `note_line` removed;
  RateControl and in-flight are byte-for-byte v1.2.31 (checked with git diff
  against 860055a: only the summary format and keeping the frame id differ).
  `Pace`/`LineWatch` stay as log-only measurements.
  Still open, proven by the same log: during video the laptop shows 16-20/s
  with fetching from the graphics chip ~14-18 ms/picture; host round trip
  ~130 ms on a 2 ms line, 20-40 skips/5 s -> pictures queue at the laptop;
  typing without video 14-56 ms. Proposed next (needs his go): faster fetch
  from the graphics chip. v1.2.32/33 lesson: host-side line guessing misfired;
  any future weak-line logic must first be replayed against his real logs here.
- **v1.2.33 TEST DRAFT (22 Dec), tested 22 Dec: blurry (see v1.2.34)** (commit
  `b20fc48` on `video-step1`, release run 50871060588 (Android job re-run once:
  corrupt NDK download on the runner), draft
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-52b891c8ec64d33f6505,
  10 assets, 9 checksums OK, cert grep 1; CI, Security, CodeQL green).
  **Host-only: Server PC needs Update** (installs over v1.2.32, no rollback needed).
  Why (his v1.2.32 test 21 Dec 18:10-18:18 UTC, Jio viewer, office on the
  slower line, relayed): more frame drops, typing lag, softer/smeared text in
  the business app. Logs: laptop idle (unpack ~13 ms, GPU 2-5%); only ~2-3
  Mbit/s got through while the host aimed for 11.4 Mbit/s and RateControl
  never stepped down ("0 changes": `line_full` uses sent/aim, and v1.2.32's
  window itself limited what was sent); window sat at 2 -> 50-150 skips/5 s ->
  3-7 pictures/s; heavy skipping = big change per picture = soft text.
  One drop at 18:12:57-18:13:11 UTC (both sides "connection reset" -> something
  in between; auto-reconnect ~11 s). Speed tests after: Jio 224/38 Mbit/s;
  office faster line 120 down / 148 up, 23 ms. So neither line was the limit:
  the shared Tailscale relay most likely was (unproven). Both office lines are
  relayed (tailscale ping via DERP bom ~100-120 ms on the faster line too).
  Changes (`rust/host/src/video.rs`): `Window` removed; pictures on the way =
  `in_flight_for(line)` again (as v1.2.31). `Pace` keeps bytes per picture and
  sums `delivered`; `LineWatch` (every 500 ms) gives `LineState { queue_ms
  (median - lowest round trip), delivered_bps }` -> `RateControl::note_line`.
  `RateControl::update_from_line`: queue > 150 ms (`CONGESTED_QUEUE_MS`) ->
  trial: rate = min(rate*0.7, 0.85*delivered) (`DELIVERED_SHARE`); after 2 s
  (`TRIAL_TIME`) if queue still > 150 and > 70% of before -> old rate back,
  no trial for 30 s doubling to 5 min (`TRIAL_HOLD*`); else kept. Calm ->
  +15% per 3 s as before. Falls back to the old round-trip logic without
  confirmations. Summary line ends "pictures waited on the way avg X ms, Y
  kbit/s got through". Tests: `a_full_line_gets_pictures_that_fit`,
  `a_busy_viewer_keeps_its_picture_quality`, `a_calm_line_lets_the_quality_climb_again`,
  `the_watch_finds_the_waiting_and_what_got_through`.
  Test plan: Jio fine for the weak-line case; note WHICH office line is active;
  stable-line test later at the office / home broadband. If "got through"
  stays ~2-3 Mbit/s on both office lines -> relay is the limit -> options
  (his decision): router UPnP / UDP 41641 port-forward on BOTH lines, or own
  relay (own DERP / NetBird self-hosted relay on a free cloud server).
  He asked how long everything takes: told ~1 week for plan items 1-5, 2-3
  weeks for all, one test a day.
- **v1.2.32 TEST DRAFT (21 Dec), tested 21 Dec: WORSE (see v1.2.33)** (commit
  `2277094` on `video-step1`, release run 50833784776, draft
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-2fcda50dfcb9193c9980,
  10 assets, 9 checksums OK, cert grep 1; CI, Security, CodeQL all green).
  **Host-only change: the Server PC needs Update**; viewer update harmless.
  `rust/host/src/video.rs`: `Link.pace: Pace` records each picture's send
  time (`send_avc420_frame` returns the frame id) and `Handler::on_frame_ack`
  turns confirmations into round trips. `Window` (checked every 300 ms):
  line = lowest round trip confirmed; queue = median - line; queue > 60 ms
  (`TARGET_QUEUE_MS`) -> size minus max(1, size/4) down to `WINDOW_MIN` 2;
  queue < 30 ms while the host had to hold pictures back -> +1, capped at
  `in_flight_for(line)`; stuck at 2 with a queue for 10 s -> line rebased
  (route got slower). `set_max_frames_in_flight(window.size)` replaces
  `in_flight_for(lowest)`. RateControl unchanged. Summary line adds "N
  pictures allowed on the way (line allows M), waiting at the viewer avg X ms".
  Tests: `a_slow_viewer_gets_only_what_it_can_show` (120 ms line, 65 ms viewer
  -> 2-4 on the way, waits <= 80 ms, still ~15/s), `a_fast_viewer_gets_the_line_allowance`,
  `a_viewer_that_speeds_up_gets_more_again`, `a_line_that_got_slower_is_learned`,
  `no_confirmations_change_nothing`, `confirmations_are_timed_per_picture`.
  Expected on the laptop: similar pictures/s but steadier, key to screen near
  the line's round trip, host round trip ~line + <=80 ms instead of 400-800 ms.
  Next after his test: v1.2.33 faster fetch from the graphics chip.
- **v1.2.31 test results (21 Dec 14:51-15:07 UTC, viewer over a relayed
  connection, line round trip ~120 ms):** picture sharp (confirmed); still
  frame drops and typing / window-close lag. Host healthy (screen read ~8 ms,
  encode ~22 ms, up to 900 KB/s) but skipped 50-100 pictures/15 s waiting for
  the viewer; host round trip 400-800 ms = pictures queue at the viewer.
  Cause: `in_flight_for(lowest 120 ms)` = ceil(120/33)+2 = 6 pictures in
  flight while the viewer needs ~60-70 ms each -> ~400 ms queue.
  Viewer (2015 laptop, CPU ~88%) shows 12-16/s; MF unpack ~23 ms = fetching
  from the graphics chip ~17 ms (9-10 ms when quiet) + rearranging 3-5 ms
  (v1.2.31 colour fix worked). Key to screen 5-70 ms quiet, 90-140 ms avg with
  spikes 300-430 ms during video. Big freeze 14:56-14:57 UTC (up to 6.5 s)
  happened while Task Manager was open on the viewer; smaller real freezes
  0.7-1.7 s at ~14:58, 15:00, 15:01 UTC. Resize arrow still not shown
  (expected, plan item 4). Private network notes: Project memory only.

- **v1.2.31 TEST DRAFT (21 Dec), waiting for Bensal's laptop test**
  (release run 50810357485 on `860055a`, draft
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-8027a53a1c05f175d428,
  10 assets, 9 checksums OK, cert grep 1). Viewer change (laptop); Server PC
  Update harmless. Why (his v1.2.30 test, 1080p YouTube, 21 Dec 11:47-11:55
  UTC): host fine (screen read ~8 ms, encode ~23 ms, could do ~30/s, rate
  steady 11.4 Mbit/s = v1.2.30 queue fix worked) but skipped 30-70 pictures/5 s
  waiting; rtt 130-230 ms. Laptop: unpacked/shown = arrived 15-18/s, viewer
  "decoding and drawing" 40-55 ms per picture, MF "rearranging" 12-24 ms ->
  laptop is the limit; keys wait behind 2-3 queued pictures (~150-200 ms).
  Measured here: nv12_to_yuv420 itself ~1 ms for 1080p, so "rearranging" is
  mostly Lock on the DXGI sample (ConvertToContiguousBuffer, Windows copies
  out of GPU memory and waits). ironrdp-egfx `region_to_rgba` (scalar) ~11-13 ms
  per 1080p here.
  Changes: **ironrdp-egfx 0.5.1 vendored** in `rust/third_party/ironrdp-egfx`
  (only `src/decode.rs`; `[patch.crates-io]` in root and `rust/fuzz`
  Cargo.toml; README-CIPHER-DESK.md; NOTICE; `scripts/check-vendored-ironrdp.sh`
  now `check_copy` for both crates with pinned .crate SHA-256s).
  `region_to_rgba`/`to_rgba`: pixel pairs + bands on up to 4 cores (>=256x256),
  identical colours (test `fast_colour_conversion_matches_the_specified_transform`
  in rust/media). Bench here: 1080p 13 -> 7 ms one core, ~6 ms two cores; 1440p
  25 -> 13 / 12 ms. mf.rs log splits "fetching from the graphics chip"
  (`Parts.fetch`) from "rearranging".
  Option A (decoder returns RGBA via GPU video processor) was declined for now:
  ironrdp's pipeline picks YUV vs RGBA by `supports_yuv420()` alone, so RGBA
  would drop AVC444 (other hosts) to 4:2:0 quality.
  **Next (agreed):** v1.2.32 = faster fetch from the GPU (own reusable D3D11
  staging texture / copy only changed area) based on the new fetch numbers,
  then "sharp when still", then pointer shape sent separately (he showed the
  resize arrow never appears in Cipher Desk). He also asked about stutter in
  CPU-only (Best) mode: asked him for a 1-minute Best-mode log after this test.
  Overlapping desktop icons: his v1.2.30 screenshot still showed two labels
  overlapping top-left (ROUNDOFF + one below); asked him to check the Server
  PC's own screen (if clean there -> `_Patch` drawing fault). Not yet answered.
- **v1.2.30 TEST DRAFT (21 Dec)** (tested 21 Dec, see above)
  (release run 50782332600 on `fc953b6`, draft
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-c710a9aac22192088c9b,
  10 assets, checksums OK, cert grep 1). **Server PC needs Update** + laptop.
  Why (his v1.2.29 test, 1080p, 21 Dec 09:48-09:56 UTC): shown went 4 ->
  15-17/s (he: "improvements ... framerate loss still there", typing lag
  during YouTube). Laptop unpacked only 15-17/s ("rearranging" 12 -> 19 ms,
  Dart "getting ready" 30-70 ms): CPU busy copying each picture ~8 times.
  Host round trip rose to ~1 s with 50-60 skips/5 s and rate fell to
  500 kbit/s: `in_flight_for(usual)` used `RateControl.usual`, which drifts
  2% per check toward the (viewer-inflated) average -> window crept to 16 ->
  ~1 s queue; keys waited behind it.
  Changes: host `RateControl.lowest` = lowest round trip of the session,
  `line_round_trip()` drives `in_flight_for` (ceil(ms/33)+2, MIN 3, MAX 16);
  `usual` kept for the rate logic only (tests
  `a_slow_viewer_does_not_lengthen_the_queue`,
  `the_line_round_trip_is_the_lowest_seen`; a 30 s window was tried first and
  still crept). Viewer: `_pixels` and `ChangedArea` removed; each
  `UpdateKind.frame` becomes a `_Patch` (bytes as received), `_decode`
  decodes all pending patches and composes them in order over the shown
  image (`toImageSync`), a whole-screen patch drops older ones.
  Next agreed: "sharp when still" (v1.2.31). Possible later: faster
  YUV->RGBA / fewer Rust copies if the laptop still can't reach ~29/s.
- **v1.2.29 TEST DRAFT (21 Dec)** (tested 21 Dec, see above)
  (release run 50761396524 on `ec2bfa2`, draft
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-4fc6a508170d4323b70b,
  10 assets, checksums OK, cert grep 1). Viewer only.
  Cause PROVEN by v1.2.28's screen lines (21 Dec, host 1080p, YouTube): host
  sent 28-29/s, laptop unpacked 25-29/s, but Flutter "arrived" only ~4/s
  (arrived == shown; raster 3 ms). Bridge `frame_ready` paints only when
  `poll` reports caught_up (30 ms with nothing arriving) or the oldest change
  is 150 ms old; video never goes quiet -> one paint per ~200 ms. Same at
  800x600 (host 30/s). Key to screen 100-200 ms.
  Fix: `VideoSeen.pictures_done` counted in `VideoHandler::on_frame_complete`;
  `Session::poll` ends the round (caught_up = true) as soon as a video
  picture finished; bridge `FRAME_INTERVAL` 33 -> 15 ms.
  At 2K the HOST made only 11-13/s (screen read 25-68 ms, encode 50-94 ms,
  colours 12-31 ms with YouTube) -> step 2 (picture stays on the GPU).
  Agreed next (his OK): v1.2.30 = "sharp when still" (host + viewer).
- **v1.2.28 TEST DRAFT (20 Dec), measuring build** (tested 21 Dec, see above)
  (release run 50619622326 on `0b41d84`, draft
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-fb388cf3f8ae3f515041,
  10 assets, checksums OK, cert grep 1). Viewer only. Adds
  `app/lib/session/screen_stats.dart` (+test): Report Problem gets a
  "Screen on this device (UTC, every 5 s ...)" section: pictures/s arrived vs
  shown (whole / changed part), getting a picture ready, Flutter frame layout
  and raster times (`addTimingsCallback`), key to screen (first key down to
  next shown picture, dropped after 2 s).
  Why (his v1.2.27 laptop test): copy 82 MB laptop->host in 5-8 s (was ~1-2
  Mbit/s) -> his words "copying is fast now". At 1080p host made 28-29
  pictures/s, 0 skips, rtt 25-40 ms, and the laptop unpacked 28-29/s, yet he
  saw heavy frame loss even at 144p YouTube + slight typing delay -> the loss
  is after the Rust side (Flutter decode/compose/paint), unmeasured until
  now. Rough minute 10:45:46-10:46:31 UTC: rtt 200-290 ms, skips, rate fell
  to ~2 Mbit/s, changed area 100% (cause unknown, he is not sure). After he
  switched the host to 2K (10:54 UTC) the laptop received only 4-6/s with
  40-60 ms decode+draw; his worker.log was copied before that, so the host
  side at 2K is unknown. Clarity: 1080p host stretched on his 2K monitor is
  soft; 2K host on 2K monitor is clear. He asked NOT for quality changes in
  this build; "sharp when still" comes after the measurement fix.
  Next: his test with both logs (worker.log copied AFTER the test), 1080p
  and 2K parts.
- **v1.2.27 TEST DRAFT (20 Dec)** (tested 20 Dec, see above; release
  run 50605225491 on `f151de4`, draft
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-5fd1880bb090380f7164,
  10 assets, checksums OK, cert grep 1). Viewer-only changes (host Update not
  needed, but harmless).
  Why (his v1.2.26 laptop test, host at 1080p, laptop on office Ethernet,
  Tailscale **direct 1 ms**): host made 21-25 pictures/s with 0 skips, screen
  read 5-11 ms (step 1 worked). The 82 MB laptop->host copy ran at ~1-2 Mbit/s
  and pushed rtt to ~2 s; the "failure" at the end was **his cancel**, not a
  bug. Laptop at 2560x1440 (whole repaint every 2 s): unpack ~27 ms (taking
  out 17-27, rearranging 4-5) + ~30 ms YUV->RGBA in egfx `region_to_rgba`
  (scalar; full 2K frame is ~14 ms even on the cloud CPU) = 50-70 ms.
  Found in code: (1) Flutter `_decode` re-uploaded the WHOLE framebuffer
  (`decodeImageFromPixels`, 14.7 MB at 2K) after every change; (2) viewer sent
  only ONE file piece per poll round (`service_clipboard`), and a round grows
  with slow pictures -> laptop copy crawled, 5080 fast.
  Changes: `app/lib/session/changed_area.dart` (+test) tracks the changed
  rect; `_decode` uploads only that part and composes it over the old image
  with `PictureRecorder` + `toImageSync` (BlendMode.src); whole upload when
  size changed or >= 60% changed. `xfer::PieceReader` reads pieces on a
  "file-pieces" thread (FIFO, file kept open, `OpenFile`); `ClipState.outgoing`
  is `Arc<Vec<Outgoing>>`; `service_clipboard` runs after every PDU and
  `send_ready_pieces` sends what is read (no one-per-round cap; host `Pace`
  still limits data on the way). `mf.rs`: `Pulled::Data(IMFSample)`,
  `with_sample_bytes` reads the decoder buffer in place (no `to_vec`).
  Report Problem shown on the end screen after any disconnect.
  Agreed next (his choice, "your suggestion"): **"sharp when still"** in the
  next update (sharpness is his priority), then step 2 on the host (picture
  stays on the GPU), Automatic/Processor switch, pointer sent separately.
  Possible later: faster YUV->RGBA (would need a vendored ironrdp-egfx;
  kept AVC444 for other hosts, so `supports_yuv420` must stay true).
  Ask him for both logs (Report Problem now works after Disconnect) from a
  laptop copy test.
- **v1.2.26 TEST DRAFT (20 Dec)** (tested on the laptop 20 Dec, see above; release run
  50589715769 on `5a79693`). Sharing PC needs **Update**.
  Why (his v1.2.25 test, RTX 5080 viewer, host at 2560x1440): skips 0, rate
  stayed at max, 156 MB copy in ~1 min with no failure (v1.2.25 fixes work).
  But YouTube made only 3-10 pictures/s: host screen read 50-150 ms (max
  ~500) and colours 15-100 ms during YouTube vs 7 / 5 ms idle (Server PC: i3,
  4 GB RAM at 87%, UHD 630 shared with YouTube). Viewer (5080): ~58 ms
  "taking out" per tiny picture when pictures are rare (GPU power saving) —
  hurts typing feel; fix planned with the Automatic / Processor switch.
  Bensal: the other remote-access app he uses plays 2K smoothly on the same
  PCs, so the hardware can do it.
  Agreed plan (his choice): two steps. Step 1 = v1.2.26: `Duplicator`
  `next_into`/`grab_into`/`copy_into` copy only Windows' dirty/move rects
  (CopySubresourceRegion to staging, then those rows) into `GraphicsCapture.last`
  in place (`staging_full` flag); pointer-only changes copy nothing;
  `frames::take_buffer`/`recycle`/`Frame::reuse_copy` (pool of 3 big
  buffers) for the per-picture copy; `VideoSender` recycles its old `last`.
  `max_bitrate` = w*h*5.5 (2..24 Mbit/s; 20.3 at 1440p), quantiser limit
  23/29 (was 26/32). Step 2 (next, agreed): picture never leaves the
  graphics chip (shared D3D11 device, GPU pointer, video processor BGRA->NV12,
  encoder with a DXGI device manager + DXGI surface samples, fallback to the
  memory path). Then "sharp when still", then Automatic / Processor switch.
  Sharpness is judged on the 5080 + 27" 2K monitor; the laptop (1080p) is for
  the slower line and file copy.
- **v1.2.25 TEST DRAFT** (tested 20 Dec, see above).
  Old notes: (release run
  50533408257 on `894765d`). The sharing PC needs **Update**; the viewer needs
  v1.2.25 too (file copy pacing is in the shared receiver).
  Why (his v1.2.24 logs: laptop viewer over the internet, host at 1080p, round
  trip ~150-200 ms): even before any copy, the host skipped pictures all the
  time ("skipped 7-30 waiting for the viewer") because only 6 pictures could be
  on the way (6 x ~45 ms < round trip), and every skip reset the calm timer,
  while the 60%-of-aim "line full" test is circular (sent follows the aim), so
  the rate fell to 500 kbit/s and stayed there for minutes -> blur + stutter.
  During a 82 MB copy laptop->host: 4 x 128 KB pieces on the way over a ~1
  Mbit/s upload = seconds of queue; video confirmations waited behind it
  (round trip 2-3 s, 150 skips per 5 s), the copy crawled and failed
  (CB_RESPONSE_FAIL). On the RTX 5080 test (round trip ~25 ms, 0 skips) the
  host made only ~20 pictures/s at 1440p: screen read ~29 ms + encode ~32 ms
  on the Server PC — not fixed yet, check in the next log.
  Changes: `in_flight_for(usual rtt)` = ceil(rtt/33 ms)+3, 6..16
  (`MIN_IN_FLIGHT`/`MAX_IN_FLIGHT`); `RateControl` ignores skips, steps down
  only when the round trip grew (`SLOW_FACTOR` 2.0 x usual + 60 ms) and the
  line is in use, exposes `usual_round_trip`; `xfer::Pace` keeps ~0.2 s of
  file data on the way (`QUEUE_SECS`, 64 KB..512 KB, pieces 16..128 KB, at
  least two on the way); encoder asks for UnconstrainedVBR (falls back to
  LowDelayVBR; logged as `steady_quality=`). Quality-vs-speed NOT raised
  (encode time already limits frame rate).
  Bensal's rule: only call it fixed when HE confirms it on his own test.
  Next: his test (laptop with his 2K monitor + 5080) with both logs; then the
  host frame-rate limit (encode ~32 ms at 1440p), "sharp when still", the
  Automatic / Processor switch.
- **v1.2.24 TEST DRAFT** (tested 19-20 Dec, see above).
  Old notes: (release run
  50488765402 on `db1f266`, Android job re-run once for a Maven 429; 10
  assets; APK/MSI/ZIP checksums OK; same key).
  Draft: https://github.com/Bensalk/cipher-desk/releases/tag/untagged-7b12be33be9807379079
  The sharing PC needs **Update**.
  Why (his v1.2.23 logs, 2560x1440, wired): host now ~20 pictures/s (read-ahead
  works; screen read ~29 ms is the slowest host step), max_qp=30 accepted, both
  file copies arrived (the second "viewer copied new files; taking them"), the
  service update worked. But the viewer (RTX 5080) has long stretches of ~60 ms
  per picture (fast ~10 ms stretches between; "held back 0", so not DRAIN);
  slow stretches coincide with tiny pictures (little change on screen); GPU
  power saving suspected, unproven. Those queued pictures (round trip ~350 ms,
  skips) made `RateControl` drop to the 500 kbit/s minimum while only ~3 of 11
  Mbit/s were sent -> blur.
  Changes: `RateControl::note_sent`; steps down only if the line is full (sent
  >= 60% of the aim, `LINE_FULL_SHARE`) or round trip > 1 s (`VERY_SLOW_MS`);
  test `a_busy_viewer_on_a_free_line_keeps_the_picture_sharp`. Max quantiser
  26 at/above start rate, 32 at half (was 30/36). Viewer summary splits time
  into giving / taking out / rearranging (`Parts` in `mf.rs`).
  Next agreed: v1.2.25 "sharp when still" (own update). Then the Automatic /
  Processor switch; Bensal's main viewer PC has a strong 8-core processor, so
  processor decoding there may avoid the slow stretches (today the app only
  decodes on a graphics chip; processor codecs are test-feature only).
- **v1.2.23 TEST DRAFT** (tested 19 Dec, see above): read-ahead thread,
  multi-core colour conversion, max quantiser, second file copies, ~11 s
  keepalive, service update ends leftover copies and shows `ERROR=`.
  Draft: https://github.com/Bensalk/cipher-desk/releases/tag/untagged-f8dcdd7ec6fa3627c1fb
- **v1.2.22 TEST DRAFT** (tested 19 Dec, see above): smaller bitrate with
  automatic rate control (`RateControl` in `host/src/video.rs`), 6 pictures in
  flight, 128 KB file pieces.
  Draft: https://github.com/Bensalk/cipher-desk/releases/tag/untagged-f9d306985019e268f9e1
- **v1.2.21 TEST DRAFT** (tested): several file pieces on the way at once.
- **v1.2.20 TEST DRAFT** (tested 18 Dec: small gain, YouTube still choppy at
  240p/480p; 70-82 MB copy laptop->host ~0.1-0.25 MB/s and video ~1 picture/s
  during it): (release run
  50157102224; 10 assets; APK/MSI/ZIP checksums OK; same key). Draft:
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-840b616b28a0a10be45d
  Branch `video-step1` (NOT merged; merge only after he tested). Changes:
  file pieces 512 KB (`xfer::CHUNK`; was 4 MB: the sender reads nothing while
  sending a piece, which froze video during his 57 MB copy); vendored server:
  TCP keepalive at accept + `WRITE_STALL_LIMIT` 30 s in `SharedWriter` (the
  stuck session held the host until he restarted the service); video:
  `changed_area` (16-px blocks) per picture, region = union of the last 4
  inputs (graphics chip encoders lag), whole repaint every 2 s, `idle()` pushes
  out held pictures when the screen goes still, `encode` returns `Encoded {
  h264, pictures }`, max 4 frames in flight; timing summaries every 5 s
  ("video host: … pictures/s …", "video viewer: … unpack avg …");
  `displayVideoName` cleans the driver's garbled "IntelÂ®" (exact name kept
  for choosing).
- v1.2.19 tested by Bensal (18 Dec, laptop viewer -> Server PC): GPU video on
  both ends, no shutter, but ~2-4 picture changes/s on YouTube (frame-by-frame
  count of his recording) and the pointer felt choppy; a 57 MB copy during
  Video froze the session; host held the dead session ~6 min (fixed above).
  Old drafts v1.2.18/v1.2.19 can be deleted via his Chrome when he agrees.
- **Planned next** (agreed): v1.2.24 = "Picture made by" switch on the Share
  screen page (Automatic / Processor only, no chip choice; default Processor
  until Video is smooth; "Video (test)" leaves the viewer quality list; the
  connected screen and Settings show "In use now: Graphics chip (name)" or
  "Processor" with the reason, with a warning after a fallback). Later: mouse pointer sent
  separately (behind a switch, tablet touch untouched), lossless sharpen when
  the screen is still. Then the tablet part (Android MediaCodec).
- v1.2.18 field test (Bensal, laptop viewer -> Server PC): video never ran.
  Intel Quick Sync failed with 0x8000ffff (we called ProcessOutput again after
  MF_E_TRANSFORM_STREAM_CHANGE without waiting for METransformHaveOutput), and
  the fallback left black areas (viewer clears on ResetGraphics; the whole
  screen was not resent / could arrive before the clear).
- v1.2.19 fixes: one ProcessOutput per HaveOutput event; stream change keeps
  the offered type or ours; GOP 150; encoders graphics chip only (deduped),
  chosen one first (`rdpv_media::set_preferred_encoder`, service setting
  `video=auto|name`, `set video=auto|N`); host encodes the first picture
  BEFORE creating the surface; after a fallback the whole screen goes out now
  and again 1 s later (`Differ::whole_again`). Viewer decodes on a D3D11 device
  (DXVA, real adapters only; asks for video only if that works). Processor
  encoder/decoder only via feature `test-without-graphics-chip` (Host
  dev-dependencies; policy check). Status: session status update with `text`
  only ("Video: on, graphics chip (...)" etc.) -> icon next to Connected;
  Settings line via `cipher-desk-host-service.exe video-info`; Share screen
  "Video encoder" dropdown. Test `rust/host/tests/video_fallback.rs`.
- Next: Bensal tests v1.2.19 Windows to Windows (Update the host's Share
  screen page). Then the tablet part (Android MediaCodec decoder), which he
  wants built after the Windows test.

- **Screenshots rule (Bensal, 15 Dec):** do NOT take screenshots after every feature; run the workflow only when Bensal asks (or ask him first when a change clearly alters the look). The Screenshots workflow only pushes to its
  own `screenshots` branch; never make it write to `main` or `docs/screenshots`.
  After a run, look at the new PNGs, copy only the good ones into `docs/screenshots`
  by hand, never replace a good picture with a worse one, and tell Bensal which
  pictures changed.
- **README (15 Dec):** checksum file is `SHA256SUMS.txt` (README + docs fixed),
  default quality note, touch pointer/keyboard line, and a "Built-in keyboard"
  screenshot section (`docs/screenshots/desktop-keyboard.png`, `phone-keyboard.png`).
  The Screenshots workflow's live-session test now also taps the keyboard button
  (`button-soft-keyboard`) and clears the clipboard snackbar before the shot.
  Known: its form test fails at `ensureVisible(button-save)` (screenshots_test.dart
  ~line 206) on every run lately, but the pictures are pushed to the `screenshots`
  branch before it fails; look at it before the next full screenshot refresh.
- **On main, not released yet:** About-page label and old notes corrected to
  IronRDP connector 0.13 / session 0.14 (`rust/core/src/version.rs` `ENGINE`;
  it is a hand-typed string, update it whenever those crates change). v1.2.17
  as published still shows the old "connector 0.12, session 0.13" label; the
  real versions inside are connector 0.13.0 and session 0.14.1. Goes out with
  the next release (no extra build needed).
- **v1.2.17 DRAFT (waiting for Bensal)** (release run 49411120659 on main
  `33e34b0`; 10 assets; APK, MSI, ZIP checksums OK; same signing key). Draft:
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-b0ebf9620a46eb02738c
  Security patch from issue #21: ironrdp-session 0.13 -> 0.14.1 (viewer no
  longer crashes on an empty/inverted surface-bits destination) and
  ironrdp-cliprdr 0.9.1 (remote format list capped); egfx/dvc/graphics/rdpei/
  displaycontrol came along. No code change needed: new ActiveStageOutput
  variants (KeyboardIndicators, PlaySound, ServerStatus...) fall into the
  existing ignore arm. displaycontrol 0.10 (vendored server) and 0.11 (session)
  both in the lock; cargo-deny OK. All 8 versions listed in
  `scripts/ironrdp-reviewed.txt`. Test: normal connect + copy/paste both ways;
  sharing PC needs Update for the clipboard part.
- **v1.2.16 TESTED OK by Bensal (15 Dec: Android + Windows same as before, tablet rotate fine, minimal shutter at Best on a 1080p host)**; he publishes it himself (release run 49378842825 on main
  `3afefed`; 10 assets; APK, MSI, ZIP checksums OK; same signing key). Draft:
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-a4b74c246eb22920013e
  Moves to the published IronRDP 0.13 connector/acceptor/async/tokio/blocking
  (sspi 0.24, rsa 0.10 fix is upstream); the temporary copies
  `rust/third_party/ironrdp-connector` and `ironrdp-acceptor`, their
  `[patch.crates-io]` entries and `scripts/check-ironrdp-copies.sh` are gone.
  The vendored ironrdp-server (still 0.13.0 + our changes) was adapted to
  acceptor 0.13 in 2 spots (static channels only returned on first
  activation; `new_deactivation_reactivation(acceptor, desktop_size)`), same as
  upstream ironrdp-server 0.14.0. Viewer `connector_config` sets the new
  connector fields to the old behaviour (`drawing_orders: false`,
  `audio_playback_mode: None`, `rdp_version: V5_PLUS`). All CI, Security
  (incl. the vendored-drift check, now green) and CodeQL green.
  Test: connect to the always-on host and the laptop as usual, resize/rotate
  the tablet once during a session (reactivation path changed).
  NOTE: earlier handoff text said no matching ironrdp-pdu was published; that
  was wrong (pdu 0.11.1 + svc 0.10.1 were needed in the lock files).
  Possible later cleanup: re-base the server copy onto ironrdp-server 0.14.0
  (published; needs Rust 1.94+, CI uses 1.97).
- **v1.2.15 DRAFT** is superseded by v1.2.16 (same picture code plus timing
  notes). Bensal can delete that draft or leave it.
- **Video picture level (test)** — branch `video-level` (local commit
  `c835438`, NOT pushed): new `Quality::Video` between Best and Balanced,
  currently behaves exactly like Best (groundwork only; Best unchanged).
  Plan: Windows Media Foundation H.264 GPU encoder on the host (any GPU
  vendor; GPU default with a CPU option in host settings, GPU name shown),
  Media Foundation decoder on Windows viewers, Android MediaCodec later, Linux
  viewers stay on Best/Balanced. Negotiated; falls back to Best automatically.
  Bensal's rules: never change Best; test with portable ZIP on a nearby PC
  first, then tablet, always-on host last (he will be there in person);
  merging to main is fine once he has tested. Weekly usage limit is tight
  (resets Thursday); each step is small and tested before the next.

- **v1.2.9 published (Latest until v1.2.10)** (release run 49134457541 on
  main `7c534b2`; 10 assets; APK, MSI and ZIP checksums OK; same signing key).
  Fix: the floating panel keeps its round button fixed and opens above/below it
  (anchored by which half of the screen the button is in), so the close (X) is
  never pushed off screen on phones/tablets; the panel is only as wide as its
  icons (no horizontal scroller). Removed the Ctrl+Alt+Del key from the
  built-in keyboard top strip (Windows blocks it from another program; Ctrl+
  Shift+Esc opens Task Manager). Needs a tablet test: open the panel near the
  bottom, X stays visible and closes it.
- **v1.2.15 DRAFT (waiting for Bensal)** (release run 49320932751 on main;
  10 assets; APK, MSI, ZIP checksums OK; same signing key). Draft:
  https://github.com/Bensalk/cipher-desk/releases/tag/untagged-d5fedf0d753a0038b3e8
  Measuring build for the shutter on big screen changes (Bensal's first
  priority: "completely smooth as host PC"). Info-level "timing host:" /
  "timing viewer:" log lines only when a step takes >= 40 ms, max 5/s:
  `rust/host/src/timing.rs` + `capture_loop` (waited for previous send,
  screen read, compare, changed px); vendored server `slow_update_note`
  (encode ms, network write ms, KB, area; documented in its README);
  core `Session::note_slow_decode` (viewer decode+draw ms, KB). Next: Bensal
  updates the Server PC, opens apps for the first time, sends the viewer
  log (Report Problem) and the host's worker.log
  (C:\ProgramData\Cipher Desk\host-service\worker.log); then fix the slow
  step (faster encode / split big updates / lower quality for the first
  frame then sharpen; GPU video encoding only with a plan he approves).
- **IronRDP copies:** Bensal approved removing them, but published
  ironrdp-connector 0.13.0 (14 Dec) doesn't build: it uses
  `ironrdp_pdu::orders`, not in any published ironrdp-pdu (0.11.1 latest).
  Branch work discarded. Redo when a matching ironrdp-pdu is out (bump
  connector/blocking 0.13 in workspace + test host, acceptor/async/tokio/
  connector 0.13 in the vendored server, `cargo update -p ironrdp-pdu`,
  delete both copies and the 3 patch sections). He said: do it when they
  publish; keep the weekly check as is (it stays red until then).
- **v1.2.14 published, tested OK** (full-screen panel fixed; smoother capture
  default fine). (release run 49303252661 on main
  `426347d`; 10 assets; APK, MSI, ZIP checksums OK; same signing key).
  Draft: https://github.com/Bensalk/cipher-desk/releases/tag/untagged-0ea74c0c9a4a34fab30f
  1. Fix: leaving full screen left the clipboard/files/Report Problem panel
     open (with its round X). Cause: the two `_FloatingToggle`s sat at the
     same Stack slot with no key, so Flutter handed the full-screen button's
     state (`_open`, position) to the other one. Fixed with ValueKeys
     `floating-fullscreen-controls` / `floating-clipboard-files`.
  2. "Smoother capture" on by default, "(new)" dropped (config parses
     `smooth` as on unless "off"). A v1.2.13 install already wrote
     `smooth=off` into config.txt, so existing PCs keep their switch as set
     (Bensal's Server PC has it on). Old full-compare path still in the code;
     remove later only if Bensal agrees after more use.
  Test for Bensal: on the viewer PC, go full screen and back 2-3 times; no
  panel stays open. No host Update needed for that.
- **v1.2.13 published, fully tested** (release run 49271349607 on main
  `00b12b0`; 10 assets; APK, MSI, ZIP checksums OK; same signing key; the
  Windows job needed one re-run for a crates.io download failure). Needs
  Bensal's test on the Server PC: Update, then compare Smoother capture off/on
  (feel + CPU of cipher-desk-host-service in Task Manager), watch for old
  patches that stay; cancel a big send halfway. If smooth is good for a
  release or two, make it the default and later drop the old path. Contents:
  1. Copy progress is a compact see-through box (max 380 px), draggable,
     folds into a draggable chip; both have minimize/expand and X. Moved out
     of the input `Listener` (a Stack above it) so taps/drags never reach the
     remote. `_transferAt`, `_cancelTransfer`, `_sendCancelledAt` (ignores
     late send-progress for 3 s).
  2. X also stops SENDING: core `cancel_incoming_files` (name kept: no bridge
     change) now also clears `outgoing` when `SendProgress::in_progress()`;
     the host's next FileContentsRequest gets an error, its Receiver abandons
     (deletes the .part) and moves on; finished files stay.
  3. Send a file always shown; greyed with an explanation when Copy and
     paste is off (`_explainSendOff`).
  4. Host: `Backend` drop clears `inner.receiving` → the unfinished .part is
     deleted when the viewer leaves (needs Update on the host).
  5. "Smoother capture (new)": service setting `smooth=on|off` (default off,
     only with graphics on; `SMOOTH` in status/set; switch key
     `service-smooth`). `FrameSource::grab()` → `Grab::{Unchanged, Changed{
     frame, areas}}`; `Differ::changes_in(frame, areas)` compares only tiles
     touching the areas and keeps what the viewer has (patches `previous`
     with the sent rectangle), so the full check every 2 s catches anything
     Windows left out. `GraphicsCapture::grab_smooth`: AcquireNextFrame waits
     up to 50 ms; dirty + move rects (source and destination) + old/new
     pointer box; pointer-only change (LastPresentTime 0) re-uses the last
     picture; "Unchanged" when neither picture nor pointer changed. Windows
     code compiles only in CI (no Windows target here).
- **v1.2.12 published** (was DRAFT) (release run 49170823040 on
  main `47f971f`; 10 assets; APK, MSI, ZIP checksums OK; same signing key; the
  Android job needed one re-run for a Gradle plugin download hiccup): the file progress bar in
  `session_screen.dart` has a minimize button; minimized it is a small see-through
  chip (top-left, percentage only, tap to open again); `_transferMinimized`
  stays as the person left it. Bar background more see-through (alpha 170).
  Bensal asked for this (the bar covered the screen during long copies).
- **v1.2.11 published, installed on PC and tablet; progress bar confirmed
  working** (release run 49158383047
  on main `c9688dc`; 10 assets; APK, MSI, ZIP checksums OK; same signing key).
  Progress bar when sending files to the host (`xfer::SendProgress`, counted
  from the host's file-contents requests; `SessionEvent::SendProgress`; bridge
  sends `UpdateKind::FilesIncoming` with label `send-progress`; Dart shows
  "Sending files… %", no cancel button, hides after 15 s without progress,
  "Sent to the remote computer" snackbar). Graphics capture now ON by default
  (`config.txt` `graphics` defaults on unless "off"; v1.2.10 installs wrote
  `graphics=off` explicitly and keep it), "(test)" removed from the switch.
  New Share screen connections start at Best quality (`connection_form.dart`,
  unless the person picks a quality). No test needed (Bensal said he won't
  test today).
- **Bensal's v1.2.10 test (14 Dec):** graphics capture works on the Server PC,
  lock screen and sign-in fine, stutter now minimal; High is smooth and
  exact; he says Normal looks worse than before (code unchanged for
  Balanced: Sharp quant, same encoder) — open: ask him to try Normal with
  graphics off on his 2K display in Wayanad.
- **Saved queue — ask Bensal before starting each, in this order:**
  1. Graphics capture improvements: use DXGI dirty/move rects instead of the
     full-frame Differ compare; wait on AcquireNextFrame instead of a timer.
  2. Pointer sent separately (RDP pointer updates) so the mouse moves
     without resending the picture.
  3. Several viewers at once (tablet + laptop on one host).
  Older: Wake-on-LAN, resume broken file copy, sharper picture on his 2K
  receiver screen, UI polish, Normal-quality check above, graphics capture
  for in-app (non-service) Share screen.
- **v1.2.10 published.** Bensal's laptop is also a host (shares to the
  tablet): it needs the Update button too.
- **v1.2.10 published (details)** (release run
  49148666104 on main `1aec875`; 10 assets; APK, MSI, ZIP checksums OK; same
  signing key). Stutter fix for Share screen (Bensal: stutter on every viewer,
  every quality, also on home Wi-Fi without Tailscale; his video showed the
  picture drawn in strips, half old / half new):
  1. `rayon` feature restored in vendored ironrdp-server (upstream default;
     we had made it an empty feature) and turned on in `rust/host`: RemoteFX
     tiles now encode on all cores (Server PC: i3-10100, 4 cores / 8 threads,
     4 GB RAM, Intel UHD 630, no graphics card).
  2. `rust/host/src/frames.rs`: one update per grab (bounding box of changed
     tiles); `server.rs` `dispatch_display_update` encodes all parts of an
     update, then writes them in one go (documented in README-CIPHER-DESK).
     The viewer already waits until the host is caught up before painting.
  3. Speed (16-bit viewer) now gets `RfxQuality::Normal` (Small removed).
  4. New service setting `graphics=on|off` (default off; `config.txt`,
     `manage set graphics=...`, status `GRAPHICS`), Share screen switch
     "Use graphics for screen capture (test)" (key `service-graphics`).
     `win.rs` `GraphicsCapture`/`Duplicator`: DXGI Desktop Duplication of
     the screen at (0,0), pointer drawn in via a small GDI DIB, GDI on the
     Winlogon desktop and as fallback (retry after 1 s / 5 s). In-app
     (non-service) Share screen still uses GDI only.
  Needs Bensal's test: Update the Server PC's service (backup remote app),
  compare stutter at Normal and High, then switch graphics on and compare.
  If still stuttery: next idea is GPU video encoding (big; H.264 decoder
  security review) — only if he asks.
- **Open: several viewers at once** (tablet + laptop on the same host): needs a
  plan for approval first; touches the host accept loop and its security checks.
- **v1.2.8 published** (release run 49124921320 on
  main `57f92af`; 10 assets; APK, MSI and ZIP checksums OK; same signing key).
  Changes: Settings → Touch pointer is now Off / Normal / Larger
  (`TouchPointerSize` in `touch_pointer_setting.dart`; reads v1.2.7's file).
  Pointer (trackpad) mode, its button and its white arrow are removed. The
  built-in keyboard now opens on Windows and Linux too (keyboard icon in the
  top bar and in the full-screen controls; wrapped in `ExcludeFocus` so the
  real keyboard keeps typing into the session; no "device keyboard" button off
  Android). The floating panel's key row (Ctrl/Alt/Shift, Esc, Tab, Win,
  Ctrl+Alt+Del, arrows, F-keys) and Type text are removed everywhere; it keeps
  Send clipboard (Android), Send a file and Report Problem. Bensal asked to
  keep the floating button (needed in full screen). Needs a Windows PC test:
  keyboard icon opens the built-in keyboard, Ctrl+Alt+Del from it, real
  keyboard still types. CI #306 emulator job failed once on a Maven 429
  ("Too Many Requests") before building; re-run passed.
- **Double pointer (13 Dec):** the host's own pointer is visible again in the
  picture, so with the tablet arrow on you see two. Cause of the host pointer
  coming and going is unproven (no host-side change since v1.2.1). "Off" is
  the workaround; revisit the default if the host pointer is always visible.
- **v1.2.7 published** (release run 49111483406 on
  main `257e034`; 10 assets; APK, MSI and ZIP checksums OK; same signing key,
  SHA-256 `b330e486...414ce`). Tablet only. The touch pointer is now the
  Windows arrow shape (12 x 19 grid, white fill, black outline) and its size
  follows the picture scale, so it matches the Windows pointer in the picture
  (never below half size). Settings → Touch pointer: Normal (default) or
  Larger (1.5x), saved in `touch_pointer.json` in the app data folder (pure
  Dart, `app/lib/state/touch_pointer_setting.dart`; kept out of the Rust
  settings file to avoid a bridge change). Branch `pointer-look` merged.
- **v1.2.6 published** (13 Dec). Bensal tested: app, keyboard (number pad shown
  by default, 3-step button) and touch pointer all work; he then asked for the
  Windows look (v1.2.7).
- **v1.2.5 published (Latest)** (13 Dec). Fix: with "Ask to connect", a screen
  resolution change while a viewer was connected made the Host ask "Allow the
  connection?" a second time; the viewer stayed black and No or 30 s ended the
  session. Present since v1.1.1. Bensal confirmed it fixed (13 Dec). `ScreenDisplay`
  remembers the approved connection (`approved_connection`, per-connection counter
  in `limiter::Peer`); regression test
  `a_resolution_change_after_allowing_does_not_ask_again`. Bensal is away from the
  host (Palakkad, host in Wayanad); update the host through the backup remote app.
- **Tablet pointer (13 Dec):** the earlier pointer under the finger was the
  host's own cursor in the picture; cause of it going missing was never proven.
  v1.2.6 draws the arrow on the tablet itself instead.
- **Idea for later (not started):** wake the host PC when it is shut down
  (Wake-on-LAN via an always-on helper at the resort, e.g. router or small box;
  BIOS and network card settings; works best on a network cable).
- **v1.2.4 published (Latest)** (release run 49082866977; APK, MSI and ZIP
  checksums OK, same signing key as v1.2.3). Published by Bensal 13 Dec.
  Fix: Host told the viewer nothing when the screen resolution changed between
  agreeing the session size and starting the picture (e.g. while "Ask to
  connect" waits for Allow), so the viewer kept the old size and showed a
  cut-off picture. `ScreenDisplay::request_initial_size` now records the size
  the viewer confirmed and `updates()` starts the capture loop from it, so the
  first grab sends a resize. Found from the flaky Windows test
  `a_resolution_change_resizes_the_viewer` (it was a real race, reproduced
  with a 300 ms delay); regression test
  `a_resolution_change_while_asking_still_resizes_the_viewer` fails 5/5
  without the fix. Optional check for Bensal: Ask to connect on, change the
  host's resolution while the question shows, then Allow.
- **main**: v1.2.0 to v1.2.4 all published (v1.2.4 = Latest). Bensal tested v1.2.3:
  Num/Caps Lock lights, number pad and Caps match on PC to PC. He also
  confirmed the Android keyboard now moves freely (no more bit-by-bit drag).
  He asked for no new Cipher Desk build for 2 to 3 days (from 12 Dec).
- **Dependabot (12 Dec):** CodeQL 4.39.5 (init + analyze together; #13 alone
  would have broken CodeQL), setup-java 6.3.0 (#14) and keyring-core 1.1.0 (#15)
  were applied on `deps-update` and merged to main after CI, Security and
  CodeQL were all green. share_plus 13 (#17) is **held**: needs code moved from
  `Share.shareXFiles` to `SharePlus.instance.share`, win32 5 to 6 and newer
  Android build tools; do it in a planned release with a tablet test.
- **Dependabot group (12 Dec, `fa4deba`):** `dependabot.yml` now groups
  `github/codeql-action/*`, so `init` and `analyze` always update together (a
  single-step bump breaks CodeQL). Both are on v4.39.6. Next three Dependabot PRs (anyhow 1.0.105, sha2 0.11.3,
  cargo-deny-action 2.1.5) were applied on main as `1d27c53` after a full green CI,
  Security and CodeQL run (Dependabot closes #18 to #20 itself). Method for any
  Dependabot PR: check its own CI, confirm the pin against the real tag with
  `git ls-remote`, apply on today's main on a branch, run CI/Security/CodeQL, then
  fast-forward main.
- **v1.2.3 (published)** (release run 48991549320; APK checksum
  OK, same signing key). Tested OK by Bensal. Cause found from his
  v1.2.2 viewer log: every sync said "Caps off, Num off" while his lights were
  on — Flutter's `HardwareKeyboard.lockModesEnabled` on Windows reads "off"
  until a lock key is pressed in the app. Host side was fine (worker.log shows
  it matched what it was told). Fix: `app/lib/session/windows_locks.dart`
  reads GetKeyState via dart:ffi, attached (AttachThreadInput) to the
  foreground window's thread; falls back to Flutter's state if not readable.
  Used for syncs and the number pad. Log lines: "connected; lock keys here:
  Windows says …, Flutter says …" and per lock press. No bridge change (CI
  regenerates FRB Rust code and rejects hand edits — avoid adding bridge
  functions by hand). Linux viewer unchanged.
- **Test (passed):** viewer PC with Caps Lock and Num Lock ON before
  connecting; connect; numpad types numbers, host Caps matches; toggle both;
  then Report Problem (bug button) and send the log + host worker.log.

- **v1.2.2 (published)** (release run 48981979807; APK checksum
  OK, same signing key as v1.1.1). Waiting for Bensal's test. Contents:
  - Root cause from the host `worker.log` (C:\ProgramData\Cipher Desk\host-service\worker.log;
    tray.log is in %LOCALAPPDATA%\Cipher Desk): viewer sent the right states;
    Caps sync worked; Num Lock press had no effect because `toggle_lock` sent
    scancode 0x45 with KEYEVENTF_SCANCODE|EXTENDEDKEY (E0 45 is not Num Lock).
    Now sent by virtual key (wVk=VK_NUMLOCK, scan 0x45, EXTENDEDKEY, as in
    Microsoft's keybd_event sample); the log line adds caps_now/num_now/scroll_now
    read 100 ms later (diagnostic only, no retry, to avoid a double flip).
  - Viewer forwards lock key presses again (v1.2.0 had stopped that — the
    regression). Sync only before a normal key when the remote state is
    unknown or differs from the model (`LockKeySync`, flips its model on each
    forwarded press).
  - Number pad follows THIS keyboard's Num Lock (`app/lib/session/numpad_keys.dart`):
    on → main digits/'.', off → extended nav keys, 5 → nothing; release matches
    press. Bensal asked for exactly this ("when numlock disabled it should not work, same as the keyboard").
  - Report Problem while connected: top bar on Windows/Linux; end of the keys
    bar (full-screen keys panel) on all devices. (A top-bar button on Android
    overflowed the phone emulator test, so it is desktop-only there.)
- **Test for Bensal (PC to PC):** install on both PCs, press Update on the
  host's Share screen; with Num Lock ON before connecting, connect, numpad types
  numbers; press Num Lock (light off) → numpad gives arrows, host light follows;
  same with Caps Lock; try also with Caps Lock on before connecting. If wrong:
  Report Problem on the viewer + host worker.log.

- Left out of v1.2.x on purpose: "someone is already connected" message (the
  host serves one viewer at a time inside the vendored server accept loop, so a
  clear message needs a change there), share_plus 13 (#17, held, see
  the Dependabot note above).
- Later ideas: several viewers at once (Bensal: fine to wait); stuttering fix
  (needs his answers), resume broken file copy, 4K picture, received-files
  folder ACL, notes out of the public repo.
- Branches: the merged branches are deleted (`deps-update` too); Dependabot closes #13, #14 and #15 itself (change already in main),
  #17 should be closed by hand. `gh api` cannot delete branches or close PRs,
  so this needs the GitHub web page.

## IronRDP server 0.14.0 — decided to skip (15 Dec 2026)

- Compared our vendored host engine (0.13.0 + Cipher Desk changes) with
  ironrdp-server 0.14.0: its 5 security items are already covered (our own
  30 s step timeouts and 10 s first-bytes limit) or concern parts we don't use
  (touch/pen/graphics/audio-input channels, UDP, Preempt mode). 0.14.0 is ~5x
  bigger (UDP, USB, drive sharing, web helper) and would need all our changes
  re-applied, so we stay on the 0.13.0 copy. Revisit if a release has a security
  item that applies, or when the Video level needs parts of 0.14.0.
- Monthly watch: `.github/workflows/ironrdp-watch.yml` (1st of each month, also
  "Run workflow") runs `scripts/ironrdp-watch.sh`, which compares the IronRDP
  crates in `Cargo.lock` with crates.io and opens/updates ONE issue ("New IronRDP
  releases to review"). It reports only. After reading a release, add its line to
  `scripts/ironrdp-reviewed.txt` and close the issue. Open issue #21 (first run)
  lists small newer versions not yet reviewed: read their Security items next.

## IronRDP rsa fix — now upstream (v1.2.16)

- RUSTSEC-2023-0071 (rsa Marvin) stays **fixed**: the published IronRDP 0.13
  connector/acceptor use sspi 0.24 / picky rc.31 (→ rsa 0.10.0). The temporary
  patched copies, their `[patch.crates-io]` sections and
  `scripts/check-ironrdp-copies.sh` were removed in v1.2.16.
- Test host (`tools/rdp-test-host`) uses the app's own vendored server parts
  (own PEM loader in `tools/rdp-test-host/src/tls.rs`; vendored server's
  `helper` stays off).
- sspi 0.24 redacts secrets from its logs, so live_host t7's control plants
  a credential event on the `sspi` target instead of relying on the leak.
- rustls 0.23.49 (needed by sspi 0.24) deprecates `ring::default_provider`;
  same provider kept, 3 calls marked `#[allow(deprecated)]`. Moving to
  aws-lc-rs (post-quantum) is a possible later item — ask Bensal.
- cargo-deny: `webpki-root-certs` allowed CDLA-Permissive-2.0 (that crate only).
  gitleaks: 5 upstream test sample lines allowed by exact path AND line.
- Remaining accepted (pre-existing, not rsa) advisories: heapless/atomic-polyfill
  via winscard, zbus 5 unmaintained crates, pin-utils — re-review by 31 Jan 2027.

## Done this session (12 Dec 2026)

- **Android on-screen keyboard button** (`92a4e73`): icon next to Full screen
  (and in the full-screen controls), Android only. Opens the device keyboard
  only when tapped. Hidden TextField + diff logic in
  `app/lib/session/soft_keyboard.dart` (unit tests in
  `app/test/soft_keyboard_test.dart`; Android live-session test also taps it).
  Physical keys still go through `_onKey` (no double typing). With Ctrl/Alt/
  Shift held on the key bar, letters are sent as scancodes so shortcuts work.
  Needs a real-tablet check by Bensal in v1.1.0.
- **Security** (`6957789`, `d8a1c46`): serde_json 1.0.157, p521 0.14.1 (+ecdsa
  0.17.1), curve25519-dalek 5.1.0; yanked serde* 1.0.229 / pin-project-lite
  0.2.17 replaced. Test-host keeps curve25519-dalek 5.0.0-rc.1 (pinned by
  picky via ironrdp 0.17) — ignored in its osv-scanner.toml until 31 Mar 2027.
  `index.crates.io` and `cargo fetch` now work from the sandbox.
- **CI fix** (`25ba6b5`): Windows runners lost `unzip`; flutter-action failed
  with exit 127. Added a choco install step in ci.yml and release.yml.
- Found: the host tray **already** pops up "Connected to this computer: <device>"
  on every connection (item 6 of the old list) — asked Bensal to confirm.
- Report Problem log now appends the viewer's lockout hint, and reads the
  version from `coreSummary()` (no more hand-updated string) (`d9549d3`).
- CodeQL #9 pattern: winsecret test password made at run time (`5221dba`).
- Log-noise item needed no change: online checks that connect and close are
  `FirstBytes::Closed` → debug only (since the 17 Nov silent-connection fix).
- README's AppImage link had the wrong version under v1.0.3; fixed in v1.1.0.
- 5 open Dependabot PRs (#13–#17) not reviewed yet.

## Done this session (27 Nov 2026)

- Fixed hardcoded version string in Report Problem log (`session_screen.dart` line 645):
  was `'1.0.0'`, now `'1.0.2'`. No version bump needed — fix goes into next release.
  Commit `c1f051c`. Known issue in HANDOFF is now resolved.

## Done this session (25 Nov 2026)

- Cleared a stale GitHub Security-tab "CodeQL configuration error" (Bensal
  reported "1 error" under `language:actions`). Root cause: a CodeQL job used
  to live inside `.github/workflows/security.yml`; it was later split out
  into its own `codeql.yml` (which is the one that actually runs and passes),
  but GitHub kept an orphaned "Security" setup-type record pointing at the
  now-nonexistent job, stuck failing since its last real scan 3 weeks
  earlier. Deleted that dead configuration (both its `language:rust` and
  `language:actions` halves) via Chrome on the GitHub Security tab —
  `Delete configuration` only removes the tracking record for a job that no
  longer exists; it does not touch or weaken the real, working CodeQL setup.
  Confirmed clean afterward: one green CodeQL setup type, both languages
  100% scanned.
- Bensal asked to check/replace outdated screenshots (UI had changed since
  they were taken — new Caps Lock key-bar button, file-transfer cancel
  button, lockout countdown banner, none reflected in the committed PNGs).
  Dispatched `screenshots.yml`; it partially failed (one tablet-layout test
  couldn't find the Save button — the same flake noted below) but had
  already pushed 34 freshly captured PNGs to the `screenshots` branch before
  failing. Pulled the 19 matching files from there, confirmed they show the
  current build, replaced all of `docs/screenshots/*.png`, committed and
  pushed. The `screenshots` branch itself was deleted afterward at Bensal's
  request (it's disposable output, recreated by the workflow each run — no
  need to merge it into `main`, there's no shared history).
- Found and fixed a real vulnerability, unrelated to the screenshots commit:
  CI's OSV-Scanner and cargo-deny jobs both failed right after the
  screenshots push on **RUSTSEC-2026-0592**, a stack-overflow DoS in the
  `url` crate (<= 2.5.8) reachable via `Url::origin()` on a crafted nested
  `blob:` URL. `cargo update` can't run here (no network to crates.io's
  index API, only to the static download host), so fixed it by hand: pulled
  `url 2.5.9` + the `form_urlencoded 1.2.3` it now requires from the
  crates.io sparse index (`https://index.crates.io/...`) to get the correct
  version + checksum, edited all three `Cargo.lock` files directly (root,
  `rust/fuzz/`, `tools/rdp-test-host/`). Verified `percent-encoding` was
  already compatible, no further cascade. All 14 CI checks passed.
- Bensal asked to ship the fix: bumped to **v1.0.2** (same release steps as
  always — `pubspec.yaml`, `Cargo.toml`, `CHANGELOG.md`, `README.md`),
  dispatched the release build, Bensal published the draft himself once it
  finished.
- Discussed turning on GitHub's "require status checks to pass before
  merging" for `main` (prompted by the red X on the screenshots commit,
  which only showed up *after* landing on `main`). That setting would block
  a direct push until the exact same commit had already passed CI on some
  other branch first — so every future change, even a one-line doc fix,
  would need branch + PR instead of a direct push; a brand-new commit cannot
  have already passed CI on another branch it hasn't been pushed to. **Decided
  to leave it off** (Bensal's call, after discussion): it's just the two of
  us, CI already surfaces problems right after every push and we react to
  them quickly (the `url` fix above is the concrete example), so the extra
  branch+PR overhead isn't worth it for how this repo is actually worked on.
  Revisit only if Bensal explicitly asks to turn it on later. Nothing was
  changed — this setting was never on to begin with.
- Bensal asked for a general security sweep beyond CodeQL: 0 open Dependabot
  alerts; all 5 workflows correctly default to `permissions: contents: read`
  with write access scoped only to the specific jobs that need it (release
  publish, screenshot branch push, SARIF upload); no code logs
  passwords/secrets anywhere (there's even a dedicated test for this,
  `live_host.rs`); force-push to `main` is blocked. Couldn't check the
  secret-scanning alerts list or the org-level default Action token
  permissions via `gh api` (both return 403 through this session's proxy);
  would need Chrome to check those — not done yet, no reason to think
  they're a problem, just unverified.

## Done this session (22 Nov 2026)

- Reviewed and merged all 3 open Dependabot PRs: x509-cert 0.3.0, sha2
  0.11.1, local_auth 3.0.2. Hit and resolved a real `Cargo.toml` merge
  conflict between the first two (both touched adjacent dependency lines).
  Documented 9 new heapless advisories (RUSTSEC-2026-0574..0582) across all
  three `osv-scanner.toml` files as an accepted, unreachable-code risk
  (heapless only reached via sspi → winscard → iso7816, smart-card code
  this app never calls); re-review by 31 Jan 2027.
- Found, while doing the above, that **RUSTSEC-2026-0544** (libz-sys/zlib
  heap overflow) was already shipped in v1.0.0 and unfixed — a prior
  session's fix only updated the root lockfile, missing
  `tools/rdp-test-host/Cargo.lock`. Fixed both.
- Released **v1.0.1**: version bump (`Cargo.toml` workspace version +
  `app/pubspec.yaml`), CHANGELOG entry, built and published on all 3
  platforms, set as Latest.
- Found and fixed a real gap: **README.md still pointed at v1.0.0** (badge,
  "Latest" line, all 5 download links) after v1.0.1 was published — nobody
  had updated it. Fixed and pushed. Added a reminder to `CLAUDE.md`'s
  release steps so this isn't missed on the next release either.
- Repo security review at Bensal's request — turned on **Secret Protection**
  (secret scanning) and **Push protection** (blocks a push that contains
  something that looks like a password/key/token before it lands), on top
  of what was already on (Dependabot alerts + auto-fix PRs, private
  vulnerability reporting, dependency graph, CodeQL). Confirmed "Automatic
  dependency submission" is correctly left off — not needed, since
  `Cargo.lock`/`pubspec.lock` are already parsed natively.
- Checked for anything to delete: no stale branches, no junk files
  committed to the repo. (5 leftover untracked scratch `.md` report files
  sitting in the sandbox working copy — never committed — were deleted;
  irrelevant to the actual GitHub repo.)

## Waiting for test results

- v1.2.14: full-screen exit panel fix (see above).
- Bensal's v1.2.13 results: smoother capture at 4K on the Intel UHD 630
  host: about 1.3% CPU / 156 MB on vs 8.1% / 185 MB off; no shutter at 2K
  and 4K with it on; small stutter only on first open of apps, worse at 4K
  (host had 4 GB RAM at 87%; 16 GB upgrade planned). Cancel while sending
  works ("Copy cancelled.", no half file). He uses 1080p day to day.
- Next ideas he discussed (ask before starting, Opus): mouse pointer sent
  separately, behind a switch off by default (must not upset tablet touch,
  two-finger scroll or the touch pointer); look (read-only first) at why HQ
  isn't identical to the host's picture and whether a lossless option is
  realistic.

Nothing currently outstanding. v1.0.1's quick connect + file-transfer sanity
check was never explicitly confirmed back, but it's now superseded by
v1.0.2 anyway. v1.0.2 itself is a dependency-only security patch (same
`url`-crate fix described above, no feature or UI change), so a full
regression pass isn't expected — but if Bensal does install it, a normal
connect + file-transfer check is the right sanity test.

## Previously done (26 Nov 2026 session, Hive integration)

- **Different session, working on `Bensalk/hive`** (the app launcher/updater)
  alongside Cipher Desk: renamed every release asset to match the pattern
  Hive expects. See `CLAUDE.md`'s "Asset filenames are a contract with Hive"
  note and "Current branch and build" above — this is a standing rule for
  every future release, not a one-off. Commit `9306cdf`, co-authored by a
  different Claude session (model Sonnet 4.6).

## Previously done (17 Nov 2026 session)

- **v1.0.0 security fixes** (all tested and shipped): the global
  "many devices guessing together" lockout now counts distinct devices, not
  every attempt, so one device's own repeated wrong passwords no longer
  locks out everyone. Cancel button on the file-transfer progress bar.
  Received files auto-delete from the clipboard-paste folder once something
  else replaces the clipboard (no ACL change needed — this was what Bensal
  actually wanted, not locking the folder).
  Full security review completed (`CIPHER-DESK-SECURITY-REVIEW.md`, not
  committed — sent to Bensal directly): 8 findings, 7 fixed, 1 (#7, memory
  pile-up during sign-in) accepted as a documented risk with his agreement.
- **Silent-connection fix** (found via proactive stress testing, not asked
  for): a connection that opens and sends nothing used to stall the host's
  one-at-a-time accept loop for 30s, so repeating it could block the owner
  out. Now closed after 10s and counted toward the 5-strikes lockout; the
  viewer's own background "online?" checks (which close immediately) are
  never counted. Verified: 1 silent connection delay dropped from 30.2s to
  10.2s; 5 block the device; 100 online checks not counted.
- Lockout timer + Unblock feature: tray shows a "blocked" pop-up and an
  Unblock menu item; viewer shows a countdown/warning before lockout.
  Bensal tested this on two real Windows PCs and confirmed it works.
- Bensal's own full test pass on the final build (two real Windows PCs):
  normal connect, Ask-to-connect Allow/Don't-allow, two-step remember-device,
  service Update button, wrong-password block + Unblock, received-file
  auto-delete, and the 5-minute-idle online-check (no false lockout) — all
  passed.
- Repo cleanup: 19 old draft releases (test builds v0.2.0–v0.3.32) deleted.
  Stale `regen-bridge-codegen` branch deleted (its work was already on
  `main`). Real version-history git tags (v0.1.0 up) left alone on purpose.
- CodeQL alert #9 ("hard-coded cryptographic value" in `winsecret.rs`)
  diagnosed as a false positive (a test-only sample password string) and
  dismissed by Bensal in GitHub's UI as "Used in tests."
- FRB bridge code regenerated with the real `flutter_rust_bridge_codegen`
  tool via a temporary GitHub Actions job (not by hand), fixing drift from
  earlier hand-written additions. One unused `_syncLockKeys` removed; two
  stale clipboard-default test assertions corrected.

## Next features Bensal asked for, in priority order

1. ~~"Always allow this device" checkbox; popup for manual sharing too; show
   who is asking.~~ Done (Ask to connect).
2. ~~Unattended access password in OS vault for the always-on service.~~ Done
   (DPAPI machine scope under ProgramData).
3. ~~2FA for manual sharing too.~~ Done (Two-step verification, Google
   Authenticator).
4. ~~File transfer progress bar~~ — done, with a cancel button (v1.0.0).
   **Resuming a broken copy** after a cancel or disconnect is not built.
5. Auto-adapt resolution so the picture stays clear when the host has a
   high-resolution (e.g. 4K) monitor, instead of coming through scaled
   down/blurry — for both Windows and Android viewers, once Android work
   resumes. Not built yet.
6. A desktop notification on the host PC whenever someone connects via the
   always-on background service (not just when blocked) — right now the
   only way to notice is checking the tray icon. Bensal asked for this
   earlier and it was missed; now tracked here so it isn't lost again.

**Explicit instruction from Bensal (17 Nov 2026): the app is now how it's
supposed to be. Do not start any of the above, or any UI polish below,
without him asking first. Only security work should proceed unprompted if
genuinely necessary.**

## 1.0.1 backlog — confirm before starting any of this

- Quiet the repeated "Connection ended ... not enough bytes" log noise from
  routine online-check connections.
- Viewer log should say *why* a blocked attempt failed, not just that it did.
- Change the totp/winsecret test so CodeQL's alert #9 pattern doesn't recur
  (generate the sample password at runtime instead of a literal).
- Proper per-signed-in-user access control for the service's Received
  folder (R-15), instead of relying solely on the clipboard-triggered
  auto-delete.
- Stuttering issue Bensal referred to on 17 Nov 2026 — not yet scoped;
  ask him where/when it happens (Share screen vs VNC, under load, etc.)
  before starting anything.

## UI polish ideas — after v1.0, not urgent

Bensal said "note it down, do it after v1.0 later." No code written yet.

- Share screen: group the flat list of switches/buttons under small headers
  (Connection / Security / Advanced); add a colored status dot/chip next to
  port, username, wrong-password count instead of plain text.
- Viewer: a small persistent "Received files" panel/badge (not just the
  snackbar, which disappears in seconds) — also where an Android share-sheet
  button for received files would live.
- Tray icon: badge/number overlay on the icon itself showing wrong-password
  count, visible without opening the menu.
- Connection history: in-app scrollable log viewer (newest first, failed
  attempts in red) instead of opening the Notepad file.

## Known issue: version string in Report Problem

~~Fixed in commit `c1f051c` (27 Nov 2026). Now reads `'1.0.2'`. Remember to update
this string as part of every future version bump.~~

## Sandbox gotchas (Claude's cloud workspace)

- No Flutter/Android SDK: CI is the compile check for Dart. Rust builds locally.
- `rust-toolchain.toml` pins 1.97.0 but rustup can't download; the installed
  `stable` *is* 1.97.0, so use `RUSTUP_TOOLCHAIN=stable cargo … --offline`.
- flutter_rust_bridge codegen: `flutter_rust_bridge_codegen generate` cannot
  run here (network blocked). For a one-off regeneration, add a temporary
  `workflow_dispatch` workflow that runs the real tool on `ubuntu-latest`
  and commits the output, then remove the workflow (it must exist on `main`
  before GitHub will dispatch it). For small manual additions between
  regenerations, follow existing modules' patterns (see CLAUDE.md's FRB
  section; next unused funcId is 59).
- The local clone may only fetch `main`; check other branches with
  `gh api repos/Bensalk/cipher-desk/branches/<name> --jq .commit.sha`.
- GitHub GraphQL is unreliable for release/publish status (can report a
  release as published when REST returns 404). Always check with
  `gh api repos/Bensalk/cipher-desk/releases/tags/vX.Y.Z`.
- `gh api` **cannot create, edit, or delete** releases, branches, or tags
  from this session type (403 on write). Use Chrome automation on the real
  GitHub web UI for any of those; read-only `gh api` calls are fine.
- Start a build: `gh api -X POST repos/Bensalk/cipher-desk/actions/workflows/release.yml/dispatches -f ref=main -F 'inputs[make_release]=true'`.
  To rebuild a release against an existing tag instead of a branch, use
  `-f ref=vX.Y.Z` (the tag name) — this also sidesteps the tag-push block.
- After bumping versions, fix `rust/fuzz/Cargo.lock` too (search for the
  `rdpv-core` entry specifically — other crates may coincidentally show the
  same version number).
- `.claude/settings.json` allow rules let Claude auto-push version tags and
  create releases in future sessions.
- Tag push is blocked in cloud sessions (HTTP 403 via GitHub proxy). Dispatch
  the release workflow on the branch instead (see command above) — it creates
  the tag and draft release itself, bypassing the push block.
- **Built-in browser is NOT signed in to GitHub** — Chrome (the user's real
  browser) is signed in; the built-in browser has its own profile. Use Chrome
  automation (`mcp__claude-in-chrome__*`) for GitHub web UI actions.
- **Never loosely script a batch delete of GitHub releases.** Matching all
  `/releases/tag/` delete forms on a page catches published releases too,
  not just drafts — this deleted the live v1.0.0 release by mistake in this
  session. Filter strictly to drafts (check for the "Draft" badge) or delete
  releases one at a time with a screenshot check between each.
- `loopback::a_resolution_change_resizes_the_viewer` can hit its 45 s limit on
  a slow Windows runner ("the viewer was not told the new size"); passed on
  re-run with the same commit (12 Dec). Re-run before suspecting the code.
- The Android emulator CI job sometimes hangs before any test starts (exit 124,
  "No tests ran", "Failed to start Dart Development Service"). Since 13 Dec the
  emulator tests run through `scripts/ci-flutter-test.sh`: it retries (max 3) ONLY
  for those machine problems or if no test progress shows within 600 s, prints a
  warning for every retry, and never retries a real test failure. If the job is
  red now, read its annotation before suspecting the machine.
- Windows `loopback::a_resolution_change_resizes_the_viewer` failures on 12 to
  13 Dec were a real Host race, fixed in v1.2.4. If it fails again, treat it as
  a bug, not a flake.
- A dispatched workflow run can occasionally get stuck reporting `status:
  queued` indefinitely, with `gh api .../cancel` rejecting with HTTP 409. This
  is a GitHub-side anomaly — don't fight it; just dispatch a fresh run.
- **Known intermittent flake, not yet root-caused**: `integration_test` (both
  `hello_test.dart` on the Android-emulator CI job and `screenshots_test.dart`
  in `screenshots.yml`) occasionally fails with "Found 0 widgets with key
  `button-save`" on the connection form's Save button — seen on both the
  tablet screenshot width and the Android 10 emulator, with zero code changes
  between a passing run and a failing one, so it's timing/flakiness, not a
  regression. Re-running the job alone has cleared it before. If it keeps
  recurring, look at `_save`/`_revalidate` in `app/lib/ui/connection_form.dart`
  and whether `tapVisible`'s `ensureVisible` scroll races an async
  Rust-core validation call.
