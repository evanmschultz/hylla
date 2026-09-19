//! Sans-IO Noise handshake for the phone-desktop link.
//!
//! PAIR (`IKpsk1`) enrolls a phone: it pins the desktop key from the pairing link and proves
//! possession of the one-time secret. RESUME (`IK`) reconnects an enrolled phone; the responder
//! surfaces the phone's static key so the caller decides enrollment BEFORE replying.
//! Every byte of cryptography is snow's; this module only frames and sequences it.

use snow::{Builder, HandshakeState, TransportState};

/// Wire version byte; v1 was the plaintext AUTH frame and is never accepted here.
pub const WIRE_VERSION: u8 = 0x02;
/// Bound into every handshake so a v2 transcript cannot be reinterpreted by another protocol.
pub const PROLOGUE_TAG: &[u8] = b"hylla.remote.v2\0";
pub const PAIR_PATTERN: &str = "Noise_IKpsk1_25519_ChaChaPoly_BLAKE2s";
pub const RESUME_PATTERN: &str = "Noise_IK_25519_ChaChaPoly_BLAKE2s";
pub const KEY_LEN: usize = 32;
pub const PSK_LEN: usize = 32;
pub const HASH_LEN: usize = 32;
pub const MAX_DEVICE_LABEL_BYTES: usize = 64;
/// Noise's hard ceiling on one message, handshake or transport.
pub const MAX_NOISE_MESSAGE: usize = 65535;
const TAG_LEN: usize = 16;
pub const MAX_RECORD_PLAINTEXT: usize = MAX_NOISE_MESSAGE - TAG_LEN;
/// Plaintext kind of the initiator's first transport record. Shared with the record codec so
/// CONFIRM can never collide with an application frame kind.
pub const CONFIRM_KIND: u8 = 0x04;
/// Pair uses psk position 1: mixed at the end of message 1, so the label is psk-protected.
const PAIR_PSK_POSITION: u8 = 1;

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("first message truncated")]
    Truncated,
    #[error("unsupported wire version {0:#04x}")]
    UnsupportedVersion(u8),
    #[error("unknown handshake mode {0:#04x}")]
    UnknownMode(u8),
    #[error("pairing hello received with no pairing offer open")]
    NoPairingOffer,
    #[error("device label is {len} bytes, limit {MAX_DEVICE_LABEL_BYTES}")]
    LabelTooLong { len: usize },
    #[error("device label is not UTF-8")]
    LabelNotUtf8,
    #[error("handshake message carried a payload the mode forbids")]
    UnexpectedPayload,
    #[error("key confirmation record rejected")]
    ConfirmRejected,
    #[error("record plaintext is {len} bytes, limit {MAX_RECORD_PLAINTEXT}")]
    RecordTooLarge { len: usize },
    #[error("snow returned a {what} of {len} bytes, expected {expected}")]
    KeyMaterialLength {
        what: &'static str,
        len: usize,
        expected: usize,
    },
    #[error("noise handshake failed")]
    Handshake(#[source] snow::Error),
    #[error("noise transport failed")]
    Transport(#[source] snow::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    Pair = 0x01,
    Resume = 0x02,
}

impl Mode {
    fn from_byte(b: u8) -> Result<Self, LinkError> {
        match b {
            0x01 => Ok(Mode::Pair),
            0x02 => Ok(Mode::Resume),
            other => Err(LinkError::UnknownMode(other)),
        }
    }

    fn pattern(self) -> &'static str {
        match self {
            Mode::Pair => PAIR_PATTERN,
            Mode::Resume => RESUME_PATTERN,
        }
    }
}

/// X25519 static keypair. Debug never prints the private half.
#[derive(Clone)]
pub struct StaticKeypair {
    private: [u8; KEY_LEN],
    public: [u8; KEY_LEN],
}

impl std::fmt::Debug for StaticKeypair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaticKeypair")
            .field("public", &self.public)
            .finish_non_exhaustive()
    }
}

impl StaticKeypair {
    pub fn generate() -> Result<Self, LinkError> {
        let kp = Builder::new(params(RESUME_PATTERN)?)
            .generate_keypair()
            .map_err(LinkError::Handshake)?;
        Ok(Self {
            private: fixed(&kp.private, "private key")?,
            public: fixed(&kp.public, "public key")?,
        })
    }

    /// Rebuilds a keypair from a stored private key alone, so storage never holds a public half
    /// that could disagree with it. Derivation is snow's X25519, never ours.
    pub fn from_private(private: [u8; KEY_LEN]) -> Result<Self, LinkError> {
        use snow::params::DHChoice;
        use snow::resolvers::{CryptoResolver, DefaultResolver};
        let mut dh = DefaultResolver.resolve_dh(&DHChoice::Curve25519).ok_or(
            LinkError::KeyMaterialLength {
                what: "curve25519 resolver",
                len: 0,
                expected: KEY_LEN,
            },
        )?;
        dh.set(&private);
        Ok(Self {
            private,
            public: fixed(dh.pubkey(), "public key")?,
        })
    }

    /// Rebuilds a stored keypair; the caller owns keeping the two halves consistent.
    pub fn from_parts(private: [u8; KEY_LEN], public: [u8; KEY_LEN]) -> Self {
        Self { private, public }
    }

    pub fn public(&self) -> &[u8; KEY_LEN] {
        &self.public
    }

    pub fn private(&self) -> &[u8; KEY_LEN] {
        &self.private
    }
}

/// Phone side, after sending message 1 and before reading message 2.
#[derive(Debug)]
pub struct Initiator {
    state: HandshakeState,
    mode: Mode,
}

impl Initiator {
    /// Returns the state and the first wire message `[version][mode] ++ noise msg1`.
    pub fn pair(
        local: &StaticKeypair,
        desktop_public: &[u8; KEY_LEN],
        psk: &[u8; PSK_LEN],
        device_label: &str,
        path: &[u8],
    ) -> Result<(Self, Vec<u8>), LinkError> {
        let len = device_label.len();
        if len > MAX_DEVICE_LABEL_BYTES {
            return Err(LinkError::LabelTooLong { len });
        }
        Self::start(
            local,
            desktop_public,
            Some(psk),
            device_label.as_bytes(),
            path,
        )
    }

    pub fn resume(
        local: &StaticKeypair,
        desktop_public: &[u8; KEY_LEN],
        path: &[u8],
    ) -> Result<(Self, Vec<u8>), LinkError> {
        Self::start(local, desktop_public, None, &[], path)
    }

    fn start(
        local: &StaticKeypair,
        desktop_public: &[u8; KEY_LEN],
        psk: Option<&[u8; PSK_LEN]>,
        payload: &[u8],
        path: &[u8],
    ) -> Result<(Self, Vec<u8>), LinkError> {
        let mode = if psk.is_some() {
            Mode::Pair
        } else {
            Mode::Resume
        };
        let prologue = prologue(mode, path);
        let mut builder = Builder::new(params(mode.pattern())?)
            .local_private_key(&local.private)
            .and_then(|b| b.remote_public_key(desktop_public))
            .and_then(|b| b.prologue(&prologue))
            .map_err(LinkError::Handshake)?;
        if let Some(psk) = psk {
            builder = builder
                .psk(PAIR_PSK_POSITION, psk)
                .map_err(LinkError::Handshake)?;
        }
        let mut state = builder.build_initiator().map_err(LinkError::Handshake)?;
        let mut buf = vec![0u8; MAX_NOISE_MESSAGE];
        let n = state
            .write_message(payload, &mut buf)
            .map_err(LinkError::Handshake)?;
        let mut wire = Vec::with_capacity(2 + n);
        wire.push(WIRE_VERSION);
        wire.push(mode as u8);
        wire.extend_from_slice(&buf[..n]);
        Ok((Self { state, mode }, wire))
    }

    /// Reads message 2 and returns the session plus the CONFIRM record, which MUST be the
    /// first transport record sent: the responder admits nothing before it.
    pub fn read_reply(mut self, reply: &[u8]) -> Result<(Session, Vec<u8>), LinkError> {
        let payload_len = read_handshake(&mut self.state, reply)?;
        if payload_len != 0 {
            return Err(LinkError::UnexpectedPayload);
        }
        let mut session = Session::finish(self.state, self.mode, None)?;
        let confirm = session.seal(&[CONFIRM_KIND])?;
        Ok((session, confirm))
    }
}

/// Desktop side, after reading message 1. Nothing has been sent yet, so an unenrolled key can
/// be refused here without the responder ever speaking.
#[derive(Debug)]
pub struct Responder {
    state: HandshakeState,
    mode: Mode,
    initiator_static: [u8; KEY_LEN],
    device_label: Option<String>,
}

impl Responder {
    /// `pair_psk` is the currently open pairing offer, if any; a PAIR hello without one is
    /// refused before snow runs.
    pub fn read_hello(
        local: &StaticKeypair,
        path: &[u8],
        first_message: &[u8],
        pair_psk: Option<&[u8; PSK_LEN]>,
    ) -> Result<Self, LinkError> {
        let [version, mode, noise @ ..] = first_message else {
            return Err(LinkError::Truncated);
        };
        if *version != WIRE_VERSION {
            return Err(LinkError::UnsupportedVersion(*version));
        }
        let mode = Mode::from_byte(*mode)?;
        let prologue = prologue(mode, path);
        let mut builder = Builder::new(params(mode.pattern())?)
            .local_private_key(&local.private)
            .and_then(|b| b.prologue(&prologue))
            .map_err(LinkError::Handshake)?;
        if mode == Mode::Pair {
            let psk = pair_psk.ok_or(LinkError::NoPairingOffer)?;
            builder = builder
                .psk(PAIR_PSK_POSITION, psk)
                .map_err(LinkError::Handshake)?;
        }
        let mut state = builder.build_responder().map_err(LinkError::Handshake)?;
        let mut payload = vec![0u8; noise.len()];
        let n = state
            .read_message(noise, &mut payload)
            .map_err(LinkError::Handshake)?;
        payload.truncate(n);
        let device_label = match mode {
            Mode::Pair => Some(parse_label(payload)?),
            Mode::Resume if payload.is_empty() => None,
            Mode::Resume => return Err(LinkError::UnexpectedPayload),
        };
        let initiator_static = match state.get_remote_static() {
            Some(rs) => fixed(rs, "initiator static key")?,
            None => {
                return Err(LinkError::KeyMaterialLength {
                    what: "initiator static key",
                    len: 0,
                    expected: KEY_LEN,
                });
            }
        };
        Ok(Self {
            state,
            mode,
            initiator_static,
            device_label,
        })
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The phone's authenticated static key, for the enrolled-device check.
    pub fn initiator_static(&self) -> &[u8; KEY_LEN] {
        &self.initiator_static
    }

    pub fn device_label(&self) -> Option<&str> {
        self.device_label.as_deref()
    }

    /// Writes message 2. The link is not admitted until [`AwaitingConfirm::admit`] succeeds.
    pub fn respond(mut self) -> Result<(AwaitingConfirm, Vec<u8>), LinkError> {
        let mut buf = vec![0u8; MAX_NOISE_MESSAGE];
        let n = self
            .state
            .write_message(&[], &mut buf)
            .map_err(LinkError::Handshake)?;
        buf.truncate(n);
        let session = Session::finish(self.state, self.mode, self.device_label)?;
        Ok((AwaitingConfirm { session }, buf))
    }
}

/// Desktop side after message 2: keys exist but the phone has not proven it derived them.
#[derive(Debug)]
pub struct AwaitingConfirm {
    session: Session,
}

impl AwaitingConfirm {
    /// Any failure is [`LinkError::ConfirmRejected`]: a replayed message 1 reaches this point
    /// and must be indistinguishable from any other forgery.
    pub fn admit(mut self, confirm: &[u8]) -> Result<Session, LinkError> {
        match self.session.open(confirm) {
            Ok(plain) if plain == [CONFIRM_KIND] => Ok(self.session),
            _ => Err(LinkError::ConfirmRejected),
        }
    }
}

/// An established, key-confirmed (desktop) or key-derived (phone) Noise transport.
#[derive(Debug)]
pub struct Session {
    transport: TransportState,
    mode: Mode,
    handshake_hash: [u8; HASH_LEN],
    remote_static: [u8; KEY_LEN],
    device_label: Option<String>,
}

impl Session {
    fn finish(
        state: HandshakeState,
        mode: Mode,
        device_label: Option<String>,
    ) -> Result<Self, LinkError> {
        let handshake_hash = fixed(state.get_handshake_hash(), "handshake hash")?;
        let remote_static = match state.get_remote_static() {
            Some(rs) => fixed(rs, "remote static key")?,
            None => {
                return Err(LinkError::KeyMaterialLength {
                    what: "remote static key",
                    len: 0,
                    expected: KEY_LEN,
                });
            }
        };
        let transport = state.into_transport_mode().map_err(LinkError::Handshake)?;
        Ok(Self {
            transport,
            mode,
            handshake_hash,
            remote_static,
            device_label,
        })
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Channel binding: identical on both ends of one genuine handshake, distinct otherwise.
    pub fn handshake_hash(&self) -> &[u8; HASH_LEN] {
        &self.handshake_hash
    }

    pub fn remote_static(&self) -> &[u8; KEY_LEN] {
        &self.remote_static
    }

    pub fn device_label(&self) -> Option<&str> {
        self.device_label.as_deref()
    }

    /// One Noise transport message; snow owns the nonce sequence.
    pub fn seal(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, LinkError> {
        let len = plaintext.len();
        if len > MAX_RECORD_PLAINTEXT {
            return Err(LinkError::RecordTooLarge { len });
        }
        let mut out = vec![0u8; len + TAG_LEN];
        let n = self
            .transport
            .write_message(plaintext, &mut out)
            .map_err(LinkError::Transport)?;
        out.truncate(n);
        Ok(out)
    }

    pub fn open(&mut self, record: &[u8]) -> Result<Vec<u8>, LinkError> {
        let mut out = vec![0u8; record.len()];
        let n = self
            .transport
            .read_message(record, &mut out)
            .map_err(LinkError::Transport)?;
        out.truncate(n);
        Ok(out)
    }
}

/// Domain tag so a fingerprint can never equal any other BLAKE2s value this protocol computes.
const FINGERPRINT_TAG: &[u8] = b"hylla.remote.fingerprint\0";
/// Digest bytes shown: 128 bits is collision-safe for a human comparison, 32 hex digits readable.
const FINGERPRINT_BYTES: usize = 16;

/// Human-comparable identity of a static public key, shown identically by desktop and phone.
/// A tagged BLAKE2s digest, never the key itself; snow computes it.
pub fn fingerprint(public: &[u8; KEY_LEN]) -> Result<String, LinkError> {
    use snow::params::HashChoice;
    use snow::resolvers::{CryptoResolver, DefaultResolver};
    let mut hash =
        DefaultResolver
            .resolve_hash(&HashChoice::Blake2s)
            .ok_or(LinkError::KeyMaterialLength {
                what: "blake2s resolver",
                len: 0,
                expected: HASH_LEN,
            })?;
    hash.input(FINGERPRINT_TAG);
    hash.input(public);
    let mut digest = [0u8; HASH_LEN];
    hash.result(&mut digest);
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(FINGERPRINT_BYTES * 3);
    for (i, pair) in digest[..FINGERPRINT_BYTES].chunks(2).enumerate() {
        if i > 0 {
            out.push(':');
        }
        for b in pair {
            out.push(char::from(DIGITS[usize::from(b >> 4)]));
            out.push(char::from(DIGITS[usize::from(b & 0x0f)]));
        }
    }
    Ok(out)
}

fn params(pattern: &str) -> Result<snow::params::NoiseParams, LinkError> {
    pattern.parse().map_err(LinkError::Handshake)
}

fn prologue(mode: Mode, path: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(PROLOGUE_TAG.len() + 1 + path.len());
    p.extend_from_slice(PROLOGUE_TAG);
    p.push(mode as u8);
    p.extend_from_slice(path);
    p
}

fn read_handshake(state: &mut HandshakeState, message: &[u8]) -> Result<usize, LinkError> {
    let mut payload = vec![0u8; message.len()];
    state
        .read_message(message, &mut payload)
        .map_err(LinkError::Handshake)
}

fn parse_label(payload: Vec<u8>) -> Result<String, LinkError> {
    let len = payload.len();
    if len > MAX_DEVICE_LABEL_BYTES {
        return Err(LinkError::LabelTooLong { len });
    }
    String::from_utf8(payload).map_err(|_| LinkError::LabelNotUtf8)
}

fn fixed<const N: usize>(bytes: &[u8], what: &'static str) -> Result<[u8; N], LinkError> {
    bytes.try_into().map_err(|_| LinkError::KeyMaterialLength {
        what,
        len: bytes.len(),
        expected: N,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> [u8; KEY_LEN] {
        let mut out = [0u8; KEY_LEN];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
        }
        out
    }

    #[test]
    fn a_fingerprint_is_stable_per_key_distinct_across_keys_and_carries_no_key_bytes() {
        let a = StaticKeypair::generate().unwrap();
        let b = StaticKeypair::generate().unwrap();
        let fa = fingerprint(a.public()).unwrap();
        assert_eq!(fa, fingerprint(a.public()).unwrap());
        assert_ne!(fa, fingerprint(b.public()).unwrap());
        assert_eq!(fa.len(), 39, "8 groups of 4 hex digits, 7 separators: {fa}");
        let key_hex: String = a.public().iter().map(|b| format!("{b:02x}")).collect();
        assert!(!key_hex.contains(&fa.replace(':', "")[..8]));
    }

    #[test]
    fn from_private_recovers_the_generated_public_key_and_matches_rfc7748() {
        let kp = StaticKeypair::generate().unwrap();
        let back = StaticKeypair::from_private(*kp.private()).unwrap();
        assert_eq!(back.public(), kp.public());

        // RFC 7748 §6.1 Alice: an oracle independent of snow.
        let alice = StaticKeypair::from_private(unhex(
            "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a",
        ))
        .unwrap();
        assert_eq!(
            alice.public(),
            &unhex("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a")
        );
    }
}
