//! Pairing link v2: `http://host:port/#v=2&k=<desktop static public key>&p=<one-time secret>`.
//!
//! Values ride in the fragment so they never reach a request line. The link carries no
//! long-term secret: `k` is public and `p` is consumed by the first successful pairing.
//! Parsing is strict — no negotiation, so a v1 `t=` link or anything unrecognised is refused
//! rather than guessed at.

use std::fmt;
use std::net::SocketAddr;
use std::str::FromStr;

/// X25519 public key length (snow 0.10.0 `Dh25519::pub_len`).
pub const KEY_LEN: usize = 32;
/// Noise psk length (snow 0.10.0 `constants::PSKLEN`); the secret is the PAIR psk.
pub const SECRET_LEN: usize = 32;
pub const LINK_VERSION: &str = "2";
const SCHEME: &str = "http://";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkField {
    Version,
    DesktopKey,
    Secret,
}

impl LinkField {
    fn from_key(key: &str) -> Option<Self> {
        match key {
            "v" => Some(Self::Version),
            "k" => Some(Self::DesktopKey),
            "p" => Some(Self::Secret),
            _ => None,
        }
    }
}

impl fmt::Display for LinkField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Version => "v (version)",
            Self::DesktopKey => "k (desktop public key)",
            Self::Secret => "p (one-time pairing secret)",
        })
    }
}

/// Every variant names the problem and never a value of `p`.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum LinkFormatError {
    #[error("pairing link does not start with {SCHEME}")]
    NotHttp,
    #[error("pairing link has no # fragment")]
    MissingFragment,
    #[error("pairing link host is not an IP address and port followed by /")]
    BadAddress,
    #[error("pairing link names an unspecified address the phone cannot reach")]
    UnspecifiedHost,
    #[error("pairing link is a v1 token link (t=); pair again from the desktop")]
    V1TokenLink,
    #[error("pairing link fragment has an entry without =")]
    MalformedPair,
    #[error("pairing link has unknown field {0:?}")]
    UnknownField(String),
    #[error("pairing link repeats field {0}")]
    Duplicate(LinkField),
    #[error("pairing link is missing field {0}")]
    Missing(LinkField),
    #[error("pairing link version {0:?} is unsupported; expected {LINK_VERSION}")]
    UnsupportedVersion(String),
    #[error("pairing link field {field} is {len} bytes, expected {} hex digits",expected_hex_len(*.field))]
    WrongLength { field: LinkField, len: usize },
    #[error("pairing link field {0} is not hex")]
    NotHex(LinkField),
}

fn expected_hex_len(field: LinkField) -> usize {
    match field {
        LinkField::DesktopKey => KEY_LEN * 2,
        LinkField::Secret => SECRET_LEN * 2,
        LinkField::Version => LINK_VERSION.len(),
    }
}

/// The one-time pairing secret. Debug is redacted so no log line can carry it.
#[derive(Clone)]
pub struct PairingSecret([u8; SECRET_LEN]);

impl PairingSecret {
    pub fn from_bytes(bytes: [u8; SECRET_LEN]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; SECRET_LEN] {
        &self.0
    }
}

impl fmt::Debug for PairingSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PairingSecret(<redacted>)")
    }
}

/// No `Display`: the rendered link holds the secret, so producing it is an explicit call.
#[derive(Clone, Debug)]
pub struct PairingLink {
    addr: SocketAddr,
    desktop_key: [u8; KEY_LEN],
    secret: PairingSecret,
}

impl PairingLink {
    pub fn new(
        addr: SocketAddr,
        desktop_key: [u8; KEY_LEN],
        secret: PairingSecret,
    ) -> Result<Self, LinkFormatError> {
        if addr.ip().is_unspecified() {
            return Err(LinkFormatError::UnspecifiedHost);
        }
        Ok(Self {
            addr,
            desktop_key,
            secret,
        })
    }

    pub fn parse(raw: &str) -> Result<Self, LinkFormatError> {
        let rest = raw.strip_prefix(SCHEME).ok_or(LinkFormatError::NotHttp)?;
        let (before, fragment) = rest
            .split_once('#')
            .ok_or(LinkFormatError::MissingFragment)?;
        let authority = before
            .strip_suffix('/')
            .ok_or(LinkFormatError::BadAddress)?;
        let addr = SocketAddr::from_str(authority).map_err(|_| LinkFormatError::BadAddress)?;

        let mut version = None;
        let mut key = None;
        let mut secret = None;
        for pair in fragment.split('&') {
            let (name, value) = pair.split_once('=').ok_or_else(|| {
                if pair == "t" {
                    LinkFormatError::V1TokenLink
                } else {
                    LinkFormatError::MalformedPair
                }
            })?;
            if name == "t" {
                return Err(LinkFormatError::V1TokenLink);
            }
            let field = LinkField::from_key(name)
                .ok_or_else(|| LinkFormatError::UnknownField(name.to_owned()))?;
            let slot = match field {
                LinkField::Version => &mut version,
                LinkField::DesktopKey => &mut key,
                LinkField::Secret => &mut secret,
            };
            if slot.replace(value).is_some() {
                return Err(LinkFormatError::Duplicate(field));
            }
        }

        let version = version.ok_or(LinkFormatError::Missing(LinkField::Version))?;
        if version != LINK_VERSION {
            return Err(LinkFormatError::UnsupportedVersion(version.to_owned()));
        }
        let key = key.ok_or(LinkFormatError::Missing(LinkField::DesktopKey))?;
        let secret = secret.ok_or(LinkFormatError::Missing(LinkField::Secret))?;
        let desktop_key = decode_hex::<KEY_LEN>(LinkField::DesktopKey, key)?;
        let secret = PairingSecret(decode_hex::<SECRET_LEN>(LinkField::Secret, secret)?);
        Self::new(addr, desktop_key, secret)
    }

    pub fn to_link_string(&self) -> String {
        format!(
            "{SCHEME}{}/#v={LINK_VERSION}&k={}&p={}",
            self.addr,
            encode_hex(&self.desktop_key),
            encode_hex(self.secret.as_bytes())
        )
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn desktop_key(&self) -> &[u8; KEY_LEN] {
        &self.desktop_key
    }

    pub fn secret(&self) -> &PairingSecret {
        &self.secret
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    out
}

fn decode_hex<const N: usize>(field: LinkField, text: &str) -> Result<[u8; N], LinkFormatError> {
    let bytes = text.as_bytes();
    if bytes.len() != N * 2 {
        return Err(LinkFormatError::WrongLength {
            field,
            len: bytes.len(),
        });
    }
    let mut out = [0u8; N];
    let (pairs, _) = bytes.as_chunks::<2>();
    for (slot, &[hi, lo]) in out.iter_mut().zip(pairs) {
        let hi = nibble(hi).ok_or(LinkFormatError::NotHex(field))?;
        let lo = nibble(lo).ok_or(LinkFormatError::NotHex(field))?;
        *slot = (hi << 4) | lo;
    }
    Ok(out)
}

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}
