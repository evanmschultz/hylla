//! The `unit_kind_rules` repo: per language, which parser node kinds are
//! function-level UNITS (content + summary embedded), CONTAINERS (summary
//! embedded only) or GRAPH-ONLY (never summarized, never embedded).
//!
//! A DECLARATION, never a compiled table: the shipped defaults are data
//! (`seed/unit_kind_rules.json`) written by
//! [`SettingsDb::seed_default_unit_rules`] as ordinary rows the user edits or
//! removes; re-seeding never overwrites a row. A kind with no row is an error
//! at lookup ([`hylla_model::UnitRuleError::UndeclaredKind`]), so a new grammar
//! kind can never be embedded or summarized by accident.

use std::collections::BTreeMap;

use hylla_model::{UnitClass, UnitRules};
use libsql::{Row, Value};

use crate::retry::execute_with_lock_retry;
use crate::seed::{SeedRow, seed_set};
use crate::{SettingsDb, SettingsError, util};

/// The shipped defaults as data, grouped by class so a reviewer reads each
/// language's split at a glance.
const SEED_UNIT_RULES: &str = include_str!("../seed/unit_kind_rules.json");

/// One language in the seed file: `class → kinds`, plus a one-line `why` per
/// class so a reviewer can contest each classification where it is made.
#[derive(serde::Deserialize)]
struct SeedLanguage {
    why: BTreeMap<String, String>,
    #[serde(flatten)]
    classes: BTreeMap<String, Vec<String>>,
}

/// Parses and validates the shipped seed into one [`UnitRules`] per language:
/// an unknown class spelling, a kind under two classes, or a class with kinds
/// but no `why` is refused here, so a malformed seed never partially lands.
fn seed_rules() -> Result<Vec<UnitRules>, SettingsError> {
    parse_seed(SEED_UNIT_RULES)
}

fn parse_seed(src: &str) -> Result<Vec<UnitRules>, SettingsError> {
    let corrupt = |msg: String| SettingsError::CorruptRow(format!("shipped unit-rule seed: {msg}"));
    let seed: BTreeMap<String, SeedLanguage> = serde_json::from_str(src)?;
    let mut out = Vec::with_capacity(seed.len());
    for (language, declared) in seed {
        for class in declared.why.keys() {
            class
                .parse::<UnitClass>()
                .map_err(|e| corrupt(format!("{language} why: {e}")))?;
        }
        let mut pairs = Vec::new();
        for (class, kinds) in declared.classes {
            let parsed: UnitClass = class.parse().map_err(|e| corrupt(format!("{e}")))?;
            if !kinds.is_empty() && !declared.why.contains_key(&class) {
                return Err(corrupt(format!(
                    "{language}/{class} declares kinds with no why"
                )));
            }
            pairs.extend(kinds.into_iter().map(|k| (k, parsed)));
        }
        let rules = UnitRules::new(language.to_ascii_lowercase(), pairs)
            .map_err(|e| SettingsError::CorruptRow(format!("shipped unit-rule seed: {e}")))?;
        out.push(rules);
    }
    Ok(out)
}

impl SettingsDb {
    /// Declares (upsert on `(language, kind)`) the class of one node kind.
    ///
    /// # Errors
    /// Timestamp or driver failures (an empty language or kind violates the
    /// table's `CHECK`).
    pub async fn unit_rule_set(
        &self,
        language: &str,
        kind: &str,
        class: UnitClass,
    ) -> Result<(), SettingsError> {
        let params = vec![
            Value::Text(language.to_ascii_lowercase()),
            Value::Text(kind.to_string()),
            Value::Text(class.as_str().to_string()),
            Value::Text(util::now_rfc3339()?),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO unit_kind_rules (language, kind, class, updated_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(language, kind) DO UPDATE SET
                        class = excluded.class, updated_at = excluded.updated_at",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Removes the declaration of one kind; returns `true` iff a row existed.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn unit_rule_remove(
        &self,
        language: &str,
        kind: &str,
    ) -> Result<bool, SettingsError> {
        let params = vec![
            Value::Text(language.to_ascii_lowercase()),
            Value::Text(kind.to_string()),
        ];
        let affected = execute_with_lock_retry(
            || {
                self.conn().execute(
                    "DELETE FROM unit_kind_rules WHERE language = ?1 AND kind = ?2",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Loads `language`'s whole declaration. An empty declaration is returned
    /// as such: every lookup against it then fails naming language and kind,
    /// which is the loud error an undeclared language owes.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a stored class no rule admits; driver
    /// failures.
    pub async fn unit_rules(&self, language: &str) -> Result<UnitRules, SettingsError> {
        let language = language.to_ascii_lowercase();
        let mut rows = self
            .conn()
            .query(
                "SELECT kind, class FROM unit_kind_rules WHERE language = ?1 ORDER BY kind",
                [Value::Text(language.clone())],
            )
            .await?;
        let mut pairs = Vec::new();
        while let Some(row) = rows.next().await? {
            pairs.push(row_to_pair(&row)?);
        }
        UnitRules::new(language, pairs)
            .map_err(|e| SettingsError::CorruptRow(format!("unit_kind_rules: {e}")))
    }

    /// Loads every language's declaration, one [`UnitRules`] per language that
    /// has at least one row.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a stored class no rule admits; driver
    /// failures.
    pub async fn unit_rules_all(&self) -> Result<Vec<UnitRules>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT language, kind, class FROM unit_kind_rules ORDER BY language, kind",
                (),
            )
            .await?;
        let mut by_language: BTreeMap<String, Vec<(String, UnitClass)>> = BTreeMap::new();
        while let Some(row) = rows.next().await? {
            let language: String = row.get(0)?;
            let kind: String = row.get(1)?;
            let class: String = row.get(2)?;
            let class = class.parse().map_err(|e| {
                SettingsError::CorruptRow(format!("unit_kind_rules `{language}`/`{kind}`: {e}"))
            })?;
            by_language.entry(language).or_default().push((kind, class));
        }
        by_language
            .into_iter()
            .map(|(language, pairs)| {
                UnitRules::new(language, pairs)
                    .map_err(|e| SettingsError::CorruptRow(format!("unit_kind_rules: {e}")))
            })
            .collect()
    }

    /// Writes every shipped `(language, kind)` declaration never seeded before.
    /// A row the user edited or removed stays as the user left it; a kind a
    /// newer seed adds is inserted. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_unit_rules(&self) -> Result<usize, SettingsError> {
        self.seed_unit_rules_from(seed_rules()?).await
    }

    async fn seed_unit_rules_from(&self, seed: Vec<UnitRules>) -> Result<usize, SettingsError> {
        let now = util::now_rfc3339()?;
        let rows = seed
            .iter()
            .flat_map(|rules| {
                rules.iter().map(|(kind, class)| SeedRow {
                    key: format!("{}/{kind}", rules.language()),
                    params: vec![
                        Value::Text(rules.language().to_string()),
                        Value::Text(kind.to_string()),
                        Value::Text(class.as_str().to_string()),
                        Value::Text(now.clone()),
                    ],
                })
            })
            .collect();
        seed_set(
            self.conn(),
            "unit_kind_rules",
            "INSERT INTO unit_kind_rules (language, kind, class, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(language, kind) DO NOTHING",
            rows,
            &now,
        )
        .await
    }

    /// Seeds every shipped declaration ingest and enrichment read — unit rules
    /// and language-server declarations — writing only keys never seeded
    /// before, so removals and edits survive. One entry point so
    /// no startup path can seed one half and forget the other. Returns the
    /// count inserted.
    ///
    /// # Errors
    /// Either seed's failure; the first one stops the call.
    pub async fn seed_default_ingest_declarations(&self) -> Result<usize, SettingsError> {
        Ok(self.seed_default_unit_rules().await? + self.seed_default_lsp_servers().await?)
    }
}

fn row_to_pair(row: &Row) -> Result<(String, UnitClass), SettingsError> {
    let kind: String = row.get(0)?;
    let class: String = row.get(1)?;
    let class = class
        .parse()
        .map_err(|e| SettingsError::CorruptRow(format!("unit_kind_rules `{kind}`: {e}")))?;
    Ok((kind, class))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_model::UnitRuleError;

    const CODE_LANGUAGES: [&str; 6] = ["go", "javascript", "python", "rust", "tsx", "typescript"];

    const SEEDED_LANGUAGES: [&str; 14] = [
        "css",
        "go",
        "html",
        "javascript",
        "json",
        "markdown",
        "python",
        "rust",
        "text",
        "toml",
        "tsx",
        "typescript",
        "xml",
        "yaml",
    ];

    /// Every code language ships a declaration covering all three classes.
    #[tokio::test]
    async fn each_code_language_ships_units_containers_and_graph_only() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(db.seed_default_unit_rules().await.expect("seed") > 0);
        for lang in CODE_LANGUAGES {
            let rules = db.unit_rules(lang).await.expect("load");
            assert!(!rules.is_empty(), "{lang} ships no rules");
            let classes: std::collections::BTreeSet<UnitClass> =
                rules.iter().map(|(_, c)| c).collect();
            assert!(
                classes.contains(&UnitClass::Unit),
                "{lang} declares no unit"
            );
            assert!(
                classes.contains(&UnitClass::GraphOnly),
                "{lang} declares nothing graph-only"
            );
        }
    }

    /// Editing a row changes the classification the lookup returns, and a
    /// re-seed does not revert the edit.
    #[tokio::test]
    async fn edited_declaration_row_changes_the_classification() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        assert_eq!(
            db.unit_rules("rust")
                .await
                .expect("load")
                .classify("struct_item"),
            Ok(UnitClass::Unit)
        );
        db.unit_rule_set("rust", "struct_item", UnitClass::Container)
            .await
            .expect("edit");
        assert_eq!(
            db.unit_rules("rust")
                .await
                .expect("load")
                .classify("struct_item"),
            Ok(UnitClass::Container)
        );
        assert_eq!(db.seed_default_unit_rules().await.expect("re-seed"), 0);
        assert_eq!(
            db.unit_rules("rust")
                .await
                .expect("load")
                .classify("struct_item"),
            Ok(UnitClass::Container),
            "re-seed must not revert a user edit"
        );
    }

    /// A removed row is an undeclared kind: loud, naming language and kind.
    #[tokio::test]
    async fn undeclared_kind_is_typed_error_naming_language_and_kind() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        assert!(
            db.unit_rule_remove("go", "function_declaration")
                .await
                .expect("rm")
        );
        assert_eq!(
            db.unit_rules("go")
                .await
                .expect("load")
                .classify("function_declaration"),
            Err(UnitRuleError::UndeclaredKind {
                language: "go".into(),
                kind: "function_declaration".into(),
            })
        );
        assert_eq!(
            db.unit_rules("cobol")
                .await
                .expect("load")
                .classify("paragraph"),
            Err(UnitRuleError::UndeclaredKind {
                language: "cobol".into(),
                kind: "paragraph".into(),
            })
        );
    }

    /// Loading every declaration returns each seeded language once, and
    /// carries an edit the same as the per-language read.
    #[tokio::test]
    async fn every_declaration_loads_once_per_language_with_edits() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(db.unit_rules_all().await.expect("empty").is_empty());
        db.seed_default_unit_rules().await.expect("seed");
        db.unit_rule_set("rust", "let_declaration", UnitClass::Unit)
            .await
            .expect("edit");
        let all = db.unit_rules_all().await.expect("load all");
        let langs: Vec<&str> = all.iter().map(UnitRules::language).collect();
        assert_eq!(langs, SEEDED_LANGUAGES);
        for rules in &all {
            assert_eq!(
                rules,
                &db.unit_rules(rules.language()).await.expect("load one")
            );
        }
        let rust = all.iter().find(|r| r.language() == "rust").expect("rust");
        assert_eq!(rust.classify("let_declaration"), Ok(UnitClass::Unit));
    }

    /// A raw row whose class no rule admits is refused by the table `CHECK`.
    #[tokio::test]
    async fn check_constraint_rejects_unknown_class() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(
            db.conn()
                .execute(
                    "INSERT INTO unit_kind_rules (language, kind, class, updated_at)
                     VALUES ('rust', 'function_item', 'leaf', 'now')",
                    (),
                )
                .await
                .is_err()
        );
    }

    /// The shipped seed parses, and no kind sits under two classes.
    #[test]
    fn shipped_seed_declares_each_kind_once() {
        let rules = seed_rules().expect("seed parses with no duplicate kind");
        let langs: Vec<&str> = rules.iter().map(UnitRules::language).collect();
        assert_eq!(langs, SEEDED_LANGUAGES);
    }

    /// A class carrying kinds with no stated reason is refused, as is a reason
    /// keyed by a class no rule admits.
    #[test]
    fn seed_class_without_why_is_refused() {
        assert!(matches!(
            parse_seed(r#"{"text": {"why": {}, "graph_only": ["line"]}}"#),
            Err(SettingsError::CorruptRow(m)) if m.contains("text/graph_only")
        ));
        assert!(matches!(
            parse_seed(r#"{"text": {"why": {"leaf": "x"}, "graph_only": []}}"#),
            Err(SettingsError::CorruptRow(m)) if m.contains("leaf")
        ));
        assert!(
            parse_seed(r#"{"text": {"why": {"graph_only": "x"}, "graph_only": ["line"]}}"#).is_ok()
        );
    }

    /// A removed shipped rule stays removed across a reopen and re-seed, and
    /// an edited one stays edited.
    #[tokio::test]
    async fn removed_unit_rule_stays_gone_after_reopen_and_reseed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = SettingsDb::open(&path).await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        assert!(db.unit_rule_remove("text", "line").await.expect("rm"));
        db.unit_rule_set("rust", "struct_item", UnitClass::Container)
            .await
            .expect("edit");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(db.seed_default_unit_rules().await.expect("re-seed"), 0);
        assert_eq!(
            db.unit_rules("text").await.expect("load").classify("line"),
            Err(UnitRuleError::UndeclaredKind {
                language: "text".into(),
                kind: "line".into(),
            })
        );
        assert_eq!(
            db.unit_rules("rust")
                .await
                .expect("load")
                .classify("struct_item"),
            Ok(UnitClass::Container)
        );
    }

    /// A kind a newer seed adds is inserted on upgrade, while a kind the user
    /// removed under the older seed stays removed.
    #[tokio::test]
    async fn new_seed_row_appears_on_upgrade() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let older: Vec<UnitRules> = seed_rules()
            .expect("seed")
            .into_iter()
            .filter(|r| r.language() != "yaml")
            .collect();
        db.seed_unit_rules_from(older).await.expect("older seed");
        assert!(db.unit_rules("yaml").await.expect("load").is_empty());
        assert!(db.unit_rule_remove("text", "line").await.expect("rm"));
        assert_eq!(db.seed_default_unit_rules().await.expect("upgrade"), 1);
        assert_eq!(
            db.unit_rules("yaml")
                .await
                .expect("load")
                .classify("block_mapping_pair"),
            Ok(UnitClass::GraphOnly)
        );
        assert!(db.unit_rules("text").await.expect("load").is_empty());
    }

    /// The grammar-free fallback language is declared, so a repo's non-code
    /// files classify instead of failing the whole frontier.
    #[tokio::test]
    async fn text_line_is_declared_graph_only() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        assert_eq!(
            db.unit_rules("text").await.expect("load").classify("line"),
            Ok(UnitClass::GraphOnly)
        );
    }

    /// The combined seed writes both declarations and a second call inserts
    /// nothing, leaving an edited unit rule as edited.
    #[tokio::test]
    async fn ingest_declarations_seed_both_and_keep_edits() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(db.seed_default_ingest_declarations().await.expect("seed") > 0);
        assert!(!db.unit_rules_all().await.expect("rules").is_empty());
        db.lsp_get("rust").await.expect("rust server seeded");
        db.unit_rule_set("text", "line", UnitClass::Unit)
            .await
            .expect("edit");
        assert_eq!(
            db.seed_default_ingest_declarations()
                .await
                .expect("re-seed"),
            0
        );
        assert_eq!(
            db.unit_rules("text").await.expect("load").classify("line"),
            Ok(UnitClass::Unit)
        );
    }
}
