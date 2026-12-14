use nearlane_core::Text;
use nearlane_discovery::{DiscoveryError, OwnDevice, Search};

/// Safe discovery state; finding a candidate does not enable private sharing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DiscoveryStatus {
    /// No active search; cached device names have been cleared.
    #[default]
    Idle,
    /// Explicit twenty-second local-network search is running.
    Searching,
    /// Number of advertisements matching trusted own-device certificates.
    Found(usize),
    /// Sanitized failure without raw network data or device identifiers.
    Failed(DiscoveryError),
}
impl DiscoveryStatus {
    /// Plain progress text; no account/device identity values.
    pub fn message(self) -> String {
        self.text().to_string()
    }

    /// Deferred text for a localized presentation layer.
    pub fn text(self) -> Text {
        match self {
            Self::Idle => Text::new("Ready to search your local network after certificate setup."),
            Self::Searching => {
                Text::new("Looking for your own Quick Share devices for 20 seconds…")
            }
            Self::Found(0) => Text::new(
                "No matching Wi-Fi LAN endpoints found. Check the same network and phone's private Quick Share settings; a Bluetooth hint alone is not a file-transfer endpoint.",
            ),
            Self::Found(n) => Text::with_args(
                "Found %1 own-device candidates. Their advertisement metadata is authenticated; live connection verification is still required.",
                [Text::literal(n)],
            ),
            Self::Failed(error) => error.text(),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Discovery {
    pub(crate) search: Option<Search>,
    pub(crate) watch: Option<nearlane_discovery::Watch>,
    refresh_until: Option<std::time::Instant>,
    pub(crate) devices: Vec<OwnDevice>,
    pub(crate) status: DiscoveryStatus,
    pub(crate) bluetooth: Vec<BleObservation>,
}
pub(crate) struct BleObservation {
    pub(crate) certificate: std::sync::Arc<nearlane_certificates::RemoteCertificate>,
    pub(crate) name: String,
    pub(crate) seen: std::time::Instant,
}
impl std::fmt::Debug for BleObservation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BleObservation([REDACTED])")
    }
}
impl Discovery {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
    pub(crate) fn refresh(&mut self, now: std::time::Instant) {
        self.refresh_until = Some(now + std::time::Duration::from_secs(20));
    }
    pub(crate) fn requested(&self, background: bool, nearby: bool) -> bool {
        background || nearby || self.refresh_until.is_some()
    }
    pub(crate) fn poll(&mut self, now: std::time::Instant, background: bool, nearby: bool) {
        if self.refresh_until.is_some_and(|until| now >= until) {
            self.refresh_until = None;
            if !self.requested(background, nearby) {
                // Leave verified results selectable until their freshness limit.
                self.watch = None;
            }
            if self.status == DiscoveryStatus::Searching && self.search.is_none() {
                self.status = DiscoveryStatus::Found(self.devices.len());
            }
        }
        if let Some(watch) = &self.watch {
            match watch.snapshot() {
                Ok(devices) => {
                    self.status = if self.refresh_until.is_some() && devices.is_empty() {
                        DiscoveryStatus::Searching
                    } else {
                        DiscoveryStatus::Found(devices.len())
                    };
                    self.devices = devices;
                }
                Err(error) => {
                    self.status = DiscoveryStatus::Failed(error);
                    self.watch = None;
                    self.devices.clear();
                }
            }
            return;
        }
        let Some(result) = self.search.as_ref().and_then(Search::poll) else {
            self.devices.retain(OwnDevice::is_recent);
            if matches!(self.status, DiscoveryStatus::Found(_)) {
                self.status = DiscoveryStatus::Found(self.devices.len());
            }
            return;
        };
        self.search = None;
        match result {
            Ok(devices) => {
                self.status = DiscoveryStatus::Found(devices.len());
                self.devices = devices;
            }
            Err(error) => {
                self.status = DiscoveryStatus::Failed(error);
                self.devices.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn nearby_search_and_manual_refresh_do_not_require_background_discovery() {
        let mut discovery = Discovery::default();
        assert!(!discovery.requested(false, false));
        assert!(discovery.requested(false, true));
        let start = Instant::now();
        discovery.refresh(start);
        discovery.status = DiscoveryStatus::Searching;
        discovery.poll(start + Duration::from_secs(19), false, false);
        assert!(discovery.requested(false, false));
        discovery.poll(start + Duration::from_secs(20), false, false);
        assert_eq!(discovery.status, DiscoveryStatus::Found(0));
        assert!(!discovery.requested(false, false));
        assert!(discovery.requested(true, false));
        assert!(discovery.requested(false, true));
    }
}
