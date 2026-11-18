//! Where a seeded row no longer holds what this release ships, and the way back.
//!
//! The conffile rule keeps a user's edit over a newer shipped body, which is
//! right, and silent, which is not: the user cannot tell their edit is holding
//! back a fix. This lists every such row with both sides, and resets one on
//! request. A reset records the shipped hash, so the row follows the next
//! release again instead of being read as an edit forever.

use crate::artifact_type::ARTIFACT_TYPE_SEED_SET;
use crate::harness::PROFILE_SEED_SET;
use crate::lsp::LSP_SEED_SET;
use crate::routes::ROUTE_SEED_SET;
use crate::seed::ShippedDifference;
use crate::unit_rules::UNIT_RULES_SEED_SET;
use crate::{SettingsDb, SettingsError};

impl SettingsDb {
    /// Every language server, harness profile, agent route and artifact type whose stored row
    /// is not what this release ships. Composites are added by the workflow crate, which owns
    /// their shipped bodies.
    ///
    /// # Errors
    /// A malformed shipped seed, or driver failures.
    pub async fn shipped_differences(&self) -> Result<Vec<ShippedDifference>, SettingsError> {
        let mut out = self.lsp_shipped_differences().await?;
        out.extend(self.harness_shipped_differences().await?);
        out.extend(self.routes_shipped_differences().await?);
        out.extend(self.artifact_types_shipped_differences().await?);
        Ok(out)
    }

    /// Resets the row `id` — `<set>/<key>`, as a review lists it — to what this release ships.
    ///
    /// # Errors
    /// [`SettingsError::NotShipped`] for a set this crate does not seed or a key it ships no
    /// default for; the set's own write failures otherwise.
    pub async fn reset_to_shipped(&self, id: &str) -> Result<(), SettingsError> {
        let not_shipped = || SettingsError::NotShipped { id: id.to_owned() };
        let (set, key) = id.split_once('/').ok_or_else(not_shipped)?;
        match set {
            LSP_SEED_SET => self.lsp_reset_to_shipped(key).await,
            PROFILE_SEED_SET => self.harness_reset_to_shipped(key).await,
            ROUTE_SEED_SET => self.routes_reset_to_shipped(key).await,
            ARTIFACT_TYPE_SEED_SET => self.artifact_type_reset_to_shipped(key).await,
            UNIT_RULES_SEED_SET => self.unit_rules_reset_to_shipped(key).await,
            _ => Err(not_shipped()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LspCandidate, LspDeclaration};

    /// The row the developer's own settings.db holds: an operator's `hylla lsp add rust`
    /// from before the shipped row declared its ready signals.
    fn hand_declared_rust() -> LspDeclaration {
        LspDeclaration::new(
            "rust",
            vec![LspCandidate::new("rust-analyzer", vec![])],
            Some(vec!["Cargo.toml".into(), "Cargo.lock".into()]),
        )
        .expect("valid")
    }

    async fn seeded() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("lsp");
        db.seed_default_agent_routes().await.expect("routes");
        db
    }

    /// A fresh install differs from nothing; an edit shows both sides; a reset clears it and
    /// the next seed reads the row as unedited.
    #[tokio::test]
    async fn an_edited_row_is_listed_with_both_sides_and_reset_brings_the_shipped_row_back() {
        let db = seeded().await;
        assert_eq!(db.shipped_differences().await.expect("review"), []);
        let shipped = db.lsp_declaration("rust").await.expect("rust");

        db.lsp_declare(&hand_declared_rust()).await.expect("edit");
        let seed = db.seed_default_lsp_servers().await.expect("re-seed");
        assert_eq!(seed.edited_kept, ["rust"]);
        let review = db.shipped_differences().await.expect("review");
        let [diff] = review.as_slice() else {
            panic!("one difference: {review:?}");
        };
        assert_eq!(diff.id, "lsp_servers/rust");
        assert_eq!(
            diff.yours["root_markers"],
            serde_json::json!(["Cargo.toml", "Cargo.lock"])
        );
        assert_eq!(
            diff.shipped["root_markers"],
            serde_json::json!(["Cargo.toml", "rust-project.json"])
        );

        db.reset_to_shipped("lsp_servers/rust")
            .await
            .expect("reset");
        assert_eq!(db.lsp_declaration("rust").await.expect("rust"), shipped);
        assert_eq!(db.shipped_differences().await.expect("review"), []);
        let seed = db.seed_default_lsp_servers().await.expect("re-seed");
        assert!(seed.edited_kept.is_empty(), "{seed:?}");
    }

    /// A removed shipped row stays removed on re-seed, is not nagged about, and a reset is
    /// the one way back.
    #[tokio::test]
    async fn reset_brings_back_a_removed_shipped_row() {
        let db = seeded().await;
        assert!(db.lsp_remove("rust").await.expect("rm"));
        db.seed_default_lsp_servers().await.expect("re-seed");
        assert!(db.lsp_get("rust").await.is_err(), "removal survives a seed");
        assert_eq!(db.shipped_differences().await.expect("review"), []);

        db.reset_to_shipped("lsp_servers/rust")
            .await
            .expect("reset");
        assert_eq!(
            db.lsp_get("rust").await.expect("back").command,
            "rust-analyzer"
        );
    }

    /// Profiles and routes take the same way back as language servers.
    #[tokio::test]
    async fn profiles_and_routes_are_reviewed_and_reset() {
        let db = seeded().await;
        let route = db
            .routes_list(None)
            .await
            .expect("routes")
            .items
            .into_iter()
            .next()
            .expect("a shipped route");
        let mut edited = route.clone();
        edited.model = "my-own-model".into();
        db.routes_set(&edited).await.expect("edit route");
        let profile = db
            .harness_get(
                route
                    .profile_name
                    .as_deref()
                    .expect("a shipped route names a profile"),
            )
            .await
            .expect("read")
            .expect("shipped profile");
        let mut edited_profile = profile.clone();
        edited_profile.timeout_ms += 1;
        db.harness_upsert(&edited_profile)
            .await
            .expect("edit profile");

        let ids: Vec<String> = db
            .shipped_differences()
            .await
            .expect("review")
            .into_iter()
            .map(|d| d.id)
            .collect();
        let route_id = format!("agent_routes/{}", route.agent_type);
        let profile_id = format!("harness_profiles/{}", profile.name);
        assert_eq!(ids, [profile_id.clone(), route_id.clone()]);

        db.reset_to_shipped(&route_id).await.expect("reset route");
        db.reset_to_shipped(&profile_id)
            .await
            .expect("reset profile");
        assert_eq!(db.shipped_differences().await.expect("review"), []);
        assert_eq!(
            db.routes_get(&route.agent_type)
                .await
                .expect("read")
                .expect("route")
                .model,
            route.model
        );
    }

    /// A name this release ships nothing for is refused by name, and writes nothing.
    #[tokio::test]
    async fn a_row_with_no_shipped_default_is_refused() {
        let db = seeded().await;
        for id in ["lsp_servers/zig", "settings/notify", "rust", "nope/x"] {
            let err = db.reset_to_shipped(id).await.expect_err(id);
            assert!(
                matches!(&err, SettingsError::NotShipped { id: named } if named == id),
                "{id}: {err:?}"
            );
        }
        assert!(db.lsp_get("zig").await.is_err());
    }
}
