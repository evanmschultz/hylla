//! `ScopeProvider` / `ScopeRegistry` — resolves a [`SkillDef::scope_key`](crate::SkillDef::scope_key)
//! string into a concrete [`hylla_model::Scope`] without this crate ever
//! hardcoding what the keys mean.
//!
//! [`SkillDef`](crate::skilldef::SkillDef) is deliberately generic over
//! `scope_key`: a skill-core crate that knows about specific scope names
//! (an artifact alias, "corpus", a per-repo nickname) would have to grow a
//! `match scope_key { ... }` every time a caller wants a new key, which is
//! exactly the kind of hardcoded-switch coupling the SPEC rules out here.
//! Instead, `ScopeProvider` is a trait the caller supplies an implementation
//! of (or uses [`ScopeRegistry`], the map-backed default), so registering a
//! new scope key is a data operation (`register(key, scope)`), never a code
//! change in this crate.

use std::collections::HashMap;

use hylla_model::Scope;
use thiserror::Error;

/// Errors resolving a scope key.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ScopeError {
    /// No scope has been registered under this key — surfaced loudly rather
    /// than silently falling back to some default scope.
    #[error("no scope registered for key {0:?}")]
    UnknownKey(String),
}

/// Resolves an opaque scope key into a concrete [`Scope`].
///
/// A trait (not a concrete type) so a caller with a richer resolution
/// policy (e.g. reading scope aliases from `hylla-config`) can supply their
/// own implementation instead of being forced through [`ScopeRegistry`].
pub trait ScopeProvider: Send + Sync {
    /// Resolves `scope_key` to a [`Scope`], or [`ScopeError::UnknownKey`] if
    /// nothing is registered under it.
    fn resolve(&self, scope_key: &str) -> Result<Scope, ScopeError>;
}

/// The default, map-backed [`ScopeProvider`]: a caller populates it via
/// [`ScopeRegistry::register`] and this crate never needs to know what any
/// given key means.
#[derive(Debug, Default)]
pub struct ScopeRegistry {
    scopes: HashMap<String, Scope>,
}

impl ScopeRegistry {
    /// Builds an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `scope` under `key`, overwriting any prior registration for
    /// the same key. Returns `&mut Self` for call chaining at setup time.
    pub fn register(&mut self, key: impl Into<String>, scope: Scope) -> &mut Self {
        self.scopes.insert(key.into(), scope);
        self
    }
}

impl ScopeProvider for ScopeRegistry {
    fn resolve(&self, scope_key: &str) -> Result<Scope, ScopeError> {
        self.scopes
            .get(scope_key)
            .cloned()
            .ok_or_else(|| ScopeError::UnknownKey(scope_key.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::ArtifactRef;
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn resolves_a_registered_artifact_scope() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let mut registry = ScopeRegistry::new();
        registry.register("primary", Scope::Artifact(artifact.clone()));

        let resolved = registry.resolve("primary").expect("resolve");
        assert_eq!(resolved, Scope::Artifact(artifact));
    }

    #[test]
    fn resolves_a_registered_corpus_scope() {
        let mut registry = ScopeRegistry::new();
        registry.register("shared", Scope::Corpus);
        assert_eq!(registry.resolve("shared").expect("resolve"), Scope::Corpus);
    }

    #[test]
    fn unregistered_key_is_a_typed_error_not_a_default_scope() {
        let registry = ScopeRegistry::new();
        let err = registry.resolve("nope").unwrap_err();
        assert_eq!(err, ScopeError::UnknownKey("nope".to_string()));
    }

    #[test]
    fn registering_the_same_key_twice_overwrites() {
        let mut registry = ScopeRegistry::new();
        let a = ArtifactRef::new("a", "main").unwrap();
        let b = ArtifactRef::new("b", "main").unwrap();
        registry.register("k", Scope::Artifact(a));
        registry.register("k", Scope::Artifact(b.clone()));
        assert_eq!(registry.resolve("k").unwrap(), Scope::Artifact(b));
    }
}
