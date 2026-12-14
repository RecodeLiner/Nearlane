//! Continuous bounded discovery with replaceable snapshots, never an event queue.
use super::*;
use std::sync::Mutex;

/// A passive DNS-SD browser with distinct private and public snapshot types.
pub struct Watch<T = OwnDevice> {
    cancelled: Arc<AtomicBool>,
    snapshot: Arc<Mutex<Result<Vec<T>, DiscoveryError>>>,
    recent: fn(&T) -> bool,
}
impl<T> fmt::Debug for Watch<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Watch([REDACTED])")
    }
}
impl<T> Drop for Watch<T> {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}
impl Watch {
    /// Start continuous private discovery using only the current trusted cache.
    pub fn start(certificates: Vec<Arc<RemoteCertificate>>) -> Result<Self, DiscoveryError> {
        let now = now_seconds().map_err(|_| DiscoveryError::NoCertificates)?;
        if certificates.len() > 256 {
            return Err(DiscoveryError::Limit);
        }
        // Keep the account's upcoming rotation keys. identify() checks the
        // validity window at each announcement, not just at watch startup.
        if !certificates
            .iter()
            .any(|c| c.for_own_device() && c.valid_at(now))
        {
            return Err(DiscoveryError::NoCertificates);
        }
        // Local receivers are deliberately not in the peer certificate cache.
        // Classify their echo separately without logging addresses or names.
        let diagnostics = std::env::var_os("NEARLANE_DIAGNOSTICS").map(|_| {
            let active = certificates
                .iter()
                .filter(|c| c.for_own_device() && c.valid_at(now))
                .count();
            eprintln!("discovery: active peer certificates={active}");
            if_addrs::get_if_addrs().ok()
        });
        Self::spawn(
            move |info, ty| {
                let device = identify(info, ty, &certificates);
                if let Some(interfaces) = &diagnostics {
                    let addresses = info.get_addresses_v4();
                    let source = match interfaces {
                        _ if addresses.is_empty() => "no-ipv4",
                        None => "unknown",
                        Some(local) if local.iter().any(|i| matches!(i.ip(),std::net::IpAddr::V4(ip) if addresses.contains(&ip))) => "local",
                        Some(_) => "remote",
                    };
                    let result = if device.is_some() {
                        "matched"
                    } else if source == "local" {
                        "self-address"
                    } else if let Some((ad, _)) = resolve_lan(info, ty) {
                        if ad.untrusted_name.is_some() {
                            "named-unmatched"
                        } else {
                            "private-unmatched"
                        }
                    } else {
                        "invalid-or-unroutable"
                    };
                    eprintln!("discovery: LAN source={source} result={result}");
                }
                device
            },
            OwnDevice::is_recent,
        )
    }
}
impl Watch<PublicDevice> {
    /// Browse only named advertisements. Never opens a TCP connection or advertises.
    pub fn public() -> Result<Self, DiscoveryError> {
        Self::spawn(public_device, PublicDevice::is_recent)
    }
}
impl<T: Send + Clone + 'static> Watch<T> {
    fn spawn(
        resolve: impl Fn(&ResolvedService, &str) -> Option<T> + Send + 'static,
        recent: fn(&T) -> bool,
    ) -> Result<Self, DiscoveryError> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let snapshot = Arc::new(Mutex::new(Ok(Vec::new())));
        let stop = Arc::clone(&cancelled);
        let output = Arc::clone(&snapshot);
        std::thread::Builder::new()
            .name("nearlane-watch".into())
            .spawn(move || {
                if let Err(error) = run(resolve, recent, &stop, &output) {
                    let _ = output.lock().map(|mut s| *s = Err(error));
                }
            })
            .map_err(|_| DiscoveryError::Worker)?;
        Ok(Self {
            cancelled,
            snapshot,
            recent,
        })
    }
    /// Replaceable bounded snapshot; stale endpoints are never returned.
    pub fn snapshot(&self) -> Result<Vec<T>, DiscoveryError> {
        self.snapshot
            .lock()
            .map_err(|_| DiscoveryError::Worker)?
            .as_ref()
            .map(|v| v.iter().filter(|d| (self.recent)(d)).cloned().collect())
            .map_err(|e| *e)
    }
}

fn run<T: Clone>(
    resolve: impl Fn(&ResolvedService, &str) -> Option<T>,
    recent: fn(&T) -> bool,
    stop: &AtomicBool,
    output: &Mutex<Result<Vec<T>, DiscoveryError>>,
) -> Result<(), DiscoveryError> {
    let daemon = Daemon(ServiceDaemon::new().map_err(|_| DiscoveryError::Network)?);
    let ty = advertisement::service_type();
    let events = daemon.0.browse(&ty).map_err(|_| DiscoveryError::Network)?;
    let mut devices: Vec<(String, T)> = Vec::new();
    let mut epoch = Instant::now();
    let mut processed = 0;
    while !stop.load(Ordering::Acquire) {
        if epoch.elapsed() >= Duration::from_secs(60) {
            epoch = Instant::now();
            processed = 0;
        }
        match events.recv_timeout(Duration::from_millis(100)) {
            Ok(event) => {
                processed += 1;
                if processed > 1024 {
                    return Err(DiscoveryError::Limit);
                }
                match event {
                    ServiceEvent::ServiceResolved(info) => {
                        let name = info.get_fullname();
                        if let Some(device) = resolve(&info, &ty) {
                            if let Some((_, old)) = devices
                                .iter_mut()
                                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                            {
                                *old = device;
                            } else if devices.len() < 32 {
                                devices.push((name.into(), device));
                            } else {
                                return Err(DiscoveryError::Limit);
                            }
                        } else {
                            devices.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
                        }
                    }
                    ServiceEvent::ServiceRemoved(_, name) => {
                        devices.retain(|(n, _)| !n.eq_ignore_ascii_case(&name))
                    }
                    _ => {}
                }
            }
            Err(_) if events.is_disconnected() => return Err(DiscoveryError::Network),
            _ => {}
        }
        devices.retain(|(_, d)| recent(d));
        *output.lock().map_err(|_| DiscoveryError::Worker)? =
            Ok(devices.iter().map(|(_, d)| d.clone()).collect());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_trust_cache_never_starts_network_watch() {
        assert!(matches!(
            Watch::start(Vec::new()),
            Err(DiscoveryError::NoCertificates)
        ));
    }

    #[test]
    #[ignore = "Opt-in native continuous discovery of an owned synthetic advertisement"]
    #[allow(clippy::unwrap_used)]
    fn native_watch_tracks_appearance_and_withdrawal() {
        use nearlane_certificates::{DeviceMetadata, LocalCertificate};
        let mut local = LocalCertificate::generate(
            DeviceMetadata::named("Synthetic watch device").unwrap(),
            nearlane_core::Visibility::OwnDevices,
            now_seconds().unwrap(),
        )
        .unwrap();
        let key = local.advertisement_key().unwrap();
        let certificate =
            Arc::new(RemoteCertificate::decode(&local.publication_bytes().unwrap()).unwrap());
        let listener = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let publication =
            PrivateAdvertisement::start(*b"NWAT", key, listener.local_addr().unwrap().port())
                .unwrap();
        let watch = Watch::start(vec![certificate]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        while watch.snapshot().unwrap().is_empty() {
            assert!(
                Instant::now() < deadline,
                "Owned advertisement was not found"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(
            watch.snapshot().unwrap()[0].name(),
            "Synthetic watch device"
        );
        drop(publication);
        let deadline = Instant::now() + Duration::from_secs(8);
        while !watch.snapshot().unwrap().is_empty() {
            assert!(
                Instant::now() < deadline,
                "Withdrawn endpoint stayed visible"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
