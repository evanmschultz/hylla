//! Camera QR transport for the desktop's existing HTTP offer.

use crate::link::PairingLink;
use zeroize::Zeroizing;

// Version 40, error correction M, byte mode. Also bound the parser's
// pairwise duplicate checks before it allocates the alternate address list.
pub const MAX_QR_BYTES: usize = 2331;
const MAX_ADDRESSES: usize = 64;
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn http(raw: &str) -> Option<PairingLink> {
    if raw.len() > MAX_QR_BYTES || raw.matches(',').count() + 2 > MAX_ADDRESSES {
        return None;
    }
    PairingLink::parse(raw).ok()
}

/// An in-app scan can also be a desktop's original HTTP QR.
pub fn scan(raw: &str, scheme: &str) -> Option<PairingLink> {
    if raw.starts_with("http://") {
        http(raw)
    } else {
        wrapped(raw, scheme)
    }
}

/// The only pairing form accepted from an OS URL. Never pass a push here.
pub fn opened(raw: &str, scheme: &str) -> Option<PairingLink> {
    let link = wrapped(raw, scheme)?;
    let local = link
        .addrs()
        .all(|address| match address.ip().to_canonical() {
            std::net::IpAddr::V4(ip) => {
                ip.is_private() || matches!(ip.octets(), [100, 64..=127, _, _])
            }
            std::net::IpAddr::V6(ip) => ip.is_unique_local() || ip.is_unicast_link_local(),
        });
    local.then_some(link)
}

fn wrapped(raw: &str, scheme: &str) -> Option<PairingLink> {
    if raw.len() > MAX_QR_BYTES {
        return None;
    }
    let (actual, encoded) = raw.split_once("://pair#")?;
    if scheme.is_empty() || !actual.eq_ignore_ascii_case(scheme) {
        return None;
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(encoded.len() * 3 / 4));
    let (mut acc, mut bits) = (0u16, 0);
    for b in encoded.bytes() {
        let digit = ALPHABET.iter().position(|&v| v == b)? as u16;
        acc = (acc << 6) | digit;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // One dangling character or non-zero unused bits are not canonical.
    if bits == 6 || acc != 0 {
        return None;
    }
    http(std::str::from_utf8(&bytes).ok()?)
}

/// Wrap the complete HTTP link, including its fragment, without padding.
pub fn encode(link: &PairingLink, scheme: &str) -> Option<String> {
    if scheme.is_empty() || link.addrs().count() > MAX_ADDRESSES {
        return None;
    }
    let raw = Zeroizing::new(link.to_link_string());
    let mut out = format!("{scheme}://pair#");
    let size = (raw.len() * 8).div_ceil(6);
    if out.len() + size > MAX_QR_BYTES {
        return None;
    }
    out.reserve(size);
    for chunk in raw.as_bytes().chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | (u32::from(b) << (16 - 8 * i)));
        for i in 0..=chunk.len() {
            out.push(char::from(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    const HTTP: &str = "http://[fe80::1%3]:4953/#v=2&k=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa&p=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb&h=5000&a=[fd00::1]:4953,10.0.0.1:4953";
    const QR: &str = "hylla://pair#aHR0cDovL1tmZTgwOjoxJTNdOjQ5NTMvI3Y9MiZrPWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWEmcD1iYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiJmg9NTAwMCZhPVtmZDAwOjoxXTo0OTUzLDEwLjAuMC4xOjQ5NTM";

    #[test]
    fn camera_wraps_the_whole_offer_and_only_scans_accept_plain_http() {
        let offer = scan(HTTP, "hylla").unwrap();
        assert_eq!(encode(&offer, "hylla").unwrap(), QR);
        for raw in [QR.to_owned(), QR.replacen("hylla", "HYLLA", 1)] {
            assert_eq!(opened(&raw, "hylla").unwrap().to_link_string(), HTTP);
            assert_eq!(scan(&raw, "hylla").unwrap().to_link_string(), HTTP);
        }
        assert!(opened(HTTP, "hylla").is_none());
        assert!(opened(QR, "other").is_none());
    }

    #[test]
    fn noncanonical_or_oversized_input_is_not_an_offer() {
        for raw in [
            format!("hylla://pair#{HTTP}"),
            format!("{QR}="),
            format!("{QR}A"),
            format!("{}x", &QR[..QR.len() - 1]),
            QR.replace("#", "#%"),
            format!("hylla://pair#{}", "A".repeat(4096)),
        ] {
            assert!(scan(&raw, "hylla").is_none());
        }
        let mut long = HTTP.to_owned();
        for i in 2..=62 {
            long.push_str(&format!(",10.0.0.{i}:4953"));
        }
        let link = scan(&long, "hylla").unwrap();
        assert_eq!(
            opened(&encode(&link, "hylla").unwrap(), "hylla")
                .unwrap()
                .addrs()
                .count(),
            64
        );
        assert!(scan(&format!("{long},10.0.0.63:4953"), "hylla").is_none());
        assert!(scan(&format!("{HTTP}{}", "0".repeat(3000)), "hylla").is_none());
    }

    #[test]
    fn qr_limits_apply_to_real_offers_not_only_malformed_bytes() {
        let link = scan(HTTP, "hylla").unwrap();
        assert!(encode(&link, "").is_none());
        // The first vector takes 267 encoded bytes plus eight for ://pair#.
        let exact = "a".repeat(2331 - 267 - 8);
        let qr = encode(&link, &exact).unwrap();
        assert_eq!(qr.len(), 2331);
        assert!(opened(&qr, &exact).is_some());
        let longer = format!("a{exact}");
        assert!(opened(&format!("a{qr}"), &longer).is_none());
        assert!(encode(&link, &longer).is_none());
        let padded =
            |len| HTTP.replace("h=5000", &format!("h={}5000", "0".repeat(len - HTTP.len())));
        assert!(scan(&padded(2331), "hylla").is_some());
        assert!(scan(&padded(2332), "hylla").is_none());
    }
    #[test]
    fn every_opened_destination_must_be_private_but_scans_keep_their_grammar() {
        for (host, allowed) in [
            ("10.0.0.8", true),
            ("172.16.0.1", true),
            ("172.31.255.254", true),
            ("192.168.0.2", true),
            ("100.64.0.1", true),
            ("100.127.255.254", true),
            ("[fc00::1]", true),
            ("[febf::1]", true),
            ("[::ffff:10.0.0.1]", true),
            ("100.63.255.255", false),
            ("100.128.0.1", false),
            ("172.15.0.1", false),
            ("172.32.0.1", false),
            ("127.0.0.1", false),
            ("224.0.0.1", false),
            ("169.254.1.1", false),
            ("8.8.8.8", false),
            ("[::1]", false),
            ("[::ffff:127.0.0.1]", false),
            ("[ff02::1]", false),
            ("[2001:db8::1]", false),
        ] {
            for original in ["[fe80::1%3]", "[fd00::1]"] {
                let raw = HTTP.replace(original, host);
                let wrapper = encode(&scan(&raw, "hylla").unwrap(), "hylla").unwrap();
                assert!(scan(&wrapper, "hylla").is_some());
                assert_eq!(opened(&wrapper, "hylla").is_some(), allowed, "{host}");
            }
        }
    }
}
