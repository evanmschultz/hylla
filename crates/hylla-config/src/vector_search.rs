//! Vector search mode: exact unless the operator declares approximate.
//!
//! DL-345 item 6 fixes the absent-declaration behaviour — exact, never a
//! silent under-return — so no defaults layer carries these keys. The
//! approximate index trades recall and disk for speed on large corpora; that
//! trade is the operator's to declare, together with its candidate budget and
//! every parameter the index is built with, none of which has a compiled value.

use std::num::NonZeroU32;

use hylla_model::{AnnIndexParamError, AnnIndexParams, NeighborCompression};

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Provenance;

/// Cascade key selecting `exact` or `approximate`.
pub const VECTOR_SEARCH_MODE_KEY: &str = "search.vector.mode";
/// Cascade key for the approximate index's candidate budget.
pub const VECTOR_SEARCH_CANDIDATES_KEY: &str = "search.vector.candidates";
const SEARCH_L_KEY: &str = "search.vector.search_l";
const INSERT_L_KEY: &str = "search.vector.insert_l";
const MAX_NEIGHBORS_KEY: &str = "search.vector.max_neighbors";
const ALPHA_KEY: &str = "search.vector.alpha";
const COMPRESS_NEIGHBORS_KEY: &str = "search.vector.compress_neighbors";

/// Every cascade key the approximate index is built from, each required when
/// approximate is declared and refused when it is not.
pub const VECTOR_INDEX_KEYS: [&str; 5] = [
    SEARCH_L_KEY,
    INSERT_L_KEY,
    MAX_NEIGHBORS_KEY,
    ALPHA_KEY,
    COMPRESS_NEIGHBORS_KEY,
];

/// The declared vector search mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VectorSearchDeclaration {
    /// Every open row scored, and no ANN index is kept; the
    /// absent-declaration mode.
    Exact,
    /// ANN index lookup spending `candidates` index rows before filtering,
    /// against an index built with `index`.
    Approximate {
        /// Declared candidate budget, strictly positive.
        candidates: NonZeroU32,
        /// Declared build parameters of the index.
        index: AnnIndexParams,
    },
}

/// The resolved declaration plus the layer that declared its mode; `None`
/// when nothing did, so a report can say exact was not chosen by anyone.
#[derive(Debug, Clone, PartialEq)]
pub struct VectorSearchConfig {
    /// What vector search runs.
    pub mode: VectorSearchDeclaration,
    /// Layer that set [`VECTOR_SEARCH_MODE_KEY`], if any.
    pub declared_by: Option<Provenance>,
}

/// Resolve the vector search declaration from `cascade`.
///
/// # Errors
/// [`ConfigError::UnsupportedVectorSearchMode`] for a mode other than
/// `exact`/`approximate`; [`ConfigError::MissingKey`] naming the first of
/// [`VECTOR_SEARCH_CANDIDATES_KEY`] and [`VECTOR_INDEX_KEYS`] approximate is
/// declared without; [`ConfigError::InvalidCap`] for a budget or integer index
/// parameter outside `1..=` its ceiling;
/// [`ConfigError::InvalidVectorIndexParameter`] for a non-positive `alpha` or
/// an unknown compression; [`ConfigError::VectorSearchParameterWithoutApproximate`]
/// when any of those keys is declared but approximate is not, since the
/// operator believes a knob is set that nothing reads;
/// [`ConfigError::Deserialize`] for a wrongly typed value.
pub fn resolve_vector_search(cascade: &Cascade) -> Result<VectorSearchConfig, ConfigError> {
    let mode = cascade.resolve_optional::<String>(VECTOR_SEARCH_MODE_KEY)?;
    let declared_by = mode.as_ref().map(|m| m.provenance.clone());
    let approximate = match mode.as_ref().map(|m| m.value.as_str()) {
        None | Some("exact") => false,
        Some("approximate") => true,
        Some(other) => {
            return Err(ConfigError::UnsupportedVectorSearchMode {
                value: other.to_owned(),
            });
        }
    };
    if !approximate {
        for key in std::iter::once(VECTOR_SEARCH_CANDIDATES_KEY).chain(VECTOR_INDEX_KEYS) {
            if cascade.resolve_optional::<toml::Value>(key)?.is_some() {
                return Err(ConfigError::VectorSearchParameterWithoutApproximate {
                    key: key.to_owned(),
                });
            }
        }
        return Ok(VectorSearchConfig {
            mode: VectorSearchDeclaration::Exact,
            declared_by,
        });
    }
    let candidates = required_positive(cascade, VECTOR_SEARCH_CANDIDATES_KEY, u32::MAX)?;
    let ceiling = AnnIndexParams::ENGINE_INT_MAX;
    let search_l = required_positive(cascade, SEARCH_L_KEY, ceiling)?;
    let insert_l = required_positive(cascade, INSERT_L_KEY, ceiling)?;
    let max_neighbors = required_positive(cascade, MAX_NEIGHBORS_KEY, ceiling)?;
    let alpha = cascade.resolve::<f64>(ALPHA_KEY)?.value;
    let compress = cascade.resolve::<String>(COMPRESS_NEIGHBORS_KEY)?.value;
    let compress_neighbors = NeighborCompression::parse(&compress).ok_or_else(|| {
        ConfigError::InvalidVectorIndexParameter {
            key: COMPRESS_NEIGHBORS_KEY.to_owned(),
            value: compress.clone(),
            reason: format!(
                "not one of {}",
                NeighborCompression::ALL
                    .map(NeighborCompression::as_str)
                    .join("|")
            ),
        }
    })?;
    let index = AnnIndexParams::new(search_l, insert_l, max_neighbors, alpha, compress_neighbors)
        .map_err(|err| match err {
        AnnIndexParamError::AlphaNotPositive => ConfigError::InvalidVectorIndexParameter {
            key: ALPHA_KEY.to_owned(),
            value: alpha.to_string(),
            reason: err.to_string(),
        },
        AnnIndexParamError::AboveEngineCeiling { param, max } => {
            ConfigError::InvalidVectorIndexParameter {
                key: format!("search.vector.{param}"),
                value: format!("> {max}"),
                reason: err.to_string(),
            }
        }
    })?;
    Ok(VectorSearchConfig {
        mode: VectorSearchDeclaration::Approximate { candidates, index },
        declared_by,
    })
}

/// A required integer in `1..=max`, refused by value otherwise.
fn required_positive(cascade: &Cascade, key: &str, max: u32) -> Result<NonZeroU32, ConfigError> {
    let raw = cascade.resolve::<i64>(key)?.value;
    u32::try_from(raw)
        .ok()
        .filter(|v| *v <= max)
        .and_then(NonZeroU32::new)
        .ok_or_else(|| ConfigError::InvalidCap {
            key: key.to_owned(),
            value: raw,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;

    fn cascade(toml: &str) -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(toml).expect("valid toml"));
        c
    }

    const INDEX_TOML: &str = "search_l = 400\ninsert_l = 70\nmax_neighbors = 32\n\
                              alpha = 1.2\ncompress_neighbors = \"float8\"\n";

    fn approximate_toml(candidates: &str) -> String {
        format!("[search.vector]\nmode = \"approximate\"\ncandidates = {candidates}\n{INDEX_TOML}")
    }

    fn declared_index() -> AnnIndexParams {
        let n = |v| NonZeroU32::new(v).unwrap();
        AnnIndexParams::new(n(400), n(70), n(32), 1.2, NeighborCompression::Float8).unwrap()
    }

    #[test]
    fn no_declaration_resolves_exact_declared_by_nobody() {
        let resolved = resolve_vector_search(&cascade("")).expect("resolves");
        assert_eq!(resolved.mode, VectorSearchDeclaration::Exact);
        assert_eq!(resolved.declared_by, None);
    }

    #[test]
    fn approximate_is_selected_only_by_declaration() {
        let resolved = resolve_vector_search(&cascade(&approximate_toml("256"))).expect("resolves");
        assert_eq!(
            resolved.mode,
            VectorSearchDeclaration::Approximate {
                candidates: NonZeroU32::new(256).unwrap(),
                index: declared_index(),
            }
        );
        assert_eq!(resolved.declared_by, Some(Provenance::Default));

        let exact = resolve_vector_search(&cascade("[search.vector]\nmode = \"exact\"\n")).unwrap();
        assert_eq!(exact.mode, VectorSearchDeclaration::Exact);
    }

    #[test]
    fn env_declares_approximate_through_the_standard_nesting() {
        let mut c = Cascade::new();
        c.push(Layer::from_pairs(
            [
                ("MODE", "approximate"),
                ("CANDIDATES", "64"),
                ("SEARCH_L", "400"),
                ("INSERT_L", "70"),
                ("MAX_NEIGHBORS", "32"),
                ("ALPHA", "1.2"),
                ("COMPRESS_NEIGHBORS", "float8"),
            ]
            .into_iter()
            .map(|(k, v)| (format!("HYLLA_SEARCH__VECTOR__{k}"), v.to_owned())),
        ));
        let resolved = resolve_vector_search(&c).expect("resolves");
        assert_eq!(
            resolved.mode,
            VectorSearchDeclaration::Approximate {
                candidates: NonZeroU32::new(64).unwrap(),
                index: declared_index(),
            }
        );
        assert_eq!(
            resolved.declared_by,
            Some(Provenance::Env("HYLLA_SEARCH__VECTOR__MODE".to_owned()))
        );
    }

    /// Every build parameter is required: dropping any one names that key.
    #[test]
    fn approximate_without_any_one_parameter_is_a_missing_key() {
        let full = approximate_toml("64");
        for key in std::iter::once(VECTOR_SEARCH_CANDIDATES_KEY).chain(VECTOR_INDEX_KEYS) {
            let leaf = key.rsplit('.').next().unwrap();
            let without: String = full
                .lines()
                .filter(|line| !line.starts_with(&format!("{leaf} =")))
                .map(|line| format!("{line}\n"))
                .collect();
            let err = resolve_vector_search(&cascade(&without)).unwrap_err();
            assert!(
                matches!(&err, ConfigError::MissingKey(k) if k == key),
                "{key}: {err:?}"
            );
        }
    }

    #[test]
    fn parameters_without_approximate_are_refused() {
        for key in std::iter::once(VECTOR_SEARCH_CANDIDATES_KEY).chain(VECTOR_INDEX_KEYS) {
            let leaf = key.rsplit('.').next().unwrap();
            for mode in ["", "mode = \"exact\"\n"] {
                let toml = format!("[search.vector]\n{mode}{leaf} = 64\n");
                let err = resolve_vector_search(&cascade(&toml)).unwrap_err();
                assert!(
                    matches!(&err, ConfigError::VectorSearchParameterWithoutApproximate { key: k } if k == key),
                    "{toml}: {err:?}"
                );
            }
        }
    }

    #[test]
    fn unknown_mode_is_refused_by_name() {
        let err =
            resolve_vector_search(&cascade("[search.vector]\nmode = \"fast\"\n")).unwrap_err();
        assert!(
            matches!(err, ConfigError::UnsupportedVectorSearchMode { value } if value == "fast")
        );
    }

    #[test]
    fn out_of_range_candidates_are_refused_never_clamped() {
        for bad in ["0", "-1", "4294967296"] {
            let err = resolve_vector_search(&cascade(&approximate_toml(bad))).unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidCap { key, .. } if key == VECTOR_SEARCH_CANDIDATES_KEY),
                "{bad}: {err:?}"
            );
        }
    }

    #[test]
    fn index_parameters_the_engine_would_misread_are_refused() {
        let base = approximate_toml("64");
        let swap = |from: &str, to: &str| cascade(&base.replace(from, to));
        for (from, to) in [
            ("search_l = 400", "search_l = 0"),
            ("insert_l = 70", "insert_l = -5"),
            ("max_neighbors = 32", "max_neighbors = 2147483648"),
        ] {
            let err = resolve_vector_search(&swap(from, to)).unwrap_err();
            assert!(
                matches!(err, ConfigError::InvalidCap { .. }),
                "{to}: {err:?}"
            );
        }
        assert!(resolve_vector_search(&swap("search_l = 400", "search_l = 2147483647")).is_ok());
        for (from, to, key) in [
            ("alpha = 1.2", "alpha = 0.0", ALPHA_KEY),
            ("alpha = 1.2", "alpha = -1.5", ALPHA_KEY),
            ("\"float8\"", "\"float4\"", COMPRESS_NEIGHBORS_KEY),
        ] {
            let err = resolve_vector_search(&swap(from, to)).unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidVectorIndexParameter { key: k, .. } if k == key),
                "{to}: {err:?}"
            );
        }
    }
}
