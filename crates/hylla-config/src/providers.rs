//! Provider authority for provider-prefixed algorithm model identifiers.
//!
//! `models.<algo_id>.model = "<provider>/<wire-model>"` selects exactly one
//! `[providers.<provider>]` table. This module resolves that route and the
//! provider's public connection metadata without ever reading an API-key
//! VALUE: `key_env_var` is only a validated environment-variable NAME.
//!
//! [`resolve_secret_from_env`] is the ONE function here that reads a value, and
//! it hands it straight back to the caller — nothing in this module stores one.

use std::fmt;
use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::layers::{ENV_PREFIX, PinnedLeaf};
use crate::models::{ModelEntry, resolve_algo_model};
use crate::{Cascade, ConfigError, Provenance, Resolved};

/// Canonical provider key used below `providers.<provider>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProviderRef(String);

impl ProviderRef {
    /// Validates a provider keypath segment.
    ///
    /// # Errors
    /// Returns [`ConfigError::InvalidProviderId`] when `raw` would not survive
    /// the config/env key projection as one canonical segment.
    pub fn parse(raw: impl Into<String>) -> Result<Self, ConfigError> {
        let raw = raw.into();
        let reason = if raw.is_empty() {
            Some("empty")
        } else if raw.contains("__") {
            Some("contains reserved `__` env nesting delimiter")
        } else if raw.ends_with('_') {
            Some("trailing `_` would abut the env field delimiter")
        } else if !raw
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            Some("contains characters outside lowercase [a-z0-9_]")
        } else {
            None
        };
        if let Some(reason) = reason {
            return Err(ConfigError::InvalidProviderId { reason });
        }
        Ok(Self(raw))
    }

    /// The canonical provider key.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Provider-native model identifier sent on the wire.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WireModel(String);

impl WireModel {
    /// The validated wire model string, excluding the provider prefix.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Typed authentication mode for one provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderAuthMode {
    /// Send no credential.
    None,
    /// Resolve the configured environment-variable name at the later adapter
    /// boundary and send its value as an API key.
    ApiKey,
}

/// The variables Hylla itself sets for a process it spawns, each with why a
/// declaration may never name it. Matched by exact name: a person's own
/// variable is never refused for sharing the `HYLLA_` prefix.
pub const RESERVED_ENV_NAMES: &[(&str, &str)] = &[(
    crate::data_dir::DATA_DIR_VAR,
    "a run binds it to the state root every server it starts must open, \
     so no declaration may choose that store",
)];

/// Which single rule refused a declared NAME.
///
/// A CLOSED set. A free-form reason string would be a channel a later careless
/// edit could interpolate the rejected NAME into, and that NAME may be a pasted
/// credential — so the only data a variant carries is an entry of
/// [`RESERVED_ENV_NAMES`], a constant that cannot be a paste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvVarNameRefusal {
    /// Is one of [`RESERVED_ENV_NAMES`], the listed name itself.
    ReservedName(&'static str),
    /// Past [`EnvVarName::MAX_LEN`].
    TooLong,
    /// Outside `[A-Z_][A-Z0-9_]*`.
    CharacterClass,
    /// Holds an underscore-free run past [`EnvVarName::MAX_SEGMENT_LEN`].
    SegmentTooLong,
}

impl fmt::Display for EnvVarNameRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReservedName(name) => {
                let why = RESERVED_ENV_NAMES
                    .iter()
                    .find(|(n, _)| n == name)
                    .map_or("", |(_, why)| why);
                write!(f, "is `{name}`, which Hylla sets itself: {why}")
            }
            // Ceiling read FROM the constant: a literal would go stale the day
            // MAX_LEN moves, quoting a bound that no longer applies.
            Self::TooLong => write!(
                f,
                "is longer than the maximum of {} bytes",
                EnvVarName::MAX_LEN
            ),
            Self::CharacterClass => f.write_str("is not of the form [A-Z_][A-Z0-9_]*"),
            Self::SegmentTooLong => write!(
                f,
                "has an underscore-free run over {} bytes; declare `_`-separated words",
                EnvVarName::MAX_SEGMENT_LEN
            ),
        }
    }
}

/// Why a `request_extra` or `response_format` declaration looks like it carries
/// a credential.
///
/// It holds no value from the declaration. A field NAME is kept only after it
/// matched the closed list of credential field names, so it is a word from
/// that list, not a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestExtraCredential {
    /// An object key names a credential, as the operator spelled it.
    FieldName(String),
    /// A string value starts with `Bearer ` in any case, after leading space.
    BearerValue,
    /// A string value starts with `sk-` in any case, after leading space.
    SkValue,
}

impl fmt::Display for RequestExtraCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FieldName(name) => write!(f, "has a field `{name}`, which names a credential"),
            Self::BearerValue => f.write_str("has a string value that starts with `Bearer `"),
            Self::SkValue => f.write_str("has a string value that starts with `sk-`"),
        }
    }
}

/// Object keys that name a credential. A `request_extra` may carry none; a
/// `response_format` may carry none with a string value. Compared after
/// lowercasing and removing `-`, `_`, `.` and whitespace, as a whole name, so
/// `max_tokens` stays allowed.
const CREDENTIAL_FIELD_NAMES: &[&str] = &[
    "apikey",
    "key",
    "authorization",
    "auth",
    "token",
    "accesstoken",
    "secret",
    "clientsecret",
    "password",
    "bearer",
    "credential",
    "credentials",
    "xapikey",
    // Common provider and OAuth spellings of the same thing.
    "authtoken",
    "apitoken",
    "bearertoken",
    "refreshtoken",
    "idtoken",
    "sessiontoken",
    "xauthtoken",
    "accesskey",
    "secretkey",
    "secretaccesskey",
    "privatekey",
    "apisecret",
    "openaiapikey",
    "xgoogapikey",
    "ocpapimsubscriptionkey",
];

/// Whether an object key names a credential in [`CREDENTIAL_FIELD_NAMES`].
fn is_credential_field_name(name: &str) -> bool {
    let normal: String = name
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | '.') && !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    CREDENTIAL_FIELD_NAMES.contains(&normal.as_str())
}

/// One JSON value as written, keeping EVERY key of an object.
///
/// A parse into `serde_json::Value` keeps only the last of a repeated key. That
/// would hide an earlier credential from the screen while the stored text still
/// holds it.
enum ExtraNode {
    Object(Vec<(String, ExtraNode)>),
    Array(Vec<ExtraNode>),
    Text(String),
    Other,
}

impl<'de> Deserialize<'de> for ExtraNode {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ExtraNodeVisitor)
    }
}

struct ExtraNodeVisitor;

impl<'de> serde::de::Visitor<'de> for ExtraNodeVisitor {
    type Value = ExtraNode;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<ExtraNode, E> {
        Ok(ExtraNode::Other)
    }

    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<ExtraNode, E> {
        Ok(ExtraNode::Other)
    }

    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<ExtraNode, E> {
        Ok(ExtraNode::Other)
    }

    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<ExtraNode, E> {
        Ok(ExtraNode::Other)
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<ExtraNode, E> {
        Ok(ExtraNode::Other)
    }

    fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<ExtraNode, E> {
        Ok(ExtraNode::Text(text.to_owned()))
    }

    fn visit_string<E: serde::de::Error>(self, text: String) -> Result<ExtraNode, E> {
        Ok(ExtraNode::Text(text))
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<ExtraNode, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(ExtraNode::Array(items))
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<ExtraNode, A::Error> {
        let mut entries = Vec::new();
        while let Some(entry) = map.next_entry::<String, ExtraNode>()? {
            entries.push(entry);
        }
        Ok(ExtraNode::Object(entries))
    }
}

/// How many times the screen opens JSON held inside a JSON string. It bounds
/// the work on hostile text; one level is the plain mistake.
const MAX_EMBEDDED_JSON_DEPTH: u8 = 4;

/// Canonical environment-variable NAME, never its value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EnvVarName(String);

impl EnvVarName {
    /// Byte ceiling on a declared NAME.
    ///
    /// Length is the only signal separating the two populations a name field
    /// receives. Real variable names are terse and stay well under 40 bytes
    /// even when vendor-prefixed; opaque credentials are long. Doubling the
    /// realistic name ceiling keeps unusual-but-genuine declarations valid
    /// while refusing a pasted key that happens to be name-shaped.
    pub const MAX_LEN: usize = 64;

    /// Byte ceiling on ONE underscore-separated run of a declared NAME.
    ///
    /// [`Self::MAX_LEN`] cannot see a credential shorter than itself, and a
    /// name-shaped paste is exactly that. A NAME is words an operator types
    /// and retypes, so it breaks at `_`; a pasted key is one undifferentiated
    /// run. Every name this tree declares peaks at 13 bytes per run, so the
    /// bound sits above the widest real word while an opaque token of
    /// credential length cannot reach it.
    pub const MAX_SEGMENT_LEN: usize = 16;

    /// Validates a NAME declared outside the config cascade (settings.db
    /// harness profiles), so spawn-time injection reaches
    /// [`resolve_secret_from_env`] without minting a second env reader.
    ///
    /// The rejected `name` is NEVER rendered: an operator may have pasted the
    /// secret VALUE where its NAME belongs. `declared_by` labels WHERE that
    /// declaration lives and is admitted into the refusal only through
    /// [`Self::declaration_label`], which holds it to the canonical key domain.
    ///
    /// RESIDUAL, and it does not close: no rule separates every credential
    /// from every name. A token inside the argument's domain — uppercase
    /// `[A-Z0-9_]` for `name`, lowercase `[a-z0-9_]` for `declared_by` — still
    /// passes while its runs stay under [`Self::MAX_SEGMENT_LEN`], so a short
    /// paste is indistinguishable from a name. The bar is the obvious paste.
    ///
    /// # Errors
    /// [`ConfigError::InvalidProviderKeyEnvVar`] carrying the one
    /// [`EnvVarNameRefusal`] that fired, so an operator learns WHICH rule they
    /// broke rather than the full list of rules.
    pub fn parse(declared_by: &str, name: String) -> Result<Self, ConfigError> {
        let mut bytes = name.bytes();
        let valid_start = bytes
            .next()
            .is_some_and(|b| b.is_ascii_uppercase() || b == b'_');
        let refusal =
            if let Some((reserved, _)) = RESERVED_ENV_NAMES.iter().find(|(n, _)| *n == name) {
                Some(EnvVarNameRefusal::ReservedName(reserved))
            } else if name.len() > Self::MAX_LEN {
                Some(EnvVarNameRefusal::TooLong)
            } else if !valid_start
                || !bytes.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            {
                Some(EnvVarNameRefusal::CharacterClass)
            } else if name
                .split('_')
                .any(|segment| segment.len() > Self::MAX_SEGMENT_LEN)
            {
                Some(EnvVarNameRefusal::SegmentTooLong)
            } else {
                None
            };
        if let Some(reason) = refusal {
            return Err(ConfigError::InvalidProviderKeyEnvVar {
                provider: Self::declaration_label(declared_by),
                reason,
            });
        }
        Ok(Self(name))
    }

    /// Renderable stand-in for a caller-supplied declaration-site label.
    ///
    /// The label is a second door onto the hazard the rejected NAME is held
    /// back from: a caller passing the pasted credential to BOTH arguments
    /// would otherwise print it. A declaration site IS a canonical config key,
    /// so [`ProviderRef::parse`] decides the domain — one definition rather
    /// than a second shape rule, and an opaque credential's mixed case and free
    /// punctuation fall outside it. Anything outside is replaced WHOLESALE:
    /// trimming would leak a prefix of whatever was passed.
    fn declaration_label(declared_by: &str) -> String {
        let is_declaration_key =
            declared_by.len() <= Self::MAX_LEN && ProviderRef::parse(declared_by).is_ok();
        if is_declaration_key {
            declared_by.to_owned()
        } else {
            "<undisclosed>".to_owned()
        }
    }

    /// The validated variable name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Validated public OpenAI-compatible HTTP(S) endpoint.
///
/// The private field prevents callers from constructing a provider endpoint
/// that bypasses this module's host/userinfo/query/fragment validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderBaseUrl(Url);

impl ProviderBaseUrl {
    /// Canonical serialized endpoint for string-taking adapter constructors.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Parsed endpoint for URL-aware adapter constructors.
    #[must_use]
    pub fn as_url(&self) -> &Url {
        &self.0
    }
}

/// Parsed provider/model route plus provenance of the model setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderModelRoute {
    /// Provider table selected by the prefix.
    pub provider: ProviderRef,
    /// Provider-native identifier sent on the wire.
    pub wire_model: WireModel,
    /// Layer that supplied `models.<algo_id>.model`.
    pub provenance: Provenance,
}

/// Resolved public provider configuration.
///
/// This type cannot contain a secret value: `key_env_var` holds only a
/// validated NAME. Resolving it is a separate, caller-driven step
/// ([`resolve_secret_from_env`]) whose result is NEVER stored back here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderConfig {
    /// Canonical provider key.
    pub provider: ProviderRef,
    /// OpenAI-compatible HTTP(S) endpoint.
    pub base_url: Resolved<ProviderBaseUrl>,
    /// Typed authentication mode.
    pub auth_mode: Resolved<ProviderAuthMode>,
    /// API-key environment-variable NAME for [`ProviderAuthMode::ApiKey`].
    pub key_env_var: Option<Resolved<EnvVarName>>,
    /// DECLARED whole-request timeout, milliseconds.
    ///
    /// REQUIRED, never optional: every outbound client has a bound, and
    /// Hylla never chooses its VALUE. [`NonZeroU64`] makes `0`
    /// — the "no timeout" encoding — unrepresentable instead of a silent
    /// unbounded request.
    pub timeout_ms: Resolved<NonZeroU64>,
    /// DECLARED connection-establishment timeout, milliseconds.
    ///
    /// Same required-declaration contract as [`Self::timeout_ms`]; separate
    /// because a connect stall needs a tighter bound than a slow generation.
    pub connect_timeout_ms: Resolved<NonZeroU64>,
    /// DECLARED structured-output constraint, carried as the operator's own
    /// JSON text and never interpreted here.
    ///
    /// Hylla chooses no schema, so absence means the request carries none and a
    /// prompt's prose JSON pin is all that constrains the answer. The wire
    /// adapter parses this once when it builds its client, so an unparseable
    /// declaration is refused before any request leaves.
    pub response_format: Option<Resolved<String>>,
    /// DECLARED extra request-body fields, carried as the operator's own JSON
    /// object text and merged into every chat request unchanged.
    ///
    /// Carries what one provider needs and Hylla must not know, such as
    /// OpenRouter's `provider` routing object and `reasoning` budget. Absent
    /// means the body carries nothing extra.
    ///
    /// Hylla stores no key, so [`screen_request_extra`] refuses a credential
    /// here. No screen finds every key in free JSON; it refuses the plain
    /// mistakes.
    pub request_extra: Option<Resolved<String>>,
}

/// Complete algorithm-model setting plus its parsed route and provider metadata.
///
/// The full [`ModelEntry`] is retained so downstream consumers cannot
/// accidentally drop caps, dimensions, tokenizer, fallback, margin, or effort
/// while mapping the provider-native wire model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProviderModel {
    /// Full provenance-bearing `models.<algo_id>` entry.
    pub model: ModelEntry,
    /// Parsed provider prefix and provider-native wire model.
    pub route: ProviderModelRoute,
    /// Resolved public connection/auth metadata for [`Self::route`].
    pub provider: ProviderConfig,
}

/// One `[providers.<provider>]` table as a settings surface WRITES it.
///
/// The write-side twin of [`ProviderConfig`], which is the read side. Every
/// field is the raw declared text so an out-of-domain value survives to
/// [`Self::validate`] and is REFUSED there by name, rather than being coerced
/// on the way in.
///
/// SECRETS: [`Self::key_env_var`] is a variable NAME and nothing else. It is
/// screened by [`EnvVarName::parse`] before serialization, so a pasted
/// credential never reaches disk, and the refusal carries the declaration site
/// only — never the rejected text. There is deliberately no field a VALUE could
/// live in: the value is read from the environment at spawn time
/// ([`resolve_secret_from_env`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderSetting {
    /// OpenAI-compatible HTTP(S) endpoint (required).
    pub base_url: String,
    /// `none` or `api_key` (required); anything else is a loud
    /// [`ConfigError::UnsupportedProviderAuthMode`].
    pub auth_mode: String,
    /// Environment-variable NAME holding the key, for `api_key` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_env_var: Option<String>,
    /// Whole-request bound, milliseconds; `i64` so `<= 0` is a loud keyed
    /// [`ConfigError::InvalidCap`] rather than a silently unbounded request.
    pub timeout_ms: i64,
    /// Connection-establishment bound, milliseconds; same keyed refusal.
    pub connect_timeout_ms: i64,
    /// DECLARED structured-output constraint as the operator's own JSON text,
    /// carried verbatim. Absent = the request sends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<String>,
    /// DECLARED extra request-body fields as the operator's own JSON object
    /// text, carried verbatim. Absent = nothing extra is sent.
    ///
    /// Hylla stores no key, so [`Self::validate`] refuses a field that names a
    /// credential, or a `Bearer ` or `sk-` value, at any depth. No screen finds
    /// every key in free JSON; it refuses the plain mistakes. A free map, such
    /// as a `metadata` object, cannot use a listed name such as `key` either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_extra: Option<String>,
}

/// Every [`ProviderSetting`] field, so a per-field verb can refuse a name the
/// row cannot hold.
pub const PROVIDER_SETTING_FIELDS: [&str; 7] = [
    "base_url",
    "auth_mode",
    "key_env_var",
    "timeout_ms",
    "connect_timeout_ms",
    "response_format",
    "request_extra",
];

impl ProviderSetting {
    /// Fail-loud validation REUSING the read-side domain rules.
    ///
    /// Every check is the predicate [`resolve_provider`] applies after a cascade
    /// resolve — [`ProviderRef::parse`] for the keypath segment,
    /// [`parse_base_url`] for the endpoint, the closed `none|api_key` token set,
    /// the key-name presence rules keyed on that token, [`EnvVarName::parse`]
    /// for the NAME itself, and a positive bound on each timeout. So a setting
    /// this accepts resolves through project→cascade→[`resolve_provider`]
    /// without a mis-classed error.
    ///
    /// # Errors
    /// The FIRST offending field as its typed [`ConfigError`], naming the
    /// provider and never the rejected key-name text.
    pub fn validate(&self, provider_id: &str) -> Result<(), ConfigError> {
        let provider = ProviderRef::parse(provider_id)?;
        parse_base_url(&provider, &self.base_url)?;
        let auth_mode = match self.auth_mode.as_str() {
            "none" => ProviderAuthMode::None,
            "api_key" => ProviderAuthMode::ApiKey,
            _ => {
                return Err(ConfigError::UnsupportedProviderAuthMode {
                    provider: provider.as_str().to_owned(),
                });
            }
        };
        match (auth_mode, &self.key_env_var) {
            (ProviderAuthMode::None, Some(_)) => {
                return Err(ConfigError::ProviderKeyEnvForbidden {
                    provider: provider.as_str().to_owned(),
                });
            }
            (ProviderAuthMode::ApiKey, None) => {
                return Err(ConfigError::ProviderKeyEnvRequired {
                    provider: provider.as_str().to_owned(),
                });
            }
            (ProviderAuthMode::ApiKey, Some(name)) => {
                EnvVarName::parse(provider.as_str(), name.clone())?;
            }
            (ProviderAuthMode::None, None) => {}
        }
        for (field, value) in [
            ("timeout_ms", self.timeout_ms),
            ("connect_timeout_ms", self.connect_timeout_ms),
        ] {
            if value <= 0 {
                return Err(ConfigError::InvalidCap {
                    key: format!("providers.{}.{field}", provider.as_str()),
                    value,
                });
            }
        }
        // The wire adapter re-checks the shape when it builds its client and is
        // the enforcing boundary for it; this check exists so a settings surface
        // refuses at the moment the operator types it, rather than at the first
        // model call hours later. The credential screens are enforced here.
        if let Some(declared) = &self.response_format {
            json_object_shape(declared).map_err(|reason| ConfigError::InvalidResponseFormat {
                provider: provider.as_str().to_owned(),
                reason,
            })?;
            screen_response_format(&provider, declared)?;
        }
        if let Some(declared) = &self.request_extra {
            json_object_shape(declared).map_err(|reason| ConfigError::InvalidRequestExtra {
                provider: provider.as_str().to_owned(),
                reason,
            })?;
            screen_request_extra(&provider, declared)?;
        }
        Ok(())
    }

    /// Project into TYPED env-layer `(name, leaf)` pairs for
    /// [`crate::Layer::from_settings_rows`].
    ///
    /// Emits EXACTLY the leaves [`resolve_provider`] reads, in the
    /// `HYLLA_PROVIDERS__<PROVIDER>__<FIELD>` form. An absent `key_env_var`
    /// emits NOTHING, because `auth_mode = "none"` must resolve to a genuine
    /// absence — an emitted empty leaf would trip
    /// [`ConfigError::ProviderKeyEnvForbidden`] on a setting `validate`
    /// accepted.
    ///
    /// The string leaves are pinned [`PinnedLeaf::Str`] so a scalar-lookalike
    /// endpoint survives type inference; the two bounds are
    /// [`PinnedLeaf::Inferred`] so they re-infer to integers the read side
    /// resolves as [`NonZeroU64`].
    ///
    /// # Errors
    /// [`ConfigError::InvalidProviderId`] when `provider_id` is not a canonical
    /// segment — `__` or an uppercase byte would split to a DIFFERENT keypath
    /// than the one [`resolve_provider`] reads, silently misrouting the table.
    pub fn to_layer_pairs(
        &self,
        provider_id: &str,
    ) -> Result<Vec<(String, PinnedLeaf)>, ConfigError> {
        let provider = ProviderRef::parse(provider_id)?;
        let key = |field: &str| {
            format!(
                "{ENV_PREFIX}PROVIDERS__{}__{field}",
                provider.as_str().to_ascii_uppercase()
            )
        };
        let mut pairs = vec![
            (key("BASE_URL"), PinnedLeaf::Str(self.base_url.clone())),
            (key("AUTH_MODE"), PinnedLeaf::Str(self.auth_mode.clone())),
            (
                key("TIMEOUT_MS"),
                PinnedLeaf::Inferred(self.timeout_ms.to_string()),
            ),
            (
                key("CONNECT_TIMEOUT_MS"),
                PinnedLeaf::Inferred(self.connect_timeout_ms.to_string()),
            ),
        ];
        if let Some(name) = &self.key_env_var {
            pairs.push((key("KEY_ENV_VAR"), PinnedLeaf::Str(name.clone())));
        }
        if let Some(declared) = &self.response_format {
            // Pinned `Str`: the declaration is JSON TEXT, and inference would
            // read `{"type":"json_object"}` as a structure to re-serialize.
            pairs.push((key("RESPONSE_FORMAT"), PinnedLeaf::Str(declared.clone())));
        }
        if let Some(declared) = &self.request_extra {
            pairs.push((key("REQUEST_EXTRA"), PinnedLeaf::Str(declared.clone())));
        }
        Ok(pairs)
    }
}

/// Shape-only check shared by every JSON-object declaration on a provider row.
/// The reason is the parser's own or a fixed phrase, never the declared text.
fn json_object_shape(declared: &str) -> Result<(), String> {
    let parsed: serde_json::Value = serde_json::from_str(declared).map_err(|e| e.to_string())?;
    if parsed.is_object() {
        Ok(())
    } else {
        Err("must be a JSON object".to_owned())
    }
}

/// Refuses a `request_extra` that carries a credential, at any depth.
///
/// Hylla stores no key. This refuses an object key that names a credential
/// (compared after lowercasing and removing `-`, `_`, `.` and whitespace, as a
/// whole name) and a string value that starts with `Bearer ` or `sk-` in any
/// case, after leading space. It reads every copy of a repeated key, and JSON
/// held inside a string up to four levels deep. No screen
/// finds every key in free JSON; this one refuses the plain mistakes.
///
/// Text that is not JSON passes here: the settings surface refuses its shape
/// first, and the wire adapter refuses it before any request.
///
/// # Errors
/// [`ConfigError::CredentialInRequestExtra`], naming the provider and never a
/// value.
pub fn screen_request_extra(provider: &ProviderRef, declared: &str) -> Result<(), ConfigError> {
    credential_in(declared, ListedNames::Any).map_or(Ok(()), |reason| {
        Err(ConfigError::CredentialInRequestExtra {
            provider: provider.as_str().to_owned(),
            reason,
        })
    })
}

/// Refuses a `response_format` that carries a credential: it is sent to the
/// provider in the same request body as `request_extra`.
///
/// The value rule is [`screen_request_extra`]'s. The name rule is narrower: a
/// name that names a credential is refused only when its value is a string,
/// because the field holds the operator's JSON schema and a schema names its
/// own properties.
///
/// # Errors
/// [`ConfigError::CredentialInResponseFormat`], naming the provider and never a
/// value.
fn screen_response_format(provider: &ProviderRef, declared: &str) -> Result<(), ConfigError> {
    credential_in(declared, ListedNames::HoldingText).map_or(Ok(()), |reason| {
        Err(ConfigError::CredentialInResponseFormat {
            provider: provider.as_str().to_owned(),
            reason,
        })
    })
}

/// Which object keys with a name in [`CREDENTIAL_FIELD_NAMES`] a declaration
/// may not carry.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ListedNames {
    /// Every one, whatever its value: `request_extra`.
    Any,
    /// Only one whose value is a string: `response_format`, where a schema
    /// names its own properties and a property's value is an object.
    HoldingText,
}

/// The first credential a JSON declaration carries, at any depth. Text that is
/// not JSON carries none here.
fn credential_in(declared: &str, names: ListedNames) -> Option<RequestExtraCredential> {
    let parsed = serde_json::from_str::<ExtraNode>(declared).ok()?;
    // A stack, not recursion, so a deep declaration cannot exhaust the stack.
    // Each entry carries how many string-held JSON levels it sits under.
    let mut pending = vec![(parsed, 0_u8)];
    while let Some((node, embedded)) = pending.pop() {
        match node {
            ExtraNode::Object(entries) => {
                for (name, inner) in entries {
                    let refused = match names {
                        ListedNames::Any => true,
                        ListedNames::HoldingText => matches!(inner, ExtraNode::Text(_)),
                    };
                    if refused && is_credential_field_name(&name) {
                        return Some(RequestExtraCredential::FieldName(name));
                    }
                    pending.push((inner, embedded));
                }
            }
            ExtraNode::Array(items) => {
                pending.extend(items.into_iter().map(|item| (item, embedded)));
            }
            ExtraNode::Text(text) => {
                let head = text.trim_start();
                let starts = |prefix: &str| {
                    head.get(..prefix.len())
                        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
                };
                if starts("bearer ") {
                    return Some(RequestExtraCredential::BearerValue);
                }
                if starts("sk-") {
                    return Some(RequestExtraCredential::SkValue);
                }
                if embedded < MAX_EMBEDDED_JSON_DEPTH
                    && (head.starts_with('{') || head.starts_with('['))
                    && let Ok(inner) = serde_json::from_str::<ExtraNode>(head)
                {
                    pending.push((inner, embedded + 1));
                }
            }
            ExtraNode::Other => {}
        }
    }
    None
}

/// Splits a resolved `<provider>/<wire-model>` identifier, fail-loud.
///
/// The first slash separates the canonical provider key. Remaining slashes
/// are allowed inside provider-native model namespaces, but empty, `.`/`..`,
/// whitespace/control, and backslash segments are rejected.
pub fn split_provider_model(model: Resolved<String>) -> Result<ProviderModelRoute, ConfigError> {
    let rendered = model.value;
    let Some((provider, wire_model)) = rendered.split_once('/') else {
        return Err(ConfigError::InvalidProviderModel {
            reason: "missing `<provider>/` prefix",
        });
    };
    let provider = ProviderRef::parse(provider.to_owned())?;
    validate_wire_model(wire_model)?;
    Ok(ProviderModelRoute {
        provider,
        wire_model: WireModel(wire_model.to_owned()),
        provenance: model.provenance,
    })
}

/// Resolves one `[providers.<provider>]` table without reading secret values.
pub fn resolve_provider(
    cascade: &Cascade,
    provider: &ProviderRef,
) -> Result<ProviderConfig, ConfigError> {
    let root = format!("providers.{}", provider.as_str());
    let base_url_raw: Resolved<String> = cascade.resolve(&format!("{root}.base_url"))?;
    let base_url = Resolved {
        value: parse_base_url(provider, &base_url_raw.value)?,
        provenance: base_url_raw.provenance,
    };

    let auth_raw: Resolved<String> = cascade.resolve(&format!("{root}.auth_mode"))?;
    let auth_mode = match auth_raw.value.as_str() {
        "none" => ProviderAuthMode::None,
        "api_key" => ProviderAuthMode::ApiKey,
        _ => {
            return Err(ConfigError::UnsupportedProviderAuthMode {
                provider: provider.as_str().to_owned(),
            });
        }
    };
    let key_raw: Option<Resolved<String>> =
        cascade.resolve_optional(&format!("{root}.key_env_var"))?;
    let key_env_var = match (auth_mode, key_raw) {
        (ProviderAuthMode::None, Some(_)) => {
            return Err(ConfigError::ProviderKeyEnvForbidden {
                provider: provider.as_str().to_owned(),
            });
        }
        (ProviderAuthMode::None, None) => None,
        (ProviderAuthMode::ApiKey, None) => {
            return Err(ConfigError::ProviderKeyEnvRequired {
                provider: provider.as_str().to_owned(),
            });
        }
        (ProviderAuthMode::ApiKey, Some(raw)) => {
            let value = EnvVarName::parse(provider.as_str(), raw.value)?;
            Some(Resolved {
                value,
                provenance: raw.provenance,
            })
        }
    };

    // `resolve`, NEVER `resolve_optional`: absence must stay a loud
    // `MissingKey` that already NAMES the exact key the operator must declare
    // (`cascade.rs`), because any fallback here would be Hylla picking a
    // timeout value for the user.
    let timeout_ms: Resolved<NonZeroU64> = cascade.resolve(&format!("{root}.timeout_ms"))?;
    let connect_timeout_ms: Resolved<NonZeroU64> =
        cascade.resolve(&format!("{root}.connect_timeout_ms"))?;

    // A config file or env layer gets the same refusals as the settings surface.
    // `response_format` is resolved and screened before `request_extra`, so a bad
    // declaration of each is reported in field order.
    let response_format: Option<Resolved<String>> =
        cascade.resolve_optional(&format!("{root}.response_format"))?;
    if let Some(declared) = &response_format {
        screen_response_format(provider, &declared.value)?;
    }
    let request_extra: Option<Resolved<String>> =
        cascade.resolve_optional(&format!("{root}.request_extra"))?;
    if let Some(declared) = &request_extra {
        screen_request_extra(provider, &declared.value)?;
    }

    Ok(ProviderConfig {
        provider: provider.clone(),
        base_url,
        auth_mode: Resolved {
            value: auth_mode,
            provenance: auth_raw.provenance,
        },
        key_env_var,
        timeout_ms,
        connect_timeout_ms,
        response_format,
        request_extra,
    })
}

/// The algo key content embeddings resolve under. One definition, because every
/// surface that embeds and every run that starts a server embedding for it must
/// read the same declaration.
pub const EMBED_CONTENT_ALGO: &str = "embed_content";

/// Resolves one full algorithm model, its typed route, and selected provider.
///
/// The algorithm table is resolved exactly once from `cascade`; route parsing
/// clones only its provenance-bearing model identifier, and provider metadata
/// is resolved from the same cascade without reading any secret value.
pub fn resolve_provider_model(
    cascade: &Cascade,
    algo_id: &str,
) -> Result<ResolvedProviderModel, ConfigError> {
    let model = resolve_algo_model(cascade, algo_id)?;
    let route = split_provider_model(model.model.clone())?;
    let provider = resolve_provider(cascade, &route.provider)?;
    Ok(ResolvedProviderModel {
        model,
        route,
        provider,
    })
}

/// Resolves a DECLARED secret variable NAME to its value, at call time.
///
/// WHY HERE: `hylla-config` is the SOLE reader of the process environment
/// (enforced by `cargo xtask env-guard`, which allowlists nothing).
/// Adapter boundaries that need an API key call THIS instead of `std::env::var`.
///
/// WHY SAFE: the value is RETURNED, never retained. It is not a field of
/// [`ProviderConfig`] or any other serializable type, never reaches a log, and
/// never reaches an error — [`ConfigError::SecretEnvVarUnset`] carries the NAME
/// only. Do NOT "tidy" this result onto a config struct: that is precisely the
/// plaintext-persistence defect this split exists to prevent.
///
/// # Errors
/// [`ConfigError::SecretEnvVarUnset`] when unset, non-unicode, or whitespace-only.
pub fn resolve_secret_from_env(var: &EnvVarName) -> Result<String, ConfigError> {
    // `VarError` is DELIBERATELY dropped (`.ok()`): unset and not-unicode
    // collapse to the same operator action, and keeping the source would let a
    // future `{err:?}` render a partially-decoded secret.
    std::env::var(var.as_str())
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| ConfigError::SecretEnvVarUnset {
            var: var.as_str().to_owned(),
        })
}

fn validate_wire_model(wire_model: &str) -> Result<(), ConfigError> {
    let invalid = wire_model.is_empty()
        || wire_model.trim() != wire_model
        || wire_model.contains('\\')
        || wire_model.chars().any(char::is_whitespace)
        || wire_model.chars().any(char::is_control)
        || wire_model
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..");
    if invalid {
        return Err(ConfigError::InvalidProviderModel {
            reason: "wire model must be non-empty slash-separated segments without whitespace, controls, backslashes, `.` or `..`",
        });
    }
    Ok(())
}

pub(crate) fn parse_base_url(
    provider: &ProviderRef,
    value: &str,
) -> Result<ProviderBaseUrl, ConfigError> {
    let authority = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
        .and_then(|rest| rest.split(['/', '?', '#']).next());
    let parsed = Url::parse(value).ok();
    let invalid = value.trim() != value
        || value.chars().any(char::is_whitespace)
        || value.chars().any(char::is_control)
        || authority.is_none_or(|authority| authority.is_empty() || authority.contains('@'))
        || parsed.as_ref().is_none_or(|url| {
            !matches!(url.scheme(), "http" | "https")
                || url.host().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
        });
    if invalid {
        return Err(ConfigError::InvalidProviderBaseUrl {
            provider: provider.as_str().to_owned(),
            reason: "expected an absolute http(s) base URL with a non-empty authority and no query, fragment, userinfo, whitespace, or control characters",
        });
    }
    match parsed {
        Some(url) => Ok(ProviderBaseUrl(url)),
        None => Err(ConfigError::InvalidProviderBaseUrl {
            provider: provider.as_str().to_owned(),
            reason: "expected an absolute http(s) base URL with a non-empty authority and no query, fragment, userinfo, whitespace, or control characters",
        }),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::Layer;

    fn cascade(toml: &str) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(toml).expect("valid provider fixture"));
        cascade
    }

    #[test]
    fn the_field_list_is_exactly_what_the_row_serializes() {
        let full = ProviderSetting {
            base_url: String::new(),
            auth_mode: String::new(),
            key_env_var: Some(String::new()),
            timeout_ms: 1,
            connect_timeout_ms: 1,
            response_format: Some(String::new()),
            request_extra: Some(String::new()),
        };
        let serde_json::Value::Object(row) = serde_json::to_value(full).expect("serialize") else {
            panic!("a provider row is an object");
        };
        let mut got: Vec<&str> = row.keys().map(String::as_str).collect();
        let mut want = PROVIDER_SETTING_FIELDS.to_vec();
        got.sort_unstable();
        want.sort_unstable();
        assert_eq!(got, want);
    }

    /// The developer's own route, as `README.md` declares it.
    fn openrouter() -> ProviderSetting {
        ProviderSetting {
            base_url: "https://openrouter.ai/api/v1".to_owned(),
            auth_mode: "api_key".to_owned(),
            key_env_var: Some("OPENROUTER_API_KEY".to_owned()),
            timeout_ms: 30_000,
            connect_timeout_ms: 5_000,
            response_format: None,
            request_extra: None,
        }
    }

    /// THE SECRET RULE, watched firing: a pasted VALUE in the NAME field is
    /// refused BEFORE serialization, and the refusal never renders the paste.
    ///
    /// Positive control first — the same call path accepts the real NAME — so a
    /// blanket refusal cannot pass this test.
    #[test]
    fn a_pasted_key_value_is_refused_and_never_rendered() {
        openrouter()
            .validate("openrouter")
            .expect("positive control: the declared NAME is accepted");

        // Shapes a person actually pastes into a field labelled for a key.
        let pastes = [
            "sk-or-v1-9f3c2b7a41de8c05b6a29d7e4f10c83b",
            "SK_OR_V1_9F3C2B7A41DE8C05B6A29D7E4F10C83B",
            "Bearer sk-or-v1-9f3c2b7a41de8c05b6a29d7e4f10c83b",
        ];
        for paste in pastes {
            let mut setting = openrouter();
            setting.key_env_var = Some(paste.to_owned());
            let err = setting
                .validate("openrouter")
                .expect_err("a pasted key VALUE must be refused");
            assert!(
                matches!(err, ConfigError::InvalidProviderKeyEnvVar { .. }),
                "expected the key-NAME refusal, got {err:?}"
            );
            let rendered = format!("{err}");
            assert!(
                !rendered.contains(paste),
                "the refusal rendered the pasted secret: {rendered}"
            );
            // Nothing partial either: no run of the paste may survive.
            assert!(
                !rendered.contains("9f3c2b7a") && !rendered.contains("9F3C2B7A"),
                "the refusal leaked a fragment of the paste: {rendered}"
            );
            assert_eq!(rendered.contains("openrouter"), true);
        }
    }

    /// Every resolved field, rendered by EXHAUSTIVE destructuring with no `..`,
    /// each value delimited on BOTH sides so an absent one is findable.
    ///
    /// This is the range: a seventh field on [`ProviderConfig`] fails to COMPILE
    /// here until someone decides what it means, where a test naming fields one
    /// by one would simply never look at it. Provenance is dropped so two
    /// resolutions of the same declaration through different layers compare.
    fn every_resolved_value(c: ProviderConfig) -> String {
        let ProviderConfig {
            provider,
            base_url,
            auth_mode,
            key_env_var,
            timeout_ms,
            connect_timeout_ms,
            response_format,
            request_extra,
        } = c;
        format!(
            "|{provider:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|",
            base_url.value,
            auth_mode.value,
            key_env_var.map(|r| r.value),
            timeout_ms.value,
            connect_timeout_ms.value,
            response_format.map(|r| r.value),
            request_extra.map(|r| r.value),
        )
    }

    /// Refuses a rendering where any leaf resolved to `None`.
    ///
    /// Compiling is only half the range. Exhaustive destructuring forces a new
    /// leaf to be NAMED; it does not force the fixture to POPULATE one, and an
    /// unpopulated leaf compares `None == None` on both sides — so a projection
    /// that drops it stays invisible in exactly the test written to catch that.
    /// The delimiters make the check total: every value sits between two pipes.
    fn assert_every_leaf_populated(rendered: &str, side: &str) {
        assert!(
            !rendered.contains("|None|"),
            "{side}: a leaf resolved to None, so the comparison below cannot \
             witness a projection that drops it — declare a value for it in the \
             fixture: {rendered}"
        );
    }

    /// `validate()`-accepted ⇒ [`resolve_provider`]-resolvable, and the
    /// projection carries EVERY leaf the read side reads — not just the ones a
    /// test remembered to name.
    ///
    /// The oracle is a whole-value comparison against the same declaration read
    /// from TOML, so a leaf `to_layer_pairs` forgets to emit shows up as an
    /// absence on the projected side. A per-field assertion list cannot do that:
    /// the field it never mentions is exactly the one that went missing.
    #[test]
    fn an_accepted_setting_round_trips_every_leaf_the_read_side_reads() {
        let mut setting = openrouter();
        // Every OPTIONAL leaf populated: an absent one cannot witness a
        // projection that drops it.
        setting.response_format = Some(r#"{"type":"json_object"}"#.to_owned());
        setting.request_extra = Some(OPENROUTER_PIN.to_owned());
        setting.validate("openrouter").expect("valid");

        let pairs = setting.to_layer_pairs("openrouter").expect("projects");
        let mut projected = Cascade::new();
        projected.push(Layer::from_settings_rows(std::iter::once((
            "providers.openrouter".to_owned(),
            pairs,
        ))));
        let id = ProviderRef::parse("openrouter").unwrap();
        let from_settings = resolve_provider(&projected, &id).expect("the projected row resolves");

        let declared = cascade(
            r#"
            [providers.openrouter]
            base_url = "https://openrouter.ai/api/v1"
            auth_mode = "api_key"
            key_env_var = "OPENROUTER_API_KEY"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            response_format = '{"type":"json_object"}'
            request_extra = '{"provider":{"only":["together"],"allow_fallbacks":false,"require_parameters":true}}'
            "#,
        );
        let from_toml = resolve_provider(&declared, &id).expect("the TOML declaration resolves");

        let projected_side = every_resolved_value(from_settings);
        let declared_side = every_resolved_value(from_toml);
        // The DECLARED side only: it is the fixture's own inventory, and an
        // unpopulated leaf there is what lets the comparison below launder a
        // dropped leaf into a passing `None == None`. A `None` on the PROJECTED
        // side with this one green IS the drop, and the comparison names it.
        assert_every_leaf_populated(&declared_side, "the TOML declaration");
        assert_eq!(
            projected_side, declared_side,
            "a leaf the settings projection drops is a setting only a TOML file can declare"
        );
    }

    /// A settings surface refuses an unusable structured-output declaration at
    /// the moment it is written, not hours later at the first model call.
    ///
    /// Both shape failures, so the refusal ranges over the two causes rather
    /// than one example; a usable one is accepted as the control.
    #[test]
    fn an_unusable_response_format_is_refused_by_the_settings_surface() {
        for declared in ["{nope", "\"text\"", "[]", "7"] {
            let mut setting = openrouter();
            setting.response_format = Some(declared.to_owned());
            let err = setting
                .validate("openrouter")
                .expect_err("an unusable declaration must be refused");
            assert!(
                matches!(&err, ConfigError::InvalidResponseFormat { provider, .. }
                    if provider == "openrouter"),
                "{declared}: {err:?}"
            );
        }

        let mut usable = openrouter();
        usable.response_format = Some(r#"{"type":"json_object"}"#.to_owned());
        usable
            .validate("openrouter")
            .expect("a JSON object is accepted");
    }

    /// OpenRouter's provider pin, the declaration `request_extra` exists for.
    const OPENROUTER_PIN: &str =
        r#"{"provider":{"only":["together"],"allow_fallbacks":false,"require_parameters":true}}"#;

    /// `request_extra` is refused at the settings surface on the same two
    /// shape causes, under its OWN variant so the operator is told which field.
    #[test]
    fn an_unusable_request_extra_is_refused_by_the_settings_surface() {
        for declared in ["{nope", "\"text\"", "[]", "7", "null"] {
            let mut setting = openrouter();
            setting.request_extra = Some(declared.to_owned());
            let err = setting
                .validate("openrouter")
                .expect_err("an unusable declaration must be refused");
            assert!(
                matches!(&err, ConfigError::InvalidRequestExtra { provider, .. }
                    if provider == "openrouter"),
                "{declared}: {err:?}"
            );
        }

        let mut usable = openrouter();
        usable.request_extra = Some(OPENROUTER_PIN.to_owned());
        usable
            .validate("openrouter")
            .expect("a JSON object is accepted");
    }

    /// Resolved verbatim from TOML, and absence stays absent.
    #[test]
    fn a_declared_request_extra_resolves_verbatim_and_absence_stays_absent() {
        let provider = ProviderRef::parse("p").unwrap();
        let base = r#"
            [providers.p]
            base_url = "https://example.test/v1"
            auth_mode = "none"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            "#;
        let declared = cascade(&format!("{base}request_extra = '{OPENROUTER_PIN}'\n"));
        assert_eq!(
            resolve_provider(&declared, &provider)
                .unwrap()
                .request_extra
                .map(|r| r.value)
                .as_deref(),
            Some(OPENROUTER_PIN)
        );
        assert!(
            resolve_provider(&cascade(base), &provider)
                .unwrap()
                .request_extra
                .is_none()
        );
    }

    /// A made-up value no refusal may render.
    const PASTED: &str = "made-up-value-71c4e9";

    /// The settings surface's refusal of `declared`, checked to render no part
    /// of [`PASTED`] in Display or Debug.
    fn refused_extra(declared: &str) -> ConfigError {
        let mut setting = openrouter();
        setting.request_extra = Some(declared.to_owned());
        let err = setting
            .validate("openrouter")
            .expect_err("a credential in request_extra must be refused");
        assert_renders_no_value(&err, declared);
        err
    }

    fn assert_renders_no_value(err: &ConfigError, declared: &str) {
        for rendered in [format!("{err}"), format!("{err:?}")] {
            assert!(
                !rendered.contains("71c4e9"),
                "{declared}: the refusal rendered the value: {rendered}"
            );
        }
    }

    /// Each credential field name, in mixed case and with `-` or `_`, refused at
    /// the top level, nested in an object and inside an array, naming the field.
    #[test]
    fn a_credential_field_name_in_request_extra_is_refused_at_any_depth() {
        // Spelling and the listed name it normalizes to.
        let spellings = [
            ("Api_Key", "apikey"),
            ("api-key", "apikey"),
            ("KEY", "key"),
            ("Authorization", "authorization"),
            ("AUTH", "auth"),
            ("Token", "token"),
            ("access_token", "accesstoken"),
            ("Access-Token", "accesstoken"),
            ("SECRET", "secret"),
            ("client_secret", "clientsecret"),
            ("Client-Secret", "clientsecret"),
            ("PassWord", "password"),
            ("Bearer", "bearer"),
            ("Credential", "credential"),
            ("CREDENTIALS", "credentials"),
            ("X-Api-Key", "xapikey"),
            ("x_API_key", "xapikey"),
            ("api key", "apikey"),
            ("api.key", "apikey"),
            ("Auth_Token", "authtoken"),
            ("api-token", "apitoken"),
            ("Bearer_Token", "bearertoken"),
            ("refresh_token", "refreshtoken"),
            ("ID-Token", "idtoken"),
            ("session_token", "sessiontoken"),
            ("X-Auth-Token", "xauthtoken"),
            ("Access_Key", "accesskey"),
            ("secret-key", "secretkey"),
            ("Secret_Access_Key", "secretaccesskey"),
            ("PRIVATE_KEY", "privatekey"),
            ("api_secret", "apisecret"),
            ("OPENAI_API_KEY", "openaiapikey"),
            ("x-goog-api-key", "xgoogapikey"),
            ("Ocp-Apim-Subscription-Key", "ocpapimsubscriptionkey"),
        ];
        let mut covered: Vec<&str> = spellings.iter().map(|(_, n)| *n).collect();
        covered.sort_unstable();
        covered.dedup();
        let mut listed = vec![
            "apikey",
            "key",
            "authorization",
            "auth",
            "token",
            "accesstoken",
            "secret",
            "clientsecret",
            "password",
            "bearer",
            "credential",
            "credentials",
            "xapikey",
            "authtoken",
            "apitoken",
            "bearertoken",
            "refreshtoken",
            "idtoken",
            "sessiontoken",
            "xauthtoken",
            "accesskey",
            "secretkey",
            "secretaccesskey",
            "privatekey",
            "apisecret",
            "openaiapikey",
            "xgoogapikey",
            "ocpapimsubscriptionkey",
        ];
        listed.sort_unstable();
        assert_eq!(covered, listed, "every listed name has a spelling here");

        for (name, _) in spellings {
            for declared in [
                format!(r#"{{"{name}":"{PASTED}"}}"#),
                format!(r#"{{"provider":{{"{name}":"{PASTED}"}}}}"#),
                format!(r#"{{"provider":[1,{{"{name}":"{PASTED}"}}]}}"#),
            ] {
                let err = refused_extra(&declared);
                assert!(
                    matches!(&err, ConfigError::CredentialInRequestExtra {
                        provider,
                        reason: RequestExtraCredential::FieldName(field),
                    } if provider == "openrouter" && field == name),
                    "{declared}: {err:?}"
                );
                assert!(format!("{err}").contains("request_extra"), "{err}");
            }
        }
    }

    /// A `Bearer ` value in any case and an `sk-` value, refused at depth.
    #[test]
    fn a_bearer_or_sk_value_in_request_extra_is_refused_at_depth() {
        let cases = [
            (format!(r#"{{"h":"Bearer {PASTED}"}}"#), true),
            (format!(r#"{{"p":{{"h":["bEaReR {PASTED}"]}}}}"#), true),
            (
                format!(r#"{{"p":[{{"q":[{{"h":"BEARER {PASTED}"}}]}}]}}"#),
                true,
            ),
            (format!(r#"{{"h":"sk-{PASTED}"}}"#), false),
            (format!(r#"{{"p":{{"h":["sk-{PASTED}"]}}}}"#), false),
            (
                format!(r#"{{"p":[{{"q":[{{"h":"sk-{PASTED}"}}]}}]}}"#),
                false,
            ),
            (format!(r#"{{"p":{{"h":" Bearer {PASTED}"}}}}"#), true),
            (format!(r#"{{"p":{{"h":"SK-{PASTED}"}}}}"#), false),
            (format!(r#"{{"p":["\t sk-{PASTED}"]}}"#), false),
        ];
        for (declared, bearer) in cases {
            let err = refused_extra(&declared);
            let want = if bearer {
                RequestExtraCredential::BearerValue
            } else {
                RequestExtraCredential::SkValue
            };
            assert!(
                matches!(&err, ConfigError::CredentialInRequestExtra { provider, reason }
                    if provider == "openrouter" && *reason == want),
                "{declared}: {err:?}"
            );
        }
    }

    /// A credential hidden by a repeated key, or held as JSON inside a string,
    /// is refused at the settings surface and on the resolve path.
    #[test]
    fn a_credential_behind_a_repeated_key_or_inside_a_json_string_is_refused() {
        let provider = ProviderRef::parse("p").unwrap();
        let base = r#"
            [providers.p]
            base_url = "https://example.test/v1"
            auth_mode = "none"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            "#;
        for declared in [
            format!(
                r#"{{"provider":{{"api_key":"{PASTED}"}},"provider":{{"only":["together"]}}}}"#
            ),
            format!(r#"{{"p":{{"h":"sk-{PASTED}"}},"p":{{}}}}"#),
            format!(r#"{{"headers":"{{\"Authorization\":\"{PASTED}\"}}"}}"#),
            format!(r#"{{"h":"[{{\"token\":\"{PASTED}\"}}]"}}"#),
            format!(r#"{{"h":"{{\"h\":\"{{\\\"api_key\\\":\\\"{PASTED}\\\"}}\"}}"}}"#),
        ] {
            let err = refused_extra(&declared);
            assert!(
                matches!(&err, ConfigError::CredentialInRequestExtra { provider, .. }
                    if provider == "openrouter"),
                "{declared}: {err:?}"
            );

            let from_toml = cascade(&format!("{base}request_extra = '{declared}'\n"));
            let err = resolve_provider(&from_toml, &provider)
                .expect_err("a config file credential must be refused");
            assert!(
                matches!(&err, ConfigError::CredentialInRequestExtra { provider, .. }
                    if provider == "p"),
                "{declared}: {err:?}"
            );
            assert_renders_no_value(&err, &declared);
        }
    }

    /// Names that only contain a listed word, and the shapes `request_extra`
    /// exists for, still pass.
    #[test]
    fn ordinary_request_extra_fields_are_accepted() {
        for declared in [
            r#"{"max_tokens":1024}"#,
            r#"{"tokenizer":"made-up-tokenizer"}"#,
            r#"{"provider":{"max_tokens":1,"tokenizer":"t","note":"skip-me"}}"#,
            r#"{"note":"{\"max_tokens\":1}","note":"[\"tokenizer\"]"}"#,
            OPENROUTER_PIN,
            "{}",
        ] {
            let mut setting = openrouter();
            setting.request_extra = Some(declared.to_owned());
            setting
                .validate("openrouter")
                .unwrap_or_else(|err| panic!("{declared} must pass: {err:?}"));
        }
    }

    /// The resolve path refuses the same input from a config file and from a
    /// settings row that never went through `validate`.
    #[test]
    fn the_resolve_path_refuses_a_credential_in_request_extra() {
        let provider = ProviderRef::parse("p").unwrap();
        let base = r#"
            [providers.p]
            base_url = "https://example.test/v1"
            auth_mode = "none"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            "#;
        for declared in [
            format!(r#"{{"provider":{{"Api-Key":"{PASTED}"}}}}"#),
            format!(r#"{{"p":["Bearer {PASTED}"]}}"#),
            format!(r#"{{"p":["sk-{PASTED}"]}}"#),
        ] {
            let from_toml = cascade(&format!("{base}request_extra = '{declared}'\n"));
            let err = resolve_provider(&from_toml, &provider)
                .expect_err("a config file credential must be refused");
            assert!(
                matches!(&err, ConfigError::CredentialInRequestExtra { provider, .. }
                    if provider == "p"),
                "{declared}: {err:?}"
            );
            assert_renders_no_value(&err, &declared);

            let mut row = openrouter();
            row.request_extra = Some(declared.clone());
            let mut from_row = Cascade::new();
            from_row.push(Layer::from_settings_rows(std::iter::once((
                "providers.openrouter".to_owned(),
                row.to_layer_pairs("openrouter").expect("projects"),
            ))));
            let err = resolve_provider(&from_row, &ProviderRef::parse("openrouter").unwrap())
                .expect_err("a stored row credential must be refused");
            assert!(
                matches!(&err, ConfigError::CredentialInRequestExtra { provider, .. }
                    if provider == "openrouter"),
                "{declared}: {err:?}"
            );
            assert_renders_no_value(&err, &declared);
        }
    }

    /// Each plain way a key lands in `response_format`: a credential field
    /// name beside the declared type, and a `Bearer ` or `sk-` value at depth.
    fn response_formats_with_a_credential() -> [String; 4] {
        [
            format!(
                r#"{{"type":"json_schema","json_schema":{{"schema":{{"properties":{{"api_key":"{PASTED}"}}}}}}}}"#
            ),
            format!(r#"{{"type":"json_object","api_key":"{PASTED}"}}"#),
            format!(r#"{{"type":"json_object","x":{{"y":"Bearer {PASTED}"}}}}"#),
            format!(r#"{{"type":"json_object","x":["sk-{PASTED}"]}}"#),
        ]
    }

    /// The settings surface refuses a credential in `response_format` as it
    /// does in `request_extra`, naming the field and no value.
    #[test]
    fn a_credential_in_response_format_is_refused_by_the_settings_surface() {
        for declared in response_formats_with_a_credential() {
            let mut setting = openrouter();
            setting.response_format = Some(declared.clone());
            let err = setting
                .validate("openrouter")
                .expect_err("a credential in response_format must be refused");
            assert!(
                matches!(&err, ConfigError::CredentialInResponseFormat { provider, .. }
                    if provider == "openrouter"),
                "{declared}: {err:?}"
            );
            assert!(format!("{err}").contains("response_format"), "{err}");
            assert_renders_no_value(&err, &declared);
        }
    }

    /// The resolve path refuses a credential in `response_format` from a config
    /// file and from a settings row that never went through `validate`. Text
    /// that is not JSON passes this screen: the wire adapter refuses it before
    /// any request.
    #[test]
    fn the_resolve_path_refuses_a_credential_in_response_format() {
        let provider = ProviderRef::parse("p").unwrap();
        let base = r#"
            [providers.p]
            base_url = "https://example.test/v1"
            auth_mode = "none"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            "#;
        for declared in response_formats_with_a_credential() {
            let from_toml = cascade(&format!("{base}response_format = '{declared}'\n"));
            let err = resolve_provider(&from_toml, &provider)
                .expect_err("a config file credential must be refused");
            assert!(
                matches!(&err, ConfigError::CredentialInResponseFormat { provider, .. }
                    if provider == "p"),
                "{declared}: {err:?}"
            );
            assert_renders_no_value(&err, &declared);

            let mut row = openrouter();
            row.response_format = Some(declared.clone());
            let mut from_row = Cascade::new();
            from_row.push(Layer::from_settings_rows(std::iter::once((
                "providers.openrouter".to_owned(),
                row.to_layer_pairs("openrouter").expect("projects"),
            ))));
            let err = resolve_provider(&from_row, &ProviderRef::parse("openrouter").unwrap())
                .expect_err("a stored row credential must be refused");
            assert!(
                matches!(&err, ConfigError::CredentialInResponseFormat { provider, .. }
                    if provider == "openrouter"),
                "{declared}: {err:?}"
            );
            assert_renders_no_value(&err, &declared);
        }
    }

    /// A JSON schema whose property names are words from the credential list.
    /// A property's value is an object, never a string.
    const SCHEMA_WITH_LISTED_NAMES: &str = r#"{"type":"json_schema","json_schema":{"name":"kv","schema":{"type":"object","properties":{"key":{"type":"string"},"value":{"type":"string"},"token":{"type":"array","items":{"type":"string"}},"secret":{"type":"object","properties":{"password":{"type":"string"},"auth":{"type":"boolean"}}}}}}}"#;

    /// `response_format` holds the operator's schema, whose property names are
    /// their own words: a listed name is refused there only when its value is a
    /// string. `request_extra` keeps refusing the name whatever its value.
    #[test]
    fn a_schema_property_with_a_listed_name_is_accepted_in_response_format() {
        let mut setting = openrouter();
        setting.response_format = Some(SCHEMA_WITH_LISTED_NAMES.to_owned());
        setting
            .validate("openrouter")
            .expect("the settings surface accepts the schema");

        let from_toml = cascade(&format!(
            r#"
            [providers.p]
            base_url = "https://example.test/v1"
            auth_mode = "none"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            response_format = '{SCHEMA_WITH_LISTED_NAMES}'
            "#
        ));
        let resolved = resolve_provider(&from_toml, &ProviderRef::parse("p").unwrap())
            .expect("the resolve path accepts the schema");
        assert_eq!(
            resolved.response_format.map(|r| r.value).as_deref(),
            Some(SCHEMA_WITH_LISTED_NAMES)
        );

        let mut extra = openrouter();
        extra.request_extra = Some(SCHEMA_WITH_LISTED_NAMES.to_owned());
        let err = extra
            .validate("openrouter")
            .expect_err("request_extra keeps its rule");
        assert!(
            matches!(err, ConfigError::CredentialInRequestExtra { .. }),
            "{err:?}"
        );
    }

    /// `auth_mode = "none"` emits NO key leaf, so the round trip does not trip
    /// the forbidden-key refusal on a setting `validate` accepted.
    #[test]
    fn a_keyless_provider_projects_without_a_key_leaf() {
        let setting = ProviderSetting {
            base_url: "http://127.0.0.1:11434/v1".to_owned(),
            auth_mode: "none".to_owned(),
            key_env_var: None,
            timeout_ms: 60_000,
            connect_timeout_ms: 2_000,
            response_format: None,
            request_extra: None,
        };
        setting.validate("ollama").expect("valid");
        let pairs = setting.to_layer_pairs("ollama").expect("projects");
        assert!(
            !pairs.iter().any(|(k, _)| k.ends_with("KEY_ENV_VAR")),
            "a keyless provider must emit no key leaf, got {pairs:?}"
        );
        let mut c = Cascade::new();
        c.push(Layer::from_settings_rows(std::iter::once((
            "providers.ollama".to_owned(),
            pairs,
        ))));
        let provider = resolve_provider(&c, &ProviderRef::parse("ollama").unwrap())
            .expect("the projected row resolves");
        assert!(provider.key_env_var.is_none());
    }

    /// The other write-boundary refusals, each naming its own field.
    #[test]
    fn the_remaining_write_boundary_refusals_are_typed_and_named() {
        let bad_url = ProviderSetting {
            base_url: "openrouter.ai/api/v1".to_owned(),
            ..openrouter()
        };
        assert!(matches!(
            bad_url.validate("openrouter").unwrap_err(),
            ConfigError::InvalidProviderBaseUrl { ref provider, .. } if provider == "openrouter"
        ));

        let bad_mode = ProviderSetting {
            auth_mode: "bearer".to_owned(),
            ..openrouter()
        };
        assert!(matches!(
            bad_mode.validate("openrouter").unwrap_err(),
            ConfigError::UnsupportedProviderAuthMode { ref provider } if provider == "openrouter"
        ));

        let keyless_api = ProviderSetting {
            key_env_var: None,
            ..openrouter()
        };
        assert!(matches!(
            keyless_api.validate("openrouter").unwrap_err(),
            ConfigError::ProviderKeyEnvRequired { .. }
        ));

        let keyed_none = ProviderSetting {
            auth_mode: "none".to_owned(),
            ..openrouter()
        };
        assert!(matches!(
            keyed_none.validate("openrouter").unwrap_err(),
            ConfigError::ProviderKeyEnvForbidden { .. }
        ));

        for (field, setting) in [
            (
                "providers.openrouter.timeout_ms",
                ProviderSetting {
                    timeout_ms: 0,
                    ..openrouter()
                },
            ),
            (
                "providers.openrouter.connect_timeout_ms",
                ProviderSetting {
                    connect_timeout_ms: -1,
                    ..openrouter()
                },
            ),
        ] {
            assert!(
                matches!(
                    setting.validate("openrouter").unwrap_err(),
                    ConfigError::InvalidCap { ref key, .. } if key == field
                ),
                "a non-positive bound must name {field}"
            );
        }

        assert!(matches!(
            openrouter().to_layer_pairs("Open__Router").unwrap_err(),
            ConfigError::InvalidProviderId { .. }
        ));
    }

    /// A provider row carries no place to PUT a value: the wire shape refuses an
    /// unknown field, so a surface cannot smuggle one past the NAME screen.
    #[test]
    fn a_provider_row_has_no_field_a_secret_value_could_live_in() {
        let err = serde_json::from_str::<ProviderSetting>(
            r#"{"base_url":"https://openrouter.ai/api/v1","auth_mode":"api_key",
                "key_env_var":"OPENROUTER_API_KEY","timeout_ms":30000,
                "connect_timeout_ms":5000,"api_key":"sk-or-v1-deadbeef"}"#,
        )
        .expect_err("an unknown field must fail loud");
        assert!(
            format!("{err}").contains("api_key"),
            "the refusal must name the offending field, got {err}"
        );
    }

    fn resolve_test_provider_model(
        cascade: &Cascade,
        algo_id: &str,
    ) -> (ProviderModelRoute, ProviderConfig) {
        let model = cascade
            .resolve(&format!("models.{algo_id}.model"))
            .expect("model fixture resolves");
        let route = split_provider_model(model).expect("model fixture has a valid route");
        let provider =
            resolve_provider(cascade, &route.provider).expect("provider fixture resolves");
        (route, provider)
    }

    #[test]
    fn authless_provider_resolves_typed_route_and_provenance() {
        let config = cascade(
            r#"
            [models.embed_content]
            model = "ollama/nomic-embed-text"

            [providers.ollama]
            base_url = "http://127.0.0.1:11434/v1"
            auth_mode = "none"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            "#,
        );

        let (route, provider) = resolve_test_provider_model(&config, "embed_content");
        assert_eq!(route.provider.as_str(), "ollama");
        assert_eq!(route.wire_model.as_str(), "nomic-embed-text");
        assert_eq!(route.provenance, Provenance::Default);
        assert_eq!(provider.auth_mode.value, ProviderAuthMode::None);
        assert!(provider.key_env_var.is_none());
    }

    #[test]
    fn api_key_resolves_only_the_canonical_variable_name() {
        let config = cascade(
            r#"
            [models.embed_content]
            model = "openai/text-embedding-3-small"

            [providers.openai]
            base_url = "https://api.openai.com/v1"
            auth_mode = "api_key"
            key_env_var = "THIS_KEY_DOES_NOT_NEED_TO_EXIST"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            "#,
        );

        let (_, provider) = resolve_test_provider_model(&config, "embed_content");
        assert_eq!(
            provider.key_env_var.unwrap().value.as_str(),
            "THIS_KEY_DOES_NOT_NEED_TO_EXIST"
        );
    }

    #[test]
    fn auth_mode_and_key_name_must_agree() {
        let none_with_key = cascade(
            r#"
            [providers.local]
            base_url = "http://localhost:11434/v1"
            auth_mode = "none"
            key_env_var = "SHOULD_NOT_BE_READ"
            "#,
        );
        let provider = ProviderRef::parse("local").unwrap();
        assert!(matches!(
            resolve_provider(&none_with_key, &provider),
            Err(ConfigError::ProviderKeyEnvForbidden { provider }) if provider == "local"
        ));

        let api_without_key = cascade(
            r#"
            [providers.hosted]
            base_url = "https://example.test/v1"
            auth_mode = "api_key"
            "#,
        );
        let provider = ProviderRef::parse("hosted").unwrap();
        assert!(matches!(
            resolve_provider(&api_without_key, &provider),
            Err(ConfigError::ProviderKeyEnvRequired { provider }) if provider == "hosted"
        ));
    }

    #[test]
    fn malformed_identifiers_urls_and_key_names_fail_typed() {
        for provider in ["OpenAI", "open-ai", "openai_", "open__ai"] {
            let route = split_provider_model(Resolved {
                value: format!("{provider}/model"),
                provenance: Provenance::Default,
            });
            assert!(
                matches!(route, Err(ConfigError::InvalidProviderId { .. })),
                "provider id `{provider}` must not misroute through env projection"
            );
        }

        let route = split_provider_model(Resolved {
            value: "openai/team//model".to_owned(),
            provenance: Provenance::Default,
        });
        assert!(matches!(
            route,
            Err(ConfigError::InvalidProviderModel { .. })
        ));

        let route = split_provider_model(Resolved {
            value: "openai/team model".to_owned(),
            provenance: Provenance::Default,
        });
        assert!(matches!(
            route,
            Err(ConfigError::InvalidProviderModel { .. })
        ));

        let invalid_url = cascade(
            r#"
            [providers.openai]
            base_url = "/v1"
            auth_mode = "none"
            "#,
        );
        let provider = ProviderRef::parse("openai").unwrap();
        assert!(matches!(
            resolve_provider(&invalid_url, &provider),
            Err(ConfigError::InvalidProviderBaseUrl { .. })
        ));

        for invalid in [
            "https://:443/v1",
            "https://example.test:notaport/v1",
            "https://[::1/v1",
        ] {
            let malformed_authority = cascade(&format!(
                r#"
                [providers.openai]
                base_url = "{invalid}"
                auth_mode = "none"
                "#,
            ));
            assert!(
                matches!(
                    resolve_provider(&malformed_authority, &provider),
                    Err(ConfigError::InvalidProviderBaseUrl { .. })
                ),
                "malformed URL authority `{invalid}` must fail at config resolution"
            );
        }

        let userinfo_url = cascade(
            r#"
            [providers.openai]
            base_url = "https://secret@api.openai.com/v1"
            auth_mode = "none"
            "#,
        );
        let err = resolve_provider(&userinfo_url, &provider).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidProviderBaseUrl { .. }));
        let rendered = format!("{err:?} {err}");
        assert!(
            !rendered.contains("secret"),
            "rejected userinfo must not survive into Debug/Display"
        );

        let invalid_key = cascade(
            r#"
            [providers.openai]
            base_url = "https://api.openai.com/v1"
            auth_mode = "api_key"
            key_env_var = "openai-key"
            "#,
        );
        assert!(matches!(
            resolve_provider(&invalid_key, &provider),
            Err(ConfigError::InvalidProviderKeyEnvVar { .. })
        ));
    }

    #[test]
    fn invalid_key_name_never_survives_into_error_debug_or_display() {
        let config = cascade(
            r#"
            [providers.openai]
            base_url = "https://api.openai.com/v1"
            auth_mode = "api_key"
            key_env_var = "sk-live-secret"
            "#,
        );
        let provider = ProviderRef::parse("openai").unwrap();

        let err = resolve_provider(&config, &provider).unwrap_err();
        assert!(matches!(err, ConfigError::InvalidProviderKeyEnvVar { .. }));
        let rendered = format!("{err:?} {err}");
        assert!(
            !rendered.contains("sk-live-secret"),
            "a rejected key value must not survive into Debug or Display"
        );
    }

    /// Locks the sole-env-reader escape hatch: names the VARIABLE on failure,
    /// returns the VALUE on success, and leaks no value into either rendering.
    /// `PATH` stands in for a set secret so nothing has to mutate the process
    /// environment; the read still takes `lock_env`, because a sibling test's
    /// `set_var` racing this read is what the lock excludes.
    #[test]
    fn secret_resolution_returns_the_value_but_only_ever_names_the_variable() {
        let _guard = crate::lock_env();
        const ABSENT: &str = "HYLLA_CONFIG_TEST_ABSENT_SECRET";
        assert!(std::env::var_os(ABSENT).is_none(), "{ABSENT} must be unset");

        let present = resolve_secret_from_env(&EnvVarName("PATH".to_owned()))
            .expect("PATH is set in every test process");
        assert_eq!(present, std::env::var("PATH").unwrap());
        assert!(!present.trim().is_empty());

        let err = resolve_secret_from_env(&EnvVarName(ABSENT.to_owned())).unwrap_err();
        assert!(matches!(err, ConfigError::SecretEnvVarUnset { ref var } if var == ABSENT));
        let rendered = format!("{err} {err:?}");
        assert!(
            rendered.contains(ABSENT),
            "the variable is named: {rendered}"
        );
        assert!(
            !rendered.contains(&present),
            "no resolved secret value may reach Display or Debug"
        );
    }

    /// A person's own variables may share Hylla's prefix; the name is declared as it is.
    #[test]
    fn a_hylla_prefixed_key_name_is_accepted_as_declared() {
        let config = cascade(
            r#"
            [providers.openai]
            base_url = "https://api.openai.com/v1"
            auth_mode = "api_key"
            key_env_var = "HYLLA_OPENAI_API_KEY"
            timeout_ms = 5000
            connect_timeout_ms = 2000
            "#,
        );
        let provider = ProviderRef::parse("openai").unwrap();

        let resolved = resolve_provider(&config, &provider).expect("a HYLLA_ name is a name");
        assert_eq!(
            resolved.key_env_var.map(|v| v.value.as_str().to_owned()),
            Some("HYLLA_OPENAI_API_KEY".to_owned())
        );
    }

    /// A settings.db-declared NAME must reach the resolver, and an invalid one
    /// must be refused by the SAME rule the cascade path applies.
    #[test]
    fn declared_name_parses_into_the_resolver_and_invalid_names_are_refused() {
        let _guard = crate::lock_env();
        let declared = EnvVarName::parse("claude_code", "PATH".to_owned())
            .expect("canonical uppercase name is accepted");
        assert_eq!(declared.as_str(), "PATH");
        let value = resolve_secret_from_env(&declared).expect("PATH is set in every test process");
        assert_eq!(value, std::env::var("PATH").unwrap());

        assert_eq!(
            EnvVarName::parse("claude_code", "HYLLA_APNS_KEY_ID".to_owned())
                .expect("a HYLLA_ name is a name")
                .as_str(),
            "HYLLA_APNS_KEY_ID"
        );
        for rejected in ["", "lower_case", "1LEADING", "HAS-DASH"] {
            let err = EnvVarName::parse("claude_code", rejected.to_owned()).unwrap_err();
            assert!(
                matches!(err, ConfigError::InvalidProviderKeyEnvVar { ref provider, .. } if provider == "claude_code"),
                "{rejected} must be refused naming its declaration"
            );
            let rendered = format!("{err:?} {err}");
            assert!(
                rejected.is_empty() || !rendered.contains(rejected),
                "a rejected string may be a pasted secret: {rendered}"
            );
            assert!(!rendered.contains(&value), "no VALUE may reach an error");
        }
    }

    /// A pasted credential that happens to be uppercase alphanumeric is
    /// name-SHAPED, so only length refuses it — and the refusal must not echo
    /// it back, because the rejected string may BE the secret.
    #[test]
    fn env_var_name_length_bound_refuses_a_name_shaped_secret() {
        let pasted = "A7KQ2ZP9LMX4TVB8CDE1FGHJ5NRS6WY0".repeat(3);
        assert_eq!(
            pasted.len(),
            96,
            "the falsifier is a 96-byte name-shaped string"
        );
        assert!(
            pasted
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
            "charset alone accepts this string; length is the only refusal"
        );

        let err = EnvVarName::parse("claude_code", pasted.clone()).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidProviderKeyEnvVar { ref provider, .. } if provider == "claude_code"),
            "the refusal names the DECLARATION"
        );
        let rendered = format!("{err} {err:#} {err:?} {err:#?}");
        assert!(
            !rendered.contains(&pasted),
            "a rejected string may be a pasted secret: {rendered}"
        );
    }

    /// Renders `err` four ways, asserting the rejected string survives into
    /// none of them and that Display names `fired` alone. The other two markers
    /// must be ABSENT: a refusal that recites every rule tells the operator
    /// nothing about the one they broke.
    fn assert_sole_reason(err: &ConfigError, rejected: &str, fired: &str, silent: [&str; 3]) {
        for rendered in [
            format!("{err}"),
            format!("{err:#}"),
            format!("{err:?}"),
            format!("{err:#?}"),
        ] {
            assert!(
                !rendered.contains(rejected),
                "the rejected string may be a pasted secret: {rendered}"
            );
        }
        let display = format!("{err}");
        assert!(display.contains(fired), "reason must be named: {display}");
        for absent in silent {
            assert!(
                !display.contains(absent),
                "only the rule that fired may be named: {display}"
            );
        }
    }

    /// Only the listed names are Hylla's own, each refused by its exact spelling and named back,
    /// since a listed name is a constant and never a paste. A neighbour sharing its prefix or its
    /// stem is an ordinary name.
    #[test]
    fn only_a_listed_reserved_name_is_refused_and_by_its_exact_spelling() {
        assert!(!RESERVED_ENV_NAMES.is_empty());
        for (name, why) in RESERVED_ENV_NAMES {
            let err = EnvVarName::parse("claude_code", (*name).to_owned())
                .expect_err("a reserved name is refused");
            assert!(
                matches!(
                    err,
                    ConfigError::InvalidProviderKeyEnvVar {
                        reason: EnvVarNameRefusal::ReservedName(n),
                        ..
                    } if n == *name
                ),
                "{err:?}"
            );
            let display = err.to_string();
            assert!(display.contains(name) && display.contains(why), "{display}");
            for silent in ["maximum of", "[A-Z_]", "underscore-free run"] {
                assert!(!display.contains(silent), "{display}");
            }
            for neighbour in [format!("{name}_X"), format!("X_{name}")] {
                assert!(
                    EnvVarName::parse("claude_code", neighbour.clone()).is_ok(),
                    "{neighbour} is not reserved"
                );
            }
        }
        assert!(
            RESERVED_ENV_NAMES
                .iter()
                .any(|(n, _)| *n == crate::DATA_DIR_VAR),
            "the state root a run binds stays Hylla's own"
        );
    }

    /// The 96-byte name-SHAPED credential: charset accepts it, so only length
    /// refuses — and the refusal must say so rather than blame the charset.
    #[test]
    fn length_refusal_names_the_ceiling_and_neither_other_rule() {
        let rejected = "A7KQ2ZP9LMX4TVB8CDE1FGHJ5NRS6WY0".repeat(3);
        let err = EnvVarName::parse("claude_code", rejected.clone())
            .expect_err("a name past the ceiling is refused");
        assert!(matches!(
            err,
            ConfigError::InvalidProviderKeyEnvVar {
                reason: EnvVarNameRefusal::TooLong,
                ..
            }
        ));
        assert_sole_reason(
            &err,
            &rejected,
            "maximum of",
            ["reserved", "[A-Z_]", "underscore-free run"],
        );
        assert!(
            format!("{err}").contains(&EnvVarName::MAX_LEN.to_string()),
            "the ceiling is derived from the constant"
        );
    }

    #[test]
    fn character_class_refusal_names_the_class_and_neither_other_rule() {
        let rejected = "sk-live-secret";
        let err = EnvVarName::parse("claude_code", rejected.to_owned())
            .expect_err("lowercase and dashes are outside the canonical domain");
        assert!(matches!(
            err,
            ConfigError::InvalidProviderKeyEnvVar {
                reason: EnvVarNameRefusal::CharacterClass,
                ..
            }
        ));
        assert_sole_reason(
            &err,
            rejected,
            "[A-Z_]",
            ["reserved", "maximum of", "underscore-free run"],
        );
    }

    /// THE ACCEPTANCE LEG. A 32-byte uppercase alphanumeric paste clears the
    /// character class AND [`EnvVarName::MAX_LEN`], so the whole-name ceiling
    /// cannot see it — only the per-run bound can. The refusal must say what a
    /// NAME looks like instead, and must not echo what may be the credential.
    #[test]
    fn a_name_shaped_credential_inside_the_length_ceiling_is_refused() {
        let pasted = "A7KQ2ZP9LMX4TVB8CDE1FGHJ5NRS6WY0";
        assert!(
            pasted.len() <= EnvVarName::MAX_LEN,
            "the whole-name ceiling admits this paste"
        );
        assert!(
            pasted
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
            "the character class admits this paste"
        );

        let err = EnvVarName::parse("claude_code", pasted.to_owned())
            .expect_err("a credential-shaped run is not a variable name");
        assert!(matches!(
            err,
            ConfigError::InvalidProviderKeyEnvVar {
                reason: EnvVarNameRefusal::SegmentTooLong,
                ..
            }
        ));
        assert_sole_reason(
            &err,
            pasted,
            "underscore-free run",
            ["reserved", "maximum of", "[A-Z_]"],
        );
        assert!(
            format!("{err}").contains(&EnvVarName::MAX_SEGMENT_LEN.to_string()),
            "the operator learns the bound: {err}"
        );
    }

    /// Call shapes that DECLARE an environment-variable NAME, each a literal
    /// prefix of the quoted NAME it declares.
    const DECLARATION_MARKERS: [&str; 5] = [
        ".env(",
        ".env_remove(",
        "env::var(",
        "env::var_os(",
        "key_env_var",
    ];

    /// Source roots that declare NAMEs. `app/src-tauri` is outside the Cargo
    /// workspace yet declares the git and shell variables the desktop shell
    /// spawns with, so a workspace-only walk would miss a whole population.
    const DECLARATION_ROOTS: [&str; 3] = ["crates", "xtask", "app/src-tauri/src"];

    /// Repository root, resolved from this crate rather than a working
    /// directory a test runner chooses. Absent markers are a LOUD failure: a
    /// scan that quietly finds nothing reports green.
    fn repo_root() -> std::path::PathBuf {
        let root = std::path::Path::new(crate::source_root::test_package_dir_str())
            .ancestors()
            .nth(2)
            .expect("crates/<crate> sits two levels under the repo root")
            .to_owned();
        assert!(
            root.join("Cargo.toml").is_file() && root.join("crates").is_dir(),
            "repo root not where this crate's path implies: {}",
            root.display()
        );
        root
    }

    /// Quoted NAMEs at recognised declaration sites in every `.rs` file under
    /// `dir`, accumulating the file count so an empty walk cannot pass unseen.
    fn scan_declarations(
        dir: &std::path::Path,
        found: &mut std::collections::BTreeSet<String>,
        files: &mut usize,
    ) {
        for entry in std::fs::read_dir(dir).expect("declaration root is readable") {
            let path = entry.expect("directory entry is readable").path();
            if path.is_dir() {
                if path.file_name().is_some_and(|n| n == "target") {
                    continue;
                }
                scan_declarations(&path, found, files);
            } else if path.extension().is_some_and(|e| e == "rs") {
                *files += 1;
                let src = std::fs::read_to_string(&path).expect("source file is UTF-8");
                for marker in DECLARATION_MARKERS {
                    for (at, _) in src.match_indices(marker) {
                        let mut rest = src[at + marker.len()..].chars();
                        let opened = rest
                            .by_ref()
                            .find(|c| !matches!(c, ' ' | '(' | ':' | '=' | '\t'))
                            .is_some_and(|c| c == '"');
                        if !opened {
                            continue;
                        }
                        let name: String = rest.take_while(|c| *c != '"' && *c != '\n').collect();
                        found.insert(name);
                    }
                }
            }
        }
    }

    /// GUARD. The rule may only say NO to pastes, so a NAME this tree actually
    /// declares must still parse — ranged over the declaration SITES rather
    /// than a hand-list, which is a second inventory that drifts from them. A
    /// refusal here is an outage, the likelier failure than a missed secret.
    ///
    /// SCOPE, stated because a claim wider than the check is the same defect as
    /// the drifting list: a SYNTAX recogniser over [`DECLARATION_MARKERS`] in
    /// `.rs` files under [`DECLARATION_ROOTS`]. A NAME assembled by `format!`,
    /// held in a constant, reached through a helper, or declared into
    /// settings.db at run time is INVISIBLE to it. Two populations are excluded
    /// by construction and therefore ungraded here: the listed
    /// [`RESERVED_ENV_NAMES`] and NAMEs outside `[A-Z_][A-Z0-9_]*` — Windows'
    /// `ProgramFiles` among them — both of which [`EnvVarName::parse`] refuses
    /// by design.
    #[test]
    fn every_declared_name_the_source_scan_finds_still_parses() {
        let root = repo_root();
        let mut declared = std::collections::BTreeSet::new();
        let mut files = 0;
        for relative in DECLARATION_ROOTS {
            let mut per_root = std::collections::BTreeSet::new();
            let mut per_root_files = 0;
            scan_declarations(&root.join(relative), &mut per_root, &mut per_root_files);
            assert!(
                per_root_files > 0 && !per_root.is_empty(),
                "{relative} yielded {} names over {per_root_files} files; \
                 a scan that finds nothing reports a false green",
                per_root.len()
            );
            declared.extend(per_root);
            files += per_root_files;
        }

        let canonical: Vec<&String> = declared
            .iter()
            .filter(|name| {
                !RESERVED_ENV_NAMES.iter().any(|(n, _)| n == name)
                    && name.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            })
            .collect();
        assert!(
            canonical.len() >= 25,
            "{} canonical names over {files} files is below the population this \
             tree is known to declare",
            canonical.len()
        );

        for name in canonical {
            assert!(
                EnvVarName::parse("claude_code", name.clone()).is_ok(),
                "a declared name must not be refused: {name}"
            );
        }
    }

    /// The declaration LABEL is caller-supplied, so it is a second route into
    /// the refusal text. A caller handing the same pasted credential to both
    /// arguments must not turn the refusal into an exfiltration channel.
    ///
    /// The credential is UNPADDED: it clears the length ceiling and is
    /// identifier-charset throughout, so the ceiling cannot be what refuses it.
    #[test]
    fn env_var_name_refusal_leaks_neither_argument_when_both_are_the_credential() {
        let credential = "sk-proj-4TZQ9m2XvB7pLcN1RdKfW0Ejy6HuAsG8ItMoPqVxYnZb3wCr5S";
        assert_eq!(credential.len(), 58, "the falsifier is 58 opaque bytes");
        assert!(
            credential.len() < EnvVarName::MAX_LEN,
            "the length ceiling admits this credential"
        );
        assert!(
            credential
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')),
            "identifier charset admits this credential"
        );

        let err = EnvVarName::parse(credential, credential.to_owned())
            .expect_err("an opaque credential is not a canonical variable name");

        for rendered in [
            format!("{err}"),
            format!("{err:#}"),
            format!("{err:?}"),
            format!("{err:#?}"),
        ] {
            assert!(
                !rendered.contains(credential),
                "neither argument may reach a rendering: {rendered}"
            );
        }
        let mut cause = std::error::Error::source(&err);
        while let Some(source) = cause {
            assert!(
                !source.to_string().contains(credential),
                "no source in the chain may carry it: {source}"
            );
            cause = source.source();
        }
    }

    /// The scan above is only evidence if the rendering it scans actually
    /// carries a label, so an ordinary declaration site must survive verbatim.
    #[test]
    fn env_var_name_refusal_still_names_an_ordinary_declaration_site() {
        let err = EnvVarName::parse("claude_code", "not a name".to_owned())
            .expect_err("a spaced lowercase string is not a canonical variable name");

        let ConfigError::InvalidProviderKeyEnvVar { provider, .. } = &err else {
            panic!("expected a key-name refusal: {err:?}")
        };
        assert_eq!(provider, "claude_code", "the label is carried WHOLE");
        assert!(
            format!("{err}").contains("claude_code"),
            "and reaches the operator: {err}"
        );
    }

    /// The bound is a boundary, so both sides of it are locked; and the
    /// documented residual is asserted rather than left implied.
    #[test]
    fn env_var_name_bound_is_exact_and_its_residual_is_real() {
        // Name-SHAPED at the ceiling: an unbroken 64-byte run is refused by the
        // per-segment rule, so it cannot probe the whole-name bound at all.
        let at_limit = [
            "A".repeat(16),
            "A".repeat(15),
            "A".repeat(15),
            "A".repeat(15),
        ]
        .join("_");
        assert_eq!(at_limit.len(), EnvVarName::MAX_LEN);
        assert_eq!(
            EnvVarName::parse("claude_code", at_limit.clone())
                .expect("a name exactly at the ceiling is valid")
                .as_str(),
            at_limit
        );
        assert!(matches!(
            EnvVarName::parse("claude_code", format!("{at_limit}A")),
            Err(ConfigError::InvalidProviderKeyEnvVar {
                reason: EnvVarNameRefusal::TooLong,
                ..
            })
        ));

        assert!(
            EnvVarName::parse("claude_code", "SK7QP2ZM9X4TVB8C".to_owned()).is_ok(),
            "RESIDUAL: a paste inside the per-run bound stays indistinguishable"
        );
    }

    /// The public constructor and the cascade path share ONE rule; a second
    /// copy would drift.
    #[test]
    fn cascade_path_and_public_constructor_agree_on_the_same_name() {
        let config = cascade(
            r#"
            [providers.openai]
            base_url = "https://api.openai.com/v1"
            auth_mode = "api_key"
            key_env_var = "OPENAI_API_KEY"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            "#,
        );
        let provider = ProviderRef::parse("openai").unwrap();
        let resolved = resolve_provider(&config, &provider).unwrap();

        assert_eq!(
            resolved.key_env_var.map(|name| name.value),
            Some(EnvVarName::parse("openai", "OPENAI_API_KEY".to_owned()).unwrap())
        );
    }

    #[test]
    fn invalid_provider_model_and_auth_text_never_survives_into_errors() {
        let provider_error = ProviderRef::parse("bad\nprovider").unwrap_err();
        let rendered = format!("{provider_error:?} {provider_error}");
        assert!(!rendered.contains("bad\nprovider"));

        let model_error = split_provider_model(Resolved {
            value: "openai/model\nsecret".to_owned(),
            provenance: Provenance::Default,
        })
        .unwrap_err();
        let rendered = format!("{model_error:?} {model_error}");
        assert!(!rendered.contains("model\nsecret"));

        let config = cascade(
            r#"
            [providers.openai]
            base_url = "https://api.openai.com/v1"
            auth_mode = "api_key\nsecret"
            "#,
        );
        let provider = ProviderRef::parse("openai").unwrap();
        let auth_error = resolve_provider(&config, &provider).unwrap_err();
        let rendered = format!("{auth_error:?} {auth_error}");
        assert!(!rendered.contains("api_key\nsecret"));
    }

    #[test]
    fn provider_fields_retain_independent_cascade_provenance() {
        let mut config = cascade(
            r#"
            [providers.openai]
            base_url = "https://default.example/v1"
            auth_mode = "api_key"
            key_env_var = "DEFAULT_KEY"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            "#,
        );
        config.push(Layer::from_typed_pairs(
            [
                (
                    "HYLLA_PROVIDERS__OPENAI__BASE_URL".to_owned(),
                    crate::PinnedLeaf::Str("https://override.example/v1".to_owned()),
                ),
                (
                    "HYLLA_PROVIDERS__OPENAI__KEY_ENV_VAR".to_owned(),
                    crate::PinnedLeaf::Str("OVERRIDE_KEY".to_owned()),
                ),
            ]
            .into_iter(),
        ));
        let provider = ProviderRef::parse("openai").unwrap();

        let got = resolve_provider(&config, &provider).unwrap();
        assert_eq!(got.base_url.value.as_str(), "https://override.example/v1");
        assert_eq!(got.base_url.value.as_url().scheme(), "https");
        assert_eq!(
            got.base_url.provenance,
            Provenance::Env("HYLLA_PROVIDERS__OPENAI__BASE_URL".to_owned())
        );
        assert_eq!(
            got.key_env_var.unwrap().provenance,
            Provenance::Env("HYLLA_PROVIDERS__OPENAI__KEY_ENV_VAR".to_owned())
        );
        assert_eq!(got.auth_mode.provenance, Provenance::Default);
    }

    /// Every outbound client has a timeout, and Hylla never picks the
    /// value. So an UNDECLARED timeout is a loud error that names the exact
    /// key an operator must add — never a compiled-in fallback.
    #[test]
    fn each_undeclared_timeout_key_fails_loud_naming_that_exact_key() {
        for missing in ["timeout_ms", "connect_timeout_ms"] {
            let declared = if missing == "timeout_ms" {
                "connect_timeout_ms = 5000"
            } else {
                "timeout_ms = 30000"
            };
            let config = cascade(&format!(
                r#"
                [providers.p]
                base_url = "https://example.test/v1"
                auth_mode = "none"
                {declared}
                "#,
            ));
            let provider = ProviderRef::parse("p").unwrap();

            let err = resolve_provider(&config, &provider).unwrap_err();
            assert!(
                matches!(&err, ConfigError::MissingKey(key) if key == &format!("providers.p.{missing}")),
                "undeclared `{missing}` must name its exact key, got: {err:?}"
            );
        }
    }

    /// `0` encodes "no timeout" in every HTTP client we target, so it must be
    /// unrepresentable rather than a silently unbounded request.
    #[test]
    fn zero_timeout_is_a_typed_deserialize_error_not_an_unbounded_request() {
        let config = cascade(
            r#"
            [providers.p]
            base_url = "https://example.test/v1"
            auth_mode = "none"
            timeout_ms = 0
            connect_timeout_ms = 5000
            "#,
        );
        let provider = ProviderRef::parse("p").unwrap();

        let err = resolve_provider(&config, &provider).unwrap_err();
        assert!(
            matches!(&err, ConfigError::Deserialize { key, .. } if key == "providers.p.timeout_ms"),
            "`timeout_ms = 0` must fail typed on its own key, got: {err:?}"
        );
    }

    /// The declared values survive resolution intact, each keeping its own
    /// layer provenance — an env override of ONE bound must not relabel the
    /// other as env-sourced.
    #[test]
    fn declared_timeouts_resolve_with_independent_provenance() {
        let mut config = cascade(
            r#"
            [providers.p]
            base_url = "https://example.test/v1"
            auth_mode = "none"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            "#,
        );
        config.push(Layer::from_typed_pairs(
            [(
                "HYLLA_PROVIDERS__P__TIMEOUT_MS".to_owned(),
                crate::PinnedLeaf::Inferred("90000".to_owned()),
            )]
            .into_iter(),
        ));
        let provider = ProviderRef::parse("p").unwrap();

        let got = resolve_provider(&config, &provider).unwrap();
        assert_eq!(got.timeout_ms.value.get(), 90_000);
        assert_eq!(
            got.timeout_ms.provenance,
            Provenance::Env("HYLLA_PROVIDERS__P__TIMEOUT_MS".to_owned())
        );
        assert_eq!(got.connect_timeout_ms.value.get(), 5_000);
        assert_eq!(got.connect_timeout_ms.provenance, Provenance::Default);
    }

    /// A structured-output constraint is the OPERATOR's, so it is carried
    /// verbatim and absence means the request sends none.
    #[test]
    fn a_declared_response_format_resolves_verbatim_and_absence_stays_absent() {
        let declared = cascade(
            r#"
            [providers.p]
            base_url = "https://example.test/v1"
            auth_mode = "none"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            response_format = "{\"type\":\"json_object\"}"
            "#,
        );
        let provider = ProviderRef::parse("p").unwrap();
        let got = resolve_provider(&declared, &provider).unwrap();
        assert_eq!(
            got.response_format.map(|r| r.value).as_deref(),
            Some(r#"{"type":"json_object"}"#)
        );

        let silent = cascade(
            r#"
            [providers.p]
            base_url = "https://example.test/v1"
            auth_mode = "none"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            "#,
        );
        assert!(
            resolve_provider(&silent, &provider)
                .unwrap()
                .response_format
                .is_none()
        );
    }

    #[test]
    fn combined_resolution_retains_full_model_entry_and_independent_provenance() {
        let mut config = cascade(
            r#"
            [models.embed_content]
            model = "openai/text-embedding-3-small"
            reasoning_effort = "high"
            max_input_tokens = 8192
            embedding_dim = 1536
            tokenizer = "cl100k_base"
            fallback_policy = "split"
            margin = 64

            [providers.openai]
            base_url = "https://api.openai.com/v1"
            auth_mode = "api_key"
            key_env_var = "OPENAI_API_KEY"
            timeout_ms = 30000
            connect_timeout_ms = 5000
            "#,
        );
        config.push(Layer::from_typed_pairs(
            [(
                "HYLLA_MODELS__EMBED_CONTENT__MODEL".to_owned(),
                crate::PinnedLeaf::Str("openai/text-embedding-3-large".to_owned()),
            )]
            .into_iter(),
        ));

        let got = resolve_provider_model(&config, "embed_content").unwrap();
        assert_eq!(got.model.model.value, "openai/text-embedding-3-large");
        assert_eq!(
            got.model.model.provenance,
            Provenance::Env("HYLLA_MODELS__EMBED_CONTENT__MODEL".to_owned())
        );
        assert_eq!(got.route.provenance, got.model.model.provenance);
        assert_eq!(got.route.provider.as_str(), "openai");
        assert_eq!(got.route.wire_model.as_str(), "text-embedding-3-large");
        assert_eq!(
            got.model.reasoning_effort.unwrap().value,
            crate::ReasoningEffort::High
        );
        assert_eq!(got.model.max_input_tokens.unwrap().value, 8192);
        assert_eq!(got.model.embedding_dim.unwrap().value.get(), 1536);
        assert_eq!(got.model.tokenizer.unwrap().value, "cl100k_base");
        assert_eq!(
            got.model.fallback_policy.unwrap().value,
            crate::FallbackPolicy::Split
        );
        assert_eq!(got.model.margin.unwrap().value, 64);
        assert_eq!(got.provider.base_url.provenance, Provenance::Default);
        assert_eq!(got.provider.auth_mode.provenance, Provenance::Default);
        assert_eq!(
            got.provider.key_env_var.unwrap().provenance,
            Provenance::Default
        );
    }
}
