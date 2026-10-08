//! The developer-notification sinks: where Hylla pushes an alert when the
//! orchestrator asks the developer a question.
//!
//! Every value is DECLARED. The shipped definition says only `enabled = false`;
//! there is no compiled URL, sink kind, token, topic or timeout. Enabled with
//! anything missing is a loud refusal, never a guess.
//!
//! `notify.kind` names one sink or several, comma-separated (`"ntfy,apns"`);
//! every notice goes to each declared sink.
//!
//! Secrets stay in the environment: every `*_env_var` field is a variable NAME,
//! read at send time through [`crate::resolve_secret_from_env`].

use std::num::NonZeroU64;

use url::Url;

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;
use crate::providers::{EnvVarName, ProviderRef, parse_base_url};

/// The shipped definition: notification is off until an operator turns it on.
pub const NOTIFY_DEFAULTS_TOML: &str = "\
[notify]
enabled = false
";

/// `true` sends an alert per question; `false` sends nothing.
pub const NOTIFY_ENABLED_KEY: &str = "notify.enabled";
/// Which sinks a notice goes to: `apns`, `ntfy` (deprecated), or both
/// comma-separated.
pub const NOTIFY_KIND_KEY: &str = "notify.kind";
/// The URL an ntfy alert is POSTed to.
pub const NOTIFY_URL_KEY: &str = "notify.url";
/// NAME of the env var holding an optional ntfy bearer token.
pub const NOTIFY_TOKEN_ENV_VAR_KEY: &str = "notify.token_env_var";
/// Whole-request bound, milliseconds.
pub const NOTIFY_TIMEOUT_MS_KEY: &str = "notify.timeout_ms";
/// Connection-establishment bound, milliseconds.
pub const NOTIFY_CONNECT_TIMEOUT_MS_KEY: &str = "notify.connect_timeout_ms";
/// The APNs topic for a phone whose registration names none: the phone app's
/// bundle id. A phone that names its own is sent under that.
pub const NOTIFY_APNS_TOPIC_KEY: &str = "notify.apns_topic";
/// NAME of the env var holding the Apple developer team id (the token's `iss`).
pub const NOTIFY_APNS_TEAM_ID_ENV_VAR_KEY: &str = "notify.apns_team_id_env_var";
/// NAME of the env var holding the APNs signing key's id (the token's `kid`).
pub const NOTIFY_APNS_KEY_ID_ENV_VAR_KEY: &str = "notify.apns_key_id_env_var";
/// NAME of the env var holding the path of the APNs `.p8` signing key.
pub const NOTIFY_APNS_KEY_PATH_ENV_VAR_KEY: &str = "notify.apns_key_path_env_var";

/// Logged once at startup while ntfy is declared, so nobody adopts it anew.
pub const NTFY_DEPRECATED_WARNING: &str = "notify.kind `ntfy` is deprecated: Apple push (`apns`) \
     replaces it, and ntfy is removed once Apple push is proven on the phone";

/// Label handed to [`EnvVarName::parse`]; it names the declaration, never the value.
const TOKEN_DECLARED_BY: &str = "notify";

/// A wire format the notifier can speak.
///
/// A closed set on purpose: each kind is code (an APNs sink signs a JWT), so an
/// unknown name is refused rather than sent in some guessed shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyKind {
    /// ntfy's header publish format (<https://docs.ntfy.sh/publish>).
    #[deprecated(note = "ntfy is deprecated (DL-549): declare `apns`; ntfy goes once \
                         Apple push is proven on the phone")]
    Ntfy,
    /// Apple's push service, token-based (HTTP/2, ES256 provider token).
    Apns,
}

impl NotifyKind {
    // WHY allow: the parser is where a declared ntfy enters; removal deletes this arm (DL-549).
    #[allow(deprecated)]
    fn parse(value: &str) -> Result<Self, ConfigError> {
        match value {
            "ntfy" => Ok(Self::Ntfy),
            "apns" => Ok(Self::Apns),
            other => Err(ConfigError::UnsupportedNotifyKind {
                value: other.to_owned(),
            }),
        }
    }

    /// Every kind in `value`, comma-separated, each once.
    fn parse_list(value: &str) -> Result<Vec<Self>, ConfigError> {
        let mut kinds = Vec::new();
        for entry in value.split(',') {
            let kind = Self::parse(entry.trim())?;
            if kinds.contains(&kind) {
                return Err(ConfigError::DuplicateNotifyKind {
                    value: entry.trim().to_owned(),
                });
            }
            kinds.push(kind);
        }
        Ok(kinds)
    }
}

/// The ntfy sink's own fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NtfySink {
    /// Absolute http(s) topic URL.
    pub url: Resolved<Url>,
    /// NAME of the env var holding a bearer token, when the server needs one.
    pub token_env_var: Option<Resolved<EnvVarName>>,
}

/// The APNs sink's own fields. Every one is a topic or a NAME: the team id, key
/// id and key path are read from the environment at send time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApnsSink {
    /// The phone app's bundle id, for a phone whose registration names none.
    pub topic: Resolved<String>,
    /// NAME of the env var holding the team id.
    pub team_id_env_var: Resolved<EnvVarName>,
    /// NAME of the env var holding the key id.
    pub key_id_env_var: Resolved<EnvVarName>,
    /// NAME of the env var holding the `.p8` key's path.
    pub key_path_env_var: Resolved<EnvVarName>,
}

/// The declared, enabled sinks. At least one of `ntfy` and `apns` is `Some`.
///
/// Holds no secret: every env field is a NAME only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifySink {
    /// Present when `notify.kind` lists `ntfy`.
    pub ntfy: Option<NtfySink>,
    /// Present when `notify.kind` lists `apns`.
    pub apns: Option<ApnsSink>,
    /// Whole-request bound. `NonZeroU64`: zero would mean "unbounded".
    pub timeout_ms: Resolved<NonZeroU64>,
    /// Connect bound, same contract.
    pub connect_timeout_ms: Resolved<NonZeroU64>,
}

/// The resolved notification declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyConfig {
    /// `notify.enabled = false`: no request is ever made.
    Disabled,
    /// `notify.enabled = true` with complete sinks.
    Enabled(Box<NotifySink>),
}

impl NotifyConfig {
    /// Whether the deprecated ntfy sink is declared, so a host can warn once.
    #[must_use]
    pub fn declares_ntfy(&self) -> bool {
        matches!(self, Self::Enabled(sink) if sink.ntfy.is_some())
    }
}

/// Resolves the notification declaration from `cascade`.
///
/// Sink keys are read only when enabled, and each kind's own keys only when
/// that kind is declared, so a disabled install carries none.
///
/// # Errors
/// [`ConfigError::MissingKey`] when `notify.enabled` is undeclared (the shipped
/// definition was not folded in) or when enabled with no `kind`, `timeout_ms`,
/// `connect_timeout_ms`, or a declared kind's own required keys;
/// [`ConfigError::UnsupportedNotifyKind`], [`ConfigError::DuplicateNotifyKind`],
/// [`ConfigError::InvalidNotifyUrl`], [`ConfigError::InvalidApnsTopic`],
/// [`ConfigError::InvalidCap`] for a zero or negative timeout, and
/// [`ConfigError::InvalidNotifyEnvVar`] naming the field for anything that is
/// not a declarable variable name.
pub fn resolve_notify_config(cascade: &Cascade) -> Result<NotifyConfig, ConfigError> {
    let enabled: Resolved<bool> = cascade.resolve(NOTIFY_ENABLED_KEY)?;
    if !enabled.value {
        return Ok(NotifyConfig::Disabled);
    }

    let raw_kind: Resolved<String> = cascade.resolve(NOTIFY_KIND_KEY)?;
    let mut sink = NotifySink {
        ntfy: None,
        apns: None,
        timeout_ms: resolve_bound(cascade, NOTIFY_TIMEOUT_MS_KEY)?,
        connect_timeout_ms: resolve_bound(cascade, NOTIFY_CONNECT_TIMEOUT_MS_KEY)?,
    };
    for kind in NotifyKind::parse_list(&raw_kind.value)? {
        // WHY allow: the ntfy arm stays until its removal gate (DL-549).
        #[allow(deprecated)]
        match kind {
            NotifyKind::Ntfy => sink.ntfy = Some(resolve_ntfy(cascade)?),
            NotifyKind::Apns => sink.apns = Some(resolve_apns(cascade)?),
        }
    }
    Ok(NotifyConfig::Enabled(Box::new(sink)))
}

fn resolve_ntfy(cascade: &Cascade) -> Result<NtfySink, ConfigError> {
    let raw_url: Resolved<String> = cascade.resolve(NOTIFY_URL_KEY)?;
    let url = parse_ntfy_url(&raw_url.value)?;
    let token_env_var = cascade
        .resolve_optional::<String>(NOTIFY_TOKEN_ENV_VAR_KEY)?
        .map(|raw| env_name(NOTIFY_TOKEN_ENV_VAR_KEY, raw))
        .transpose()?;
    Ok(NtfySink {
        url: Resolved {
            value: url,
            provenance: raw_url.provenance,
        },
        token_env_var,
    })
}

fn resolve_apns(cascade: &Cascade) -> Result<ApnsSink, ConfigError> {
    let topic: Resolved<String> = cascade.resolve(NOTIFY_APNS_TOPIC_KEY)?;
    if !is_bundle_id(&topic.value) {
        return Err(ConfigError::InvalidApnsTopic);
    }
    let name = |key: &str| -> Result<Resolved<EnvVarName>, ConfigError> {
        env_name(key, cascade.resolve::<String>(key)?)
    };
    Ok(ApnsSink {
        topic,
        team_id_env_var: name(NOTIFY_APNS_TEAM_ID_ENV_VAR_KEY)?,
        key_id_env_var: name(NOTIFY_APNS_KEY_ID_ENV_VAR_KEY)?,
        key_path_env_var: name(NOTIFY_APNS_KEY_PATH_ENV_VAR_KEY)?,
    })
}

/// The variable name `key` declares, or a refusal naming `key` and never the
/// declared text, which may be a pasted value.
fn env_name(key: &str, raw: Resolved<String>) -> Result<Resolved<EnvVarName>, ConfigError> {
    match EnvVarName::parse(TOKEN_DECLARED_BY, raw.value) {
        Ok(name) => Ok(Resolved {
            value: name,
            provenance: raw.provenance,
        }),
        Err(ConfigError::InvalidProviderKeyEnvVar { reason, .. }) => {
            Err(ConfigError::InvalidNotifyEnvVar {
                key: key.to_owned(),
                reason,
            })
        }
        Err(other) => Err(other),
    }
}

/// A bundle id: dot-separated runs of ASCII letters, digits and `-`. Anything
/// else would ride an HTTP header, so it is refused rather than escaped. One
/// rule for the declared topic and every phone's own.
#[must_use]
pub fn is_bundle_id(value: &str) -> bool {
    !value.is_empty()
        && value.split('.').all(|part| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// A timeout read as `i64` first so zero or negative is a keyed refusal, never
/// a generic deserialize error and never "unbounded".
fn resolve_bound(cascade: &Cascade, key: &str) -> Result<Resolved<NonZeroU64>, ConfigError> {
    let raw: Resolved<i64> = cascade.resolve(key)?;
    let value = u64::try_from(raw.value)
        .ok()
        .and_then(NonZeroU64::new)
        .ok_or_else(|| ConfigError::InvalidCap {
            key: key.to_owned(),
            value: raw.value,
        })?;
    Ok(Resolved {
        value,
        provenance: raw.provenance,
    })
}

/// Same shape rule as a provider endpoint — no userinfo or query, so no
/// credential can hide in the URL (ntfy accepts `?auth=`) — plus a topic path,
/// since ntfy's header format POSTs to the topic itself.
fn parse_ntfy_url(value: &str) -> Result<Url, ConfigError> {
    let label = ProviderRef::parse(TOKEN_DECLARED_BY)?;
    let url = parse_base_url(&label, value)
        .map_err(|_| ConfigError::InvalidNotifyUrl {
            reason: "expected an absolute http(s) URL with no userinfo, query, fragment or whitespace; put a token in the env var `notify.token_env_var` names",
        })?
        .as_url()
        .clone();
    if url.path().trim_matches('/').is_empty() {
        return Err(ConfigError::InvalidNotifyUrl {
            reason: "an ntfy URL must end in a topic path, e.g. `/hylla-questions`",
        });
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    const ENABLED: &str = "\
[notify]
enabled = true
kind = \"ntfy\"
url = \"https://ntfy.example/hylla-questions\"
token_env_var = \"NTFY_TOKEN\"
timeout_ms = 5000
connect_timeout_ms = 2000
";

    const APNS: &str = "\
[notify]
enabled = true
kind = \"apns\"
apns_topic = \"io.hylla.mobile\"
apns_team_id_env_var = \"APPLE_DEVELOPMENT_TEAM\"
apns_key_id_env_var = \"APNS_KEY_ID\"
apns_key_path_env_var = \"APNS_KEY_PATH\"
timeout_ms = 5000
connect_timeout_ms = 2000
";

    fn over(defs: &str) -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(defs).expect("valid toml"));
        c
    }

    fn enabled_sink(defs: &str) -> NotifySink {
        match resolve_notify_config(&over(defs)).expect("resolves") {
            NotifyConfig::Enabled(sink) => *sink,
            NotifyConfig::Disabled => panic!("declared enabled, resolved disabled"),
        }
    }

    fn ntfy(sink: &NotifySink) -> &NtfySink {
        sink.ntfy.as_ref().expect("ntfy declared")
    }

    #[test]
    fn the_shipped_definition_is_disabled() {
        assert_eq!(
            resolve_notify_config(&over(NOTIFY_DEFAULTS_TOML)).unwrap(),
            NotifyConfig::Disabled
        );
    }

    #[test]
    fn disabled_reads_no_sink_key() {
        let c = over("[notify]\nenabled = false\nurl = \"not a url\"\ntimeout_ms = 0\n");
        assert_eq!(resolve_notify_config(&c).unwrap(), NotifyConfig::Disabled);
    }

    #[test]
    fn an_undeclared_enabled_flag_is_a_missing_key() {
        let err = resolve_notify_config(&Cascade::new()).unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(k) if k == NOTIFY_ENABLED_KEY));
    }

    #[test]
    fn a_full_ntfy_declaration_resolves_every_field() {
        let sink = enabled_sink(ENABLED);
        assert!(sink.apns.is_none());
        assert_eq!(
            ntfy(&sink).url.value.as_str(),
            "https://ntfy.example/hylla-questions"
        );
        assert_eq!(
            ntfy(&sink).token_env_var.as_ref().map(|t| t.value.as_str()),
            Some("NTFY_TOKEN")
        );
        assert_eq!(sink.timeout_ms.value.get(), 5000);
        assert_eq!(sink.connect_timeout_ms.value.get(), 2000);
        assert_eq!(ntfy(&sink).url.provenance, Provenance::Default);
        assert!(NotifyConfig::Enabled(Box::new(sink)).declares_ntfy());
    }

    #[test]
    fn a_full_apns_declaration_resolves_every_field_and_reads_no_ntfy_key() {
        let sink = enabled_sink(APNS);
        let apns = sink.apns.as_ref().expect("apns declared");
        assert_eq!(
            (
                sink.ntfy.is_none(),
                apns.topic.value.as_str(),
                apns.team_id_env_var.value.as_str(),
                apns.key_id_env_var.value.as_str(),
                apns.key_path_env_var.value.as_str(),
            ),
            (
                true,
                "io.hylla.mobile",
                "APPLE_DEVELOPMENT_TEAM",
                "APNS_KEY_ID",
                "APNS_KEY_PATH"
            )
        );
        assert!(!NotifyConfig::Enabled(Box::new(sink)).declares_ntfy());
    }

    #[test]
    fn both_kinds_declare_both_sinks_in_either_order() {
        let ntfy_keys = "url = \"https://ntfy.example/t\"\n";
        for kinds in ["ntfy,apns", "apns, ntfy"] {
            let sink = enabled_sink(&format!(
                "{}{ntfy_keys}",
                APNS.replace("kind = \"apns\"", &format!("kind = \"{kinds}\""))
            ));
            assert!(sink.ntfy.is_some() && sink.apns.is_some(), "{kinds}");
        }
    }

    #[test]
    fn a_kind_listed_twice_or_an_empty_entry_is_refused() {
        let twice = APNS.replace("kind = \"apns\"", "kind = \"apns,apns\"");
        assert!(matches!(
            resolve_notify_config(&over(&twice)).unwrap_err(),
            ConfigError::DuplicateNotifyKind { value } if value == "apns"
        ));
        let empty = APNS.replace("kind = \"apns\"", "kind = \"apns,\"");
        assert!(matches!(
            resolve_notify_config(&over(&empty)).unwrap_err(),
            ConfigError::UnsupportedNotifyKind { value } if value.is_empty()
        ));
    }

    #[test]
    fn apns_with_a_missing_key_names_it() {
        for key in [
            NOTIFY_APNS_TOPIC_KEY,
            NOTIFY_APNS_TEAM_ID_ENV_VAR_KEY,
            NOTIFY_APNS_KEY_ID_ENV_VAR_KEY,
            NOTIFY_APNS_KEY_PATH_ENV_VAR_KEY,
        ] {
            let field = key.trim_start_matches("notify.");
            let defs: String = APNS
                .lines()
                .filter(|l| !l.starts_with(&format!("{field} =")))
                .map(|l| format!("{l}\n"))
                .collect();
            let err = resolve_notify_config(&over(&defs)).unwrap_err();
            assert!(
                matches!(&err, ConfigError::MissingKey(k) if k == key),
                "{key}: {err}"
            );
        }
    }

    #[test]
    fn an_apns_topic_that_is_not_a_bundle_id_is_refused() {
        for bad in [
            "",
            "io..hylla",
            ".io.hylla",
            "io.hylla mobile",
            "io/hylla",
            "io.hylla\r",
        ] {
            let c = over(&APNS.replace("io.hylla.mobile", &bad.escape_default().to_string()));
            let err = resolve_notify_config(&c).unwrap_err();
            assert!(
                matches!(err, ConfigError::InvalidApnsTopic),
                "{bad:?}: {err}"
            );
        }
    }

    /// Each `*_env_var` field, the name `APNS` declares in it, and the key the
    /// refusal must name.
    const ENV_FIELDS: [(&str, &str); 3] = [
        ("APPLE_DEVELOPMENT_TEAM", NOTIFY_APNS_TEAM_ID_ENV_VAR_KEY),
        ("APNS_KEY_ID", NOTIFY_APNS_KEY_ID_ENV_VAR_KEY),
        ("APNS_KEY_PATH", NOTIFY_APNS_KEY_PATH_ENV_VAR_KEY),
    ];

    /// `APNS` with `field`'s declared name replaced by `name`. Each name is
    /// matched with its quotes, so `APNS_KEY_ID` never hits `HYLLA_APNS_KEY_ID`.
    fn apns_declaring(declared: &str, name: &str) -> String {
        apns_declaring_in(APNS, declared, name)
    }

    /// `defs` with `declared` replaced by `name`, matched with its quotes.
    fn apns_declaring_in(defs: &str, declared: &str, name: &str) -> String {
        defs.replace(&format!("\"{declared}\""), &format!("\"{name}\""))
    }

    /// The developer's own variables are declared as they are (DL-588): the
    /// shipped declaration for this host names `HYLLA_APNS_KEY_ID` and
    /// `HYLLA_APNS_KEY_PATH`.
    #[test]
    fn a_hylla_prefixed_name_is_accepted_in_every_name_field() {
        let mut defs = APNS.to_owned();
        for (declared, _) in ENV_FIELDS {
            defs = apns_declaring_in(&defs, declared, &format!("HYLLA_{declared}"));
        }
        let sink = enabled_sink(&defs);
        let apns = sink.apns.as_ref().expect("apns declared");
        assert_eq!(
            [
                apns.team_id_env_var.value.as_str(),
                apns.key_id_env_var.value.as_str(),
                apns.key_path_env_var.value.as_str(),
            ],
            [
                "HYLLA_APPLE_DEVELOPMENT_TEAM",
                "HYLLA_APNS_KEY_ID",
                "HYLLA_APNS_KEY_PATH"
            ]
        );
        let ntfy_sink = enabled_sink(&ENABLED.replace("\"NTFY_TOKEN\"", "\"HYLLA_NTFY_TOKEN\""));
        assert_eq!(
            ntfy(&ntfy_sink)
                .token_env_var
                .as_ref()
                .map(|t| t.value.as_str()),
            Some("HYLLA_NTFY_TOKEN")
        );
    }

    /// Hylla's own listed names stay refused, in every field, naming the field.
    #[test]
    fn a_reserved_name_is_refused_naming_its_field() {
        for (declared, key) in ENV_FIELDS {
            let err = resolve_notify_config(&over(&apns_declaring(declared, crate::DATA_DIR_VAR)))
                .unwrap_err();
            assert!(
                matches!(
                    &err,
                    ConfigError::InvalidNotifyEnvVar {
                        key: k,
                        reason: crate::EnvVarNameRefusal::ReservedName(n),
                    } if k == key && *n == crate::DATA_DIR_VAR
                ),
                "{key}: {err:?}"
            );
            assert!(
                err.to_string().starts_with(&format!("`{key}` is `")),
                "{err}"
            );
        }
    }

    #[test]
    fn a_pasted_value_in_any_apns_name_field_is_refused_naming_the_field_never_the_value() {
        for (declared, key) in ENV_FIELDS {
            for pasted in [
                "MIGTAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBHkwdwIBAQQg",
                "HYLLA_MIGTAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBHkwdwIBAQQg",
            ] {
                let err =
                    resolve_notify_config(&over(&apns_declaring(declared, pasted))).unwrap_err();
                assert!(
                    matches!(&err, ConfigError::InvalidNotifyEnvVar { key: k, .. } if k == key),
                    "{key} {pasted}: {err:?}"
                );
                let shown = format!("{err} {err:?}");
                assert!(shown.contains(key), "{shown}");
                assert!(!shown.contains("MIGTAgEA"), "{shown}");
            }
        }
    }

    #[test]
    fn the_token_name_is_optional() {
        let sink = enabled_sink(&ENABLED.replace("token_env_var = \"NTFY_TOKEN\"\n", ""));
        assert!(ntfy(&sink).token_env_var.is_none());
    }

    #[test]
    fn enabled_ntfy_with_no_url_is_a_missing_key() {
        let c = over(&ENABLED.replace("url = \"https://ntfy.example/hylla-questions\"\n", ""));
        let err = resolve_notify_config(&c).unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(k) if k == NOTIFY_URL_KEY));
    }

    #[test]
    fn enabled_with_no_kind_is_a_missing_key() {
        let c = over(&ENABLED.replace("kind = \"ntfy\"\n", ""));
        let err = resolve_notify_config(&c).unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(k) if k == NOTIFY_KIND_KEY));
    }

    #[test]
    fn enabled_with_no_timeout_is_a_missing_key() {
        let c = over(&ENABLED.replace("timeout_ms = 5000\n", ""));
        let err = resolve_notify_config(&c).unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(k) if k == NOTIFY_TIMEOUT_MS_KEY));
    }

    #[test]
    fn enabled_with_no_connect_timeout_is_a_missing_key() {
        let c = over(&ENABLED.replace("connect_timeout_ms = 2000\n", ""));
        let err = resolve_notify_config(&c).unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(k) if k == NOTIFY_CONNECT_TIMEOUT_MS_KEY));
    }

    #[test]
    fn a_zero_or_negative_timeout_is_refused_never_unbounded() {
        for bad in ["0", "-1"] {
            let c = over(&ENABLED.replace("timeout_ms = 5000", &format!("timeout_ms = {bad}")));
            let err = resolve_notify_config(&c).unwrap_err();
            assert!(
                matches!(err, ConfigError::InvalidCap { ref key, .. } if key == NOTIFY_TIMEOUT_MS_KEY),
                "{bad}: {err}"
            );
        }
    }

    #[test]
    fn an_unknown_kind_is_refused() {
        let c = over(&ENABLED.replace("\"ntfy\"", "\"pushover\""));
        let err = resolve_notify_config(&c).unwrap_err();
        assert!(matches!(err, ConfigError::UnsupportedNotifyKind { value } if value == "pushover"));
    }

    #[test]
    fn a_url_carrying_a_credential_or_no_topic_is_refused() {
        for bad in [
            "https://user:pw@ntfy.example/topic",
            "https://ntfy.example/topic?auth=abc",
            "https://ntfy.example/",
            "https://ntfy.example",
            "ftp://ntfy.example/topic",
            "not a url",
        ] {
            let c = over(&ENABLED.replace("https://ntfy.example/hylla-questions", bad));
            let err = resolve_notify_config(&c).unwrap_err();
            assert!(
                matches!(err, ConfigError::InvalidNotifyUrl { .. }),
                "{bad}: {err}"
            );
            assert!(!err.to_string().contains(bad), "the URL is never rendered");
        }
    }

    #[test]
    fn a_pasted_token_in_the_name_field_is_refused_without_echo() {
        let pasted = "tk_AgQdq7mVBoFD37zQVN29RhuMzNIz2";
        let c = over(&ENABLED.replace("NTFY_TOKEN", pasted));
        let err = resolve_notify_config(&c).unwrap_err();
        assert!(matches!(
            &err,
            ConfigError::InvalidNotifyEnvVar { key, .. } if key == NOTIFY_TOKEN_ENV_VAR_KEY
        ));
        assert!(!format!("{err:?}").contains(pasted));
    }

    #[test]
    fn env_declares_the_sink_over_the_shipped_definition() {
        let mut c = over(NOTIFY_DEFAULTS_TOML);
        c.push(Layer::from_pairs(
            [
                ("HYLLA_NOTIFY__ENABLED", "true"),
                ("HYLLA_NOTIFY__KIND", "ntfy"),
                ("HYLLA_NOTIFY__URL", "http://127.0.0.1:8080/q"),
                ("HYLLA_NOTIFY__TIMEOUT_MS", "3000"),
                ("HYLLA_NOTIFY__CONNECT_TIMEOUT_MS", "1000"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        let NotifyConfig::Enabled(sink) = resolve_notify_config(&c).unwrap() else {
            panic!("env enabled it");
        };
        assert_eq!(sink.timeout_ms.value.get(), 3000);
        assert_eq!(
            ntfy(&sink).url.provenance,
            Provenance::Env("HYLLA_NOTIFY__URL".to_owned())
        );
    }
}
