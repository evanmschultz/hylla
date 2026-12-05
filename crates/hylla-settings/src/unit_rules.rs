//! The `unit_kind_rules` repo: per language, which parser node kinds are
//! function-level UNITS (content + summary embedded), CONTAINERS (summary
//! embedded only) or GRAPH-ONLY (never summarized, never embedded); and, in
//! `unit_language_rules`, whether a language's code is ingested only with a
//! runnable language server; and, in `settings` rows per language, which
//! unit kinds that server's call hierarchy is asked about, where the language
//! re-exports, and which syntax kinds belong to the item they sit on.
//!
//! A DECLARATION, never a compiled table: the shipped defaults are data
//! (`seed/unit_kind_rules.json`) written by
//! [`SettingsDb::seed_default_unit_rules`] as ordinary rows the user edits or
//! removes; re-seeding never overwrites a row. A kind with no row is an error
//! at lookup ([`hylla_model::UnitRuleError::UndeclaredKind`]), so a new grammar
//! kind can never be embedded or summarized by accident.

use std::collections::{BTreeMap, BTreeSet};

use hylla_model::{ContainerScope, LanguageContainer, ReExportRule, UnitClass, UnitRules};
use serde_json::Value as Json;

use crate::db::{Row, Value};
use crate::enrich_kinds::ENRICHMENT_KIND_RULES_SEED_SET;
use crate::lsp::LSP_SEED_SET;
use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::retry::{count_returned_with_lock_retry, execute_with_lock_retry};
use crate::seed::{
    SeedRow, ShippedDifference, ShippedSeedReport, canonical_hash, seed_set, shipped_row_id,
    unreadable,
};
use crate::{SealDriverError, SettingsDb, SettingsError, util};

/// The shipped defaults as data, grouped by class so a reviewer reads each
/// language's split at a glance.
const SEED_UNIT_RULES: &str = include_str!("../seed/unit_kind_rules.json");

/// One language in the seed file: `class → kinds`, plus a one-line `why` per
/// class so a reviewer can contest each classification where it is made, and
/// whether its code needs a language server. `requires_server` has no default:
/// a language shipped without it would silently decide whether its code may
/// ingest without edges. `above_file` is absent for a language whose grouping
/// above the file Hylla cannot yet form.
///
/// Spelled `above_file`, never `container`: `container` is already a
/// [`UnitClass`] spelling carrying that language's container KINDS, and one
/// key cannot mean both a class list and a grouping declaration.
#[derive(serde::Deserialize)]
struct SeedLanguage {
    requires_server: bool,
    /// Why this language's code does or does not refuse without a server,
    /// contestable where the flag is set. Required where `requires_server` is
    /// true: a refusal nobody justified is one nobody can argue with.
    #[serde(default)]
    server_why: Option<String>,
    why: BTreeMap<String, String>,
    #[serde(default)]
    above_file: Option<SeedContainer>,
    /// Required where `requires_server` is true: an absent list would ask the
    /// server about nothing and drop every call edge without a word.
    #[serde(default)]
    call_hierarchy: Option<SeedCallHierarchy>,
    /// Absent for a language with no re-export a server can place.
    #[serde(default)]
    re_exports: Option<SeedReExports>,
    /// Absent for a language whose items take in no block of their own kind.
    #[serde(default)]
    attaches: Option<SeedAttaches>,
    #[serde(flatten)]
    classes: BTreeMap<String, Vec<String>>,
}

/// Where a language re-exports, with why, contestable where it is made.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedReExports {
    statements: BTreeSet<String>,
    #[serde(default)]
    requires_child: Option<String>,
    names: BTreeSet<String>,
    #[serde(default)]
    separators: BTreeSet<String>,
    #[serde(default)]
    sources: BTreeSet<String>,
    #[serde(default)]
    skip: BTreeSet<String>,
    #[serde(default)]
    files: BTreeSet<String>,
    why: String,
}

/// The `settings` key holding `language`'s re-export rule.
fn re_exports_key(language: &str) -> String {
    format!("unit_rules.re_exports.{language}")
}

/// The syntax kinds whose bytes belong to the item they sit on or hold, with
/// why, contestable where it is made.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedAttaches {
    kinds: Vec<String>,
    why: String,
}

/// The `settings` key holding `language`'s attaching kinds.
fn attaches_key(language: &str) -> String {
    format!("unit_rules.attaches.{language}")
}

/// The unit kinds a language's call hierarchy is asked about.
#[derive(serde::Deserialize)]
struct SeedCallHierarchy {
    kinds: Vec<String>,
    /// Why these kinds and not the other units, contestable where it is made.
    why: String,
}

/// The `settings` key holding `language`'s call-hierarchy kinds: one row per
/// language, so a language a newer seed adds lands without touching an edit.
fn call_hierarchy_key(language: &str) -> String {
    format!("unit_rules.call_hierarchy.{language}")
}

/// One language's shipped container-above-the-file declaration.
#[derive(serde::Deserialize)]
struct SeedContainer {
    kind: String,
    scope: String,
    /// Why this grouping is the language's own, contestable where it is made.
    #[allow(dead_code)]
    why: String,
}

/// One language's shipped declaration.
struct SeedDeclaration {
    rules: UnitRules,
    requires_server: bool,
    container: Option<LanguageContainer>,
}

/// Parses and validates the shipped seed into one declaration per language:
/// an unknown class spelling, a kind under two classes, a class with kinds but
/// no `why`, or a missing `requires_server` is refused here, so a malformed
/// seed never partially lands.
fn seed_rules() -> Result<Vec<SeedDeclaration>, SettingsError> {
    parse_seed(SEED_UNIT_RULES)
}

/// The shipped per-language declarations exactly as a freshly seeded
/// settings.db holds them, for a caller that holds no settings.db of its own.
///
/// # Errors
/// A malformed shipped seed.
pub fn shipped_unit_rules() -> Result<Vec<UnitRules>, SettingsError> {
    Ok(seed_rules()?.into_iter().map(|d| d.rules).collect())
}

/// Every shipped language's declared `requires_server`, as a freshly seeded
/// settings.db holds it, for a caller that holds no settings.db of its own.
///
/// # Errors
/// A malformed shipped seed.
pub fn shipped_language_requirements() -> Result<BTreeMap<String, bool>, SettingsError> {
    Ok(seed_rules()?
        .into_iter()
        .map(|d| (d.rules.language().to_string(), d.requires_server))
        .collect())
}

fn parse_seed(src: &str) -> Result<Vec<SeedDeclaration>, SettingsError> {
    let corrupt = |msg: String| SettingsError::CorruptRow(format!("shipped unit-rule seed: {msg}"));
    let seed: BTreeMap<String, SeedLanguage> = serde_json::from_str(src)?;
    let mut out = Vec::with_capacity(seed.len());
    for (language, declared) in seed {
        let justified = declared
            .server_why
            .as_deref()
            .is_some_and(|w| !w.is_empty());
        if declared.requires_server && !justified {
            return Err(corrupt(format!(
                "{language} requires a server with no `server_why`"
            )));
        }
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
        let call_kinds = match declared.call_hierarchy {
            Some(calls) if calls.why.trim().is_empty() => {
                return Err(corrupt(format!("{language} call_hierarchy has no `why`")));
            }
            Some(calls) => calls.kinds,
            None if declared.requires_server => {
                return Err(corrupt(format!(
                    "{language} requires a server with no `call_hierarchy`"
                )));
            }
            None => Vec::new(),
        };
        let re_exports = match declared.re_exports {
            Some(r) if r.why.trim().is_empty() => {
                return Err(corrupt(format!("{language} re_exports has no `why`")));
            }
            Some(r) => Some(ReExportRule {
                statements: r.statements,
                requires_child: r.requires_child,
                names: r.names,
                separators: r.separators,
                sources: r.sources,
                skip: r.skip,
                files: r.files,
            }),
            None => None,
        };
        let attaches = match declared.attaches {
            Some(a) if a.why.trim().is_empty() => {
                return Err(corrupt(format!("{language} attaches has no `why`")));
            }
            Some(a) => a.kinds,
            None => Vec::new(),
        };
        let rules = UnitRules::new(language.to_ascii_lowercase(), pairs)
            .map_err(|e| SettingsError::CorruptRow(format!("shipped unit-rule seed: {e}")))?
            .with_call_hierarchy(call_kinds)
            .with_attaches(attaches)
            .with_re_exports(re_exports)
            .map_err(|e| corrupt(format!("{e}")))?;
        rules
            .check_call_hierarchy()
            .map_err(|e| corrupt(format!("{e}")))?;
        let container = declared
            .above_file
            .map(|c| {
                let scope: ContainerScope = c
                    .scope
                    .parse()
                    .map_err(|e| corrupt(format!("{language} above_file: {e}")))?;
                LanguageContainer::new(c.kind, scope)
                    .map_err(|e| corrupt(format!("{language} above_file: {e}")))
            })
            .transpose()?;
        out.push(SeedDeclaration {
            rules,
            requires_server: declared.requires_server,
            container,
        });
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
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM unit_kind_rules WHERE language = ?1 AND kind = ?2
                     RETURNING kind",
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
        let rows = self
            .conn()
            .query(
                "SELECT kind, class FROM unit_kind_rules WHERE language = ?1 ORDER BY kind",
                [Value::Text(language.clone())],
            )
            .await
            .seal()?;
        let pairs = rows
            .map(|row| row_to_pair(&row))
            .collect::<Result<_, _>>()?;
        self.assemble(language, pairs).await
    }

    /// One language's rows joined with its call-hierarchy, attaching and
    /// re-export rows.
    async fn assemble(
        &self,
        language: String,
        pairs: Vec<(String, UnitClass)>,
    ) -> Result<UnitRules, SettingsError> {
        let calls = self.unit_call_hierarchy(&language).await?;
        let attaches = self.unit_attaches(&language).await?;
        let re_exports = self.unit_re_exports(&language).await?;
        let key = re_exports_key(&language);
        UnitRules::new(language, pairs)
            .map_err(|e| SettingsError::CorruptRow(format!("unit_kind_rules: {e}")))?
            .with_call_hierarchy(calls)
            .with_attaches(attaches)
            .with_re_exports(re_exports)
            .map_err(|e| SettingsError::CorruptRow(format!("settings `{key}`: {e}")))
    }

    /// `language`'s declared re-export rule; `None` when no row declares one.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a rule; driver
    /// failures.
    pub async fn unit_re_exports(
        &self,
        language: &str,
    ) -> Result<Option<ReExportRule>, SettingsError> {
        let key = re_exports_key(&language.to_ascii_lowercase());
        let Some(entry) = self.setting_get(&key).await? else {
            return Ok(None);
        };
        serde_json::from_value(entry.value)
            .map(Some)
            .map_err(|e| SettingsError::CorruptRow(format!("settings `{key}`: {e}")))
    }

    /// Declares where `language` re-exports, replacing any earlier rule;
    /// `None` removes it, so nothing of the language is asked about.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a rule naming no statement or no name
    /// kind; serialization, timestamp, or driver failures.
    pub async fn unit_re_exports_set(
        &self,
        language: &str,
        rule: Option<&ReExportRule>,
    ) -> Result<(), SettingsError> {
        let language = language.to_ascii_lowercase();
        let key = re_exports_key(&language);
        match rule {
            Some(rule) => {
                rule.check(&language)
                    .map_err(|e| SettingsError::CorruptRow(format!("unit re-exports: {e}")))?;
                self.setting_set(&key, &serde_json::to_value(rule)?).await
            }
            None => self.setting_delete(&key).await.map(|_| ()),
        }
    }

    /// `language`'s declared attaching kinds; empty when no row declares any.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not an array of kinds;
    /// driver failures.
    pub async fn unit_attaches(&self, language: &str) -> Result<Vec<String>, SettingsError> {
        let key = attaches_key(&language.to_ascii_lowercase());
        let Some(entry) = self.setting_get(&key).await? else {
            return Ok(Vec::new());
        };
        serde_json::from_value(entry.value)
            .map_err(|e| SettingsError::CorruptRow(format!("settings `{key}`: {e}")))
    }

    /// Declares the syntax kinds whose bytes belong to `language`'s items,
    /// replacing any earlier declaration; an empty list removes it. The row
    /// holds each kind once, sorted, as the seed writes it.
    ///
    /// # Errors
    /// Serialization, timestamp, or driver failures.
    pub async fn unit_attaches_set(
        &self,
        language: &str,
        kinds: &[String],
    ) -> Result<(), SettingsError> {
        let key = attaches_key(&language.to_ascii_lowercase());
        let kinds: BTreeSet<&String> = kinds.iter().collect();
        if kinds.is_empty() {
            return self.setting_delete(&key).await.map(|_| ());
        }
        self.setting_set(&key, &serde_json::to_value(kinds)?).await
    }

    /// `language`'s declared call-hierarchy kinds; empty when no row declares
    /// any.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not an array of kinds;
    /// driver failures.
    pub async fn unit_call_hierarchy(&self, language: &str) -> Result<Vec<String>, SettingsError> {
        let key = call_hierarchy_key(&language.to_ascii_lowercase());
        let Some(entry) = self.setting_get(&key).await? else {
            return Ok(Vec::new());
        };
        serde_json::from_value(entry.value)
            .map_err(|e| SettingsError::CorruptRow(format!("settings `{key}`: {e}")))
    }

    /// Declares the unit kinds `language`'s call hierarchy is asked about,
    /// replacing any earlier declaration.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] naming a kind `language` does not declare
    /// a `unit`; serialization, timestamp, or driver failures.
    pub async fn unit_call_hierarchy_set(
        &self,
        language: &str,
        kinds: &[String],
    ) -> Result<(), SettingsError> {
        let language = language.to_ascii_lowercase();
        self.unit_rules(&language)
            .await?
            .with_call_hierarchy(kinds.iter().cloned())
            .check_call_hierarchy()
            .map_err(|e| SettingsError::CorruptRow(format!("unit call hierarchy: {e}")))?;
        self.setting_set(
            &call_hierarchy_key(&language),
            &serde_json::to_value(kinds)?,
        )
        .await
    }

    /// Loads every language's declaration, one [`UnitRules`] per language that
    /// has at least one row.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a stored class no rule admits; driver
    /// failures.
    pub async fn unit_rules_all(&self) -> Result<Vec<UnitRules>, SettingsError> {
        let rows = self
            .conn()
            .query(
                "SELECT language, kind, class FROM unit_kind_rules ORDER BY language, kind",
                (),
            )
            .await
            .seal()?;
        let mut by_language: BTreeMap<String, Vec<(String, UnitClass)>> = BTreeMap::new();
        for row in rows {
            let language: String = row.get(0).seal()?;
            let kind: String = row.get(1).seal()?;
            let class: String = row.get(2).seal()?;
            let class = class.parse().map_err(|e| {
                SettingsError::CorruptRow(format!("unit_kind_rules `{language}`/`{kind}`: {e}"))
            })?;
            by_language.entry(language).or_default().push((kind, class));
        }
        let mut out = Vec::with_capacity(by_language.len());
        for (language, pairs) in by_language {
            out.push(self.assemble(language, pairs).await?);
        }
        Ok(out)
    }

    /// Declares (upsert on `language`) whether `language`'s code is ingested
    /// only with a runnable language server.
    ///
    /// # Errors
    /// Timestamp or driver failures (an empty language violates the table's
    /// `CHECK`).
    pub async fn unit_language_set_requires_server(
        &self,
        language: &str,
        requires_server: bool,
    ) -> Result<(), SettingsError> {
        let params = vec![
            Value::Text(language.to_ascii_lowercase()),
            Value::Integer(i64::from(requires_server)),
            Value::Text(util::now_rfc3339()?),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO unit_language_rules (language, requires_server, updated_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(language) DO UPDATE SET
                        requires_server = excluded.requires_server,
                        updated_at = excluded.updated_at",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Declares the container `language` forms above its files, or `None` to
    /// declare that it forms none. Returns `true` iff the language had a row.
    ///
    /// An UPDATE, never an upsert: the row also carries `requires_server`, and
    /// inserting one here would decide that declaration silently.
    ///
    /// # Errors
    /// Timestamp or driver failures.
    pub async fn unit_language_set_container(
        &self,
        language: &str,
        container: Option<&LanguageContainer>,
    ) -> Result<bool, SettingsError> {
        let params = vec![
            container_value(container.map(|c| c.kind.as_str())),
            container_value(container.map(|c| c.scope.as_str())),
            Value::Text(util::now_rfc3339()?),
            Value::Text(language.to_ascii_lowercase()),
        ];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "UPDATE unit_language_rules
                        SET container_kind = ?1, container_scope = ?2, updated_at = ?3
                      WHERE language = ?4
                  RETURNING language",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Every language that declares a container above its files, keyed by
    /// language. A language declaring none is absent, never a guessed default.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row declaring one half of the pair,
    /// an unknown scope spelling or an empty kind; driver failures.
    pub async fn unit_language_containers(
        &self,
    ) -> Result<BTreeMap<String, LanguageContainer>, SettingsError> {
        let rows = self
            .conn()
            .query(
                "SELECT language, container_kind, container_scope FROM unit_language_rules
                 ORDER BY language",
                (),
            )
            .await
            .seal()?;
        let mut out = BTreeMap::new();
        for row in rows {
            let language: String = row.get(0).seal()?;
            let kind: Option<String> = row.get(1).seal()?;
            let scope: Option<String> = row.get(2).seal()?;
            let corrupt = |msg: String| {
                SettingsError::CorruptRow(format!("unit_language_rules `{language}`: {msg}"))
            };
            let declared = match (kind, scope) {
                (None, None) => continue,
                (Some(kind), Some(scope)) => {
                    let scope: ContainerScope =
                        scope.parse().map_err(|e| corrupt(format!("{e}")))?;
                    LanguageContainer::new(kind, scope).map_err(|e| corrupt(format!("{e}")))?
                }
                (kind, scope) => {
                    return Err(corrupt(format!(
                        "container declared half-way (kind {kind:?}, scope {scope:?})"
                    )));
                }
            };
            out.insert(language, declared);
        }
        Ok(out)
    }

    /// Every language's declared `requires_server`, keyed by language.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a stored flag the table `CHECK`
    /// should have refused; driver failures.
    pub async fn unit_language_requirements(
        &self,
    ) -> Result<BTreeMap<String, bool>, SettingsError> {
        let rows = self
            .conn()
            .query(
                "SELECT language, requires_server FROM unit_language_rules ORDER BY language",
                (),
            )
            .await
            .seal()?;
        let mut out = BTreeMap::new();
        for row in rows {
            let language: String = row.get(0).seal()?;
            let flag: i64 = row.get(1).seal()?;
            let requires_server = match flag {
                0 => false,
                1 => true,
                other => {
                    return Err(SettingsError::CorruptRow(format!(
                        "unit_language_rules `{language}`: requires_server {other} is neither 0 nor 1"
                    )));
                }
            };
            out.insert(language, requires_server);
        }
        Ok(out)
    }

    /// Writes every shipped `(language, kind)` declaration and every shipped
    /// language's `requires_server` never seeded before. A row the user edited
    /// or removed stays as the user left it; a row a newer seed adds is
    /// inserted. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_unit_rules(&self) -> Result<usize, SettingsError> {
        self.seed_unit_rules_from(seed_rules()?).await
    }

    async fn seed_unit_rules_from(
        &self,
        seed: Vec<SeedDeclaration>,
    ) -> Result<usize, SettingsError> {
        let now = util::now_rfc3339()?;
        let kind_rows = seed
            .iter()
            .flat_map(|declared| {
                let rules = &declared.rules;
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
        let language_rows = seed
            .iter()
            .map(|declared| SeedRow {
                key: declared.rules.language().to_string(),
                params: vec![
                    Value::Text(declared.rules.language().to_string()),
                    Value::Integer(i64::from(declared.requires_server)),
                    Value::Text(now.clone()),
                    container_value(declared.container.as_ref().map(|c| c.kind.as_str())),
                    container_value(declared.container.as_ref().map(|c| c.scope.as_str())),
                ],
            })
            .collect();
        let kinds = seed_set(
            self.conn(),
            "unit_kind_rules",
            "INSERT INTO unit_kind_rules (language, kind, class, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(language, kind) DO NOTHING",
            kind_rows,
            &now,
        )
        .await?;
        let languages = seed_set(
            self.conn(),
            "unit_language_rules",
            "INSERT INTO unit_language_rules
                (language, requires_server, updated_at, container_kind, container_scope)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(language) DO NOTHING",
            language_rows,
            &now,
        )
        .await?;
        let setting_row = |key: String, value: String| SeedRow {
            key: key.clone(),
            params: vec![
                Value::Text(key),
                Value::Text(value),
                Value::Text(now.clone()),
            ],
        };
        let mut setting_rows = Vec::new();
        for declared in &seed {
            let rules = &declared.rules;
            let kinds: Vec<&str> = rules.call_hierarchy_kinds().collect();
            if !kinds.is_empty() {
                setting_rows.push(setting_row(
                    call_hierarchy_key(rules.language()),
                    serde_json::to_string(&kinds)?,
                ));
            }
            if let Some(rule) = rules.re_exports() {
                setting_rows.push(setting_row(
                    re_exports_key(rules.language()),
                    serde_json::to_string(rule)?,
                ));
            }
            if !rules.attaches().is_empty() {
                setting_rows.push(setting_row(
                    attaches_key(rules.language()),
                    serde_json::to_string(rules.attaches())?,
                ));
            }
        }
        let settings = seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            setting_rows,
            &now,
        )
        .await?;
        Ok(kinds + languages + settings)
    }

    /// Seeds every shipped declaration ingest and enrichment read — unit rules,
    /// language-server declarations, their session bounds and pool policy, and
    /// which surface kinds are summarized — so removals and edits survive
    /// (language servers and the surface kinds also move an unedited row to a
    /// newer shipped body).
    /// One entry point so no startup path can seed one half and forget the
    /// other.
    ///
    /// # Errors
    /// Either seed's failure; the first one stops the call.
    pub async fn seed_default_ingest_declarations(
        &self,
    ) -> Result<IngestSeedReport, SettingsError> {
        let units = self.seed_default_unit_rules().await?;
        let lsp = self.seed_default_lsp_servers().await?;
        let kinds = self.seed_default_enrichment_kind_rules().await?;
        let written = units
            + lsp.written()
            + self.seed_default_lsp_session_bounds().await?
            + self.seed_default_lsp_session_pool().await?
            + self.seed_default_artifact_types().await?
            + kinds.written();
        let mut kept = ShippedSeedReport::default();
        kept.absorb(LSP_SEED_SET, lsp);
        kept.absorb(ENRICHMENT_KIND_RULES_SEED_SET, kinds);
        Ok(IngestSeedReport {
            written,
            edited_kept: kept.edited_kept,
        })
    }

    /// Every shipped language whose stored declaration — its kind rows, its
    /// requirement row and its call-hierarchy, re-export and attaching settings — is not
    /// what this release ships. A language the user removed whole is not
    /// listed: removing it was their choice. A part removed alone, such as one
    /// kind row, is listed, since a reset would bring it back.
    pub(crate) async fn unit_rules_shipped_differences(
        &self,
    ) -> Result<Vec<ShippedDifference>, SettingsError> {
        let mut out = Vec::new();
        for declared in seed_rules()? {
            let language = declared.rules.language();
            let shipped = shipped_review_body(&declared)?;
            let yours = match self.stored_review_body(language).await {
                Ok(Some(stored)) => stored,
                Ok(None) => continue,
                Err(e @ (SettingsError::CorruptRow(_) | SettingsError::Json(_))) => unreadable(&e),
                Err(e) => return Err(e),
            };
            if canonical_hash(&yours)? != canonical_hash(&shipped)? {
                out.push(ShippedDifference::new(
                    UNIT_RULES_SEED_SET,
                    language,
                    yours,
                    shipped,
                ));
            }
        }
        Ok(out)
    }

    /// `language`'s stored declaration in the shape [`shipped_review_body`]
    /// gives, read raw so a row no declaration admits still shows what it
    /// holds; `None` when nothing of the language is stored. A stored empty
    /// call-hierarchy list reads as `null`, as the seed's absent one does: both
    /// mean no kinds.
    async fn stored_review_body(&self, language: &str) -> Result<Option<Json>, SettingsError> {
        let mut kinds = serde_json::Map::new();
        let rows = self
            .conn()
            .query(
                "SELECT kind, class FROM unit_kind_rules WHERE language = ?1 ORDER BY kind",
                [Value::Text(language.to_owned())],
            )
            .await
            .seal()?;
        for row in rows {
            let kind: String = row.get(0).seal()?;
            let class: String = row.get(1).seal()?;
            kinds.insert(kind, Json::String(class));
        }
        let requirement = match self
            .conn()
            .query(
                "SELECT requires_server, container_kind, container_scope
                   FROM unit_language_rules WHERE language = ?1",
                [Value::Text(language.to_owned())],
            )
            .await
            .seal()?
            .next()
        {
            Some(row) => {
                let flag: i64 = row.get(0).seal()?;
                let kind: Option<String> = row.get(1).seal()?;
                let scope: Option<String> = row.get(2).seal()?;
                let requires_server = match flag {
                    0 => Json::Bool(false),
                    1 => Json::Bool(true),
                    other => Json::from(other),
                };
                let above_file = if kind.is_none() && scope.is_none() {
                    Json::Null
                } else {
                    serde_json::json!({ "kind": kind, "scope": scope })
                };
                Some((requires_server, above_file))
            }
            None => None,
        };
        let calls = self.setting_get(&call_hierarchy_key(language)).await?;
        let re_exports = self.setting_get(&re_exports_key(language)).await?;
        let attaches = self.setting_get(&attaches_key(language)).await?;
        if kinds.is_empty()
            && requirement.is_none()
            && calls.is_none()
            && re_exports.is_none()
            && attaches.is_none()
        {
            return Ok(None);
        }
        let (requires_server, above_file) = requirement.unwrap_or((Json::Null, Json::Null));
        Ok(Some(review_body(
            kinds,
            requires_server,
            above_file,
            calls
                .map(|e| e.value)
                .filter(|v| v.as_array().is_none_or(|kinds| !kinds.is_empty()))
                .unwrap_or(Json::Null),
            re_exports.map_or(Json::Null, |e| e.value),
            attaches
                .map(|e| e.value)
                .filter(|v| v.as_array().is_none_or(|kinds| !kinds.is_empty()))
                .unwrap_or(Json::Null),
        )))
    }

    /// Writes this release's whole declaration for `language` — its kind
    /// rows, its requirement row and its call-hierarchy, re-export and attaching settings
    /// — over what is stored, bringing back one the user removed. The seed
    /// never rewrites a key it recorded, so this is the one way back.
    ///
    /// # Errors
    /// [`SettingsError::NotShipped`] when no shipped declaration names
    /// `language`; seed, timestamp or driver failures.
    pub async fn unit_rules_reset_to_shipped(&self, language: &str) -> Result<(), SettingsError> {
        let key = language.to_ascii_lowercase();
        let declared = seed_rules()?
            .into_iter()
            .find(|d| d.rules.language() == key)
            .ok_or_else(|| SettingsError::NotShipped {
                id: shipped_row_id(UNIT_RULES_SEED_SET, &key),
            })?;
        let now = util::now_rfc3339()?;
        self.conn()
            .with_conn(move |conn| {
                let rules = &declared.rules;
                let tx = begin_migration_tx(conn)?;
                tx.execute(
                    "DELETE FROM unit_kind_rules WHERE language = ?1",
                    [Value::Text(key.clone())],
                )
                .seal()?;
                for (kind, class) in rules.iter() {
                    tx.execute(
                        "INSERT INTO unit_kind_rules (language, kind, class, updated_at)
                         VALUES (?1, ?2, ?3, ?4)",
                        [
                            Value::Text(key.clone()),
                            Value::Text(kind.to_string()),
                            Value::Text(class.as_str().to_string()),
                            Value::Text(now.clone()),
                        ],
                    )
                    .seal()?;
                }
                tx.execute(
                    "INSERT INTO unit_language_rules
                        (language, requires_server, updated_at, container_kind, container_scope)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(language) DO UPDATE SET
                        requires_server = excluded.requires_server,
                        updated_at = excluded.updated_at,
                        container_kind = excluded.container_kind,
                        container_scope = excluded.container_scope",
                    [
                        Value::Text(key.clone()),
                        Value::Integer(i64::from(declared.requires_server)),
                        Value::Text(now.clone()),
                        container_value(declared.container.as_ref().map(|c| c.kind.as_str())),
                        container_value(declared.container.as_ref().map(|c| c.scope.as_str())),
                    ],
                )
                .seal()?;
                let mut settings = Vec::new();
                let kinds: Vec<&str> = rules.call_hierarchy_kinds().collect();
                if !kinds.is_empty() {
                    settings.push((call_hierarchy_key(&key), serde_json::to_string(&kinds)?));
                }
                if let Some(rule) = rules.re_exports() {
                    settings.push((re_exports_key(&key), serde_json::to_string(rule)?));
                }
                if !rules.attaches().is_empty() {
                    settings.push((attaches_key(&key), serde_json::to_string(rules.attaches())?));
                }
                tx.execute(
                    "DELETE FROM settings WHERE key IN (?1, ?2, ?3)",
                    [
                        Value::Text(call_hierarchy_key(&key)),
                        Value::Text(re_exports_key(&key)),
                        Value::Text(attaches_key(&key)),
                    ],
                )
                .seal()?;
                for (setting, value) in settings {
                    tx.execute(
                        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)",
                        [
                            Value::Text(setting),
                            Value::Text(value),
                            Value::Text(now.clone()),
                        ],
                    )
                    .seal()?;
                }
                commit_migration_tx(tx)
            })
            .await
    }
}

/// The set a language's unit rules are reviewed and reset under, as `<set>/<language>`.
pub const UNIT_RULES_SEED_SET: &str = "unit_language_rules";

/// What [`SettingsDb::seed_default_ingest_declarations`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IngestSeedReport {
    /// Rows written.
    pub written: usize,
    /// `<set>/<key>` of every row kept as the user's edit although this release ships a
    /// different body. A host must say so: the edit may be holding back a fix.
    pub edited_kept: Vec<String>,
}

/// One shipped language's declaration as a review shows it, in the shape the
/// seed writes it: a setting the seed does not write reads as `null`.
fn shipped_review_body(declared: &SeedDeclaration) -> Result<Json, SettingsError> {
    let rules = &declared.rules;
    let kinds = rules
        .iter()
        .map(|(kind, class)| (kind.to_owned(), Json::from(class.as_str())))
        .collect();
    let above_file = declared.container.as_ref().map_or(
        Json::Null,
        |c| serde_json::json!({ "kind": c.kind.as_str(), "scope": c.scope.as_str() }),
    );
    let calls: Vec<&str> = rules.call_hierarchy_kinds().collect();
    let calls = if calls.is_empty() {
        Json::Null
    } else {
        serde_json::to_value(&calls)?
    };
    let re_exports = match rules.re_exports() {
        Some(rule) => serde_json::to_value(rule)?,
        None => Json::Null,
    };
    let attaches = if rules.attaches().is_empty() {
        Json::Null
    } else {
        serde_json::to_value(rules.attaches())?
    };
    Ok(review_body(
        kinds,
        Json::Bool(declared.requires_server),
        above_file,
        calls,
        re_exports,
        attaches,
    ))
}

/// The one shape both sides of a unit-rules difference take, so they compare key by key.
fn review_body(
    kinds: serde_json::Map<String, Json>,
    requires_server: Json,
    above_file: Json,
    call_hierarchy: Json,
    re_exports: Json,
    attaches: Json,
) -> Json {
    serde_json::json!({
        "kinds": kinds,
        "requires_server": requires_server,
        "above_file": above_file,
        "call_hierarchy": call_hierarchy,
        "re_exports": re_exports,
        "attaches": attaches,
    })
}

/// A declared container column, or SQL `NULL` for a language that forms none.
fn container_value(declared: Option<&str>) -> Value {
    match declared {
        Some(text) => Value::Text(text.to_string()),
        None => Value::Null,
    }
}

fn row_to_pair(row: &Row) -> Result<(String, UnitClass), SettingsError> {
    let kind: String = row.get(0).seal()?;
    let class: String = row.get(1).seal()?;
    let class = class
        .parse()
        .map_err(|e| SettingsError::CorruptRow(format!("unit_kind_rules `{kind}`: {e}")))?;
    Ok((kind, class))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_model::UnitRuleError;

    /// The languages whose cross-file edges only a language server can resolve,
    /// and so the only ones whose code ingests only with a runnable server.
    const SERVER_LANGUAGES: [&str; 6] = ["go", "javascript", "python", "rust", "tsx", "typescript"];

    /// The languages whose units live INSIDE the file, so the file holds them
    /// and embeds only its summary. Every other language's file IS the unit.
    const FILE_IS_CONTAINER: [&str; 6] =
        ["go", "javascript", "python", "rust", "tsx", "typescript"];

    const SEEDED_LANGUAGES: [&str; 30] = [
        "astro",
        "bash",
        "css",
        "dockerfile",
        "go",
        "gomod",
        "html",
        "ini",
        "javascript",
        "json",
        "just",
        "makefile",
        "markdown",
        "powershell",
        "proto",
        "python",
        "requirements",
        "rst",
        "ruby",
        "rust",
        "sql",
        "svelte",
        "text",
        "toml",
        "tsx",
        "typescript",
        "vue",
        "xml",
        "yaml",
        "zsh",
    ];

    /// A language whose whole declaration the user removed comes back whole on
    /// reset, and stays back across a re-seed; a language the release does not
    /// ship cannot be reset into existence.
    #[tokio::test]
    async fn reset_brings_back_a_removed_language_whole() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        let shipped_rules = db.unit_rules("python").await.expect("load");
        let shipped_re_exports = db.unit_re_exports("python").await.expect("re-exports");
        let shipped_calls = db.unit_call_hierarchy("python").await.expect("calls");
        for sql in [
            "DELETE FROM unit_kind_rules",
            "DELETE FROM unit_language_rules",
            "DELETE FROM settings WHERE key LIKE 'unit_rules.%'",
        ] {
            db.conn().execute(sql, ()).await.expect("remove");
        }
        assert!(
            db.unit_language_requirements()
                .await
                .expect("load")
                .is_empty()
        );

        db.reset_to_shipped("unit_language_rules/python")
            .await
            .expect("python ships");
        db.seed_default_unit_rules().await.expect("re-seed");
        assert_eq!(
            db.unit_language_requirements().await.expect("load"),
            BTreeMap::from([("python".to_owned(), true)])
        );
        assert_eq!(db.unit_rules("python").await.expect("load"), shipped_rules);
        assert_eq!(
            db.unit_re_exports("python").await.expect("re-exports"),
            shipped_re_exports
        );
        assert_eq!(
            db.unit_call_hierarchy("python").await.expect("calls"),
            shipped_calls
        );
        assert!(!shipped_calls.is_empty() && shipped_re_exports.is_some());

        let err = db
            .reset_to_shipped("unit_language_rules/zig")
            .await
            .expect_err("not shipped");
        assert!(matches!(err, SettingsError::NotShipped { .. }), "{err:?}");
    }

    /// Every language whose units live inside the file ships both a unit and a
    /// graph-only declaration, so neither class is decided off the declaration.
    #[tokio::test]
    async fn each_code_language_ships_units_containers_and_graph_only() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(db.seed_default_unit_rules().await.expect("seed") > 0);
        for lang in FILE_IS_CONTAINER {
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
        let langs: Vec<&str> = rules.iter().map(|d| d.rules.language()).collect();
        assert_eq!(langs, SEEDED_LANGUAGES);
    }

    /// Exactly the code languages ship as requiring a language server.
    #[tokio::test]
    async fn shipped_requires_server_is_true_for_code_languages_only() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        let requirements = db.unit_language_requirements().await.expect("load");
        let languages: Vec<&str> = requirements.keys().map(String::as_str).collect();
        assert_eq!(languages, SEEDED_LANGUAGES);
        let requiring: Vec<&str> = requirements
            .iter()
            .filter(|(_, requires)| **requires)
            .map(|(language, _)| language.as_str())
            .collect();
        assert_eq!(requiring, SERVER_LANGUAGES);
    }

    /// Every language that refuses without a server ships one to name: the
    /// ruling owes the user the server AND how to install it, and a required
    /// language with no declaration can only say "declare one".
    #[tokio::test]
    async fn every_required_language_ships_a_server_to_name() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        db.seed_default_lsp_servers().await.expect("seed servers");
        for (language, requires) in db.unit_language_requirements().await.expect("load") {
            if !requires {
                continue;
            }
            let declared = db.lsp_declaration(&language).await.expect(&language);
            for candidate in declared.candidates() {
                assert!(
                    candidate
                        .install_hint
                        .as_deref()
                        .is_some_and(|hint| !hint.is_empty()),
                    "{language} `{}` refuses with no install hint",
                    candidate.command
                );
            }
        }
    }

    /// A language declared as requiring a server with no reason is a malformed
    /// seed: a refusal nobody justified is one nobody can contest.
    #[test]
    fn seed_requiring_a_server_without_a_reason_is_refused() {
        let Err(err) = parse_seed(
            r#"{"rust": {"requires_server": true, "why": {"graph_only": "x"},
                "graph_only": ["line"]}}"#,
        ) else {
            panic!("a required server with no reason must be refused");
        };
        assert!(err.to_string().contains("server_why"), "{err}");
    }

    /// Every language that needs a server declares which of its units a call
    /// hierarchy is asked about, and a Go type is not one: gopls refuses it.
    #[tokio::test]
    async fn every_server_language_declares_its_call_hierarchy_kinds() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        for language in SERVER_LANGUAGES {
            let rules = db.unit_rules(language).await.expect("load");
            assert!(
                rules.call_hierarchy_kinds().next().is_some(),
                "{language} declares no call-hierarchy kind"
            );
            assert_eq!(rules.check_call_hierarchy(), Ok(()), "{language}");
        }
        let go = db.unit_rules("go").await.expect("load go");
        assert!(go.asks_call_hierarchy("method_declaration"));
        assert!(!go.asks_call_hierarchy("type_declaration"));
        assert_eq!(
            db.unit_rules_all()
                .await
                .expect("load all")
                .into_iter()
                .find(|r| r.language() == "go"),
            Some(go),
            "both loaders carry the declaration"
        );
    }

    /// The declaration is data: an edit survives a re-seed, and a kind that is
    /// not a unit is refused because the call pass could never ask about it.
    #[tokio::test]
    async fn edited_call_hierarchy_survives_reseed_and_a_non_unit_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        db.unit_call_hierarchy_set("go", &["function_declaration".to_owned()])
            .await
            .expect("edit");
        assert_eq!(db.seed_default_unit_rules().await.expect("re-seed"), 0);
        assert_eq!(
            db.unit_call_hierarchy("go").await.expect("load"),
            ["function_declaration"]
        );
        assert!(matches!(
            db.unit_call_hierarchy_set("go", &["file.Source".to_owned()]).await,
            Err(SettingsError::CorruptRow(m)) if m.contains("file.Source")
        ));
    }

    /// The languages with a syntax that forwards a name from another module
    /// ship a rule for it; Go has no re-export, so it ships none.
    #[tokio::test]
    async fn re_exporting_languages_ship_a_rule_and_an_edit_survives_reseed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        let declared: Vec<String> = db
            .unit_rules_all()
            .await
            .expect("load all")
            .into_iter()
            .filter(|r| r.re_exports().is_some())
            .map(|r| r.language().to_owned())
            .collect();
        assert_eq!(
            declared,
            ["javascript", "python", "rust", "tsx", "typescript"]
        );
        let rust = db
            .unit_re_exports("rust")
            .await
            .expect("load")
            .expect("rust");
        assert_eq!(rust.requires_child.as_deref(), Some("visibility_modifier"));

        let edited = ReExportRule {
            statements: ["use_declaration".to_owned()].into(),
            names: ["identifier".to_owned()].into(),
            files: ["lib.rs".to_owned()].into(),
            ..ReExportRule::default()
        };
        db.unit_re_exports_set("rust", Some(&edited))
            .await
            .expect("edit");
        db.unit_re_exports_set("python", None).await.expect("rm");
        assert_eq!(db.seed_default_unit_rules().await.expect("re-seed"), 0);
        assert_eq!(
            db.unit_rules("rust").await.expect("load").re_exports(),
            Some(&edited)
        );
        assert_eq!(db.unit_re_exports("python").await.expect("load"), None);

        let empty = ReExportRule {
            names: BTreeSet::new(),
            ..edited
        };
        assert!(matches!(
            db.unit_re_exports_set("rust", Some(&empty)).await,
            Err(SettingsError::CorruptRow(m)) if m.contains("name")
        ));
    }

    /// A re-export rule with no reason, or one naming no statement, is a
    /// malformed seed.
    #[test]
    fn seed_re_export_rule_without_why_or_kinds_is_refused() {
        let with = |re_exports: &str| {
            parse_seed(&format!(
                r#"{{"text": {{"requires_server": false, "why": {{"graph_only": "x"}},
                    "re_exports": {re_exports}, "graph_only": ["line"]}}}}"#
            ))
        };
        assert!(matches!(
            with(r#"{"statements": ["s"], "names": ["n"], "why": " "}"#),
            Err(SettingsError::CorruptRow(m)) if m.contains("re_exports")
        ));
        assert!(matches!(
            with(r#"{"statements": [], "names": ["n"], "why": "w"}"#),
            Err(SettingsError::CorruptRow(m)) if m.contains("statement")
        ));
        assert!(matches!(
            with(r#"{"statements": ["s"], "names": ["n"], "why": "w", "extra": 1}"#),
            Err(SettingsError::Json(_))
        ));
        assert!(with(r#"{"statements": ["s"], "names": ["n"], "why": "w"}"#).is_ok());
    }

    /// A language requiring a server with no call-hierarchy declaration is a
    /// malformed seed: its call edges would be dropped unasked.
    #[test]
    fn seed_requiring_a_server_without_call_hierarchy_is_refused() {
        let Err(err) = parse_seed(
            r#"{"go": {"requires_server": true, "server_why": "x",
                "why": {"unit": "y"}, "unit": ["function_declaration"]}}"#,
        ) else {
            panic!("a server language with no call_hierarchy must be refused");
        };
        assert!(err.to_string().contains("call_hierarchy"), "{err}");
        let Err(err) = parse_seed(
            r#"{"go": {"requires_server": true, "server_why": "x",
                "call_hierarchy": {"kinds": ["type_declaration"], "why": "z"},
                "why": {"unit": "y", "graph_only": "w"}, "unit": ["function_declaration"],
                "graph_only": ["type_declaration"]}}"#,
        ) else {
            panic!("a call-hierarchy kind that is not a unit must be refused");
        };
        assert!(err.to_string().contains("type_declaration"), "{err}");
    }

    /// An edited `requires_server` survives a reopen and re-seed.
    #[tokio::test]
    async fn edited_requires_server_survives_reopen_and_reseed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = SettingsDb::open(&path).await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        db.unit_language_set_requires_server("Markdown", true)
            .await
            .expect("edit markdown");
        db.unit_language_set_requires_server("rust", false)
            .await
            .expect("edit rust");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(db.seed_default_unit_rules().await.expect("re-seed"), 0);
        let requirements = db.unit_language_requirements().await.expect("load");
        assert_eq!(requirements.get("markdown"), Some(&true));
        assert_eq!(requirements.get("rust"), Some(&false));
    }

    /// A shipped language with no `requires_server` is a malformed seed.
    #[test]
    fn seed_language_without_requires_server_is_refused() {
        assert!(matches!(
            parse_seed(r#"{"text": {"why": {"graph_only": "x"}, "graph_only": ["line"]}}"#),
            Err(SettingsError::Json(_))
        ));
    }

    /// A raw row whose flag is neither 0 nor 1 is refused by the table `CHECK`.
    #[tokio::test]
    async fn check_constraint_rejects_non_boolean_requires_server() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(
            db.conn()
                .execute(
                    "INSERT INTO unit_language_rules (language, requires_server, updated_at)
                     VALUES ('rust', 2, 'now')",
                    (),
                )
                .await
                .is_err()
        );
    }

    /// A class carrying kinds with no stated reason is refused, as is a reason
    /// keyed by a class no rule admits.
    #[test]
    fn seed_class_without_why_is_refused() {
        assert!(matches!(
            parse_seed(
                r#"{"text": {"requires_server": false, "why": {}, "graph_only": ["line"]}}"#
            ),
            Err(SettingsError::CorruptRow(m)) if m.contains("text/graph_only")
        ));
        assert!(matches!(
            parse_seed(
                r#"{"text": {"requires_server": false, "why": {"leaf": "x"}, "graph_only": []}}"#
            ),
            Err(SettingsError::CorruptRow(m)) if m.contains("leaf")
        ));
        assert!(
            parse_seed(
                r#"{"text": {"requires_server": false, "why": {"graph_only": "x"}, "graph_only": ["line"]}}"#
            )
            .is_ok()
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
        let older: Vec<SeedDeclaration> = seed_rules()
            .expect("seed")
            .into_iter()
            .filter(|d| d.rules.language() != "yaml")
            .collect();
        db.seed_unit_rules_from(older).await.expect("older seed");
        assert!(db.unit_rules("yaml").await.expect("load").is_empty());
        assert!(db.unit_rule_remove("text", "line").await.expect("rm"));
        // yaml's three kind rows plus its `requires_server` row.
        assert_eq!(db.seed_default_unit_rules().await.expect("upgrade"), 4);
        assert_eq!(
            db.unit_language_requirements()
                .await
                .expect("load")
                .get("yaml"),
            Some(&false)
        );
        assert_eq!(
            db.unit_rules("yaml")
                .await
                .expect("load")
                .classify("block_mapping_pair"),
            Ok(UnitClass::GraphOnly)
        );
        assert!(
            db.unit_rules("text")
                .await
                .expect("load")
                .classify("line")
                .is_err(),
            "the removed row stays removed"
        );
    }

    /// Go and Python ship the directory grouping their own specs define; a
    /// language whose container Hylla cannot yet form declares none.
    #[tokio::test]
    async fn shipped_container_declaration_covers_the_languages_that_define_one() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        let containers = db.unit_language_containers().await.expect("load");
        let declared: Vec<&str> = containers.keys().map(String::as_str).collect();
        assert_eq!(declared, ["go", "python"]);
        assert_eq!(
            containers.get("go"),
            Some(&LanguageContainer {
                kind: "package".into(),
                scope: ContainerScope::Directory,
            })
        );
    }

    /// The declaration is data: an edit changes what ingest reads, a removal
    /// means the language forms no container, and a re-seed reverts neither.
    #[tokio::test]
    async fn edited_container_declaration_survives_reseed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        let crate_rule = LanguageContainer::new("crate", ContainerScope::Directory).expect("kind");
        assert!(
            db.unit_language_set_container("rust", Some(&crate_rule))
                .await
                .expect("declare rust")
        );
        assert!(
            db.unit_language_set_container("go", None)
                .await
                .expect("rm")
        );
        assert!(
            !db.unit_language_set_container("cobol", Some(&crate_rule))
                .await
                .expect("absent language"),
            "no row means nothing to declare against"
        );
        assert_eq!(db.seed_default_unit_rules().await.expect("re-seed"), 0);
        let containers = db.unit_language_containers().await.expect("load");
        assert_eq!(containers.get("rust"), Some(&crate_rule));
        assert_eq!(containers.get("go"), None);
    }

    /// A row carrying one half of the pair cannot say what it declares.
    #[tokio::test]
    async fn half_declared_container_row_is_corrupt() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        db.conn()
            .execute(
                "UPDATE unit_language_rules SET container_kind = 'package' WHERE language = 'rust'",
                (),
            )
            .await
            .expect("write half a declaration");
        assert!(matches!(
            db.unit_language_containers().await,
            Err(SettingsError::CorruptRow(m)) if m.contains("rust")
        ));
    }

    /// An unknown scope spelling names no grouping Hylla can form.
    #[test]
    fn seed_container_with_unknown_scope_is_refused() {
        assert!(matches!(
            parse_seed(
                r#"{"text": {"requires_server": false, "why": {"graph_only": "x"},
                    "above_file": {"kind": "folder", "scope": "glob", "why": "y"},
                    "graph_only": ["line"]}}"#
            ),
            Err(SettingsError::CorruptRow(m)) if m.contains("glob")
        ));
    }

    /// Every language classes its own file holder, so no file's embedding is
    /// decided off the declaration: a code file holds its units and embeds only
    /// its summary, while a prose or data file IS the unit and embeds content.
    #[tokio::test]
    async fn shipped_file_holder_class_is_declared_per_language() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        let file = hylla_model::node::SOURCE_FILE_KIND;
        for language in SEEDED_LANGUAGES {
            let expected = if FILE_IS_CONTAINER.contains(&language) {
                UnitClass::Container
            } else {
                UnitClass::Unit
            };
            assert_eq!(
                db.unit_rules(language).await.expect("load").classify(file),
                Ok(expected),
                "{language} does not class its file holder"
            );
        }
    }

    /// A language whose file embeds its own bytes declares no other unit: every
    /// unit sits inside the file, so its bytes would be embedded a second time.
    #[test]
    fn no_shipped_language_embeds_its_file_and_a_unit_inside_it() {
        let file = hylla_model::node::SOURCE_FILE_KIND;
        let mut doubled = Vec::new();
        for declared in seed_rules().expect("seed parses") {
            let rules = &declared.rules;
            if rules.classify(file) != Ok(UnitClass::Unit) {
                continue;
            }
            doubled.extend(
                rules
                    .iter()
                    .filter(|(kind, class)| *kind != file && *class == UnitClass::Unit)
                    .map(|(kind, _)| format!("{}/{kind}", rules.language())),
            );
        }
        assert!(
            doubled.is_empty(),
            "these units sit inside a file that embeds its own bytes: {doubled:?}"
        );
    }

    /// TOML tables, CSS rule sets and shell functions keep a summary but never
    /// their content, because their file embeds every byte; every other
    /// language's function-level kind still embeds its own content.
    #[test]
    fn only_tables_rule_sets_and_shell_functions_lose_their_content_vector() {
        let seed: BTreeMap<String, UnitRules> = seed_rules()
            .expect("seed parses")
            .into_iter()
            .map(|declared| (declared.rules.language().to_string(), declared.rules))
            .collect();
        let class = |language: &str, kind: &str| {
            seed.get(language)
                .unwrap_or_else(|| panic!("seed declares {language}"))
                .classify(kind)
                .unwrap_or_else(|e| panic!("{language}/{kind}: {e}"))
        };
        let file = hylla_model::node::SOURCE_FILE_KIND;
        let mut wrong = Vec::new();
        for (language, kind) in [
            ("toml", "table"),
            ("css", "rule_set"),
            ("bash", "function_definition"),
        ] {
            if class(language, file) != UnitClass::Unit {
                wrong.push(format!("{language}/{file} must embed its content"));
            }
            if class(language, kind) != UnitClass::Container {
                wrong.push(format!("{language}/{kind} must keep only a summary"));
            }
        }
        for (language, kind) in [
            ("rust", "function_item"),
            ("python", "function_definition"),
            ("go", "function_declaration"),
            ("go", "method_declaration"),
            ("javascript", "function_declaration"),
            ("javascript", "method_definition"),
            ("typescript", "function_declaration"),
            ("typescript", "method_definition"),
            ("tsx", "function_declaration"),
            ("tsx", "method_definition"),
        ] {
            if class(language, kind) != UnitClass::Unit {
                wrong.push(format!("{language}/{kind} must still embed its content"));
            }
        }
        // Arrow functions, function expressions, generators, signatures and
        // interface methods are function-level units too.
        for (language, kind) in [
            ("rust", "function_signature_item"),
            ("go", "method_elem"),
            ("javascript", "arrow_function"),
            ("javascript", "function_expression"),
            ("javascript", "generator_function"),
            ("javascript", "generator_function_declaration"),
            ("typescript", "arrow_function"),
            ("typescript", "function_expression"),
            ("typescript", "generator_function"),
            ("typescript", "generator_function_declaration"),
            ("typescript", "function_signature"),
            ("typescript", "method_signature"),
            ("typescript", "abstract_method_signature"),
            ("tsx", "arrow_function"),
            ("tsx", "function_expression"),
            ("tsx", "generator_function"),
            ("tsx", "generator_function_declaration"),
            ("tsx", "function_signature"),
            ("tsx", "method_signature"),
            ("tsx", "abstract_method_signature"),
        ] {
            if class(language, kind) != UnitClass::Unit {
                wrong.push(format!("{language}/{kind} must still embed its content"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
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

    /// The shipped attaching kinds reach a freshly seeded store, and a store
    /// an earlier build seeded without them gains them on its next seed.
    #[tokio::test]
    async fn attaching_kinds_reach_a_new_store_and_an_earlier_one() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        let attaches = |rules: UnitRules| rules.attaches().iter().cloned().collect::<Vec<_>>();
        for (language, kinds) in [
            ("rust", vec!["attribute_item"]),
            ("python", vec!["decorated_definition"]),
            ("typescript", vec!["decorator", "export_statement"]),
            ("go", vec![]),
        ] {
            assert_eq!(
                attaches(db.unit_rules(language).await.expect("load")),
                kinds,
                "{language}"
            );
        }
        // An earlier build seeded every other row and recorded no attaching key.
        for sql in [
            "DELETE FROM settings WHERE key = 'unit_rules.attaches.rust'",
            "DELETE FROM shipped_seed_rows WHERE seed_key = 'unit_rules.attaches.rust'",
        ] {
            db.conn().execute(sql, ()).await.expect("earlier store");
        }
        assert!(attaches(db.unit_rules("rust").await.expect("load")).is_empty());
        assert_eq!(db.seed_default_unit_rules().await.expect("re-seed"), 1);
        assert_eq!(
            attaches(db.unit_rules("rust").await.expect("load")),
            ["attribute_item"]
        );
    }

    /// A declared list replaces the attaching kinds, each held once and
    /// sorted, and an empty one removes them, so the language's items take in
    /// no block of their own kind.
    #[tokio::test]
    async fn attaching_kinds_are_replaced_and_removed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_unit_rules().await.expect("seed");
        db.unit_attaches_set(
            "rust",
            &[
                "macro_invocation".into(),
                "attribute_item".into(),
                "macro_invocation".into(),
            ],
        )
        .await
        .expect("set");
        assert_eq!(
            db.unit_attaches("rust").await.expect("read"),
            ["attribute_item", "macro_invocation"]
        );
        db.unit_attaches_set("rust", &[]).await.expect("remove");
        assert!(db.unit_attaches("rust").await.expect("read").is_empty());
        assert!(
            db.unit_rules("rust")
                .await
                .expect("load")
                .attaches()
                .is_empty()
        );
    }

    /// The combined seed writes both declarations and a second call inserts
    /// nothing, leaving an edited unit rule as edited.
    #[tokio::test]
    async fn ingest_declarations_seed_both_and_keep_edits() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(
            db.seed_default_ingest_declarations()
                .await
                .expect("seed")
                .written
                > 0
        );
        assert!(!db.unit_rules_all().await.expect("rules").is_empty());
        db.lsp_get("rust").await.expect("rust server seeded");
        db.unit_rule_set("text", "line", UnitClass::Unit)
            .await
            .expect("edit");
        assert_eq!(
            db.seed_default_ingest_declarations()
                .await
                .expect("re-seed"),
            IngestSeedReport::default()
        );
        assert_eq!(
            db.unit_rules("text").await.expect("load").classify("line"),
            Ok(UnitClass::Unit)
        );
    }

    /// A kept language-server edit reaches the caller by name, so every host can say so; the
    /// count alone would lose it.
    #[tokio::test]
    async fn a_kept_language_server_edit_is_named_in_the_report() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_ingest_declarations().await.expect("seed");
        db.lsp_set(&crate::LspServer {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec![],
            root_markers: Some(vec!["Cargo.toml".into(), "Cargo.lock".into()]),
            install_hint: None,
        })
        .await
        .expect("edit");
        let report = db
            .seed_default_ingest_declarations()
            .await
            .expect("re-seed");
        assert_eq!(report.edited_kept, ["lsp_servers/rust"]);
        assert_eq!(report.written, 0);
    }
}
