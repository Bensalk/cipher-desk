# ironrdp-egfx (Cipher Desk copy)

A copy of [ironrdp-egfx 0.5.1](https://crates.io/crates/ironrdp-egfx) from
[Devolutions IronRDP](https://github.com/Devolutions/IronRDP) (MIT OR Apache-2.0,
see `LICENSE-MIT` and `LICENSE-APACHE`). It is the graphics pipeline ("Video"
picture level) on both sides: the viewer paints video pictures with it, and the
Host's engine (`rust/third_party/ironrdp-server`) sends them with it.

Why a copy: the viewer converts every video picture from YUV to RGBA colours
on the processor, and upstream converts one pixel at a time. On slower
computers, and on large screens, that limited how many pictures a second the
viewer could show. The root `Cargo.toml` (and `rust/fuzz/Cargo.toml`) point
`ironrdp-egfx` here with `[patch.crates-io]`.

Changes from 0.5.1:

- `src/decode.rs`: `Yuv420Frame::region_to_rgba` converts pixel pair by pixel
  pair (each pair's chroma is read and weighed once for its two pixels), and
  regions of 256 x 256 pixels or more are split into bands of rows converted
  on up to 4 processor cores at once. `Yuv420Frame::to_rgba` converts the
  whole picture the same way. The colours are exactly those of upstream's
  transform (MS-RDPEGFX 3.3.8.3.1, `avc444::yuv_to_rgba`), pixel for pixel;
  `rust/media`'s test `fast_colour_conversion_matches_the_specified_transform`
  checks this.
- `src/decode.rs`: the time spent in `region_to_rgba` is counted and read
  with `take_conversion_time`, for the viewer's timing log.
- `src/client/mod.rs`, `src/compositor.rs`: `with_late_painting`. The viewer
  keeps the newest video picture as decoded and converts it once, when the
  screen is ready for it, instead of copying every picture through the
  surface, the output and the session's picture. Anything else that needs the
  surface's pixels (another surface command) paints the kept picture first, a
  newer picture paints what it does not cover of it, and Planar or
  uncompressed bitmaps go over it, so the result is the same;
  `rust/media/tests/late_painting.rs` compares both ways.
- `src/server.rs`: `try_send_planar_regions` sends several Planar bitmaps as
  one frame (upstream has one per frame). The Host uses it for the exact
  copies of still screen parts (`rust/host/src/sharp.rs`).

`scripts/check-vendored-ironrdp.sh` (run in CI on every push/PR) downloads the
real 0.5.1 release from crates.io and fails if any file in `src/` differs
from it other than the ones listed above. Changing which files are expected to
differ, or re-basing onto a newer upstream release, means updating both this
list and this copy's `check_copy` line in the script together.
