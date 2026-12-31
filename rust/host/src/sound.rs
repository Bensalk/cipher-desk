//! "Play this computer's sound on the viewer": off unless the person at this
//! computer allows it *and* the viewer in control asks for it. Only what the
//! computer plays is recorded, never a microphone, and only while both hold.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ironrdp_pdu::pointer::PointerPositionAttribute;
use ironrdp_rdpsnd::server::{
    NegotiatedFormat, RdpsndError, RdpsndServerHandler, RdpsndServerMessage,
};
use ironrdp_server::{DisplayUpdate, ServerEvent, ServerEventSender, SoundServerFactory};
use rdpv_core::session::{NO_SOUND_PLACE, SOUND_PLACE};
use rdpv_core::sound::{format, AudioFormat};
use rdpv_sound::record::{Pieces, Recorder, FEWER_BITS, USUAL_BITS};
use rdpv_sound::SoundError;
use tokio::sync::mpsc::{UnboundedSender, WeakSender};

/// Opens the recording of what the computer plays.
pub type OpenRecorder = Arc<dyn Fn() -> Result<Box<dyn Recorder>, SoundError> + Send + Sync>;

/// For [`crate::HostConfig`].
#[derive(Clone)]
pub struct SoundConfig {
    /// The person at this computer allows it.
    pub allowed: bool,
    pub open: OpenRecorder,
}

impl SoundConfig {
    /// This computer's own sound. `None`: it can't be recorded here.
    #[must_use]
    pub fn of_this_computer(allowed: bool) -> Option<Self> {
        rdpv_sound::can_record().then(|| Self {
            allowed,
            open: Arc::new(rdpv_sound::record::open),
        })
    }
}

/// How often the recording is looked at.
const STEP: Duration = Duration::from_millis(10);
/// Without a way to the viewer for this long, it is gone. (A change of the
/// screen's size takes a moment.)
const GONE: Duration = Duration::from_secs(3);
/// A recording that did not start (or broke) is tried again after this.
const AGAIN: Duration = Duration::from_secs(2);

#[derive(Default)]
struct State {
    allowed: bool,
    open: Option<OpenRecorder>,
    events: Option<UnboundedSender<ServerEvent>>,
    /// The way to the viewer in control, when it can play sound.
    viewer: Option<WeakSender<DisplayUpdate>>,
    /// Its user switched the sound on.
    wanted: bool,
    /// The sound channel to it is set up.
    ready: bool,
    /// The time of the last piece the viewer said it has.
    confirmed: Option<u16>,
    /// The recording thread runs.
    runs: bool,
}

impl State {
    fn should_run(&self) -> bool {
        self.allowed && self.wanted && self.ready && self.viewer.is_some()
    }

    fn way(&self) -> Option<tokio::sync::mpsc::Sender<DisplayUpdate>> {
        self.viewer.as_ref()?.upgrade().filter(|v| !v.is_closed())
    }

    fn tell(&self) {
        let (x, y) = if self.allowed {
            SOUND_PLACE
        } else {
            NO_SOUND_PLACE
        };
        if let Some(viewer) = self.way() {
            let place = PointerPositionAttribute { x, y };
            let _ = viewer.try_send(DisplayUpdate::PointerPosition(place));
        }
    }
}

/// Everything that has to do with the sound of one sharing run.
#[derive(Clone, Default)]
pub(crate) struct Sound(Arc<Mutex<State>>);

impl Sound {
    pub(crate) fn new(config: Option<SoundConfig>) -> Self {
        let state = config.map_or_else(State::default, |c| State {
            allowed: c.allowed,
            open: Some(c.open),
            ..State::default()
        });
        Self(Arc::new(Mutex::new(state)))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// For the server; `None`: this computer's sound can't be recorded.
    pub(crate) fn factory(&self) -> Option<Box<dyn SoundServerFactory>> {
        let can = self.state().open.is_some();
        can.then(|| Box::new(Factory(self.clone())) as Box<dyn SoundServerFactory>)
    }

    /// The person at this computer allows it, or no longer.
    pub(crate) fn allow(&self, allowed: bool) {
        let mut s = self.state();
        if s.open.is_none() || s.allowed == allowed {
            return;
        }
        tracing::info!(allowed, "sound: the switch on this computer");
        s.allowed = allowed;
        s.tell();
        self.start_if_needed(&mut s);
    }

    /// The viewer in control sees the screen now; `None`: it can't play sound.
    pub(crate) fn viewer_is(&self, viewer: Option<WeakSender<DisplayUpdate>>) {
        let mut s = self.state();
        s.viewer = viewer;
        if s.open.is_some() && s.allowed {
            s.tell();
        }
        self.start_if_needed(&mut s);
    }

    /// Its user switched the sound on or off.
    pub(crate) fn wants(&self, on: bool) {
        let mut s = self.state();
        if s.wanted != on {
            tracing::info!(on, allowed = s.allowed, "sound: the switch on the viewer");
        }
        s.wanted = on;
        self.start_if_needed(&mut s);
    }

    fn start_if_needed(&self, s: &mut State) {
        if s.runs || !s.should_run() {
            return;
        }
        let Some(open) = s.open.clone() else { return };
        let this = self.clone();
        let started = std::thread::Builder::new()
            .name("cipher-desk-record".into())
            .spawn(move || {
                // (Also after a panic, so it can be switched on again.)
                let _over = Over(this.clone());
                this.record(&open);
            });
        match started {
            Ok(_) => s.runs = true,
            Err(e) => tracing::warn!(error = %e, "sound: no thread"),
        }
    }

    /// What the recording thread is to do now; `None`: end.
    fn next_step(&self, gone_since: &mut Option<Instant>) -> Option<Step> {
        let mut s = self.state();
        if s.way().is_some() {
            *gone_since = None;
        } else if gone_since.get_or_insert_with(Instant::now).elapsed() > GONE {
            s.viewer = None;
            s.wanted = false;
        }
        let events = s.events.clone().filter(|_| s.should_run());
        let Some(events) = events else {
            // (Set while locked: whoever switches it on next starts it.)
            s.runs = false;
            return None;
        };
        Some(if gone_since.is_some() {
            Step::Wait
        } else {
            Step::Record(events, s.confirmed)
        })
    }

    /// The recording ends although it is still wanted: whoever switches it on
    /// next, or connects next, starts it again.
    fn gave_up(&self) {
        self.state().runs = false;
    }

    fn record(&self, open: &OpenRecorder) {
        let mut pieces = match Pieces::new() {
            Ok(pieces) => pieces,
            Err(e) => {
                tracing::warn!(error = %e, "sound: can't be packed");
                self.gave_up();
                return;
            }
        };
        tracing::info!("sound: recording starts");
        let mut recorder: Option<Box<dyn Recorder>> = None;
        let mut again: Option<Instant> = None;
        let mut gone_since = None;
        let mut pace = Pace::default();
        let mut sent = (Instant::now(), 0_u32, 0_u32);
        while let Some(step) = self.next_step(&mut gone_since) {
            std::thread::sleep(STEP);
            let Step::Record(events, confirmed) = step else {
                pieces.recorded().clear();
                continue;
            };
            let now = Instant::now();
            if recorder.is_none() {
                if again.is_some_and(|t| now < t) {
                    continue;
                }
                match open() {
                    Ok(opened) => {
                        tracing::info!("sound: this computer's output is open");
                        recorder = Some(opened);
                        again = None;
                    }
                    Err(e) => {
                        if again.is_none() {
                            tracing::warn!(error = %e, "sound: nothing to record");
                        }
                        again = Some(now + AGAIN);
                        continue;
                    }
                }
            }
            let read = recorder.as_mut().map(|r| r.read(pieces.recorded()));
            if let Some(Err(e)) = read {
                tracing::info!(error = %e, "sound: opening the output again");
                recorder = None;
                continue;
            }
            let ready = match pieces.take(now) {
                Ok(ready) => ready,
                Err(e) => {
                    tracing::warn!(error = %e, "sound: can't be packed");
                    self.gave_up();
                    break;
                }
            };
            for (piece, at) in ready {
                if !pace.may_send(at, confirmed, now) {
                    sent.2 += 1;
                    continue;
                }
                sent.1 += 1;
                let wave = ServerEvent::Rdpsnd(RdpsndServerMessage::Wave(piece, at));
                if events.send(wave).is_err() {
                    self.gave_up();
                    return;
                }
            }
            if pace.bits != pieces.bits() {
                tracing::info!(bits = pace.bits, "sound: following the line");
                if pieces.set_bits(pace.bits).is_err() {
                    pace.bits = pieces.bits();
                }
            }
            if sent.0.elapsed() >= Duration::from_secs(60) {
                note(sent);
                sent = (now, 0, 0);
            }
        }
        note(sent);
        tracing::info!("sound: recording ended");
    }
}

fn note((since, sent, skipped): (Instant, u32, u32)) {
    tracing::info!(
        "sound, last {} s: {sent} pieces sent, {skipped} left out (slow line)",
        since.elapsed().as_secs()
    );
}

enum Step {
    /// The way to the viewer is missing for a moment.
    Wait,
    Record(UnboundedSender<ServerEvent>, Option<u16>),
}

/// See [`Sound::start_if_needed`].
struct Over(Sound);

impl Drop for Over {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.state().runs = false;
        }
    }
}

/// Behind by more than this: fewer bits ...
const BEHIND_MS: u16 = 400;
/// ... and by more than this: nothing until it has caught up a little. The
/// picture and the mouse come first.
const FAR_BEHIND_MS: u16 = 800;
/// Close enough for the usual bits again, after ...
const CLOSE_MS: u16 = 250;
const CLOSE_FOR: Duration = Duration::from_secs(5);
/// If the viewer says nothing for this long, start afresh.
const NO_WORD: Duration = Duration::from_secs(3);

/// Follows how far the viewer is behind.
struct Pace {
    bits: u32,
    /// The time of the last piece sent.
    last: Option<u16>,
    close_since: Option<Instant>,
    waits_since: Option<Instant>,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            bits: USUAL_BITS,
            last: None,
            close_since: None,
            waits_since: None,
        }
    }
}

impl Pace {
    /// Whether the piece recorded `at` goes out; `confirmed`: the time of the
    /// last one the viewer has.
    fn may_send(&mut self, at: u32, confirmed: Option<u16>, now: Instant) -> bool {
        let behind = match (self.last, confirmed) {
            (Some(last), Some(confirmed)) => {
                let behind = last.wrapping_sub(confirmed);
                // (Further on than the last one sent: from before.)
                if behind > u16::MAX / 2 {
                    0
                } else {
                    behind
                }
            }
            _ => 0,
        };
        if behind > BEHIND_MS {
            self.bits = FEWER_BITS;
        }
        if behind > CLOSE_MS {
            self.close_since = None;
        } else if now.duration_since(*self.close_since.get_or_insert(now)) > CLOSE_FOR {
            self.bits = USUAL_BITS;
        }
        if behind > FAR_BEHIND_MS {
            let since = *self.waits_since.get_or_insert(now);
            if now.duration_since(since) < NO_WORD {
                return false;
            }
        }
        self.waits_since = None;
        #[allow(clippy::cast_possible_truncation)]
        let low = at as u16;
        self.last = Some(low);
        true
    }
}

struct Factory(Sound);

impl ServerEventSender for Factory {
    fn set_sender(&mut self, sender: UnboundedSender<ServerEvent>) {
        self.0.state().events = Some(sender);
    }
}

impl SoundServerFactory for Factory {
    fn build_backend(&self) -> Box<dyn RdpsndServerHandler> {
        // A new connection: nothing is wanted yet.
        let mut s = self.0.state();
        s.ready = false;
        s.wanted = false;
        s.viewer = None;
        s.confirmed = None;
        Box::new(Channel {
            sound: self.0.clone(),
            formats: [format()],
        })
    }
}

/// The sound channel of one connection.
struct Channel {
    sound: Sound,
    formats: [AudioFormat; 1],
}

impl core::fmt::Debug for Channel {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Channel")
    }
}

impl RdpsndServerHandler for Channel {
    fn get_formats(&self) -> &[AudioFormat] {
        &self.formats
    }

    fn choose_format<'a>(
        &mut self,
        common: &'a [NegotiatedFormat],
    ) -> Option<&'a NegotiatedFormat> {
        common.first()
    }

    fn start(&mut self, _: &NegotiatedFormat) -> Result<(), Box<dyn RdpsndError>> {
        let mut s = self.sound.state();
        s.ready = true;
        self.sound.start_if_needed(&mut s);
        Ok(())
    }

    fn stop(&mut self) {
        let mut s = self.sound.state();
        s.ready = false;
        s.wanted = false;
    }

    fn wave_confirm(&mut self, _: u8, timestamp: u16) {
        self.sound.state().confirmed = Some(timestamp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_line_gets_less_and_then_nothing_until_it_caught_up() {
        let mut pace = Pace::default();
        let start = Instant::now();
        let ms = |n: u32| start + Duration::from_millis(n.into());
        let low = |n: u32| u16::try_from(n % 0x1_0000).unwrap_or(0);
        // 100 ms behind, across the point where the 16 bits start again.
        for at in (60_000..70_000).step_by(20) {
            assert!(pace.may_send(at, Some(low(at - 100)), ms(at)));
        }
        assert_eq!(pace.bits, USUAL_BITS);
        // The viewer stops answering.
        let stuck = Some(low(70_000));
        let sent = (70_000..72_000)
            .step_by(20)
            .filter(|at| pace.may_send(*at, stuck, ms(*at)))
            .count();
        assert_eq!(pace.bits, FEWER_BITS);
        assert!((41..=43).contains(&sent), "{sent}");
        // It has caught up.
        assert!(pace.may_send(72_000, Some(low(70_800)), ms(72_000)));
        for at in (72_020..78_000).step_by(20) {
            assert!(pace.may_send(at, Some(low(at - 60)), ms(at)));
        }
        assert_eq!(pace.bits, USUAL_BITS);
    }

    #[test]
    fn a_word_that_never_comes_does_not_silence_it_for_ever() {
        let mut pace = Pace::default();
        let start = Instant::now();
        let sent = (0..10_000_u32)
            .step_by(20)
            .filter(|at| pace.may_send(*at, Some(0), start + Duration::from_millis((*at).into())))
            .count();
        assert!(sent > 40, "{sent}");
    }
}
