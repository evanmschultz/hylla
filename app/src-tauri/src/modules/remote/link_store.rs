//! The desktop half of the encrypted link: its static key, the one open
//! pairing offer, and the enrolled phones, persisted owner-only.

use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hylla_config::{Cascade, ConfigError};
use hylla_remote_link::handshake::{LinkError, StaticKeypair, KEY_LEN};
use hylla_remote_link::link::{PairingSecret, SECRET_LEN};
use serde::{Deserialize, Serialize};

use super::pairing::PAIRING_TTL_KEY;

/// Seconds an enrolled phone stays admitted. Required once a bind is
/// declared: an undeclared lifetime would be a compiled one.
pub const DEVICE_TTL_KEY: &str = "remote_terminal.device_ttl_secs";

const LINK_FILE: &str = "remote-link.json";
const DEVICE_ID_LEN: usize = 16;

#[derive(Debug)]
pub enum LinkStoreError {
    Config(ConfigError),
    MissingTtl(&'static str),
    ZeroTtl(&'static str),
    TtlOutOfRange(&'static str),
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Corrupt {
        path: PathBuf,
        reason: String,
    },
    Random(getrandom::Error),
    Key(LinkError),
    NoOffer,
    OfferExpired,
    SecretMismatch,
    UnknownDevice(String),
}

impl fmt::Display for LinkStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(e) => write!(f, "remote link declaration unreadable: {e}"),
            Self::MissingTtl(key) => write!(
                f,
                "{key} is not declared; a remote bind needs this lifetime in seconds"
            ),
            Self::ZeroTtl(key) => write!(f, "{key} = 0 would expire on creation"),
            Self::TtlOutOfRange(key) => write!(f, "{key} puts an expiry past the clock's range"),
            Self::Io { path, source } => {
                write!(f, "remote link file {}: {source}", path.display())
            }
            Self::Corrupt { path, reason } => write!(
                f,
                "remote link file {} is unreadable ({reason}); rotate to start over",
                path.display()
            ),
            Self::Random(e) => write!(f, "no OS randomness for a pairing offer: {e}"),
            Self::Key(e) => write!(f, "desktop link key unusable: {e}"),
            Self::NoOffer => write!(f, "no pairing offer is open"),
            Self::OfferExpired => write!(f, "the pairing offer has expired"),
            Self::SecretMismatch => write!(f, "the pairing secret does not match the open offer"),
            Self::UnknownDevice(id) => write!(f, "no enrolled device has id {id}"),
        }
    }
}

impl LinkStoreError {
    /// On-disk or OS state rather than the declaration: the app still launches
    /// so the operator can repair it from inside.
    pub fn is_state(&self) -> bool {
        match self {
            Self::Io { .. }
            | Self::Corrupt { .. }
            | Self::Random(_)
            | Self::Key(_)
            | Self::NoOffer
            | Self::OfferExpired
            | Self::SecretMismatch
            | Self::UnknownDevice(_) => true,
            Self::Config(_) | Self::MissingTtl(_) | Self::ZeroTtl(_) | Self::TtlOutOfRange(_) => {
                false
            }
        }
    }
}

impl std::error::Error for LinkStoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Config(e) => Some(e),
            Self::Io { source, .. } => Some(source),
            Self::Random(e) => Some(e),
            Self::Key(e) => Some(e),
            Self::MissingTtl(_)
            | Self::ZeroTtl(_)
            | Self::TtlOutOfRange(_)
            | Self::Corrupt { .. }
            | Self::NoOffer
            | Self::OfferExpired
            | Self::SecretMismatch
            | Self::UnknownDevice(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LinkTtls {
    pub offer: Duration,
    pub device: Duration,
}

const MAX_OFFER_LIFETIME: Duration = Duration::from_secs(600);

pub struct Offer {
    minted_at_unix: u64,
    secret: PairingSecret,
    expires_at: SystemTime,
}

impl Offer {
    pub fn secret(&self) -> &PairingSecret {
        &self.secret
    }

    pub fn expires_at(&self) -> SystemTime {
        self.expires_at
    }
}

impl fmt::Debug for Offer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Offer")
            .field("secret", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub has_resumed: Option<bool>,
    pub id: String,
    pub public: [u8; KEY_LEN],
    pub label: String,
    pub enrolled_at: SystemTime,
    pub expires_at: SystemTime,
}

pub struct LinkStore {
    path: PathBuf,
    ttls: LinkTtls,
    keypair: StaticKeypair,
    offer: Option<Offer>,
    devices: Vec<Device>,
}

impl fmt::Debug for LinkStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkStore")
            .field("path", &self.path)
            .field("ttls", &self.ttls)
            .field("public", &hex(self.keypair.public()))
            .field("private", &"<redacted>")
            .field("offer", &self.offer)
            .field("devices", &self.devices)
            .finish()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredOffer {
    minted_at_unix: Option<u64>,
    secret: String,
    expires_at_unix: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredDevice {
    #[serde(default)]
    has_resumed: Option<bool>,
    id: String,
    public: String,
    label: String,
    enrolled_at_unix: u64,
    expires_at_unix: u64,
}

/// No public half: it is re-derived from the private key on load, so the two
/// can never disagree on disk.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    private_key: String,
    offer: Option<StoredOffer>,
    devices: Vec<StoredDevice>,
}

impl LinkStore {
    /// The data dir's store, created with a fresh desktop key on first use.
    pub fn load_or_create(cascade: &Cascade) -> Result<Self, LinkStoreError> {
        let ttls = LinkTtls {
            offer: required_ttl(cascade, PAIRING_TTL_KEY)?,
            device: required_ttl(cascade, DEVICE_TTL_KEY)?,
        };
        let dirs =
            hylla_config::resolve_data_dirs(cascade, None).map_err(LinkStoreError::Config)?;
        Self::load_or_create_at(dirs.root.path.as_std_path(), ttls)
    }

    /// A new desktop key with no offer and no phones, written over whatever the
    /// file held, unreadable or not: rotation for a store that cannot load.
    pub fn replace(cascade: &Cascade) -> Result<Self, LinkStoreError> {
        let ttls = LinkTtls {
            offer: required_ttl(cascade, PAIRING_TTL_KEY)?,
            device: required_ttl(cascade, DEVICE_TTL_KEY)?,
        };
        let dirs =
            hylla_config::resolve_data_dirs(cascade, None).map_err(LinkStoreError::Config)?;
        Self::replace_at(dirs.root.path.as_std_path(), ttls)
    }

    pub fn replace_at(dir: &Path, ttls: LinkTtls) -> Result<Self, LinkStoreError> {
        let store = Self {
            path: dir.join(LINK_FILE),
            ttls,
            keypair: StaticKeypair::generate().map_err(LinkStoreError::Key)?,
            offer: None,
            devices: Vec::new(),
        };
        store.persist(store.keypair.private(), None, &store.devices)?;
        Ok(store)
    }

    pub fn load_or_create_at(dir: &Path, ttls: LinkTtls) -> Result<Self, LinkStoreError> {
        let path = dir.join(LINK_FILE);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Self::replace_at(dir, ttls);
            }
            Err(e) => return Err(LinkStoreError::Io { path, source: e }),
        };
        let corrupt = |reason: String| LinkStoreError::Corrupt {
            path: path.clone(),
            reason,
        };
        let stored: Stored = serde_json::from_slice(&bytes).map_err(|e| corrupt(e.to_string()))?;
        let private = decode::<KEY_LEN>(&stored.private_key)
            .ok_or_else(|| corrupt("private_key is not 64 hex".to_owned()))?;
        let keypair = StaticKeypair::from_private(private)
            .map_err(|e| corrupt(format!("private_key: {e}")))?;
        let offer = stored
            .offer
            // Legacy offers have no provable age. Never renew one on restart.
            .and_then(|o| Some((o.minted_at_unix?, o)))
            .map(|(minted_at_unix, o)| {
                let latest = minted_at_unix.saturating_add(MAX_OFFER_LIFETIME.as_secs());
                Ok::<_, LinkStoreError>(Offer {
                    minted_at_unix,
                    secret: PairingSecret::from_bytes(
                        decode::<SECRET_LEN>(&o.secret)
                            .ok_or_else(|| corrupt("offer secret is not 64 hex".to_owned()))?,
                    ),
                    expires_at: unix(o.expires_at_unix.min(latest))
                        .ok_or_else(|| corrupt("offer expiry out of range".to_owned()))?,
                })
            })
            .transpose()?;
        let devices = stored
            .devices
            .into_iter()
            .map(|d| {
                Ok(Device {
                    has_resumed: d.has_resumed,
                    public: decode::<KEY_LEN>(&d.public).ok_or_else(|| {
                        corrupt(format!("device {} public key is not 64 hex", d.id))
                    })?,
                    enrolled_at: unix(d.enrolled_at_unix).ok_or_else(|| {
                        corrupt(format!("device {} enrolled_at out of range", d.id))
                    })?,
                    expires_at: unix(d.expires_at_unix)
                        .ok_or_else(|| corrupt(format!("device {} expiry out of range", d.id)))?,
                    id: d.id,
                    label: d.label,
                })
            })
            .collect::<Result<Vec<_>, LinkStoreError>>()?;
        Ok(Self {
            path,
            ttls,
            keypair,
            offer,
            devices,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn keypair(&self) -> &StaticKeypair {
        &self.keypair
    }

    pub fn offer(&self) -> Option<&Offer> {
        self.offer.as_ref()
    }

    pub fn offer_remaining(&self, secret: &[u8; SECRET_LEN], now: SystemTime) -> Option<Duration> {
        let offer = self.offer()?;
        let remaining = offer.expires_at.duration_since(now).ok()?;
        (!remaining.is_zero() && secrets_equal(offer.secret.as_bytes(), secret))
            .then_some(remaining.min(MAX_OFFER_LIFETIME))
    }

    pub fn devices(&self) -> &[Device] {
        &self.devices
    }

    /// Replaces any open offer, so only the most recently shown link pairs.
    pub fn mint_offer(&mut self, now: SystemTime) -> Result<&Offer, LinkStoreError> {
        let mut secret = [0u8; SECRET_LEN];
        getrandom::fill(&mut secret).map_err(LinkStoreError::Random)?;
        let offer = Offer {
            minted_at_unix: unix_secs(now),
            secret: PairingSecret::from_bytes(secret),
            expires_at: expiry(
                now,
                self.ttls.offer.min(MAX_OFFER_LIFETIME),
                PAIRING_TTL_KEY,
            )?,
        };
        self.persist(self.keypair.private(), Some(&offer), &self.devices)?;
        Ok(self.offer.insert(offer))
    }

    /// Checks the secret, then clears the offer and enrolls the device in ONE
    /// rename, so no crash can leave the offer reusable beside an enrollment.
    pub fn consume_offer_and_enroll(
        &mut self,
        secret: &PairingSecret,
        public: &[u8; KEY_LEN],
        label: &str,
        now: SystemTime,
    ) -> Result<&Device, LinkStoreError> {
        let offer = self.offer.as_ref().ok_or(LinkStoreError::NoOffer)?;
        if !secrets_equal(offer.secret.as_bytes(), secret.as_bytes()) {
            return Err(LinkStoreError::SecretMismatch);
        }
        if now >= offer.expires_at {
            return Err(LinkStoreError::OfferExpired);
        }
        let mut id = [0u8; DEVICE_ID_LEN];
        getrandom::fill(&mut id).map_err(LinkStoreError::Random)?;
        let device = Device {
            has_resumed: Some(false),
            id: hex(&id),
            public: *public,
            label: label.to_owned(),
            enrolled_at: unix(unix_secs(now))
                .ok_or(LinkStoreError::TtlOutOfRange(DEVICE_TTL_KEY))?,
            expires_at: expiry(now, self.ttls.device, DEVICE_TTL_KEY)?,
        };
        // A phone pairing again keeps one entry: its key is its identity.
        let mut devices: Vec<Device> = self
            .devices
            .iter()
            .filter(|d| d.public != *public)
            .cloned()
            .collect();
        devices.push(device);
        self.persist(self.keypair.private(), None, &devices)?;
        self.offer = None;
        self.devices = devices;
        Ok(self.devices.last().expect("just pushed"))
    }

    /// A late CONFIRM must not mark a replacement grant for the same key as linked.
    pub fn note_resume(&mut self, id: &str) -> Result<(), LinkStoreError> {
        let Some(index) = self
            .devices
            .iter()
            .position(|d| d.id == id && d.has_resumed != Some(true))
        else {
            return Ok(());
        };
        let mut devices = self.devices.clone();
        devices[index].has_resumed = Some(true);
        self.persist(self.keypair.private(), self.offer.as_ref(), &devices)?;
        self.devices = devices;
        Ok(())
    }

    pub fn revoke(&mut self, device_id: &str) -> Result<(), LinkStoreError> {
        let devices: Vec<Device> = self
            .devices
            .iter()
            .filter(|d| d.id != device_id)
            .cloned()
            .collect();
        if devices.len() == self.devices.len() {
            return Err(LinkStoreError::UnknownDevice(device_id.to_owned()));
        }
        self.persist(self.keypair.private(), self.offer.as_ref(), &devices)?;
        self.devices = devices;
        Ok(())
    }

    /// A new desktop identity: every phone and the open offer pinned the old
    /// key, so all are dropped and every phone pairs again.
    pub fn rotate(&mut self) -> Result<(), LinkStoreError> {
        let keypair = StaticKeypair::generate().map_err(LinkStoreError::Key)?;
        self.persist(keypair.private(), None, &[])?;
        self.keypair = keypair;
        self.offer = None;
        self.devices.clear();
        Ok(())
    }

    /// Drops devices and the offer whose expiry has been reached.
    pub fn prune_expired(&mut self, now: SystemTime) -> Result<(), LinkStoreError> {
        let devices: Vec<Device> = self
            .devices
            .iter()
            .filter(|d| now < d.expires_at)
            .cloned()
            .collect();
        let offer_live = self.offer.as_ref().is_some_and(|o| now < o.expires_at);
        let offer_changed = self.offer.is_some() && !offer_live;
        if devices.len() == self.devices.len() && !offer_changed {
            return Ok(());
        }
        let offer = if offer_live {
            self.offer.as_ref()
        } else {
            None
        };
        self.persist(self.keypair.private(), offer, &devices)?;
        if !offer_live {
            self.offer = None;
        }
        self.devices = devices;
        Ok(())
    }

    /// Writes the next state before memory adopts it, so a failed write leaves
    /// the store as it was on disk.
    fn persist(
        &self,
        private: &[u8; KEY_LEN],
        offer: Option<&Offer>,
        devices: &[Device],
    ) -> Result<(), LinkStoreError> {
        let stored = Stored {
            private_key: hex(private),
            offer: offer.map(|o| StoredOffer {
                minted_at_unix: Some(o.minted_at_unix),
                secret: hex(o.secret.as_bytes()),
                expires_at_unix: unix_secs(o.expires_at),
            }),
            devices: devices
                .iter()
                .map(|d| StoredDevice {
                    has_resumed: d.has_resumed,
                    id: d.id.clone(),
                    public: hex(&d.public),
                    label: d.label.clone(),
                    enrolled_at_unix: unix_secs(d.enrolled_at),
                    expires_at_unix: unix_secs(d.expires_at),
                })
                .collect(),
        };
        let body = serde_json::to_vec(&stored).map_err(|e| LinkStoreError::Corrupt {
            path: self.path.clone(),
            reason: e.to_string(),
        })?;
        self.write_private(&body)
    }

    /// Owner-only, and renamed into place so a crash mid-write never leaves a
    /// half key that would read back as corrupt.
    fn write_private(&self, body: &[u8]) -> Result<(), LinkStoreError> {
        let io = |source| LinkStoreError::Io {
            path: self.path.clone(),
            source,
        };
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let staging = self.path.with_extension("json.tmp");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&staging).map_err(io)?;
        file.write_all(body).map_err(io)?;
        file.sync_all().map_err(io)?;
        std::fs::rename(&staging, &self.path).map_err(io)
    }
}

fn required_ttl(cascade: &Cascade, key: &'static str) -> Result<Duration, LinkStoreError> {
    let secs = cascade
        .resolve_optional::<u64>(key)
        .map_err(LinkStoreError::Config)?
        .ok_or(LinkStoreError::MissingTtl(key))?
        .value;
    if secs == 0 {
        return Err(LinkStoreError::ZeroTtl(key));
    }
    Ok(Duration::from_secs(secs))
}

/// Whole seconds, matching what the file can hold, so a reopened store
/// compares expiries equal to the one that wrote them.
fn expiry(now: SystemTime, ttl: Duration, key: &'static str) -> Result<SystemTime, LinkStoreError> {
    now.checked_add(ttl)
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| unix(d.as_secs()))
        .ok_or(LinkStoreError::TtlOutOfRange(key))
}

fn unix(secs: u64) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_secs(secs))
}

fn unix_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Folded over the full width so the time taken does not reveal where the
/// first mismatching byte sits.
fn secrets_equal(a: &[u8; SECRET_LEN], b: &[u8; SECRET_LEN]) -> bool {
    let diff = a
        .iter()
        .zip(b.iter())
        .fold(0u8, |acc, (x, y)| std::hint::black_box(acc | (x ^ y)));
    std::hint::black_box(diff) == 0
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode<const N: usize>(text: &str) -> Option<[u8; N]> {
    let ascii = text.as_bytes();
    if ascii.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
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

    const TTLS: LinkTtls = LinkTtls {
        offer: Duration::from_secs(600),
        device: Duration::from_secs(3600),
    };

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_800_000_000 + secs)
    }

    fn phone(n: u8) -> [u8; KEY_LEN] {
        *StaticKeypair::from_private([n; KEY_LEN])
            .expect("a phone key")
            .public()
    }

    fn open(dir: &Path) -> LinkStore {
        LinkStore::load_or_create_at(dir, TTLS).expect("the store opens")
    }

    fn offered(store: &mut LinkStore, now: SystemTime) -> PairingSecret {
        store.mint_offer(now).expect("an offer").secret().clone()
    }

    fn enroll(store: &mut LinkStore, label: &str, key: u8, now: SystemTime) -> String {
        let secret = offered(store, now);
        store
            .consume_offer_and_enroll(&secret, &phone(key), label, now)
            .expect("the offer enrolls")
            .id
            .clone()
    }

    #[test]
    fn enrolling_consumes_the_offer_and_revoking_one_device_keeps_the_other_across_a_reopen() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut store = open(dir.path());
        let desktop = *store.keypair().public();
        let ipad = enroll(&mut store, "ipad", 1, at(0));
        let offer_after_first = store.offer().is_some();
        let iphone = enroll(&mut store, "iphone", 2, at(10));
        store.revoke(&ipad).expect("a revoke");

        let reopened = open(dir.path());
        let secret = store.offer().map(|o| hex(o.secret().as_bytes()));
        let printed = format!("{reopened:?}");
        let private = hex(reopened.keypair().private());
        #[cfg(unix)]
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(reopened.path())
                .expect("the file")
                .permissions(),
        ) & 0o777;
        #[cfg(not(unix))]
        let mode = 0o600;

        assert_eq!(
            (
                offer_after_first,
                reopened.offer().is_none(),
                *reopened.keypair().public() == desktop,
                reopened
                    .devices()
                    .iter()
                    .map(|d| (d.id.as_str(), d.label.as_str(), d.public, d.expires_at))
                    .collect::<Vec<_>>(),
                printed.contains(&private),
                mode,
            ),
            (
                false,
                true,
                true,
                vec![(iphone.as_str(), "iphone", phone(2), at(10 + 3600))],
                false,
                0o600,
            ),
            "{printed} / {secret:?}"
        );
    }

    #[test]
    fn a_second_consume_with_the_same_secret_fails() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut store = open(dir.path());
        let secret = offered(&mut store, at(0));
        let printed = format!("{store:?}");
        let leaked = printed.contains(&hex(secret.as_bytes()));
        store
            .consume_offer_and_enroll(&secret, &phone(1), "first", at(1))
            .expect("the first consume enrolls");
        let again = store
            .consume_offer_and_enroll(&secret, &phone(2), "second", at(2))
            .map(|_| ());
        let mut reopened = open(dir.path());
        let after_reopen = reopened
            .consume_offer_and_enroll(&secret, &phone(3), "third", at(3))
            .map(|_| ());

        let wrong = offered(&mut reopened, at(4));
        let mut flipped = *wrong.as_bytes();
        flipped[31] ^= 1;
        let mismatch = reopened
            .consume_offer_and_enroll(
                &PairingSecret::from_bytes(flipped),
                &phone(4),
                "fourth",
                at(5),
            )
            .map(|_| ());
        let expired = reopened
            .consume_offer_and_enroll(&wrong, &phone(5), "fifth", at(4 + 600))
            .map(|_| ());

        assert_eq!(
            (
                leaked,
                matches!(again, Err(LinkStoreError::NoOffer)),
                matches!(after_reopen, Err(LinkStoreError::NoOffer)),
                matches!(mismatch, Err(LinkStoreError::SecretMismatch)),
                matches!(expired, Err(LinkStoreError::OfferExpired)),
                reopened.devices().len(),
            ),
            (false, true, true, true, true, 1),
        );
    }

    #[test]
    fn a_long_setting_cannot_extend_an_offer_even_across_restart() {
        for (configured, lifetime) in [(86400, 600), (90, 90)] {
            let dir = tempfile::tempdir().expect("a temp dir");
            let ttls = LinkTtls {
                offer: Duration::from_secs(configured),
                ..TTLS
            };
            let mut store = LinkStore::load_or_create_at(dir.path(), ttls).unwrap();
            let secret = offered(&mut store, at(17));
            assert_eq!(store.offer().unwrap().expires_at(), at(17 + lifetime));
            let mut reopened = LinkStore::load_or_create_at(dir.path(), ttls).unwrap();
            assert!(matches!(
                reopened.consume_offer_and_enroll(&secret, &phone(1), "late", at(17 + lifetime)),
                Err(LinkStoreError::OfferExpired)
            ));
            assert!(reopened.devices().is_empty());
        }
    }

    #[test]
    fn an_undated_legacy_offer_is_discarded_but_enrollment_survives() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open(dir.path());
        let id = enroll(&mut store, "ipad", 1, at(0));
        offered(&mut store, at(1));
        let mut legacy: serde_json::Value =
            serde_json::from_slice(&std::fs::read(store.path()).unwrap()).unwrap();
        legacy["offer"]
            .as_object_mut()
            .unwrap()
            .remove("minted_at_unix");
        std::fs::write(store.path(), serde_json::to_vec(&legacy).unwrap()).unwrap();
        let reopened = open(dir.path());
        assert!(reopened.offer().is_none());
        assert_eq!(reopened.devices()[0].id, id);
        assert_eq!(reopened.keypair().public(), store.keypair().public());
    }

    #[test]
    fn only_the_current_secret_can_wait_until_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open(dir.path());
        let old = offered(&mut store, at(0));
        let current = offered(&mut store, at(1));
        assert_eq!(store.offer_remaining(old.as_bytes(), at(2)), None);
        assert_eq!(
            store.offer_remaining(current.as_bytes(), at(600)),
            Some(Duration::from_secs(1))
        );
        assert_eq!(store.offer_remaining(current.as_bytes(), at(601)), None);
    }

    #[test]
    fn only_resume_of_this_grant_marks_the_device_linked_across_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open(dir.path());
        let first = enroll(&mut store, "phone", 1, at(0));
        assert_eq!(open(dir.path()).devices()[0].has_resumed, Some(false));
        store.note_resume(&first).unwrap();
        assert_eq!(open(dir.path()).devices()[0].has_resumed, Some(true));
        let next = enroll(&mut store, "phone", 1, at(10));
        store.note_resume(&first).unwrap();
        assert_eq!(open(dir.path()).devices()[0].has_resumed, Some(false));
        store.note_resume(&next).unwrap();
        assert_eq!(open(dir.path()).devices()[0].has_resumed, Some(true));
    }

    #[test]
    fn prune_expired_at_the_ttl_boundary() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut store = open(dir.path());
        enroll(&mut store, "early", 1, at(0));
        enroll(&mut store, "late", 2, at(100));

        store.prune_expired(at(3599)).expect("a prune");
        let before = store.devices().len();
        store.prune_expired(at(3600)).expect("a prune");
        let at_boundary: Vec<String> = open(dir.path())
            .devices()
            .iter()
            .map(|d| d.label.clone())
            .collect();

        assert_eq!((before, at_boundary), (2, vec!["late".to_owned()]));
    }

    #[test]
    fn a_corrupt_store_is_refused_naming_the_path() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join(LINK_FILE);
        let cases = [
            "not json".to_owned(),
            r#"{"private_key":"zz","offer":null,"devices":[]}"#.to_owned(),
            format!(
                r#"{{"private_key":"{}","offer":null,"devices":[],"public":"x"}}"#,
                "11".repeat(32)
            ),
        ];
        let refusals: Vec<(bool, bool)> = cases
            .iter()
            .map(|body| {
                std::fs::write(&path, body).expect("the corrupt file");
                let refused = LinkStore::load_or_create_at(dir.path(), TTLS);
                let named = refused
                    .as_ref()
                    .err()
                    .is_some_and(|e| e.to_string().contains(path.to_str().expect("utf-8")));
                let kept = std::fs::read_to_string(&path).expect("still there") == *body;
                (
                    named && matches!(refused, Err(LinkStoreError::Corrupt { .. })),
                    kept,
                )
            })
            .collect();

        assert_eq!(refusals, vec![(true, true); 3]);
    }
}
