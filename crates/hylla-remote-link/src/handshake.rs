//! Sans-IO Noise handshake for the phone-desktop link.
//!
//! PAIR (`IKpsk1`) enrolls a phone: it pins the desktop key from the pairing link and proves
//! possession of the one-time secret. RESUME (`IK`) reconnects an enrolled phone; the responder
//! surfaces the phone's static key so the caller decides enrollment BEFORE replying.
//! Every byte of cryptography is snow's; this module only frames and sequences it.

use snow::resolvers::{BoxedCryptoResolver, CryptoResolver, DefaultResolver};
use snow::{Builder, HandshakeState, TransportState};
use zeroize::{Zeroize, Zeroizing};

/// Wire version byte. v1 was the plaintext AUTH frame; v2 carried no mac1. Neither is accepted.
pub const WIRE_VERSION: u8 = 0x03;
/// Bound into every handshake so a v3 transcript cannot be reinterpreted by another protocol.
pub const PROLOGUE_TAG: &[u8] = b"hylla.remote.v3\0";
/// Trailing MAC on the first message, keyed by the desktop's public key: a responder drops a
/// hello from anyone who never saw that key before spending a Diffie-Hellman on it (the
/// WireGuard mac1 construction).
pub const MAC1_LEN: usize = 16;
/// Domain tag so a mac1 key can never equal any other BLAKE2s value this protocol computes.
const MAC1_LABEL: &[u8] = b"hylla.remote.mac1\0";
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
    #[error("first message mac1 does not match this desktop's key")]
    Mac1Mismatch,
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

/// X25519 static keypair. Debug never prints the private half, and drop wipes it; a clone is
/// a second owner that wipes its own copy.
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

impl Drop for StaticKeypair {
    fn drop(&mut self) {
        self.wipe();
    }
}

impl zeroize::ZeroizeOnDrop for StaticKeypair {}

impl StaticKeypair {
    pub fn generate() -> Result<Self, LinkError> {
        let snow::Keypair { private, public } = Builder::new(params(RESUME_PATTERN)?)
            .generate_keypair()
            .map_err(LinkError::Handshake)?;
        // snow's Keypair never wipes itself; this copy is wiped on every path out.
        let private = Zeroizing::new(private);
        Ok(Self {
            private: fixed(&private, "private key")?,
            public: fixed(&public, "public key")?,
        })
    }

    /// The private half is the secret; the public half stays readable.
    fn wipe(&mut self) {
        self.private.zeroize();
    }

    /// Rebuilds a keypair from a stored private key alone, so storage never holds a public half
    /// that could disagree with it. Derivation is snow's X25519, never ours.
    pub fn from_private(private: [u8; KEY_LEN]) -> Result<Self, LinkError> {
        use snow::params::DHChoice;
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
        let wire = frame_hello(mode, desktop_public, &buf[..n])?;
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
        Self::read_hello_with(
            Box::new(DefaultResolver),
            local,
            path,
            first_message,
            pair_psk,
        )
    }

    /// mac1 is checked before snow sees a byte, so a hello from anyone who does not hold the
    /// desktop's public key costs no Diffie-Hellman.
    fn read_hello_with(
        resolver: BoxedCryptoResolver,
        local: &StaticKeypair,
        path: &[u8],
        first_message: &[u8],
        pair_psk: Option<&[u8; PSK_LEN]>,
    ) -> Result<Self, LinkError> {
        let [version, mode, rest @ ..] = first_message else {
            return Err(LinkError::Truncated);
        };
        if *version != WIRE_VERSION {
            return Err(LinkError::UnsupportedVersion(*version));
        }
        let mode = Mode::from_byte(*mode)?;
        let covered_len = first_message
            .len()
            .checked_sub(MAC1_LEN)
            .filter(|&n| n > 2)
            .ok_or(LinkError::Truncated)?;
        let (covered, mac) = first_message.split_at(covered_len);
        if !constant_time_eq(mac, &mac1(local.public(), covered)?) {
            return Err(LinkError::Mac1Mismatch);
        }
        let noise = &rest[..covered_len - 2];
        let prologue = prologue(mode, path);
        let mut builder = Builder::with_resolver(params(mode.pattern())?, resolver)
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
    let mut hash = blake2s()?;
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

/// Domain tag so a match code can never equal any other BLAKE2s value this protocol computes.
const MATCH_CODE_TAG: &[u8] = b"hylla.remote.match\0";
/// Six digits: a racing phone must land on the owner's code by chance, one handshake per try.
const MATCH_CODE_DIGITS: u32 = 6;

/// The short code both screens show for one handshake, so the owner can tell which waiting
/// phone is theirs. Derived from the handshake hash, which differs for every handshake and is
/// identical on both ends of a genuine one. Written `123 456`.
pub fn match_code(handshake_hash: &[u8; HASH_LEN]) -> Result<String, LinkError> {
    let mut hash = blake2s()?;
    hash.input(MATCH_CODE_TAG);
    hash.input(handshake_hash);
    let mut digest = [0u8; HASH_LEN];
    hash.result(&mut digest);
    let [a, b, c, d, e, f, g, h, ..] = digest;
    let n = u64::from_be_bytes([a, b, c, d, e, f, g, h]) % 10u64.pow(MATCH_CODE_DIGITS);
    let digits = format!("{n:06}");
    Ok(format!("{} {}", &digits[..3], &digits[3..]))
}

/// The first message on the wire: `[version][mode] ‖ noise message 1 ‖ mac1`, mac1 covering
/// everything before it. Public so an independent Noise implementation's message 1 can be framed
/// for the differential test.
pub fn frame_hello(
    mode: Mode,
    desktop_public: &[u8; KEY_LEN],
    noise: &[u8],
) -> Result<Vec<u8>, LinkError> {
    let mut wire = Vec::with_capacity(2 + noise.len() + MAC1_LEN);
    wire.push(WIRE_VERSION);
    wire.push(mode as u8);
    wire.extend_from_slice(noise);
    let mac = mac1(desktop_public, &wire)?;
    wire.extend_from_slice(&mac);
    Ok(wire)
}

/// HMAC-BLAKE2s keyed by `BLAKE2s(label ‖ desktop public)`, truncated to [`MAC1_LEN`]. HMAC
/// because it is the keyed construction snow exposes, so the MAC adds no primitive of our own.
fn mac1(desktop_public: &[u8; KEY_LEN], covered: &[u8]) -> Result<[u8; MAC1_LEN], LinkError> {
    let mut hash = blake2s()?;
    hash.input(MAC1_LABEL);
    hash.input(desktop_public);
    let mut key = [0u8; HASH_LEN];
    hash.result(&mut key);
    let mut full = [0u8; HASH_LEN];
    hash.hmac(&key, covered, &mut full);
    fixed(&full[..MAC1_LEN], "mac1")
}

/// Branch-free over the bytes, so the refusal time does not reveal how much of a mac matched.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len()
        && std::hint::black_box(a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y))) == 0
}

fn blake2s() -> Result<Box<dyn snow::types::Hash>, LinkError> {
    DefaultResolver
        .resolve_hash(&snow::params::HashChoice::Blake2s)
        .ok_or(LinkError::KeyMaterialLength {
            what: "blake2s resolver",
            len: 0,
            expected: HASH_LEN,
        })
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

    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use snow::params::{CipherChoice, DHChoice, HashChoice};
    use snow::resolvers::{CryptoResolver, DefaultResolver};
    use snow::types::{Cipher, Dh, Hash, Random};

    /// snow's own primitives, with every Diffie-Hellman counted.
    struct CountingResolver(Arc<AtomicUsize>);

    struct CountingDh {
        inner: Box<dyn Dh>,
        count: Arc<AtomicUsize>,
    }

    impl CryptoResolver for CountingResolver {
        fn resolve_rng(&self) -> Option<Box<dyn Random>> {
            DefaultResolver.resolve_rng()
        }
        fn resolve_dh(&self, choice: &DHChoice) -> Option<Box<dyn Dh>> {
            let inner = DefaultResolver.resolve_dh(choice)?;
            Some(Box::new(CountingDh {
                inner,
                count: self.0.clone(),
            }))
        }
        fn resolve_hash(&self, choice: &HashChoice) -> Option<Box<dyn Hash>> {
            DefaultResolver.resolve_hash(choice)
        }
        fn resolve_cipher(&self, choice: &CipherChoice) -> Option<Box<dyn Cipher>> {
            DefaultResolver.resolve_cipher(choice)
        }
    }

    impl Dh for CountingDh {
        fn name(&self) -> &'static str {
            self.inner.name()
        }
        fn pub_len(&self) -> usize {
            self.inner.pub_len()
        }
        fn priv_len(&self) -> usize {
            self.inner.priv_len()
        }
        fn set(&mut self, privkey: &[u8]) {
            self.inner.set(privkey);
        }
        fn generate(&mut self, rng: &mut dyn Random) -> Result<(), snow::Error> {
            self.inner.generate(rng)
        }
        fn pubkey(&self) -> &[u8] {
            self.inner.pubkey()
        }
        fn privkey(&self) -> &[u8] {
            self.inner.privkey()
        }
        fn dh(&self, pubkey: &[u8], out: &mut [u8]) -> Result<(), snow::Error> {
            self.count.fetch_add(1, Ordering::SeqCst);
            self.inner.dh(pubkey, out)
        }
    }

    fn counted_read(
        desktop: &StaticKeypair,
        hello: &[u8],
        psk: Option<&[u8; PSK_LEN]>,
    ) -> (Result<Responder, LinkError>, usize) {
        let count = Arc::new(AtomicUsize::new(0));
        let read = Responder::read_hello_with(
            Box::new(CountingResolver(count.clone())),
            desktop,
            b"/ws",
            hello,
            psk,
        );
        (read, count.load(Ordering::SeqCst))
    }

    #[test]
    fn a_hello_with_a_wrong_mac1_is_closed_before_any_dh_and_a_correct_one_proceeds() {
        let phone = StaticKeypair::generate().unwrap();
        let desktop = StaticKeypair::generate().unwrap();
        let psk = [9u8; PSK_LEN];
        let (_, pair) = Initiator::pair(&phone, desktop.public(), &psk, "p", b"/ws").unwrap();
        let (_, resume) = Initiator::resume(&phone, desktop.public(), b"/ws").unwrap();

        for (hello, offer) in [(&pair, Some(&psk)), (&resume, None)] {
            let (genuine, dh) = counted_read(&desktop, hello, offer);
            assert!(genuine.is_ok(), "{genuine:?}");
            // IK message 1 costs the responder es and ss.
            assert_eq!(dh, 2);

            let mut flipped = hello.clone();
            *flipped.last_mut().unwrap() ^= 0x01;
            let (read, dh) = counted_read(&desktop, &flipped, offer);
            assert!(matches!(read, Err(LinkError::Mac1Mismatch)), "{read:?}");
            assert_eq!(dh, 0);

            // A noise byte changed under an intact mac1: the mac covers the whole message.
            let mut body = hello.clone();
            body[5] ^= 0x01;
            let (read, dh) = counted_read(&desktop, &body, offer);
            assert!(matches!(read, Err(LinkError::Mac1Mismatch)), "{read:?}");
            assert_eq!(dh, 0);

            // Keyed to another desktop: a prober that never saw this desktop's key.
            let other = StaticKeypair::generate().unwrap();
            let noise = &hello[2..hello.len() - MAC1_LEN];
            let mode = Mode::from_byte(hello[1]).unwrap();
            let foreign = frame_hello(mode, other.public(), noise).unwrap();
            let (read, dh) = counted_read(&desktop, &foreign, offer);
            assert!(matches!(read, Err(LinkError::Mac1Mismatch)), "{read:?}");
            assert_eq!(dh, 0);
        }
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

    /// One whole PAIR: the match code each end would show.
    fn paired_codes(
        phone: &StaticKeypair,
        desktop: &StaticKeypair,
        psk: &[u8; PSK_LEN],
    ) -> (String, String) {
        let (initiator, hello) =
            Initiator::pair(phone, desktop.public(), psk, "p", b"/ws").unwrap();
        let (awaiting, reply) = Responder::read_hello(desktop, b"/ws", &hello, Some(psk))
            .unwrap()
            .respond()
            .unwrap();
        let (phone_side, confirm) = initiator.read_reply(&reply).unwrap();
        let desktop_side = awaiting.admit(&confirm).unwrap();
        (
            match_code(phone_side.handshake_hash()).unwrap(),
            match_code(desktop_side.handshake_hash()).unwrap(),
        )
    }

    /// Both screens show the same code for one handshake, and a second phone racing with the
    /// same QR gets its own.
    #[test]
    fn a_match_code_is_the_same_on_both_ends_and_differs_per_handshake() {
        let desktop = StaticKeypair::generate().unwrap();
        let psk = [9u8; PSK_LEN];
        let (owner_phone, owner_desktop) =
            paired_codes(&StaticKeypair::generate().unwrap(), &desktop, &psk);
        let (racer_phone, racer_desktop) =
            paired_codes(&StaticKeypair::generate().unwrap(), &desktop, &psk);
        let shape = |c: &str| {
            c.len() == 7
                && c.as_bytes()[3] == b' '
                && c.chars().filter(char::is_ascii_digit).count() == 6
        };

        assert_eq!(
            (
                owner_phone == owner_desktop,
                racer_phone == racer_desktop,
                owner_phone == racer_phone,
                shape(&owner_phone),
            ),
            (true, true, false, true),
            "{owner_phone} {owner_desktop} {racer_phone} {racer_desktop}"
        );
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

    fn wipes_on_drop<T: zeroize::ZeroizeOnDrop>() {}

    #[test]
    fn wipe_zeroes_the_private_half_and_keeps_the_public_one() {
        wipes_on_drop::<StaticKeypair>();
        let mut kp = StaticKeypair::from_parts([7u8; KEY_LEN], [8u8; KEY_LEN]);
        let mut clone = kp.clone();
        kp.wipe();
        assert_eq!(kp.private(), &[0u8; KEY_LEN]);
        assert_eq!(kp.public(), &[8u8; KEY_LEN]);
        assert_eq!(
            clone.private(),
            &[7u8; KEY_LEN],
            "a clone owns its own copy"
        );
        clone.wipe();
        assert_eq!(clone.private(), &[0u8; KEY_LEN]);
    }
}
