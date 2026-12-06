//! Whether a node kind no parser language declares is summarized: the kinds
//! ingest's surface builders mint (lockfiles, packages, CI workflows, drift
//! findings) and the retraction notices a retraction sync
//! binds to a paper. One declared `settings` row
//! ([`ENRICHMENT_KIND_RULES_KEY`]); the shipped default is data the user edits
//! or removes. A kind the row does not name stays undeclared, and the
//! enrichment frontier refuses it by name rather than guessing a class.
//!
//! The row follows the conffile rule of [`crate::seed::conffile_verdict`]: an
//! unedited row moves to a newer shipped body, so a kind a newer ingest mints
//! is declared on an existing install too; an edited row is kept and named;
//! a removed row stays removed.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::db::{Query, Transaction, Value};
use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::seed::{
    Conffile, ShippedDifference, ShippedSeedReport, canonical_hash, conffile_verdict,
    record_shipped, seed_read_first, shipped_row_id, unreadable,
};
use crate::util;
use crate::{SealDriverError, SettingsDb, SettingsError};

/// The `settings` key holding [`EnrichmentKindRules`].
pub const ENRICHMENT_KIND_RULES_KEY: &str = "enrichment.kind_rules";

/// The seed set the row is recorded under: the table it lives in.
pub(crate) const ENRICHMENT_KIND_RULES_SEED_SET: &str = "settings";

const SEED_ENRICHMENT_KIND_RULES: &str = include_str!("../seed/enrichment_kind_rules.json");

/// Every body an earlier release wrote, so a row one of them seeded, before
/// the seed kept a hash, reads as unedited and moves to this release's body.
const PREVIOUSLY_SHIPPED: &str =
    include_str!("../seed/enrichment_kind_rules_previously_shipped.json");

const UPSERT: &str = "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at";

/// Exact node kinds declared summarized or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrichmentKindRules {
    /// Kinds offered to a summary agent.
    #[serde(default)]
    pub summarized: BTreeSet<String>,
    /// Kinds never summarized; they satisfy a dependant as a summary would.
    #[serde(default)]
    pub not_summarized: BTreeSet<String>,
    /// One reason per class, contestable where the class is declared.
    #[serde(default)]
    pub why: BTreeMap<String, String>,
}

impl EnrichmentKindRules {
    /// Every declared kind with whether it is summarized.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for an empty kind or one declared under
    /// both classes: which class governs would be an accident of order.
    pub fn declared(&self) -> Result<BTreeMap<String, bool>, SettingsError> {
        let corrupt = |msg: String| {
            SettingsError::CorruptRow(format!("settings `{ENRICHMENT_KIND_RULES_KEY}`: {msg}"))
        };
        let mut out = BTreeMap::new();
        for (kinds, summarized) in [(&self.summarized, true), (&self.not_summarized, false)] {
            for kind in kinds {
                if kind.trim().is_empty() {
                    return Err(corrupt("an empty kind".into()));
                }
                if out.insert(kind.clone(), summarized).is_some() {
                    return Err(corrupt(format!(
                        "kind `{kind}` is declared under both classes"
                    )));
                }
            }
        }
        Ok(out)
    }
}

/// The shipped rules, parsed and checked.
///
/// # Errors
/// A malformed shipped seed.
pub fn shipped_enrichment_kind_rules() -> Result<EnrichmentKindRules, SettingsError> {
    let rules: EnrichmentKindRules = serde_json::from_str(SEED_ENRICHMENT_KIND_RULES)?;
    rules.declared()?;
    Ok(rules)
}

/// The shipped rules as the row stores them.
fn shipped_body() -> Result<Json, SettingsError> {
    Ok(serde_json::to_value(shipped_enrichment_kind_rules()?)?)
}

/// The hashes of [`PREVIOUSLY_SHIPPED`], each as the row stored it.
fn previously_shipped_hashes() -> Result<Vec<String>, SettingsError> {
    let bodies: Vec<EnrichmentKindRules> = serde_json::from_str(PREVIOUSLY_SHIPPED)?;
    bodies
        .iter()
        .map(|body| canonical_hash(&serde_json::to_value(body)?))
        .collect()
}

/// The hash of the stored row; a row that is not JSON hashes to a mark no
/// shipped body has, so it reads as an edit and is kept.
fn current_hash(tx: &Transaction) -> Result<Option<String>, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT value FROM settings WHERE key = ?1",
            [Value::Text(ENRICHMENT_KIND_RULES_KEY.to_owned())],
        )
        .seal()?;
    let Some(row) = rows.next() else {
        return Ok(None);
    };
    let text: String = row.get(0).seal()?;
    Ok(Some(match serde_json::from_str::<Json>(&text) {
        Ok(body) => canonical_hash(&body)?,
        Err(_) => "unreadable".to_owned(),
    }))
}

impl SettingsDb {
    /// Seeds the shipped rules under the conffile rule: written when never
    /// seeded, moved to this release's body when unedited, kept and named in
    /// [`ShippedSeedReport::edited_kept`] when the user edited it, and left
    /// absent when the user removed it.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_enrichment_kind_rules(
        &self,
    ) -> Result<ShippedSeedReport, SettingsError> {
        let shipped = shipped_body()?;
        let text = serde_json::to_string(&shipped)?;
        let hash = canonical_hash(&shipped)?;
        let previous = previously_shipped_hashes()?;
        let now = util::now_rfc3339()?;
        seed_read_first(self.conn(), move |s| {
            let current = current_hash(s.tx())?;
            let verdict = conffile_verdict(
                s,
                ENRICHMENT_KIND_RULES_SEED_SET,
                ENRICHMENT_KIND_RULES_KEY,
                &hash,
                &previous,
                current.as_deref(),
                &now,
            )?;
            if matches!(verdict, Conffile::Insert | Conffile::Replace) {
                s.write()?
                    .execute(
                        UPSERT,
                        [
                            Value::Text(ENRICHMENT_KIND_RULES_KEY.to_owned()),
                            Value::Text(text.clone()),
                            Value::Text(now.clone()),
                        ],
                    )
                    .seal()?;
            }
            let mut report = ShippedSeedReport::default();
            report.note(ENRICHMENT_KIND_RULES_KEY.to_owned(), verdict);
            Ok(report)
        })
        .await
    }

    /// The row when it is not this release's body; none when it is, or when
    /// the user removed it.
    ///
    /// # Errors
    /// A malformed shipped seed, or driver failures.
    pub(crate) async fn enrichment_kind_rules_shipped_differences(
        &self,
    ) -> Result<Vec<ShippedDifference>, SettingsError> {
        let shipped = shipped_body()?;
        let yours = match self.setting_get(ENRICHMENT_KIND_RULES_KEY).await? {
            None => return Ok(Vec::new()),
            Some(entry) => match self.enrichment_kind_rules().await {
                Ok(_) => entry.value,
                Err(e @ SettingsError::CorruptRow(_)) => unreadable(&e),
                Err(e) => return Err(e),
            },
        };
        if canonical_hash(&yours)? == canonical_hash(&shipped)? {
            return Ok(Vec::new());
        }
        Ok(vec![ShippedDifference::new(
            ENRICHMENT_KIND_RULES_SEED_SET,
            ENRICHMENT_KIND_RULES_KEY,
            yours,
            shipped,
        )])
    }

    /// Writes this release's rules over the row, bringing back one the user
    /// removed, and records it as shipped so the next release moves it again.
    ///
    /// # Errors
    /// [`SettingsError::NotShipped`] for any key but
    /// [`ENRICHMENT_KIND_RULES_KEY`]; seed, timestamp or driver failures.
    pub(crate) async fn enrichment_kind_rules_reset_to_shipped(
        &self,
        key: &str,
    ) -> Result<(), SettingsError> {
        if key != ENRICHMENT_KIND_RULES_KEY {
            return Err(SettingsError::NotShipped {
                id: shipped_row_id(ENRICHMENT_KIND_RULES_SEED_SET, key),
            });
        }
        let shipped = shipped_body()?;
        let text = serde_json::to_string(&shipped)?;
        let hash = canonical_hash(&shipped)?;
        let now = util::now_rfc3339()?;
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_migration_tx(conn)?;
                tx.execute(
                    UPSERT,
                    [
                        Value::Text(ENRICHMENT_KIND_RULES_KEY.to_owned()),
                        Value::Text(text),
                        Value::Text(now.clone()),
                    ],
                )
                .seal()?;
                record_shipped(
                    &tx,
                    ENRICHMENT_KIND_RULES_SEED_SET,
                    ENRICHMENT_KIND_RULES_KEY,
                    &hash,
                    &now,
                )?;
                commit_migration_tx(tx)
            })
            .await
    }

    /// The declared rules; `None` when the row is absent, which leaves every
    /// kind it would name undeclared.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a valid rule set;
    /// driver failures otherwise.
    pub async fn enrichment_kind_rules(
        &self,
    ) -> Result<Option<EnrichmentKindRules>, SettingsError> {
        let Some(entry) = self.setting_get(ENRICHMENT_KIND_RULES_KEY).await? else {
            return Ok(None);
        };
        let rules: EnrichmentKindRules = serde_json::from_value(entry.value).map_err(|e| {
            SettingsError::CorruptRow(format!("settings `{ENRICHMENT_KIND_RULES_KEY}`: {e}"))
        })?;
        rules.declared()?;
        Ok(Some(rules))
    }

    /// Declares the rules, replacing any earlier declaration.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for an invalid rule set; serialization,
    /// timestamp, or driver failures.
    pub async fn enrichment_kind_rules_set(
        &self,
        rules: &EnrichmentKindRules,
    ) -> Result<(), SettingsError> {
        rules.declared()?;
        self.setting_set(ENRICHMENT_KIND_RULES_KEY, &serde_json::to_value(rules)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shipped_rules_seed_once_and_keep_an_edit() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(
            db.seed_default_enrichment_kind_rules()
                .await
                .expect("seed")
                .inserted,
            [ENRICHMENT_KIND_RULES_KEY]
        );
        let shipped = db
            .enrichment_kind_rules()
            .await
            .expect("read")
            .expect("row");
        let declared = shipped.declared().expect("valid");
        assert_eq!(declared.get("build.Lockfile.Cargo"), Some(&false));
        assert_eq!(declared.get("ci.Workflow"), Some(&false));
        // A retraction sync writes it into a paper's own scope, so enriching that paper meets it.
        assert_eq!(declared.get("external.RetractionNotice"), Some(&false));

        let mut edited = shipped.clone();
        edited.not_summarized.remove("ci.Workflow");
        edited.summarized.insert("ci.Workflow".into());
        db.enrichment_kind_rules_set(&edited).await.expect("edit");
        let reseed = db
            .seed_default_enrichment_kind_rules()
            .await
            .expect("re-seed");
        assert_eq!(reseed.written(), 0);
        assert_eq!(reseed.edited_kept, [ENRICHMENT_KIND_RULES_KEY]);
        assert_eq!(
            db.enrichment_kind_rules().await.expect("read"),
            Some(edited),
            "a re-seed never reverts the user's declaration"
        );
    }

    /// Writes `body` as the row an earlier release's seed left: the row, and a
    /// record that holds no hash.
    async fn seeded_by_an_earlier_release(db: &SettingsDb, body: Option<&EnrichmentKindRules>) {
        if let Some(body) = body {
            db.setting_set(
                ENRICHMENT_KIND_RULES_KEY,
                &serde_json::to_value(body).expect("json"),
            )
            .await
            .expect("row");
        }
        db.conn()
            .execute(
                "INSERT INTO shipped_seed_rows (seed_set, seed_key, seeded_at)
                 VALUES ('settings', 'enrichment.kind_rules', 'then')",
                (),
            )
            .await
            .expect("record");
    }

    fn earlier_bodies() -> Vec<EnrichmentKindRules> {
        serde_json::from_str(PREVIOUSLY_SHIPPED).expect("earlier bodies")
    }

    /// An install an earlier release seeded holds that release's rules, which
    /// differ from this release's. The seed moves the unedited row to this
    /// release's rules, so every kind they declare is declared there too.
    #[tokio::test]
    async fn an_unedited_row_an_earlier_release_seeded_moves_to_the_shipped_rules() {
        for earlier in earlier_bodies() {
            assert_ne!(
                earlier,
                shipped_enrichment_kind_rules().expect("shipped"),
                "precondition: the earlier body is not this release's"
            );
            let db = SettingsDb::open_in_memory().await.expect("open");
            seeded_by_an_earlier_release(&db, Some(&earlier)).await;
            let seed = db.seed_default_enrichment_kind_rules().await.expect("seed");
            assert_eq!(seed.updated, [ENRICHMENT_KIND_RULES_KEY], "{seed:?}");
            let now = db
                .enrichment_kind_rules()
                .await
                .expect("read")
                .expect("row");
            assert_eq!(now, shipped_enrichment_kind_rules().expect("shipped"));
            assert!(
                db.enrichment_kind_rules_shipped_differences()
                    .await
                    .expect("review")
                    .is_empty()
            );
            let again = db
                .seed_default_enrichment_kind_rules()
                .await
                .expect("re-seed");
            assert_eq!(again, ShippedSeedReport::default(), "the move happens once");
        }
    }

    /// An edited row is kept, named by the seed and listed by the review; a
    /// reset brings the shipped rules back. A removed row stays removed.
    #[tokio::test]
    async fn an_edited_row_is_kept_and_named_and_a_removed_row_stays_removed() {
        let mut edited = earlier_bodies().pop().expect("an earlier body");
        edited.not_summarized.remove("ci.Workflow");
        let db = SettingsDb::open_in_memory().await.expect("open");
        seeded_by_an_earlier_release(&db, Some(&edited)).await;
        let seed = db.seed_default_enrichment_kind_rules().await.expect("seed");
        assert_eq!(seed.edited_kept, [ENRICHMENT_KIND_RULES_KEY], "{seed:?}");
        assert_eq!(
            db.enrichment_kind_rules().await.expect("read"),
            Some(edited),
            "the user's edit is kept"
        );
        let review = db
            .enrichment_kind_rules_shipped_differences()
            .await
            .expect("review");
        let [diff] = review.as_slice() else {
            panic!("one difference: {review:?}");
        };
        assert_eq!(diff.id, "settings/enrichment.kind_rules");
        db.reset_to_shipped(&diff.id).await.expect("reset");
        assert_eq!(
            db.enrichment_kind_rules().await.expect("read"),
            Some(shipped_enrichment_kind_rules().expect("shipped"))
        );
        assert!(
            db.seed_default_enrichment_kind_rules()
                .await
                .expect("re-seed")
                .edited_kept
                .is_empty()
        );

        let removed = SettingsDb::open_in_memory().await.expect("open");
        seeded_by_an_earlier_release(&removed, None).await;
        assert_eq!(
            removed
                .seed_default_enrichment_kind_rules()
                .await
                .expect("seed"),
            ShippedSeedReport::default()
        );
        assert_eq!(removed.enrichment_kind_rules().await.expect("read"), None);
    }

    /// The reason a person reads beside these kinds says how a search meets them.
    #[test]
    fn the_shipped_reason_says_a_default_search_leaves_these_kinds_out() {
        let shipped = shipped_enrichment_kind_rules().expect("shipped");
        let why = shipped.why.get("not_summarized").expect("a reason");
        for phrase in [
            "A default search leaves out lock file and package nodes",
            "name their kind to find them",
        ] {
            assert!(why.contains(phrase), "{phrase:?} is missing from {why:?}");
        }
    }

    #[test]
    fn a_kind_under_both_classes_is_refused() {
        let rules = EnrichmentKindRules {
            summarized: ["ci.Workflow".to_string()].into(),
            not_summarized: ["ci.Workflow".to_string()].into(),
            why: BTreeMap::new(),
        };
        assert!(matches!(
            rules.declared(),
            Err(SettingsError::CorruptRow(m)) if m.contains("ci.Workflow")
        ));
    }

    #[tokio::test]
    async fn a_malformed_row_is_corrupt_not_absent() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            ENRICHMENT_KIND_RULES_KEY,
            &serde_json::json!({"skip": ["x"]}),
        )
        .await
        .expect("write");
        assert!(matches!(
            db.enrichment_kind_rules().await,
            Err(SettingsError::CorruptRow(_))
        ));
    }
}
