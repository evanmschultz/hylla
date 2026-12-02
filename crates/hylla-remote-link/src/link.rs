//! Pairing link v2:
//! `http://host:port/#v=2&k=<desktop static public key>&p=<one-time secret>&h=<handshake ms>`
//! with an optional `&a=<ip:port>,<ip:port>…`.
//!
//! Values ride in the fragment so they never reach a request line. The link carries no
//! long-term secret: `k` is public and `p` is consumed by the first successful pairing. `h` is
//! the desktop's declared handshake bound, the only one a phone has before its first admission.
//! `a` lists the desktop's further addresses, so one phone reaches it on the LAN or over a
//! tailnet; none is trusted more than the host, since the key is what the handshake checks.
//! Parsing is strict — no negotiation, so a v1 `t=` link or anything unrecognised is refused
//! rather than guessed at.

use std::fmt;
use std::net::SocketAddr;
use std::str::FromStr;
use std::time::Duration;

use zeroize::{Zeroize, Zeroizing};

/// X25519 public key length (snow `Dh25519::pub_len`).
pub const KEY_LEN: usize = 32;
/// Noise psk length (snow `constants::PSKLEN`); the secret is the PAIR psk.
pub const SECRET_LEN: usize = 32;
pub const LINK_VERSION: &str = "2";
const SCHEME: &str = "http://";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkField {
    Version,
    DesktopKey,
    Secret,
    HandshakeTimeout,
    AlsoAddresses,
}

impl LinkField {
    fn from_key(key: &str) -> Option<Self> {
        match key {
            "v" => Some(Self::Version),
            "k" => Some(Self::DesktopKey),
            "p" => Some(Self::Secret),
            "h" => Some(Self::HandshakeTimeout),
            "a" => Some(Self::AlsoAddresses),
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
            Self::HandshakeTimeout => "h (handshake timeout, milliseconds)",
            Self::AlsoAddresses => "a (further desktop addresses)",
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
    #[error("pairing link names {0} more than once")]
    RepeatedAddress(SocketAddr),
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
    #[error("pairing link field {field} is {len} bytes, expected {expected} hex digits")]
    WrongLength {
        field: LinkField,
        len: usize,
        expected: usize,
    },
    #[error("pairing link field {0} is not hex")]
    NotHex(LinkField),
    #[error(
        "pairing link field {} is not a positive whole number of milliseconds",
        LinkField::HandshakeTimeout
    )]
    BadHandshakeTimeout,
}

/// The one-time pairing secret. Debug is redacted so no log line can carry it, and drop wipes
/// it; a clone is a second owner that wipes its own copy.
#[derive(Clone)]
pub struct PairingSecret([u8; SECRET_LEN]);

impl Drop for PairingSecret {
    fn drop(&mut self) {
        self.wipe();
    }
}

impl zeroize::ZeroizeOnDrop for PairingSecret {}

impl PairingSecret {
    fn wipe(&mut self) {
        self.0.zeroize();
    }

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

/// Canonical first: `::ffff:0.0.0.0` is the IPv4 wildcard spelled as IPv6, and
/// `Ipv6Addr::is_unspecified` answers only for `::`.
pub fn is_unspecified_host(addr: SocketAddr) -> bool {
    addr.ip().to_canonical().is_unspecified()
}

/// No `Display`: the rendered link holds the secret, so producing it is an explicit call.
#[derive(Clone, Debug)]
pub struct PairingLink {
    addr: SocketAddr,
    /// Tried after `addr`, in order; never empty of meaning: each is distinct and dialable.
    also: Vec<SocketAddr>,
    desktop_key: [u8; KEY_LEN],
    secret: PairingSecret,
    handshake_timeout_ms: u64,
}

impl PairingLink {
    /// `handshake_timeout` is the desktop's declared admission bound; it must be a positive whole
    /// number of milliseconds so the link carries it exactly.
    pub fn new(
        addr: SocketAddr,
        desktop_key: [u8; KEY_LEN],
        secret: PairingSecret,
        handshake_timeout: Duration,
    ) -> Result<Self, LinkFormatError> {
        if is_unspecified_host(addr) {
            return Err(LinkFormatError::UnspecifiedHost);
        }
        let handshake_timeout_ms =
            whole_millis(handshake_timeout).ok_or(LinkFormatError::BadHandshakeTimeout)?;
        Ok(Self {
            addr,
            also: Vec::new(),
            desktop_key,
            secret,
            handshake_timeout_ms,
        })
    }

    /// The desktop's further addresses, tried after the host in this order. Each must be
    /// dialable and named once, host included: a repeat would be dialled twice for nothing.
    pub fn with_also(mut self, also: Vec<SocketAddr>) -> Result<Self, LinkFormatError> {
        let mut seen = vec![self.addr];
        for addr in &also {
            if is_unspecified_host(*addr) {
                return Err(LinkFormatError::UnspecifiedHost);
            }
            if seen.contains(addr) {
                return Err(LinkFormatError::RepeatedAddress(*addr));
            }
            seen.push(*addr);
        }
        self.also = also;
        Ok(self)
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
        let mut timeout = None;
        let mut also = None;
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
                LinkField::HandshakeTimeout => &mut timeout,
                LinkField::AlsoAddresses => &mut also,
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
        let timeout = timeout.ok_or(LinkFormatError::Missing(LinkField::HandshakeTimeout))?;
        let also = also
            .map(|listed| {
                listed
                    .split(',')
                    .map(|a| SocketAddr::from_str(a).map_err(|_| LinkFormatError::BadAddress))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .unwrap_or_default();
        Self::new(addr, desktop_key, secret, decode_millis(timeout)?)?.with_also(also)
    }

    pub fn to_link_string(&self) -> String {
        let addr = self.addr.to_string();
        let key = encode_hex(&self.desktop_key);
        let secret = Zeroizing::new(encode_hex(self.secret.as_bytes()));
        let timeout = self.handshake_timeout_ms.to_string();
        let also = if self.also.is_empty() {
            String::new()
        } else {
            let listed: Vec<String> = self.also.iter().map(SocketAddr::to_string).collect();
            format!("&a={}", listed.join(","))
        };
        // One sized allocation: a growing buffer would free unwiped copies of the secret.
        let parts: [&str; 11] = [
            SCHEME,
            addr.as_str(),
            "/#v=",
            LINK_VERSION,
            "&k=",
            key.as_str(),
            "&p=",
            secret.as_str(),
            "&h=",
            timeout.as_str(),
            also.as_str(),
        ];
        parts.concat()
    }

    /// The host the link names.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Every address to try: the host, then the further ones in order.
    pub fn addrs(&self) -> impl Iterator<Item = SocketAddr> + '_ {
        std::iter::once(self.addr).chain(self.also.iter().copied())
    }

    pub fn desktop_key(&self) -> &[u8; KEY_LEN] {
        &self.desktop_key
    }

    pub fn secret(&self) -> &PairingSecret {
        &self.secret
    }

    /// The desktop's declared bound on connect, both handshake messages, CONFIRM and ADMIT.
    pub fn handshake_timeout(&self) -> Duration {
        Duration::from_millis(self.handshake_timeout_ms)
    }
}

/// `None` for zero, a sub-millisecond remainder, or more milliseconds than a `u64` holds: none
/// can cross the wire exactly.
pub(crate) fn whole_millis(d: Duration) -> Option<u64> {
    if d.is_zero() || !d.subsec_nanos().is_multiple_of(1_000_000) {
        return None;
    }
    u64::try_from(d.as_millis()).ok()
}

/// ASCII digits only: `u64::from_str` would also take a leading `+`.
fn decode_millis(text: &str) -> Result<Duration, LinkFormatError> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(LinkFormatError::BadHandshakeTimeout);
    }
    text.parse::<u64>()
        .map(Duration::from_millis)
        .map_err(|_| LinkFormatError::BadHandshakeTimeout)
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
            expected: N * 2,
        });
    }
    // Wiped on every path out, a refused half-decoded secret too; the caller owns the copy it gets.
    let mut out = Zeroizing::new([0u8; N]);
    let (pairs, _) = bytes.as_chunks::<2>();
    for (slot, &[hi, lo]) in out.iter_mut().zip(pairs) {
        let hi = nibble(hi).ok_or(LinkFormatError::NotHex(field))?;
        let lo = nibble(lo).ok_or(LinkFormatError::NotHex(field))?;
        *slot = (hi << 4) | lo;
    }
    Ok(*out)
}

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wipes_on_drop<T: zeroize::ZeroizeOnDrop>() {}

    #[test]
    fn wipe_zeroes_the_pairing_secret() {
        wipes_on_drop::<PairingSecret>();
        let mut secret = PairingSecret::from_bytes([5u8; SECRET_LEN]);
        let mut clone = secret.clone();
        secret.wipe();
        assert_eq!(secret.as_bytes(), &[0u8; SECRET_LEN]);
        assert_eq!(
            clone.as_bytes(),
            &[5u8; SECRET_LEN],
            "a clone owns its own copy"
        );
        clone.wipe();
        assert_eq!(clone.as_bytes(), &[0u8; SECRET_LEN]);
    }
}
