//! Declared size limits on the work board: in CHARACTERS, what a writer puts on
//! it (titles, bodies and caller-chosen keys); in CARDS, how many one read of
//! card assignments may name.
//!
//! No limit is compiled. The numbers ship as an editable definition layer and
//! the resolver only reads the cascade; an absent key is a loud missing key,
//! never an unlimited field.

use std::num::NonZeroUsize;

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// Shipped definition carrying the ONLY work-limit numbers in the crate.
///
/// A title is the one line a phone notification shows. A body is a full
/// explanation a person reads, not a document. A key names a card in an id path.
/// One assignment read costs a few row reads per card it names, and its reply holds
/// every duty on each; 200 cards is more than a whole working column, so a caller
/// asking about the cards it holds is never refused, while one reply stays a size
/// a single MCP message carries.
pub const WORK_LIMITS_DEFAULTS_TOML: &str = "\
[work.limits]
title_max_chars = 200
body_max_chars = 20000
key_max_chars = 200
assignment_read_max_cards = 200
";

/// Cascade key for the title limit.
pub const WORK_TITLE_MAX_CHARS_KEY: &str = "work.limits.title_max_chars";
/// Cascade key for the body limit.
pub const WORK_BODY_MAX_CHARS_KEY: &str = "work.limits.body_max_chars";
/// Cascade key for the caller-chosen key limit.
pub const WORK_KEY_MAX_CHARS_KEY: &str = "work.limits.key_max_chars";
/// Cascade key for the most cards one assignment read may name.
pub const WORK_ASSIGNMENT_READ_MAX_CARDS_KEY: &str = "work.limits.assignment_read_max_cards";

/// The resolved limits, each with its layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkLimitsDecl {
    /// Longest title, in characters.
    pub title_max_chars: Resolved<NonZeroUsize>,
    /// Longest body, in characters.
    pub body_max_chars: Resolved<NonZeroUsize>,
    /// Longest caller-chosen key, in characters.
    pub key_max_chars: Resolved<NonZeroUsize>,
    /// Most cards one assignment read may name.
    pub assignment_read_max_cards: Resolved<NonZeroUsize>,
}

fn positive(cascade: &Cascade, key: &str) -> Result<Resolved<NonZeroUsize>, ConfigError> {
    let raw: Resolved<i64> = cascade.resolve(key)?;
    let value = usize::try_from(raw.value)
        .ok()
        .and_then(NonZeroUsize::new)
        .ok_or(ConfigError::InvalidCap {
            key: key.to_owned(),
            value: raw.value,
        })?;
    Ok(Resolved {
        value,
        provenance: raw.provenance,
    })
}

/// Resolve the work-board size limits.
///
/// # Errors
/// [`ConfigError::MissingKey`] when a limit is undeclared;
/// [`ConfigError::InvalidCap`] naming the key when one is not positive.
pub fn resolve_work_limits(cascade: &Cascade) -> Result<WorkLimitsDecl, ConfigError> {
    Ok(WorkLimitsDecl {
        title_max_chars: positive(cascade, WORK_TITLE_MAX_CHARS_KEY)?,
        body_max_chars: positive(cascade, WORK_BODY_MAX_CHARS_KEY)?,
        key_max_chars: positive(cascade, WORK_KEY_MAX_CHARS_KEY)?,
        assignment_read_max_cards: positive(cascade, WORK_ASSIGNMENT_READ_MAX_CARDS_KEY)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn over(defs: &str) -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(defs).expect("valid toml"));
        c
    }

    #[test]
    fn the_definition_resolves_every_limit() {
        let d = resolve_work_limits(&over(WORK_LIMITS_DEFAULTS_TOML)).expect("definition");
        assert_eq!(d.title_max_chars.value.get(), 200);
        assert_eq!(d.body_max_chars.value.get(), 20000);
        assert_eq!(d.key_max_chars.value.get(), 200);
        assert_eq!(d.assignment_read_max_cards.value.get(), 200);
        assert_eq!(d.body_max_chars.provenance, Provenance::Default);
    }

    #[test]
    fn a_declaration_overrides_the_definition() {
        let mut c = over(WORK_LIMITS_DEFAULTS_TOML);
        c.push(Layer::defaults("[work.limits]\ntitle_max_chars = 40\n").expect("toml"));
        let d = resolve_work_limits(&c).expect("declared");
        assert_eq!(d.title_max_chars.value.get(), 40);
    }

    #[test]
    fn zero_or_negative_is_refused_naming_the_key() {
        for bad in ["0", "-1"] {
            let c = over(
                &WORK_LIMITS_DEFAULTS_TOML
                    .replace("body_max_chars = 20000", &format!("body_max_chars = {bad}")),
            );
            assert!(
                matches!(
                    resolve_work_limits(&c),
                    Err(ConfigError::InvalidCap { ref key, .. }) if key == WORK_BODY_MAX_CHARS_KEY
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn an_undeclared_limit_is_missing_rather_than_unlimited() {
        let c = over("[work.limits]\ntitle_max_chars = 5\nbody_max_chars = 5\n");
        assert!(matches!(
            resolve_work_limits(&c),
            Err(ConfigError::MissingKey(key)) if key == WORK_KEY_MAX_CHARS_KEY
        ));
    }

    #[test]
    fn the_definition_asset_holds_the_only_numbers() {
        let src = include_str!("work_limits.rs");
        let prod = src.split("#[cfg(test)]").next().expect("prod half");
        let rust_only = prod.replace(WORK_LIMITS_DEFAULTS_TOML, "");
        assert!(!rust_only.contains("20000"));
    }
}
