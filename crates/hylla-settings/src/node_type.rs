//! The stored half of the raw-to-semantic node-type taxonomy.
//!
//! `hylla-config` resolves that taxonomy over three layers — shipped defaults,
//! an operator's `hylla.toml`, and a stored row — and this module is the third.
//! It exists because an editing surface has nowhere to put a declaration a
//! running process must honour without restarting it, and a taxonomy only an
//! operator with file access can change is a compiled one for everybody else.
//!
//! One row per RAW kind rather than one row holding the table: precedence is
//! per kind, so redeclaring one kind must leave every other on its own layer,
//! and a whole-table row would silently delete the rest.

use std::collections::BTreeMap;

use hylla_config::{NodeType, RequiredPrompt};
use serde::{Deserialize, Serialize};

use crate::{SettingsDb, SettingsError};

/// Key prefix of a stored taxonomy entry. The same dotted spelling
/// `hylla-config` layers on, so a reader tracing provenance finds one key.
pub const NODE_TYPE_KEY_PREFIX: &str = "prompts.node_types.";

/// The stored value. Carries `raw` as well as the key does, so a row copied
/// under another key reads as corrupt rather than as that kind's declaration.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredNodeType {
    raw: String,
    semantic: String,
    required: Vec<StoredRequired>,
}

/// One required `(action, registry key)` pair.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredRequired {
    action: String,
    key: String,
}

/// The `settings` key for one raw kind.
#[must_use]
pub fn node_type_key(raw: &str) -> String {
    format!("{NODE_TYPE_KEY_PREFIX}{raw}")
}

impl SettingsDb {
    /// Declares `raw` as `node_type`, replacing any earlier declaration.
    ///
    /// # Errors
    /// [`SettingsError::BlankNodeTypeDeclaration`] for a blank raw kind, a blank
    /// semantic kind, or a required entry naming a blank action or key — each
    /// would resolve into a coordinate nothing can be filed under. Driver
    /// failures otherwise.
    pub async fn prompt_node_type_upsert(
        &self,
        raw: &str,
        node_type: &NodeType,
    ) -> Result<(), SettingsError> {
        let blank = |part: &'static str| {
            Err(SettingsError::BlankNodeTypeDeclaration {
                raw: raw.to_owned(),
                part,
            })
        };
        if raw.trim().is_empty() {
            return blank("raw kind");
        }
        if node_type.semantic.trim().is_empty() {
            return blank("semantic kind");
        }
        let mut required = Vec::with_capacity(node_type.required.len());
        for entry in &node_type.required {
            if entry.action.trim().is_empty() {
                return blank("required action");
            }
            if entry.key.trim().is_empty() {
                return blank("required registry key");
            }
            required.push(StoredRequired {
                action: entry.action.clone(),
                key: entry.key.clone(),
            });
        }
        let value = serde_json::to_value(StoredNodeType {
            raw: raw.to_owned(),
            semantic: node_type.semantic.clone(),
            required,
        })?;
        self.setting_set(&node_type_key(raw), &value).await
    }

    /// Removes `raw`'s stored declaration, reporting whether a row went.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn prompt_node_type_delete(&self, raw: &str) -> Result<bool, SettingsError> {
        self.setting_delete(&node_type_key(raw)).await
    }

    /// Every stored declaration, keyed by raw kind — the map
    /// [`hylla_config::resolve_node_type`] takes as its settings layer.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row naming another kind or failing to
    /// decode; driver failures.
    pub async fn prompt_node_types(&self) -> Result<BTreeMap<String, NodeType>, SettingsError> {
        let listing = self.setting_list_prefix(NODE_TYPE_KEY_PREFIX).await?;
        let mut out = BTreeMap::new();
        for entry in listing.items {
            let Some(raw) = entry.key.strip_prefix(NODE_TYPE_KEY_PREFIX) else {
                continue;
            };
            let corrupt =
                |why: String| SettingsError::CorruptRow(format!("settings `{}`: {why}", entry.key));
            let stored: StoredNodeType =
                serde_json::from_value(entry.value).map_err(|e| corrupt(e.to_string()))?;
            if stored.raw != raw {
                return Err(corrupt(format!("row names {:?}", stored.raw)));
            }
            out.insert(
                raw.to_owned(),
                NodeType {
                    semantic: stored.semantic,
                    required: stored
                        .required
                        .into_iter()
                        .map(|r| RequiredPrompt {
                            action: r.action,
                            key: r.key,
                        })
                        .collect(),
                },
            );
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> SettingsDb {
        SettingsDb::open_in_memory()
            .await
            .expect("open settings.db")
    }

    fn node_type(semantic: &str, action: &str, key: &str) -> NodeType {
        NodeType {
            semantic: semantic.to_owned(),
            required: vec![RequiredPrompt {
                action: action.to_owned(),
                key: key.to_owned(),
            }],
        }
    }

    #[tokio::test]
    async fn a_fresh_db_stores_no_declaration() {
        assert!(
            db().await
                .prompt_node_types()
                .await
                .expect("read")
                .is_empty()
        );
    }

    /// Two kinds round-trip independently, so a reader cannot serve one kind's
    /// declaration for another.
    #[tokio::test]
    async fn each_raw_kind_reads_back_its_own_declaration() {
        let db = db().await;
        db.prompt_node_type_upsert(
            "code.function_item",
            &node_type("stored-fn", "summarize", "code.function"),
        )
        .await
        .expect("upsert fn");
        db.prompt_node_type_upsert(
            "code.mod_item",
            &node_type("stored-mod", "summarize", "code.module"),
        )
        .await
        .expect("upsert mod");

        let stored = db.prompt_node_types().await.expect("read");
        assert_eq!(stored.len(), 2);
        assert_eq!(stored["code.function_item"].semantic, "stored-fn");
        assert_eq!(stored["code.mod_item"].semantic, "stored-mod");
    }

    #[tokio::test]
    async fn a_redeclaration_replaces_the_row_and_a_delete_removes_it() {
        let db = db().await;
        let raw = "code.function_item";
        db.prompt_node_type_upsert(raw, &node_type("one", "summarize", "code.function"))
            .await
            .expect("upsert");
        db.prompt_node_type_upsert(raw, &node_type("two", "summarize", "code.function"))
            .await
            .expect("re-upsert");
        assert_eq!(
            db.prompt_node_types().await.expect("read")[raw].semantic,
            "two"
        );

        assert!(db.prompt_node_type_delete(raw).await.expect("delete"));
        assert!(db.prompt_node_types().await.expect("read").is_empty());
        assert!(!db.prompt_node_type_delete(raw).await.expect("re-delete"));
    }

    /// A blank half resolves into a coordinate nothing can be filed under, so
    /// each is refused at the write rather than read back as a live route.
    #[tokio::test]
    async fn a_blank_half_is_refused_before_the_row_is_written() {
        let db = db().await;
        for (raw, declared) in [
            (" ", node_type("s", "summarize", "code.function")),
            ("code.x", node_type("  ", "summarize", "code.function")),
            ("code.x", node_type("s", "", "code.function")),
            ("code.x", node_type("s", "summarize", "")),
        ] {
            let err = db
                .prompt_node_type_upsert(raw, &declared)
                .await
                .expect_err("a blank half names no coordinate");
            assert!(
                matches!(err, SettingsError::BlankNodeTypeDeclaration { .. }),
                "got {err:?}"
            );
        }
        assert!(db.prompt_node_types().await.expect("read").is_empty());
    }

    /// THE ROWS LEAVING THE DATABASE, not the map built from them. Asserting on
    /// [`SettingsDb::prompt_node_types`] alone cannot see this: it matches the
    /// prefix again in Rust, so a whole-table drain and a range-bounded read
    /// produce the same map and the same test passes either way. The listing is
    /// the only place the narrowing is observable — and the only place an
    /// off-by-one bound is.
    ///
    /// Neighbours are planted on BOTH sides. `/` is the character after `.`, so
    /// `prompts.node_types/` is the first key above the range: the one a bound
    /// that stops one step late admits.
    #[tokio::test]
    async fn only_the_prefixed_range_leaves_the_database() {
        let db = db().await;
        let neighbours = [
            "prompts.node_type",
            "prompts.node_types",
            // The bound itself: the key an inclusive upper bound admits.
            "prompts.node_types/",
            "prompts.node_types/x",
            "prompts.node_typesz",
            "zzz.unrelated",
        ];
        for key in neighbours {
            db.setting_set(key, &serde_json::json!("not a declaration"))
                .await
                .expect("plant a neighbour");
        }
        db.prompt_node_type_upsert(
            "code.function_item",
            &node_type("stored-fn", "summarize", "code.function"),
        )
        .await
        .expect("upsert");
        assert_eq!(
            db.setting_list(None).await.expect("drain").items.len(),
            neighbours.len() + 1,
            "the neighbours are not in the table, so narrowing past them proves nothing"
        );

        let listing = db
            .setting_list_prefix(NODE_TYPE_KEY_PREFIX)
            .await
            .expect("range read");

        assert_eq!(
            listing
                .items
                .iter()
                .map(|e| e.key.as_str())
                .collect::<Vec<_>>(),
            ["prompts.node_types.code.function_item"]
        );
        assert_eq!(
            db.prompt_node_types()
                .await
                .expect("read")
                .keys()
                .collect::<Vec<_>>(),
            ["code.function_item"]
        );
    }

    #[tokio::test]
    async fn a_row_naming_another_kind_is_corrupt() {
        let db = db().await;
        db.setting_set(
            &node_type_key("code.function_item"),
            &serde_json::json!({"raw": "code.mod_item", "semantic": "s", "required": []}),
        )
        .await
        .expect("plant");

        let err = db
            .prompt_node_types()
            .await
            .expect_err("a copied row is not this kind's declaration");
        assert!(matches!(err, SettingsError::CorruptRow(_)), "got {err:?}");
    }
}
