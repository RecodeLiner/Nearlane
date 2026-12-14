# Security boundary

This is a research prototype, not a security-audited sharing application.

Browser OAuth is opt-in; no file-transfer listener is currently exposed. A login
binds only IPv4 loopback on an OS-assigned port before opening the system browser.
It has a five-minute deadline, bounded HTTP requests, a short per-connection
deadline, exact Host/path validation and no Origin/body/transfer-encoding support.
Independent random state and S256 PKCE bind the callback to this attempt. Stray
requests do not consume it; provider denial requires matching state as well.

Codes go only to the fixed Google HTTPS token endpoint, with TLS validation,
redirects disabled, connection/request timeouts and a 64 KiB response limit.
The session requires the exact sharing scope and expires locally. Cancellation
discards late results. The worker may finish an already-sent HTTPS request within
its 20-second timeout, but cannot restore the cancelled session.

The desktop view receives status and capability flags. The account worker retains
configuration, authorization URLs and codes. Access tokens stay in memory. Refresh tokens are persisted only
in the OS credential store, scoped to this application and a hash of the local
OAuth client ID. There is no plaintext-file fallback. Closing the app preserves
offline access; Sign out queues deletion of this app's vault entry and does not
revoke provider consent. Secrets redact Debug and use zeroizing owned strings. This does not
guarantee secrets are absent from all allocator, parser, TLS or OS copies.

After sign-in, a separate worker prepares three temporary SELF
certificates and exchanges them with the fixed TLS origin nearby.googleapis.com
using gRPC with validated roots and real trailer/status handling. No configurable
API origin, proxy callback, account cookies or plaintext transport is accepted.
Only numeric gRPC failure codes reach the UI; provider error text is discarded.
Queries are limited to eight pages, 256 records, 4 MiB of credential data and a
1 MiB decoded RPC message. Only own-device certificates enter this cache. No
remote record alone enables discovery, trust or file transfer.

The new cryptographic module follows Google's public Nearby certificate code:
P-256 signatures, HKDF-SHA256, AES-CTR discovery keys and AES-GCM metadata.
Private signing keys are never published. Symmetric discovery keys are included
in the sharing credential sent to Google, as the protocol requires, and must
also stay out of logs and untrusted application surfaces. All local keys, salts
and downloaded certificates are session-only. Certificate keys/metadata are
immutable to avoid AES-GCM nonce reuse with changed plaintext.

Sign-out first removes local visibility/trust, then asks the server to replace
this process-owned resource's SELF credentials with an empty list. This is an
experimental withdrawal request, not a verified server deletion guarantee.
Keep the process running while cleanup finishes. Without confirmed cleanup,
credentials may remain at Google for up to nine days plus two hours. Signing out
never changes another device's resource or revokes the shared OAuth project.

Local-only examination/reuse of the official desktop application configuration is
explicitly authorized for this research. Only the previously hashed artifact is accepted
by the importer. Its output is a private runtime application JSON outside Git/Nix outputs
(Unix directory 0700, file 0600). This is an interoperability experiment, not a claim of
provider authorization. Never distribute this local configuration.

The core must stay hidden when an authentication feature is unavailable. A
contact is a cryptographic account identity, not a friendly name, MAC address or
Bluetooth pairing. Receiving a signed-in account identifier does not prove
contact certificate distribution works.

The desktop explicitly starts saved-login restoration; the service constructor,
Offline CLI diagnostics and normal test suites do not access the vault or
auto-login. The explicit `send-own --device EXACT_NAME FILE` command restores
only this app's saved grant, prepares own-device credentials and performs the
same private discovery and send flow as the desktop. It never starts browser
authorization or picks a similar/ambiguous device name. Run only one app instance
when using the same saved registration.
Linux uses encrypted Secret Service sessions through the pure Rust backend;
macOS/Windows use their native keyring adapters and remain locally untested.
The persisted record is bounded, versioned and requires the exact sharing scope.
It contains only the refresh token and ten-character device registration ID,
never the access token, signing keys, downloaded certificate cache or client secret.
Renewal uses the same fixed HTTPS token endpoint and timeouts as code exchange.
Omitted refresh scope/token may inherit the previous validated values; an
explicitly conflicting scope fails. Transient errors keep offline access;
invalid_grant discards it. A serial worker orders saving, renewal and deletion,
and per-operation generations prevent late completion from restoring sign-out
within this process. Keep one active Nearlane instance while changing accounts.
Keep the app open until vault deletion and remote cleanup finish; neither can
complete after process termination. A locked vault can require desktop interaction.
Sign-out resets
sharing visibility/trust before dropping the session and prevents late callbacks
from restoring it. Provider-wide revocation is not performed as ordinary logout.

The file engine uses pinned public Google UKEY2/D2D sources with RustCrypto.
Framing bounds apply before allocation; a failed integrity/sequence check makes
the channel unusable.

### Explicit unpaired LAN sessions

The public browser is a separate, user-initiated two-minute DNS-SD search.
Displayed names and advertised endpoints are untrusted. Choosing a public target
reveals the generic name Nearlane and sends file metadata over the encrypted
but not yet authenticated channel. Do not select sensitive filenames for
untrusted recipients. No public receiver is started by searching or sending.

Public reception advertises Nearlane with random metadata for one connection
(up to ten minutes), not an account identifier or hostname. Any LAN peer can
consume that opportunity, including by disconnecting. No automatic retry into
public visibility is allowed. Only an explicitly configured private receiver
can resume in the background. Public peers exchange random paired-key fields
and UNABLE, not SUCCESS. The four-digit comparison code is derived from the
UKEY2 session using signed byte arithmetic as in Google's Nearby
`sharing/share_session.cc`. It is not proof of account ownership. Compare both
screens independently and decline mismatches. Public receiving requires a
manual in-app decision; auto-approval and notification actions are disabled.
Sending requires local confirmation and remote acceptance before file content.

### Own devices

The private outgoing operation connects only to a recently
certificate-matched own-device candidate and requires mutual role-bound paired-key
verification. It does not authenticate arbitrary Google contacts. The desktop
advertises an own-device-only receiver after authorized private setup by default;
reception can be disabled in settings. No plaintext device name is published.

Explicit private device search browses only the NearbySharing DNS-SD service
for 20 seconds, with limits of 1024 events and 32 candidate endpoints. It does not
make TCP connections, register a service or open a file receiver. The initial
adapter retains private/link-local IPv4 candidates only. Sharing advertisement
metadata must pass current own-device certificate commitment and AES-GCM checks;
publicly advertised names are never used. Candidate names use plain-text
rendering. Matching metadata is not live identity proof: an old advertisement
can be replayed, and connection destinations still require paired-key validation.
Stop, sign-out, session expiry and retry clear candidates and cancel discovery;
late results cannot restore them. Certificate references held by a cancelled
worker are released as it finishes, rather than copied to disk or exposed to UI.

The certificate inventory exposes only temporary row numbers, public validity,
locally owned-key labels and names authenticated by discovery. It never exposes
raw IDs, symmetric keys or guesses about unidentified/future rotation certificates.
Google's published schema explicitly says metadata_encryption_key is withheld
from certificate downloads; the full device list cannot be derived from those
records alone. Names and dates are rendered as plain text and discarded at sign-out.

The local file harness now exchanges paired-key proofs bound to UKEY2 token and
sender/receiver roles, plus explicit successful peer results. Credentials are
synthetic and locally distributed by the harness. This tests the new verifier
and frame shapes, not Google-backed peer identity or a full Android connection.

The private incoming worker accepts private/link-local IPv4 peers only and requires
matched active own-device metadata plus full mutual private proofs. Only then
may the introduction and a local consent prompt be displayed. No file content
is accepted before the policy decision. A single decision covers the entire
validated file list (up to 256 files, 64 GiB total, 64 KiB control limit).
Completed files are published individually without replacement; conflicting
names receive numbered suffixes. Partial transfers retain only completed files.
The desktop defaults to automatic approval of verified own-device offers;
optional per-transfer confirmation uses the same decision gate. The listener
uses a ten-minute waiting window, sixteen attempt bound, fifteen-second absolute
preflight budget and sixty-second consent window. Each session has its own
socket/cancellation/decision state; late decisions cannot authorize a new session.
File completion uses the existing staging/sync/non-overwrite sink. Stop/sign-out
and session loss shut down established IO and withdraw the advertisement as the
worker finishes. Completed files remain; incomplete staging is removed. The
outgoing operation temporarily cancels an idle listener, waits up to five seconds
for its signing handle to be released, then resumes configured reception after
sending. The selected peer is captured before waiting, so discovery list changes
cannot change the recipient. Active incoming sessions block outgoing transfers;
certificate regeneration remains blocked while receiving.
An opt-in diagnostic switch records only phase enums and safe failure categories.
Successful Android-to-PC saving was confirmed after the interleaved Android
control messages were implemented. See docs/research/native-incoming.md.

The follow-up desktop background mode continuously browses only the same private
service and trusted cache, with 32-peer snapshots and 1024-event/minute bounds.
It never queues unbounded updates or probes arbitrary peers. Local advertisements
are excluded from outgoing results. Desktop reception is enabled by default
after successful login/private setup, and offers from verified own devices are
automatically approved by default. Both settings and the local destination are
saved atomically in the shared platform preferences JSON; no credentials or trust
data are saved there. Legacy Linux Qt settings migrate once. CLI/service
construction stays offline with explicit consent. Sign-out/session loss/quit stop
workers; saved preferences alone cannot establish trust or revive a session.
Stop receiving persists disabled visibility. Storage/listener/identity failures
stop retries until an explicit retry or app restart.

When confirmation is enabled, Linux native notification actions are scoped to the
returned server ID, a random per-notification action key and a monotonic service-offer
generation. Expiry, cancellation and stale actions cannot approve a later file. The
sender/file name and byte count are shown only after private verification; markup is
escaped. Completed-file notifications are generic. No notification includes paths,
account grants, keys or file content. Servers without action support fall back to the
application consent UI. The desktop's default destination uses the OS Downloads location
plus Nearlane, created only when reception is enabled; remote data cannot choose that
folder. Native KDE checks verified tray availability, close/show behavior, the default
destination after login cancellation/sign-out, and notification invocation. A native
continuous-watch test verified appearance and withdrawal of only an owned synthetic
advertisement, without account access. Cross-platform tray/radio behavior remains
untested. Private BLE discovery on Linux is verified with the Android screen off;
screen-off Wi-Fi bootstrap is not. The outgoing desktop operation opens only an
explicitly selected regular file, up to 64 GiB, on a worker. Unix source opens are
nonblocking and refuse symlinks. Its connection prelude is plain request, UKEY2, then
mutual plain acceptance before encryption. Only after private proof may an introduction
be sent; only after receiver acceptance may file content be sent. Selected destinations
expire after 120 seconds; no peer-supplied address or Wi-Fi upgrade is followed. Control
fragments, payload IDs and counts are bounded, keep-alives are answered during upload,
and an absolute socket deadline bounds partial trickle frames. The frame deadline is
reset only at a complete encrypted-frame boundary. During file streaming, validated file
progress renews a separate 90-second idle budget, with a finite 24-hour total budget;
keep-alives cannot renew it. The sender reads 64 KiB at a time. The receiver
accepts encrypted file frames up to 1 MiB after private verification and consent.
This covers the entire frame, including encryption and protobuf overhead. The
four-byte length prefix is separate. The receiver checks the length before
allocation and applies smaller budgets to handshake, pre-consent and control
traffic. A
per-minute control budget replaces a lifetime frame count, so file data above 512 MiB
does not exhaust a control limit. Storage write failures stop reception and remove
incomplete staging. Only a matching file ACK after EOF confirms delivery. Legacy
acceptance without this optional feature is supported and never weakens mutual private
proof. No payload ACK is sent when not negotiated. A five-second post-EOF grace period
for such peers prevents keep-alives from prolonging an impossible receipt wait. The
bounded safe-close exchange follows confirmed or unconfirmed EOF; it cannot undo an ACK
or turn an unconfirmed upload into confirmed delivery. Chunks carry monotonic indices
and a separate terminal chunk matching the public sender. Cancellation/sign-out shut
down the established socket and discard late results. Slow filesystem operations are
outside socket cancellation guarantees. Full outgoing automated tests use simulated
owned peers. An authorized test on a real Android phone confirmed that a 94-byte text
file was received and opens after mutual private verification and receiver acceptance.
The phone advertised version 4 and closed without a file receipt. Screen-off Wi-Fi
bootstrap and large-file Android delivery are not verified.

On Linux the BlueZ adapter requests LE transport only and filters FEF3 in
process because an advertised service-data UUID need not appear in the UUID
list. Other platforms use btleplug. Only bounded FEF3 hints are forwarded, matched to current own-device
certificates in Rust before a name is exposed. Bluetooth local names/addresses
are not trusted and no BLE-only hint is a send target. Full Wi-Fi live proofs
remain required. Linux's optional silent FE2C discovery signal carries no account
identifier; it never enables public receiving or pairs with unknown devices.
It is scoped to an authorized foreground Send surface and its own bounded BlueZ
lease. The shared scanner uses native CoreBluetooth on macOS, but the public
Apple API cannot emit this raw wake packet; that capability is not claimed there.
Radio/OS errors do not cause a public fallback or alter global Bluetooth power.
See docs/research/native-outgoing.md.

The file sink enforces size/ID/type/offset/EOF
consistency, rejects remote paths/device names and stages into a private random
file. Completion publishes without replacing existing paths, including symlinks.
Earlier errors/cancellation drop staged files. A lost ACK can leave a complete
file saved without confirmed delivery at the sender. Caller IO deadlines bound
stalled reads/writes; cancellation is checked between frames. Resume, folders,
multi-file transactions and production consent/space-management are not ready.

Never upload account tokens or full traffic captures to public issues. This
repository has no public remote or private reporting channel configured yet.

## Runtime application configuration

The packaged desktop and CLI resolve application parameters at runtime, not from
the repository or current working directory. Linux uses XDG_CONFIG_HOME/nearlane
(or HOME/.config/nearlane); macOS uses HOME/Library/Application Support/Nearlane;
Windows uses APPDATA/Nearlane. An explicit NEARLANE_OAUTH_CONFIG must be absolute;
an invalid override does not fall back to another identity. No build expression
contains imported values, and the Nix package includes only the importer code.

UI import validates a bounded local JSON before writing, keeps only application
parameters and the fixed scope, and atomically replaces the destination using a
private same-directory temporary file. Invalid input or persistence failure leaves
the previous account configuration intact. The source file remains untouched.
Destination symlinks, writable-by-others directories and paths resolving into the
Nix store are rejected. Unix reads reject non-regular files without blocking.
Other opaque desktop JSON fields are not persisted; account tokens remain in the
OS credential store. Changing identity while authorized or busy is refused.
The CLI importer publishes exclusively and never replaces an existing file.

## Frontend boundary

The application controller owns the service, OS browser dispatch, preferences,
Bluetooth lifetime and scoped notification actions on a dedicated thread. The
Slint adapter renders immutable snapshots and enqueues bounded typed commands.
Snapshots exclude authorization URLs, grants, keys, certificate IDs and peer
addresses. Incoming decisions carry the displayed request ID; stale decisions
remain subject to the service gate. Send selections carry a process-local list
generation; endpoint/certificate changes invalidate older selections even when
displayed names happen to match. Dropping or explicitly stopping the application
withdraws workers without signing out or erasing the saved grant.

Isolated controller startup never restores an account grant, opens a browser,
starts native Bluetooth or presents OS notifications. Explicit login smoke
commands bind only a local callback listener and then cancel it. Preview fixtures
are confined to an explicit headless launch with temporary configuration.
