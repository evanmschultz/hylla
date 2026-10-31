//! Embedding requests in flight and their back-off: a shipped,
//! operator-editable definition plus the fail-loud resolver (DL-669 item 1).
//!
//! Hylla compiles no number and no rule here. The values live in
//! [`EMBED_FLOW_DEFAULTS_TOML`], a definition a user may edit or replace; the
//! resolver only reads the cascade, and a cascade without it refuses before
//! any request. The causes a declaration may name are Hylla's typed API:
//! [`PRESSURE_CAUSES`] and nothing else.

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// Shipped definition carrying the ONLY flow numbers in the crate.
///
/// PROPOSED, NOT RULED: the orchestrator records the values that ship. The
/// reasons each was chosen are in the lane report that proposed them; none
/// was tuned against a measured provider run yet.
pub const EMBED_FLOW_DEFAULTS_TOML: &str = r#"[embeddings.flow]
max_in_flight = 8
pressure = ["status_429", "status_503", "status_402_with_retry_after", "descriptors_exhausted"]
on_pressure_multiply = 0.5
on_pressure_add = 0
on_success_multiply = 1.0
on_success_add = 1
wait_initial_ms = 500
wait_multiplier = 2.0
wait_max_ms = 30000
total_wait_ms = 300000
"#;

/// The `settings.db` row key holding the flow declaration.
pub const EMBED_FLOW_ROW: &str = "embeddings.flow";

/// Every cause a declaration may name as pressure.
pub const PRESSURE_CAUSES: [&str; 5] = [
    "status_429",
    "status_503",
    "status_402_with_retry_after",
    "descriptors_exhausted",
    "timeout",
];

const MAX_IN_FLIGHT_KEY: &str = "embeddings.flow.max_in_flight";
const PRESSURE_KEY: &str = "embeddings.flow.pressure";
const ON_PRESSURE_MULTIPLY_KEY: &str = "embeddings.flow.on_pressure_multiply";
const ON_PRESSURE_ADD_KEY: &str = "embeddings.flow.on_pressure_add";
const ON_SUCCESS_MULTIPLY_KEY: &str = "embeddings.flow.on_success_multiply";
const ON_SUCCESS_ADD_KEY: &str = "embeddings.flow.on_success_add";
const WAIT_INITIAL_MS_KEY: &str = "embeddings.flow.wait_initial_ms";
const WAIT_MULTIPLIER_KEY: &str = "embeddings.flow.wait_multiplier";
const WAIT_MAX_MS_KEY: &str = "embeddings.flow.wait_max_ms";
const TOTAL_WAIT_MS_KEY: &str = "embeddings.flow.total_wait_ms";

/// The resolved flow declaration, every value checked.
#[derive(Debug, Clone, PartialEq)]
pub struct EmbedFlow {
    /// The most requests in flight at once; at least one.
    pub max_in_flight: Resolved<u64>,
    /// Causes counted as pressure, each one of [`PRESSURE_CAUSES`].
    pub pressure: Resolved<Vec<String>>,
    /// Factor the limit is multiplied by on pressure; finite, above zero.
    pub on_pressure_multiply: f64,
    /// Step added to the limit on pressure.
    pub on_pressure_add: i64,
    /// Factor the limit is multiplied by on success; finite, above zero.
    pub on_success_multiply: f64,
    /// Step added to the limit on success.
    pub on_success_add: i64,
    /// The first wait without `Retry-After`, ms.
    pub wait_initial_ms: u64,
    /// Growth per further attempt; finite, at least one.
    pub wait_multiplier: f64,
    /// The longest single wait, ms; at least the first.
    pub wait_max_ms: u64,
    /// The most one call waits in total, ms.
    pub total_wait_ms: u64,
}

fn non_negative(cascade: &Cascade, key: &str) -> Result<u64, ConfigError> {
    let raw: Resolved<i64> = cascade.resolve(key)?;
    u64::try_from(raw.value).map_err(|_| ConfigError::InvalidCap {
        key: key.to_owned(),
        value: raw.value,
    })
}

fn factor(cascade: &Cascade, key: &str, at_least_one: bool) -> Result<f64, ConfigError> {
    let raw: Resolved<f64> = cascade.resolve(key)?;
    let ok = raw.value.is_finite()
        && if at_least_one {
            raw.value >= 1.0
        } else {
            raw.value > 0.0
        };
    if ok {
        Ok(raw.value)
    } else {
        Err(ConfigError::InvalidFlowFactor {
            key: key.to_owned(),
            value: raw.value,
            domain: if at_least_one {
                "a finite number of at least 1"
            } else {
                "a finite number above 0"
            },
        })
    }
}

/// Resolves the flow declaration from `cascade`, fail-loud.
///
/// # Errors
/// [`ConfigError::MissingKey`] for an undeclared value (a host that never
/// folded the definition in lands here); [`ConfigError::InvalidCap`] for an
/// in-flight ceiling below one, a negative wait, or a first wait above the
/// longest; [`ConfigError::InvalidFlowFactor`] for a factor out of its
/// domain; [`ConfigError::UnknownPressureCause`] for a cause outside
/// [`PRESSURE_CAUSES`]; [`ConfigError::Deserialize`] for a wrong type.
pub fn resolve_embed_flow(cascade: &Cascade) -> Result<EmbedFlow, ConfigError> {
    let max_raw: Resolved<i64> = cascade.resolve(MAX_IN_FLIGHT_KEY)?;
    if max_raw.value < 1 {
        return Err(ConfigError::InvalidCap {
            key: MAX_IN_FLIGHT_KEY.to_owned(),
            value: max_raw.value,
        });
    }
    let pressure: Resolved<Vec<String>> = cascade.resolve(PRESSURE_KEY)?;
    if let Some(unknown) = pressure
        .value
        .iter()
        .find(|cause| !PRESSURE_CAUSES.contains(&cause.as_str()))
    {
        return Err(ConfigError::UnknownPressureCause {
            key: PRESSURE_KEY.to_owned(),
            value: unknown.clone(),
        });
    }
    let wait_initial_ms = non_negative(cascade, WAIT_INITIAL_MS_KEY)?;
    let wait_max_ms = non_negative(cascade, WAIT_MAX_MS_KEY)?;
    if wait_initial_ms > wait_max_ms {
        return Err(ConfigError::InvalidCap {
            key: WAIT_INITIAL_MS_KEY.to_owned(),
            value: i64::try_from(wait_initial_ms).unwrap_or(i64::MAX),
        });
    }
    let on_pressure_add: Resolved<i64> = cascade.resolve(ON_PRESSURE_ADD_KEY)?;
    let on_success_add: Resolved<i64> = cascade.resolve(ON_SUCCESS_ADD_KEY)?;
    Ok(EmbedFlow {
        max_in_flight: Resolved {
            // Positive i64 -> u64 is total and lossless.
            value: max_raw.value as u64,
            provenance: max_raw.provenance,
        },
        pressure,
        on_pressure_multiply: factor(cascade, ON_PRESSURE_MULTIPLY_KEY, false)?,
        on_pressure_add: on_pressure_add.value,
        on_success_multiply: factor(cascade, ON_SUCCESS_MULTIPLY_KEY, false)?,
        on_success_add: on_success_add.value,
        wait_initial_ms,
        wait_multiplier: factor(cascade, WAIT_MULTIPLIER_KEY, true)?,
        wait_max_ms,
        total_wait_ms: non_negative(cascade, TOTAL_WAIT_MS_KEY)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn shipped() -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(EMBED_FLOW_DEFAULTS_TOML).expect("valid definition"));
        c
    }

    fn edited(from: &str, to: &str) -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(&EMBED_FLOW_DEFAULTS_TOML.replace(from, to)).expect("valid toml"));
        c
    }

    #[test]
    fn the_shipped_definition_resolves_every_value_with_default_provenance() {
        let flow = resolve_embed_flow(&shipped()).expect("shipped resolves");
        assert_eq!(flow.max_in_flight.provenance, Provenance::Default);
        assert!(
            flow.pressure
                .value
                .iter()
                .all(|cause| PRESSURE_CAUSES.contains(&cause.as_str()))
        );
        assert!(flow.wait_initial_ms <= flow.wait_max_ms);
    }

    #[test]
    fn missing_inflight_or_backoff_declaration_refuses_before_any_request() {
        let err = resolve_embed_flow(&Cascade::new()).unwrap_err();
        assert!(
            matches!(&err, ConfigError::MissingKey(key) if key == MAX_IN_FLIGHT_KEY),
            "{err:?}"
        );
        let mut no_backoff = Cascade::new();
        no_backoff.push(Layer::defaults("[embeddings.flow]\nmax_in_flight = 4\n").unwrap());
        let err = resolve_embed_flow(&no_backoff).unwrap_err();
        assert!(
            matches!(&err, ConfigError::MissingKey(key) if key == PRESSURE_KEY),
            "{err:?}"
        );
    }

    #[test]
    fn a_cause_outside_the_vocabulary_is_refused_by_name() {
        let c = edited(
            r#""descriptors_exhausted"]"#,
            r#""descriptors_exhausted", "status_401"]"#,
        );
        let err = resolve_embed_flow(&c).unwrap_err();
        assert!(
            matches!(&err, ConfigError::UnknownPressureCause { value, .. } if value == "status_401"),
            "{err:?}"
        );
    }

    #[test]
    fn out_of_range_values_are_refused_by_key() {
        let c = edited("max_in_flight = 8", "max_in_flight = 0");
        assert!(matches!(
            resolve_embed_flow(&c),
            Err(ConfigError::InvalidCap { key, value: 0 }) if key == MAX_IN_FLIGHT_KEY
        ));
        let c = edited("on_pressure_multiply = 0.5", "on_pressure_multiply = 0.0");
        assert!(matches!(
            resolve_embed_flow(&c),
            Err(ConfigError::InvalidFlowFactor { key, .. }) if key == ON_PRESSURE_MULTIPLY_KEY
        ));
        let c = edited("wait_multiplier = 2.0", "wait_multiplier = 0.5");
        assert!(matches!(
            resolve_embed_flow(&c),
            Err(ConfigError::InvalidFlowFactor { key, .. }) if key == WAIT_MULTIPLIER_KEY
        ));
        let c = edited("wait_initial_ms = 500", "wait_initial_ms = 60000");
        assert!(matches!(
            resolve_embed_flow(&c),
            Err(ConfigError::InvalidCap { key, .. }) if key == WAIT_INITIAL_MS_KEY
        ));
        let c = edited("total_wait_ms = 300000", "total_wait_ms = -1");
        assert!(matches!(
            resolve_embed_flow(&c),
            Err(ConfigError::InvalidCap { key, value: -1 }) if key == TOTAL_WAIT_MS_KEY
        ));
    }

    #[test]
    fn a_settings_row_overrides_the_definition_and_reports_its_row() {
        let mut c = shipped();
        c.push(
            crate::component_layer([(
                EMBED_FLOW_ROW.to_owned(),
                serde_json::json!({"max_in_flight": 2, "pressure": ["status_429"]}),
            )])
            .expect("row layer"),
        );
        let flow = resolve_embed_flow(&c).expect("row answers");
        assert_eq!(flow.max_in_flight.value, 2);
        assert_eq!(
            flow.max_in_flight.provenance,
            Provenance::Settings(EMBED_FLOW_ROW.into())
        );
        assert_eq!(flow.pressure.value, vec!["status_429".to_owned()]);
        assert_eq!(flow.wait_max_ms, 30_000, "unset fields fall through");
    }

    #[test]
    fn the_definition_asset_holds_the_only_numbers() {
        let src = include_str!("embed_flow.rs");
        let prod = src.split("#[cfg(test)]").next().unwrap();
        let rust_only = prod.replace(EMBED_FLOW_DEFAULTS_TOML, "");
        for number in ["300000", "30000", "500"] {
            assert!(
                !rust_only.contains(number),
                "{number} compiled outside the definition"
            );
        }
    }
}
