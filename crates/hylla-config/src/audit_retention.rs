//! How long `audit.db` keeps an agent run, with its tool calls and contributions, a workflow
//! audit report and a stored model call.
//!
//! The window is a declaration: the shipped definition below, overridden by an `audit`
//! settings.db row. It is a whole number of days, or the word `"forever"`, which keeps
//! everything. The core's retention pass reads it at start and once a day. Zero, a negative
//! number, any other word or a value that is not a whole number is refused by name, never read
//! as "keep nothing".

use std::fmt;
use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// The `settings.db` row key holding the audit retention.
pub const AUDIT_ROW: &str = "audit";

/// Cascade key of the retention window, in whole days or `"forever"`.
pub const AUDIT_RETENTION_DAYS_KEY: &str = "audit.retention_days";

/// The shipped window. The row's shipped JSON
/// ([`crate::AUDIT_RETENTION_SHIPPED_JSON`]) repeats it, held equal by test.
pub const AUDIT_RETENTION_DEFAULTS_TOML: &str = "\
[audit]
retention_days = 7
";

/// The declared window as it is written: a whole number of days or the word `"forever"`. The
/// number is signed so a zero or a negative value reaches
/// [`resolve_audit_retention_days`] and is refused there by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AuditRetentionValue {
    /// A number of days.
    Days(i64),
    /// The word `"forever"`.
    Word(AuditRetentionWord),
}

/// The one word the window takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuditRetentionWord {
    /// Keep everything.
    #[serde(rename = "forever")]
    Forever,
}

/// The declared window, checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditRetentionDays {
    /// Keep a record this many whole days.
    Days(NonZeroU64),
    /// Keep every record.
    Forever,
}

impl fmt::Display for AuditRetentionDays {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Days(days) => write!(f, "{days}"),
            Self::Forever => f.write_str("forever"),
        }
    }
}

/// The declared window, with the layer that set it.
///
/// # Errors
/// [`ConfigError::MissingKey`] when undeclared; [`ConfigError::InvalidCap`] for a number below
/// 1; [`ConfigError::Deserialize`] for a value that is neither a whole number nor the word
/// `"forever"`.
pub fn resolve_audit_retention_days(
    cascade: &Cascade,
) -> Result<Resolved<AuditRetentionDays>, ConfigError> {
    let raw = cascade.resolve::<AuditRetentionValue>(AUDIT_RETENTION_DAYS_KEY)?;
    let value = match raw.value {
        AuditRetentionValue::Word(AuditRetentionWord::Forever) => AuditRetentionDays::Forever,
        AuditRetentionValue::Days(days) => u64::try_from(days)
            .ok()
            .and_then(NonZeroU64::new)
            .map(AuditRetentionDays::Days)
            .ok_or_else(|| ConfigError::InvalidCap {
                key: AUDIT_RETENTION_DAYS_KEY.to_owned(),
                value: days,
            })?,
    };
    Ok(Resolved {
        value,
        provenance: raw.provenance,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn cascade(toml: &str) -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(toml).expect("valid toml"));
        c
    }

    fn shipped_under_rows(rows: Vec<(String, serde_json::Value)>) -> Cascade {
        let mut c = Cascade::new();
        crate::push_shipped_defaults(&mut c).expect("shipped");
        c.push(crate::settings_row_layer(rows).expect("rows project"));
        c
    }

    fn days(n: u64) -> AuditRetentionDays {
        AuditRetentionDays::Days(NonZeroU64::new(n).expect("not zero"))
    }

    #[test]
    fn the_shipped_window_is_seven_days_by_default() {
        let got = resolve_audit_retention_days(&cascade(AUDIT_RETENTION_DEFAULTS_TOML)).unwrap();
        assert_eq!(got.value, days(7));
        assert_eq!(got.provenance, Provenance::Default);
    }

    /// The cascade's own rule, as `hylla settings get audit` shows it. The core's retention pass
    /// pushes no environment layer, so this value never reaches its pass.
    #[test]
    fn an_env_layer_in_a_cascade_overrides_the_shipped_window_and_is_attributed() {
        let mut c = cascade(AUDIT_RETENTION_DEFAULTS_TOML);
        c.push(Layer::from_pairs(std::iter::once((
            "HYLLA_AUDIT__RETENTION_DAYS".to_owned(),
            "30".to_owned(),
        ))));
        let got = resolve_audit_retention_days(&c).unwrap();
        assert_eq!(got.value, days(30));
        assert_eq!(
            got.provenance,
            Provenance::Env("HYLLA_AUDIT__RETENTION_DAYS".to_owned())
        );
    }

    /// A store that never wrote an `audit` row reads the shipped window; a store that did
    /// reads its own, named by the row, a number of days or the word.
    #[test]
    fn a_store_reads_its_audit_row_or_else_the_shipped_seven() {
        let other = (
            "ingest.split".to_owned(),
            serde_json::json!({"max_chars": 900}),
        );
        let row = |value: serde_json::Value| {
            (
                AUDIT_ROW.to_owned(),
                serde_json::json!({ "retention_days": value }),
            )
        };
        for (case, rows, want, provenance) in [
            ("no rows", vec![], days(7), Provenance::Default),
            (
                "no audit row",
                vec![other.clone()],
                days(7),
                Provenance::Default,
            ),
            (
                "an audit row of 30",
                vec![other.clone(), row(serde_json::json!(30))],
                days(30),
                Provenance::Settings(AUDIT_ROW.into()),
            ),
            (
                "an audit row of forever",
                vec![other, row(serde_json::json!("forever"))],
                AuditRetentionDays::Forever,
                Provenance::Settings(AUDIT_ROW.into()),
            ),
        ] {
            let got = resolve_audit_retention_days(&shipped_under_rows(rows)).unwrap();
            assert_eq!((got.value, got.provenance), (want, provenance), "{case}");
        }
    }

    #[test]
    fn the_word_forever_keeps_everything_and_says_so() {
        let got = resolve_audit_retention_days(&cascade("[audit]\nretention_days = \"forever\"\n"))
            .unwrap();
        assert_eq!(got.value, AuditRetentionDays::Forever);
        assert_eq!(got.value.to_string(), "forever");
        assert_eq!(days(7).to_string(), "7");
    }

    #[test]
    fn an_undeclared_window_is_a_missing_key() {
        let err = resolve_audit_retention_days(&cascade("")).unwrap_err();
        assert!(
            matches!(&err, ConfigError::MissingKey(k) if k == AUDIT_RETENTION_DAYS_KEY),
            "{err:?}"
        );
    }

    #[test]
    fn a_window_below_one_day_is_refused_by_name() {
        for bad in [0, -1] {
            let err = resolve_audit_retention_days(&cascade(&format!(
                "[audit]\nretention_days = {bad}\n"
            )))
            .unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidCap { key, value } if key == AUDIT_RETENTION_DAYS_KEY && *value == bad),
                "{bad}: {err:?}"
            );
        }
    }

    #[test]
    fn a_window_that_is_neither_a_whole_number_nor_forever_is_a_loud_deserialize_error() {
        for bad in [
            "1.5",
            "\"seven\"",
            "\"Forever\"",
            "\"forever \"",
            "\"\"",
            "true",
        ] {
            let err = resolve_audit_retention_days(&cascade(&format!(
                "[audit]\nretention_days = {bad}\n"
            )))
            .unwrap_err();
            assert!(
                matches!(&err, ConfigError::Deserialize { key, .. } if key == AUDIT_RETENTION_DAYS_KEY),
                "{bad}: {err:?}"
            );
        }
    }

    #[test]
    fn the_definition_asset_holds_the_only_number_of_this_file() {
        let src = include_str!("audit_retention.rs");
        let prod = src.split("#[cfg(test)]").next().unwrap();
        let rust_only = prod.replace(AUDIT_RETENTION_DEFAULTS_TOML, "");
        assert!(!rust_only.contains("= 7"), "{rust_only}");
    }
}
