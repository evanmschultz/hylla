//! Vector search mode: exact unless the operator declares approximate.
//!
//! DL-345 item 6 fixes the absent-declaration behaviour — exact, never a
//! silent under-return — so no defaults layer carries these keys. The
//! approximate index trades recall for speed on large corpora; that trade is
//! the operator's to declare, together with its candidate budget, which has no
//! compiled value.

use std::num::NonZeroU32;

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Provenance;

/// Cascade key selecting `exact` or `approximate`.
pub const VECTOR_SEARCH_MODE_KEY: &str = "search.vector.mode";
/// Cascade key for the approximate index's candidate budget.
pub const VECTOR_SEARCH_CANDIDATES_KEY: &str = "search.vector.candidates";

/// The declared vector search mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VectorSearchDeclaration {
    /// Every open row scored; the absent-declaration mode.
    Exact,
    /// ANN index lookup spending `candidates` index rows before filtering.
    Approximate {
        /// Declared candidate budget, strictly positive.
        candidates: NonZeroU32,
    },
}

/// The resolved declaration plus the layer that declared its mode; `None`
/// when nothing did, so a report can say exact was not chosen by anyone.
#[derive(Debug, Clone, PartialEq, Eq)]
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
/// `exact`/`approximate`; [`ConfigError::MissingKey`] naming
/// [`VECTOR_SEARCH_CANDIDATES_KEY`] when approximate is declared without its
/// budget; [`ConfigError::InvalidCap`] for a budget outside `1..=u32::MAX`;
/// [`ConfigError::VectorSearchParameterWithoutApproximate`] when a budget is
/// declared but approximate is not, since the operator believes a knob is set
/// that nothing reads; [`ConfigError::Deserialize`] for a wrongly typed value.
pub fn resolve_vector_search(cascade: &Cascade) -> Result<VectorSearchConfig, ConfigError> {
    let mode = cascade.resolve_optional::<String>(VECTOR_SEARCH_MODE_KEY)?;
    let candidates = cascade.resolve_optional::<i64>(VECTOR_SEARCH_CANDIDATES_KEY)?;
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
    let mode = match (approximate, candidates) {
        (false, None) => VectorSearchDeclaration::Exact,
        (false, Some(_)) => {
            return Err(ConfigError::VectorSearchParameterWithoutApproximate {
                key: VECTOR_SEARCH_CANDIDATES_KEY.to_owned(),
            });
        }
        (true, None) => {
            return Err(ConfigError::MissingKey(
                VECTOR_SEARCH_CANDIDATES_KEY.to_owned(),
            ));
        }
        (true, Some(raw)) => {
            let candidates = u32::try_from(raw.value)
                .ok()
                .and_then(NonZeroU32::new)
                .ok_or_else(|| ConfigError::InvalidCap {
                    key: VECTOR_SEARCH_CANDIDATES_KEY.to_owned(),
                    value: raw.value,
                })?;
            VectorSearchDeclaration::Approximate { candidates }
        }
    };
    Ok(VectorSearchConfig { mode, declared_by })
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

    #[test]
    fn no_declaration_resolves_exact_declared_by_nobody() {
        let resolved = resolve_vector_search(&cascade("")).expect("resolves");
        assert_eq!(resolved.mode, VectorSearchDeclaration::Exact);
        assert_eq!(resolved.declared_by, None);
    }

    #[test]
    fn approximate_is_selected_only_by_declaration() {
        let resolved = resolve_vector_search(&cascade(
            "[search.vector]\nmode = \"approximate\"\ncandidates = 256\n",
        ))
        .expect("resolves");
        assert_eq!(
            resolved.mode,
            VectorSearchDeclaration::Approximate {
                candidates: NonZeroU32::new(256).unwrap()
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
            vec![
                (
                    "HYLLA_SEARCH__VECTOR__MODE".to_owned(),
                    "approximate".to_owned(),
                ),
                (
                    "HYLLA_SEARCH__VECTOR__CANDIDATES".to_owned(),
                    "64".to_owned(),
                ),
            ]
            .into_iter(),
        ));
        let resolved = resolve_vector_search(&c).expect("resolves");
        assert!(matches!(
            resolved.mode,
            VectorSearchDeclaration::Approximate { candidates } if candidates.get() == 64
        ));
        assert_eq!(
            resolved.declared_by,
            Some(Provenance::Env("HYLLA_SEARCH__VECTOR__MODE".to_owned()))
        );
    }

    #[test]
    fn approximate_without_candidates_is_a_missing_key() {
        let err = resolve_vector_search(&cascade("[search.vector]\nmode = \"approximate\"\n"))
            .unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(k) if k == VECTOR_SEARCH_CANDIDATES_KEY));
    }

    #[test]
    fn candidates_without_approximate_is_refused() {
        for toml in [
            "[search.vector]\ncandidates = 64\n",
            "[search.vector]\nmode = \"exact\"\ncandidates = 64\n",
        ] {
            let err = resolve_vector_search(&cascade(toml)).unwrap_err();
            assert!(
                matches!(&err, ConfigError::VectorSearchParameterWithoutApproximate { key } if key == VECTOR_SEARCH_CANDIDATES_KEY),
                "{toml}: {err:?}"
            );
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
            let toml = format!("[search.vector]\nmode = \"approximate\"\ncandidates = {bad}\n");
            let err = resolve_vector_search(&cascade(&toml)).unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidCap { key, .. } if key == VECTOR_SEARCH_CANDIDATES_KEY),
                "{bad}: {err:?}"
            );
        }
    }
}
