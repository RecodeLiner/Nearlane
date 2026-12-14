# Bluetooth-assisted Wi-Fi discovery - 2026-11-16

Scope: find a background Android device with Bluetooth,
then transfer files over Wi-Fi. No Bluetooth file socket or network upgrade.

## Windows FastInit comparison

The Google update response for the supplied bootstrapper again selected
1.0.2757.0. Setup, MSI and NearbyShareExe matched the hashes in
[the artifact chain](2026-11-14-auth.md). No Windows code was executed.

Static inference for that PE only (RVAs): the Windows FastInit beacon setup
at 0x4a482e initializes the two optional sections as absent and power to -66;
0x4a494e sets the two final flags to 1 and 0 before calling the writer at
0x4a3600. The writer emits the little-endian FE2C UUID, model ID, mode byte,
negated power, two nine-byte slots (zero when absent), and flags in bits 7/6.
The resulting **silent** variant has 24 bytes after the UUID, power 0x42 and
footer 0x80. Nearlane now requests that variant as Service Data alone. The
first extended trial had power zero. The compact trial below omitted the slots
and footer. Neither elicited a usable remote endpoint in the reported tests.

This is not a capture. Neither mode selection at runtime nor an Android DNS-SD
response follows from static analysis. Windows also contains BLE GATT socket,
Bluetooth Classic and Wi-Fi LAN discovery paths; their presence does not tell
us which path a particular transfer uses. Nearlane still requires a verified
LAN destination for private sending.

## Earlier compact silent FastInit trial

The desktop previously requested both the FE2C UUID list entry and FE2C service data
in its BlueZ broadcast. The former 24-byte payload plus its AD header and UUID
used 28 bytes before adding the separate 4-byte UUID list, exceeding the
31-byte legacy limit. The compact silent V1 payload is five bytes including
model ID, silent metadata and adjusted power magnitude 66. It contains no
certificate claim, UWB address, extended advertising flags or account data.
Wire references: Chromium [advertiser](https://github.com/chromium/chromium/blob/41758c220e7cb89230f60c5061e840844472d8f1/chrome/browser/nearby_sharing/fast_initiation/fast_initiation_advertiser.cc)
and [test vectors](https://github.com/chromium/chromium/blob/41758c220e7cb89230f60c5061e840844472d8f1/chrome/browser/nearby_sharing/fast_initiation/fast_initiation_advertiser_unittest.cc).
A BlueZ registration or mock test does not prove that the phone received it
or that Android will publish a private LAN endpoint.

## Linux service-data filtering

BlueZ 5.87 checks the `UUIDs` discovery filter against the EIR service list
([adapter.c](https://github.com/bluez/bluez/blob/5.87/src/adapter.c), `is_filter_match`).
The parser stores Service Data separately
([eir.c](https://github.com/bluez/bluez/blob/5.87/src/eir.c), `eir_parse_sd`).
A packet with FEF3 only in Service Data can thus be excluded before the app sees it.
The Linux adapter uses bluez-async directly for LE-only discovery, checks
FEF3 in process and forwards only bounded packets. A certificate match can
restart an empty backed-off mDNS watch but is not a Wi-Fi address. This is a
filtering fix, not proof that a particular Android device emits such a packet.

## Adapter migration - 2026-11-17

The Qt adapter described below records the original implementation and hardware
observations. Current code uses btleplug in crates/platform, coordinated by the
shared application runtime. Packet size, service UUID,
Apple name fallback, queue/rate bounds and certificate gates are preserved.
The new adapter has parser tests but still needs a new real-phone/OS trial.
The earlier Qt hardware observation does not establish that the Rust adapter
has passed that trial.

## Original platform boundaries

Qt Bluetooth is confined to apps/desktop. Its native discovery adapter selects
BlueZ on Linux and CoreBluetooth on macOS. The shared Rust discovery crate
decodes bounded FEF3 advertisements and matches metadata against current own
certificates. A hint has no IP address and cannot become a file-send target.
Wi-Fi discovery must still supply an endpoint, and live mutual private proofs
and receiver acceptance still precede file content.

The adapter reads only FEF3 service data, or the public Nearby Apple fallback
encoding when the service UUID is present. It never displays a Bluetooth local
name, MAC address or unknown device. Input, deduplication, pending snapshots and
trusted observations are bounded. Search/account cancellation clears state.
Qt may log that CAP_NET_ADMIN is missing for classifying random/public addresses;
no capability is granted or needed for this non-connecting discovery path.

The optional Linux wake adapter uses BlueZ's stable LEAdvertisingManager API,
not bluetoothctl, global discoverability, pairing or a powered-state mutation.
It registers a non-connectable FE2C advertisement with the Nearby model ID and
silent initiation type. It claims no sender-certificate/UWB support, carries no
account or device identifier, and is not proof that a phone was found. It runs
only for an authorized, visible Send surface while not sending; leases expire
after ten minutes and are withdrawn on cancellation. Wi-Fi remains private.

Packet layout facts come from Google's public API, not copied proprietary code:
[FastInitBleBeacon](https://github.com/google/nearby/blob/770a030be8fbebbcda5bf71ba718c35f5350c27c/sharing/internal/api/fast_init_ble_beacon.h),
[Connections BLE](https://github.com/google/nearby/blob/770a030be8fbebbcda5bf71ba718c35f5350c27c/connections/implementation/ble_advertisement.h),
[medium envelope](https://github.com/google/nearby/blob/770a030be8fbebbcda5bf71ba718c35f5350c27c/connections/implementation/mediums/ble/ble_advertisement.h).
The serializers/decoder here are original Rust code. Registration success alone
does not establish that Android accepts the wake packet or advertises Wi-Fi.

## macOS

The same Qt scanner is compiled for macOS; no BlueZ dependency enters that target.
The Darwin Nix package creates Nearlane.app with a Bluetooth usage description.
Running the bare executable without bundle metadata fails closed for Bluetooth
instead of requesting an undeclared permission. Wi-Fi remains usable.

CoreBluetooth's public advertising API only accepts local-name and service-UUID
keys. Consequently the raw FE2C wake adapter is explicitly Linux-only today.
The common scanner/protocol and all Wi-Fi file handling are portable, but the
Linux beacon must not be presented as working on macOS. A real Mac build and
hardware test remain necessary; none was available in this session.

References: [Qt platform matrix](https://doc.qt.io/qt-6/qtbluetooth-index.html),
[Qt Bluetooth permission](https://doc.qt.io/qt-6/qbluetoothpermission.html),
[Apple advertising restrictions](https://developer.apple.com/documentation/corebluetooth/cbperipheralmanager/startadvertising(_:)),
[BlueZ advertising API](https://bluez.readthedocs.io/en/latest/advertising-api/).

## Evidence

Owned synthetic certificate tests accept a valid private two-layer packet and
reject malformed, public and unmatched packets. Unauthenticated service input
cannot create a discovery result or enable visibility. An opt-in session-bus
mock verifies exact properties, silent bytes, registration and unregistration
without replacing the real BlueZ service or using a radio/account.
The actual NixOS adapter reported Powered=true, Discovering=true, one active
advertisement and advertising support. This is OS evidence, not a confirmed
screen-off Android transfer result. Subsequent testing confirmed that the
phone name is authenticated via BLE while locked, but it remains a non-routable
"waiting for Wi-Fi" hint; unlocking makes the Wi-Fi endpoint selectable. The
require_bt_advertising flag (final-byte MSB) did not resolve that gap. Bluetooth
connection bootstrap / Wi-Fi channel negotiation is not implemented yet.
