//! The declared analogy policy: per-model thresholds and the prefilter budget.
//! It is one `settings.db` row the host reads; its shape and its checks live in
//! `hylla-config` beside the threshold table, so every host that writes the row
//! refuses exactly what a reader here would.

use async_trait::async_trait;
use thiserror::Error;

pub use hylla_config::{CONCEPT_ANALOGY_POLICY_KEY, ConceptAnalogyPolicy};

/// The host's settings rows, read by key.
#[async_trait]
pub trait SettingRows: Sync {
    /// The host's own error; its text is the host's to render.
    type Error: Send;

    /// The value stored under `key`, or `None` when the row is absent.
    ///
    /// # Errors
    /// The host's error when no settings store is wired or the read fails.
    async fn setting_value(&self, key: &str) -> Result<Option<serde_json::Value>, Self::Error>;
}

/// What a refusal for an absent analogy policy says: that one is needed, the
/// settings `key` to declare, and the shape of its value. Every refusal for
/// an absent policy renders this one text, so the words cannot drift apart.
#[must_use]
pub fn undeclared_policy_message(key: &str) -> String {
    format!(
        "concept linking needs per-model thresholds and a pair budget, and none are set. \
         Set them in Settings > Models > Concept link thresholds, or set settings `{key}` \
         to {{\"thresholds\": {{\"<model id>\": {{\"embed\": <0 to 1>, \"judge\": <0 to 1>}}}}, \
         \"budget\": <pair budget, 1 or more>}}"
    )
}

/// Why the declared analogy policy could not be read.
#[derive(Debug, Error)]
pub enum AnalogyPolicyError<E> {
    /// The host could not read its settings rows.
    #[error(transparent)]
    Rows(E),
    /// No analogy policy is declared. Nothing is compiled to stand in for it.
    #[error("{}", undeclared_policy_message(key))]
    Undeclared {
        /// The settings key to declare.
        key: &'static str,
    },
    /// The stored analogy policy row is not a complete policy.
    #[error("settings `{key}` is not a concept analogy policy: {source}")]
    Corrupt {
        /// The settings key read.
        key: &'static str,
        /// Why it did not parse.
        source: serde_json::Error,
    },
}

/// The declared analogy policy; absent or unreadable is a loud refusal.
///
/// # Errors
/// [`AnalogyPolicyError::Rows`] when the host read fails,
/// [`AnalogyPolicyError::Undeclared`] when the row is absent,
/// [`AnalogyPolicyError::Corrupt`] when it does not parse.
pub async fn analogy_policy<R: SettingRows + ?Sized>(
    rows: &R,
) -> Result<ConceptAnalogyPolicy, AnalogyPolicyError<R::Error>> {
    let value = rows
        .setting_value(CONCEPT_ANALOGY_POLICY_KEY)
        .await
        .map_err(AnalogyPolicyError::Rows)?
        .ok_or(AnalogyPolicyError::Undeclared {
            key: CONCEPT_ANALOGY_POLICY_KEY,
        })?;
    ConceptAnalogyPolicy::from_json(value).map_err(|source| AnalogyPolicyError::Corrupt {
        key: CONCEPT_ANALOGY_POLICY_KEY,
        source,
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// The refusal for an absent policy renders the shared text, which names
    /// the key and how to set it.
    #[test]
    fn an_undeclared_policy_renders_the_shared_text() {
        let err = AnalogyPolicyError::<std::convert::Infallible>::Undeclared {
            key: CONCEPT_ANALOGY_POLICY_KEY,
        };
        assert_eq!(
            err.to_string(),
            undeclared_policy_message(CONCEPT_ANALOGY_POLICY_KEY)
        );
        assert!(
            err.to_string()
                .contains("settings `concepts.analogy_policy` to {\"thresholds\"")
        );
    }
}
