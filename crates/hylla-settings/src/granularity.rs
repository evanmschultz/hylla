//! The `summary_granularity` repo: the granularity at which each node type is
//! summarized, keyed on the user-named prompt GROUP (DL-297 obligation 3).
//!
//! HARD invariant (HYLLA.md §1): the granularity is a value the USER declares
//! and Hylla ENFORCES. So it is an opaque string with no compiled vocabulary,
//! stored exactly as declared — no trim, no case fold, no canonicalisation —
//! because any of those would be Hylla overriding a declaration it cannot
//! re-derive.
//!
//! A `(prompt_group, node_type)` miss is [`GranularityError::NotFound`], never a
//! substituted default and never a sibling row: the group axis exists precisely
//! so two groups can summarize the same node type differently, and a lookup that
//! fell back would make one group's choice silently govern the other's nodes.

use libsql::{Row, Value};
use thiserror::Error;
use time::OffsetDateTime;

use crate::retry::execute_with_lock_retry;
use crate::util::{self, Listing, list_drained};
use crate::{ProfileName, SealDriverError, SettingsDb, SettingsError};

/// Why a granularity lookup failed.
///
/// A dedicated type rather than a bare [`SettingsError`]: the miss is the whole
/// contract of [`SettingsDb::granularity_get`], and a caller must be able to
/// branch on it without matching a variant shared with every other repo.
#[derive(Debug, Error)]
pub enum GranularityError {
    /// No granularity is declared for this key. BOTH key components are carried:
    /// a caller told only the node type could not tell WHICH group's declaration
    /// is missing, and the group is the axis the key exists to separate.
    #[error(
        "no summarization granularity declared for prompt_group={prompt_group:?} node_type={node_type:?}"
    )]
    NotFound {
        /// The group the lookup actually used.
        prompt_group: ProfileName,
        /// The node type half of the missing key.
        node_type: String,
    },

    /// Storage, reconstruction or contention failure underneath the lookup.
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

/// One `summary_granularity` row, keyed by `(prompt_group, node_type)`.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeTypeGranularity {
    /// User-named group half of the composite PK.
    pub prompt_group: ProfileName,
    /// Node type half of the composite PK.
    pub node_type: String,
    /// The declared granularity, verbatim — an opaque user string.
    pub granularity: String,
    /// Last-write time (UTC), set by the repo on every upsert.
    pub updated_at: OffsetDateTime,
}

impl SettingsDb {
    /// Declares the granularity for `(group, node_type)`, stamping
    /// `updated_at = now()`.
    ///
    /// `granularity` is bound verbatim. It is deliberately not inspected,
    /// trimmed or folded: the declaration is the user's, and a value Hylla
    /// rewrote is a value it decided.
    ///
    /// The conflict target is the FULL key, so a declaration in one group can
    /// never overwrite another group's.
    ///
    /// # Errors
    /// Timestamp formatting, contention past the budget, or driver failures.
    pub async fn granularity_set(
        &self,
        group: &ProfileName,
        node_type: &str,
        granularity: &str,
    ) -> Result<(), SettingsError> {
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(group.as_str().to_string()),
            Value::Text(node_type.to_string()),
            Value::Text(granularity.to_string()),
            Value::Text(now),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO summary_granularity
                     (prompt_group, node_type, granularity, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(prompt_group, node_type) DO UPDATE SET
                    granularity = excluded.granularity, updated_at = excluded.updated_at",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Fetches the granularity declared for `(group, node_type)`. A miss is the
    /// typed, fail-loud [`GranularityError::NotFound`] — never a compiled
    /// default, never another node type's value, never another group's.
    ///
    /// # Errors
    /// [`GranularityError::NotFound`] on miss; reconstruction or driver errors
    /// otherwise.
    pub async fn granularity_get(
        &self,
        group: &ProfileName,
        node_type: &str,
    ) -> Result<NodeTypeGranularity, GranularityError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT prompt_group, node_type, granularity, updated_at
                 FROM summary_granularity
                 WHERE prompt_group = ?1 AND node_type = ?2",
                [
                    Value::Text(group.as_str().to_string()),
                    Value::Text(node_type.to_string()),
                ],
            )
            .await
            .seal()?;
        match rows.next().await.seal()? {
            Some(row) => Ok(row_to_granularity(&row)?),
            None => Err(GranularityError::NotFound {
                prompt_group: group.clone(),
                node_type: node_type.to_string(),
            }),
        }
    }

    /// Lists every declared granularity ordered by `(prompt_group, node_type)`.
    ///
    /// Drained by default; an explicit `limit` is truncation and is REPORTED on
    /// [`Listing::truncated`] (SPEC §1.1.22, no silent caps).
    ///
    /// # Errors
    /// [`SettingsError::LockRetryExhausted`] when contention outlasts the
    /// budget, reconstruction, or driver failures.
    pub async fn granularity_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<NodeTypeGranularity>, SettingsError> {
        list_drained(
            self.conn(),
            "SELECT prompt_group, node_type, granularity, updated_at
             FROM summary_granularity ORDER BY prompt_group, node_type",
            limit,
            row_to_granularity,
        )
        .await
    }
}

/// Reconstructs a [`NodeTypeGranularity`] from a `(prompt_group, node_type,
/// granularity, updated_at)` row.
///
/// The stored group is re-parsed rather than wrapped: every write normalizes
/// through [`ProfileName::parse`], so a value that fails here was inserted
/// around the repo and is a corrupt row, not a new spelling to accept silently.
/// The granularity itself is passed through untouched — it has no shape to
/// validate against, by design.
fn row_to_granularity(row: &Row) -> Result<NodeTypeGranularity, SettingsError> {
    let prompt_group: String = row.get(0).seal()?;
    let node_type: String = row.get(1).seal()?;
    let granularity: String = row.get(2).seal()?;
    let updated_at: String = row.get(3).seal()?;
    Ok(NodeTypeGranularity {
        prompt_group: ProfileName::parse(&prompt_group).map_err(|_| {
            SettingsError::CorruptRow(format!(
                "summary_granularity row for {node_type:?} has an unusable prompt_group"
            ))
        })?,
        node_type,
        granularity,
        updated_at: util::parse_rfc3339(&updated_at)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_PROFILE;

    /// A user-declared group, distinct from the reserved default.
    fn math() -> ProfileName {
        ProfileName::parse("math-books").expect("valid group")
    }

    /// THE CONSTRUCTED SET every fidelity assertion below iterates. Members are
    /// chosen so a compiled vocabulary or ANY normalisation of the value fails:
    /// surrounding whitespace and mixed case defeat a trim or a fold, the
    /// Cyrillic member defeats an ASCII-only fold and any charset assumption, and
    /// the long free-form phrase is a value Hylla could not have enumerated.
    ///
    /// Four DISTINCT `(group, node_type)` keys, spanning both groups, so the
    /// isolation assertion has siblings to be violated against.
    fn declared() -> Vec<(ProfileName, &'static str, &'static str)> {
        vec![
            (DEFAULT_PROFILE.clone(), "function", "one paragraph"),
            (math(), "function", "  Fine-Grained  "),
            (math(), "theorem", "по абзацу на каждое утверждение"),
            (
                DEFAULT_PROFILE.clone(),
                "module",
                "one sentence per public item, then a paragraph naming what the module is FOR",
            ),
        ]
    }

    /// Clause 1: every constructed triple reads back byte-identical.
    ///
    /// STATED COVERAGE LIMIT: this ranges over the triples [`declared`]
    /// constructs, so it proves storage fidelity over that set and cannot prove
    /// fidelity for a value outside it. It checks no consumer of the value.
    #[tokio::test]
    async fn every_declared_granularity_reads_back_verbatim() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for (group, node_type, granularity) in declared() {
            db.granularity_set(&group, node_type, granularity)
                .await
                .expect("set");
        }
        for (group, node_type, granularity) in declared() {
            let got = db.granularity_get(&group, node_type).await.expect("get");
            assert_eq!(
                got.granularity,
                granularity,
                "({}, {node_type}) must read back exactly as declared",
                group.as_str()
            );
            assert_eq!(got.prompt_group, group);
            assert_eq!(got.node_type, node_type);
        }
    }

    /// Clause 2: an unset key is a typed miss naming BOTH components.
    ///
    /// The two SIBLINGS are what make this falsifiable rather than trivially
    /// true — the same node type in ANOTHER group, and another node type in the
    /// SAME group are both present when the miss is asked for, so a lookup that
    /// dropped either key half would return a row here.
    #[tokio::test]
    async fn an_undeclared_key_is_a_typed_miss_and_never_a_sibling() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.granularity_set(
            &DEFAULT_PROFILE,
            "theorem",
            "the default group's theorem rule",
        )
        .await
        .expect("sibling: same node type, other group");
        db.granularity_set(&math(), "function", "the math group's function rule")
            .await
            .expect("sibling: other node type, same group");

        match db.granularity_get(&math(), "theorem").await {
            Err(GranularityError::NotFound {
                prompt_group,
                node_type,
            }) => {
                assert_eq!(prompt_group, math());
                assert_eq!(node_type, "theorem");
            }
            Err(other) => panic!("expected NotFound, got {other:?}"),
            Ok(row) => panic!("expected NotFound, got a sibling's value {row:?}"),
        }
    }

    /// Clause 3: a re-declaration replaces ONLY its own row, and the listing
    /// yields one item per key carrying both key components.
    #[tokio::test]
    async fn a_redeclaration_replaces_only_its_own_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for (group, node_type, granularity) in declared() {
            db.granularity_set(&group, node_type, granularity)
                .await
                .expect("set");
        }
        let (overwritten_group, overwritten_type, _) = declared()[1].clone();
        db.granularity_set(&overwritten_group, overwritten_type, "REPLACED")
            .await
            .expect("overwrite");

        for (group, node_type, granularity) in declared() {
            let got = db.granularity_get(&group, node_type).await.expect("get");
            let expected = if group == overwritten_group && node_type == overwritten_type {
                "REPLACED"
            } else {
                granularity
            };
            assert_eq!(
                got.granularity,
                expected,
                "({}, {node_type}) after the overwrite",
                group.as_str()
            );
        }

        let listing = db.granularity_list(None).await.expect("list");
        assert!(!listing.truncated);
        assert_eq!(
            listing.items.len(),
            declared().len(),
            "one item per declared key, never a row per write"
        );
        for (group, node_type, _) in declared() {
            assert!(
                listing
                    .items
                    .iter()
                    .any(|item| item.prompt_group == group && item.node_type == node_type),
                "the listing must carry both key components for ({}, {node_type})",
                group.as_str()
            );
        }
    }
}
