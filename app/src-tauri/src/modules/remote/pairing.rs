//! Pairing: the persistent, revocable secret a device is given once, and the
//! AUTH token derived from it.

use std::fmt;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::http::StatusCode;
use hylla_config::{Cascade, ConfigError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::auth::RemoteAuth;

/// Seconds a minted pairing stays valid. Required once a bind is declared:
/// an undeclared lifetime would be a compiled one.
pub const PAIRING_TTL_KEY: &str = "remote_terminal.pairing_ttl_secs";

pub(super) async fn handle() -> StatusCode {
    StatusCode::NOT_IMPLEMENTED
}

#[derive(Debug)]
pub enum PairingError {
    Config(ConfigError),
    MissingTtl,
    ZeroTtl,
    TtlOutOfRange,
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Corrupt {
        path: PathBuf,
        reason: String,
    },
    Random(getrandom::Error),
    UnspecifiedHost(SocketAddr),
}

impl fmt::Display for PairingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(e) => write!(f, "remote pairing declaration unreadable: {e}"),
            Self::MissingTtl => write!(
                f,
                "{PAIRING_TTL_KEY} is not declared; a remote bind needs a pairing lifetime in seconds"
            ),
            Self::ZeroTtl => write!(f, "{PAIRING_TTL_KEY} = 0 would mint an already-expired pairing"),
            Self::TtlOutOfRange => write!(f, "{PAIRING_TTL_KEY} puts the expiry past the clock's range"),
            Self::Io { path, source } => {
                write!(f, "remote pairing file {}: {source}", path.display())
            }
            Self::Corrupt { path, reason } => write!(
                f,
                "remote pairing file {} is unreadable ({reason}); revoke to mint a new one",
                path.display()
            ),
            Self::Random(e) => write!(f, "no OS randomness for a pairing secret: {e}"),
            Self::UnspecifiedHost(addr) => write!(
                f,
                "remote terminal is bound to {addr}, which a phone cannot dial; declare an explicit address to show a pairing link"
            ),
        }
    }
}

impl PairingError {
    /// On-disk or OS state rather than the declaration: the app still launches
    /// so the operator can revoke from inside it.
    pub fn is_state(&self) -> bool {
        match self {
            Self::Io { .. } | Self::Corrupt { .. } | Self::Random(_) => true,
            Self::Config(_)
            | Self::MissingTtl
            | Self::ZeroTtl
            | Self::TtlOutOfRange
            | Self::UnspecifiedHost(_) => false,
        }
    }
}

impl std::error::Error for PairingError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Config(e) => Some(e),
            Self::Io { source, .. } => Some(source),
            Self::Random(e) => Some(e),
            Self::MissingTtl
            | Self::ZeroTtl
            | Self::TtlOutOfRange
            | Self::Corrupt { .. }
            | Self::UnspecifiedHost(_) => None,
        }
    }
}

/// Separates the AUTH token from any other use of the secret, so a token seen
/// on the wire says nothing about the stored secret.
const TOKEN_DOMAIN: &[u8] = b"hylla.remote_terminal.auth.v1";
const PAIRING_FILE: &str = "remote-pairing.json";
const SECRET_LEN: usize = 32;

pub struct Pairing {
    token: [u8; SECRET_LEN],
    expires_at: SystemTime,
}

impl Pairing {
    fn from_secret(secret: &[u8; SECRET_LEN], expires_at: SystemTime) -> Self {
        let digest = Sha256::new()
            .chain_update(TOKEN_DOMAIN)
            .chain_update(secret)
            .finalize();
        let mut token = [0u8; SECRET_LEN];
        token.copy_from_slice(&digest);
        Self { token, expires_at }
    }

    pub fn auth(&self) -> RemoteAuth {
        RemoteAuth::from_bytes(self.token).expiring_at(self.expires_at)
    }

    pub fn expires_at(&self) -> SystemTime {
        self.expires_at
    }

    /// The shape `parsePairingLink` reads on the phone; the token rides in the
    /// fragment so it never reaches a request line.
    pub fn link(&self, addr: SocketAddr) -> Result<String, PairingError> {
        if addr.ip().is_unspecified() {
            return Err(PairingError::UnspecifiedHost(addr));
        }
        Ok(format!("http://{addr}/#t={}", hex(&self.token)))
    }
}

impl RemoteAuth {
    /// The live pairing: the stored one while unexpired, otherwise a freshly
    /// minted and persisted one.
    pub fn current_pairing(cascade: &Cascade, now: SystemTime) -> Result<Pairing, PairingError> {
        PairingStore::open(cascade)?.current(now)
    }

    /// The stored pairing, expired or not, without minting.
    pub fn stored_pairing(cascade: &Cascade) -> Result<Option<Pairing>, PairingError> {
        PairingStore::open(cascade)?.stored()
    }

    /// Forgets the secret, so every code shown before fails AUTH once the
    /// server is rebuilt from the next pairing.
    pub fn revoke_pairing(cascade: &Cascade) -> Result<(), PairingError> {
        PairingStore::open(cascade)?.revoke()
    }
}

#[derive(Serialize, Deserialize)]
struct Stored {
    secret: String,
    expires_at_unix: u64,
}

impl fmt::Debug for Pairing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pairing")
            .field("token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

struct PairingStore {
    path: PathBuf,
    ttl: Duration,
}

impl PairingStore {
    fn open(cascade: &Cascade) -> Result<Self, PairingError> {
        let ttl = cascade
            .resolve_optional::<u64>(PAIRING_TTL_KEY)
            .map_err(PairingError::Config)?
            .ok_or(PairingError::MissingTtl)?
            .value;
        if ttl == 0 {
            return Err(PairingError::ZeroTtl);
        }
        let dirs = hylla_config::resolve_data_dirs(cascade, None).map_err(PairingError::Config)?;
        Ok(Self::at(
            dirs.root.path.as_std_path(),
            Duration::from_secs(ttl),
        ))
    }

    fn at(dir: &Path, ttl: Duration) -> Self {
        Self {
            path: dir.join(PAIRING_FILE),
            ttl,
        }
    }

    fn io(&self, source: std::io::Error) -> PairingError {
        PairingError::Io {
            path: self.path.clone(),
            source,
        }
    }

    fn corrupt(&self, reason: impl Into<String>) -> PairingError {
        PairingError::Corrupt {
            path: self.path.clone(),
            reason: reason.into(),
        }
    }

    fn stored(&self) -> Result<Option<Pairing>, PairingError> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(self.io(e)),
        };
        let stored: Stored =
            serde_json::from_slice(&bytes).map_err(|e| self.corrupt(e.to_string()))?;
        let secret =
            decode_secret(&stored.secret).ok_or_else(|| self.corrupt("secret is not 64 hex"))?;
        let expires_at = UNIX_EPOCH
            .checked_add(Duration::from_secs(stored.expires_at_unix))
            .ok_or_else(|| self.corrupt("expiry out of range"))?;
        Ok(Some(Pairing::from_secret(&secret, expires_at)))
    }

    fn current(&self, now: SystemTime) -> Result<Pairing, PairingError> {
        if let Some(pairing) = self.stored()? {
            if now < pairing.expires_at {
                return Ok(pairing);
            }
        }
        self.mint(now)
    }

    fn mint(&self, now: SystemTime) -> Result<Pairing, PairingError> {
        let mut secret = [0u8; SECRET_LEN];
        getrandom::fill(&mut secret).map_err(PairingError::Random)?;
        let expires_at_unix = now
            .checked_add(self.ttl)
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .ok_or(PairingError::TtlOutOfRange)?
            .as_secs();
        let body = serde_json::to_vec(&Stored {
            secret: hex(&secret),
            expires_at_unix,
        })
        .map_err(|e| self.corrupt(e.to_string()))?;
        self.write_private(&body)?;
        Ok(Pairing::from_secret(
            &secret,
            UNIX_EPOCH + Duration::from_secs(expires_at_unix),
        ))
    }

    /// Owner-only, and renamed into place so a crash mid-write never leaves a
    /// half secret that would read back as corrupt.
    fn write_private(&self, body: &[u8]) -> Result<(), PairingError> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| self.io(e))?;
        }
        let staging = self.path.with_extension("json.tmp");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&staging).map_err(|e| self.io(e))?;
        file.write_all(body).map_err(|e| self.io(e))?;
        file.sync_all().map_err(|e| self.io(e))?;
        std::fs::rename(&staging, &self.path).map_err(|e| self.io(e))
    }

    fn revoke(&self) -> Result<(), PairingError> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(self.io(e)),
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode_secret(text: &str) -> Option<[u8; SECRET_LEN]> {
    let ascii = text.as_bytes();
    if ascii.len() != SECRET_LEN * 2 {
        return None;
    }
    let mut out = [0u8; SECRET_LEN];
    let (pairs, _) = ascii.as_chunks::<2>();
    for (slot, pair) in out.iter_mut().zip(pairs) {
        *slot = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(out)
}

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use hylla_config::Layer;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::Message;

    const ORIGIN: &str = "tauri://localhost";
    const TTL: Duration = Duration::from_secs(3600);

    /// Offsets from a base put so that `at(1_000)` minted expiries are still
    /// ahead of the real clock, which AUTH checks them against.
    fn at(secs: u64) -> SystemTime {
        static BASE: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        let base = *BASE.get_or_init(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("a clock after the epoch")
                .as_secs()
                - 1_000
                - TTL.as_secs() / 2
        });
        UNIX_EPOCH + Duration::from_secs(base + secs)
    }

    fn token_of(link: &str) -> String {
        link.rsplit_once("#t=")
            .expect("a #t= fragment")
            .1
            .to_owned()
    }

    fn link_of(pairing: &Pairing) -> String {
        pairing
            .link("127.0.0.1:1".parse().expect("an address"))
            .expect("a link")
    }

    async fn serve(auth: RemoteAuth) -> super::super::RemoteServer {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__BIND", "127.0.0.1:0"),
                ("HYLLA_REMOTE_TERMINAL__ORIGINS", ORIGIN),
                ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "65536"),
                ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "64"),
                ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,2,8"),
                ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "4096"),
                ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "64"),
                ("HYLLA_REMOTE_TERMINAL__COMMANDS", "pty_list_shells"),
                ("HYLLA_REMOTE_TERMINAL__OUTBOUND_FRAMES", "256"),
                ("HYLLA_REMOTE_TERMINAL__CONCURRENT_CALLS", "8"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        super::super::start_if_declared(&cascade, auth, &super::super::mock_app_handle())
            .await
            .expect("a declared bind starts")
            .expect("a declared bind yields a server")
    }

    #[derive(Debug, PartialEq, Eq)]
    enum Answer {
        Closed(u16, String),
        /// The first post-auth frame, SESSIONS: the token was admitted.
        Sessions,
    }

    /// What the server answers `token` with.
    async fn close_for(addr: SocketAddr, token: &str) -> Answer {
        let mut request = format!("ws://{addr}/ws")
            .into_client_request()
            .expect("a client request");
        request
            .headers_mut()
            .insert("Origin", ORIGIN.parse().expect("an origin header"));
        let (mut ws, _) = tokio_tungstenite::connect_async(request)
            .await
            .expect("the upgrade");
        let mut frame = vec![0x01, 0x01];
        frame.extend_from_slice(token.as_bytes());
        ws.send(Message::Binary(frame.into()))
            .await
            .expect("the AUTH frame");
        match tokio::time::timeout(Duration::from_secs(15), ws.next()).await {
            Ok(Some(Ok(Message::Close(Some(close))))) => {
                Answer::Closed(u16::from(close.code), close.reason.to_string())
            }
            Ok(Some(Ok(Message::Binary(frame)))) if frame.first() == Some(&0x03) => {
                Answer::Sessions
            }
            other => panic!("expected a close or SESSIONS frame, got {other:?}"),
        }
    }

    fn rejected() -> Answer {
        Answer::Closed(4000, "rejected".to_owned())
    }

    fn admitted() -> Answer {
        Answer::Sessions
    }

    #[test]
    fn pairing_secret_survives_a_reopen_of_the_store() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let first = PairingStore::at(dir.path(), TTL)
            .current(at(1_000))
            .expect("a minted pairing");
        let reopened = PairingStore::at(dir.path(), TTL)
            .current(at(1_001))
            .expect("the persisted pairing");
        assert_eq!(
            (link_of(&reopened), reopened.expires_at()),
            (link_of(&first), at(1_000 + TTL.as_secs())),
        );
        let token = token_of(&link_of(&first));
        assert!(
            token.len() == 64
                && token
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "token {token:?} is not 64 lowercase hex"
        );
    }

    #[tokio::test]
    async fn revoked_pairing_token_is_refused_at_auth_with_the_uniform_close() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let store = PairingStore::at(dir.path(), TTL);
        let before = store.current(at(1_000)).expect("a minted pairing");
        let old = token_of(&link_of(&before));

        let server = serve(before.auth()).await;
        assert_eq!(close_for(server.addr(), &old).await, admitted());
        drop(server);

        store.revoke().expect("a revoke");
        let after = store.current(at(1_001)).expect("a fresh pairing");
        let server = serve(after.auth()).await;
        assert_eq!(
            (
                close_for(server.addr(), &old).await,
                close_for(server.addr(), &token_of(&link_of(&after))).await,
            ),
            (rejected(), admitted()),
        );
    }

    #[tokio::test]
    async fn expired_pairing_token_is_refused_at_auth_with_the_uniform_close() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let store = PairingStore::at(dir.path(), TTL);
        let minted = store.current(at(1_000)).expect("a minted pairing");
        let old = token_of(&link_of(&minted));

        let past_expiry = at(1_000 + TTL.as_secs());
        let after = store.current(past_expiry).expect("a re-minted pairing");
        let server = serve(after.auth()).await;
        assert_eq!(
            (
                close_for(server.addr(), &old).await,
                close_for(server.addr(), &token_of(&link_of(&after))).await,
                after.expires_at(),
            ),
            (rejected(), admitted(), at(1_000 + 2 * TTL.as_secs())),
        );
    }
}
