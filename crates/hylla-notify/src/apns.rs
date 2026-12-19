//! Apple push (APNs), token-based: an HTTP/2 POST per phone to
//! `/3/device/<token>`, authorised by a provider token — a JWT signed ES256
//! with the team's `.p8` key
//! (<https://developer.apple.com/documentation/usernotifications/sending-notification-requests-to-apns>).
//!
//! The payload is fixed words plus the tap link and nothing else: Apple reads
//! every payload, so a notice's own text never rides one. The link names the
//! question or terminal by id; the phone opens it and fetches the real text
//! over the phone link.
//!
//! The key, its id and the team id come from the environment by the NAMES the
//! declaration holds, at send time. The key is read only to sign; it is never
//! kept, logged or rendered, and neither is its path.

use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use hylla_config::{ApnsSink, ConfigError, EnvThenLoginShell, EnvVarName, resolve_secret_from_env};
use hylla_settings::{ApnsDevice, ApnsEnvironment, SettingsDb};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
use url::Url;

use super::{NotifyError, PhoneFailure, SinkReceipt, Timeouts};

/// Apple's production host: TestFlight and App Store builds' tokens.
const APPLE_PRODUCTION: &str = "https://api.push.apple.com";
/// Apple's development host: development-signed builds' tokens.
const APPLE_SANDBOX: &str = "https://api.sandbox.push.apple.com";

/// The title every Apple push shows.
const TITLE: &str = "Hylla";

/// How long one provider token is reused. Apple refuses a token older than an
/// hour (`ExpiredProviderToken`) and one replaced more often than every 20
/// minutes (`TooManyProviderTokenUpdates`); 40 minutes sits inside both with
/// room on either side.
pub const TOKEN_REFRESH_SECS: u64 = 40 * 60;

/// Every reason Apple gives for refusing a notice
/// (<https://developer.apple.com/documentation/usernotifications/handling-notification-responses-from-apns>).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApnsReason {
    BadCollapseId,
    BadDeviceToken,
    BadExpirationDate,
    BadMessageId,
    BadPriority,
    BadTopic,
    DeviceTokenNotForTopic,
    DuplicateHeaders,
    IdleTimeout,
    InvalidPushType,
    MissingDeviceToken,
    MissingTopic,
    PayloadEmpty,
    TopicDisallowed,
    BadCertificate,
    BadCertificateEnvironment,
    ExpiredProviderToken,
    Forbidden,
    InvalidProviderToken,
    MissingProviderToken,
    UnrelatedKeyIdInToken,
    BadEnvironmentKeyInToken,
    BadPath,
    MethodNotAllowed,
    ExpiredToken,
    Unregistered,
    PayloadTooLarge,
    TooManyProviderTokenUpdates,
    TooManyRequests,
    InternalServerError,
    ServiceUnavailable,
    Shutdown,
    /// A reason this build does not know, as Apple spelled it.
    Other(String),
    /// No reason could be read from the answer.
    Unreadable,
}

/// Every reason with a name, for parsing and display alike.
const NAMED: &[(&str, ApnsReason)] = &[
    ("BadCollapseId", ApnsReason::BadCollapseId),
    ("BadDeviceToken", ApnsReason::BadDeviceToken),
    ("BadExpirationDate", ApnsReason::BadExpirationDate),
    ("BadMessageId", ApnsReason::BadMessageId),
    ("BadPriority", ApnsReason::BadPriority),
    ("BadTopic", ApnsReason::BadTopic),
    ("DeviceTokenNotForTopic", ApnsReason::DeviceTokenNotForTopic),
    ("DuplicateHeaders", ApnsReason::DuplicateHeaders),
    ("IdleTimeout", ApnsReason::IdleTimeout),
    ("InvalidPushType", ApnsReason::InvalidPushType),
    ("MissingDeviceToken", ApnsReason::MissingDeviceToken),
    ("MissingTopic", ApnsReason::MissingTopic),
    ("PayloadEmpty", ApnsReason::PayloadEmpty),
    ("TopicDisallowed", ApnsReason::TopicDisallowed),
    ("BadCertificate", ApnsReason::BadCertificate),
    (
        "BadCertificateEnvironment",
        ApnsReason::BadCertificateEnvironment,
    ),
    ("ExpiredProviderToken", ApnsReason::ExpiredProviderToken),
    ("Forbidden", ApnsReason::Forbidden),
    ("InvalidProviderToken", ApnsReason::InvalidProviderToken),
    ("MissingProviderToken", ApnsReason::MissingProviderToken),
    ("UnrelatedKeyIdInToken", ApnsReason::UnrelatedKeyIdInToken),
    (
        "BadEnvironmentKeyInToken",
        ApnsReason::BadEnvironmentKeyInToken,
    ),
    ("BadPath", ApnsReason::BadPath),
    ("MethodNotAllowed", ApnsReason::MethodNotAllowed),
    ("ExpiredToken", ApnsReason::ExpiredToken),
    ("Unregistered", ApnsReason::Unregistered),
    ("PayloadTooLarge", ApnsReason::PayloadTooLarge),
    (
        "TooManyProviderTokenUpdates",
        ApnsReason::TooManyProviderTokenUpdates,
    ),
    ("TooManyRequests", ApnsReason::TooManyRequests),
    ("InternalServerError", ApnsReason::InternalServerError),
    ("ServiceUnavailable", ApnsReason::ServiceUnavailable),
    ("Shutdown", ApnsReason::Shutdown),
];

/// Longest unknown reason kept as Apple spelled it; past it, or with any
/// byte outside `[A-Za-z0-9]`, the text is not a reason name and is dropped.
const MAX_OTHER_REASON: usize = 64;

impl ApnsReason {
    /// The reason in an APNs error body (`{"reason": "..."}`).
    #[must_use]
    pub fn from_body(body: &[u8]) -> Self {
        #[derive(serde::Deserialize)]
        struct Answer {
            reason: String,
        }
        let Ok(answer) = serde_json::from_slice::<Answer>(body) else {
            return Self::Unreadable;
        };
        Self::parse(&answer.reason)
    }

    /// A reason by Apple's name.
    #[must_use]
    pub fn parse(name: &str) -> Self {
        if let Some((_, reason)) = NAMED.iter().find(|(n, _)| *n == name) {
            return reason.clone();
        }
        if !name.is_empty()
            && name.len() <= MAX_OTHER_REASON
            && name.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            Self::Other(name.to_owned())
        } else {
            Self::Unreadable
        }
    }

    /// Apple's name for the reason.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Other(name) => name,
            Self::Unreadable => "(no reason given)",
            known => NAMED
                .iter()
                .find(|(_, r)| r == known)
                .map_or("(no reason given)", |(n, _)| n),
        }
    }

    /// The token is dead: the app was removed, or the token was never valid
    /// for its host. Sending to it again cannot work.
    #[must_use]
    pub fn token_is_dead(&self) -> bool {
        matches!(
            self,
            Self::BadDeviceToken | Self::Unregistered | Self::ExpiredToken
        )
    }
}

impl std::fmt::Display for ApnsReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where each environment's notices go, and which roots the connection
/// trusts on top of the system's.
pub struct ApnsEndpoints {
    production: Url,
    sandbox: Url,
    roots: Vec<reqwest::Certificate>,
}

impl std::fmt::Debug for ApnsEndpoints {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApnsEndpoints")
            .field("production", &self.production.as_str())
            .field("sandbox", &self.sandbox.as_str())
            .field("roots", &self.roots.len())
            .finish()
    }
}

impl ApnsEndpoints {
    /// Apple's own hosts, trusted through the system's roots.
    ///
    /// # Panics
    /// Never: both hosts are fixed, valid URLs, locked by test.
    #[must_use]
    pub fn apple() -> Self {
        Self {
            production: Url::parse(APPLE_PRODUCTION).expect("a fixed, valid URL"),
            sandbox: Url::parse(APPLE_SANDBOX).expect("a fixed, valid URL"),
            roots: Vec::new(),
        }
    }

    /// Other hosts, trusting only the PEM roots in `roots_pem`: a server that
    /// stands in for Apple's at the network boundary.
    ///
    /// # Errors
    /// [`NotifyError::Client`] when `roots_pem` holds no readable certificate.
    pub fn trusting(production: Url, sandbox: Url, roots_pem: &[u8]) -> Result<Self, NotifyError> {
        let roots = reqwest::Certificate::from_pem_bundle(roots_pem)
            .map_err(|e| NotifyError::Client(e.to_string()))?;
        if roots.is_empty() {
            return Err(NotifyError::Client(
                "no certificate in the trusted roots".to_owned(),
            ));
        }
        Ok(Self {
            production,
            sandbox,
            roots,
        })
    }

    fn base(&self, environment: ApnsEnvironment) -> &Url {
        match environment {
            ApnsEnvironment::Production => &self.production,
            ApnsEnvironment::Sandbox => &self.sandbox,
        }
    }
}

/// What every hidden field shows in a `Debug` form.
const HIDDEN: &str = "<hidden>";

/// Who signs: the team, the key's id, and where the key lies, read from the
/// declared variables. `Debug` hides all three: they reach logs and panic
/// messages, and together they point at the signing key.
#[derive(Clone, PartialEq, Eq)]
struct Credentials {
    team_id: String,
    key_id: String,
    key_path: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("team_id", &HIDDEN)
            .field("key_id", &HIDDEN)
            .field("key_path", &HIDDEN)
            .finish()
    }
}

/// A provider token, and what it was minted for. `Debug` shows only when: the
/// token itself authorises pushes for the whole team until it expires.
#[derive(Clone)]
struct Minted {
    credentials: Credentials,
    issued_at: u64,
    jwt: String,
}

impl std::fmt::Debug for Minted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Minted")
            .field("credentials", &self.credentials)
            .field("issued_at", &self.issued_at)
            .field("jwt", &HIDDEN)
            .finish()
    }
}

/// The one provider token in use, reused until [`TOKEN_REFRESH_SECS`] pass.
#[derive(Default)]
struct TokenCache(Mutex<Option<Minted>>);

impl std::fmt::Debug for TokenCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // try_lock: a Debug call made while this thread holds the lock must
        // not deadlock.
        let held = match self.0.try_lock() {
            Ok(guard) => format!("{:?}", guard.as_ref().map(|minted| minted.issued_at)),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => format!(
                "{:?}",
                poisoned
                    .into_inner()
                    .as_ref()
                    .map(|minted| minted.issued_at)
            ),
            Err(std::sync::TryLockError::WouldBlock) => "<in use>".to_owned(),
        };
        f.debug_struct("TokenCache")
            .field("held_since", &format_args!("{held}"))
            .finish()
    }
}

impl TokenCache {
    /// The token for `credentials` at `now` (Unix seconds): the held one while
    /// it is younger than [`TOKEN_REFRESH_SECS`] and was minted for the same
    /// credentials, else a fresh one from `mint`.
    fn bearer(
        &self,
        credentials: &Credentials,
        now: u64,
        mint: impl FnOnce(u64) -> Result<String, NotifyError>,
    ) -> Result<String, NotifyError> {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(minted) = held.as_ref()
            && minted.credentials == *credentials
            && now.saturating_sub(minted.issued_at) < TOKEN_REFRESH_SECS
        {
            return Ok(minted.jwt.clone());
        }
        let jwt = mint(now)?;
        *held = Some(Minted {
            credentials: credentials.clone(),
            issued_at: now,
            jwt: jwt.clone(),
        });
        Ok(jwt)
    }

    /// Forgets the held token, so the next send mints one. For Apple's
    /// `ExpiredProviderToken`, the one refusal a fresh token cures.
    fn forget(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// Where a sender finds the values of the three variables a sink declares
/// (team id, key id, key path).
///
/// Neither `hylla serve` started by an agent harness nor an app opened from
/// Finder can count on its own environment holding a person's shell exports,
/// so both read them through [`EnvThenLoginShell`]; [`ProcessEnv`] reads this
/// process alone.
pub trait ApnsVars: Send + Sync {
    /// The value of each of `names`, in order. It may block, so the sender
    /// calls it on a blocking thread.
    ///
    /// # Errors
    /// A credential error naming the first variable that has no value; never
    /// a value.
    fn values(&self, names: [&EnvVarName; 3]) -> Result<[String; 3], NotifyError>;
}

/// This process's own environment.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessEnv;

impl ApnsVars for ProcessEnv {
    fn values(
        &self,
        [team, key_id, key_path]: [&EnvVarName; 3],
    ) -> Result<[String; 3], NotifyError> {
        Ok([read(team)?, read(key_id)?, read(key_path)?])
    }
}

/// This process's environment, else a new terminal's.
impl ApnsVars for EnvThenLoginShell {
    fn values(&self, names: [&EnvVarName; 3]) -> Result<[String; 3], NotifyError> {
        EnvThenLoginShell::values(self, names).map_err(|e| match e {
            ConfigError::DeclaredVarAbsent { var, looked_in } => {
                NotifyError::ApnsCredentialAbsent { var, looked_in }
            }
            other => NotifyError::ApnsCredential(other),
        })
    }
}

/// Sends Apple push through one set of endpoints, reusing one provider token.
pub struct ApnsSender {
    endpoints: ApnsEndpoints,
    tokens: TokenCache,
    vars: Arc<dyn ApnsVars>,
}

/// Written out, never derived, so a field added later is shown only once
/// someone decides it is safe to.
impl std::fmt::Debug for ApnsSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApnsSender")
            .field("endpoints", &self.endpoints)
            .field("tokens", &self.tokens)
            .finish_non_exhaustive()
    }
}

/// The process's one sender to Apple's hosts. A server an agent harness starts
/// may lack a variable the person's terminal exports, so a missing one is read
/// from the login shell `SHELL` names, as the desktop app reads it.
static APPLE: LazyLock<Arc<ApnsSender>> =
    LazyLock::new(|| Arc::new(ApnsSender::reading_login_shell(ApnsEndpoints::apple())));

impl ApnsSender {
    /// A sender for `endpoints` holding no token yet, reading the declared
    /// variables from this process's environment.
    #[must_use]
    pub fn new(endpoints: ApnsEndpoints) -> Self {
        Self {
            endpoints,
            tokens: TokenCache::default(),
            vars: Arc::new(ProcessEnv),
        }
    }

    /// A sender for `endpoints` reading the declared variables from this
    /// process's environment, else the login shell `SHELL` names: the lookup
    /// [`Self::apple`] sends with, so a test can prove it at a stand-in host.
    #[must_use]
    pub fn reading_login_shell(endpoints: ApnsEndpoints) -> Self {
        Self::new(endpoints).with_vars(Arc::new(EnvThenLoginShell::login_shell()))
    }

    /// The same sender, reading the declared variables through `vars`.
    #[must_use]
    pub fn with_vars(mut self, vars: Arc<dyn ApnsVars>) -> Self {
        self.vars = vars;
        self
    }

    /// The values of the variables `sink` declares, read on a blocking
    /// thread: a source may start a shell.
    async fn credentials(&self, sink: &ApnsSink) -> Result<Credentials, NotifyError> {
        let vars = Arc::clone(&self.vars);
        let names = [
            sink.team_id_env_var.value.clone(),
            sink.key_id_env_var.value.clone(),
            sink.key_path_env_var.value.clone(),
        ];
        let looked_up = tokio::task::spawn_blocking(move || {
            let [team, key_id, key_path] = &names;
            vars.values([team, key_id, key_path])
        })
        .await;
        let [team_id, key_id, key_path] = match looked_up {
            Ok(values) => values?,
            Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
            Err(_) => {
                return Err(NotifyError::Transport(
                    "the Apple push credential lookup was cancelled".to_owned(),
                ));
            }
        };
        Ok(Credentials {
            team_id,
            key_id,
            key_path,
        })
    }

    /// The process's sender to Apple's hosts, reading the declared variables
    /// from this process, else the login shell. One per process, so every
    /// notice reuses its provider token.
    #[must_use]
    pub fn apple() -> Arc<Self> {
        Arc::clone(&APPLE)
    }

    /// Sends the fixed heading (and tap link) to every phone `devices` holds, each to its
    /// own environment's host. A dead token is forgotten.
    ///
    /// # Errors
    /// [`NotifyError::NoApnsDevice`] with no phone registered; a credential,
    /// key or client failure before any send; [`NotifyError::Phones`] naming
    /// each phone it did not reach.
    pub(crate) async fn send(
        &self,
        sink: &ApnsSink,
        timeouts: Timeouts,
        devices: &SettingsDb,
        heading: crate::NotifyHeading,
        push: &crate::QuestionSummary,
    ) -> Result<SinkReceipt, NotifyError> {
        let phones = devices
            .apns_devices()
            .await
            .map_err(NotifyError::DeviceStore)?;
        if phones.is_empty() {
            return Err(NotifyError::NoApnsDevice);
        }
        let credentials = self.credentials(sink).await?;
        let key_var = sink.key_path_env_var.value.as_str();
        let jwt = self.tokens.bearer(&credentials, unix_now(), |now| {
            provider_token(&credentials, key_var, now)
        })?;
        let headers = request_headers(&jwt)?;
        let payload = payload(heading, push);

        let mut client = timeouts.client().http2_prior_knowledge();
        if !self.endpoints.roots.is_empty() {
            client = client.tls_certs_only(self.endpoints.roots.iter().cloned());
        }
        let client = client
            .build()
            .map_err(|e| NotifyError::Client(e.without_url().to_string()))?;

        let mut failures = Vec::new();
        for phone in &phones {
            if let Err(error) = self
                .send_one(
                    &client,
                    timeouts,
                    &headers,
                    &payload,
                    phone,
                    &sink.topic.value,
                )
                .await
            {
                let token_dropped = self.after_refusal(devices, phone, &error).await;
                failures.push(PhoneFailure {
                    device_id: phone.device_id.clone(),
                    error,
                    token_dropped,
                });
            }
        }
        if failures.is_empty() {
            Ok(SinkReceipt::Apns {
                phones: phones.len(),
            })
        } else {
            Err(NotifyError::Phones {
                total: phones.len(),
                failures,
            })
        }
    }

    /// One push to `phone`, under the topic its own registration names, else
    /// `declared_topic`: a development build and a TestFlight build carry
    /// different bundle ids, and Apple refuses a token sent under another's.
    async fn send_one(
        &self,
        client: &reqwest::Client,
        timeouts: Timeouts,
        headers: &HeaderMap,
        payload: &[u8],
        phone: &ApnsDevice,
        declared_topic: &str,
    ) -> Result<(), NotifyError> {
        let mut headers = headers.clone();
        headers.insert(
            "apns-topic",
            HeaderValue::from_str(phone.topic.as_deref().unwrap_or(declared_topic))
                .map_err(|_| NotifyError::Header { what: "topic" })?,
        );
        let url = self
            .endpoints
            .base(phone.environment)
            .join(&format!("/3/device/{}", phone.token))
            .map_err(|_| NotifyError::Header {
                what: "device token",
            })?;
        let response = client
            .post(url)
            .headers(headers)
            .body(payload.to_vec())
            .send()
            .await
            .map_err(|e| timeouts.sent_error(&e.without_url()))?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let body = response
            .bytes()
            .await
            .map_err(|e| timeouts.sent_error(&e.without_url()))?;
        Err(NotifyError::ApnsRejected {
            status: status.as_u16(),
            reason: ApnsReason::from_body(&body),
        })
    }

    /// Acts on what Apple said: a dead token is forgotten, an expired provider
    /// token is replaced next time. Returns whether the token was forgotten.
    async fn after_refusal(
        &self,
        devices: &SettingsDb,
        phone: &ApnsDevice,
        error: &NotifyError,
    ) -> bool {
        let NotifyError::ApnsRejected { reason, .. } = error else {
            return false;
        };
        if *reason == ApnsReason::ExpiredProviderToken {
            self.tokens.forget();
        }
        if !reason.token_is_dead() {
            return false;
        }
        match devices
            .apns_device_drop_token(&phone.device_id, &phone.token)
            .await
        {
            Ok(dropped) => dropped,
            Err(e) => {
                tracing::warn!(
                    device = %phone.device_id,
                    error = %e,
                    "Apple push: a dead token could not be forgotten"
                );
                false
            }
        }
    }
}

fn read(name: &EnvVarName) -> Result<String, NotifyError> {
    resolve_secret_from_env(name)
        .map(|value| value.trim().to_owned())
        .map_err(NotifyError::ApnsCredential)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Every header but the topic, which is each phone's own.
fn request_headers(jwt: &str) -> Result<HeaderMap, NotifyError> {
    let mut headers = HeaderMap::new();
    let mut bearer =
        HeaderValue::from_str(&format!("bearer {jwt}")).map_err(|_| NotifyError::Header {
            what: "provider token",
        })?;
    bearer.set_sensitive(true);
    headers.insert(AUTHORIZATION, bearer);
    headers.insert("apns-push-type", HeaderValue::from_static("alert"));
    headers.insert("apns-priority", HeaderValue::from_static("10"));
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    Ok(headers)
}

/// `{"aps":{"alert":{"title":"Hylla","body":<body>}},"link":<link>}`, the link
/// left out when there is none. The phone opens `link` exactly as it opens a
/// link iOS hands it (`mobile/src-tauri/src/question_link.rs`).
pub(super) fn payload(heading: crate::NotifyHeading, push: &crate::QuestionSummary) -> Vec<u8> {
    let body = heading.apns_body();
    let link = push.link();
    let mut value = serde_json::json!({ "aps": { "alert": { "title": TITLE, "body": body } } });
    if let Some(link) = link {
        value["link"] = serde_json::Value::from(link.as_str());
    }
    value.to_string().into_bytes()
}

/// A fresh provider token for `credentials`, issued at `now`: the `.p8` key is
/// read, used once, and dropped.
fn provider_token(
    credentials: &Credentials,
    key_var: &str,
    now: u64,
) -> Result<String, NotifyError> {
    let bad_key = |reason| NotifyError::ApnsKey {
        var: key_var.to_owned(),
        reason,
    };
    let pem = std::fs::read_to_string(&credentials.key_path)
        .map_err(|_| bad_key("the file cannot be read"))?;
    let der = pkcs8_from_pem(&pem).ok_or_else(|| bad_key("the file is not a PEM private key"))?;
    let key =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &der, &SystemRandom::new())
            .map_err(|_| bad_key("the key is not a P-256 PKCS#8 key"))?;
    sign_jwt(&key, &credentials.key_id, &credentials.team_id, now)
        .map_err(|()| bad_key("signing failed"))
}

/// `base64url(header).base64url(claims).base64url(signature)`, ES256: the
/// signature is the fixed 64-byte `r || s` RFC 7518, section3.4 asks for.
fn sign_jwt(key: &EcdsaKeyPair, key_id: &str, team_id: &str, iat: u64) -> Result<String, ()> {
    let header = serde_json::json!({ "alg": "ES256", "kid": key_id });
    let claims = serde_json::json!({ "iss": team_id, "iat": iat });
    let signing_input = format!(
        "{}.{}",
        base64url(header.to_string().as_bytes()),
        base64url(claims.to_string().as_bytes())
    );
    let signature = key
        .sign(&SystemRandom::new(), signing_input.as_bytes())
        .map_err(|_| ())?;
    Ok(format!("{signing_input}.{}", base64url(signature.as_ref())))
}

/// The DER inside a `-----BEGIN PRIVATE KEY-----` block, the form Apple's
/// `.p8` download takes.
fn pkcs8_from_pem(pem: &str) -> Option<Vec<u8>> {
    const BEGIN: &str = "-----BEGIN PRIVATE KEY-----";
    const END: &str = "-----END PRIVATE KEY-----";
    let start = pem.find(BEGIN)? + BEGIN.len();
    let end = start + pem[start..].find(END)?;
    base64_decode(&pem[start..end])
}

const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL_SAFE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// RFC 4648, section5 base64url with no padding, as a JWT segment takes it.
fn base64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | (u32::from(b) << (16 - 8 * i)));
        for i in 0..=chunk.len() {
            out.push(char::from(URL_SAFE[((n >> (18 - 6 * i)) & 0x3f) as usize]));
        }
    }
    out
}

/// Base64 in either alphabet, padding and whitespace ignored; `None` for any
/// other byte, or `=` before the end.
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits, mut padded) = (0u32, 0u32, false);
    for b in text.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if b == b'=' {
            padded = true;
            continue;
        }
        if padded {
            return None;
        }
        let value = STANDARD
            .iter()
            .position(|&c| c == b)
            .or_else(|| URL_SAFE.iter().position(|&c| c == b))?;
        acc = (acc << 6) | u32::try_from(value).ok()?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((acc >> bits) & 0xff).ok()?);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests;
