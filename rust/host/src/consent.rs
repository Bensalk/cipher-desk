//! "Ask before another device takes control": the user of the device in
//! control is asked first. No answer means no.
//!
//! This is a courtesy between people who all know the sharing password, not a
//! lock: whoever is in control can be disconnected at the shared computer.

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ironrdp_pdu::pointer::PointerPositionAttribute;
use ironrdp_server::DisplayUpdate;
use rdpv_core::session::{ANSWER_WAIT, ASKED_PLACE, NOT_ASKED_PLACE};
use tokio::sync::{mpsc, oneshot};

/// The device in control itself wants its place back (its old connection may
/// be dead): it needs not answer for longer than this.
const SAME_DEVICE_WAIT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct State {
    /// The way to the viewer in control, when it can ask its user.
    viewer: Option<mpsc::WeakSender<DisplayUpdate>>,
    /// Somebody waits for its answer.
    answer: Option<oneshot::Sender<bool>>,
}

#[derive(Clone, Default)]
pub(crate) struct Consent(Arc<Mutex<State>>);

impl Consent {
    /// Another viewer is in control now; `None`: it can't ask its user.
    pub(crate) fn viewer_is(&self, viewer: Option<mpsc::WeakSender<DisplayUpdate>>) {
        if let Ok(mut s) = self.0.lock() {
            s.viewer = viewer;
        }
    }

    /// What its user said. True if somebody had asked.
    pub(crate) fn answered(&self, yes: bool) {
        let asked = self.0.lock().ok().and_then(|mut s| s.answer.take());
        if let Some(asked) = asked {
            tracing::info!(yes, "the device in control was asked");
            let _ = asked.send(yes);
        }
    }

    fn tell(&self, (x, y): (u16, u16)) -> bool {
        let viewer = self.0.lock().ok().and_then(|s| s.viewer.clone());
        viewer.and_then(|v| v.upgrade()).is_some_and(|v| {
            let place = PointerPositionAttribute { x, y };
            v.try_send(DisplayUpdate::PointerPosition(place)).is_ok()
        })
    }

    /// Asks. One question at a time: a second one gets a no.
    pub(crate) fn ask(&self, same_device: bool) -> impl Future<Output = bool> + Send + 'static {
        let this = self.clone();
        async move {
            let (tx, rx) = oneshot::channel();
            {
                let Ok(mut s) = this.0.lock() else {
                    return false;
                };
                if s.answer.as_ref().is_some_and(|a| !a.is_closed()) {
                    return false;
                }
                s.answer = Some(tx);
            }
            // Also when whoever asked goes away meanwhile.
            let _over = Over(this.clone());
            if !this.tell(ASKED_PLACE) {
                return same_device;
            }
            let wait = if same_device {
                SAME_DEVICE_WAIT
            } else {
                ANSWER_WAIT
            };
            match tokio::time::timeout(wait, rx).await {
                Ok(answer) => answer.unwrap_or(false),
                Err(_) => {
                    tracing::info!(same_device, "the device in control did not answer");
                    same_device
                }
            }
        }
    }
}

/// Takes the question back when nobody waits for the answer any more.
struct Over(Consent);

impl Drop for Over {
    fn drop(&mut self) {
        let open = (self.0 .0.lock()).is_ok_and(|mut s| s.answer.take().is_some());
        if open {
            self.0.tell(NOT_ASKED_PLACE);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn place(rx: &mut mpsc::Receiver<DisplayUpdate>) -> Option<(u16, u16)> {
        match rx.try_recv() {
            Ok(DisplayUpdate::PointerPosition(p)) => Some((p.x, p.y)),
            _ => None,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_answer_counts_and_silence_is_a_no() {
        let consent = Consent::default();
        // Nobody who could be asked.
        assert!(!consent.ask(false).await);
        assert!(consent.ask(true).await);

        let (tx, mut rx) = mpsc::channel(16);
        consent.viewer_is(Some(tx.downgrade()));
        for yes in [true, false] {
            let asked = tokio::spawn(consent.ask(false));
            tokio::task::yield_now().await;
            assert_eq!(place(&mut rx), Some(ASKED_PLACE));
            // Somebody else asks meanwhile.
            assert!(!consent.ask(false).await);
            consent.answered(yes);
            assert_eq!(asked.await.unwrap(), yes);
            assert_eq!(place(&mut rx), None);
        }
        // An answer nobody asked for does nothing.
        consent.answered(true);

        // No answer; the same device gets its place back then.
        for same in [false, true] {
            assert_eq!(consent.ask(same).await, same);
            assert_eq!(place(&mut rx), Some(ASKED_PLACE));
            assert_eq!(place(&mut rx), Some(NOT_ASKED_PLACE));
        }
        // Whoever asked went away.
        let asked = tokio::spawn(consent.ask(false));
        tokio::task::yield_now().await;
        asked.abort();
        let _ = asked.await;
        assert_eq!(place(&mut rx), Some(ASKED_PLACE));
        assert_eq!(place(&mut rx), Some(NOT_ASKED_PLACE));
    }
}
