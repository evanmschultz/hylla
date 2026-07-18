//! `SkillDef` — the TOML-authored policy a skill run executes.
//!
//! A skill def carries no seed [`hylla_model::NodeId`]s of its own (those are
//! supplied by the caller at run time — typically the result of a prior
//! `hylla_search` call — because a `NodeId` can only be constructed via
//! `NodeIdBuilder` against a specific artifact, and a skill def is meant to be
//! reusable across artifacts). What it fixes is the *policy*: which scope
//! key to resolve (see [`crate::scope::ScopeProvider`]), how many nodes the
//! bounded BFS may visit before it must report truncation, and which edge
//! kinds the walk is allowed to traverse.

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors constructing a [`SkillDef`] from its TOML source.
#[derive(Debug, Error)]
pub enum SkillDefError {
    /// The TOML input did not deserialize into the `SkillDef` shape.
    #[error("skill definition TOML failed to parse: {0}")]
    Toml(#[from] toml::de::Error),
    /// `name` is required so a skill result can cite which skill def produced
    /// it.
    #[error("skill definition name must not be empty")]
    EmptyName,
    /// `scope_key` is required — it is the only thing a skill def uses to ask
    /// a [`crate::scope::ScopeProvider`] for a concrete `Scope`.
    #[error("skill definition scope_key must not be empty")]
    EmptyScopeKey,
    /// `bound` gates the BFS: zero would mean "visit nothing", which is
    /// never a useful skill def and almost certainly a config mistake —
    /// reject it loudly at parse time rather than silently returning an empty
    /// group later.
    #[error("skill definition bound must be greater than zero")]
    ZeroBound,
    /// A `checks` entry is empty/blank. NAME-EXISTENCE is a RUN-time concern
    /// (see [`crate::CheckRunError::UnknownCheck`], resolved against a
    /// [`crate::CheckRegistry`] — `from_toml` stays registry-free, DL-56
    /// FORK-B), but a blank name can never name any check and is a config
    /// typo — reject it loudly at parse rather than dispatch an unresolvable
    /// empty name later.
    #[error("skill definition checks[] must not contain an empty/blank name")]
    BlankCheckName,
}

/// A named, reusable skill policy: how far to walk the graph and along
/// which edge kinds, once a caller supplies scope + seeds.
///
/// `bound` is kept private with a [`SkillDef::bound`] accessor returning
/// [`NonZeroU32`] so every other module in this crate can rely on "a
/// `SkillDef` in hand already has a valid bound" without re-checking —
/// [`SkillDef::from_toml`] is the only public constructor and it enforces the
/// invariant once, at the boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillDef {
    /// Human-readable skill name, echoed back so a skill result is
    /// traceable to the policy that produced it.
    pub name: String,
    /// The key a [`crate::scope::ScopeProvider`] resolves into a concrete
    /// `Scope` — deliberately opaque to this crate (see that module's doc
    /// for why there is no hardcoded switch on this string anywhere here).
    pub scope_key: String,
    /// Edge kinds the BFS may traverse; empty means "no filter, traverse
    /// every kind" (the same "empty allow-list is permissive" convention
    /// `hylla_model::NodeQuery::kinds` uses).
    #[serde(default)]
    pub edge_kinds: Vec<String>,
    /// Named graph-checks this skill runs ALONGSIDE the bounded pull (DL-56):
    /// a check-pack composed by NAME, resolved at run time against a
    /// [`crate::CheckRegistry`] the caller supplies — this crate stays
    /// provider-pure and never links a concrete check impl. Empty (the
    /// `#[serde(default)]` case) = no checks: the skill is byte-identical to a
    /// pre-DL-56 pull (back-compat lock). Name-existence is deliberately NOT
    /// validated here (a `SkillDef` is reusable across spawns whose registries
    /// differ) — an unknown name is a fail-loud [`crate::CheckRunError::UnknownCheck`]
    /// at the run boundary, never a silent skip (FORK-B).
    #[serde(default)]
    pub checks: Vec<String>,
    bound: u32,
}

impl SkillDef {
    /// Parses and validates a skill def from its TOML source.
    ///
    /// # Errors
    /// [`SkillDefError::Toml`] if the input does not deserialize; the other
    /// variants if it deserializes but violates a field invariant (empty
    /// `name`/`scope_key`, or `bound == 0`).
    pub fn from_toml(input: &str) -> Result<Self, SkillDefError> {
        let skill_def: SkillDef = toml::from_str(input)?;
        skill_def.validate()?;
        Ok(skill_def)
    }

    fn validate(&self) -> Result<(), SkillDefError> {
        if self.name.trim().is_empty() {
            return Err(SkillDefError::EmptyName);
        }
        if self.scope_key.trim().is_empty() {
            return Err(SkillDefError::EmptyScopeKey);
        }
        if self.bound == 0 {
            return Err(SkillDefError::ZeroBound);
        }
        if self.checks.iter().any(|c| c.trim().is_empty()) {
            return Err(SkillDefError::BlankCheckName);
        }
        Ok(())
    }

    /// The BFS node bound, guaranteed non-zero by [`SkillDef::from_toml`]'s
    /// validation.
    pub fn bound(&self) -> NonZeroU32 {
        NonZeroU32::new(self.bound).expect("SkillDef::from_toml enforces bound != 0")
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const VALID: &str = r#"
        name = "trace-imports"
        scope_key = "primary"
        edge_kinds = ["imports"]
        bound = 50
    "#;

    #[test]
    fn parses_a_well_formed_skill_def() {
        let skill_def = SkillDef::from_toml(VALID).expect("parse");
        assert_eq!(skill_def.name, "trace-imports");
        assert_eq!(skill_def.scope_key, "primary");
        assert_eq!(skill_def.edge_kinds, vec!["imports".to_string()]);
        assert_eq!(skill_def.bound().get(), 50);
    }

    #[test]
    fn edge_kinds_defaults_to_empty_when_omitted() {
        let skill_def = SkillDef::from_toml(
            r#"
            name = "walk-everything"
            scope_key = "primary"
            bound = 10
        "#,
        )
        .expect("parse");
        assert!(skill_def.edge_kinds.is_empty());
    }

    #[test]
    fn malformed_toml_is_rejected() {
        let err = SkillDef::from_toml("not = [valid").unwrap_err();
        assert!(matches!(err, SkillDefError::Toml(_)));
    }

    #[test]
    fn empty_name_is_rejected() {
        let err = SkillDef::from_toml(
            r#"
            name = ""
            scope_key = "primary"
            bound = 10
        "#,
        )
        .unwrap_err();
        assert!(matches!(err, SkillDefError::EmptyName));
    }

    #[test]
    fn empty_scope_key_is_rejected() {
        let err = SkillDef::from_toml(
            r#"
            name = "x"
            scope_key = ""
            bound = 10
        "#,
        )
        .unwrap_err();
        assert!(matches!(err, SkillDefError::EmptyScopeKey));
    }

    #[test]
    fn checks_default_to_empty_when_omitted() {
        // Back-compat lock: a pre-DL-56 skill def (no `checks` key) parses to an
        // empty check-pack, so it is byte-identical to a plain bounded pull.
        let skill_def = SkillDef::from_toml(VALID).expect("parse");
        assert!(skill_def.checks.is_empty());
    }

    #[test]
    fn checks_are_parsed_registry_free() {
        // `from_toml` never resolves names against a registry (FORK-B) — an
        // unknown-but-non-blank name parses fine; existence is a run-time error.
        let skill_def = SkillDef::from_toml(
            r#"
            name = "audit"
            scope_key = "primary"
            bound = 50
            checks = ["tier2.resource-acquire-without-release", "not.a.real.check"]
        "#,
        )
        .expect("parse");
        assert_eq!(
            skill_def.checks,
            vec![
                "tier2.resource-acquire-without-release".to_string(),
                "not.a.real.check".to_string()
            ]
        );
    }

    #[test]
    fn blank_check_name_is_rejected_at_parse() {
        let err = SkillDef::from_toml(
            r#"
            name = "audit"
            scope_key = "primary"
            bound = 50
            checks = ["ok", "   "]
        "#,
        )
        .unwrap_err();
        assert!(matches!(err, SkillDefError::BlankCheckName));
    }

    #[test]
    fn zero_bound_is_rejected() {
        let err = SkillDef::from_toml(
            r#"
            name = "x"
            scope_key = "primary"
            bound = 0
        "#,
        )
        .unwrap_err();
        assert!(matches!(err, SkillDefError::ZeroBound));
    }
}
