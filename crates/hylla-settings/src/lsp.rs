//! The `lsp_servers` repo: the BYO Language Server registry (UNIT L1, DL-60
//! fork 7 — settings.db is the ratified home).
//!
//! WHY it exists: the GDD-IDE stack (hover/goto/format/lint) launches a real
//! language server per language, but Hylla ships NO defaults — different users
//! run `rust-analyzer` vs a fork, `pyright` vs `pylsp`, custom flags, custom
//! workspace-root sentinels. Each `(language)` maps to a launch [`LspServer`]:
//! `command`, its `args`, and optional `root_markers` (workspace-root sentinel
//! filenames like `Cargo.toml`; `None` = the L2 gate falls back to its own
//! anchor).
//!
//! BYO-ONLY, fail-loud: an unregistered language is a typed
//! [`SettingsError::LspNotRegistered`] from [`SettingsDb::lsp_get`], NEVER a
//! silent built-in fallback — the L2 gate (next unit) branches on that variant
//! to refuse or prompt. Keyed by `language` (PK), so [`SettingsDb::lsp_set`] is
//! an upsert. Mirrors the [`crate::trust`] repo idiom
//! (`set`/`remove`/`list`/`get`).

use libsql::{Row, Value};

use crate::retry::execute_with_lock_retry;
use crate::util::{self, Listing};
use crate::{SettingsDb, SettingsError};

/// One `lsp_servers` row: how to launch the language server for `language`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspServer {
    /// Language key (PK, e.g. `"rust"`). CANONICALIZED to ASCII-lowercase on write
    /// AND lookup ([`SettingsDb::lsp_set`]/`lsp_get`/`lsp_remove`) so it always
    /// matches the L2 gate's query — bage's [`Lang::name`] is canonical lowercase
    /// (`"rust"`, `"toml"`, …). Without this a `"Python"`/`"Toml"` registration
    /// would store verbatim and NEVER satisfy the lowercase gate query — a silent
    /// miss (NIT L2fix). A bage typo (`"rustt"`) still won't match, but that is
    /// not a real language and cannot be validated here without a bage dep.
    pub language: String,
    /// Server executable (looked up on `PATH` or an absolute path by the L2
    /// gate — this repo stores the string verbatim, never resolves it).
    pub command: String,
    /// Launch arguments, in order (stored as a JSON array).
    pub args: Vec<String>,
    /// Optional workspace-root sentinel filenames (e.g. `["Cargo.toml"]`);
    /// `None` = the L2 gate uses its own default anchor. Stored as a nullable
    /// JSON array — an empty `Vec` is DISTINCT from `None` (explicit "no
    /// markers" vs "unspecified") and round-trips as `[]`.
    pub root_markers: Option<Vec<String>>,
}

impl SettingsDb {
    /// Registers (upsert on `language`) the launch config for a language,
    /// stamping `updated_at = now()`.
    ///
    /// ARRAY-SHAPE INVARIANT: the `Vec<String>` typed boundary IS the
    /// parse-boundary validation — `serde_json::to_string(&Vec<String>)`
    /// STRUCTURALLY emits a JSON array, so this write path can never store a
    /// non-array `args`/`root_markers`. The DB `CHECK(json_valid)` is only a
    /// weaker JSON-validity floor for raw inserts (it ADMITS `'5'`/`'{}'`); a
    /// raw-inserted non-array blob is caught at READ (`row_to_lsp`'s
    /// `Vec<String>` reconstruction → typed [`SettingsError::Json`]). See the
    /// `DDL_V4` doc for the full column-shape layering.
    ///
    /// # Errors
    /// JSON-serialization of `args`/`root_markers`, timestamp, or driver
    /// failures (incl. a `CHECK(json_valid)` violation on a non-JSON blob).
    pub async fn lsp_set(&self, server: &LspServer) -> Result<(), SettingsError> {
        // Canonicalize the PK to lowercase so a `"Python"`/`"Toml"` registration
        // matches the L2 gate's lowercase `Lang::name()` query (NIT L2fix).
        let language = server.language.to_ascii_lowercase();
        let args_json = serde_json::to_string(&server.args)?;
        // `None` root_markers persist as SQL NULL (distinct from `[]`); the L2
        // gate reads NULL as "use the default anchor", not "no markers".
        let root_markers_json = match &server.root_markers {
            Some(m) => Value::Text(serde_json::to_string(m)?),
            None => Value::Null,
        };
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(language),
            Value::Text(server.command.clone()),
            Value::Text(args_json),
            root_markers_json,
            Value::Text(now),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO lsp_servers (language, command, args, root_markers, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(language) DO UPDATE SET
                    command = excluded.command, args = excluded.args,
                    root_markers = excluded.root_markers,
                    updated_at = excluded.updated_at",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Removes the registration for `language`; returns `true` iff a row
    /// existed.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn lsp_remove(&self, language: &str) -> Result<bool, SettingsError> {
        // Canonical lowercase lookup — mirrors `lsp_set`'s PK canonicalization.
        let params = vec![Value::Text(language.to_ascii_lowercase())];
        let affected = execute_with_lock_retry(
            || {
                self.conn().execute(
                    "DELETE FROM lsp_servers WHERE language = ?1",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Lists registrations ordered by `language` (drain / reported-truncation
    /// per SPEC §1.1.22).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn lsp_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<LspServer>, SettingsError> {
        util::list_drained(
            self.conn(),
            "SELECT language, command, args, root_markers FROM lsp_servers ORDER BY language",
            limit,
            row_to_lsp,
        )
        .await
    }

    /// Fetches the registration for `language`, or fails loud with
    /// [`SettingsError::LspNotRegistered`] — BYO-ONLY, NEVER a silent default
    /// (the L2 gate branches on the typed miss).
    ///
    /// # Errors
    /// [`SettingsError::LspNotRegistered`] if unregistered; reconstruction or
    /// driver failures otherwise.
    pub async fn lsp_get(&self, language: &str) -> Result<LspServer, SettingsError> {
        // Canonical lowercase lookup — mirrors `lsp_set`'s PK canonicalization so a
        // gate query (`Lang::name()`, lowercase) matches a `"Python"`-cased set.
        let key = language.to_ascii_lowercase();
        let mut rows = self
            .conn()
            .query(
                "SELECT language, command, args, root_markers FROM lsp_servers \
                 WHERE language = ?1",
                [Value::Text(key.clone())],
            )
            .await?;
        match rows.next().await? {
            Some(row) => row_to_lsp(&row),
            None => Err(SettingsError::LspNotRegistered { language: key }),
        }
    }
}

/// Reconstructs an [`LspServer`] from a
/// `(language, command, args, root_markers)` row. A NULL `root_markers` column
/// yields `None`; a present JSON array yields `Some(vec)`.
fn row_to_lsp(row: &Row) -> Result<LspServer, SettingsError> {
    let language: String = row.get(0)?;
    let command: String = row.get(1)?;
    let args_json: String = row.get(2)?;
    let root_markers_json: Option<String> = row.get(3)?;
    Ok(LspServer {
        language,
        command,
        args: serde_json::from_str(&args_json)?,
        root_markers: root_markers_json
            .map(|s| serde_json::from_str(&s))
            .transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::PREALLOC_CAP;

    /// Round-trip: set then get returns the exact record, including `args` and
    /// `Some(root_markers)`.
    #[tokio::test]
    async fn set_get_round_trip_with_markers() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let server = LspServer {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec!["--stdio".into()],
            root_markers: Some(vec!["Cargo.toml".into(), "Cargo.lock".into()]),
        };
        db.lsp_set(&server).await.expect("set");
        assert_eq!(db.lsp_get("rust").await.expect("get"), server);
    }

    /// `None` root_markers persist as SQL NULL and round-trip as `None`,
    /// DISTINCT from an empty `Vec` which round-trips as `Some([])`.
    #[tokio::test]
    async fn none_vs_empty_markers_distinct() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let none = LspServer {
            language: "go".into(),
            command: "gopls".into(),
            args: vec![],
            root_markers: None,
        };
        let empty = LspServer {
            language: "py".into(),
            command: "pyright-langserver".into(),
            args: vec!["--stdio".into()],
            root_markers: Some(vec![]),
        };
        db.lsp_set(&none).await.expect("set none");
        db.lsp_set(&empty).await.expect("set empty");
        assert_eq!(db.lsp_get("go").await.expect("get").root_markers, None);
        assert_eq!(
            db.lsp_get("py").await.expect("get").root_markers,
            Some(vec![])
        );
    }

    /// NIT L2fix: a MIXED-CASE registration key (`"Python"`) canonicalizes to
    /// lowercase, so the L2 gate's lowercase `Lang::name()` query (`"python"`)
    /// HITS it — no silent miss. `lsp_remove` is case-insensitive symmetrically.
    #[tokio::test]
    async fn language_key_is_case_insensitive() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lsp_set(&LspServer {
            language: "Python".into(),
            command: "pyright-langserver".into(),
            args: vec!["--stdio".into()],
            root_markers: None,
        })
        .await
        .expect("set mixed-case");
        // Gate-style lowercase query hits the canonicalized row.
        let got = db.lsp_get("python").await.expect("lowercase lookup hits");
        assert_eq!(got.language, "python", "PK stored canonical lowercase");
        // Direct mixed-case lookup also hits (query is canonicalized too).
        assert!(db.lsp_get("PYTHON").await.is_ok(), "upper lookup hits");
        // Remove is case-insensitive.
        assert!(db.lsp_remove("Python").await.expect("rm"), "mixed rm hits");
        assert!(matches!(
            db.lsp_get("python").await,
            Err(SettingsError::LspNotRegistered { .. })
        ));
    }

    /// Upsert overwrites the launch config for an existing language.
    #[tokio::test]
    async fn upsert_overwrites() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lsp_set(&LspServer {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec!["--stdio".into()],
            root_markers: None,
        })
        .await
        .expect("s1");
        db.lsp_set(&LspServer {
            language: "rust".into(),
            command: "ra-fork".into(),
            args: vec!["-v".into()],
            root_markers: Some(vec!["Cargo.toml".into()]),
        })
        .await
        .expect("s2");
        let got = db.lsp_get("rust").await.expect("get");
        assert_eq!(got.command, "ra-fork");
        assert_eq!(got.args, vec!["-v".to_string()]);
        assert_eq!(got.root_markers, Some(vec!["Cargo.toml".to_string()]));
        assert_eq!(db.lsp_list(None).await.expect("list").items.len(), 1);
    }

    /// BYO-ONLY fail-loud: an unregistered language is a typed
    /// [`SettingsError::LspNotRegistered`], NEVER a silent default.
    #[tokio::test]
    async fn unregistered_language_is_typed_error() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        // Fresh db ships zero defaults.
        assert!(db.lsp_list(None).await.expect("list").items.is_empty());
        let err = db.lsp_get("rust").await.expect_err("must miss");
        assert!(matches!(
            err,
            SettingsError::LspNotRegistered { language } if language == "rust"
        ));
    }

    /// Remove reports removal then miss; a removed language reverts to the
    /// typed `LspNotRegistered` miss.
    #[tokio::test]
    async fn remove_reports_then_misses() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lsp_set(&LspServer {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec![],
            root_markers: None,
        })
        .await
        .expect("set");
        assert!(db.lsp_remove("rust").await.expect("rm"));
        assert!(!db.lsp_remove("rust").await.expect("rm2"));
        assert!(matches!(
            db.lsp_get("rust").await,
            Err(SettingsError::LspNotRegistered { .. })
        ));
    }

    /// List drains fully by default; an explicit limit truncates and reports it
    /// (SPEC §1.1.22).
    #[tokio::test]
    async fn list_drain_vs_limit_truncation() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for i in 0..4 {
            db.lsp_set(&LspServer {
                language: format!("lang{i}"),
                command: "srv".into(),
                args: vec![],
                root_markers: None,
            })
            .await
            .expect("set");
        }
        let all = db.lsp_list(None).await.expect("all");
        assert_eq!(all.items.len(), 4);
        assert!(!all.truncated);
        let capped = db.lsp_list(Some(2)).await.expect("capped");
        assert_eq!(capped.items.len(), 2);
        assert!(capped.truncated);
    }

    /// The DB `CHECK(json_valid)` rejects a raw insert with a malformed `args`
    /// blob (defense-in-depth beyond the typed repo).
    #[tokio::test]
    async fn check_constraint_rejects_bad_args_json() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(
            db.conn()
                .execute(
                    "INSERT INTO lsp_servers (language, command, args, root_markers, updated_at)
                     VALUES ('rust', 'rust-analyzer', 'not-json', NULL, 'now')",
                    (),
                )
                .await
                .is_err(),
            "CHECK(json_valid(args)) must reject a non-JSON args blob"
        );
    }

    /// The nullable `root_markers` column's `CHECK(root_markers IS NULL OR
    /// json_valid)` rejects a raw insert with a malformed (non-NULL, non-JSON)
    /// blob — the NULL-vs-`[]` distinction must not leave the guard open to a
    /// corrupt string. Mirrors [`check_constraint_rejects_bad_args_json`].
    #[tokio::test]
    async fn check_constraint_rejects_bad_root_markers_json() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(
            db.conn()
                .execute(
                    "INSERT INTO lsp_servers (language, command, args, root_markers, updated_at)
                     VALUES ('rust', 'rust-analyzer', '[]', 'not-json', 'now')",
                    (),
                )
                .await
                .is_err(),
            "CHECK(root_markers IS NULL OR json_valid(root_markers)) must reject a non-JSON blob"
        );
    }

    /// NIT LOCK: the DB `CHECK(json_valid(args))` does NOT enforce array shape —
    /// a raw insert of VALID-but-NON-ARRAY JSON (`args = '5'`) is ACCEPTED at the
    /// DB layer (falsifying the pre-fix docstring's "cannot store a malformed
    /// args blob" claim). The typed Rust READ boundary is what catches it: a
    /// subsequent `lsp_get` reconstructs `args` via `Vec<String>` and surfaces a
    /// typed [`SettingsError::Json`], never a silent bad value.
    #[tokio::test]
    async fn json_valid_admits_non_array_args_caught_at_typed_read() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        // `'5'` is valid JSON but not an array — the CHECK admits it.
        db.conn()
            .execute(
                "INSERT INTO lsp_servers (language, command, args, root_markers, updated_at)
                 VALUES ('rust', 'rust-analyzer', '5', NULL, 'now')",
                (),
            )
            .await
            .expect(
                "json_valid('5') is TRUE — the CHECK is only a validity floor, not a shape gate",
            );

        let err = db
            .lsp_get("rust")
            .await
            .expect_err("a non-array args blob must fail the typed Vec<String> read");
        assert!(
            matches!(err, SettingsError::Json(_)),
            "non-array stored args surfaces as typed SettingsError::Json, got {err:?}"
        );
    }

    /// NIT LOCK (util `PREALLOC_CAP`): an explicit `limit` of `usize::MAX` must
    /// not abort the process via a giant `Vec::with_capacity` — only the
    /// preallocation HINT may be clamped, never the LIMIT or the result set. An
    /// unclamped hint dies on a capacity overflow before a row is read, which no
    /// transport can map to a typed error.
    ///
    /// The seed EXCEEDS `PREALLOC_CAP` BY TWO so a clamp misapplied to the LIMIT
    /// binding reddens on either side of the `saturating_add`: clamping the probe
    /// answers `PREALLOC_CAP` rows, clamping `n` first answers `PREALLOC_CAP + 1`,
    /// and both fall short of the seed. A seed at or one past the cap leaves one
    /// of those spellings green. Zero-padded languages make the `ORDER BY
    /// language` sort key equal insertion order, so the vector compare is exact.
    /// The length assertion fires first, localising a short answer to a count
    /// rather than a vector diff. This seed decides those clamp sites and nothing
    /// wider.
    #[tokio::test]
    async fn huge_limit_does_not_abort_and_returns_all_rows() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let seeded: Vec<String> = (0..PREALLOC_CAP + 2)
            .map(|i| format!("lang{i:07}"))
            .collect();
        for language in &seeded {
            db.lsp_set(&LspServer {
                language: language.clone(),
                command: "srv".into(),
                args: vec![],
                root_markers: None,
            })
            .await
            .expect("set");
        }
        let listing = db.lsp_list(Some(usize::MAX)).await.expect("huge limit");
        let languages: Vec<String> = listing.items.iter().map(|s| s.language.clone()).collect();
        assert_eq!(
            languages.len(),
            seeded.len(),
            "every seeded row, none clamped away"
        );
        assert_eq!(languages, seeded, "every row, in language order");
    }
}
