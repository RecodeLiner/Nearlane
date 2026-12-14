//! Explicitly scoped receiver. The worker owns trust, consent, IO and staging.
use nearlane_core::Text;
#[cfg(test)]
mod tests;
use crate::{
    Cancellation, ReceivedFile, TransferError,
    file::FileSink,
    session::{DeadlineSocket, Event, Session},
};
use nearlane_certificates::{OwnDeviceIdentity, PeerRole, RemoteCertificate, now_seconds};
use nearlane_discovery::{PrivateAdvertisement, match_incoming};
use nearlane_protocol::{
    secure::SecureChannel,
    wire::{self, ShareMessage},
};
use rand::RngCore as _;
use std::{
    collections::HashMap,
    fmt,
    net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

/// Stable Wi-Fi receiver port, matching the existing local Quick Share rule.
pub const RECEIVE_PORT: u16 = 7364;
const MAX_RECEIVE_BYTES: u64 = nearlane_core::MAX_FILE_BYTES;

/// Pending offer. Unpaired transfers always require manual code comparison.
#[derive(Clone)]
pub struct IncomingOffer {
    /// Authenticated name, empty for an unpaired peer.
    pub sender: String,
    /// A comparison code is never proof of account ownership.
    pub code: Option<u16>,
    /// First validated basename; the decision always covers all files.
    pub name: String,
    /// Total number of files covered by this decision.
    pub count: usize,
    /// Aggregate size, bounded by the shared transfer policy.
    pub bytes: u64,
}
impl IncomingOffer {
    /// Show the scope of consent even when a notification has only one line.
    pub fn label(&self) -> Text {
        if self.count == 1 {
            Text::literal(&self.name)
        } else {
            Text::with_args("Files: %1", [Text::literal(self.count)])
        }
    }
}
impl fmt::Debug for IncomingOffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IncomingOffer([REDACTED])")
    }
}
/// Safe receiver progress, independent of private identifiers and file contents.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceivePhase {
    /// Registering an encrypted LAN advertisement.
    Starting,
    /// Waiting for an own device, for at most ten minutes.
    Listening,
    /// Exchanging the plain request, UKEY2 and transport acceptance.
    Negotiating,
    /// Checking an incoming connection's account-backed keys.
    Verifying,
    /// A validated offer is waiting for the local policy decision.
    AwaitingConsent,
    /// Streaming an approved file into private temporary storage.
    Receiving {
        /// Bytes staged so far.
        bytes: u64,
        /// Approved total.
        total: u64,
    },
    /// Flushing/publishing the complete file without replacement.
    Saving,
}
impl ReceivePhase {
    /// Plain status text without names, credentials, paths or addresses.
    pub fn message(self) -> String {
        self.text().to_string()
    }

    /// Deferred text for a localized presentation layer.
    pub fn text(self) -> Text {
        match self {
            Self::Starting => Text::new("Starting private Wi-Fi reception…"),
            Self::Listening => Text::new("Ready to receive from your own devices."),
            Self::Negotiating => {
                Text::new("Establishing the incoming encrypted Nearby connection…")
            }
            Self::Verifying => Text::new("Verifying the incoming device's private keys…"),
            Self::AwaitingConsent => Text::new(
                "A verified own device wants to send files. Accept or decline the entire transfer.",
            ),
            Self::Receiving { bytes, total } => Text::with_args(
                "Receiving %1 of %2 bytes…",
                [Text::literal(bytes), Text::literal(total)],
            ),
            Self::Saving => Text::new("Saving the complete file…"),
        }
    }
}
/// Sanitized receiver failures; never provider text, keys or remote IO details.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceiveFailure {
    /// A safe transport checkpoint failed before any file offer.
    Handshake(nearlane_protocol::secure::ConnectionStep),
    /// Port unavailable, possibly occupied by another Quick Share client.
    Listen,
    /// No private IPv4 interface or mDNS announcement could be established.
    Advertisement,
    /// Current own-device credentials are unavailable or invalid.
    Identity,
    /// Unmatched or unverified peer; no offer or content is accepted.
    Untrusted,
    /// Unsupported, malformed or out-of-sequence input.
    Protocol,
    /// The peer proposed an unsupported set of attachments.
    UnsupportedOffer,
    /// The incoming offer was explicitly declined.
    Declined,
    /// Explicit cancellation or sign-out.
    Cancelled,
    /// A receiver/consent deadline or attempt bound was reached.
    TimedOut,
    /// Destination unavailable, file exists, or staging/saving failed.
    File,
    /// IO stopped before successful persistence.
    Connection,
    /// Files already published before a batch was interrupted.
    Partial {
        /// Count of completed files.
        saved: usize,
        /// Count originally accepted.
        total: usize,
    },
    /// Background worker could not start or stopped unexpectedly.
    Worker,
}
impl ReceiveFailure {
    /// Deferred, sanitized explanation for a localized presentation layer.
    pub fn text(&self) -> Text {
        match self {
            Self::Handshake(step) => Text::with_args(
                "Incoming connection failed at %1. No file was accepted.",
                [Text::literal(format!("{step:?}"))],
            ),
            Self::Listen => Text::new(
                "Could not open the receiving port. Close another Quick Share receiver and retry.",
            ),
            Self::Advertisement => Text::new(
                "Private Wi-Fi advertisement could not start. Check the local network and mDNS.",
            ),
            Self::Identity => {
                Text::new("Current own-device keys are unavailable. Prepare your devices again.")
            }
            Self::Untrusted => Text::new(
                "The incoming device could not be privately verified. No file was accepted.",
            ),
            Self::Protocol | Self::UnsupportedOffer => {
                Text::new("An unsupported incoming transfer was rejected.")
            }
            Self::Declined => Text::new("Transfer declined. No files were saved."),
            Self::Cancelled => Text::new(
                "Reception stopped. Incomplete temporary files are removed; completed files are kept.",
            ),
            Self::TimedOut => {
                Text::new("Private receiving expired. Start receiving again when ready.")
            }
            Self::File => Text::new(
                "Could not save the file without replacing an existing file. Choose a writable destination.",
            ),
            Self::Connection => {
                Text::new("The incoming connection stopped before the file was saved.")
            }
            Self::Partial { saved, total } => Text::with_args(
                "Transfer interrupted. Files saved: %1 of %2.",
                [Text::literal(saved), Text::literal(total)],
            ),
            Self::Worker => Text::new("The receiver worker stopped unexpectedly."),
        }
    }
}
impl fmt::Display for ReceiveFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.text().fmt(f)
    }
}
impl std::error::Error for ReceiveFailure {}

struct State {
    phase: ReceivePhase,
    offer: Option<IncomingOffer>,
}
/// One explicitly enabled receiving session. Drop cancels, shuts
/// down established IO and withdraws the advertisement as the worker finishes.
pub struct ReceiveJob {
    public: bool,
    stop: Cancellation,
    socket: Arc<Mutex<Option<TcpStream>>>,
    state: Arc<Mutex<State>>,
    decisions: mpsc::SyncSender<bool>,
    result: mpsc::Receiver<Result<Vec<ReceivedFile>, ReceiveFailure>>,
}
impl fmt::Debug for ReceiveJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ReceiveJob([REDACTED])")
    }
}
impl Drop for ReceiveJob {
    fn drop(&mut self) {
        self.cancel();
    }
}
impl ReceiveJob {
    /// Bind the LAN listener and start one private receiver worker. Never pass
    /// account tokens here; only current own-device certificate handles are used.
    pub fn start(
        identity: OwnDeviceIdentity,
        certificates: Vec<Arc<RemoteCertificate>>,
        directory: PathBuf,
        port: u16,
    ) -> Result<Self, ReceiveFailure> {
        validate_identity(&identity, &certificates)?;
        Self::spawn(Trust::Own(identity, certificates), directory, port)
    }
    /// Explicit, one-shot public reception. Never selected on a private verification failure.
    pub fn start_public(directory: PathBuf, port: u16) -> Result<Self, ReceiveFailure> {
        Self::spawn(Trust::Public, directory, port)
    }
    /// Public sessions may never use the saved auto-accept preference.
    pub fn is_public(&self) -> bool {
        self.public
    }
    fn spawn(trust: Trust, directory: PathBuf, port: u16) -> Result<Self, ReceiveFailure> {
        let public = matches!(trust, Trust::Public);
        let listener =
            TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).map_err(|_| ReceiveFailure::Listen)?;
        listener
            .set_nonblocking(true)
            .map_err(|_| ReceiveFailure::Listen)?;
        let port = listener
            .local_addr()
            .map_err(|_| ReceiveFailure::Listen)?
            .port();
        let stop = Cancellation::default();
        let state = Arc::new(Mutex::new(State {
            phase: ReceivePhase::Starting,
            offer: None,
        }));
        let socket = Arc::new(Mutex::new(None));
        let (decisions, input) = mpsc::sync_channel(1);
        let (tx, result) = mpsc::channel();
        let context = Context {
            trust,
            directory,
            stop: stop.clone(),
            state: Arc::clone(&state),
            decisions: input,
        };
        let worker_socket = Arc::clone(&socket);
        thread::Builder::new()
            .name("nearlane-receiver".into())
            .spawn(move || {
                let outcome = context.listen(listener, port, &worker_socket);
                let _ = tx.send(outcome);
            })
            .map_err(|_| ReceiveFailure::Worker)?;
        Ok(Self {
            public,
            stop,
            socket,
            state,
            decisions,
            result,
        })
    }
    /// Read only safe progress on the caller's thread.
    pub fn phase(&self) -> ReceivePhase {
        self.state
            .lock()
            .map(|s| s.phase)
            .unwrap_or(ReceivePhase::Starting)
    }
    /// Validated metadata; public peers still require manual code comparison.
    pub fn offer(&self) -> Option<IncomingOffer> {
        self.state.lock().ok().and_then(|s| s.offer.clone())
    }
    /// Only decide a pending offer. Never auto-approve a public session.
    pub fn decide(&self, accept: bool) -> bool {
        self.state
            .lock()
            .ok()
            .is_some_and(|s| s.phase == ReceivePhase::AwaitingConsent && s.offer.is_some())
            && self.decisions.try_send(accept).is_ok()
    }
    /// Cancel both listener lifetime and established blocking IO.
    pub fn cancel(&self) {
        self.stop.cancel();
        if let Ok(s) = self.socket.lock()
            && let Some(s) = s.as_ref()
        {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
    /// Terminal saved-file result; a lost outgoing ACK cannot undo persistence.
    pub fn poll(&self) -> Option<Result<Vec<ReceivedFile>, ReceiveFailure>> {
        match self.result.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(ReceiveFailure::Worker)),
        }
    }
}
fn validate_identity(
    identity: &OwnDeviceIdentity,
    certificates: &[Arc<RemoteCertificate>],
) -> Result<(), ReceiveFailure> {
    let now = now_seconds().map_err(|_| ReceiveFailure::Identity)?;
    if !identity.certificate.active_at(now)
        || certificates.is_empty()
        || certificates.len() > 256
        || !certificates
            .iter()
            .any(|c| c.for_own_device() && c.valid_at(now))
    {
        return Err(ReceiveFailure::Identity);
    }
    Ok(())
}
enum Trust {
    Own(OwnDeviceIdentity, Vec<Arc<RemoteCertificate>>),
    Public,
}
struct Context {
    trust: Trust,
    directory: PathBuf,
    stop: Cancellation,
    state: Arc<Mutex<State>>,
    decisions: mpsc::Receiver<bool>,
}
impl Context {
    fn phase(&self, phase: ReceivePhase) {
        if std::env::var_os("NEARLANE_DIAGNOSTICS").is_some() {
            eprintln!("receiver: phase {phase:?}");
        }
        if let Ok(mut s) = self.state.lock() {
            s.phase = phase;
        }
    }
    fn listen(
        &self,
        listener: TcpListener,
        port: u16,
        socket: &Mutex<Option<TcpStream>>,
    ) -> Result<Vec<ReceivedFile>, ReceiveFailure> {
        std::fs::create_dir_all(&self.directory).map_err(|_| ReceiveFailure::File)?;
        let mut bytes = [0; 4];
        rand::rngs::OsRng
            .try_fill_bytes(&mut bytes)
            .map_err(|_| ReceiveFailure::Worker)?;
        let alphabet = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
        let endpoint = bytes.map(|b| alphabet[b as usize % alphabet.len()]);
        let advertisement = match &self.trust {
            Trust::Own(identity, _) => {
                PrivateAdvertisement::start(endpoint, identity.advertisement, port)
            }
            Trust::Public => {
                let mut random = [0; 16];
                rand::rngs::OsRng
                    .try_fill_bytes(&mut random)
                    .map_err(|_| ReceiveFailure::Worker)?;
                PrivateAdvertisement::start_public(endpoint, random, port)
            }
        }
        .map_err(|_| ReceiveFailure::Advertisement)?;
        let announcement = Instant::now() + Duration::from_secs(5);
        loop {
            if self.stop.is_cancelled() {
                return Err(ReceiveFailure::Cancelled);
            }
            if advertisement
                .announced(Duration::from_millis(100))
                .map_err(|_| ReceiveFailure::Advertisement)?
            {
                break;
            }
            if Instant::now() >= announcement {
                return Err(ReceiveFailure::Advertisement);
            }
        }
        let deadline = Instant::now() + Duration::from_secs(600);
        let mut attempts = 0;
        self.phase(ReceivePhase::Listening);
        while Instant::now() < deadline && attempts < 16 {
            if self.stop.is_cancelled() {
                return Err(ReceiveFailure::Cancelled);
            }
            if let Trust::Own(identity, certificates) = &self.trust {
                validate_identity(identity, certificates)?;
            }
            match listener.accept() {
                Ok((stream, addr)) => {
                    if !matches!(addr.ip(), IpAddr::V4(v) if v.is_private() || v.is_link_local()) {
                        continue;
                    }
                    attempts += 1;
                    let copy = stream.try_clone().map_err(|_| ReceiveFailure::Connection)?;
                    *socket.lock().map_err(|_| ReceiveFailure::Worker)? = Some(copy);
                    if matches!(self.trust, Trust::Public) {
                        // One connection per explicit public window; withdraw before blocking IO.
                        drop(advertisement);
                        drop(listener);
                        return self.receive(stream);
                    }
                    let outcome = self.receive(stream);
                    if std::env::var_os("NEARLANE_DIAGNOSTICS").is_some()
                        && let Err(error) = &outcome
                    {
                        eprintln!("receiver: rejected {error:?}");
                    }
                    *socket.lock().map_err(|_| ReceiveFailure::Worker)? = None;
                    match outcome {
                        Err(
                            ReceiveFailure::Untrusted
                            | ReceiveFailure::Protocol
                            | ReceiveFailure::Connection
                            | ReceiveFailure::Handshake(_),
                        ) if self.state.lock().is_ok_and(|s| s.offer.is_none()) => {
                            self.phase(ReceivePhase::Listening);
                        }
                        result => return result,
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(100))
                }
                Err(_) => return Err(ReceiveFailure::Listen),
            }
        }
        Err(ReceiveFailure::TimedOut)
    }
    fn receive(&self, stream: TcpStream) -> Result<Vec<ReceivedFile>, ReceiveFailure> {
        self.phase(ReceivePhase::Negotiating);
        stream
            .set_nodelay(true)
            .map_err(|_| ReceiveFailure::Connection)?;
        let (channel, info) = SecureChannel::respond_nearby(DeadlineSocket::handshake(stream))
            .map_err(|e| match e {
                nearlane_protocol::secure::ChannelError::Prelude(step) => {
                    ReceiveFailure::Handshake(step)
                }
                _ => ReceiveFailure::Connection,
            })?;
        self.phase(ReceivePhase::Verifying);
        let mut session = Session::new(channel, self.stop.clone());
        let (sender, code) = match &self.trust {
            Trust::Own(identity, certificates) => {
                let (remote, sender) =
                    match_incoming(&info, certificates).ok_or(ReceiveFailure::Untrusted)?;
                session
                    .verify(&identity.certificate, &remote, PeerRole::Receiver)
                    .map_err(|_| ReceiveFailure::Untrusted)?;
                if std::env::var_os("NEARLANE_DIAGNOSTICS").is_some() {
                    eprintln!("receiver: mutual private verification passed");
                }
                (sender, None)
            }
            Trust::Public => (
                String::new(),
                Some(session.pair_by_code().map_err(protocol)?),
            ),
        };
        session.begin_receive_consent();
        let mut read_control = || {
            let bytes = session.read_bytes().map_err(protocol)?;
            if std::env::var_os("NEARLANE_DIAGNOSTICS").is_some() {
                eprintln!("receiver: {}", wire::diagnostic_share_shape(&bytes));
            }
            Ok::<_, ReceiveFailure>(wire::decode_share(&bytes))
        };
        // Android self-share can send its own ACCEPT before the introduction.
        // Ignore exactly one after mutual verification. It never authorizes
        // content, extends the deadline or substitutes for the local decision.
        let mut message = read_control()?;
        if matches!(self.trust, Trust::Own(..)) && matches!(message, Ok(ShareMessage::Accepted)) {
            message = read_control()?;
        }
        if matches!(message, Ok(ShareMessage::Cancel | ShareMessage::Rejected)) {
            return Err(ReceiveFailure::Cancelled);
        }
        let (offers, total) = message.and_then(parse_offer).map_err(|error| {
            if std::env::var_os("NEARLANE_DIAGNOSTICS").is_some() {
                eprintln!("receiver: introduction rejected {error:?}");
            }
            if let Ok(rejection) = wire::encode_share(&ShareMessage::Rejected) {
                let _ = session.send_bytes(rejection);
            }
            ReceiveFailure::UnsupportedOffer
        })?;
        {
            let mut s = self.state.lock().map_err(|_| ReceiveFailure::Worker)?;
            s.offer = Some(IncomingOffer {
                sender,
                code,
                name: offers[0].name.clone(),
                count: offers.len(),
                bytes: total,
            });
            s.phase = ReceivePhase::AwaitingConsent;
        }
        self.phase(ReceivePhase::AwaitingConsent);
        let accepted = self.consent(&mut session, &offers)?;
        if !accepted {
            let _ = session.send_bytes(
                wire::encode_share(&ShareMessage::Rejected)
                    .map_err(|_| ReceiveFailure::Protocol)?,
            );
            return Err(ReceiveFailure::Declined);
        }
        if self.stop.is_cancelled() {
            return Err(ReceiveFailure::Cancelled);
        }
        let mut saved = Vec::with_capacity(offers.len());
        if let Err(error) = self.receive_files(&mut session, &offers, total, &mut saved) {
            return Err(if saved.is_empty() {
                error
            } else {
                ReceiveFailure::Partial {
                    saved: saved.len(),
                    total: offers.len(),
                }
            });
        }
        session.finish();
        Ok(saved)
    }

    fn receive_files(
        &self,
        session: &mut Session,
        offers: &[crate::FileOffer],
        total: u64,
        saved: &mut Vec<ReceivedFile>,
    ) -> Result<(), ReceiveFailure> {
        // Bound open temporary files by the validated introduction count. Completed
        // IDs are removed, so late chunks cannot reopen a published destination.
        let mut sinks = HashMap::with_capacity(offers.len());
        for offer in offers {
            let sink = FileSink::new(offer, &self.directory, MAX_RECEIVE_BYTES)
                .map_err(|_| ReceiveFailure::File)?;
            sinks.insert(offer.payload_id, sink);
        }
        let mut bytes = 0;
        session
            .send_bytes(
                wire::encode_share(&ShareMessage::Accepted)
                    .map_err(|_| ReceiveFailure::Protocol)?,
            )
            .map_err(protocol)?;
        session.begin_file_transfer();
        self.phase(ReceivePhase::Receiving { bytes, total });
        while !sinks.is_empty() {
            match session.next().map_err(protocol)? {
                Event::Ack(_) => {}
                Event::Bytes(bytes) => match wire::decode_share(&bytes) {
                    Ok(ShareMessage::Accepted) => {}
                    Ok(ShareMessage::Introduction(repeated)) if repeated == offers => {}
                    Ok(ShareMessage::Cancel | ShareMessage::Rejected) => {
                        return Err(ReceiveFailure::Cancelled);
                    }
                    _ if wire::is_progress(&bytes) => {}
                    _ => return Err(ReceiveFailure::Protocol),
                },
                Event::File(chunk) => {
                    let sink = sinks.get_mut(&chunk.id).ok_or(ReceiveFailure::Protocol)?;
                    let done = sink.apply(&chunk).map_err(|error| match error {
                        TransferError::Io(_) => ReceiveFailure::File,
                        _ => ReceiveFailure::Protocol,
                    })?;
                    session.file_progress();
                    bytes += chunk.body.len() as u64;
                    self.phase(ReceivePhase::Receiving { bytes, total });
                    if done {
                        if self.stop.is_cancelled() {
                            return Err(ReceiveFailure::Cancelled);
                        }
                        let sink = sinks.remove(&chunk.id).ok_or(ReceiveFailure::Protocol)?;
                        if sinks.is_empty() {
                            self.phase(ReceivePhase::Saving);
                        }
                        saved.push(sink.finish_unique().map_err(|_| ReceiveFailure::File)?);
                        // A lost final receipt cannot undo successful persistence.
                        let ack = session.acknowledge_file(chunk.id);
                        if !sinks.is_empty() {
                            ack.map_err(protocol)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
    fn consent(
        &self,
        session: &mut Session,
        offer: &[crate::FileOffer],
    ) -> Result<bool, ReceiveFailure> {
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut ping = Instant::now();
        while Instant::now() < deadline {
            if self.stop.is_cancelled() {
                return Err(ReceiveFailure::Cancelled);
            }
            if let Ok(accepted) = self.decisions.try_recv() {
                return Ok(accepted);
            }
            session.poll_consent_control(offer).map_err(protocol)?;
            if ping.elapsed() >= Duration::from_secs(5) {
                session.ping().map_err(protocol)?;
                ping = Instant::now();
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(false)
    }
}
fn parse_offer(message: ShareMessage) -> Result<(Vec<crate::FileOffer>, u64), wire::WireError> {
    let ShareMessage::Introduction(files) = message else {
        return Err(wire::WireError::Unsupported);
    };
    let mut total = 0u64;
    for file in &files {
        crate::validate_filename(&file.name).map_err(|_| wire::WireError::Invalid)?;
        total = total
            .checked_add(file.size)
            .filter(|n| *n <= MAX_RECEIVE_BYTES)
            .ok_or(wire::WireError::Size)?;
    }
    Ok((files, total))
}
fn protocol(error: TransferError) -> ReceiveFailure {
    match error {
        TransferError::Cancelled => ReceiveFailure::Cancelled,
        TransferError::Io(_) | TransferError::Channel(_) => ReceiveFailure::Connection,
        _ => ReceiveFailure::Protocol,
    }
}
