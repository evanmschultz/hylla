//! The query surface's DECLARED defaults: leg weights, hop decay, `k`, and the
//! graph bounds a caller gets when it names none.
//!
//! Defaults ship HERE as a definition; a user's change is a settings.db row
//! (DL-390 item 2). Reading creates no row, so a new release's default reaches an
//! install that never changed it. Every value a query ran with is reported with
//! where it came from, so a caller can tell a shipped default from a declaration.
//!
//! **DECLARED DEFAULTS, MEASURED BUT NOT TUNED.** `hylla-bench`'s golden harness
//! measures the leg weights and hop decay against judged queries (DL-374 item 4,
//! `docs/reference/benchmarks/golden-fusion/`). On its one 40-query set, the point
//! chosen on either half scored below them on the other half; a set that small
//! cannot tune them.

use std::num::NonZeroU32;

use hylla_model::weights::UnitWeight;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

/// How a key's value is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Domain {
    /// A number in `[0, 1]`.
    Unit,
    /// A whole number from 1 to `u32::MAX`.
    Count,
}

/// One declarable key, its domain, and the shipped default.
struct Spec {
    key: &'static str,
    domain: Domain,
    default: f64,
}

/// Every key the query surface reads. The one list both the resolver and the
/// settings tools walk, so a key cannot be readable and undeclarable or the reverse.
const SPECS: &[Spec] = &[
    Spec {
        key: "query.weights.keyword",
        domain: Domain::Unit,
        default: 1.0,
    },
    Spec {
        key: "query.weights.vector",
        domain: Domain::Unit,
        default: 1.0,
    },
    Spec {
        key: "query.weights.graph",
        domain: Domain::Unit,
        default: 0.5,
    },
    Spec {
        key: "query.weights.graph_hop_decay",
        domain: Domain::Unit,
        default: 0.5,
    },
    Spec {
        key: "query.k",
        domain: Domain::Count,
        default: 20.0,
    },
    Spec {
        key: "query.graph.max_hops",
        domain: Domain::Count,
        default: 1.0,
    },
    Spec {
        key: "query.graph.max_nodes",
        domain: Domain::Count,
        default: 200.0,
    },
    Spec {
        key: "query.graph.seed_count",
        domain: Domain::Count,
        default: 5.0,
    },
];

/// Every declarable key, in declaration order.
pub(crate) fn keys() -> impl Iterator<Item = &'static str> {
    SPECS.iter().map(|s| s.key)
}

/// Why a declared value was refused.
#[derive(Debug, thiserror::Error)]
pub(crate) enum QuerySettingError {
    /// Not a key the query surface reads.
    #[error("`{key}` is not a query setting; known keys: {known}")]
    UnknownKey {
        /// The refused key.
        key: String,
        /// Every accepted key, comma-separated.
        known: String,
    },
    /// The value is outside the key's domain. Raised for a caller's declaration
    /// before any write, and for a stored row on read — a bad row is never
    /// replaced by the default behind the reader's back.
    #[error("`{key}` = {value} is refused: {domain}")]
    OutOfDomain {
        /// The key.
        key: String,
        /// The refused value, as given.
        value: String,
        /// What the key accepts.
        domain: &'static str,
    },
    /// The settings store failed.
    #[error(transparent)]
    Settings(#[from] hylla_settings::SettingsError),
}

fn spec(key: &str) -> Result<&'static Spec, QuerySettingError> {
    SPECS
        .iter()
        .find(|s| s.key == key)
        .ok_or_else(|| QuerySettingError::UnknownKey {
            key: key.to_string(),
            known: keys().collect::<Vec<_>>().join(", "),
        })
}

/// Refuses a key the query surface does not read.
pub(crate) fn known(key: &str) -> Result<(), QuerySettingError> {
    spec(key).map(|_| ())
}

/// Checks `value` against `key`'s domain and returns it as a number.
pub(crate) fn validate(key: &str, value: &Value) -> Result<f64, QuerySettingError> {
    let spec = spec(key)?;
    let refuse = |domain| QuerySettingError::OutOfDomain {
        key: key.to_string(),
        value: value.to_string(),
        domain,
    };
    match spec.domain {
        Domain::Unit => {
            let n = value.as_f64().ok_or_else(|| refuse(UNIT))?;
            UnitWeight::new(n).map_err(|_| refuse(UNIT))?;
            Ok(n)
        }
        Domain::Count => {
            let n = value
                .as_u64()
                .filter(|n| (1..=u64::from(u32::MAX)).contains(n))
                .ok_or_else(|| refuse(COUNT))?;
            #[allow(clippy::cast_precision_loss)]
            Ok(n as f64)
        }
    }
}

const UNIT: &str = "a number from 0.0 to 1.0";
const COUNT: &str = "a whole number from 1 to 4294967295";

/// Where a value a query ran with came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueSource {
    /// Shipped with Hylla; nobody declared this key.
    Default,
    /// A settings.db row.
    Changed,
    /// This query's own argument.
    Query,
}

/// One value a query ran with.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DeclaredValue {
    /// The settings key.
    pub key: String,
    /// The value used.
    pub value: f64,
    /// Where it came from.
    pub source: ValueSource,
}

/// Every key resolved: a stored row where one exists, else the shipped default.
///
/// With no settings.db wired, every key is its default — there is nowhere a
/// declaration could live.
///
/// # Errors
/// A stored row outside its domain, or a store failure.
pub(crate) async fn resolve(
    settings: Option<&hylla_settings::SettingsDb>,
) -> Result<Vec<DeclaredValue>, QuerySettingError> {
    let mut out = Vec::with_capacity(SPECS.len());
    for spec in SPECS {
        let row = match settings {
            Some(db) => db.setting_get(spec.key).await?,
            None => None,
        };
        let value = match row {
            Some(entry) => DeclaredValue {
                key: spec.key.to_string(),
                value: validate(spec.key, &entry.value)?,
                source: ValueSource::Changed,
            },
            None => DeclaredValue {
                key: spec.key.to_string(),
                value: spec.default,
                source: ValueSource::Default,
            },
        };
        out.push(value);
    }
    Ok(out)
}

/// The resolved values, typed, with a record of which ones the query overrode.
#[derive(Debug, Clone)]
pub(crate) struct Resolved {
    values: Vec<DeclaredValue>,
}

impl Resolved {
    pub(crate) fn new(values: Vec<DeclaredValue>) -> Self {
        Self { values }
    }

    fn slot(&mut self, key: &str) -> &mut DeclaredValue {
        self.values
            .iter_mut()
            .find(|v| v.key == key)
            .expect("every key in SPECS is resolved")
    }

    /// Replaces `key` with the query's own value, checked against the same domain a
    /// stored row is.
    pub(crate) fn override_with(
        &mut self,
        key: &str,
        value: Value,
    ) -> Result<(), QuerySettingError> {
        let n = validate(key, &value)?;
        let slot = self.slot(key);
        slot.value = n;
        slot.source = ValueSource::Query;
        Ok(())
    }

    pub(crate) fn unit(&mut self, key: &str) -> UnitWeight {
        UnitWeight::new(self.slot(key).value).expect("validated as a unit weight")
    }

    pub(crate) fn count(&mut self, key: &str) -> NonZeroU32 {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = self.slot(key).value as u32;
        NonZeroU32::new(n).expect("validated as a positive count")
    }

    /// Every value, in declaration order.
    pub(crate) fn report(self) -> Vec<DeclaredValue> {
        self.values
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn an_undeclared_key_is_its_shipped_default_and_says_so() {
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("db");
        let values = resolve(Some(&db)).await.expect("resolve");
        assert_eq!(values.len(), SPECS.len());
        assert!(values.iter().all(|v| v.source == ValueSource::Default));
        assert!(
            db.setting_list(None).await.expect("list").items.is_empty(),
            "reading must create no row"
        );
    }

    #[tokio::test]
    async fn a_stored_row_wins_and_a_bad_one_is_refused_not_defaulted() {
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("db");
        db.setting_set("query.weights.graph", &json!(0.9))
            .await
            .expect("set");
        let values = resolve(Some(&db)).await.expect("resolve");
        let graph = values
            .iter()
            .find(|v| v.key == "query.weights.graph")
            .unwrap();
        assert_eq!((graph.value, graph.source), (0.9, ValueSource::Changed));

        db.setting_set("query.k", &json!(0)).await.expect("set");
        let err = resolve(Some(&db))
            .await
            .expect_err("k = 0 is out of domain");
        assert!(matches!(err, QuerySettingError::OutOfDomain { key, .. } if key == "query.k"));
    }

    #[test]
    fn every_domain_refuses_its_edges() {
        for (key, value) in [
            ("query.weights.keyword", json!(1.5)),
            ("query.weights.keyword", json!(-0.1)),
            ("query.weights.keyword", json!("high")),
            ("query.k", json!(0)),
            ("query.k", json!(2.5)),
            ("query.k", json!(5_000_000_000_u64)),
        ] {
            assert!(validate(key, &value).is_err(), "{key} = {value}");
        }
        assert!(matches!(
            validate("query.nope", &json!(1)),
            Err(QuerySettingError::UnknownKey { .. })
        ));
        assert_eq!(validate("query.weights.keyword", &json!(0)).unwrap(), 0.0);
        assert_eq!(validate("query.k", &json!(1)).unwrap(), 1.0);
    }

    /// The golden benchmark's `openrouter.json` is the measured "shipped defaults"
    /// point. A default moved here without it would leave the published numbers
    /// describing values no install runs.
    #[test]
    fn the_golden_benchmark_measures_exactly_the_shipped_defaults() {
        let path = std::path::Path::new(hylla_config::source_root::test_package_dir_str())
            .join("../hylla-bench/tests/fixtures/golden/openrouter.json");
        let decl: Value =
            serde_json::from_slice(&std::fs::read(&path).expect("read the golden declaration"))
                .expect("parse the golden declaration");
        let fusion = &decl["retriever"]["fusion"];
        for (key, field) in [
            ("query.weights.keyword", &fusion["keyword_weight"]),
            ("query.weights.vector", &fusion["vector_weight"]),
            ("query.weights.graph", &fusion["graph_weight"]),
            ("query.weights.graph_hop_decay", &fusion["graph_hop_decay"]),
            ("query.k", &fusion["k"]),
            ("query.graph.max_hops", &fusion["graph"]["max_hops"]),
            ("query.graph.max_nodes", &fusion["graph"]["max_nodes"]),
            ("query.graph.seed_count", &fusion["graph"]["seed_count"]),
        ] {
            let declared = field
                .as_f64()
                .unwrap_or_else(|| panic!("{key}: {field} in {}", path.display()));
            assert_eq!(
                declared,
                spec(key).expect("known key").default,
                "{key}: the golden benchmark measures a value the query surface does not ship"
            );
        }
    }
}
