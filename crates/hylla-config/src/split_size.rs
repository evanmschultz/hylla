//! The declared content-split size, in CHARACTERS (DL-319, DL-320).
//!
//! Hylla compiles NO split limit. The number ships as an editable definition
//! layer and the resolver only reads the cascade, so an operator overrides it
//! globally in TOML or per ingest at the call site. A compiled fallback would
//! be unoverridable by declaration and is forbidden even at the value we would
//! pick.
//!
//! CHARACTERS, not tokens or bytes: the split size IS node parsing size, so it
//! must be a property of the text a user can reason about without knowing which
//! tokenizer a model happens to use.

use std::num::NonZeroUsize;

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// Shipped definition carrying the ONLY split number in the crate.
///
/// Sized well under the smallest embedding context we route to, because the
/// character→token ratio is language-dependent and a piece that still overflows
/// costs a whole ingest. Operators on other routes are expected to edit it.
pub const SPLIT_DEFAULTS_TOML: &str = "\
[ingest.split]
max_chars = 4000
";

/// Dotted cascade key for the global declaration.
pub const SPLIT_MAX_CHARS_KEY: &str = "ingest.split.max_chars";

/// Resolve the global content-split size in characters.
///
/// Resolved as `i64` so a zero or negative declaration is a keyed
/// [`ConfigError::InvalidCap`] naming the rule that broke, rather than a
/// generic deserialize failure. Absent from every layer is
/// [`ConfigError::MissingKey`] — never an unlimited unit.
///
/// # Errors
/// [`ConfigError::MissingKey`] when no layer declares the key;
/// [`ConfigError::InvalidCap`] when the declared value is not positive.
pub fn resolve_split_max_chars(cascade: &Cascade) -> Result<Resolved<NonZeroUsize>, ConfigError> {
    let raw: Resolved<i64> = cascade.resolve(SPLIT_MAX_CHARS_KEY)?;
    let size = usize::try_from(raw.value)
        .ok()
        .and_then(NonZeroUsize::new)
        .ok_or(ConfigError::InvalidCap {
            key: SPLIT_MAX_CHARS_KEY.to_owned(),
            value: raw.value,
        })?;
    Ok(Resolved {
        value: size,
        provenance: raw.provenance,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn definition_cascade() -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(SPLIT_DEFAULTS_TOML).expect("valid definition toml"));
        c
    }

    #[test]
    fn definition_resolves_a_concrete_positive_size_with_default_provenance() {
        let size = resolve_split_max_chars(&definition_cascade()).expect("definition answers");
        assert_eq!(size.value.get(), 4000);
        assert_eq!(size.provenance, Provenance::Default);
    }

    #[test]
    fn a_global_declaration_overrides_the_shipped_definition() {
        let mut c = definition_cascade();
        c.push(Layer::defaults("[ingest.split]\nmax_chars = 120\n").expect("valid toml"));
        let size = resolve_split_max_chars(&c).expect("declaration answers");
        assert_eq!(size.value.get(), 120, "the user's number, not ours");
    }

    #[test]
    fn zero_and_negative_are_loud_rather_than_clamped() {
        for declared in ["0", "-1"] {
            let mut c = Cascade::new();
            c.push(
                Layer::defaults(&format!("[ingest.split]\nmax_chars = {declared}\n"))
                    .expect("valid toml"),
            );
            assert!(
                matches!(
                    resolve_split_max_chars(&c),
                    Err(ConfigError::InvalidCap { ref key, .. }) if key == SPLIT_MAX_CHARS_KEY
                ),
                "max_chars = {declared} must be refused, never clamped"
            );
        }
    }

    #[test]
    fn an_undeclared_size_is_missing_rather_than_unlimited() {
        assert!(matches!(
            resolve_split_max_chars(&Cascade::new()),
            Err(ConfigError::MissingKey(_))
        ));
    }
}
