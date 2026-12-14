use nearlane_core::Text;
use nearlane_platform::bluetooth::{BluetoothScan, ScanState, WakeAdvertisement, WakeState};
use nearlane_service::{AccountStatus, PrivateStatus, Service};
use std::time::{Duration, Instant};

pub(crate) struct Radio {
    scan: Option<BluetoothScan>,
    wake: Option<WakeAdvertisement>,
    scan_retry: Instant,
    wake_retry: Instant,
    last_status: Option<(ScanState, Option<WakeState>, bool)>,
}
impl Default for Radio {
    fn default() -> Self {
        Self {
            scan: None,
            wake: None,
            scan_retry: Instant::now(),
            wake_retry: Instant::now(),
            last_status: None,
        }
    }
}
impl Radio {
    pub(crate) fn stop(&mut self) {
        if self.scan.take().is_some() {
            self.scan_retry = Instant::now() + Duration::from_secs(1);
        }
        self.withdraw_wake();
        self.last_status = None;
    }
    fn withdraw_wake(&mut self) {
        if self.wake.take().is_some() {
            // Deliberate withdrawal is not an adapter failure. Allow BlueZ
            // to release the lease without a 30 s dead period on return.
            self.wake_retry = Instant::now() + Duration::from_secs(1);
        }
    }
    /// A manual refresh requests a new silent initiation, not just another
    /// Wi-Fi query. Registration remains gated by update() below.
    pub(crate) fn refresh(&mut self) {
        if self
            .wake
            .as_ref()
            .is_some_and(|w| w.state() == WakeState::Advertising)
        {
            self.withdraw_wake();
        }
    }
    pub(crate) fn update(&mut self, service: &mut Service, live: bool, foreground: bool) -> Text {
        let enabled = live
            && service.own_discovery_requested()
            && service.account_status() == AccountStatus::Authorized
            && matches!(service.private_status(), PrivateStatus::Ready(_));
        if !enabled {
            self.stop();
            return Text::new("Bluetooth discovery is off.");
        }
        if self.scan.is_none() && Instant::now() >= self.scan_retry {
            self.scan = BluetoothScan::start().ok();
            self.scan_retry = Instant::now() + Duration::from_secs(30);
        }
        let state = self
            .scan
            .as_ref()
            .map(BluetoothScan::state)
            .unwrap_or(ScanState::Unavailable);
        if let Some(scan) = &self.scan {
            for data in scan.drain() {
                service.observe_bluetooth(&data);
            }
        }
        // BlueZ advertising and scanning are independent adapter capabilities.
        // The lease itself checks Powered and never switches Bluetooth on.
        if !foreground
            || service.transfer_busy()
            || matches!(state, ScanState::PoweredOff | ScanState::MissingBundle)
        {
            self.withdraw_wake();
        } else {
            if self
                .wake
                .as_ref()
                .is_some_and(|w| matches!(w.state(), WakeState::Unavailable | WakeState::Stopped))
            {
                self.wake = None;
                self.wake_retry = Instant::now() + Duration::from_secs(30);
            }
            if self.wake.is_none() && Instant::now() >= self.wake_retry {
                self.wake = WakeAdvertisement::start();
                self.wake_retry = Instant::now() + Duration::from_secs(30);
            }
        }
        let wake = self.wake.as_ref().map(WakeAdvertisement::state);
        let status = (state, wake, foreground);
        if self.last_status != Some(status) {
            self.last_status = Some(status);
            if std::env::var_os("NEARLANE_DIAGNOSTICS").is_some() {
                eprintln!("discovery: BLE scan={state:?} wake={wake:?} foreground={foreground}");
            }
        }
        if matches!(state, ScanState::Unavailable | ScanState::PoweredOff)
            && Instant::now() >= self.scan_retry
        {
            self.scan = None;
        }
        Text::new(match state {
            ScanState::Starting => "Allow Bluetooth access in the system dialog.",
            ScanState::Scanning
                if self
                    .wake
                    .as_ref()
                    .is_some_and(|w| w.state() == WakeState::Advertising) =>
            {
                "Bluetooth discovery and silent discovery signal are active."
            }
            ScanState::Scanning => {
                "Bluetooth discovery is active. Transfers need an available Wi-Fi endpoint."
            }
            ScanState::PoweredOff => "Bluetooth is turned off in system settings.",
            ScanState::MissingBundle => {
                "For Bluetooth on macOS, launch the installed Nearlane.app."
            }
            ScanState::Unavailable => "Bluetooth is unavailable. Wi-Fi discovery continues.",
        })
    }
}
