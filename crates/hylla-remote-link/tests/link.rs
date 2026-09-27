use std::net::SocketAddr;
use std::time::Duration;

use hylla_remote_link::link::{LinkField, LinkFormatError, PairingLink, PairingSecret};

const TIMEOUT: Duration = Duration::from_millis(5000);

fn minted(addr: SocketAddr) -> Result<PairingLink, LinkFormatError> {
    PairingLink::new(addr, KEY, PairingSecret::from_bytes(SECRET), TIMEOUT)
}

const KEY: [u8; 32] = [0xab; 32];
const SECRET: [u8; 32] = [
    0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
    0x0f, 0x1e, 0x2d, 0x3c, 0x4b, 0x5a, 0x69, 0x78, 0x87, 0x96, 0xa5, 0xb4, 0xc3, 0xd2, 0xe1, 0xf0,
];
const SECRET_HEX: &str = "00112233445566778899aabbccddeeff0f1e2d3c4b5a69788796a5b4c3d2e1f0";

fn k_hex() -> String {
    "ab".repeat(32)
}

fn addr() -> SocketAddr {
    "192.168.1.20:4953".parse().unwrap()
}

fn link(fragment: &str) -> String {
    format!("http://192.168.1.20:4953/#{fragment}")
}

fn refused(raw: &str) -> LinkFormatError {
    PairingLink::parse(raw).expect_err("link must be refused")
}

#[test]
fn a_v2_link_round_trips_and_a_v1_token_link_is_refused() {
    let text = minted(addr()).unwrap().to_link_string();
    assert_eq!(
        text,
        link(&format!("v=2&k={}&p={SECRET_HEX}&h=5000", k_hex()))
    );

    let parsed = PairingLink::parse(&text).unwrap();
    assert_eq!(parsed.addr(), addr());
    assert_eq!(parsed.desktop_key(), &KEY);
    assert_eq!(parsed.secret().as_bytes(), &SECRET);
    assert_eq!(parsed.handshake_timeout(), TIMEOUT);

    let v1 = link(&format!("t={SECRET_HEX}"));
    assert_eq!(refused(&v1), LinkFormatError::V1TokenLink);
    let v1_mixed = link(&format!("v=2&k={}&p={SECRET_HEX}&t={SECRET_HEX}", k_hex()));
    assert_eq!(refused(&v1_mixed), LinkFormatError::V1TokenLink);
}

#[test]
fn an_ipv6_host_round_trips() {
    let v6: SocketAddr = "[fe80::1]:4953".parse().unwrap();
    let parsed = PairingLink::parse(&minted(v6).unwrap().to_link_string()).unwrap();
    assert_eq!(parsed.addr(), v6);

    let scoped: SocketAddr = "[fe80::1%3]:4953".parse().unwrap();
    let parsed = PairingLink::parse(&minted(scoped).unwrap().to_link_string()).unwrap();
    assert_eq!(parsed.addr(), scoped);
}

#[test]
fn missing_key_or_secret_is_named() {
    assert_eq!(
        refused(&link(&format!("v=2&p={SECRET_HEX}"))),
        LinkFormatError::Missing(LinkField::DesktopKey)
    );
    assert_eq!(
        refused(&link(&format!("v=2&k={}", k_hex()))),
        LinkFormatError::Missing(LinkField::Secret)
    );
    assert_eq!(
        refused(&link(&format!("k={}&p={SECRET_HEX}", k_hex()))),
        LinkFormatError::Missing(LinkField::Version)
    );
}

#[test]
fn a_link_without_the_desktops_handshake_timeout_is_refused() {
    assert_eq!(
        refused(&link(&format!("v=2&k={}&p={SECRET_HEX}", k_hex()))),
        LinkFormatError::Missing(LinkField::HandshakeTimeout)
    );
}

#[test]
fn a_handshake_timeout_that_is_not_positive_whole_milliseconds_is_refused() {
    let frag = |h: &str| link(&format!("v=2&k={}&p={SECRET_HEX}&h={h}", k_hex()));
    for bad in ["0", "", "+5", "-5", "5.0", "5s", "99999999999999999999"] {
        assert_eq!(
            refused(&frag(bad)),
            LinkFormatError::BadHandshakeTimeout,
            "h={bad}"
        );
    }
    assert_eq!(
        PairingLink::parse(&frag("1")).unwrap().handshake_timeout(),
        Duration::from_millis(1)
    );
    assert_eq!(
        refused(&format!("{}&h=5", frag("5"))),
        LinkFormatError::Duplicate(LinkField::HandshakeTimeout)
    );
    for bad in [Duration::ZERO, Duration::from_micros(1500)] {
        assert_eq!(
            PairingLink::new(addr(), KEY, PairingSecret::from_bytes(SECRET), bad).unwrap_err(),
            LinkFormatError::BadHandshakeTimeout,
            "{bad:?}"
        );
    }
}

#[test]
fn wrong_lengths_are_named_with_the_field_and_length() {
    assert_eq!(
        refused(&link(&format!("v=2&k={}&p={SECRET_HEX}", "ab".repeat(31)))),
        LinkFormatError::WrongLength {
            field: LinkField::DesktopKey,
            len: 62,
            expected: 64
        }
    );
    assert_eq!(
        refused(&link(&format!("v=2&k={}&p={SECRET_HEX}00", k_hex()))),
        LinkFormatError::WrongLength {
            field: LinkField::Secret,
            len: 66,
            expected: 64
        }
    );
}

#[test]
fn non_hex_is_named_with_the_field() {
    let bad_secret = format!("{}zz", &SECRET_HEX[..62]);
    assert_eq!(
        refused(&link(&format!("v=2&k={}&p={bad_secret}", k_hex()))),
        LinkFormatError::NotHex(LinkField::Secret)
    );
    let bad_key = format!("{}g0", "ab".repeat(31));
    assert_eq!(
        refused(&link(&format!("v=2&k={bad_key}&p={SECRET_HEX}"))),
        LinkFormatError::NotHex(LinkField::DesktopKey)
    );
}

#[test]
fn unknown_version_is_refused() {
    assert_eq!(
        refused(&link(&format!("v=3&k={}&p={SECRET_HEX}", k_hex()))),
        LinkFormatError::UnsupportedVersion("3".to_owned())
    );
}

#[test]
fn duplicate_keys_are_refused() {
    assert_eq!(
        refused(&link(&format!(
            "v=2&k={}&k={}&p={SECRET_HEX}",
            k_hex(),
            k_hex()
        ))),
        LinkFormatError::Duplicate(LinkField::DesktopKey)
    );
    assert_eq!(
        refused(&link(&format!("v=2&v=2&k={}&p={SECRET_HEX}", k_hex()))),
        LinkFormatError::Duplicate(LinkField::Version)
    );
}

#[test]
fn unknown_fields_and_malformed_pairs_are_refused() {
    assert_eq!(
        refused(&link(&format!("v=2&k={}&p={SECRET_HEX}&x=1", k_hex()))),
        LinkFormatError::UnknownField("x".to_owned())
    );
    assert_eq!(
        refused(&link(&format!("v=2&k={}&p", k_hex()))),
        LinkFormatError::MalformedPair
    );
}

#[test]
fn the_url_shape_is_enforced() {
    let frag = format!("v=2&k={}&p={SECRET_HEX}&h=5000", k_hex());
    assert_eq!(
        refused(&format!("https://192.168.1.20:4953/#{frag}")),
        LinkFormatError::NotHttp
    );
    assert_eq!(
        refused("http://192.168.1.20:4953/"),
        LinkFormatError::MissingFragment
    );
    assert_eq!(
        refused(&format!("http://host.local:4953/#{frag}")),
        LinkFormatError::BadAddress
    );
    assert_eq!(
        refused(&format!("http://0.0.0.0:4953/#{frag}")),
        LinkFormatError::UnspecifiedHost
    );
    let unspecified: SocketAddr = "0.0.0.0:4953".parse().unwrap();
    assert_eq!(
        minted(unspecified).unwrap_err(),
        LinkFormatError::UnspecifiedHost
    );
}

/// The IPv4 wildcard spelled as IPv6 reaches no phone either; only a canonical
/// check sees it.
#[test]
fn every_spelling_of_the_wildcard_is_refused_and_a_mapped_real_host_is_not() {
    let frag = format!("v=2&k={}&p={SECRET_HEX}&h=5000", k_hex());
    let spellings = ["[::ffff:0.0.0.0]:4953", "[::]:4953", "0.0.0.0:4953"];
    let unspecified = |r: Result<PairingLink, LinkFormatError>| {
        matches!(r, Err(LinkFormatError::UnspecifiedHost))
    };
    let parsed: Vec<bool> = spellings
        .iter()
        .map(|host| unspecified(PairingLink::parse(&format!("http://{host}/#{frag}"))))
        .collect();
    let minted_: Vec<bool> = spellings
        .iter()
        .map(|host| unspecified(minted(host.parse().unwrap())))
        .collect();
    let mapped_real = minted("[::ffff:192.168.1.20]:4953".parse().unwrap()).is_ok();

    assert_eq!(
        (parsed, minted_, mapped_real),
        (vec![true; 3], vec![true; 3], true)
    );
}

/// Every address the desktop serves rides in the link, the named host first, so a phone
/// off the LAN still has the tailnet address to try.
#[test]
fn further_addresses_round_trip_after_the_host_and_a_link_without_them_is_unchanged() {
    let tailnet: SocketAddr = "100.109.253.88:4953".parse().unwrap();
    let v6: SocketAddr = "[fd7a:115c:a1e0::1]:4953".parse().unwrap();
    let text = minted(addr())
        .unwrap()
        .with_also(vec![tailnet, v6])
        .unwrap()
        .to_link_string();
    let parsed = PairingLink::parse(&text).unwrap();
    let plain = minted(addr()).unwrap().with_also(vec![]).unwrap();

    assert_eq!(
        (
            text.ends_with(&format!("&a={tailnet},{v6}")),
            parsed.addrs().collect::<Vec<_>>(),
            plain.to_link_string(),
            PairingLink::parse(&plain.to_link_string())
                .unwrap()
                .addrs()
                .collect::<Vec<_>>(),
        ),
        (
            true,
            vec![addr(), tailnet, v6],
            link(&format!("v=2&k={}&p={SECRET_HEX}&h=5000", k_hex())),
            vec![addr()],
        )
    );
}

#[test]
fn a_further_address_that_is_unreachable_unparsable_or_repeated_is_refused() {
    let frag = |a: &str| link(&format!("v=2&k={}&p={SECRET_HEX}&h=5000&a={a}", k_hex()));
    let wild: SocketAddr = "0.0.0.0:4953".parse().unwrap();
    let other: SocketAddr = "100.64.0.1:4953".parse().unwrap();
    assert_eq!(
        (
            refused(&frag("0.0.0.0:4953")),
            refused(&frag("host.local:4953")),
            refused(&frag("")),
            refused(&frag("100.64.0.1:4953,100.64.0.1:4953")),
            refused(&frag("192.168.1.20:4953")),
            refused(&format!("{}&a=100.64.0.1:4953", frag("100.64.0.2:4953"))),
            minted(addr()).unwrap().with_also(vec![wild]).unwrap_err(),
            minted(addr())
                .unwrap()
                .with_also(vec![other, other])
                .unwrap_err(),
        ),
        (
            LinkFormatError::UnspecifiedHost,
            LinkFormatError::BadAddress,
            LinkFormatError::BadAddress,
            LinkFormatError::RepeatedAddress(other),
            LinkFormatError::RepeatedAddress(addr()),
            LinkFormatError::Duplicate(LinkField::AlsoAddresses),
            LinkFormatError::UnspecifiedHost,
            LinkFormatError::RepeatedAddress(other),
        )
    );
}

#[test]
fn no_error_or_debug_output_carries_the_secret() {
    let parsed =
        PairingLink::parse(&link(&format!("v=2&k={}&p={SECRET_HEX}&h=5000", k_hex()))).unwrap();
    let debug = format!("{parsed:?} {:?}", parsed.secret());
    assert!(!debug.contains(SECRET_HEX), "{debug}");
    assert!(debug.contains("redacted"), "{debug}");

    let bad_secret = format!("{}zz", &SECRET_HEX[..62]);
    let raws = [
        link(&format!("v=2&k={}&p={bad_secret}", k_hex())),
        link(&format!("v=2&k={}&p={SECRET_HEX}00", k_hex())),
        link(&format!("v=9&k={}&p={SECRET_HEX}", k_hex())),
        link(&format!("t={SECRET_HEX}")),
    ];
    for raw in raws {
        let err = refused(&raw);
        let shown = format!("{err} {err:?}");
        assert!(!shown.contains(&SECRET_HEX[..62]), "{shown}");
    }
}
