//! The `prompt_templates` repo: per GROUP × node-TYPE × ACTION templates.
//!
//! HARD invariant (HYLLA.md §1, INV-101): there is NO generic fallback
//! template. A `(prompt_group, node_type, action)` miss is
//! [`SettingsError::PromptNotFound`] — never a silently-substituted default —
//! so a misconfigured enrichment action fails loudly instead of running the
//! wrong prompt. The group does NOT fall back to
//! [`crate::DEFAULT_PROFILE`] either: a group that silently borrowed another
//! group's body would make the user's declared specialisation invisible.
//!
//! Every entry point keys on [`ProfileName`] rather than a raw string, so one
//! user-visible group name is one stored key whichever surface minted it
//! (DL-297 obligation 2).

use libsql::{Row, Transaction, TransactionBehavior, Value};
use time::OffsetDateTime;

use crate::prompt_profile::{body_clashes, commit};
use crate::prompt_seed::{component_present, shipped_layer_on};
use crate::retry::{
    begin_with_lock_retry, count_returned_with_lock_retry, query_cursor_with_lock_retry,
};
use crate::util::{self, Listing, PREALLOC_CAP};
use crate::{ComponentSeed, ProfileName, SealDriverError, SettingsDb, SettingsError};

/// One `prompt_templates` row, keyed by the
/// `(prompt_group, node_type, action)` triple.
#[derive(Debug, Clone, PartialEq)]
pub struct PromptTemplate {
    /// User-named group half of the composite PK (DL-253/DL-297).
    pub prompt_group: ProfileName,
    /// Node type half of the composite PK.
    pub node_type: String,
    /// Action half of the composite PK.
    pub action: String,
    /// The template body.
    pub template: String,
    /// Last-write time (UTC), set by the repo on every upsert.
    pub updated_at: OffsetDateTime,
}

impl PromptTemplate {
    /// The version tag a caller reports for this body — `declared@<last write>`.
    ///
    /// A declared body has no literal version to carry, and the property the tag
    /// exists for is that EDITING THE BODY CHANGES IT: every write re-stamps
    /// `updated_at`, so the stamp tracks the body one-for-one. The `declared@`
    /// prefix keeps a stored body's provenance readable in an
    /// `algo_provenance` string.
    ///
    /// # Errors
    /// [`SettingsError`] when the stamp cannot be formatted.
    pub fn version(&self) -> Result<String, SettingsError> {
        Ok(format!(
            "declared@{}",
            util::format_rfc3339(self.updated_at)?
        ))
    }
}

/// Refuses a body the reader would refuse, under the reader's OWN two calls —
/// [`hylla_llm::fence::instructs_nothing`] and
/// [`hylla_llm::prompts::render::check_body`].
///
/// BOTH halves, because either one alone still accepts a row nothing can serve:
/// a body that instructs nothing renders fine, and a body whose fence does not
/// enclose its content slot instructs plenty. The operator learns at the edit
/// rather than at the ingest that consumes it.
///
/// The resolver keeps its own arms for a row this guard never saw: `settings.db`
/// is a file, and a hand-edited row is still a row.
pub(crate) fn checked_body(
    group: &ProfileName,
    node_type: &str,
    action: &str,
    template: &str,
) -> Result<(), SettingsError> {
    if hylla_llm::fence::instructs_nothing(template) {
        return Err(SettingsError::BlankPromptTemplate {
            prompt_group: group.as_str().to_string(),
            node_type: node_type.to_string(),
            action: action.to_string(),
        });
    }
    hylla_llm::prompts::render::check_body(template).map_err(|source| {
        SettingsError::UnservablePromptTemplate {
            prompt_group: group.as_str().to_string(),
            node_type: node_type.to_string(),
            action: action.to_string(),
            source: Box::new(source),
        }
    })
}

impl SettingsDb {
    /// Upserts the template for `(group, node_type, action)`, stamping
    /// `updated_at = now()`.
    ///
    /// The conflict target is the FULL key: narrowing it to
    /// `(node_type, action)` would need a matching uniqueness constraint, which
    /// is exactly the constraint the group axis forbids.
    ///
    /// `shipped` is the shipped prompt definitions standing beneath the rows:
    /// a shipped component counts as existing and a shipped body as held,
    /// exactly as ingest resolves them.
    ///
    /// The checks and the write share one `IMMEDIATE` transaction, so a
    /// component, profile or body a rival writes in between cannot slip past.
    ///
    /// # Errors
    /// [`SettingsError::BlankPromptTemplate`] for a body that instructs nothing;
    /// [`SettingsError::UnknownPromptGroup`] when `group` is not a component;
    /// [`SettingsError::PromptBodyOverlap`] when a NEW body — one `group` holds
    /// neither as a row nor as a standing shipped body — would give a stored
    /// profile naming `group` two bodies for `(node_type, action)`; timestamp
    /// formatting or driver failures.
    pub async fn prompt_upsert(
        &self,
        shipped: &[ComponentSeed],
        group: &ProfileName,
        node_type: &str,
        action: &str,
        template: &str,
    ) -> Result<(), SettingsError> {
        checked_body(group, node_type, action, template)?;
        let now = util::now_rfc3339()?;
        let tx = begin_with_lock_retry(self.conn(), TransactionBehavior::Immediate, |_| {
            std::future::ready(())
        })
        .await?;
        let layer = shipped_layer_on(&tx, shipped).await?;
        if !component_present(&tx, &layer, group).await? {
            return Err(SettingsError::UnknownPromptGroup {
                prompt_group: group.clone(),
            });
        }
        // Rewriting a body the component already holds gives no profile a new
        // holder, so only a NEW body is judged. Judging an edit too would lock
        // a user out of their own body whenever a release's shipped body
        // brought in a clash they cannot delete. A standing shipped body is
        // held exactly as a row is: ingest serves it at this coordinate.
        let held = layer.body(group, node_type, action).is_some()
            || body_present(&tx, group, node_type, action).await?;
        let clashes = if held {
            Vec::new()
        } else {
            body_clashes(&tx, &layer, group, node_type, action).await?
        };
        if !clashes.is_empty() {
            return Err(SettingsError::PromptBodyOverlap {
                prompt_group: group.as_str().to_owned(),
                node_type: node_type.to_owned(),
                action: action.to_owned(),
                clashes,
            });
        }
        tx.execute(
            "INSERT INTO prompt_templates
                 (prompt_group, node_type, action, template, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(prompt_group, node_type, action) DO UPDATE SET
                template = excluded.template, updated_at = excluded.updated_at",
            [
                Value::Text(group.as_str().to_string()),
                Value::Text(node_type.to_string()),
                Value::Text(action.to_string()),
                Value::Text(template.to_string()),
                Value::Text(now),
            ],
        )
        .await
        .seal()?;
        commit(tx).await
    }

    /// Fetches the template for `(group, node_type, action)`. A miss is the
    /// typed, fail-loud [`SettingsError::PromptNotFound`] — NO generic fallback
    /// and NO fallback to another group is ever returned.
    ///
    /// # Errors
    /// [`SettingsError::PromptNotFound`] on miss; reconstruction/driver errors
    /// otherwise.
    pub async fn prompt_get(
        &self,
        group: &ProfileName,
        node_type: &str,
        action: &str,
    ) -> Result<PromptTemplate, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT prompt_group, node_type, action, template, updated_at
                 FROM prompt_templates
                 WHERE prompt_group = ?1 AND node_type = ?2 AND action = ?3",
                [
                    Value::Text(group.as_str().to_string()),
                    Value::Text(node_type.to_string()),
                    Value::Text(action.to_string()),
                ],
            )
            .await
            .seal()?;
        match rows.next().await.seal()? {
            Some(row) => row_to_prompt(&row),
            None => Err(SettingsError::PromptNotFound {
                prompt_group: group.clone(),
                node_type: node_type.to_string(),
                action: action.to_string(),
            }),
        }
    }

    /// Deletes one group's template; returns `true` if a row was removed.
    /// Scoped to `group`, so a delete can never reach a sibling group's body.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn prompt_delete(
        &self,
        group: &ProfileName,
        node_type: &str,
        action: &str,
    ) -> Result<bool, SettingsError> {
        let params = vec![
            Value::Text(group.as_str().to_string()),
            Value::Text(node_type.to_string()),
            Value::Text(action.to_string()),
        ];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM prompt_templates
                     WHERE prompt_group = ?1 AND node_type = ?2 AND action = ?3
                     RETURNING action",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Lists templates ordered by `(prompt_group, node_type, action)`, scoped to
    /// ONE group or — with `group = None` — spanning every group, which is what
    /// an editing surface enumerating the whole registry needs (drain /
    /// reported-truncation per SPEC §1.1.22).
    ///
    /// The group is a BOUND param, which rules out the shared `list_drained`
    /// helper (it reserves `?1` for its own limit probe), so the drain and the
    /// `limit + 1` truncation probe are inlined on
    /// [`crate::SettingsDb::events_after`]'s precedent — same executor, same
    /// prealloc clamp, same no-silent-cap semantics.
    ///
    /// # Errors
    /// [`SettingsError::LockRetryExhausted`] when contention outlasts the
    /// budget, reconstruction, or driver failures.
    pub async fn prompt_list(
        &self,
        group: Option<&ProfileName>,
        limit: Option<usize>,
    ) -> Result<Listing<PromptTemplate>, SettingsError> {
        let mut sql = String::from(
            "SELECT prompt_group, node_type, action, template, updated_at FROM prompt_templates",
        );
        let mut params: Vec<Value> = Vec::new();
        if let Some(g) = group {
            params.push(Value::Text(g.as_str().to_string()));
            sql.push_str(" WHERE prompt_group = ?1");
        }
        sql.push_str(" ORDER BY prompt_group, node_type, action");
        match limit {
            // Explicit limit: one extra row purely as a truncation probe.
            Some(n) => {
                let probe = n.saturating_add(1);
                params.push(Value::Integer(probe as i64));
                sql.push_str(&format!(" LIMIT ?{}", params.len()));
                // Cloned per attempt: the executor re-issues the same statement.
                let (mut rows, first) = query_cursor_with_lock_retry(
                    || self.conn().query(&sql, params.clone()),
                    |_| std::future::ready(()),
                )
                .await?;
                // Clamp the PREALLOCATION hint only (never the LIMIT): an
                // unvalidated `usize::MAX` from a transport would otherwise
                // request a `usize::MAX`-elem allocation and ABORT the process.
                let mut items = Vec::with_capacity(n.min(PREALLOC_CAP));
                let mut count = 0usize;
                let mut next = first;
                while let Some(row) = next {
                    count += 1;
                    if count <= n {
                        items.push(row_to_prompt(&row)?);
                    }
                    next = rows.next().await.seal()?;
                }
                Ok(Listing {
                    items,
                    truncated: count > n,
                })
            }
            // No limit: drain the whole cursor; truncation is impossible.
            None => {
                let (mut rows, first) = query_cursor_with_lock_retry(
                    || self.conn().query(&sql, params.clone()),
                    |_| std::future::ready(()),
                )
                .await?;
                let mut items = Vec::new();
                let mut next = first;
                while let Some(row) = next {
                    items.push(row_to_prompt(&row)?);
                    next = rows.next().await.seal()?;
                }
                Ok(Listing {
                    items,
                    truncated: false,
                })
            }
        }
    }
}

/// Reconstructs a [`PromptTemplate`] from a `(prompt_group, node_type, action,
/// template, updated_at)` row.
///
/// The stored group is re-parsed rather than wrapped: every write normalizes
/// through [`ProfileName::parse`], so a value that fails here was inserted
/// around the repo and is a corrupt row, not a new spelling to accept silently.
fn row_to_prompt(row: &Row) -> Result<PromptTemplate, SettingsError> {
    let prompt_group: String = row.get(0).seal()?;
    let node_type: String = row.get(1).seal()?;
    let action: String = row.get(2).seal()?;
    let template: String = row.get(3).seal()?;
    let updated_at: String = row.get(4).seal()?;
    Ok(PromptTemplate {
        prompt_group: ProfileName::parse(&prompt_group).map_err(|_| {
            SettingsError::CorruptRow(format!(
                "prompt_templates row for ({node_type}, {action}) has an unusable prompt_group"
            ))
        })?,
        node_type,
        action,
        template,
        updated_at: util::parse_rfc3339(&updated_at)?,
    })
}

/// Whether `group` already holds a stored body at `(node_type, action)`, read
/// in the caller's transaction.
async fn body_present(
    tx: &Transaction,
    group: &ProfileName,
    node_type: &str,
    action: &str,
) -> Result<bool, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT 1 FROM prompt_templates
             WHERE prompt_group = ?1 AND node_type = ?2 AND action = ?3",
            [
                Value::Text(group.as_str().to_owned()),
                Value::Text(node_type.to_owned()),
                Value::Text(action.to_owned()),
            ],
        )
        .await
        .seal()?;
    // The cursor drops on return: an open one locks the caller's next write.
    Ok(rows.next().await.seal()?.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_PROFILE;

    /// A user-declared group, distinct from the reserved default.
    fn math() -> ProfileName {
        ProfileName::parse("math-books").expect("valid group")
    }

    /// A store where both groups these tests write into exist.
    async fn with_groups() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for group in [&*DEFAULT_PROFILE, &math()] {
            db.group_create(group).await.expect("group");
        }
        db
    }

    fn shipped_component(name: &str, node_type: &str) -> crate::ComponentSeed {
        crate::ComponentSeed {
            name: ProfileName::parse(name).expect("name"),
            description: crate::Description::parse("shipped").expect("description"),
            bodies: vec![crate::BodySeed {
                node_type: node_type.into(),
                action: "summarize".into(),
                template: "shipped body".into(),
            }],
        }
    }

    /// A body written into a component nobody created is refused naming it,
    /// and writes nothing; once the component exists the SAME write lands.
    /// A shipped component with no row is a component too: ingest resolves
    /// it, so the write path accepts it — the control that the refusal keys
    /// on existence, not on having a row.
    #[tokio::test]
    async fn a_body_for_a_component_that_does_not_exist_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let ghost = ProfileName::parse("ghost").expect("name");

        let err = db
            .prompt_upsert(&[], &ghost, "code.fn", "summarize", "body")
            .await
            .expect_err("no component named ghost");
        match &err {
            SettingsError::UnknownPromptGroup { prompt_group } => assert_eq!(prompt_group, &ghost),
            other => panic!("expected UnknownPromptGroup, got {other:?}"),
        }
        assert!(err.is_declaration_refusal(), "the caller's write to fix");
        assert!(err.to_string().contains("\"ghost\""), "{err}");
        assert!(
            db.prompt_list(None, None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused body still wrote a row"
        );

        db.group_create(&ghost).await.expect("create it");
        db.prompt_upsert(&[], &ghost, "code.fn", "summarize", "body")
            .await
            .expect("the same write once the component exists");

        let shipped = [shipped_component("rust", "code.function")];
        let rust = ProfileName::parse("rust").expect("name");
        assert!(db.group_get(&rust).await.is_err(), "rust has no row");
        db.prompt_upsert(&shipped, &rust, "code.function", "summarize", "my body")
            .await
            .expect("a shipped component standing beneath the rows exists");
        db.prompt_upsert(&[], &rust, "code.module", "summarize", "body")
            .await
            .expect_err("with no shipped layer beneath, rust is no component");
    }

    #[tokio::test]
    async fn upsert_get_roundtrip_and_overwrite() {
        let db = with_groups().await;
        db.prompt_upsert(&[], &DEFAULT_PROFILE, "function", "summarize", "T1")
            .await
            .expect("upsert");
        let got = db
            .prompt_get(&DEFAULT_PROFILE, "function", "summarize")
            .await
            .expect("get");
        assert_eq!(got.template, "T1");
        assert_eq!(got.prompt_group, *DEFAULT_PROFILE);

        db.prompt_upsert(&[], &DEFAULT_PROFILE, "function", "summarize", "T2")
            .await
            .expect("overwrite");
        let got2 = db
            .prompt_get(&DEFAULT_PROFILE, "function", "summarize")
            .await
            .expect("get");
        assert_eq!(got2.template, "T2");
        assert_eq!(
            db.prompt_list(None, None).await.expect("list").items.len(),
            1
        );
    }

    /// Seeds one component holding one body — the seeding write path.
    async fn seed_one(db: &SettingsDb, template: &str) -> Result<(), SettingsError> {
        db.seed_prompt_defaults(
            &[crate::ComponentSeed {
                name: math(),
                description: crate::Description::parse("math books").expect("description"),
                bodies: vec![crate::BodySeed {
                    node_type: "function".into(),
                    action: "summarize".into(),
                    template: template.into(),
                }],
            }],
            &[],
        )
        .await
        .map(|_| ())
    }

    /// Both write paths refuse a body that instructs nothing, under the rule the
    /// resolver reads by. Three shapes: empty, whitespace, and a WHY with
    /// nothing after the clause marker — the last is the one a stored-bytes
    /// check cannot see, because it is not empty until the render cut is
    /// applied. The row must be ABSENT afterwards, or a refusal that still wrote
    /// would strand the operator exactly as before.
    #[tokio::test]
    async fn a_body_that_instructs_nothing_is_refused_at_the_write() {
        let db = with_groups().await;
        for body in [
            String::new(),
            "   \n\t ".to_owned(),
            format!("WHY: for the editor.{}  ", hylla_llm::fence::CLAUSE_MARKER),
        ] {
            let upsert = db
                .prompt_upsert(&[], &math(), "function", "summarize", &body)
                .await
                .expect_err("a template that says nothing is not a template");
            assert!(
                matches!(upsert, SettingsError::BlankPromptTemplate { .. }),
                "{body:?} was accepted by upsert: {upsert:?}"
            );
            let rendered = upsert.to_string();
            assert!(rendered.contains("math-books"), "{rendered}");
            assert!(rendered.contains("function/summarize"), "{rendered}");

            let seeded = seed_one(&db, &body)
                .await
                .expect_err("the seeding write owes the same rule");
            assert!(
                matches!(seeded, SettingsError::BlankPromptTemplate { .. }),
                "{body:?} was accepted by the seed: {seeded:?}"
            );
        }
        assert!(
            db.prompt_list(None, None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused body still wrote a row"
        );
        // THE CONTROL: a body carrying the same WHY and an instruction after the
        // marker is accepted, so the refusals above are about the RENDERED
        // region and not about the marker's presence.
        db.prompt_upsert(
            &[],
            &math(),
            "function",
            "summarize",
            &format!(
                "WHY: for the editor.{}summarize it.",
                hylla_llm::fence::CLAUSE_MARKER
            ),
        )
        .await
        .expect("a body that instructs is accepted");
    }

    /// The other half of the reader's rule: a body whose fence does not enclose
    /// its content slot renders to a refusal, so both write paths refuse it
    /// here. Without this the store accepted a body every ingest that consumed
    /// it then rejected, node by node, with the graph already published.
    ///
    /// The control is the SAME body plus the fence, which both writes take —
    /// so the refusal is about the arrangement and not about the slot.
    #[tokio::test]
    async fn a_body_whose_fence_does_not_enclose_its_slot_is_refused_at_the_write() {
        use hylla_llm::fence::{CLAUSE_MARKER, HYLLA_DATA_CLOSE, HYLLA_DATA_OPEN, UNTRUSTED_SLOT};
        let db = with_groups().await;
        let unfenced = format!("summarize this: {UNTRUSTED_SLOT}");

        let upsert = db
            .prompt_upsert(&[], &math(), "function", "summarize", &unfenced)
            .await
            .expect_err("a body the render path refuses is not a template");
        assert!(
            matches!(upsert, SettingsError::UnservablePromptTemplate { .. }),
            "{upsert:?}"
        );
        let rendered = upsert.to_string();
        assert!(rendered.contains("math-books"), "{rendered}");
        assert!(rendered.contains("function/summarize"), "{rendered}");

        let seeded = seed_one(&db, &unfenced)
            .await
            .expect_err("the seeding write owes the same rule");
        assert!(
            matches!(seeded, SettingsError::UnservablePromptTemplate { .. }),
            "{seeded:?}"
        );
        assert!(
            db.prompt_list(None, None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused body still wrote a row"
        );

        db.prompt_upsert(
            &[],
            &math(),
            "function",
            "summarize",
            &format!(
                "editor note\n{CLAUSE_MARKER}summarize the fenced node.\n\
                 {HYLLA_DATA_OPEN}\n{UNTRUSTED_SLOT}\n{HYLLA_DATA_CLOSE}"
            ),
        )
        .await
        .expect("the same body inside its fence is a template");
    }

    /// THE AXIS. Two rows differing ONLY in `prompt_group` both persist and are
    /// both readable — the property `UNIQUE(node_type, action)` would destroy,
    /// and the reason the upsert's conflict target must name the full key.
    /// An overwrite in one group leaves the other untouched.
    #[tokio::test]
    async fn same_node_type_and_action_persist_once_per_group() {
        let db = with_groups().await;
        db.prompt_upsert(
            &[],
            &DEFAULT_PROFILE,
            "code.fn",
            "summarize",
            "generic body",
        )
        .await
        .expect("default group");
        db.prompt_upsert(&[], &math(), "code.fn", "summarize", "math body")
            .await
            .expect("user group");

        assert_eq!(
            db.prompt_get(&DEFAULT_PROFILE, "code.fn", "summarize")
                .await
                .expect("get default")
                .template,
            "generic body"
        );
        assert_eq!(
            db.prompt_get(&math(), "code.fn", "summarize")
                .await
                .expect("get math")
                .template,
            "math body"
        );
        assert_eq!(
            db.prompt_list(None, None).await.expect("list").items.len(),
            2,
            "both groups' rows must survive"
        );

        db.prompt_upsert(&[], &math(), "code.fn", "summarize", "math body v2")
            .await
            .expect("overwrite math only");
        assert_eq!(
            db.prompt_get(&DEFAULT_PROFILE, "code.fn", "summarize")
                .await
                .expect("get default")
                .template,
            "generic body",
            "an upsert in one group must not reach a sibling group"
        );
    }

    /// A group miss is the same fail-loud `PromptNotFound` as a node-type miss:
    /// an undeclared group NEVER borrows the default group's body.
    #[tokio::test]
    async fn an_unknown_group_does_not_fall_back_to_default() {
        let db = with_groups().await;
        db.prompt_upsert(
            &[],
            &DEFAULT_PROFILE,
            "code.fn",
            "summarize",
            "generic body",
        )
        .await
        .expect("upsert");
        let err = db
            .prompt_get(&math(), "code.fn", "summarize")
            .await
            .expect_err("unknown group must not resolve");
        assert!(matches!(err, SettingsError::PromptNotFound { .. }));
    }

    /// The list scopes to one group, and a delete cannot reach across groups.
    #[tokio::test]
    async fn list_and_delete_are_group_scoped() {
        let db = with_groups().await;
        db.prompt_upsert(&[], &DEFAULT_PROFILE, "code.fn", "summarize", "A")
            .await
            .expect("u1");
        db.prompt_upsert(&[], &math(), "code.fn", "summarize", "B")
            .await
            .expect("u2");

        let scoped = db.prompt_list(Some(&math()), None).await.expect("list");
        assert_eq!(scoped.items.len(), 1);
        assert_eq!(scoped.items[0].prompt_group, math());

        assert!(
            db.prompt_delete(&math(), "code.fn", "summarize")
                .await
                .expect("delete")
        );
        assert!(
            db.prompt_get(&DEFAULT_PROFILE, "code.fn", "summarize")
                .await
                .is_ok(),
            "deleting one group's row must not remove another's"
        );
    }

    /// A miss is a typed `PromptNotFound` with the exact key — no fallback
    /// template is possible.
    #[tokio::test]
    async fn miss_is_typed_not_found_no_fallback() {
        let db = with_groups().await;
        // A different action for the same node_type does NOT satisfy the lookup.
        db.prompt_upsert(&[], &DEFAULT_PROFILE, "function", "summarize", "T")
            .await
            .expect("upsert");
        let err = db
            .prompt_get(&DEFAULT_PROFILE, "function", "translate")
            .await
            .expect_err("miss must error");
        assert!(matches!(
            err,
            SettingsError::PromptNotFound {
                prompt_group,
                node_type,
                action,
            } if prompt_group == *DEFAULT_PROFILE
                && node_type == "function"
                && action == "translate"
        ));
    }

    /// The refusal names the group THE LOOKUP USED, not a fixed spelling. Two
    /// groups miss the same `(node_type, action)`, so a hardcoded group in the
    /// error can satisfy at most one of them.
    #[tokio::test]
    async fn not_found_names_the_group_the_lookup_used() {
        let db = with_groups().await;

        let default_miss = db
            .prompt_get(&DEFAULT_PROFILE, "code.fn", "summarize")
            .await
            .expect_err("empty registry misses");
        let math_miss = db
            .prompt_get(&math(), "code.fn", "summarize")
            .await
            .expect_err("empty registry misses");

        let group_of = |e: &SettingsError| match e {
            SettingsError::PromptNotFound { prompt_group, .. } => prompt_group.clone(),
            other => panic!("expected PromptNotFound, got {other:?}"),
        };
        assert_eq!(group_of(&default_miss), *DEFAULT_PROFILE);
        assert_eq!(group_of(&math_miss), math());
        assert_ne!(group_of(&default_miss), group_of(&math_miss));

        // The rendered message carries it too, so a human-facing surface cannot
        // report the wrong registry.
        assert!(
            math_miss.to_string().contains("math-books"),
            "message must name the group: {math_miss}"
        );
        assert!(
            !default_miss.to_string().contains("math-books"),
            "a miss in one group must not name another: {default_miss}"
        );
    }

    #[tokio::test]
    async fn distinct_actions_are_separate_rows() {
        let db = with_groups().await;
        db.prompt_upsert(&[], &DEFAULT_PROFILE, "paper", "summarize", "S")
            .await
            .expect("u1");
        db.prompt_upsert(&[], &DEFAULT_PROFILE, "paper", "critique", "C")
            .await
            .expect("u2");
        assert_eq!(
            db.prompt_get(&DEFAULT_PROFILE, "paper", "summarize")
                .await
                .expect("g")
                .template,
            "S"
        );
        assert_eq!(
            db.prompt_get(&DEFAULT_PROFILE, "paper", "critique")
                .await
                .expect("g")
                .template,
            "C"
        );
        let list = db.prompt_list(None, Some(1)).await.expect("list");
        assert_eq!(list.items.len(), 1);
        assert!(list.truncated);
    }
}
