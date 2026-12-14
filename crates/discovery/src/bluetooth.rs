//! Original bounded decoder of Google's two-layer fast BLE advertisement.
//! Reference: google/nearby 770a030b, connections/implementation/ble_advertisement
//! and connections/implementation/mediums/ble/ble_advertisement. No OS APIs.
use crate::match_incoming;
use nearlane_certificates::RemoteCertificate;
use std::sync::Arc;

/// Match a FEF3 service-data packet to current own-device certificates. This
/// yields only a discovery hint; it supplies no address or permission to send.
/// Unknown/public/malformed packets are discarded without exposing their names.
pub fn match_bluetooth(
    data: &[u8],
    certificates: &[Arc<RemoteCertificate>],
) -> Option<(Arc<RemoteCertificate>, String)> {
    let result = private_info(data)
        .and_then(|info| match_incoming(info, certificates).ok_or(HintFailure::NoCertificateMatch));
    if std::env::var_os("NEARLANE_DIAGNOSTICS").is_some() {
        match &result {
            Ok(_) => eprintln!("discovery: BLE hint matched=true"),
            Err(reason) => eprintln!(
                "discovery: BLE hint matched=false reason={reason:?} length={}",
                data.len()
            ),
        }
    }
    result.ok()
}

// Diagnostics must never include endpoint identifiers, salts or key bytes.
#[derive(Debug, PartialEq, Eq)]
enum HintFailure {
    PacketLength,
    MediumVersion,
    NotFast,
    SecondProfile,
    ConnectionLength,
    ConnectionVersion,
    EndpointLength,
    NotPrivate,
    EndpointVersion,
    NoCertificateMatch,
}

fn private_info(data: &[u8]) -> Result<&[u8], HintFailure> {
    if !(25..=27).contains(&data.len()) {
        return Err(HintFailure::PacketLength);
    }
    if !matches!(data[0] >> 5, 1 | 2) || !matches!((data[0] >> 2) & 7, 1 | 2) {
        return Err(HintFailure::MediumVersion);
    }
    if data[0] & 2 == 0 {
        return Err(HintFailure::NotFast);
    }
    if data[0] & 1 != 0 {
        return Err(HintFailure::SecondProfile);
    }
    // The medium can append a two-byte token outside the declared data.
    let length = usize::from(data[1]);
    if length < 23 || !matches!(data.len().checked_sub(2 + length), Some(0 | 2)) {
        return Err(HintFailure::ConnectionLength);
    }
    let connection = &data[2..2 + length];
    // Connections v1 supports star, cluster and point-to-point. The four
    // endpoint ID bytes are opaque; they never grant identity or routing.
    if !matches!(connection[0], 0x21..=0x23) {
        return Err(HintFailure::ConnectionVersion);
    }
    if connection[5] != 17 {
        return Err(HintFailure::EndpointLength);
    }
    // Optional length-prefixed UWB address is not a transfer destination.
    if let Some((&len, rest)) = connection[23..].split_first()
        && usize::from(len) != rest.len()
    {
        return Err(HintFailure::ConnectionLength);
    }
    let info = &connection[6..23];
    if info[0] & 0x10 == 0 {
        return Err(HintFailure::NotPrivate);
    }
    if info[0] >> 5 > 1 {
        return Err(HintFailure::EndpointVersion);
    }
    Ok(info)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use nearlane_certificates::{DeviceMetadata, LocalCertificate, now_seconds};
    use nearlane_core::Visibility;
    #[test]
    fn optional_fields_never_shift_the_key_or_accept_invalid_lengths() {
        let mut bytes = [0u8; 27];
        bytes[..9].copy_from_slice(&[0x4a, 24, 0x21, 0, 0, 0, 0, 17, 0x12]);
        assert_eq!(private_info(&bytes[..26]), Ok(&bytes[8..25]));
        assert_eq!(private_info(&bytes), Err(HintFailure::ConnectionLength));
        bytes[1] = 25;
        bytes[25] = 1;
        assert_eq!(private_info(&bytes), Ok(&bytes[8..25]));
        bytes[25] = 2;
        assert_eq!(private_info(&bytes), Err(HintFailure::ConnectionLength));
        bytes[1] = 23;
        bytes[8] = 2;
        assert_eq!(private_info(&bytes), Err(HintFailure::NotPrivate));
        bytes[1] = 255;
        assert_eq!(private_info(&bytes), Err(HintFailure::ConnectionLength));
    }
    #[test]
    fn nested_fast_packet_matches_only_an_owned_certificate() {
        let mut local = LocalCertificate::generate(
            DeviceMetadata::named("Synthetic BLE peer").unwrap(),
            Visibility::OwnDevices,
            now_seconds().unwrap(),
        )
        .unwrap();
        let key = local.advertisement_key().unwrap();
        let remote =
            Arc::new(RemoteCertificate::decode(&local.publication_bytes().unwrap()).unwrap());
        let mut bytes = vec![0x2a, 23, 0x23, b'T', b'E', b'S', b'T', 17, 0x16];
        bytes.extend_from_slice(&key.to_bytes());
        bytes.extend_from_slice(&[0x01, 0x02]);
        assert_eq!(
            match_bluetooth(&bytes, std::slice::from_ref(&remote))
                .unwrap()
                .1,
            "Synthetic BLE peer"
        );
        assert!(match_bluetooth(&bytes, &[]).is_none());
        for pcp in 1..=3 {
            let mut other = bytes.clone();
            other[2] = 0x20 | pcp;
            other[3..7].copy_from_slice(&[0, 0xff, b'-', b'_']);
            assert!(match_bluetooth(&other, std::slice::from_ref(&remote)).is_some());
            other[9] ^= 1;
            assert!(match_bluetooth(&other, std::slice::from_ref(&remote)).is_none());
        }
        for index in [0, 1, 2, 7, 8, 9] {
            let mut invalid = bytes.clone();
            invalid[index] ^= 0xff;
            assert!(match_bluetooth(&invalid, std::slice::from_ref(&remote)).is_none());
        }
        for length in 0..25 {
            assert!(match_bluetooth(&bytes[..length], std::slice::from_ref(&remote)).is_none());
        }
    }
}
