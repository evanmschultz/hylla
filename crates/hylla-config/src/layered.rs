//! One layered lookup, reused by every key space that has both a stored
//! override and a shipped declaration.
//!
//! Built once and called from each consumer rather than re-derived per key
//! space: precedence duplicated is precedence that drifts, and a second
//! implementation would eventually disagree about which layer wins.

use crate::ConfigError;
use crate::provenance::{Provenance, Resolved};

/// Resolve one key across settings.db, a declaration layer, and the builtin.
///
/// Most-specific PRESENT layer wins and reports itself, so a caller can always
/// answer "which layer served this" instead of guessing.
///
/// `declaration` arrives already [`Resolved`] because it comes from the config
/// cascade, which may itself have served the value from a file OR an env
/// override; stamping a layer here would report a provenance the value does not
/// have. A caller with no declaration layer for its key space passes `None`,
/// which is a correct call rather than a defect.
///
/// An ABSENT upper layer is a miss IN THAT LAYER ONLY: resolution continues
/// downward, which is what makes deleting a settings override restore the
/// builtin under a user-named profile exactly as under the default one. The
/// builtin is a layer every profile can reach, never a property of one profile.
/// Cross-PROFILE borrowing is a different thing and stays forbidden — it never
/// enters here, because the caller resolves its own profile's settings value
/// before this call.
///
/// # Errors
///
/// [`ConfigError::MissingKey`] naming `key` when EVERY supplied layer misses.
/// Substituting anything here would be the silent shadowing HYLLA.md §3
/// forbids, so there is no fallback value.
pub fn resolve_layered<T>(
    key: &str,
    builtin: Option<T>,
    declaration: Option<Resolved<T>>,
    settings: Option<T>,
) -> Result<Resolved<T>, ConfigError> {
    if let Some(value) = settings {
        return Ok(Resolved {
            value,
            provenance: Provenance::Settings(key.to_owned()),
        });
    }
    if let Some(resolved) = declaration {
        return Ok(resolved);
    }
    if let Some(value) = builtin {
        return Ok(Resolved {
            value,
            provenance: Provenance::Default,
        });
    }
    Err(ConfigError::MissingKey(key.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    use camino::Utf8PathBuf;

    const KEY: &str = "prompts.rust-project.code.Function.summarize";

    fn declared(value: &str) -> Option<Resolved<String>> {
        Some(Resolved {
            value: value.to_owned(),
            provenance: Provenance::File(Utf8PathBuf::from("/etc/hylla/prompts.toml")),
        })
    }

    #[test]
    fn layered_settings_row_shadows_every_lower_layer() {
        let got = resolve_layered(
            KEY,
            Some("builtin".to_owned()),
            declared("declaration"),
            Some("stored".to_owned()),
        )
        .expect("a present settings value resolves");

        assert_eq!(got.value, "stored");
        assert_eq!(got.provenance, Provenance::Settings(KEY.to_owned()));
    }

    #[test]
    fn layered_absent_settings_falls_to_the_declaration_keeping_its_provenance() {
        let got = resolve_layered(
            KEY,
            Some("builtin".to_owned()),
            declared("declaration"),
            None,
        )
        .expect("a present declaration resolves");

        assert_eq!(got.value, "declaration");
        assert_eq!(
            got.provenance,
            Provenance::File(Utf8PathBuf::from("/etc/hylla/prompts.toml"))
        );
    }

    /// The arm that makes the builtin a LAYER: a fully profile-qualified key
    /// with no stored row must still reach it, or deleting an override would
    /// break a named profile while leaving the default one working.
    #[test]
    fn layered_both_upper_layers_absent_reaches_the_builtin() {
        let got = resolve_layered(KEY, Some("builtin".to_owned()), None, None)
            .expect("an absent upper layer is not a terminal miss");

        assert_eq!(got.value, "builtin");
        assert_eq!(got.provenance, Provenance::Default);
    }

    /// A prompt-body caller has no declaration layer at all; passing `None`
    /// there must resolve, not error.
    #[test]
    fn layered_no_declaration_layer_still_resolves_settings_over_builtin() {
        let got = resolve_layered(
            KEY,
            Some("builtin".to_owned()),
            None,
            Some("stored".to_owned()),
        )
        .expect("settings over builtin with no middle layer");

        assert_eq!(got.value, "stored");
        assert_eq!(got.provenance, Provenance::Settings(KEY.to_owned()));
    }

    #[test]
    fn layered_every_layer_missing_fails_loud_naming_the_key() {
        let err = resolve_layered::<String>(KEY, None, None, None)
            .expect_err("no layer supplied a value");

        match err {
            ConfigError::MissingKey(key) => assert_eq!(key, KEY),
            other => panic!("expected MissingKey, got {other:?}"),
        }
        assert!(
            err_text(KEY).contains(KEY),
            "the rendered error must name the exact key"
        );
    }

    fn err_text(key: &str) -> String {
        resolve_layered::<String>(key, None, None, None)
            .expect_err("no layer supplied a value")
            .to_string()
    }
}
