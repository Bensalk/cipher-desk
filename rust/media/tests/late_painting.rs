//! `GraphicsPipelineClient::with_late_painting` (our change to the vendored
//! ironrdp-egfx, see its README-CIPHER-DESK.md) must show exactly what the
//! usual way of painting every picture at once shows.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::cast_possible_truncation
)]

use ironrdp_core::encode_vec;
use ironrdp_dvc::DvcProcessor as _;
use ironrdp_egfx::client::{GraphicsPipelineClient, GraphicsPipelineHandler};
use ironrdp_egfx::decode::{DecodedFrame, DecoderError, DecoderResult, H264Decoder, Yuv420Frame};
use ironrdp_egfx::pdu::{
    Avc420BitmapStream, CapabilitiesConfirmPdu, CapabilitiesV103Flags, CapabilitySet, Codec1Type,
    Color, CreateSurfacePdu, DeleteSurfacePdu, EndFramePdu, GfxPdu, MapSurfaceToOutputPdu,
    PixelFormat, Point, QuantQuality, ResetGraphicsPdu, SolidFillPdu, StartFramePdu,
    SurfaceToSurfacePdu, Timestamp, WireToSurface1Pdu,
};
use ironrdp_pdu::geometry::ExclusiveRectangle;

const W: u16 = 48;
const H: u16 = 32;

struct Quiet;
impl GraphicsPipelineHandler for Quiet {}

/// "Decodes" one byte into a whole patterned picture that depends on it.
struct Pattern;
impl H264Decoder for Pattern {
    fn decode(&mut self, data: &[u8]) -> DecoderResult<DecodedFrame> {
        Ok(self.decode_yuv420(data)?.to_rgba())
    }
    fn decode_yuv420(&mut self, data: &[u8]) -> DecoderResult<Yuv420Frame> {
        let seed = usize::from(*data.last().ok_or_else(|| DecoderError::msg("empty"))?);
        let plane = |n: usize, k: usize| -> Vec<u8> {
            (0..n).map(|i| ((i * k + seed * 37) % 251) as u8).collect()
        };
        let (w, h) = (usize::from(W), usize::from(H));
        let (u, v) = (plane(w * h / 4, 5), plane(w * h / 4, 3));
        Yuv420Frame::new(W, H, plane(w * h, 7), w, u, v, w / 2)
    }
    fn supports_yuv420(&self) -> bool {
        true
    }
}

/// A viewer: the client and the screen composed from it.
struct Viewer {
    client: GraphicsPipelineClient,
    screen: Vec<u8>,
    damaged: Vec<bool>,
}

impl Viewer {
    fn new(late: bool) -> Self {
        let client = GraphicsPipelineClient::new(Box::new(Quiet), Some(Box::new(Pattern)));
        let mut v = Self {
            client: if late {
                client.with_late_painting()
            } else {
                client
            },
            screen: vec![0; usize::from(W) * usize::from(H) * 4],
            damaged: vec![false; usize::from(W) * usize::from(H)],
        };
        v.client.start(1).unwrap();
        v
    }

    fn blit(screen: &mut [u8], r: &ExclusiveRectangle, rgba: &[u8]) {
        let line = usize::from(r.right - r.left) * 4;
        for (i, row) in rgba.chunks_exact(line).enumerate() {
            let at = ((usize::from(r.top) + i) * usize::from(W) + usize::from(r.left)) * 4;
            screen[at..at + line].copy_from_slice(row);
        }
    }

    fn mark(&mut self, r: &ExclusiveRectangle) {
        for y in r.top..r.bottom {
            for x in r.left..r.right {
                self.damaged[usize::from(y) * usize::from(W) + usize::from(x)] = true;
            }
        }
    }

    fn feed(&mut self, pdu: &GfxPdu) {
        // One uncompressed ZGFX segment.
        let mut message = vec![0xE0, 0x04];
        message.extend(encode_vec(pdu).unwrap());
        self.client.process(1, &message).unwrap();
        for u in self.client.drain_output() {
            Self::blit(&mut self.screen, &u.region, &u.data);
            self.mark(&u.region);
        }
        if let Some(d) = self.client.take_late_damage() {
            self.mark(&d);
        }
    }

    fn shown(&self) -> Vec<u8> {
        let mut screen = self.screen.clone();
        if let Some((picture, regions)) = self.client.late_picture() {
            for r in regions {
                Self::blit(&mut screen, r, &picture.region_to_rgba(r));
            }
        }
        screen
    }
}

fn rect(left: u16, top: u16, right: u16, bottom: u16) -> ExclusiveRectangle {
    ExclusiveRectangle {
        left,
        top,
        right,
        bottom,
    }
}

fn video(seed: u8, regions: Vec<ExclusiveRectangle>) -> GfxPdu {
    let stream = Avc420BitmapStream {
        quant_qual_vals: regions
            .iter()
            .map(|_| QuantQuality {
                quantization_parameter: 20,
                progressive: false,
                quality: 100,
            })
            .collect(),
        rectangles: regions,
        data: &[seed],
    };
    GfxPdu::WireToSurface1(WireToSurface1Pdu {
        surface_id: 1,
        codec_id: Codec1Type::Avc420,
        pixel_format: PixelFormat::XRgb,
        destination_rectangle: rect(0, 0, W, H),
        bitmap_data: encode_vec(&stream).unwrap(),
    })
}

fn setup() -> Vec<GfxPdu> {
    let caps = CapabilitySet::V10_3 {
        flags: CapabilitiesV103Flags::empty(),
    };
    vec![
        GfxPdu::CapabilitiesConfirm(CapabilitiesConfirmPdu::from_typed(&caps)),
        GfxPdu::ResetGraphics(ResetGraphicsPdu {
            width: W.into(),
            height: H.into(),
            monitors: vec![],
        }),
        GfxPdu::CreateSurface(CreateSurfacePdu {
            surface_id: 1,
            width: W,
            height: H,
            pixel_format: PixelFormat::XRgb,
        }),
        GfxPdu::MapSurfaceToOutput(MapSurfaceToOutputPdu {
            surface_id: 1,
            output_origin_x: 0,
            output_origin_y: 0,
        }),
    ]
}

/// Small repeatable random numbers.
struct Random(u32);
impl Random {
    fn below(&mut self, n: u16) -> u16 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((self.0 >> 16) % u32::from(n)) as u16
    }
    fn rect(&mut self) -> ExclusiveRectangle {
        let (l, t) = (self.below(W - 1), self.below(H - 1));
        let (r, b) = (l + 1 + self.below(W - l), t + 1 + self.below(H - t));
        rect(l, t, r.min(W), b.min(H))
    }
    fn command(&mut self, frame: u32) -> GfxPdu {
        match self.below(14) {
            0 => GfxPdu::SolidFill(SolidFillPdu {
                surface_id: 1,
                fill_pixel: Color {
                    b: 1,
                    g: 2,
                    r: frame as u8,
                    xa: 0xFF,
                },
                rectangles: vec![self.rect()],
            }),
            1 => GfxPdu::SurfaceToSurface(SurfaceToSurfacePdu {
                source_surface_id: 1,
                destination_surface_id: 1,
                source_rectangle: self.rect(),
                destination_points: vec![Point {
                    x: self.below(W),
                    y: self.below(H),
                }],
            }),
            10..=13 => {
                let r = self.rect();
                let pixels = usize::from(r.right - r.left) * usize::from(r.bottom - r.top);
                GfxPdu::WireToSurface1(WireToSurface1Pdu {
                    surface_id: 1,
                    codec_id: Codec1Type::Uncompressed,
                    pixel_format: PixelFormat::XRgb,
                    destination_rectangle: r,
                    bitmap_data: [frame as u8, 5, 6, 0xFF].repeat(pixels),
                })
            }
            2..=5 => video(self.below(250) as u8, vec![rect(0, 0, W, H)]),
            _ => {
                // Now and then many small ones, like a video with still squares.
                let n = if self.below(4) == 0 { 40 } else { 2 };
                let regions = (0..=self.below(n)).map(|_| self.rect()).collect();
                video(self.below(250) as u8, regions)
            }
        }
    }
}

#[test]
fn late_painting_shows_the_same_as_painting_at_once() {
    let mut kept = 0;
    for seed in 0..300u32 {
        let mut rnd = Random(seed);
        let (mut usual, mut late) = (Viewer::new(false), Viewer::new(true));
        for pdu in setup() {
            usual.feed(&pdu);
            late.feed(&pdu);
        }
        for frame in 0..25u32 {
            let mut pdus = vec![GfxPdu::StartFrame(StartFramePdu {
                timestamp: Timestamp {
                    milliseconds: 0,
                    seconds: 0,
                    minutes: 0,
                    hours: 0,
                },
                frame_id: frame,
            })];
            let commands = if rnd.below(5) == 0 { 12 } else { 2 };
            for _ in 0..=rnd.below(commands) {
                pdus.push(rnd.command(frame));
            }
            pdus.push(GfxPdu::EndFrame(EndFramePdu { frame_id: frame }));
            let before = usual.shown();
            late.damaged.fill(false);
            for pdu in &pdus {
                usual.feed(pdu);
                late.feed(pdu);
            }
            kept += u32::from(late.client.late_picture().is_some());
            let shown = usual.shown();
            assert!(
                late.shown() == shown,
                "run {seed}, frame {frame}: different picture"
            );
            // Everything that changed was reported, or it would never be drawn.
            let pixels = before.chunks_exact(4).zip(shown.chunks_exact(4));
            for (i, (a, b)) in pixels.enumerate() {
                assert!(
                    a == b || late.damaged[i],
                    "run {seed}, frame {frame}: change not reported"
                );
            }
        }
        // The last picture stays when the host removes its video.
        let shown = usual.shown();
        let gone = GfxPdu::DeleteSurface(DeleteSurfacePdu { surface_id: 1 });
        late.feed(&gone);
        assert!(late.client.late_picture().is_none());
        assert!(
            late.screen == shown,
            "run {seed}: the last picture was lost"
        );
    }
    assert!(kept > 1000, "late painting was hardly used ({kept})");
}
