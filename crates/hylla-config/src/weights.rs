//! Weighted-graph tuning parameters, resolved through the ONE config
//! cascade (INV-117 rerank blend; INV-118 weight separation; OQ7).
//!
//! These are the knobs of the rerank blend
//! `final = score · g(veracity) · h(trust) · r(activation) + UCB_bonus`:
//! the per-factor blend weights, the UCB exploration coefficient, and the
//! activation decay half-life + floor. Wt4 (rerank in `hylla-search`)
//! consumes them; `hylla-search` reads config only through this struct.
//!
//! # Why GLOBAL keys, not per-model thresholds (OQ7)
//!
//! [`crate::ThresholdTable`] is per-model BECAUSE embed/judge similarity
//! *score distributions* differ per model — a 0.8 cosine from model A is
//! not a 0.8 from model B (§1.1.25). These weights are a DIFFERENT thing:
//! they parameterise how the three already-normalised graph signals
//! (veracity ∈ [0,1], activation, UCB visit counts) are BLENDED into a
//! rank. That blend is a property of the corpus/ranking policy, not of any
//! embedding or judge model, so a single global value is correct and a
//! per-model table here would be speculative structure with no second
//! distribution to justify it. GLOBAL is therefore NOT a §1.1.25 violation
//! — the per-model invariant is scoped to score-distribution thresholds.
//!
//! # Fail-loud domains (§1.1.22 NO SILENT CAPS / fail-loud)
//!
//! Every value is domain-checked on resolve: blend weights + `decay_floor`
//! ∈ `[0.0, 1.0]`, `ucb_c` ≥ 0, `decay_half_life_snapshots` > 0, and NaN /
//! ±∞ are rejected everywhere (`is_finite`). An out-of-domain value is a
//! typed [`ConfigError::WeightOutOfDomain`] naming the exact key + value +
//! domain — never a silent clamp or default-coercion.

use toml::Value;

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// Built-in default layer for the five weights keys.
///
/// Documented MVP constants Wt4 consumes: `veracity_weight = 1.0` (a
/// retracted paper, veracity→0, fully suppresses via `g` so it drops in
/// rank per INV-117's `g(veracity)` factor); `activation_weight = 0.5` (moderate
/// usage pull); `ucb_c = sqrt(2)` (classic UCB1 exploration coefficient);
/// `decay_half_life_snapshots = 30`; `decay_floor = 0.1` (anti
/// rich-get-richer — activation never decays below this).
///
/// Binaries fold this into their defaults layer; a missing key is a
/// fail-loud [`ConfigError::MissingKey`] (rerank cannot run without its
/// blend parameters — there is no in-code universal fallback).
pub const WEIGHTS_DEFAULTS_TOML: &str = "\
[weights]
veracity_weight = 1.0
activation_weight = 0.5
ucb_c = 1.4142135623730951
decay_half_life_snapshots = 30.0
decay_floor = 0.1
";

/// The five resolved weighted-graph tuning parameters, each paired with the
/// cascade layer that supplied it.
///
/// Every field is a domain-validated [`Resolved<f64>`] (see
/// [`resolve_weights_config`]); keys are GLOBAL (OQ7), never per-model.
#[derive(Debug, Clone, PartialEq)]
pub struct WeightsConfig {
    /// Blend weight of the veracity factor `g` in `[0.0, 1.0]`. `1.0` =
    /// veracity fully gates the score (retracted → 0 → suppressed); `0.0` =
    /// veracity ignored in the blend.
    pub veracity_weight: Resolved<f64>,
    /// Blend weight of the activation factor `r` in `[0.0, 1.0]`. Controls
    /// how strongly co-retrieval usage pulls a node up in rank.
    pub activation_weight: Resolved<f64>,
    /// UCB exploration coefficient `c` (≥ 0); scales the exploration bonus
    /// added after the multiplicative blend (anti rich-get-richer). `0.0` =
    /// pure exploitation, no exploration bonus.
    pub ucb_c: Resolved<f64>,
    /// Activation power-law/exponential decay half-life measured in
    /// snapshots (> 0). Smaller = usage is forgotten faster.
    pub decay_half_life_snapshots: Resolved<f64>,
    /// Floor the activation decay never falls below, in `[0.0, 1.0]`
    /// (anti rich-get-richer — a long-idle node keeps a residual weight so
    /// it stays reachable/explorable, INV-117's mandatory decay floor).
    pub decay_floor: Resolved<f64>,
}

/// The valid domain of one weights key. Kept as an enum (not inline
/// predicates) so the resolver and the error's `domain` string are
/// single-sourced — the message can never drift from the check.
#[derive(Debug, Clone, Copy)]
enum Domain {
    /// Closed unit interval `[0.0, 1.0]` (blend weights, decay floor).
    UnitInterval,
    /// Strictly positive, finite (`> 0.0`) — decay half-life.
    Positive,
    /// Non-negative, finite (`>= 0.0`) — UCB coefficient.
    NonNegative,
}

impl Domain {
    /// Does `value` satisfy this domain? NaN / ±∞ satisfy NONE
    /// (`is_finite` is false), so they are always rejected fail-loud.
    fn contains(self, value: f64) -> bool {
        if !value.is_finite() {
            return false;
        }
        match self {
            Domain::UnitInterval => (0.0..=1.0).contains(&value),
            Domain::Positive => value > 0.0,
            Domain::NonNegative => value >= 0.0,
        }
    }

    /// Human-readable domain string embedded in
    /// [`ConfigError::WeightOutOfDomain`] (single-sourced with `contains`).
    fn describe(self) -> &'static str {
        match self {
            Domain::UnitInterval => "[0.0, 1.0]",
            Domain::Positive => "> 0.0 (finite)",
            Domain::NonNegative => ">= 0.0 (finite)",
        }
    }
}

/// Dotted cascade keys paired with their valid domains, resolved in
/// declaration order (matches [`WeightsConfig`] field order).
const KEYS: [(&str, Domain); 5] = [
    ("weights.veracity_weight", Domain::UnitInterval),
    ("weights.activation_weight", Domain::UnitInterval),
    ("weights.ucb_c", Domain::NonNegative),
    ("weights.decay_half_life_snapshots", Domain::Positive),
    ("weights.decay_floor", Domain::UnitInterval),
];

/// Resolve one weights key to a domain-checked `f64`, keeping provenance.
///
/// Integer TOML/env inputs (`ucb_c = 2`, `HYLLA_WEIGHTS__UCB_C=2`) coerce
/// to `f64` — every weights key is conceptually real-valued, so rejecting a
/// bare integer as a `Deserialize` error would be a hostile footgun (env
/// inference resolves `"2"` to `Value::Integer`, layers.rs `infer_value`).
/// A genuinely non-numeric value (string/bool) still surfaces as the typed
/// [`ConfigError::Deserialize`] the cascade produces; an absent key as
/// [`ConfigError::MissingKey`]; an out-of-domain number as
/// [`ConfigError::WeightOutOfDomain`] — every failure mode typed + loud.
fn resolve_weight(
    cascade: &Cascade,
    key: &str,
    domain: Domain,
) -> Result<Resolved<f64>, ConfigError> {
    let raw = cascade.resolve_raw(key)?;
    let value: f64 = match raw.value {
        // Integer -> f64 is total and lossless for the magnitudes used here.
        Value::Integer(i) => i as f64,
        other => other
            .try_into()
            .map_err(|source| ConfigError::Deserialize {
                key: key.to_owned(),
                source,
            })?,
    };
    if !domain.contains(value) {
        return Err(ConfigError::WeightOutOfDomain {
            key: key.to_owned(),
            value,
            domain: domain.describe(),
        });
    }
    Ok(Resolved {
        value,
        provenance: raw.provenance,
    })
}

/// Resolve all five weighted-graph tuning parameters from `cascade`,
/// fail-loud + provenance-tracked.
///
/// Every key MUST be present ([`ConfigError::MissingKey`]), numeric
/// ([`ConfigError::Deserialize`] on string/bool), and in-domain
/// ([`ConfigError::WeightOutOfDomain`]). Returns the config only if all
/// five resolve cleanly (validate-all-before-use).
pub fn resolve_weights_config(cascade: &Cascade) -> Result<WeightsConfig, ConfigError> {
    Ok(WeightsConfig {
        veracity_weight: resolve_weight(cascade, KEYS[0].0, KEYS[0].1)?,
        activation_weight: resolve_weight(cascade, KEYS[1].0, KEYS[1].1)?,
        ucb_c: resolve_weight(cascade, KEYS[2].0, KEYS[2].1)?,
        decay_half_life_snapshots: resolve_weight(cascade, KEYS[3].0, KEYS[3].1)?,
        decay_floor: resolve_weight(cascade, KEYS[4].0, KEYS[4].1)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn defaults_cascade() -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(WEIGHTS_DEFAULTS_TOML).expect("valid defaults toml"));
        c
    }

    #[test]
    fn defaults_layer_resolves_all_five_keys_with_default_provenance() {
        let w = resolve_weights_config(&defaults_cascade()).expect("all keys resolve");

        assert_eq!(w.veracity_weight.value, 1.0);
        assert_eq!(w.activation_weight.value, 0.5);
        assert_eq!(w.ucb_c.value, std::f64::consts::SQRT_2);
        assert_eq!(w.decay_half_life_snapshots.value, 30.0);
        assert_eq!(w.decay_floor.value, 0.1);

        // Every key carries its originating layer.
        assert_eq!(w.veracity_weight.provenance, Provenance::Default);
        assert_eq!(w.decay_floor.provenance, Provenance::Default);
    }

    #[test]
    fn toml_file_layer_overrides_a_key_and_reports_file_provenance() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&path, "[weights]\nactivation_weight = 0.25\n").unwrap();

        let mut c = defaults_cascade();
        c.push(Layer::from_file(&path).unwrap());
        let w = resolve_weights_config(&c).unwrap();

        assert_eq!(w.activation_weight.value, 0.25);
        assert!(matches!(
            w.activation_weight.provenance,
            Provenance::File(_)
        ));
        // untouched keys still fall through to the default layer
        assert_eq!(w.veracity_weight.value, 1.0);
        assert_eq!(w.veracity_weight.provenance, Provenance::Default);
    }

    #[test]
    fn env_layer_overrides_a_key_and_reports_env_provenance() {
        let mut c = defaults_cascade();
        c.push(Layer::from_pairs(
            vec![(
                "HYLLA_WEIGHTS__DECAY_HALF_LIFE_SNAPSHOTS".to_owned(),
                "12.5".to_owned(),
            )]
            .into_iter(),
        ));
        let w = resolve_weights_config(&c).unwrap();

        assert_eq!(w.decay_half_life_snapshots.value, 12.5);
        assert_eq!(
            w.decay_half_life_snapshots.provenance,
            Provenance::Env("HYLLA_WEIGHTS__DECAY_HALF_LIFE_SNAPSHOTS".to_owned())
        );
    }

    #[test]
    fn integer_valued_key_coerces_to_f64_never_a_deserialize_error() {
        // A user writing `ucb_c = 2` (integer) or `HYLLA_WEIGHTS__UCB_C=2`
        // (env inference -> Value::Integer) must not be a footgun.
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(
                &WEIGHTS_DEFAULTS_TOML.replace("ucb_c = 1.4142135623730951", "ucb_c = 2"),
            )
            .unwrap(),
        );
        let w = resolve_weights_config(&c).unwrap();
        assert_eq!(w.ucb_c.value, 2.0);

        let mut c2 = defaults_cascade();
        c2.push(Layer::from_pairs(
            vec![("HYLLA_WEIGHTS__UCB_C".to_owned(), "3".to_owned())].into_iter(),
        ));
        assert_eq!(resolve_weights_config(&c2).unwrap().ucb_c.value, 3.0);
    }

    #[test]
    fn negative_half_life_is_a_loud_out_of_domain_never_a_clamp() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(&WEIGHTS_DEFAULTS_TOML.replace(
                "decay_half_life_snapshots = 30.0",
                "decay_half_life_snapshots = -1.0",
            ))
            .unwrap(),
        );
        let err = resolve_weights_config(&c).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::WeightOutOfDomain { key, value, domain }
                if key == "weights.decay_half_life_snapshots" && value == -1.0 && domain == "> 0.0 (finite)"
        ));
    }

    #[test]
    fn zero_half_life_is_out_of_domain_positive_is_strict() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(&WEIGHTS_DEFAULTS_TOML.replace(
                "decay_half_life_snapshots = 30.0",
                "decay_half_life_snapshots = 0.0",
            ))
            .unwrap(),
        );
        let err = resolve_weights_config(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::WeightOutOfDomain { key, .. } if key == "weights.decay_half_life_snapshots")
        );
    }

    #[test]
    fn floor_above_one_is_a_loud_out_of_domain() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(
                &WEIGHTS_DEFAULTS_TOML.replace("decay_floor = 0.1", "decay_floor = 1.5"),
            )
            .unwrap(),
        );
        let err = resolve_weights_config(&c).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::WeightOutOfDomain { key, value, domain }
                if key == "weights.decay_floor" && value == 1.5 && domain == "[0.0, 1.0]"
        ));
    }

    #[test]
    fn negative_ucb_c_is_a_loud_out_of_domain() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(
                &WEIGHTS_DEFAULTS_TOML.replace("ucb_c = 1.4142135623730951", "ucb_c = -0.5"),
            )
            .unwrap(),
        );
        let err = resolve_weights_config(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::WeightOutOfDomain { key, .. } if key == "weights.ucb_c")
        );
    }

    #[test]
    fn zero_ucb_c_is_allowed_non_negative_is_inclusive() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(
                &WEIGHTS_DEFAULTS_TOML.replace("ucb_c = 1.4142135623730951", "ucb_c = 0.0"),
            )
            .unwrap(),
        );
        assert_eq!(resolve_weights_config(&c).unwrap().ucb_c.value, 0.0);
    }

    #[test]
    fn veracity_weight_above_one_is_a_loud_out_of_domain() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(
                &WEIGHTS_DEFAULTS_TOML.replace("veracity_weight = 1.0", "veracity_weight = 2.0"),
            )
            .unwrap(),
        );
        let err = resolve_weights_config(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::WeightOutOfDomain { key, .. } if key == "weights.veracity_weight")
        );
    }

    #[test]
    fn nan_value_is_rejected_fail_loud() {
        // TOML has no NaN literal; an env string "nan" infers to Value::Float(NaN).
        let mut c = defaults_cascade();
        c.push(Layer::from_pairs(
            vec![(
                "HYLLA_WEIGHTS__ACTIVATION_WEIGHT".to_owned(),
                "nan".to_owned(),
            )]
            .into_iter(),
        ));
        let err = resolve_weights_config(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::WeightOutOfDomain { key, .. } if key == "weights.activation_weight")
        );
    }

    #[test]
    fn infinite_value_is_rejected_fail_loud() {
        let mut c = defaults_cascade();
        c.push(Layer::from_pairs(
            vec![("HYLLA_WEIGHTS__UCB_C".to_owned(), "inf".to_owned())].into_iter(),
        ));
        let err = resolve_weights_config(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::WeightOutOfDomain { key, .. } if key == "weights.ucb_c")
        );
    }

    #[test]
    fn non_numeric_value_is_a_loud_deserialize_error() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(
                &WEIGHTS_DEFAULTS_TOML
                    .replace("veracity_weight = 1.0", "veracity_weight = \"high\""),
            )
            .unwrap(),
        );
        let err = resolve_weights_config(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::Deserialize { key, .. } if key == "weights.veracity_weight")
        );
    }

    #[test]
    fn absent_key_is_a_loud_missing_key() {
        // A defaults layer with one key dropped entirely.
        let toml = "[weights]\nveracity_weight = 1.0\nactivation_weight = 0.5\nucb_c = 1.0\ndecay_floor = 0.1\n";
        let mut c = Cascade::new();
        c.push(Layer::defaults(toml).unwrap());
        let err = resolve_weights_config(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::MissingKey(key) if key == "weights.decay_half_life_snapshots")
        );
    }

    #[test]
    fn env_beats_file_beats_default_for_weights_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&path, "[weights]\nveracity_weight = 0.7\n").unwrap();

        let mut c = defaults_cascade();
        c.push(Layer::from_file(&path).unwrap());
        // file overrides default
        assert_eq!(
            resolve_weights_config(&c).unwrap().veracity_weight.value,
            0.7
        );

        c.push(Layer::from_pairs(
            vec![(
                "HYLLA_WEIGHTS__VERACITY_WEIGHT".to_owned(),
                "0.3".to_owned(),
            )]
            .into_iter(),
        ));
        let w = resolve_weights_config(&c).unwrap();
        assert_eq!(w.veracity_weight.value, 0.3);
        assert_eq!(
            w.veracity_weight.provenance,
            Provenance::Env("HYLLA_WEIGHTS__VERACITY_WEIGHT".to_owned())
        );
    }
}
