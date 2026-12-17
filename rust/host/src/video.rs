//! The "Video" picture level on the host: the screen is sent as H.264 over
//! the graphics pipeline (MS-RDPEGFX), made by the graphics chip's video
//! engine where the computer has one ([`rdpv_media::VideoEncoder`]).
//!
//! Only viewers that ask for the graphics pipeline and can show H.264 get it
//! (the Cipher Desk viewer does so only for the "Video" level on Windows).
//! Everyone else, and every case where the encoder cannot be used, gets the
//! usual pictures (Best / Balanced / Speed) exactly as before.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use ironrdp_egfx::pdu::{
    Avc420Region, CapabilitiesAdvertisePdu, CapabilitiesV103Flags, CapabilitiesV104Flags,
    CapabilitiesV107Flags, CapabilitiesV10Flags, CapabilitiesV81Flags, CapabilitySet,
};
use ironrdp_egfx::server::{GraphicsPipelineHandler, GraphicsPipelineServer};
use ironrdp_server::tokio::sync::mpsc::UnboundedSender;
use ironrdp_server::{
    EgfxServerMessage, GfxDvcBridge, GfxServerFactory, GfxServerHandle, ServerEvent,
    ServerEventSender,
};
use ironrdp_svc::ChannelFlags;

use crate::frames::Frame;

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
    pending: Option<(Frame, u32)>,
    /// The last picture sent, so an unchanged screen is not sent again.
    last: Option<Vec<u8>>,
    started: Instant,
}

impl VideoSender {
    pub(crate) fn new(link: VideoLink) -> Self {
        let generation = link
            .0
            .lock()
            .map(|mut l| {
                l.generation += 1;
                l.generation
            })
            .unwrap_or(0);
        Self {
            link,
            generation,
            encoder: None,
            surface: None,
            failed: false,
            fell_back: false,
            pending: None,
            last: None,
            started: Instant::now(),
        }
    }

    /// True once after video stopped: the viewer needs the whole screen again.
    pub(crate) fn take_fell_back(&mut self) -> bool {
        std::mem::take(&mut self.fell_back)
    }

    /// The newest picture the viewer has not had yet, if any.
    pub(crate) fn take_pending(&mut self) -> Option<(Frame, u32)> {
        self.pending.take()
    }

    /// Sends `frame` as video when the viewer and this computer can.
    /// `tries` counts earlier attempts at the same picture.
    pub(crate) fn send(&mut self, frame: Frame, tries: u32) -> Sent {
        if self.failed {
            return Sent::NotVideo(frame);
        }
        let (server, events) = match self.link.0.lock() {
            // A newer capture thread took over: this one is about to end.
            Ok(l) if l.generation != self.generation => return Sent::Later,
            Ok(l) if l.ready => match (&l.server, &l.events) {
                (Some(s), Some(e)) => {
                    self.surface = l.surface;
                    (Arc::clone(s), e.clone())
                }
                _ => return Sent::NotVideo(frame),
            },
            _ => return Sent::NotVideo(frame),
        };
        let (width, height) = (frame.width, frame.height);
        let same_size = self.surface.map(|(_, w, h)| (w, h)) == Some((width, height));
        if same_size && self.last.as_deref() == Some(frame.bgra.as_slice()) {
            // Nothing changed since the last picture the viewer got.
            return Sent::Video;
        }

        // 1. The viewer confirmed H.264 and keeps up.
        {
            let Ok(gfx) = server.lock() else {
                return Sent::NotVideo(frame);
            };
            if !gfx.is_ready() || !gfx.supports_avc420() {
                return Sent::NotVideo(frame);
            }
            if gfx.should_backpressure() {
                self.pending = Some((frame, tries));
                return Sent::Later;
            }
        }

        // 2. An encoder for this size (before anything is shown on the
        //    viewer, so a computer without one never shows an empty picture).
        let mut key_frame = false;
        if self.encoder.as_ref().map(rdpv_media::VideoEncoder::size) != Some((width, height)) {
            self.encoder = None;
            match rdpv_media::VideoEncoder::open(width, height) {
                Ok(e) => {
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
                    return Sent::NotVideo(frame);
                }
            }
        }

        // 3. Encode first (without holding the pipeline: the network side
        //    needs it). Nothing has been shown on the viewer for a new surface
        //    yet: if the encoder fails on its first picture, the viewer never
        //    clears its picture for video.
        let needs_surface = self.surface.map(|(_, w, h)| (w, h)) != Some((width, height));
        if needs_surface {
            key_frame = true;
        }
        let Some(encoder) = self.encoder.as_mut() else {
            return Sent::NotVideo(frame);
        };
        let h264 = match encoder.encode(&frame.bgra, key_frame) {
            Ok(h) => h,
            Err(e) => {
                self.give_up(&server, &events, &e.to_string());
                return Sent::NotVideo(frame);
            }
        };
        if h264.is_empty() {
            // Still encoding: offer the picture again shortly so what the
            // encoder holds comes out.
            if tries < MAX_PENDING_TRIES {
                self.pending = Some((frame, tries + 1));
                return Sent::Later;
            }
            // The encoder keeps everything to itself: not usable.
            self.give_up(&server, &events, "encoder gives no pictures");
            return Sent::NotVideo(frame);
        }

        // 4. The surface the pictures go to (first picture or a new size).
        if needs_surface {
            let Ok(mut gfx) = server.lock() else {
                return Sent::NotVideo(frame);
            };
            if self.surface.is_some() {
                // Removes the old surface and tells the viewer the new size.
                gfx.resize(width, height);
            }
            let Some(id) = gfx.create_surface(width, height) else {
                drop(gfx);
                self.give_up(&server, &events, "no surface");
                return Sent::NotVideo(frame);
            };
            gfx.map_surface_to_output(id, 0, 0);
            self.set_surface(Some((id, width, height)));
        }

        // 5. Send it.
        let Some((surface, _, _)) = self.surface else {
            return Sent::NotVideo(frame);
        };
        let ms = u32::try_from(self.started.elapsed().as_millis() % 0x8000_0000).unwrap_or(0);
        let messages = {
            let Ok(mut gfx) = server.lock() else {
                return Sent::NotVideo(frame);
            };
            let region = Avc420Region::new(0, 0, width, height, QP, QUALITY);
            if gfx
                .send_avc420_frame(surface, &h264, &[region], ms)
                .is_none()
            {
                drop(gfx);
                self.give_up(&server, &events, "picture refused");
                return Sent::NotVideo(frame);
            }
            drain(&mut gfx)
        };
        if messages.is_some_and(|m| send_messages(&events, m)) {
            self.last = Some(frame.bgra);
            Sent::Video
        } else {
            self.give_up(&server, &events, "picture not sent");
            Sent::NotVideo(frame)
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
        self.last = None;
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
mod tests {
    use super::*;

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
        let mut v = VideoSender::new(VideoLink::default());
        let frame = Frame {
            width: 64,
            height: 64,
            bgra: vec![0; 64 * 64 * 4],
        };
        assert!(matches!(v.send(frame, 0), Sent::NotVideo(_)));
        // Nothing was prepared on a viewer: no whole-screen restart needed.
        assert!(!v.take_fell_back());
    }
}
