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
//! Every value is domain-checked on resolve: blend weights + `decay_floor` +
//! `explore_tail_fraction` ∈ `[0.0, 1.0]`, `ucb_c` ≥ 0,
//! `decay_half_life_snapshots` / `relevance_half_saturation` > 0, `base_scale`
//! positive AND carryable by the served `f32`, `retrieve_depth` ≥ 1, and NaN /
//! ±∞ are rejected everywhere (`is_finite`). An out-of-domain value is a
//! typed [`ConfigError::WeightOutOfDomain`] naming the exact key + value +
//! domain — never a silent clamp or default-coercion.
//!
//! The checks themselves are `hylla_model::weights`' domain TYPES, and a
//! resolved value keeps its type all the way to the ranking stage that consumes
//! it. Resolving to a bare `f64` would end the guarantee here, at the boundary,
//! leaving every later caller to re-trust a plain number.

use hylla_model::weights::{
    BaseScale, DepthMultiple, NonNegativeWeight, PositiveWeight, UnitWeight, WeightDomainError,
};
use toml::Value;

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// Built-in default layer for the nine weights keys.
///
/// **DECLARED DEFAULTS, NOT TUNED VALUES.** There is no golden query set behind
/// any number here, so none of them may be described as tuned (DL-374 item 4).
/// They are the values a host gets until it declares its own, and every one is
/// overridable through the cascade.
///
/// `veracity_weight = 1.0` (a retracted paper, veracity→0, fully suppresses via
/// `g` so it drops in rank per INV-117's `g(veracity)` factor);
/// `activation_weight = 0.5` (moderate usage pull); `ucb_c = sqrt(2)` (classic
/// UCB1 exploration coefficient); `decay_half_life_snapshots = 30`;
/// `decay_floor = 0.1` (anti rich-get-richer — activation never decays below
/// this).
///
/// `base_scale = 10.0` is the TOP of the shared range every retrieval leg is
/// normalised into before the legs meet, so one set of blend parameters means
/// the same thing on each.
///
/// `relevance_half_saturation = 10.0` is the DECLARED bound the unbounded
/// adapter relevance is squashed against: a hit scoring exactly this much lands
/// at half of `base_scale`. Measured over real SQLite FTS5, the score is
/// dominated by inverse document frequency — a term EVERY document carries
/// reads ~2e-6 however often it repeats, a term in 10 of 200 documents spans
/// 3.05-5.96, and one in 3 of 600 spans 8.48-10.19. The squash never DISCARDS a
/// score: it is strictly increasing in `f64` and approaches `base_scale` without
/// reaching it, and in the served `f32` it is monotone NON-decreasing — far
/// above the measured range distinct relevances TIE rather than invert
/// (`hylla_search::normalize_relevance` states where). A bound read off the
/// returned page instead would make a hit's score depend on what else came back,
/// which is the published failure this replaces.
///
/// `explore_tail_fraction = 0.25` reserves the bottom quarter of the served
/// positions for the exploration stage; `0.0` disables exploration outright.
///
/// `retrieve_depth = 3.0` is how many times the caller's `k` the vector leg
/// retrieves before ranking, so the exploration stage has candidates the
/// relevance order did not already serve. `1.0` narrows it to the served window;
/// the domain refuses BELOW `1.0`, which would serve the caller fewer rows than
/// the `k` they named with nothing on the page able to say so.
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
base_scale = 10.0
relevance_half_saturation = 10.0
explore_tail_fraction = 0.25
retrieve_depth = 3.0
";

/// The nine resolved weighted-graph tuning parameters, each paired with the
/// cascade layer that supplied it.
///
/// Every field is a domain-validated [`Resolved<f64>`] (see
/// [`resolve_weights_config`]); keys are GLOBAL (OQ7), never per-model.
#[derive(Debug, Clone, PartialEq)]
pub struct WeightsConfig {
    /// Blend weight of the veracity factor `g`. `1.0` = veracity fully gates
    /// the score (retracted → 0 → suppressed); `0.0` = veracity ignored in the
    /// blend.
    pub veracity_weight: Resolved<UnitWeight>,
    /// Blend weight of the activation factor `r`. Controls how strongly
    /// co-retrieval usage pulls a node up in rank.
    pub activation_weight: Resolved<UnitWeight>,
    /// UCB exploration coefficient `c`; scales the exploration stage's bid
    /// (anti rich-get-richer). NOT a term in the relevance score.
    pub ucb_c: Resolved<NonNegativeWeight>,
    /// Activation power-law/exponential decay half-life measured in
    /// snapshots. Smaller = usage is forgotten faster.
    pub decay_half_life_snapshots: Resolved<PositiveWeight>,
    /// Floor the activation decay never falls below (anti rich-get-richer — a
    /// long-idle node keeps a residual weight so it stays
    /// reachable/explorable, INV-117's mandatory decay floor).
    pub decay_floor: Resolved<UnitWeight>,
    /// Top of the shared range every retrieval leg is normalised into, so one
    /// set of blend parameters means the same thing on each leg.
    pub base_scale: Resolved<BaseScale>,
    /// Adapter relevance that normalises to HALF of `base_scale` — the
    /// declared bound of the keyword leg's squash. Nothing is ever DISCARDED
    /// above it; in the served `f32` the order is monotone NON-decreasing, and
    /// far above any measured relevance distinct scores TIE rather than invert
    /// (`hylla_search::normalize_relevance` states where).
    pub relevance_half_saturation: Resolved<PositiveWeight>,
    /// Share of the served positions reserved for the exploration stage.
    /// `0.0` = no exploration.
    pub explore_tail_fraction: Resolved<UnitWeight>,
    /// Multiple of the caller's `k` the vector leg retrieves before ranking,
    /// so exploration has candidates outside the relevance order.
    pub retrieve_depth: Resolved<DepthMultiple>,
}

/// Resolve one weights key through its domain TYPE, keeping provenance.
///
/// `make` is the type's checked constructor, so the resolver states WHICH
/// domain a key has and never states what the domain IS — the check and the
/// error's `domain` string both come from the type.
///
/// Integer TOML/env inputs (`ucb_c = 2`, `HYLLA_WEIGHTS__UCB_C=2`) coerce
/// to `f64` — every weights key is conceptually real-valued, so rejecting a
/// bare integer as a `Deserialize` error would be a hostile footgun (env
/// inference resolves `"2"` to `Value::Integer`, layers.rs `infer_value`).
/// A genuinely non-numeric value (string/bool) still surfaces as the typed
/// [`ConfigError::Deserialize`] the cascade produces; an absent key as
/// [`ConfigError::MissingKey`]; an out-of-domain number as
/// [`ConfigError::WeightOutOfDomain`] — every failure mode typed + loud.
fn resolve_weight<T>(
    cascade: &Cascade,
    key: &str,
    make: fn(f64) -> Result<T, WeightDomainError>,
) -> Result<Resolved<T>, ConfigError> {
    let raw = cascade.resolve_raw(key)?;
    let value: f64 = match raw.value {
        // Integer -> f64 is total and lossless for the magnitudes used here.
        Value::Integer(i) => i as f64,
        other => other
            .try_into()
            .map_err(|source| ConfigError::Deserialize {
                key: key.to_owned(),
                provenance: raw.provenance.clone(),
                source: Box::new(source),
            })?,
    };
    let value = make(value).map_err(|refused| ConfigError::WeightOutOfDomain {
        key: key.to_owned(),
        value: refused.value,
        domain: refused.domain,
    })?;
    Ok(Resolved {
        value,
        provenance: raw.provenance,
    })
}

/// Resolve all nine weighted-graph tuning parameters from `cascade`,
/// fail-loud + provenance-tracked.
///
/// Every key MUST be present ([`ConfigError::MissingKey`]), numeric
/// ([`ConfigError::Deserialize`] on string/bool), and in-domain
/// ([`ConfigError::WeightOutOfDomain`]). Returns the config only if all
/// nine resolve cleanly (validate-all-before-use).
pub fn resolve_weights_config(cascade: &Cascade) -> Result<WeightsConfig, ConfigError> {
    Ok(WeightsConfig {
        veracity_weight: resolve_weight(cascade, "weights.veracity_weight", UnitWeight::new)?,
        activation_weight: resolve_weight(cascade, "weights.activation_weight", UnitWeight::new)?,
        ucb_c: resolve_weight(cascade, "weights.ucb_c", NonNegativeWeight::new)?,
        decay_half_life_snapshots: resolve_weight(
            cascade,
            "weights.decay_half_life_snapshots",
            PositiveWeight::new,
        )?,
        decay_floor: resolve_weight(cascade, "weights.decay_floor", UnitWeight::new)?,
        base_scale: resolve_weight(cascade, "weights.base_scale", BaseScale::new)?,
        relevance_half_saturation: resolve_weight(
            cascade,
            "weights.relevance_half_saturation",
            PositiveWeight::new,
        )?,
        explore_tail_fraction: resolve_weight(
            cascade,
            "weights.explore_tail_fraction",
            UnitWeight::new,
        )?,
        retrieve_depth: resolve_weight(cascade, "weights.retrieve_depth", DepthMultiple::new)?,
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
    fn defaults_layer_resolves_all_nine_keys_with_default_provenance() {
        let w = resolve_weights_config(&defaults_cascade()).expect("all keys resolve");

        assert_eq!(w.veracity_weight.value.get(), 1.0);
        assert_eq!(w.activation_weight.value.get(), 0.5);
        assert_eq!(w.ucb_c.value.get(), std::f64::consts::SQRT_2);
        assert_eq!(w.decay_half_life_snapshots.value.get(), 30.0);
        assert_eq!(w.decay_floor.value.get(), 0.1);
        assert_eq!(w.base_scale.value.get(), 10.0);
        assert_eq!(w.relevance_half_saturation.value.get(), 10.0);
        assert_eq!(w.explore_tail_fraction.value.get(), 0.25);
        assert_eq!(w.retrieve_depth.value.get(), 3.0);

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

        assert_eq!(w.activation_weight.value.get(), 0.25);
        assert!(matches!(
            w.activation_weight.provenance,
            Provenance::File(_)
        ));
        // untouched keys still fall through to the default layer
        assert_eq!(w.veracity_weight.value.get(), 1.0);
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

        assert_eq!(w.decay_half_life_snapshots.value.get(), 12.5);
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
        assert_eq!(w.ucb_c.value.get(), 2.0);

        let mut c2 = defaults_cascade();
        c2.push(Layer::from_pairs(
            vec![("HYLLA_WEIGHTS__UCB_C".to_owned(), "3".to_owned())].into_iter(),
        ));
        assert_eq!(resolve_weights_config(&c2).unwrap().ucb_c.value.get(), 3.0);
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
        assert_eq!(resolve_weights_config(&c).unwrap().ucb_c.value.get(), 0.0);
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
    fn zero_base_scale_is_a_loud_out_of_domain_never_a_divide_by_zero() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(
                &WEIGHTS_DEFAULTS_TOML.replace("base_scale = 10.0", "base_scale = 0.0"),
            )
            .unwrap(),
        );
        let err = resolve_weights_config(&c).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::WeightOutOfDomain { key, value, domain }
                if key == "weights.base_scale"
                    && value == 0.0
                    && domain == "> 0.0, and non-zero + finite as f32"
        ));
    }

    #[test]
    fn zero_relevance_half_saturation_is_a_loud_out_of_domain_never_a_divide_by_zero() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(&WEIGHTS_DEFAULTS_TOML.replace(
                "relevance_half_saturation = 10.0",
                "relevance_half_saturation = 0.0",
            ))
            .unwrap(),
        );
        let err = resolve_weights_config(&c).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::WeightOutOfDomain { key, value, domain }
                if key == "weights.relevance_half_saturation" && value == 0.0 && domain == "> 0.0 (finite)"
        ));
    }

    #[test]
    fn an_explore_tail_fraction_above_one_is_a_loud_out_of_domain() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(&WEIGHTS_DEFAULTS_TOML.replace(
                "explore_tail_fraction = 0.25",
                "explore_tail_fraction = 1.5",
            ))
            .unwrap(),
        );
        let err = resolve_weights_config(&c).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::WeightOutOfDomain { key, value, domain }
                if key == "weights.explore_tail_fraction" && value == 1.5 && domain == "[0.0, 1.0]"
        ));
    }

    /// A depth BELOW 1.0 asks the vector leg for fewer candidates than the
    /// caller's own `k`, which is a cap on the caller's request that no field on
    /// the page can report: `truncated` means the pipeline saw more than it
    /// served, and here it saw LESS. Refusing the declaration is the only place
    /// the miss has a name.
    #[test]
    fn a_retrieve_depth_below_one_is_a_loud_out_of_domain() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(
                &WEIGHTS_DEFAULTS_TOML.replace("retrieve_depth = 3.0", "retrieve_depth = 0.5"),
            )
            .unwrap(),
        );
        let err = resolve_weights_config(&c).unwrap_err();
        assert!(
            matches!(
                &err,
                ConfigError::WeightOutOfDomain { key, value, domain }
                    if key == "weights.retrieve_depth" && *value == 0.5 && *domain == ">= 1.0 (finite)"
            ),
            "{err:?}"
        );
    }

    /// A `base_scale` the served `f32` cannot carry leaves no order to read: the
    /// top of the range casts to `inf`, or the WHOLE range casts to `0.0`. The
    /// collapse is a property of the DECLARATION ALONE — no corpus involved — so
    /// the declaration is where it has a name.
    #[test]
    fn a_base_scale_the_served_f32_cannot_carry_is_a_loud_out_of_domain() {
        for declared in ["1e39", "1e300", "1e-46", "1e-300"] {
            let mut c = Cascade::new();
            c.push(
                Layer::defaults(
                    &WEIGHTS_DEFAULTS_TOML
                        .replace("base_scale = 10.0", &format!("base_scale = {declared}")),
                )
                .unwrap(),
            );
            let err = resolve_weights_config(&c).unwrap_err();
            assert!(
                matches!(&err, ConfigError::WeightOutOfDomain { key, .. } if key == "weights.base_scale"),
                "base_scale {declared} was accepted: {err:?}"
            );
        }
    }

    /// The other side: every `base_scale` the served type CAN carry stays
    /// accepted, so the refusal above cannot have taken a working declaration.
    #[test]
    fn every_base_scale_the_served_f32_can_carry_is_accepted() {
        for declared in ["1e-40", "1e-38", "0.5", "10.0", "1e38", "3.4e38"] {
            let mut c = Cascade::new();
            c.push(
                Layer::defaults(
                    &WEIGHTS_DEFAULTS_TOML
                        .replace("base_scale = 10.0", &format!("base_scale = {declared}")),
                )
                .unwrap(),
            );
            assert!(
                resolve_weights_config(&c).is_ok(),
                "base_scale {declared} was refused"
            );
        }
    }

    /// The other side: `1.0` declares "retrieve exactly the caller's `k`", which
    /// narrows exploration to the served window and is a legitimate choice —
    /// the refusal above must not take it.
    #[test]
    fn a_retrieve_depth_of_exactly_one_is_accepted() {
        let mut c = Cascade::new();
        c.push(
            Layer::defaults(
                &WEIGHTS_DEFAULTS_TOML.replace("retrieve_depth = 3.0", "retrieve_depth = 1.0"),
            )
            .unwrap(),
        );
        assert_eq!(
            resolve_weights_config(&c)
                .unwrap()
                .retrieve_depth
                .value
                .get(),
            1.0
        );
    }

    #[test]
    fn the_pipeline_keys_are_declarable_through_the_env_layer() {
        let mut c = defaults_cascade();
        c.push(Layer::from_pairs(
            vec![
                (
                    "HYLLA_WEIGHTS__RELEVANCE_HALF_SATURATION".to_owned(),
                    "4.5".to_owned(),
                ),
                (
                    "HYLLA_WEIGHTS__EXPLORE_TAIL_FRACTION".to_owned(),
                    "0.0".to_owned(),
                ),
                ("HYLLA_WEIGHTS__RETRIEVE_DEPTH".to_owned(), "1.0".to_owned()),
            ]
            .into_iter(),
        ));
        let w = resolve_weights_config(&c).unwrap();
        assert_eq!(w.relevance_half_saturation.value.get(), 4.5);
        assert_eq!(w.explore_tail_fraction.value.get(), 0.0);
        assert_eq!(w.retrieve_depth.value.get(), 1.0);
        assert_eq!(
            w.retrieve_depth.provenance,
            Provenance::Env("HYLLA_WEIGHTS__RETRIEVE_DEPTH".to_owned())
        );
    }

    #[test]
    fn base_scale_is_declarable_through_the_env_layer() {
        let mut c = defaults_cascade();
        c.push(Layer::from_pairs(
            vec![("HYLLA_WEIGHTS__BASE_SCALE".to_owned(), "2.5".to_owned())].into_iter(),
        ));
        let w = resolve_weights_config(&c).unwrap();
        assert_eq!(w.base_scale.value.get(), 2.5);
        assert_eq!(
            w.base_scale.provenance,
            Provenance::Env("HYLLA_WEIGHTS__BASE_SCALE".to_owned())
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
            resolve_weights_config(&c)
                .unwrap()
                .veracity_weight
                .value
                .get(),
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
        assert_eq!(w.veracity_weight.value.get(), 0.3);
        assert_eq!(
            w.veracity_weight.provenance,
            Provenance::Env("HYLLA_WEIGHTS__VERACITY_WEIGHT".to_owned())
        );
    }
}
