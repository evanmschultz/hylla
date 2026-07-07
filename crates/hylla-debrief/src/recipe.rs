//! `Recipe` — the TOML-authored policy a debrief run executes.
//!
//! A recipe carries no seed [`hylla_model::NodeId`]s of its own (those are
//! supplied by the caller at run time — typically the result of a prior
//! `hylla_search` call — because a `NodeId` can only be constructed via
//! `NodeIdBuilder` against a specific artifact, and a recipe is meant to be
//! reusable across artifacts). What it fixes is the *policy*: which scope
//! key to resolve (see [`crate::scope::ScopeProvider`]), how many nodes the
//! bounded BFS may visit before it must report truncation, and which edge
//! kinds the walk is allowed to traverse.

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors constructing a [`Recipe`] from its TOML source.
#[derive(Debug, Error)]
pub enum RecipeError {
    /// The TOML input did not deserialize into the `Recipe` shape.
    #[error("recipe TOML failed to parse: {0}")]
    Toml(#[from] toml::de::Error),
    /// `name` is required so a debrief result can cite which recipe produced
    /// it.
    #[error("recipe name must not be empty")]
    EmptyName,
    /// `scope_key` is required — it is the only thing a recipe uses to ask
    /// a [`crate::scope::ScopeProvider`] for a concrete `Scope`.
    #[error("recipe scope_key must not be empty")]
    EmptyScopeKey,
    /// `bound` gates the BFS: zero would mean "visit nothing", which is
    /// never a useful recipe and almost certainly a config mistake — reject
    /// it loudly at parse time rather than silently returning an empty
    /// group later.
    #[error("recipe bound must be greater than zero")]
    ZeroBound,
}

/// A named, reusable debrief policy: how far to walk the graph and along
/// which edge kinds, once a caller supplies scope + seeds.
///
/// `bound` is kept private with a [`Recipe::bound`] accessor returning
/// [`NonZeroU32`] so every other module in this crate can rely on "a
/// `Recipe` in hand already has a valid bound" without re-checking —
/// [`Recipe::from_toml`] is the only public constructor and it enforces the
/// invariant once, at the boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipe {
    /// Human-readable recipe name, echoed back so a debrief result is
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
    bound: u32,
}

impl Recipe {
    /// Parses and validates a recipe from its TOML source.
    ///
    /// # Errors
    /// [`RecipeError::Toml`] if the input does not deserialize; the other
    /// variants if it deserializes but violates a field invariant (empty
    /// `name`/`scope_key`, or `bound == 0`).
    pub fn from_toml(input: &str) -> Result<Self, RecipeError> {
        let recipe: Recipe = toml::from_str(input)?;
        recipe.validate()?;
        Ok(recipe)
    }

    fn validate(&self) -> Result<(), RecipeError> {
        if self.name.trim().is_empty() {
            return Err(RecipeError::EmptyName);
        }
        if self.scope_key.trim().is_empty() {
            return Err(RecipeError::EmptyScopeKey);
        }
        if self.bound == 0 {
            return Err(RecipeError::ZeroBound);
        }
        Ok(())
    }

    /// The BFS node bound, guaranteed non-zero by [`Recipe::from_toml`]'s
    /// validation.
    pub fn bound(&self) -> NonZeroU32 {
        NonZeroU32::new(self.bound).expect("Recipe::from_toml enforces bound != 0")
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
    fn parses_a_well_formed_recipe() {
        let recipe = Recipe::from_toml(VALID).expect("parse");
        assert_eq!(recipe.name, "trace-imports");
        assert_eq!(recipe.scope_key, "primary");
        assert_eq!(recipe.edge_kinds, vec!["imports".to_string()]);
        assert_eq!(recipe.bound().get(), 50);
    }

    #[test]
    fn edge_kinds_defaults_to_empty_when_omitted() {
        let recipe = Recipe::from_toml(
            r#"
            name = "walk-everything"
            scope_key = "primary"
            bound = 10
        "#,
        )
        .expect("parse");
        assert!(recipe.edge_kinds.is_empty());
    }

    #[test]
    fn malformed_toml_is_rejected() {
        let err = Recipe::from_toml("not = [valid").unwrap_err();
        assert!(matches!(err, RecipeError::Toml(_)));
    }

    #[test]
    fn empty_name_is_rejected() {
        let err = Recipe::from_toml(
            r#"
            name = ""
            scope_key = "primary"
            bound = 10
        "#,
        )
        .unwrap_err();
        assert!(matches!(err, RecipeError::EmptyName));
    }

    #[test]
    fn empty_scope_key_is_rejected() {
        let err = Recipe::from_toml(
            r#"
            name = "x"
            scope_key = ""
            bound = 10
        "#,
        )
        .unwrap_err();
        assert!(matches!(err, RecipeError::EmptyScopeKey));
    }

    #[test]
    fn zero_bound_is_rejected() {
        let err = Recipe::from_toml(
            r#"
            name = "x"
            scope_key = "primary"
            bound = 0
        "#,
        )
        .unwrap_err();
        assert!(matches!(err, RecipeError::ZeroBound));
    }
}
