//! The "Video" picture level on the host: the screen is sent as H.264 over
//! the graphics pipeline (MS-RDPEGFX), made by the graphics chip's video
//! engine where the computer has one ([`rdpv_media::VideoEncoder`]).
//!
//! Only viewers that ask for the graphics pipeline and can show H.264 get it
//! (the Cipher Desk viewer does so only for the "Video" level on Windows).
//! Everyone else, and every case where the encoder cannot be used, gets the
//! usual pictures (Best / Balanced / Speed) exactly as before.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ironrdp_egfx::pdu::{
    CapabilitiesAdvertisePdu, CapabilitiesV103Flags, CapabilitiesV104Flags, CapabilitiesV107Flags,
    CapabilitiesV10Flags, CapabilitiesV81Flags, CapabilitySet,
};
use ironrdp_egfx::server::{GraphicsPipelineHandler, GraphicsPipelineServer};
use ironrdp_pdu::geometry::ExclusiveRectangle;
use ironrdp_server::tokio::sync::mpsc::UnboundedSender;
use ironrdp_server::{
    EgfxServerMessage, GfxDvcBridge, GfxServerFactory, GfxServerHandle, ServerEvent,
    ServerEventSender,
};
use ironrdp_svc::ChannelFlags;

use crate::ahead::Colours;
use crate::beat::{Beat, Change, Past, Speeds, USUAL};
use crate::frames::{Frame, Shot, SCREEN_PICTURES};
use crate::giveway::{GiveWay, Judge, SPARING};
use crate::sharp::{self, Batches, Tiles};

/// Quality hint sent with each picture (0-100) and the matching H.264
/// quantiser hint; viewers only use them for statistics.
const QUALITY: u8 = 100;
const QP: u8 = 22;
/// Tries to get the H.264 for a picture the encoder is still working on
/// before giving up on it (each try is one capture interval).
const MAX_PENDING_TRIES: u32 = 10;

/// What one connection's graphics pipeline is doing, shared between the
/// network side (handler) and the capture thread.
#[derive(Default)]
struct Link {
    server: Option<GfxServerHandle>,
    events: Option<UnboundedSender<ServerEvent>>,
    /// The viewer confirmed the pipeline with H.264.
    ready: bool,
    /// The surface pictures go to (id, width, height). Shared because the
    /// picture restarts (a new capture thread) after a screen size change.
    surface: Option<(u16, u16, u16)>,
    /// Which capture thread may send: only the newest.
    generation: u64,
    /// When each picture went out and how long the viewer took to confirm
    /// it (see [`Window`]).
    pace: Pace,
    /// The exact copies on their way (see [`crate::sharp`]).
    batches: Batches,
    /// The line's own round trip (ms), as the capture thread knows it.
    line_ms: Option<f32>,
}

/// Pictures on their way, the round trips of the confirmed ones and how
/// much of them got through.
#[derive(Default)]
struct Pace {
    /// Picture number, when it went out and its size, oldest first.
    sent: std::collections::VecDeque<(u32, Instant, usize)>,
    /// Round trips (ms) confirmed since the capture thread last looked.
    round_trips: Vec<f32>,
    /// Bytes of the pictures confirmed since the capture thread last looked.
    delivered: u64,
}

/// Pictures remembered while waiting for their confirmation.
const PACE_SENT_KEPT: usize = 128;
/// Round trips kept until the capture thread looks.
const PACE_SAMPLES_KEPT: usize = 512;

impl Pace {
    fn sent(&mut self, frame_id: u32, at: Instant, bytes: usize) {
        if self.sent.len() >= PACE_SENT_KEPT {
            self.sent.pop_front();
        }
        self.sent.push_back((frame_id, at, bytes));
    }

    /// The viewer confirmed `frame_id` (pictures are confirmed in order).
    fn confirmed(&mut self, frame_id: u32, at: Instant) {
        let Some(i) = self.sent.iter().position(|&(id, _, _)| id == frame_id) else {
            return;
        };
        let (_, sent_at, bytes) = self.sent[i];
        self.sent.drain(..=i);
        self.delivered = self.delivered.saturating_add(bytes as u64);
        if self.round_trips.len() < PACE_SAMPLES_KEPT {
            self.round_trips
                .push(at.saturating_duration_since(sent_at).as_secs_f32() * 1000.0);
        }
    }
}

/// Shared handle the capture thread uses; cheap to clone.
#[derive(Clone, Default)]
pub(crate) struct VideoLink(Arc<Mutex<Link>>);

/// Builds the graphics pipeline for each connection (registered on the server
/// only when this computer has an H.264 encoder).
pub(crate) struct VideoFactory {
    link: VideoLink,
}

impl VideoFactory {
    pub(crate) fn new(link: VideoLink) -> Self {
        Self { link }
    }
}

impl ServerEventSender for VideoFactory {
    fn set_sender(&mut self, sender: UnboundedSender<ServerEvent>) {
        if let Ok(mut l) = self.link.0.lock() {
            l.events = Some(sender);
        }
    }
}

impl GfxServerFactory for VideoFactory {
    fn build_gfx_handler(&self) -> Box<dyn GraphicsPipelineHandler> {
        Box::new(Handler {
            link: self.link.clone(),
        })
    }

    fn build_server_with_handle(&self) -> Option<(GfxDvcBridge, GfxServerHandle)> {
        let server = GraphicsPipelineServer::new(self.build_gfx_handler());
        let handle: GfxServerHandle = Arc::new(Mutex::new(server));
        if let Ok(mut l) = self.link.0.lock() {
            // A new connection: forget the previous one's pipeline.
            l.server = Some(Arc::clone(&handle));
            l.ready = false;
            l.surface = None;
            l.pace = Pace::default();
            l.batches = Batches::default();
            l.line_ms = None;
        }
        Some((GfxDvcBridge::new(Arc::clone(&handle)), handle))
    }
}

/// True when the capability set the server is about to confirm lets it send
/// H.264 4:2:0 (MS-RDPEGFX 2.2.3).
fn allows_avc420(set: &CapabilitySet) -> bool {
    match set {
        CapabilitySet::V8 { .. } => false,
        CapabilitySet::V8_1 { flags } => flags.contains(CapabilitiesV81Flags::AVC420_ENABLED),
        CapabilitySet::V10 { flags } | CapabilitySet::V10_2 { flags } => {
            !flags.contains(CapabilitiesV10Flags::AVC_DISABLED)
        }
        CapabilitySet::V10_1 => true,
        CapabilitySet::V10_3 { flags } => !flags.contains(CapabilitiesV103Flags::AVC_DISABLED),
        CapabilitySet::V10_4 { flags }
        | CapabilitySet::V10_5 { flags }
        | CapabilitySet::V10_6 { flags }
        | CapabilitySet::V10_6Err { flags } => !flags.contains(CapabilitiesV104Flags::AVC_DISABLED),
        CapabilitySet::V10_7 { flags } => !flags.contains(CapabilitiesV107Flags::AVC_DISABLED),
    }
}

struct Handler {
    link: VideoLink,
}

impl GraphicsPipelineHandler for Handler {
    fn capabilities_advertise(&mut self, _pdu: &CapabilitiesAdvertisePdu) {}

    fn accept_capabilities(&mut self, negotiated: &CapabilitySet) -> bool {
        // Without H.264 we have nothing to send on the pipeline: decline it,
        // so the viewer keeps showing the usual pictures.
        let ok = allows_avc420(negotiated);
        tracing::info!(
            accepted = ok,
            "video: viewer asked for the graphics pipeline"
        );
        ok
    }

    fn on_ready(&mut self, _negotiated: &CapabilitySet) {
        if let Ok(mut l) = self.link.0.lock() {
            l.ready = true;
        }
    }

    fn on_close(&mut self) {
        if let Ok(mut l) = self.link.0.lock() {
            l.ready = false;
        }
    }

    fn on_frame_ack(&mut self, frame_id: u32, _queue_depth: u32, _total_frames_decoded: u32) {
        if let Ok(mut l) = self.link.0.lock() {
            let now = Instant::now();
            l.pace.confirmed(frame_id, now);
            let line_ms = l.line_ms;
            l.batches.confirmed(frame_id, now, line_ms);
        }
    }
}

/// What [`VideoSender::send`] did with a picture.
pub(crate) enum Sent {
    /// The viewer gets it as video.
    Video,
    /// Not sent now (the viewer is behind, or the encoder is still working);
    /// offer the newest picture again on the next round.
    Later,
    /// Video is not in use for this connection: send the usual pictures
    /// (the picture comes back for that).
    NotVideo(Frame),
}

impl Sent {
    fn not_video(shot: Shot) -> Self {
        // A picture the graphics chip lost: the next one takes its place.
        shot.into_frame().map_or(Self::Later, Self::NotVideo)
    }
}

/// Everything the viewer has no exact copy of is repainted from the video this
/// often, so any part the changed squares missed heals by itself.
const WHOLE_REPAINT_EVERY: Duration = Duration::from_secs(2);

/// Pictures that may be on their way to the viewer before the host waits for
/// its confirmations (the pipeline's own default is 3): enough to cover the
/// line's own round trip at full frame rate ([`in_flight_for`]). Fewer made
/// the host wait (and skip pictures) on every longer round trip, so video
/// ran at well under its frame rate on lines with room to spare; many more
/// only make a queue, and the viewer then shows pictures that are already old
/// (and typing waits behind them).
const MIN_IN_FLIGHT: u32 = 3;
const MAX_IN_FLIGHT: u32 = 16;

/// Pictures allowed on the way for a line round trip of `line_ms`: the
/// round trip's worth of pictures (one `every` so often), plus two for the
/// viewer's own time to show them. A slow viewer does not raise it: its
/// queue would only grow, and with it the delay of every picture and key.
///
/// At 60 a second that would be only half as long as at 30, and every short
/// stop of a wireless line (they are common) would cost pictures: a tablet
/// lost 5 of 60 a second that way. So then it is as long as at 30, which means
/// twice as many pictures.
fn in_flight_for(line_ms: Option<f32>, every: Duration) -> u32 {
    if every < USUAL {
        return (in_flight_for(line_ms, USUAL) * 2).min(MAX_IN_FLIGHT);
    }
    let Some(ms) = line_ms.filter(|m| m.is_finite() && *m > 0.0) else {
        return MIN_IN_FLIGHT;
    };
    let pictures = (ms / (every.as_secs_f32() * 1000.0)).ceil() as u32 + 2;
    pictures.clamp(MIN_IN_FLIGHT, MAX_IN_FLIGHT)
}

/// Fewest pictures on the way on a long line (one whose round trip allows
/// this many): below it each picture's own time on the way costs video speed.
const SLOW_LINE_MIN: u32 = 4;
/// From this many confirmed pictures a second the viewer and the line are
/// fast, and get everything the line's round trip allows.
const FAST_PICTURES_PER_SECOND: f32 = 20.0;
/// The speed is measured over about this long.
const SPEED_OVER: Duration = Duration::from_secs(2);
/// No speed is given for a shorter stretch than this.
const SPEED_AFTER: Duration = Duration::from_secs(1);

/// What the pictures for one viewer have to do with everything else.
#[derive(Clone, Default)]
pub(crate) struct Around {
    /// The one in control comes first.
    pub(crate) give_way: GiveWay,
    /// How fast each device was before.
    pub(crate) speeds: Speeds,
    /// This viewer's address.
    pub(crate) device: String,
}

/// So many pictures without trouble: the way that never leaves the graphics
/// chip works on this computer.
const CHIP_WORKED: u32 = 300;
/// After trouble there: how long until it is tried again (doubling).
const CHIP_REST: Duration = Duration::from_secs(30);
const CHIP_REST_MOST: Duration = Duration::from_secs(30 * 60);

/// Whether pictures go from the screen to the encoder inside the graphics
/// chip, or through memory because that did not work.
#[derive(Debug)]
struct ChipWay {
    refused: bool,
    /// Pictures that went that way since it was last refused.
    pictures: u32,
    /// When it is tried again, and how long the rest after that is.
    again: Option<Instant>,
    rest: Duration,
}

impl Default for ChipWay {
    fn default() -> Self {
        Self {
            refused: false,
            pictures: 0,
            again: None,
            rest: CHIP_REST,
        }
    }
}

impl ChipWay {
    fn worked(&mut self) {
        self.pictures = self.pictures.saturating_add(1);
    }

    /// Pictures come through memory from now on. Where the direct way had
    /// worked for a while this is a passing trouble (a driver that starts
    /// anew, for example): it is tried again later.
    fn refuse(&mut self, now: Instant) {
        if self.refused {
            return;
        }
        self.refused = true;
        if self.pictures >= CHIP_WORKED {
            self.again = Some(now + self.rest);
            self.rest = (self.rest * 2).min(CHIP_REST_MOST);
        }
        self.pictures = 0;
    }

    /// True once when the time for another try has come.
    fn try_again(&mut self, now: Instant) -> bool {
        if self.again.is_none_or(|at| now < at) {
            return false;
        }
        self.again = None;
        self.refused = false;
        true
    }
}

/// Pictures the viewer confirms per second, lately.
#[derive(Debug, Default)]
pub(crate) struct PictureRate {
    last_look: Option<Instant>,
    /// Each look: the time since the one before and the pictures confirmed.
    looks: std::collections::VecDeque<(Duration, usize)>,
    /// The viewer has confirmed at least one picture.
    any: bool,
}

impl PictureRate {
    /// `confirmed` pictures were confirmed since the last look.
    fn note(&mut self, now: Instant, confirmed: usize) {
        self.any |= confirmed > 0;
        let Some(last) = self.last_look.replace(now) else {
            return;
        };
        self.looks
            .push_back((now.saturating_duration_since(last), confirmed));
        let mut total: Duration = self.looks.iter().map(|&(d, _)| d).sum();
        while let Some(&(oldest, _)) = self.looks.front() {
            if total.saturating_sub(oldest) < SPEED_OVER {
                break;
            }
            total -= oldest;
            self.looks.pop_front();
        }
    }

    /// Pictures a second, once the viewer confirms and enough time passed.
    fn per_second(&self) -> Option<f32> {
        let total: Duration = self.looks.iter().map(|&(d, _)| d).sum();
        if !self.any || total < SPEED_AFTER {
            return None;
        }
        let pictures: usize = self.looks.iter().map(|&(_, n)| n).sum();
        Some(pictures as f32 / total.as_secs_f32())
    }
}

/// Pictures allowed on the way: as many as the viewer's measured speed fills
/// the line's round trip with, plus two. A window sized for 30 pictures a
/// second ([`in_flight_for`]) on a slower viewer or line is only a queue, and
/// every picture and key waits behind it. Never more than that window, and
/// that window as long as the speed is unknown or high.
fn pictures_on_the_way(line_ms: Option<f32>, per_second: Option<f32>, every: Duration) -> u32 {
    let most = in_flight_for(line_ms, every);
    match (line_ms, per_second) {
        (Some(ms), Some(speed)) if speed < FAST_PICTURES_PER_SECOND => {
            let filling = (speed * ms / 1000.0).ceil() as u32 + 2;
            filling.clamp(SLOW_LINE_MIN.min(most), most)
        }
        _ => most,
    }
}

/// How often [`LineWatch`] looks at the confirmations.
const WATCH_EVERY: Duration = Duration::from_millis(500);

/// What the viewer's confirmations say about the way to it: how long
/// pictures wait on the way (beyond the line's own round trip) and how much
/// really gets through. Only measured for the timing summary: nothing is
/// decided from it.
#[derive(Debug, Default)]
pub(crate) struct LineWatch {
    /// The line's own round trip (ms): the lowest confirmed.
    line: Option<f32>,
    last_check: Option<Instant>,
}

/// One look at the confirmations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LineState {
    /// How long pictures waited on the way (ms), when any were confirmed.
    pub(crate) queue_ms: Option<f32>,
    /// Bits per second that got through to the viewer.
    pub(crate) delivered_bps: f64,
}

impl LineWatch {
    /// True when it is time to look at the confirmations again.
    pub(crate) fn due(&self, now: Instant) -> bool {
        self.last_check
            .is_none_or(|t| now.duration_since(t) >= WATCH_EVERY)
    }

    /// Looks at the round trips (ms) and bytes confirmed since the last look.
    pub(crate) fn update(
        &mut self,
        now: Instant,
        round_trips: &[f32],
        delivered_bytes: u64,
    ) -> Option<LineState> {
        let since = self.last_check.map(|t| now.duration_since(t));
        self.last_check = Some(now);
        let since = since.filter(|d| !d.is_zero())?;
        let mut samples: Vec<f32> = round_trips
            .iter()
            .copied()
            .filter(|ms| ms.is_finite() && *ms >= 0.0)
            .collect();
        samples.sort_by(f32::total_cmp);
        let queue_ms = samples.first().map(|&lowest| {
            if self.line.is_none_or(|l| lowest < l) {
                self.line = Some(lowest);
            }
            let middle = samples[samples.len() / 2];
            (middle - self.line.unwrap_or(lowest)).max(0.0)
        });
        Some(LineState {
            queue_ms,
            delivered_bps: delivered_bytes as f64 * 8.0 / since.as_secs_f64(),
        })
    }
}

/// How often [`RateControl`] looks at the round trip.
const RATE_CHECK_EVERY: Duration = Duration::from_millis(500);
/// Time between two steps down (the average round trip needs a moment to
/// show the effect of the last step).
const RATE_DOWN_GAP: Duration = Duration::from_secs(1);
/// How long the line must stay calm before a step up.
const RATE_UP_AFTER: Duration = Duration::from_secs(3);
/// The line counts as full when at least this share of the allowed bits
/// really goes out.
const LINE_FULL_SHARE: f64 = 0.6;
/// A round trip above this (ms) counts as a full line whatever was sent.
const VERY_SLOW_MS: f32 = 1000.0;
/// The round trip counts as grown (pictures queue on the way) above the
/// usual one times this, plus the margin.
const SLOW_FACTOR: f32 = 2.0;
const SLOW_MARGIN_MS: f32 = 60.0;
/// Work per picture (ms) that shows this computer itself is overloaded: then
/// answers come late whatever the line does. (Usually 5 to 30; 60 to 80 on an
/// office computer that another program kept fully busy.)
const HOST_BUSY_MS: f32 = 50.0;
/// The line carries the rate when at least this share of it got through.
const CARRIES_SHARE: f64 = 0.9;
/// ... and has come to a halt below this share, with very slow answers.
const HALTED_SHARE: f64 = 0.5;
/// How much a new measurement counts in the averages of the two.
const NEWEST_COUNTS: f32 = 0.3;

/// Keeps the video's bits per second to what the line carries. When the round
/// trip grows well past its usual value while the line is in full use
/// (pictures queue on the way), it steps down; after a calm while it
/// steps up again, so a good line gets a sharper picture.
#[derive(Debug)]
pub(crate) struct RateControl {
    bitrate: u32,
    min: u32,
    max: u32,
    /// The usual round trip on this line, in ms (the lowest seen, slowly
    /// following a line that got slower for good).
    usual: Option<f32>,
    /// The lowest round trip seen in this session (ms): the line's own,
    /// without any queue in front of the viewer.
    lowest: Option<f32>,
    skipped: u32,
    last_check: Option<Instant>,
    last_down: Option<Instant>,
    calm_since: Instant,
    /// Bytes sent since the last check.
    sent: u64,
    /// Work per picture here (ms) and bits per second that got through to
    /// the viewer, both averaged over the last ones.
    work_ms: Option<f32>,
    delivered_bps: Option<f64>,
    /// Steps taken (for the timing summary).
    pub(crate) steps: u32,
}

impl RateControl {
    pub(crate) fn new(bitrate: u32, min: u32, max: u32, now: Instant) -> Self {
        Self {
            bitrate: bitrate.clamp(min, max),
            min,
            max,
            usual: None,
            lowest: None,
            skipped: 0,
            last_check: None,
            last_down: None,
            calm_since: now,
            sent: 0,
            work_ms: None,
            delivered_bps: None,
            steps: 0,
        }
    }

    pub(crate) fn bitrate(&self) -> u32 {
        self.bitrate
    }

    /// The usual round trip on this line (ms), once known.
    #[cfg(test)]
    pub(crate) fn usual_round_trip(&self) -> Option<f32> {
        self.usual
    }

    /// The line's own round trip (ms): the lowest seen in this session.
    /// A viewer that is slow to show pictures makes the average longer, and
    /// basing the queue on that would let the queue (and the delay of every
    /// picture and key) grow without end; the lowest does not move.
    pub(crate) fn line_round_trip(&self) -> Option<f32> {
        self.lowest
    }

    fn note_round_trip(&mut self, ms: f32) {
        if ms.is_finite() && ms > 0.0 && self.lowest.is_none_or(|l| ms < l) {
            self.lowest = Some(ms);
        }
    }

    /// New limits (another screen size); the rate stays inside them.
    pub(crate) fn set_bounds(&mut self, min: u32, max: u32) {
        self.min = min;
        self.max = max.max(min);
        self.bitrate = self.bitrate.clamp(self.min, self.max);
    }

    /// Goes back to `bitrate`: something else gave way instead.
    fn keep(&mut self, bitrate: u32) {
        self.bitrate = bitrate;
        self.steps = self.steps.saturating_sub(1);
    }

    /// A picture of `bytes` went out.
    pub(crate) fn note_sent(&mut self, bytes: usize) {
        self.sent = self.sent.saturating_add(bytes as u64);
    }

    /// This computer worked `ms` on a picture (without waiting).
    pub(crate) fn note_work(&mut self, ms: f32) {
        let old = self.work_ms.unwrap_or(ms);
        self.work_ms = Some(old + (ms - old) * NEWEST_COUNTS);
    }

    /// `bps` bits per second got through to the viewer lately.
    pub(crate) fn note_delivered(&mut self, bps: f64) {
        let old = self.delivered_bps.unwrap_or(bps);
        self.delivered_bps = Some(old + (bps - old) * f64::from(NEWEST_COUNTS));
    }

    /// Slow answers that fewer bits would not make faster: the line carries
    /// what it is given, or this computer is overloaded. Not so when hardly
    /// anything gets through at all.
    fn not_the_line(&self, round_trip: Option<f32>) -> bool {
        let share = self
            .delivered_bps
            .map(|d| d / f64::from(self.bitrate.max(1)));
        let halted = round_trip.is_some_and(|rtt| rtt > VERY_SLOW_MS)
            && share.is_some_and(|s| s < HALTED_SHARE);
        !halted
            && (share.is_some_and(|s| s >= CARRIES_SHARE)
                || self.work_ms.is_some_and(|ms| ms > HOST_BUSY_MS))
    }

    /// A picture was skipped because the viewer was behind.
    pub(crate) fn note_skipped(&mut self) {
        self.skipped += 1;
    }

    /// Looks at the average round trip (ms, if known). Returns the new rate
    /// when it changed.
    pub(crate) fn update(&mut self, now: Instant, round_trip: Option<f32>) -> Option<u32> {
        if self
            .last_check
            .is_some_and(|t| now.duration_since(t) < RATE_CHECK_EVERY)
        {
            return None;
        }
        let since = self.last_check.map(|t| now.duration_since(t));
        self.last_check = Some(now);
        // Counted for the summary only (see below).
        self.skipped = 0;
        let sent = std::mem::take(&mut self.sent);
        // Bits per second that really went out since the last check.
        let sent_rate = since
            .filter(|d| !d.is_zero())
            .map_or(0.0, |d| sent as f64 * 8.0 / d.as_secs_f64());
        if let Some(rtt) = round_trip {
            self.note_round_trip(rtt);
        }
        let slow = match (round_trip, self.usual) {
            (Some(rtt), Some(usual)) => {
                // Follow a line that got slower for good, slowly.
                self.usual = Some(if rtt < usual {
                    rtt
                } else {
                    usual + (rtt - usual) * 0.02
                });
                rtt > usual * SLOW_FACTOR + SLOW_MARGIN_MS
            }
            (Some(rtt), None) => {
                self.usual = Some(rtt);
                false
            }
            (None, _) => false,
        };
        // Only a full line is helped by fewer bits. When far fewer bits go
        // out than allowed, pictures queue for another reason (a busy
        // viewer): a lower rate would only blur the picture. A very slow
        // answer counts as a full line either way.
        let line_full = sent_rate >= f64::from(self.bitrate) * LINE_FULL_SHARE
            || round_trip.is_some_and(|rtt| rtt > VERY_SLOW_MS);
        // A skipped picture alone says nothing about the line: the host waits
        // for the viewer's confirmations (see [`in_flight_for`]), and a busy
        // viewer or a long but steady round trip fills that wait without the
        // line being full. Counting skips here pushed the rate down to the
        // floor (and kept it there) on lines with room to spare.
        if slow {
            self.calm_since = now;
            if !line_full || self.not_the_line(round_trip) {
                return None;
            }
            if self
                .last_down
                .is_some_and(|t| now.duration_since(t) < RATE_DOWN_GAP)
                || self.bitrate <= self.min
            {
                return None;
            }
            self.last_down = Some(now);
            self.bitrate = (self.bitrate / 10 * 7).max(self.min);
            self.steps += 1;
            return Some(self.bitrate);
        }
        if now.duration_since(self.calm_since) >= RATE_UP_AFTER && self.bitrate < self.max {
            self.calm_since = now;
            self.bitrate = (self.bitrate / 100 * 115).min(self.max);
            self.steps += 1;
            return Some(self.bitrate);
        }
        None
    }
}

/// When the viewer is behind, how long the host waits for a confirmation
/// before skipping this picture (the next one is newer anyway).
const BEHIND_WAIT: Duration = Duration::from_millis(20);
const BEHIND_STEP: Duration = Duration::from_millis(2);

/// How often the video timing summary is written to the log.
const SUMMARY_EVERY: Duration = Duration::from_secs(5);

/// How often one short line about the picture goes into the usual log.
const MINUTE: Duration = Duration::from_secs(60);

/// What that line says, from the summaries of one minute.
#[derive(Default)]
struct Minute {
    since: Option<Instant>,
    pictures: u32,
    /// Changes so small that they went out exact, not as video.
    small: u32,
    round_trip: Option<f32>,
    skipped: u32,
    /// Waiting on the way (ms): the average, summed, and the longest.
    waiting: f32,
    waiting_most: f32,
    summaries: u32,
    /// Bits per second that got through, at best.
    delivered: f64,
    /// Part of the time at 60 pictures a second.
    fast: u32,
    cpu: rdpv_media::cpu::CpuMeter,
}

impl Minute {
    fn add(&mut self, s: &Stats, fast: bool) {
        if self.since.is_none() {
            self.cpu.take();
        }
        let since = *self.since.get_or_insert_with(Instant::now);
        self.pictures += s.sent;
        self.small += s.direct;
        self.round_trip = s.round_trip.or(self.round_trip);
        self.skipped += s.waits;
        let waiting = s.queue_sum / s.queue_checks.max(1) as f32;
        self.waiting += waiting;
        self.waiting_most = self.waiting_most.max(waiting);
        self.summaries += 1;
        self.fast += u32::from(fast);
        self.delivered =
            (self.delivered).max(s.delivered_sum / f64::from(s.delivered_checks.max(1)));
        if since.elapsed() < MINUTE {
            return;
        }
        self.write();
        self.since = Some(Instant::now());
        self.pictures = 0;
        self.small = 0;
        self.skipped = 0;
        self.waiting = 0.0;
        self.waiting_most = 0.0;
        self.summaries = 0;
        self.delivered = 0.0;
        self.fast = 0;
    }

    /// Not for a time in which hardly anything moved.
    fn write(&mut self) {
        if let Some(since) = self.since.filter(|_| self.pictures > 60) {
            tracing::info!("{}", self.line(since.elapsed()));
        }
    }

    fn line(&mut self, took: Duration) -> String {
        let n = self.summaries.max(1);
        format!(
            "video, last {:.0} s: {:.0} pictures/s ({}% of the time up to 60) and {} small changes, {} skipped, round trip {} ms, waited on the way {:.0} ms (worst 5 s: {:.0} ms), up to {:.0} Mbit/s got through, processor: {}",
            took.as_secs_f64(),
            f64::from(self.pictures) / took.as_secs_f64().max(1.0),
            self.fast * 100 / n,
            self.small,
            self.skipped,
            self.round_trip
                .map_or_else(|| "?".to_owned(), |ms| format!("{ms:.0}")),
            self.waiting / n as f32,
            self.waiting_most,
            self.delivered / 1e6,
            self.cpu.take(),
        )
    }
}

/// The last part of a session that ends within the minute.
impl Drop for Minute {
    fn drop(&mut self) {
        self.write();
    }
}

/// Counts for the video timing summary (one line every [`SUMMARY_EVERY`], in
/// the detailed log only).
#[derive(Default)]
struct Stats {
    since: Option<Instant>,
    pictures: u32,
    sent: u32,
    bytes: u64,
    encode: Duration,
    encode_max: Duration,
    /// Part of `encode`: turning the picture into the encoder's colours.
    convert: Duration,
    waits: u32,
    area: u64,
    grab: Duration,
    grab_max: Duration,
    grabs: u32,
    /// Average round trip (sent until the viewer confirmed), in ms.
    round_trip: Option<f32>,
    /// Bits per second the encoder aimed for at the end.
    kbps: u32,
    /// Rate changes in this period.
    rate_steps: u32,
    /// Time pictures waited on the way (ms), summed per look.
    queue_sum: f32,
    queue_checks: u32,
    /// Bits per second that got through, summed per look.
    delivered_sum: f64,
    delivered_checks: u32,
    /// Finding what changed since the last picture.
    compare: Duration,
    compares: u32,
    /// Handing the encoded picture to the network side.
    send: Duration,
    /// Exact copies: batches for still parts, their squares and bytes, and
    /// small changes that went out exact at once.
    sharp: u32,
    sharp_tiles: usize,
    sharp_bytes: usize,
    direct: u32,
    /// Pictures whose colours the read-ahead helper had made already.
    colours_ahead: u32,
    /// Pictures that went from the screen to the encoder inside the graphics
    /// chip.
    on_chip: u32,
    /// Rounds that found the same picture as before.
    same: u32,
    /// Where the rest of the time went: waiting for a new picture, waiting
    /// for the viewer's confirmation, and resting until the next round.
    wait_read: Duration,
    wait_viewer: Duration,
    rest: Duration,
    /// The screen's own picture count when this period began.
    screen: u32,
    minute: Minute,
}

impl Stats {
    fn note(&mut self, width: u16, height: u16, fast: bool) {
        if self.since.is_none() {
            self.screen = SCREEN_PICTURES.load(Relaxed);
        }
        let since = *self.since.get_or_insert_with(Instant::now);
        if since.elapsed() < SUMMARY_EVERY {
            return;
        }
        if self.pictures > 0 || self.waits > 0 || self.sharp > 0 || self.direct > 0 {
            let secs = since.elapsed().as_secs_f64();
            let whole = u64::from(width) * u64::from(height);
            tracing::debug!(
                "video host: {:.1} pictures/s encoded, {:.1}/s sent, screen read avg {} ms (max {} ms), encode avg {} ms (max {} ms, colours avg {} ms), round trip avg {} ms, {} KB/s, aiming for {} kbit/s ({} changes), skipped {} pictures waiting for the viewer, changed area avg {}%, pictures waited on the way avg {} ms, {} kbit/s got through, comparing avg {} ms, sending avg {} ms, exact copies: {} batches ({} squares, {} KB) and {} small changes, colours made ahead for {} pictures, {} pictures stayed on the graphics chip, the screen showed {:.1} new pictures/s, same picture again {} times, per second: {} ms waiting for a new picture, {} ms for the viewer, {} ms resting, up to {} pictures/s",
                f64::from(self.pictures) / secs,
                f64::from(self.sent) / secs,
                self.grab.as_millis() / u128::from(self.grabs.max(1)),
                self.grab_max.as_millis(),
                self.encode.as_millis() / u128::from(self.pictures.max(1)),
                self.encode_max.as_millis(),
                self.convert.as_millis() / u128::from(self.pictures.max(1)),
                self.round_trip.map_or_else(|| "?".to_owned(), |ms| format!("{ms:.0}")),
                (self.bytes as f64 / 1024.0 / secs).round(),
                self.kbps,
                self.rate_steps,
                self.waits,
                self.area * 100 / (whole.max(1) * u64::from(self.sent.max(1))),
                if self.queue_checks == 0 {
                    "?".to_owned()
                } else {
                    format!("{:.0}", self.queue_sum / self.queue_checks as f32)
                },
                if self.delivered_checks == 0 {
                    "?".to_owned()
                } else {
                    format!(
                        "{:.0}",
                        self.delivered_sum / f64::from(self.delivered_checks) / 1000.0
                    )
                },
                self.compare.as_millis() / u128::from(self.compares.max(1)),
                self.send.as_millis() / u128::from(self.sent.max(1)),
                self.sharp,
                self.sharp_tiles,
                self.sharp_bytes / 1024,
                self.direct,
                self.colours_ahead,
                self.on_chip,
                f64::from(SCREEN_PICTURES.load(Relaxed).wrapping_sub(self.screen)) / secs,
                self.same,
                (self.wait_read.as_secs_f64() * 1000.0 / secs).round(),
                (self.wait_viewer.as_secs_f64() * 1000.0 / secs).round(),
                (self.rest.as_secs_f64() * 1000.0 / secs).round(),
                if fast { 60 } else { 30 },
            );
            let mut minute = std::mem::take(&mut self.minute);
            minute.add(self, fast);
            self.minute = minute;
        }
        *self = Self {
            since: Some(Instant::now()),
            screen: SCREEN_PICTURES.load(Relaxed),
            kbps: self.kbps,
            minute: std::mem::take(&mut self.minute),
            ..Self::default()
        };
    }
}

/// The capture thread's side: one per session.
pub(crate) struct VideoSender {
    link: VideoLink,
    encoder: Option<rdpv_media::VideoEncoder>,
    /// This capture thread's turn (see `Link::generation`).
    generation: u64,
    /// The surface this thread last sent to (a copy of the shared one).
    surface: Option<(u16, u16, u16)>,
    /// The encoder could not be used: stay on the usual pictures.
    failed: bool,
    /// Video stopped after the viewer had cleared its picture for it: the
    /// usual pictures must start with the whole screen (see `capture_loop`).
    fell_back: bool,
    /// The newest picture still owed to the viewer, and how often it was tried.
    pending: Option<(Shot, u32)>,
    /// The last picture given to the encoder (to find what changed, and to
    /// give again when the encoder still holds pictures).
    last: Option<Shot>,
    /// Pictures can't go from the screen to the encoder inside the graphics
    /// chip on this computer: they come through memory.
    chip_way: ChipWay,
    /// What the viewer has of the screen, square by square.
    tiles: Tiles,
    /// When a picture last went out as H.264.
    video_at: Option<Instant>,
    /// The next picture for [`Self::send`] in the encoder's colours, when
    /// the read-ahead helper made them.
    colours: Option<Colours>,
    /// Pictures given to the encoder that have not come out yet.
    outstanding: u32,
    /// When the whole picture was last repainted on the viewer.
    last_whole: Instant,
    stats: Stats,
    /// Bits per second for the line (made with the first encoder).
    rate: Option<RateControl>,
    /// What the confirmations say about the way to the viewer.
    watch: LineWatch,
    /// How fast the viewer confirms, for [`pictures_on_the_way`].
    speed: PictureRate,
    /// 30 or 60 pictures a second.
    beat: Beat,
    /// Waiting for the viewer in the current [`Self::send`].
    waited: Duration,
    started: Instant,
    /// Never 60 pictures a second, and fewer when the one in control has
    /// trouble.
    watches: bool,
    judge: Judge,
    around: Around,
    /// What [`Around::speeds`] says about this viewer.
    past: Past,
    /// (For the log.)
    gives_way: bool,
    /// The connection had video before: it begins again with a new surface.
    restarts: bool,
}

impl VideoSender {
    /// `watches`: for a viewer that only watches, never more than 30 pictures
    /// a second.
    pub(crate) fn new(link: VideoLink, watches: bool, around: Around) -> Self {
        let (generation, restarts) = link
            .0
            .lock()
            .map(|mut l| {
                l.generation += 1;
                // The screen got another size. What the viewer confirmed while
                // the session changed over is lost: waiting for it would hold
                // back every picture from now on.
                let restarts = l.surface.is_some();
                if restarts {
                    l.pace = Pace::default();
                    l.batches = Batches::default();
                }
                (l.generation, restarts)
            })
            .unwrap_or_default();
        let past = around.speeds.of(&around.device);
        Self {
            link,
            generation,
            encoder: None,
            surface: None,
            failed: false,
            fell_back: false,
            pending: None,
            last: None,
            chip_way: ChipWay::default(),
            tiles: Tiles::new(0, 0, Instant::now()),
            video_at: None,
            colours: None,
            outstanding: 0,
            last_whole: Instant::now(),
            stats: Stats::default(),
            rate: None,
            watch: LineWatch::default(),
            speed: PictureRate::default(),
            beat: Beat::new(Instant::now(), SCREEN_PICTURES.load(Relaxed), past),
            past,
            waited: Duration::ZERO,
            started: Instant::now(),
            watches,
            judge: Judge::new(around.give_way.clone(), Instant::now()),
            around,
            gives_way: false,
            restarts,
        }
    }

    /// True while pictures go to the viewer as video.
    pub(crate) fn active(&self) -> bool {
        !self.failed && self.surface.is_some()
    }

    /// How long reading the screen took (for the timing summary).
    pub(crate) fn note_grab(&mut self, took: Duration) {
        if self.active() {
            self.stats.grabs += 1;
            self.stats.grab += took;
            self.stats.grab_max = self.stats.grab_max.max(took);
        }
    }

    /// True while a video plays: then the next picture is almost surely
    /// encoded, and the read-ahead helper makes its colours too. On a quiet
    /// screen that would be work for nothing.
    pub(crate) fn wants_colours(&self) -> bool {
        self.active() && self.video_plays()
    }

    /// True when the next pictures may stay on the graphics chip.
    pub(crate) fn wants_chip(&self) -> bool {
        self.active() && !self.chip_way.refused
    }

    fn video_plays(&self) -> bool {
        self.video_at
            .is_some_and(|at| at.elapsed() < Duration::from_millis(500))
    }

    /// A picture came from the read-ahead helper after waiting `waited` for
    /// it. `colours`: the same picture in the encoder's colours, for the
    /// [`Self::send`] that follows.
    pub(crate) fn note_read_ahead(&mut self, waited: Duration, colours: Option<Colours>) {
        self.stats.wait_read += waited;
        self.colours = colours;
    }

    /// Shortest time between two pictures now.
    pub(crate) fn interval(&mut self) -> Duration {
        if self.watches {
            let gives_way = self.around.give_way.now(Instant::now())
                && self.around.give_way.somebody_is_in_control();
            if gives_way != self.gives_way {
                self.gives_way = gives_way;
                tracing::info!(
                    "video: {}",
                    if gives_way {
                        "10 pictures a second for now, the one in control comes first"
                    } else {
                        "back to 30 pictures a second"
                    }
                );
            }
            if gives_way {
                return SPARING;
            }
        }
        self.beat.interval()
    }

    /// How long the capture thread rested before the next round.
    pub(crate) fn note_rest(&mut self, rest: Duration) {
        self.stats.rest += rest;
        self.beat.note_idle(rest);
    }

    /// True once after video stopped: the viewer needs the whole screen again.
    pub(crate) fn take_fell_back(&mut self) -> bool {
        std::mem::take(&mut self.fell_back)
    }

    /// The newest picture the viewer has not had yet, if any.
    pub(crate) fn take_pending(&mut self) -> Option<(Shot, u32)> {
        self.pending.take()
    }

    /// Called when the screen did not change: gives the last picture to the
    /// encoder again when it still holds pictures (so the last movement is not
    /// left one step behind) or when the regular whole repaint is due.
    /// Returns a picture for the usual path when video stopped meanwhile.
    pub(crate) fn idle(&mut self) -> Option<Frame> {
        if self.failed || self.surface.is_none() {
            return None;
        }
        // The viewer closed its side of video while the screen was still.
        if self
            .link
            .0
            .lock()
            .is_ok_and(|l| l.generation == self.generation && (!l.ready || l.surface.is_none()))
        {
            self.surface = None;
            return self.last.take().and_then(Shot::into_frame);
        }
        let due = self.outstanding > 0 || self.repaint_due();
        if !due {
            return None;
        }
        let last = self.last.clone()?;
        match self.send(last, 0) {
            Sent::NotVideo(frame) => Some(frame),
            Sent::Video | Sent::Later => None,
        }
    }

    /// The squares of `shot` that differ from the last picture given to the
    /// encoder.
    fn changed(&mut self, shot: &Shot) -> Vec<usize> {
        let Some(last) = self.last.as_ref().filter(|l| l.size() == shot.size()) else {
            return self.tiles.all();
        };
        match (last, shot) {
            (Shot::Memory(a), Shot::Memory(b)) => return self.tiles.changed(&a.bgra, &b.bgra),
            (Shot::Chip(a), Shot::Chip(b)) if Arc::ptr_eq(a.chip(), b.chip()) => {
                match b.changed_since(a) {
                    Ok(changed) => return changed,
                    Err(e) => {
                        tracing::info!(error = %e, "video: the graphics chip could not compare; pictures come through memory");
                        self.chip_way.refuse(Instant::now());
                    }
                }
            }
            // One came through memory, or from a chip opened anew.
            _ => {
                if let (Some(a), Some(b)) = (last.clone().into_frame(), shot.clone().into_frame()) {
                    return self.tiles.changed(&a.bgra, &b.bgra);
                }
            }
        }
        self.tiles.all()
    }

    /// Encodes `shot`, which stays on the graphics chip when both ends can do
    /// that. If they can't (any more), it goes through memory, now and from
    /// then on. `None`: the picture is lost, the next one will do.
    fn encode(
        &mut self,
        shot: Shot,
        colours: Option<&Colours>,
        mut key_frame: bool,
    ) -> Option<(Shot, Result<rdpv_media::Encoded, rdpv_media::MediaError>)> {
        let Some(encoder) = self.encoder.as_mut() else {
            return Some((shot, Err(rdpv_media::MediaError::Unavailable)));
        };
        if let (Shot::Chip(picture), false) = (&shot, self.chip_way.refused) {
            let there = |e: &rdpv_media::VideoEncoder| {
                e.chip().is_some_and(|c| Arc::ptr_eq(c, picture.chip()))
            };
            let mut ready = Ok(());
            if !there(encoder) {
                ready = encoder.move_to_chip(picture.chip());
                if ready.is_ok() {
                    tracing::info!("video: pictures stay on the graphics chip");
                    // What the old one held is lost; this picture has it all.
                    self.outstanding = 0;
                    key_frame = true;
                }
            }
            match ready.and_then(|()| encoder.encode_on_chip(picture, key_frame)) {
                Ok(encoded) => {
                    self.stats.on_chip += 1;
                    self.chip_way.worked();
                    return Some((shot, Ok(encoded)));
                }
                Err(e) => {
                    tracing::info!(error = %e, "video: pictures can't stay on the graphics chip; they come through memory");
                    self.chip_way.refuse(Instant::now());
                }
            }
        }
        let shot = Shot::Memory(shot.into_frame()?);
        let Shot::Memory(frame) = &shot else {
            return None;
        };
        let from_memory = |encoder: &mut rdpv_media::VideoEncoder, key_frame| match colours {
            Some(c) => encoder.encode_colours(&c.nv12, key_frame),
            None => encoder.encode(&frame.bgra, key_frame),
        };
        let mut encoded = None;
        if !(self.chip_way.refused && encoder.chip().is_some()) {
            encoded = Some(from_memory(encoder, key_frame));
        }
        // An encoder that was fed on the chip starts again the usual way.
        if encoder.chip().is_some() && !matches!(encoded, Some(Ok(_))) {
            self.chip_way.refuse(Instant::now());
            self.outstanding = 0;
            encoded = Some(
                encoder
                    .leave_chip()
                    .and_then(|()| from_memory(encoder, true)),
            );
        }
        encoded.map(|e| (shot, e))
    }

    /// Sends `shot` as video when the viewer and this computer can.
    /// `tries` counts earlier attempts at the same picture.
    pub(crate) fn send(&mut self, shot: Shot, tries: u32) -> Sent {
        self.waited = Duration::ZERO;
        let began = Instant::now();
        if self.chip_way.try_again(began) {
            tracing::info!("video: trying again to keep pictures on the graphics chip");
        }
        let sent = self.send_now(shot, tries);
        let now = Instant::now();
        if matches!(sent, Sent::Video) {
            let work = now.duration_since(began).saturating_sub(self.waited);
            self.beat.note_picture(work);
            self.judge.picture(work);
            if let Some(rate) = self.rate.as_mut() {
                rate.note_work(work.as_secs_f32() * 1000.0);
            }
        }
        if !self.watches {
            self.judge.look(now);
        } else if self.around.give_way.somebody_is_in_control() {
            // 30 at most beside the one in control.
            if self.beat.fast() {
                self.beat.rest(now);
                tracing::info!("video: back to 30 pictures a second, another device is in control");
            }
            return sent;
        }
        if let Some(change) = self.beat.look(now, SCREEN_PICTURES.load(Relaxed)) {
            tracing::info!("video: {}", change.text());
        }
        let past = self.beat.past();
        if past != self.past {
            self.past = past;
            self.around.speeds.note(&self.around.device, past);
        }
        if let Some(why) = self.beat.why_not_60(now) {
            tracing::info!("video: {why}");
        }
        sent
    }

    fn send_now(&mut self, shot: Shot, tries: u32) -> Sent {
        // This picture is newer than one still owed to the viewer.
        self.pending = None;
        // Only ever for this one picture.
        let colours = self.colours.take().filter(|c| c.size == shot.size());
        if self.failed {
            return Sent::not_video(shot);
        }
        let (server, events) = match self.link.0.lock() {
            // A newer capture thread took over: this one is about to end.
            Ok(l) if l.generation != self.generation => return Sent::Later,
            Ok(l) if l.ready => match (&l.server, &l.events) {
                (Some(s), Some(e)) => {
                    self.surface = l.surface;
                    (Arc::clone(s), e.clone())
                }
                _ => return Sent::not_video(shot),
            },
            _ => {
                self.surface = None;
                return Sent::not_video(shot);
            }
        };
        let (width, height) = shot.size();
        let needs_surface =
            self.restarts || self.surface.map(|(_, w, h)| (w, h)) != Some((width, height));
        if needs_surface || !self.tiles.fits(width, height) {
            self.tiles = Tiles::new(width, height, Instant::now());
        }
        let whole_due = needs_surface || self.repaint_due();
        // What changed since the last picture given to the encoder.
        let comparing = Instant::now();
        let changed = self.changed(&shot);
        self.stats.compare += comparing.elapsed();
        self.stats.compares += 1;
        if changed.is_empty() && self.outstanding == 0 && !whole_due {
            // Nothing changed and nothing is owed to the viewer.
            self.stats.same += 1;
            return Sent::Video;
        }

        // 1. The viewer confirmed H.264 and keeps up.
        let round_trip = {
            let Ok(mut gfx) = server.lock() else {
                return Sent::not_video(shot);
            };
            if !gfx.is_ready() || !gfx.supports_avc420() {
                return Sent::not_video(shot);
            }
            let line = self.rate.as_ref().and_then(RateControl::line_round_trip);
            let now = Instant::now();
            if self.watch.due(now) {
                let (round_trips, delivered) = self
                    .link
                    .0
                    .lock()
                    .map(|mut l| {
                        (
                            std::mem::take(&mut l.pace.round_trips),
                            std::mem::take(&mut l.pace.delivered),
                        )
                    })
                    .unwrap_or_default();
                self.speed.note(now, round_trips.len());
                if let Some(state) = self.watch.update(now, &round_trips, delivered) {
                    if let Some(q) = state.queue_ms {
                        self.beat.note_waiting(q);
                        self.stats.queue_sum += q;
                        self.stats.queue_checks += 1;
                    }
                    if let Some(rate) = self.rate.as_mut() {
                        rate.note_delivered(state.delivered_bps);
                    }
                    self.stats.delivered_sum += state.delivered_bps;
                    self.stats.delivered_checks += 1;
                }
            }
            // Exact copies on their way don't take a picture's place.
            let copies = self.link.0.lock().is_ok_and(|mut l| {
                l.line_ms = line;
                l.batches.busy(now)
            });
            let most = pictures_on_the_way(line, self.speed.per_second(), self.beat.interval());
            gfx.set_max_frames_in_flight(most + u32::from(copies));
            // (A new surface forgets what is on its way.)
            if !needs_surface && gfx.should_backpressure() {
                // Give the confirmation a moment (without holding the
                // pipeline: the network side needs it to take the reply).
                drop(gfx);
                let waiting = Instant::now();
                let caught_up = loop {
                    std::thread::sleep(BEHIND_STEP);
                    match server.lock() {
                        Ok(g) if !g.should_backpressure() => break true,
                        Ok(_) if waiting.elapsed() < BEHIND_WAIT => {}
                        _ => break false,
                    }
                };
                self.waited = waiting.elapsed();
                self.stats.wait_viewer += self.waited;
                if !caught_up {
                    self.stats.waits += 1;
                    self.beat.note_skipped();
                    self.judge.skipped();
                    if let Some(rate) = self.rate.as_mut() {
                        rate.note_skipped();
                        self.apply_rate(None);
                    }
                    self.pending = Some((shot, tries));
                    return Sent::Later;
                }
                None
            } else {
                gfx.qoe_snapshot()
                    .filter(|q| q.total_rtt_samples > 0)
                    .map(|q| q.avg_rtt_ms)
            }
        };
        self.apply_rate(round_trip);

        // A small change (typing, a menu item) goes out exact right away.
        if !needs_surface
            && self.outstanding == 0
            && (1..=sharp::DIRECT_TILES).contains(&changed.len())
            && self.send_direct(&shot, &changed, &server, &events)
        {
            self.stats.note(width, height, self.beat.fast());
            if let Some(old) = self.last.replace(shot) {
                old.recycle();
            }
            return Sent::Video;
        }

        // 2. An encoder for this size (before anything is shown on the
        //    viewer, so a computer without one never shows an empty picture).
        let mut key_frame = needs_surface;
        if self.encoder.as_ref().map(rdpv_media::VideoEncoder::size) != Some((width, height)) {
            self.encoder = None;
            self.outstanding = 0;
            match rdpv_media::VideoEncoder::open(width, height) {
                Ok(mut e) => {
                    let (min, max) = (
                        rdpv_media::min_bitrate(),
                        rdpv_media::max_bitrate(width, height),
                    );
                    match self.rate.as_mut() {
                        // A new size keeps what was learned about the line.
                        Some(rate) => {
                            rate.set_bounds(min, max);
                            let _ = e.set_bitrate(rate.bitrate());
                        }
                        None => {
                            self.rate =
                                Some(RateControl::new(e.bitrate(), min, max, Instant::now()));
                        }
                    }
                    self.stats.kbps = e.bitrate() / 1000;
                    tracing::info!(
                        encoder = e.name(),
                        graphics_chip = e.hardware(),
                        width,
                        height,
                        "video: sending pictures as video"
                    );
                    self.encoder = Some(e);
                    key_frame = true;
                }
                Err(e) => {
                    self.give_up(&server, &events, &e.to_string());
                    return Sent::not_video(shot);
                }
            }
        }

        // 3. Encode first (without holding the pipeline: the network side
        //    needs it). Nothing has been shown on the viewer for a new surface
        //    yet: if the encoder fails on its first picture, the viewer never
        //    clears its picture for video.
        let encode_started = Instant::now();
        let Some((shot, encoded)) = self.encode(shot, colours.as_ref(), key_frame) else {
            return Sent::Later;
        };
        let encoded = match encoded {
            Ok(e) => e,
            Err(e) => {
                self.give_up(&server, &events, &e.to_string());
                return Sent::not_video(shot);
            }
        };
        let took = encode_started.elapsed();
        self.stats.pictures += 1;
        self.stats.encode += took;
        self.stats.encode_max = self.stats.encode_max.max(took);
        self.stats.convert += colours.as_ref().map_or(encoded.convert, |c| c.took);
        self.stats.colours_ahead += u32::from(colours.is_some());
        drop(colours);
        self.tiles.encoded(&changed, Instant::now());
        self.outstanding = (self.outstanding + 1).saturating_sub(encoded.pictures);
        if encoded.h264.is_empty() {
            let copy = match &shot {
                Shot::Memory(frame) => Shot::Memory(frame.reuse_copy()),
                Shot::Chip(picture) => Shot::Chip(picture.clone()),
            };
            if let Some(old) = self.last.replace(copy) {
                old.recycle();
            }
            // Still encoding: offer the picture again shortly so what the
            // encoder holds comes out.
            if tries < MAX_PENDING_TRIES {
                self.pending = Some((shot, tries + 1));
                return Sent::Later;
            }
            // The encoder keeps everything to itself. Fed through memory it
            // may still work; otherwise it is not usable.
            if let Some(encoder) = self.encoder.as_mut().filter(|e| e.chip().is_some()) {
                self.chip_way.refuse(Instant::now());
                self.outstanding = 0;
                if encoder.leave_chip().is_ok() {
                    tracing::info!(
                        "video: no pictures from the graphics chip's own; they come through memory"
                    );
                    self.pending = Some((shot, 0));
                    return Sent::Later;
                }
            }
            self.give_up(&server, &events, "encoder gives no pictures");
            return Sent::not_video(shot);
        }

        // 4. The surface the pictures go to (first picture or a new size).
        if needs_surface {
            let Ok(mut gfx) = server.lock() else {
                return Sent::not_video(shot);
            };
            if self.surface.is_some() {
                // Removes the old surface and tells the viewer the new size.
                gfx.resize(width, height);
            }
            let Some(id) = gfx.create_surface(width, height) else {
                drop(gfx);
                self.give_up(&server, &events, "no surface");
                return Sent::not_video(shot);
            };
            gfx.map_surface_to_output(id, 0, 0);
            self.set_surface(Some((id, width, height)));
            self.restarts = false;
        }

        // 5. Send it, repainting on the viewer only what changed in the last
        //    few pictures (or everything, regularly).
        let Some((surface, _, _)) = self.surface else {
            return Sent::not_video(shot);
        };
        let areas = if needs_surface {
            vec![ExclusiveRectangle {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            }]
        } else {
            self.tiles.video_regions(whole_due)
        };
        let ms = self.timestamp();
        let sending = Instant::now();
        let messages = {
            let Ok(mut gfx) = server.lock() else {
                return Sent::not_video(shot);
            };
            let regions = sharp::avc_regions(&areas, QP, QUALITY);
            let Some(frame_id) = gfx.send_avc420_frame(surface, &encoded.h264, &regions, ms) else {
                drop(gfx);
                self.give_up(&server, &events, "picture refused");
                return Sent::not_video(shot);
            };
            if let Ok(mut l) = self.link.0.lock() {
                l.pace.sent(frame_id, Instant::now(), encoded.h264.len());
            }
            if let Some(q) = gfx.qoe_snapshot() {
                if q.total_rtt_samples > 0 {
                    self.stats.round_trip = Some(q.avg_rtt_ms);
                }
            }
            drain(&mut gfx)
        };
        if messages.is_some_and(|m| send_messages(&events, m)) {
            if whole_due {
                self.last_whole = Instant::now();
            }
            self.stats.send += sending.elapsed();
            self.stats.sent += 1;
            self.stats.bytes += encoded.h264.len() as u64;
            if let Some(rate) = self.rate.as_mut() {
                rate.note_sent(encoded.h264.len());
            }
            self.tiles.painted_by_video(&areas);
            self.video_at = Some(Instant::now());
            self.stats.area += areas
                .iter()
                .map(|a| u64::from(a.right - a.left) * u64::from(a.bottom - a.top))
                .sum::<u64>();
            self.stats.note(width, height, self.beat.fast());
            if let Some(old) = self.last.replace(shot) {
                old.recycle();
            }
            Sent::Video
        } else {
            self.give_up(&server, &events, "picture not sent");
            Sent::not_video(shot)
        }
    }

    fn timestamp(&self) -> u32 {
        u32::try_from(self.started.elapsed().as_millis() % 0x8000_0000).unwrap_or(0)
    }

    /// The regular repaint is due, and there is something to repaint.
    fn repaint_due(&self) -> bool {
        self.last_whole.elapsed() >= WHOLE_REPAINT_EVERY && self.tiles.any_soft()
    }

    /// Sends the few `changed` squares as exact copies instead of video.
    /// False when they are too big for that (or the pipeline is busy).
    fn send_direct(
        &mut self,
        shot: &Shot,
        changed: &[usize],
        server: &GfxServerHandle,
        events: &UnboundedSender<ServerEvent>,
    ) -> bool {
        let limit = self
            .link
            .0
            .lock()
            .map_or(0, |l| l.batches.limit(true))
            .min(sharp::DIRECT_BYTES);
        let copies = self.tiles.copies(changed.iter().copied(), shot, limit);
        let bytes: usize = copies.iter().map(|c| c.data.len()).sum();
        if copies.len() < changed.len() || bytes > limit {
            return false;
        }
        let Some(frame_id) = self.send_copies(copies, server, events) else {
            return false;
        };
        if let Ok(mut l) = self.link.0.lock() {
            l.pace.sent(frame_id, Instant::now(), bytes);
        }
        if let Some(rate) = self.rate.as_mut() {
            rate.note_sent(bytes);
        }
        self.stats.direct += 1;
        self.stats.bytes += bytes as u64;
        true
    }

    /// Sends the next exact copies of parts that stopped moving, if any and if
    /// the line has room. Called after each round of [`Self::send`].
    pub(crate) fn sharpen(&mut self) {
        let Some(last) = self.last.take() else {
            return;
        };
        self.sharpen_from(&last);
        self.last = Some(last);
    }

    fn sharpen_from(&mut self, last: &Shot) {
        let now = Instant::now();
        let (width, height) = last.size();
        if !self.active() || !self.tiles.fits(width, height) {
            return;
        }
        let empty = self.outstanding == 0;
        if self.tiles.still(now, empty).next().is_none() {
            return;
        }
        let video_plays = self.video_plays();
        let (server, events, limit) = match self.link.0.lock() {
            Ok(l) if l.ready && l.generation == self.generation && !l.batches.busy(now) => {
                match (&l.server, &l.events) {
                    (Some(s), Some(e)) => (Arc::clone(s), e.clone(), l.batches.limit(video_plays)),
                    _ => return,
                }
            }
            _ => return,
        };
        let copies = self.tiles.copies(self.tiles.still(now, empty), last, limit);
        let (squares, bytes) = (
            copies.len(),
            copies.iter().map(|c| c.data.len()).sum::<usize>(),
        );
        let Some(frame_id) = self.send_copies(copies, &server, &events) else {
            return;
        };
        if let Ok(mut l) = self.link.0.lock() {
            l.batches.sent(frame_id, now);
        }
        self.stats.sharp += 1;
        self.stats.sharp_tiles += squares;
        self.stats.sharp_bytes += bytes;
        self.stats.note(width, height, self.beat.fast());
    }

    /// Sends exact copies as one picture and notes that the viewer has them.
    /// `None` when the pipeline did not take them.
    fn send_copies(
        &mut self,
        copies: Vec<sharp::Copy>,
        server: &GfxServerHandle,
        events: &UnboundedSender<ServerEvent>,
    ) -> Option<u32> {
        let (surface, _, _) = self.surface?;
        let ms = self.timestamp();
        let tiles: Vec<usize> = copies.iter().map(|c| c.tile).collect();
        let bitmaps = copies.into_iter().map(|c| (c.area, c.data)).collect();
        let (frame_id, messages) = {
            let mut gfx = server.lock().ok()?;
            let id = gfx.try_send_planar_regions(surface, bitmaps, ms).ok()?;
            (id, drain(&mut gfx)?)
        };
        if !send_messages(events, messages) {
            return None;
        }
        self.tiles.sharpened(tiles);
        Some(frame_id)
    }

    /// Lets [`RateControl`] look at the line and gives a new rate to the
    /// encoder.
    fn apply_rate(&mut self, round_trip: Option<f32>) {
        let Some(rate) = self.rate.as_mut() else {
            return;
        };
        let (now, before) = (Instant::now(), rate.bitrate());
        let Some(bitrate) = rate.update(now, round_trip) else {
            return;
        };
        // At 60 pictures a second, fewer pictures come before less sharp ones.
        if bitrate < before && self.beat.give_way(now) {
            rate.keep(before);
            tracing::info!("video: {}", Change::ViewerBehind.text());
            return;
        }
        self.stats.rate_steps += 1;
        if let Some(encoder) = self.encoder.as_mut() {
            if !encoder.set_bitrate(bitrate) && rate.steps == 1 {
                tracing::info!("video: this encoder keeps its starting rate");
            }
            self.stats.kbps = encoder.bitrate() / 1000;
        }
    }

    fn set_surface(&mut self, surface: Option<(u16, u16, u16)>) {
        self.surface = surface;
        if let Ok(mut l) = self.link.0.lock() {
            l.surface = surface;
        }
    }

    /// Stops video for this session: the surface is removed from the viewer
    /// and the usual pictures take over.
    fn give_up(
        &mut self,
        server: &GfxServerHandle,
        events: &UnboundedSender<ServerEvent>,
        why: &str,
    ) {
        tracing::info!(
            reason = why,
            "video: not available, using the usual pictures"
        );
        self.failed = true;
        self.encoder = None;
        self.pending = None;
        self.outstanding = 0;
        if let Some((id, _, _)) = self.surface {
            // The viewer cleared its picture for video: it needs the whole
            // screen again.
            self.fell_back = true;
            self.set_surface(None);
            if let Ok(mut gfx) = server.lock() {
                gfx.delete_surface(id);
                if let Some(m) = drain(&mut gfx) {
                    send_messages(events, m);
                }
            }
        }
    }
}

/// The pipeline's queued messages, ready for the network.
fn drain(gfx: &mut GraphicsPipelineServer) -> Option<Vec<ironrdp_svc::SvcMessage>> {
    let channel = gfx.channel_id()?;
    ironrdp_dvc::encode_dvc_messages(channel, gfx.drain_output(), ChannelFlags::SHOW_PROTOCOL).ok()
}

fn send_messages(
    events: &UnboundedSender<ServerEvent>,
    messages: Vec<ironrdp_svc::SvcMessage>,
) -> bool {
    events
        .send(ServerEvent::Egfx(EgfxServerMessage::SendMessages {
            messages,
        }))
        .is_ok()
}

/// True when this computer has an H.264 encoder (checked once per host start).
pub(crate) fn available() -> bool {
    let list = rdpv_media::encoders();
    for e in &list {
        tracing::info!(encoder = %e.name, graphics_chip = e.hardware, "video: encoder found");
    }
    !list.is_empty()
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn at_60_a_second_more_pictures_cover_the_same_round_trip() {
        let fast = Duration::from_millis(16);
        assert_eq!(in_flight_for(None, fast), 2 * MIN_IN_FLIGHT);
        assert_eq!(in_flight_for(Some(1.0), fast), 6);
        assert_eq!(in_flight_for(Some(33.0), USUAL), 3);
        assert_eq!(in_flight_for(Some(33.0), fast), 6);
        assert_eq!(pictures_on_the_way(Some(100.0), Some(55.0), fast), 12);
        // Never a longer queue, in time, than at 30.
        for line in [1.0, 20.0, 60.0, 150.0] {
            let (at_60, at_30) = (
                in_flight_for(Some(line), fast) * 16,
                in_flight_for(Some(line), USUAL) * 33,
            );
            assert!(at_60 <= at_30, "{line}");
        }
    }

    #[test]
    fn the_pictures_on_the_way_cover_the_round_trip() {
        assert_eq!(in_flight_for(None, USUAL), MIN_IN_FLIGHT);
        // A local line: the least.
        assert_eq!(in_flight_for(Some(20.0), USUAL), MIN_IN_FLIGHT);
        // 160 ms over the internet: 5 pictures' time plus 2.
        assert_eq!(in_flight_for(Some(160.0), USUAL), 7);
        // Very long round trips stop at the most.
        assert_eq!(in_flight_for(Some(2000.0), USUAL), MAX_IN_FLIGHT);
    }

    /// A viewer and line that can carry `most_per_second`, where one picture
    /// takes `own_ms` from sending to confirmation when nothing waits.
    /// Runs the rule for 20 s; gives the window and pictures a second.
    fn run_the_rule(line_ms: f32, own_ms: f32, most_per_second: f32) -> (u32, f32) {
        let mut speed = PictureRate::default();
        let start = Instant::now();
        let mut window = pictures_on_the_way(Some(line_ms), None, USUAL);
        let mut rate = 0.0;
        let mut owed = 0.0;
        for i in 0..40u32 {
            rate = (window as f32 * 1000.0 / own_ms).min(most_per_second);
            owed += rate * WATCH_EVERY.as_secs_f32();
            let confirmed = owed as usize;
            owed -= confirmed as f32;
            speed.note(start + WATCH_EVERY * i, confirmed);
            window = pictures_on_the_way(Some(line_ms), speed.per_second(), USUAL);
        }
        (window, rate)
    }

    #[test]
    fn a_slow_relayed_line_gets_four_pictures_on_the_way() {
        // The logs of 22 Dec: about 12 pictures/s on a 110 to 150 ms line,
        // where 6 or 7 were on the way (~540 ms behind).
        for line in [110.0, 130.0, 150.0] {
            assert!(in_flight_for(Some(line), USUAL) >= 6);
            assert_eq!(pictures_on_the_way(Some(line), Some(12.0), USUAL), 4);
        }
        // Four on the way, ~330 ms each: still ~12 pictures/s.
        let (window, rate) = run_the_rule(110.0, 330.0, 12.0);
        assert_eq!(window, 4);
        assert!(rate >= 11.9, "{rate}");
    }

    #[test]
    fn a_long_line_never_gets_fewer_than_four() {
        // 2 on the way gave 5.4 pictures/s (v1.2.32).
        for speed in [0.0, 0.5, 3.0, 5.4, 8.0] {
            assert_eq!(pictures_on_the_way(Some(110.0), Some(speed), USUAL), 4);
        }
    }

    #[test]
    fn a_fast_viewer_and_line_reach_full_speed() {
        for line in [2.0, 20.0, 60.0, 110.0, 200.0, 300.0] {
            // From a fast viewer to one that needs 90 ms beyond the line.
            for beyond in [10.0, 30.0, 60.0, 90.0] {
                let own = line + beyond;
                let most = in_flight_for(Some(line), USUAL) as f32 * 1000.0 / own;
                let (_, rate) = run_the_rule(line, own, 30.0);
                // Full speed wherever the line's own window could give it.
                assert!(rate >= most.min(30.0) - 0.1, "{line} {beyond}: {rate}");
            }
        }
    }

    #[test]
    fn the_window_is_never_larger_than_the_line_allows() {
        for line in [2.0, 20.0, 110.0, 400.0, 2000.0] {
            for speed in [0.0, 12.0, 19.9, 30.0, 60.0] {
                let n = pictures_on_the_way(Some(line), Some(speed), USUAL);
                assert!(n >= MIN_IN_FLIGHT && n <= in_flight_for(Some(line), USUAL));
            }
            assert_eq!(
                pictures_on_the_way(Some(line), None, USUAL),
                in_flight_for(Some(line), USUAL)
            );
        }
    }

    #[test]
    fn the_speed_is_the_last_seconds_confirmations() {
        let mut speed = PictureRate::default();
        let start = Instant::now();
        for i in 0..8u32 {
            speed.note(start + WATCH_EVERY * i, 0);
        }
        assert_eq!(speed.per_second(), None, "nothing confirmed yet");
        for i in 8..20u32 {
            speed.note(start + WATCH_EVERY * i, 6);
        }
        assert_eq!(speed.per_second(), Some(12.0));
    }

    #[test]
    fn the_watch_finds_the_waiting_and_what_got_through() {
        let t0 = Instant::now();
        let mut watch = LineWatch::default();
        assert_eq!(watch.update(t0, &[150.0], 0), None);
        let s = watch
            .update(
                t0 + Duration::from_millis(500),
                &[160.0, 400.0, 420.0],
                156_250,
            )
            .expect("a look after the first one");
        // The first look only starts the clock. The lowest seen is the
        // line's own; the middle one waited 240 ms.
        assert_eq!(s.queue_ms, Some(240.0));
        assert!((s.delivered_bps - 2_500_000.0).abs() < 1.0);
        let s = watch
            .update(t0 + Duration::from_millis(1000), &[], 0)
            .expect("a look after the first one");
        assert_eq!(s.queue_ms, None);
    }

    #[test]
    fn confirmations_are_timed_per_picture() {
        let mut pace = Pace::default();
        let t0 = Instant::now();
        pace.sent(7, t0, 1000);
        pace.sent(8, t0 + Duration::from_millis(30), 2000);
        pace.sent(9, t0 + Duration::from_millis(60), 4000);
        // An unknown picture (an earlier connection) is ignored.
        pace.confirmed(3, t0 + Duration::from_millis(70));
        assert!(pace.round_trips.is_empty());
        pace.confirmed(8, t0 + Duration::from_millis(150));
        assert_eq!(pace.round_trips.len(), 1);
        assert!((pace.round_trips[0] - 120.0).abs() < 0.5);
        // Only the confirmed picture counts as got through.
        assert_eq!(pace.delivered, 2000);
        // Picture 7 was passed over and is forgotten with it.
        assert_eq!(pace.sent.len(), 1);
        for id in 100..(100 + PACE_SENT_KEPT as u32 + 10) {
            pace.sent(id, t0, 1);
        }
        assert_eq!(pace.sent.len(), PACE_SENT_KEPT);
    }

    #[test]
    fn a_slow_viewer_does_not_lengthen_the_queue() {
        // Office line ~35 ms; a viewer that needs 60 ms per picture. Each
        // picture on the way adds that to the round trip, as in real life.
        let t0 = Instant::now();
        let mut rate = RateControl::new(4_000_000, 500_000, 11_000_000, t0);
        let mut now = t0;
        let mut queue = in_flight_for(None, USUAL);
        for _ in 0..600 {
            now += Duration::from_millis(500);
            let rtt = 35.0 + queue as f32 * 60.0;
            rate.update(now, Some(rtt));
            queue = in_flight_for(rate.line_round_trip(), USUAL);
        }
        // Five minutes on, the queue is still short.
        assert!(queue <= 9, "queue grew to {queue}");
        // The average-based "usual" round trip would have drifted up.
        assert!(rate.usual_round_trip().unwrap_or(0.0) > rate.line_round_trip().unwrap_or(0.0));
    }

    #[test]
    fn the_line_round_trip_is_the_lowest_seen() {
        let t0 = Instant::now();
        let mut rate = RateControl::new(4_000_000, 500_000, 11_000_000, t0);
        assert_eq!(rate.line_round_trip(), None);
        let mut now = t0;
        for rtt in [400.0, 120.0, 35.0, 900.0, 60.0] {
            now += Duration::from_millis(500);
            rate.update(now, Some(rtt));
        }
        assert_eq!(rate.line_round_trip(), Some(35.0));
    }

    #[test]
    fn the_graphics_chips_own_way_comes_back_after_passing_trouble() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        // Never worked here: not tried again.
        let mut way = ChipWay::default();
        way.worked();
        way.refuse(t0);
        assert!(way.refused && !way.try_again(at(100_000)));
        // Worked for a while: tried again, and later each time.
        let mut way = ChipWay::default();
        (0..CHIP_WORKED).for_each(|_| way.worked());
        way.refuse(t0);
        way.refuse(at(10)); // the same trouble
        assert!(!way.try_again(at(29)) && way.refused);
        assert!(way.try_again(at(30)) && !way.refused);
        assert!(!way.try_again(at(31)));
        (0..CHIP_WORKED).for_each(|_| way.worked());
        way.refuse(at(100));
        assert!(!way.try_again(at(159)) && way.try_again(at(160)));
        // It fails right away then: that was the last try.
        way.refuse(at(161));
        assert!(!way.try_again(at(100_000)));
    }

    #[test]
    fn skipped_pictures_on_a_steady_line_do_not_blur_the_picture() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut rate = RateControl::new(4_000_000, 500_000, 11_000_000, t0);
        let _ = rate.update(at(0), Some(160.0));
        // Pictures are skipped all the time, the line is used to the full
        // rate, but the round trip stays where it usually is: no step down,
        // and the rate still climbs when calm.
        let mut ups = 0;
        for i in 1..30u64 {
            rate.note_sent(400_000);
            rate.note_skipped();
            if let Some(new) = rate.update(at(i * 600), Some(200.0)) {
                assert!(new > 4_000_000, "stepped down to {new}");
                ups += 1;
            }
        }
        assert!(ups >= 3, "the rate should climb, climbed {ups} times");
    }

    #[test]
    fn the_rate_steps_down_when_pictures_queue_and_up_when_calm() {
        const FULL: usize = 10_000_000;
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut rate = RateControl::new(2_500_000, 500_000, 6_000_000, t0);
        // The usual round trip is learned first: no change.
        assert_eq!(rate.update(at(0), Some(100.0)), None);
        assert_eq!(rate.update(at(600), Some(110.0)), None);
        // Pictures queue on a full line: the round trip doubles -> one step down.
        rate.note_sent(FULL);
        assert_eq!(rate.update(at(1200), Some(400.0)), Some(1_750_000));
        // Still slow, but the last step was less than a second ago.
        rate.note_sent(FULL);
        assert_eq!(rate.update(at(1800), Some(380.0)), None);
        // Still slow a second later: down again.
        rate.note_sent(FULL);
        assert_eq!(rate.update(at(2400), Some(350.0)), Some(1_225_000));
        // Calm for 3 seconds: one step up, then another 3 seconds later.
        assert_eq!(rate.update(at(3000), Some(100.0)), None);
        assert_eq!(rate.update(at(5500), Some(100.0)), Some(1_408_750));
        assert_eq!(rate.update(at(6000), Some(100.0)), None);
        assert_eq!(rate.update(at(8600), Some(100.0)), Some(1_620_005));
        // Skipped pictures alone (no grown round trip) change nothing.
        rate.note_skipped();
        rate.note_sent(FULL);
        assert_eq!(rate.update(at(9200), None), None);
        assert_eq!(rate.steps, 4);
    }

    #[test]
    fn a_busy_viewer_on_a_free_line_keeps_the_picture_sharp() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut rate = RateControl::new(11_000_000, 500_000, 11_000_000, t0);
        let _ = rate.update(at(0), Some(25.0));
        // Pictures queue (round trip 350 ms, skips), but only about 3 of the
        // allowed 11 Mbit/s go out: the line is not full, the rate stays.
        for i in 1..20u64 {
            rate.note_sent(220_000); // per 0.6 s: about 2.9 Mbit/s
            rate.note_skipped();
            assert_eq!(rate.update(at(i * 600), Some(350.0)), None);
        }
        assert_eq!(rate.bitrate(), 11_000_000);
        // A very slow answer counts as a full line whatever was sent.
        assert_eq!(rate.update(at(13_000), Some(1500.0)), Some(7_700_000));
    }

    /// Plays 5 s log lines (round trip ms, KB/s sent, kbit/s that got
    /// through, work ms per picture) and returns the lowest and last rate.
    fn play(lines: &[(f32, usize, f64, f32)]) -> (u32, u32) {
        let t0 = Instant::now();
        let mut rate = RateControl::new(11_404_000, 500_000, 11_404_000, t0);
        let _ = rate.update(t0, Some(8.0));
        let mut lowest = rate.bitrate();
        for (n, &(rtt, kb, kbps, work)) in (0_u32..).zip(lines) {
            for look in 0..10 {
                let now = t0 + RATE_CHECK_EVERY * (n * 10 + look + 1);
                rate.note_sent(kb * 500);
                rate.note_delivered(kbps * 1000.0);
                for _ in 0..5 {
                    rate.note_work(work);
                }
                let _ = rate.update(now, Some(rtt));
                lowest = lowest.min(rate.bitrate());
            }
        }
        (lowest, rate.bitrate())
    }

    #[test]
    fn an_overloaded_host_does_not_blur_the_picture() {
        // The office computer playing a video it is too slow for, on a line
        // with room to spare (25 December, 05:38:14 to 05:40:44). The rate
        // went down to 0.5 Mbit/s then.
        let busy = [
            (180.0, 1220, 9853.0, 32.0),
            (613.0, 735, 4688.0, 89.0),
            (415.0, 1243, 9878.0, 67.0),
            (944.0, 995, 7953.0, 83.0),
            (94.0, 1019, 8983.0, 72.0),
            (137.0, 1560, 12431.0, 68.0),
            (1021.0, 733, 4696.0, 83.0),
            (298.0, 1196, 8546.0, 77.0),
            (508.0, 542, 4694.0, 74.0),
            (446.0, 682, 4645.0, 65.0),
        ];
        let (lowest, last) = play(&busy);
        assert!(lowest >= 7_900_000, "{lowest}");
        assert!(last >= 7_900_000, "{last}");
    }

    #[test]
    fn a_full_or_halted_line_still_gets_fewer_bits() {
        // A mobile line that came to a halt (24 December, 19:04:51 on) and a
        // plain full one; the host has nothing else to do, or is busy too.
        for work in [20.0, 80.0] {
            let halted = [(3000.0, 60, 100.0, work); 4];
            assert!(play(&halted).0 < 3_000_000, "{work}");
        }
        let full = [(400.0, 1000, 4900.0, 20.0); 4];
        assert!(play(&full).0 < 6_000_000);
    }

    #[test]
    fn a_kept_rate_can_still_step_down_later() {
        let t0 = Instant::now();
        let mut rate = RateControl::new(8_000_000, 500_000, 8_000_000, t0);
        let mut cuts = 0;
        for i in 1..=6 {
            let now = t0 + RATE_CHECK_EVERY * i;
            rate.note_sent(1_000_000);
            let ms = if i < 3 { 20.0 } else { 400.0 };
            let before = rate.bitrate();
            if rate.update(now, Some(ms)).is_some_and(|new| new < before) {
                cuts += 1;
                if cuts == 1 {
                    rate.keep(before);
                    assert_eq!(rate.bitrate(), 8_000_000);
                }
            }
        }
        assert!(cuts >= 2 && rate.bitrate() < 8_000_000, "{cuts}");
    }

    #[test]
    fn the_rate_stays_within_its_bounds() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut rate = RateControl::new(600_000, 500_000, 700_000, t0);
        let _ = rate.update(at(0), Some(100.0));
        rate.note_sent(10_000_000);
        assert_eq!(rate.update(at(2), Some(900.0)), Some(500_000));
        assert_eq!(
            rate.update(at(4), Some(900.0)),
            None,
            "already at the lowest"
        );
        for s in (10..60).step_by(4) {
            let _ = rate.update(at(s), Some(100.0));
        }
        assert_eq!(rate.bitrate(), 700_000);
        rate.set_bounds(800_000, 900_000);
        assert_eq!(rate.bitrate(), 800_000);
    }

    #[test]
    fn h264_follows_the_capability_flags() {
        assert!(!allows_avc420(&CapabilitySet::V8 {
            flags: ironrdp_egfx::pdu::CapabilitiesV8Flags::empty()
        }));
        assert!(allows_avc420(&CapabilitySet::V8_1 {
            flags: CapabilitiesV81Flags::AVC420_ENABLED
        }));
        assert!(!allows_avc420(&CapabilitySet::V8_1 {
            flags: CapabilitiesV81Flags::empty()
        }));
        assert!(allows_avc420(&CapabilitySet::V10_1));
        assert!(allows_avc420(&CapabilitySet::V10_7 {
            flags: CapabilitiesV107Flags::empty()
        }));
        assert!(!allows_avc420(&CapabilitySet::V10_7 {
            flags: CapabilitiesV107Flags::AVC_DISABLED
        }));
        assert!(!allows_avc420(&CapabilitySet::V10_4 {
            flags: CapabilitiesV104Flags::AVC_DISABLED
        }));
    }

    #[test]
    fn without_a_viewer_pipeline_pictures_stay_as_before() {
        let mut v = VideoSender::new(VideoLink::default(), false, Around::default());
        let frame = Frame {
            width: 64,
            height: 64,
            bgra: vec![0; 64 * 64 * 4],
        };
        assert!(matches!(v.send(Shot::Memory(frame), 0), Sent::NotVideo(_)));
        // Nothing was prepared on a viewer: no whole-screen restart needed.
        assert!(!v.take_fell_back());
        assert!(v.idle().is_none(), "no video: nothing to do when idle");
    }
}
