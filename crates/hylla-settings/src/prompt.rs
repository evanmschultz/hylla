//! The `prompt_templates` repo: per node-TYPE × ACTION templates.
//!
//! HARD invariant (HYLLA.md §1, SPEC §14.3): there is NO generic fallback
//! template. A `(node_type, action)` miss is [`SettingsError::PromptNotFound`]
//! — never a silently-substituted default — so a misconfigured enrichment
//! action fails loudly instead of running the wrong prompt.

use libsql::{Row, Value};
use time::OffsetDateTime;

use crate::retry::execute_with_lock_retry;
use crate::util::{self, Listing};
use crate::{SettingsDb, SettingsError};

/// One `prompt_templates` row, keyed by the `(node_type, action)` pair.
#[derive(Debug, Clone, PartialEq)]
pub struct PromptTemplate {
    /// Node type half of the composite PK.
    pub node_type: String,
    /// Action half of the composite PK.
    pub action: String,
    /// The template body.
    pub template: String,
    /// Last-write time (UTC), set by the repo on every upsert.
    pub updated_at: OffsetDateTime,
}

impl SettingsDb {
    /// Upserts the template for `(node_type, action)`, stamping
    /// `updated_at = now()`.
    ///
    /// # Errors
    /// Timestamp formatting or driver failures.
    pub async fn prompt_upsert(
        &self,
        node_type: &str,
        action: &str,
        template: &str,
    ) -> Result<(), SettingsError> {
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(node_type.to_string()),
            Value::Text(action.to_string()),
            Value::Text(template.to_string()),
            Value::Text(now),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO prompt_templates (node_type, action, template, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(node_type, action) DO UPDATE SET
                    template = excluded.template, updated_at = excluded.updated_at",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Fetches the template for `(node_type, action)`. A miss is the typed,
    /// fail-loud [`SettingsError::PromptNotFound`] — NO generic fallback is
    /// ever returned.
    ///
    /// # Errors
    /// [`SettingsError::PromptNotFound`] on miss; reconstruction/driver errors
    /// otherwise.
    pub async fn prompt_get(
        &self,
        node_type: &str,
        action: &str,
    ) -> Result<PromptTemplate, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT node_type, action, template, updated_at FROM prompt_templates
                 WHERE node_type = ?1 AND action = ?2",
                [
                    Value::Text(node_type.to_string()),
                    Value::Text(action.to_string()),
                ],
            )
            .await?;
        match rows.next().await? {
            Some(row) => row_to_prompt(&row),
            None => Err(SettingsError::PromptNotFound {
                node_type: node_type.to_string(),
                action: action.to_string(),
            }),
        }
    }

    /// Deletes a template; returns `true` if a row was removed.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn prompt_delete(
        &self,
        node_type: &str,
        action: &str,
    ) -> Result<bool, SettingsError> {
        let params = vec![
            Value::Text(node_type.to_string()),
            Value::Text(action.to_string()),
        ];
        let affected = execute_with_lock_retry(
            || {
                self.conn().execute(
                    "DELETE FROM prompt_templates WHERE node_type = ?1 AND action = ?2",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Lists templates ordered by `(node_type, action)` (drain /
    /// reported-truncation per SPEC §1.1.22).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn prompt_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<PromptTemplate>, SettingsError> {
        util::list_drained(
            self.conn(),
            "SELECT node_type, action, template, updated_at FROM prompt_templates \
             ORDER BY node_type, action",
            limit,
            row_to_prompt,
        )
        .await
    }
}

/// Reconstructs a [`PromptTemplate`] from a `(node_type, action, template,
/// updated_at)` row.
fn row_to_prompt(row: &Row) -> Result<PromptTemplate, SettingsError> {
    let node_type: String = row.get(0)?;
    let action: String = row.get(1)?;
    let template: String = row.get(2)?;
    let updated_at: String = row.get(3)?;
    Ok(PromptTemplate {
        node_type,
        action,
        template,
        updated_at: util::parse_rfc3339(&updated_at)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn upsert_get_roundtrip_and_overwrite() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.prompt_upsert("function", "summarize", "T1")
            .await
            .expect("upsert");
        let got = db.prompt_get("function", "summarize").await.expect("get");
        assert_eq!(got.template, "T1");

        db.prompt_upsert("function", "summarize", "T2")
            .await
            .expect("overwrite");
        let got2 = db.prompt_get("function", "summarize").await.expect("get");
        assert_eq!(got2.template, "T2");
        assert_eq!(db.prompt_list(None).await.expect("list").items.len(), 1);
    }

    /// Acceptance (c): a miss is a typed `PromptNotFound` with the exact key —
    /// no fallback template is possible.
    #[tokio::test]
    async fn miss_is_typed_not_found_no_fallback() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        // A different action for the same node_type does NOT satisfy the lookup.
        db.prompt_upsert("function", "summarize", "T")
            .await
            .expect("upsert");
        let err = db
            .prompt_get("function", "translate")
            .await
            .expect_err("miss must error");
        assert!(matches!(
            err,
            SettingsError::PromptNotFound { node_type, action }
                if node_type == "function" && action == "translate"
        ));
    }

    #[tokio::test]
    async fn distinct_actions_are_separate_rows() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.prompt_upsert("paper", "summarize", "S")
            .await
            .expect("u1");
        db.prompt_upsert("paper", "critique", "C")
            .await
            .expect("u2");
        assert_eq!(
            db.prompt_get("paper", "summarize")
                .await
                .expect("g")
                .template,
            "S"
        );
        assert_eq!(
            db.prompt_get("paper", "critique")
                .await
                .expect("g")
                .template,
            "C"
        );
        let list = db.prompt_list(Some(1)).await.expect("list");
        assert_eq!(list.items.len(), 1);
        assert!(list.truncated);
    }
}
