//! The developer-notification sink: where Hylla pushes an alert when the
//! orchestrator asks the developer a question.
//!
//! Every value is DECLARED. The shipped definition says only `enabled = false`;
//! there is no compiled URL, sink kind, token or timeout. Enabled with anything
//! missing is a loud refusal, never a guess.
//!
//! Secrets stay in the environment: `token_env_var` is a variable NAME, read at
//! send time through [`crate::resolve_secret_from_env`].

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
/// Which wire format the sink speaks. Only `ntfy` today.
pub const NOTIFY_KIND_KEY: &str = "notify.kind";
/// The URL the alert is POSTed to.
pub const NOTIFY_URL_KEY: &str = "notify.url";
/// NAME of the env var holding an optional bearer token.
pub const NOTIFY_TOKEN_ENV_VAR_KEY: &str = "notify.token_env_var";
/// Whole-request bound, milliseconds.
pub const NOTIFY_TIMEOUT_MS_KEY: &str = "notify.timeout_ms";
/// Connection-establishment bound, milliseconds.
pub const NOTIFY_CONNECT_TIMEOUT_MS_KEY: &str = "notify.connect_timeout_ms";

/// Label handed to [`EnvVarName::parse`]; it names the declaration, never the value.
const TOKEN_DECLARED_BY: &str = "notify";

/// A wire format the notifier can speak.
///
/// A closed set on purpose: each kind is code (an APNs sink signs a JWT), so an
/// unknown name is refused rather than sent in some guessed shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyKind {
    /// ntfy's header publish format (<https://docs.ntfy.sh/publish>).
    Ntfy,
}

impl NotifyKind {
    fn parse(value: &str) -> Result<Self, ConfigError> {
        match value {
            "ntfy" => Ok(Self::Ntfy),
            other => Err(ConfigError::UnsupportedNotifyKind {
                value: other.to_owned(),
            }),
        }
    }
}

/// A declared, enabled sink.
///
/// Holds no secret: [`Self::token_env_var`] is a NAME only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifySink {
    /// Wire format.
    pub kind: Resolved<NotifyKind>,
    /// Absolute http(s) URL; for ntfy, the topic URL.
    pub url: Resolved<Url>,
    /// NAME of the env var holding a bearer token, when the sink needs one.
    pub token_env_var: Option<Resolved<EnvVarName>>,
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
    /// `notify.enabled = true` with a complete sink.
    Enabled(Box<NotifySink>),
}

/// Resolves the notification declaration from `cascade`.
///
/// Sink keys are read only when enabled, so a disabled install carries none.
///
/// # Errors
/// [`ConfigError::MissingKey`] when `notify.enabled` is undeclared (the shipped
/// definition was not folded in) or when enabled with no `url`, `kind`,
/// `timeout_ms` or `connect_timeout_ms`; [`ConfigError::InvalidNotifyUrl`],
/// [`ConfigError::UnsupportedNotifyKind`], [`ConfigError::InvalidCap`] for a zero
/// or negative timeout, and the [`EnvVarName`] refusal for a bad token name.
pub fn resolve_notify_config(cascade: &Cascade) -> Result<NotifyConfig, ConfigError> {
    let enabled: Resolved<bool> = cascade.resolve(NOTIFY_ENABLED_KEY)?;
    if !enabled.value {
        return Ok(NotifyConfig::Disabled);
    }

    let raw_url: Resolved<String> = cascade.resolve(NOTIFY_URL_KEY)?;
    let raw_kind: Resolved<String> = cascade.resolve(NOTIFY_KIND_KEY)?;
    let kind = NotifyKind::parse(&raw_kind.value)?;
    let url = parse_notify_url(kind, &raw_url.value)?;

    let token_env_var = cascade
        .resolve_optional::<String>(NOTIFY_TOKEN_ENV_VAR_KEY)?
        .map(|raw| {
            EnvVarName::parse(TOKEN_DECLARED_BY, raw.value).map(|name| Resolved {
                value: name,
                provenance: raw.provenance,
            })
        })
        .transpose()?;

    Ok(NotifyConfig::Enabled(Box::new(NotifySink {
        kind: Resolved {
            value: kind,
            provenance: raw_kind.provenance,
        },
        url: Resolved {
            value: url,
            provenance: raw_url.provenance,
        },
        token_env_var,
        timeout_ms: resolve_bound(cascade, NOTIFY_TIMEOUT_MS_KEY)?,
        connect_timeout_ms: resolve_bound(cascade, NOTIFY_CONNECT_TIMEOUT_MS_KEY)?,
    })))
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
/// credential can hide in the URL (ntfy accepts `?auth=`) — plus a topic path
/// for ntfy, whose header format POSTs to the topic itself.
fn parse_notify_url(kind: NotifyKind, value: &str) -> Result<Url, ConfigError> {
    let label = ProviderRef::parse(TOKEN_DECLARED_BY)?;
    let url = parse_base_url(&label, value)
        .map_err(|_| ConfigError::InvalidNotifyUrl {
            reason: "expected an absolute http(s) URL with no userinfo, query, fragment or whitespace; put a token in the env var `notify.token_env_var` names",
        })?
        .as_url()
        .clone();
    match kind {
        NotifyKind::Ntfy if url.path().trim_matches('/').is_empty() => {
            Err(ConfigError::InvalidNotifyUrl {
                reason: "an ntfy URL must end in a topic path, e.g. `/hylla-questions`",
            })
        }
        NotifyKind::Ntfy => Ok(url),
    }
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
    fn a_full_declaration_resolves_every_field() {
        let sink = enabled_sink(ENABLED);
        assert_eq!(sink.kind.value, NotifyKind::Ntfy);
        assert_eq!(
            sink.url.value.as_str(),
            "https://ntfy.example/hylla-questions"
        );
        assert_eq!(
            sink.token_env_var.as_ref().map(|t| t.value.as_str()),
            Some("NTFY_TOKEN")
        );
        assert_eq!(sink.timeout_ms.value.get(), 5000);
        assert_eq!(sink.connect_timeout_ms.value.get(), 2000);
        assert_eq!(sink.url.provenance, Provenance::Default);
    }

    #[test]
    fn the_token_name_is_optional() {
        let sink = enabled_sink(&ENABLED.replace("token_env_var = \"NTFY_TOKEN\"\n", ""));
        assert!(sink.token_env_var.is_none());
    }

    #[test]
    fn enabled_with_no_url_is_a_missing_key() {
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
        let c = over(&ENABLED.replace("\"ntfy\"", "\"apns\""));
        let err = resolve_notify_config(&c).unwrap_err();
        assert!(matches!(err, ConfigError::UnsupportedNotifyKind { value } if value == "apns"));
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
        assert!(matches!(err, ConfigError::InvalidProviderKeyEnvVar { .. }));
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
            sink.url.provenance,
            Provenance::Env("HYLLA_NOTIFY__URL".to_owned())
        );
    }
}
