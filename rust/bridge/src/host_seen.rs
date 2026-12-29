//! Whether somebody sees this computer's screen, for the Share screen page.
//! (Not in `api`: the bridge generator would look at it.)

use rdpv_host::HostEvent;

/// Who sees the screen. The page shows only whether somebody does: also while
/// a device that only watches stays after the other one left.
#[derive(Default)]
pub(crate) struct Seen {
    viewer: bool,
    watcher: bool,
}

impl Seen {
    /// The event for the page: that somebody sees the screen now, or that
    /// nobody does any more.
    pub(crate) fn by(&mut self, event: HostEvent) -> Option<HostEvent> {
        use HostEvent as E;
        match event {
            E::ViewerConnected { address } => {
                self.viewer = true;
                Some(E::ViewerConnected { address })
            }
            E::WatcherConnected { address } => {
                self.watcher = true;
                Some(E::ViewerConnected { address })
            }
            E::ViewerDisconnected => {
                self.viewer = false;
                (!self.watcher).then_some(E::ViewerDisconnected)
            }
            E::WatcherDisconnected => {
                self.watcher = false;
                (!self.viewer).then_some(E::ViewerDisconnected)
            }
            other => Some(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_says_connected_until_nobody_sees_the_screen() {
        use HostEvent as E;
        let address = String::from("192.0.2.1");
        let came = || E::ViewerConnected {
            address: "192.0.2.1".into(),
        };
        let watches = E::WatcherConnected { address };
        let mut seen = Seen::default();
        assert_eq!(seen.by(came()), Some(came()));
        assert_eq!(seen.by(watches.clone()), Some(came()));
        assert_eq!(seen.by(E::ViewerDisconnected), None);
        assert_eq!(seen.by(E::WatcherDisconnected), Some(E::ViewerDisconnected));
        assert_eq!(seen.by(watches), Some(came()));
        assert_eq!(seen.by(came()), Some(came()));
        assert_eq!(seen.by(E::WatcherDisconnected), None);
        assert_eq!(seen.by(E::ViewerDisconnected), Some(E::ViewerDisconnected));
    }
}
