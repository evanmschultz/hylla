//! The `lsp_servers` repo: the BYO Language Server registry (UNIT L1, DL-60
//! fork 7 — settings.db is the ratified home).
//!
//! WHY it exists: code ingest builds cross-file edges from a real language
//! server, and the GDD-IDE stack (hover/goto/format/lint) launches one too.
//! Which server a language uses is a user DECLARATION — `rust-analyzer` vs a
//! fork, `basedpyright` vs `pyright`, custom flags, custom workspace-root
//! sentinels. Hylla ships SEEDED, EDITABLE defaults
//! ([`SettingsDb::seed_default_lsp_servers`], data in `seed/lsp_servers.json`),
//! never a compiled table: a seeded row is an ordinary row the user may edit or
//! remove. Re-seeding follows the conffile rule: an unedited row takes a newer
//! shipped body, an edited or removed one is left as the user left it.
//!
//! Each `(language)` maps to an [`LspDeclaration`]: ORDERED candidates (the
//! primary is `command`/`args`/`install_hint`, the rest `fallbacks`), each with
//! the install hint a missing-server error points the user at, plus optional
//! `root_markers` (`None` = the gate falls back to its own anchor).
//! [`LspServer`] is the primary-candidate view older surfaces write through.
//!
//! Fail-loud: an unregistered language is a typed
//! [`SettingsError::LspNotRegistered`], NEVER a silent built-in fallback — a
//! compiled fallback would be a declaration the user cannot see or edit.

use libsql::{Row, Value};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::retry::{count_returned_with_lock_retry, execute_with_lock_retry};
use crate::seed::{
    Conffile, ShippedDifference, ShippedSeedReport, canonical_hash, conffile_verdict,
    delete_record, record_shipped, seed_record, shipped_row_id, unreadable,
};
use crate::util::{self, Listing};
use crate::{SealDriverError, SettingsDb, SettingsError};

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
    /// The command a user runs to install `command`; `None` = none declared,
    /// so a missing-server error can only say the server is missing.
    pub install_hint: Option<String>,
}

/// One way to launch a language server, how to install it when absent, the
/// `initialize` members that are the server's own rather than a timing bound,
/// and the status notifications that say whether it has finished loading.
///
/// Per CANDIDATE, not per language: a language's candidates are DIFFERENT
/// executables — `tsc --lsp` and `typescript-language-server` both serve
/// TypeScript and take different options — so one blob per language could only
/// be right for one of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspCandidate {
    /// Executable, looked up on `PATH` or absolute; stored verbatim.
    pub command: String,
    /// Launch arguments, in order.
    #[serde(default)]
    pub args: Vec<String>,
    /// The command a user runs to install this server. `None` = the declarer
    /// gave none, so an error can say only that the server is missing.
    #[serde(default)]
    pub install_hint: Option<String>,
    /// The `initializationOptions` member of `initialize`, handed to the server
    /// VERBATIM; `None` omits the member.
    ///
    /// The shape belongs to the SERVER, so Hylla defines none of it and encodes
    /// no policy. Server behaviour reachable no other way is declared here: a
    /// TypeScript server's automatic type acquisition, which runs a package
    /// manager and reaches the network, is switched off through this member and
    /// nowhere else.
    #[serde(default)]
    pub initialization_options: Option<serde_json::Value>,
    /// Whether `initialize` carries this process's id; `false` sends `null`.
    ///
    /// A server exits when the pid it was given stops being alive, and a server
    /// in another pid namespace — a container — sees the host's pid as dead
    /// from the start, so such a server needs `false`.
    #[serde(default = "send_process_id_default")]
    pub send_process_id: bool,
    /// The `capabilities.experimental` member of `initialize`, handed to the
    /// server VERBATIM; `None` omits it. A server sends its status
    /// notifications only when asked here, so a ready signal or failure rule on
    /// such a notification needs its opt-in declared alongside it.
    #[serde(default)]
    pub experimental_capabilities: Option<serde_json::Value>,
    /// Status notifications that mean "done loading". Readiness is not
    /// probed until the latest of each matches, because a probe alone passes
    /// while a server is still loading and then answers empty.
    #[serde(default)]
    pub ready_signals: Vec<LspReadySignal>,
    /// Status notifications that mean "not functional and done trying":
    /// readiness fails at once while the latest one matches.
    #[serde(default)]
    pub ready_failures: Vec<LspReadyFailure>,
}

/// A server status notification whose LATEST params must match `when` before
/// readiness is probed. The method and shape are the server's own extension,
/// so Hylla names no server and no method.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspReadySignal {
    /// The notification method to watch.
    pub method: String,
    /// Members the params must carry, compared recursively: an object matches
    /// when every member named matches; any other value must be equal.
    pub when: serde_json::Value,
}

/// A server status notification that, while it is the LATEST and matches
/// `when`, fails readiness at once with the server's own message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspReadyFailure {
    /// The notification method to watch.
    pub method: String,
    /// Members the params must carry, matched as [`LspReadySignal::when`] is.
    pub when: serde_json::Value,
    /// RFC 6901 pointer to the server's message inside the params; `None`
    /// reports the whole params.
    #[serde(default)]
    pub message_pointer: Option<String>,
}

/// A declaration silent about the pid keeps the wire behaviour every Hylla
/// release so far has had.
const fn send_process_id_default() -> bool {
    true
}

impl LspCandidate {
    /// A candidate launched by `command` with `args`, declaring the handshake
    /// members Hylla has always sent and no status notifications.
    pub fn new(command: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            command: command.into(),
            args,
            install_hint: None,
            initialization_options: None,
            send_process_id: send_process_id_default(),
            experimental_capabilities: None,
            ready_signals: Vec::new(),
            ready_failures: Vec::new(),
        }
    }
}

/// A validated [`LspDeclaration`] could not be built.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum InvalidLspDeclaration {
    /// The language key was empty.
    #[error("lsp declaration has an empty language")]
    EmptyLanguage,
    /// No candidate server was declared; nothing could ever launch.
    #[error("lsp declaration for `{language}` declares no candidate server")]
    NoCandidates { language: String },
    /// Candidate `position` (0 = primary) has an empty command.
    #[error("lsp declaration for `{language}`: candidate {position} has an empty command")]
    EmptyCommand { language: String, position: usize },
    /// Candidate `position` declares an install hint that is empty; absence is
    /// spelled `None`, so an empty string can only be a mistake.
    #[error("lsp declaration for `{language}`: candidate {position} has an empty install hint")]
    EmptyInstallHint { language: String, position: usize },
    /// Candidate `position` declares a ready signal or failure rule with an
    /// empty method, which no notification can ever carry: a signal would hold
    /// readiness until its deadline, a rule would never fire.
    #[error(
        "lsp declaration for `{language}`: candidate {position} watches a status notification \
         with an empty method"
    )]
    EmptyStatusMethod { language: String, position: usize },
    /// Candidate `position` declares a failure message pointer that is not an
    /// RFC 6901 pointer, so it could never find the message.
    #[error(
        "lsp declaration for `{language}`: candidate {position} has message pointer {pointer:?}, \
         which is not an RFC 6901 pointer (it must be empty or start with `/`)"
    )]
    InvalidMessagePointer {
        language: String,
        position: usize,
        pointer: String,
    },
}

/// A language's full server declaration: ordered candidates, tried first to
/// last, plus optional workspace-root sentinels.
#[derive(Debug, Clone, PartialEq)]
pub struct LspDeclaration {
    language: String,
    candidates: Vec<LspCandidate>,
    root_markers: Option<Vec<String>>,
}

impl LspDeclaration {
    /// Validates and builds a declaration; `language` is canonicalized to
    /// ASCII-lowercase exactly as [`SettingsDb::lsp_set`] keys it.
    ///
    /// # Errors
    /// [`InvalidLspDeclaration`] for an empty language, no candidates, an empty
    /// command, or an empty install hint.
    pub fn new(
        language: &str,
        candidates: Vec<LspCandidate>,
        root_markers: Option<Vec<String>>,
    ) -> Result<Self, InvalidLspDeclaration> {
        let language = language.to_ascii_lowercase();
        if language.is_empty() {
            return Err(InvalidLspDeclaration::EmptyLanguage);
        }
        if candidates.is_empty() {
            return Err(InvalidLspDeclaration::NoCandidates { language });
        }
        for (position, c) in candidates.iter().enumerate() {
            if c.command.is_empty() {
                return Err(InvalidLspDeclaration::EmptyCommand { language, position });
            }
            if c.install_hint.as_deref() == Some("") {
                return Err(InvalidLspDeclaration::EmptyInstallHint { language, position });
            }
            let methods = c.ready_signals.iter().map(|s| s.method.as_str());
            if methods
                .chain(c.ready_failures.iter().map(|f| f.method.as_str()))
                .any(str::is_empty)
            {
                return Err(InvalidLspDeclaration::EmptyStatusMethod { language, position });
            }
            if let Some(pointer) = c
                .ready_failures
                .iter()
                .filter_map(|f| f.message_pointer.as_deref())
                .find(|p| !p.is_empty() && !p.starts_with('/'))
            {
                return Err(InvalidLspDeclaration::InvalidMessagePointer {
                    language,
                    position,
                    pointer: pointer.to_owned(),
                });
            }
        }
        Ok(Self {
            language,
            candidates,
            root_markers,
        })
    }

    /// Canonical lowercase language key.
    pub fn language(&self) -> &str {
        &self.language
    }

    /// Every candidate, in the declared try order; never empty.
    pub fn candidates(&self) -> &[LspCandidate] {
        &self.candidates
    }

    /// Workspace-root sentinels, `None` when unspecified.
    pub fn root_markers(&self) -> Option<&[String]> {
        self.root_markers.as_deref()
    }
}

/// The shipped defaults as data, so the declaration a user sees and edits is
/// the same bytes a reviewer reads — nothing about a server is compiled logic.
const SEED_LSP_SERVERS: &str = include_str!("../seed/lsp_servers.json");

/// The `shipped_seed_rows` set the shipped declarations are recorded under.
pub(crate) const LSP_SEED_SET: &str = "lsp_servers";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedLsp {
    language: String,
    #[serde(default)]
    candidates: Vec<LspCandidate>,
    #[serde(default)]
    root_markers: Option<Vec<String>>,
    /// What earlier releases wrote for this language, so a row still holding
    /// one is known unedited although no hash was recorded when it was written.
    #[serde(default)]
    previously_shipped: Vec<SeedBody>,
    /// Why this release ships NO server for the language any more. An entry
    /// carrying it declares nothing: it names the bodies earlier releases
    /// wrote, so an install still holding one unedited loses it and the
    /// language's ingest refuses as undeclared.
    #[serde(default)]
    withdrawn: Option<String>,
}

/// A language an earlier release shipped a server for and this one withdrew.
struct WithdrawnLsp {
    language: String,
    /// Conffile hashes of every body an earlier release wrote for it.
    previously_shipped: Vec<String>,
}

/// One earlier shipped body of a language's declaration.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedBody {
    candidates: Vec<LspCandidate>,
    #[serde(default)]
    root_markers: Option<Vec<String>>,
}

/// A shipped declaration plus the conffile hashes of its earlier bodies.
struct ShippedLsp {
    decl: LspDeclaration,
    previously_shipped: Vec<String>,
}

/// Parses and validates the shipped seed; a malformed seed is a build defect
/// surfaced as a typed error, never a partially applied seed.
fn seed_declarations() -> Result<Vec<ShippedLsp>, SettingsError> {
    parse_seed(SEED_LSP_SERVERS).map(|(shipped, _)| shipped)
}

/// The languages the shipped seed withdraws; validated as [`seed_declarations`] is.
fn seed_withdrawals() -> Result<Vec<WithdrawnLsp>, SettingsError> {
    parse_seed(SEED_LSP_SERVERS).map(|(_, withdrawn)| withdrawn)
}

fn parse_seed(text: &str) -> Result<(Vec<ShippedLsp>, Vec<WithdrawnLsp>), SettingsError> {
    let seeds: Vec<SeedLsp> = serde_json::from_str(text)?;
    let corrupt = |why: String| SettingsError::CorruptRow(format!("shipped lsp seed: {why}"));
    let valid = |language: &str, candidates, root_markers| {
        LspDeclaration::new(language, candidates, root_markers).map_err(|e| corrupt(e.to_string()))
    };
    let mut shipped = Vec::new();
    let mut withdrawn = Vec::new();
    for s in seeds {
        let previously_shipped = s
            .previously_shipped
            .into_iter()
            .map(|b| {
                canonical_hash(&declared_json(&valid(
                    &s.language,
                    b.candidates,
                    b.root_markers,
                )?))
            })
            .collect::<Result<Vec<_>, SettingsError>>()?;
        match s.withdrawn {
            None => shipped.push(ShippedLsp {
                decl: valid(&s.language, s.candidates, s.root_markers)?,
                previously_shipped,
            }),
            Some(why) => {
                let language = &s.language;
                if why.trim().is_empty() {
                    return Err(corrupt(format!("`{language}` is withdrawn with no reason")));
                }
                if !s.candidates.is_empty() || s.root_markers.is_some() {
                    return Err(corrupt(format!(
                        "`{language}` is withdrawn yet declares a server"
                    )));
                }
                if previously_shipped.is_empty() {
                    return Err(corrupt(format!(
                        "`{language}` is withdrawn but names no body an earlier release shipped, \
                         so no install could ever lose it"
                    )));
                }
                withdrawn.push(WithdrawnLsp {
                    language: language.to_ascii_lowercase(),
                    previously_shipped,
                });
            }
        }
    }
    if let Some(both) = withdrawn
        .iter()
        .find(|w| shipped.iter().any(|s| s.decl.language() == w.language))
    {
        return Err(corrupt(format!(
            "`{}` is both shipped and withdrawn",
            both.language
        )));
    }
    Ok((shipped, withdrawn))
}

/// The declared body the conffile hash covers: every candidate with every
/// member, and the root markers — everything but the key and the timestamp.
fn declared_json(decl: &LspDeclaration) -> serde_json::Value {
    serde_json::json!({
        "candidates": decl.candidates,
        "root_markers": decl.root_markers,
    })
}

/// The conffile hash of the stored declaration for `language`, if a row
/// exists. A row no declaration admits hashes as no shipped body can, so it is
/// kept as an edit and the read path still refuses it by name; a driver
/// failure propagates.
async fn current_declaration_hash(
    tx: &libsql::Transaction,
    language: &str,
) -> Result<Option<String>, SettingsError> {
    let mut rows = tx
        .query(
            &format!("SELECT {DECLARATION_SELECT} FROM lsp_servers WHERE language = ?1"),
            [Value::Text(language.to_owned())],
        )
        .await
        .seal()?;
    let Some(row) = rows.next().await.seal()? else {
        return Ok(None);
    };
    match row_to_declaration(&row) {
        Ok(stored) => Ok(Some(canonical_hash(&declared_json(&stored))?)),
        Err(SettingsError::CorruptRow(_) | SettingsError::Json(_)) => {
            Ok(Some("unreadable".to_owned()))
        }
        Err(e) => Err(e),
    }
}

/// Binds a declaration's columns in `(language, command, args, root_markers,
/// install_hint, fallbacks, initialization_options, send_process_id,
/// experimental_capabilities, ready_signals, ready_failures, updated_at)`
/// order.
///
/// Only the PRIMARY candidate's handshake members take columns; every fallback
/// carries its own inside the `fallbacks` JSON, so a fallback is declared on
/// exactly the same terms as the primary.
fn declaration_params(decl: &LspDeclaration, now: String) -> Result<Vec<Value>, SettingsError> {
    let (primary, rest) = decl
        .candidates
        .split_first()
        .expect("LspDeclaration::new refuses an empty candidate list");
    let root_markers = match &decl.root_markers {
        Some(m) => Value::Text(serde_json::to_string(m)?),
        None => Value::Null,
    };
    let json_or_null = |v: &Option<serde_json::Value>| -> Result<Value, SettingsError> {
        Ok(match v {
            Some(v) => Value::Text(serde_json::to_string(v)?),
            None => Value::Null,
        })
    };
    Ok(vec![
        Value::Text(decl.language.clone()),
        Value::Text(primary.command.clone()),
        Value::Text(serde_json::to_string(&primary.args)?),
        root_markers,
        primary
            .install_hint
            .clone()
            .map_or(Value::Null, Value::Text),
        Value::Text(serde_json::to_string(rest)?),
        json_or_null(&primary.initialization_options)?,
        Value::Integer(i64::from(primary.send_process_id)),
        json_or_null(&primary.experimental_capabilities)?,
        Value::Text(serde_json::to_string(&primary.ready_signals)?),
        Value::Text(serde_json::to_string(&primary.ready_failures)?),
        Value::Text(now),
    ])
}

/// The columns a full declaration reads back, in [`row_to_declaration`] order.
const DECLARATION_SELECT: &str = "language, command, args, root_markers, install_hint, fallbacks, \
     initialization_options, send_process_id, experimental_capabilities, ready_signals, \
     ready_failures";

/// Upserts a whole declaration from [`declaration_params`].
const DECLARATION_UPSERT: &str = "INSERT INTO lsp_servers (language, command, args, root_markers, \
     install_hint, fallbacks, initialization_options, send_process_id, experimental_capabilities, \
     ready_signals, ready_failures, updated_at)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
     ON CONFLICT(language) DO UPDATE SET
        command = excluded.command, args = excluded.args,
        root_markers = excluded.root_markers,
        install_hint = excluded.install_hint, fallbacks = excluded.fallbacks,
        initialization_options = excluded.initialization_options,
        send_process_id = excluded.send_process_id,
        experimental_capabilities = excluded.experimental_capabilities,
        ready_signals = excluded.ready_signals,
        ready_failures = excluded.ready_failures,
        updated_at = excluded.updated_at";

impl SettingsDb {
    /// Registers (upsert on `language`) a full declaration: primary plus
    /// ordered fallbacks, each with its install hint.
    ///
    /// # Errors
    /// JSON-serialization, timestamp, or driver failures.
    pub async fn lsp_declare(&self, decl: &LspDeclaration) -> Result<(), SettingsError> {
        let params = declaration_params(decl, util::now_rfc3339()?)?;
        execute_with_lock_retry(
            || self.conn().execute(DECLARATION_UPSERT, params.clone()),
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Seeds the shipped server declarations under the dpkg conffile rule, in
    /// ONE transaction.
    ///
    /// A language never seeded is inserted. A row still holding what a seed
    /// wrote — or what an older release shipped, listed as
    /// `previously_shipped` — was never edited, so a changed shipped
    /// declaration replaces it; without that, an install that predates a
    /// shipped fix keeps the broken default forever. A row the user edited is
    /// KEPT and named in [`ShippedSeedReport::edited_kept`]. A seeded language
    /// the user removed stays removed. A language this release WITHDREW loses
    /// its row only while that row is unedited, named in
    /// [`ShippedSeedReport::withdrawn`]; a server the user declared for it is
    /// theirs and stays.
    ///
    /// # Errors
    /// A malformed shipped seed ([`SettingsError::CorruptRow`] /
    /// [`SettingsError::Json`]), timestamp, or driver failures.
    pub async fn seed_default_lsp_servers(&self) -> Result<ShippedSeedReport, SettingsError> {
        self.seed_lsp_servers_from(seed_declarations()?, seed_withdrawals()?)
            .await
    }

    async fn seed_lsp_servers_from(
        &self,
        seed: Vec<ShippedLsp>,
        withdrawals: Vec<WithdrawnLsp>,
    ) -> Result<ShippedSeedReport, SettingsError> {
        let now = util::now_rfc3339()?;
        let tx = begin_migration_tx(self.conn()).await?;
        let mut report = ShippedSeedReport::default();
        for ShippedLsp {
            decl,
            previously_shipped,
        } in seed
        {
            let shipped = canonical_hash(&declared_json(&decl))?;
            let current = current_declaration_hash(&tx, decl.language()).await?;
            let verdict = conffile_verdict(
                &tx,
                LSP_SEED_SET,
                decl.language(),
                &shipped,
                &previously_shipped,
                current.as_deref(),
                &now,
            )
            .await?;
            if matches!(verdict, Conffile::Insert | Conffile::Replace) {
                tx.execute(DECLARATION_UPSERT, declaration_params(&decl, now.clone())?)
                    .await
                    .seal()?;
            }
            report.note(decl.language, verdict);
        }
        for WithdrawnLsp {
            language,
            previously_shipped,
        } in withdrawals
        {
            let Some(current) = current_declaration_hash(&tx, &language).await? else {
                continue;
            };
            let recorded = seed_record(&tx, LSP_SEED_SET, &language).await?.flatten();
            let unedited = recorded.as_deref() == Some(current.as_str())
                || previously_shipped.contains(&current);
            if !unedited {
                continue;
            }
            tx.execute(
                "DELETE FROM lsp_servers WHERE language = ?1",
                [Value::Text(language.clone())],
            )
            .await
            .seal()?;
            delete_record(&tx, LSP_SEED_SET, &language).await?;
            report.withdrawn.push(language);
        }
        commit_migration_tx(tx).await?;
        Ok(report)
    }

    /// Every shipped language whose stored row is not this release's declaration. A language
    /// the user removed is not listed: removing it was their choice.
    pub(crate) async fn lsp_shipped_differences(
        &self,
    ) -> Result<Vec<ShippedDifference>, SettingsError> {
        let mut out = Vec::new();
        for ShippedLsp { decl, .. } in seed_declarations()? {
            let shipped = declared_json(&decl);
            let yours = match self.lsp_declaration(decl.language()).await {
                Ok(stored) => declared_json(&stored),
                Err(SettingsError::LspNotRegistered { .. }) => continue,
                Err(e @ (SettingsError::CorruptRow(_) | SettingsError::Json(_))) => unreadable(&e),
                Err(e) => return Err(e),
            };
            if canonical_hash(&yours)? != canonical_hash(&shipped)? {
                out.push(ShippedDifference::new(
                    LSP_SEED_SET,
                    decl.language(),
                    yours,
                    shipped,
                ));
            }
        }
        Ok(out)
    }

    /// Writes this release's declaration for `language` over the stored row, bringing back one
    /// the user removed, and records it as shipped so the next release moves it again.
    ///
    /// # Errors
    /// [`SettingsError::NotShipped`] when no shipped declaration names `language`; seed,
    /// timestamp or driver failures.
    pub async fn lsp_reset_to_shipped(&self, language: &str) -> Result<(), SettingsError> {
        let key = language.to_ascii_lowercase();
        let decl = seed_declarations()?
            .into_iter()
            .map(|s| s.decl)
            .find(|d| d.language() == key)
            .ok_or_else(|| SettingsError::NotShipped {
                id: shipped_row_id(LSP_SEED_SET, &key),
            })?;
        let hash = canonical_hash(&declared_json(&decl))?;
        let now = util::now_rfc3339()?;
        let tx = begin_migration_tx(self.conn()).await?;
        tx.execute(DECLARATION_UPSERT, declaration_params(&decl, now.clone())?)
            .await
            .seal()?;
        record_shipped(&tx, LSP_SEED_SET, &key, &hash, &now).await?;
        commit_migration_tx(tx).await?;
        Ok(())
    }

    /// Fetches the full declaration for `language`.
    ///
    /// # Errors
    /// [`SettingsError::LspNotRegistered`] if unregistered;
    /// [`SettingsError::CorruptRow`] for a stored row no declaration admits;
    /// reconstruction or driver failures otherwise.
    pub async fn lsp_declaration(&self, language: &str) -> Result<LspDeclaration, SettingsError> {
        let key = language.to_ascii_lowercase();
        let mut rows = self
            .conn()
            .query(
                &format!("SELECT {DECLARATION_SELECT} FROM lsp_servers WHERE language = ?1"),
                [Value::Text(key.clone())],
            )
            .await
            .seal()?;
        match rows.next().await.seal()? {
            Some(row) => row_to_declaration(&row),
            None => Err(SettingsError::LspNotRegistered { language: key }),
        }
    }

    /// Lists full declarations ordered by `language` (drain /
    /// reported-truncation per SPEC §1.1.22).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn lsp_declarations(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<LspDeclaration>, SettingsError> {
        util::list_drained(
            self.conn(),
            &format!("SELECT {DECLARATION_SELECT} FROM lsp_servers ORDER BY language"),
            limit,
            row_to_declaration,
        )
        .await
    }

    /// Registers (upsert on `language`) the launch config for a language,
    /// stamping `updated_at = now()`.
    ///
    /// REPLACES the whole declaration with this single server and its own
    /// `install_hint`: stored fallbacks are cleared, because they described a
    /// different server and would point a user at the wrong install. The
    /// handshake members and status notifications reset with them — each is
    /// shaped by the server it was written for, so carrying it onto a different
    /// executable would hand that server a declaration nobody made for it. Use
    /// [`SettingsDb::lsp_declare`] to keep candidates, hints and handshake
    /// declarations.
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
            server.install_hint.clone().map_or(Value::Null, Value::Text),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO lsp_servers (language, command, args, root_markers, updated_at, install_hint)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(language) DO UPDATE SET
                    command = excluded.command, args = excluded.args,
                    root_markers = excluded.root_markers,
                    install_hint = excluded.install_hint, fallbacks = '[]',
                    initialization_options = NULL, send_process_id = 1,
                    experimental_capabilities = NULL, ready_signals = '[]',
                    ready_failures = '[]',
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
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM lsp_servers WHERE language = ?1 RETURNING language",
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
            "SELECT language, command, args, root_markers, install_hint FROM lsp_servers \
             ORDER BY language",
            limit,
            row_to_lsp,
        )
        .await
    }

    /// Fetches the registration for `language`, or fails loud with
    /// [`SettingsError::LspNotRegistered`] — NEVER a silent default (the L2
    /// gate branches on the typed miss).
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
                "SELECT language, command, args, root_markers, install_hint FROM lsp_servers \
                 WHERE language = ?1",
                [Value::Text(key.clone())],
            )
            .await
            .seal()?;
        match rows.next().await.seal()? {
            Some(row) => row_to_lsp(&row),
            None => Err(SettingsError::LspNotRegistered { language: key }),
        }
    }
}

/// Reconstructs an [`LspServer`] from a
/// `(language, command, args, root_markers, install_hint)` row. A NULL
/// `root_markers` column yields `None`; a present JSON array yields `Some(vec)`.
fn row_to_lsp(row: &Row) -> Result<LspServer, SettingsError> {
    let language: String = row.get(0).seal()?;
    let command: String = row.get(1).seal()?;
    let args_json: String = row.get(2).seal()?;
    let root_markers_json: Option<String> = row.get(3).seal()?;
    Ok(LspServer {
        language,
        command,
        args: serde_json::from_str(&args_json)?,
        root_markers: root_markers_json
            .map(|s| serde_json::from_str(&s))
            .transpose()?,
        install_hint: row.get(4).seal()?,
    })
}

/// Reconstructs an [`LspDeclaration`] from a [`DECLARATION_SELECT`] row. A row
/// no declaration admits — e.g. an empty command written by a raw insert — is
/// [`SettingsError::CorruptRow`], never a launchable value.
fn row_to_declaration(row: &Row) -> Result<LspDeclaration, SettingsError> {
    let server = row_to_lsp(row)?;
    let install_hint = server.install_hint;
    let fallbacks_json: String = row.get(5).seal()?;
    let fallbacks: Vec<LspCandidate> = serde_json::from_str(&fallbacks_json)?;
    let initialization_options: Option<String> = row.get(6).seal()?;
    let send_process_id: i64 = row.get(7).seal()?;
    let experimental_capabilities: Option<String> = row.get(8).seal()?;
    let ready_signals: String = row.get(9).seal()?;
    let ready_failures: String = row.get(10).seal()?;
    let mut candidates = Vec::with_capacity(1 + fallbacks.len());
    candidates.push(LspCandidate {
        command: server.command,
        args: server.args,
        install_hint,
        initialization_options: initialization_options
            .map(|s| serde_json::from_str(&s))
            .transpose()?,
        send_process_id: send_process_id != 0,
        experimental_capabilities: experimental_capabilities
            .map(|s| serde_json::from_str(&s))
            .transpose()?,
        ready_signals: serde_json::from_str(&ready_signals)?,
        ready_failures: serde_json::from_str(&ready_failures)?,
    });
    candidates.extend(fallbacks);
    LspDeclaration::new(&server.language, candidates, server.root_markers)
        .map_err(|e| SettingsError::CorruptRow(format!("lsp_servers row: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::PREALLOC_CAP;

    const CODE_LANGUAGES: [&str; 10] = [
        "c",
        "cpp",
        "csharp",
        "go",
        "java",
        "javascript",
        "python",
        "rust",
        "tsx",
        "typescript",
    ];

    /// A freshly seeded settings.db declares every code language with a
    /// non-empty command and install hint on every candidate.
    #[tokio::test]
    async fn each_code_language_declares_command_and_install_hint() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(
            db.seed_default_lsp_servers().await.expect("seed").inserted,
            CODE_LANGUAGES
        );
        let listing = db.lsp_declarations(None).await.expect("list");
        let langs: Vec<&str> = listing.items.iter().map(LspDeclaration::language).collect();
        assert_eq!(langs, CODE_LANGUAGES);
        for decl in &listing.items {
            assert!(!decl.candidates().is_empty(), "{}", decl.language());
            for c in decl.candidates() {
                assert!(!c.command.is_empty(), "{} empty command", decl.language());
                assert!(
                    c.install_hint.as_deref().is_some_and(|h| !h.is_empty()),
                    "{} `{}` has no install hint",
                    decl.language(),
                    c.command
                );
            }
        }
        let python = db.lsp_declaration("python").await.expect("python");
        let python: Vec<&str> = python
            .candidates()
            .iter()
            .map(|c| c.command.as_str())
            .collect();
        assert_eq!(python, ["basedpyright-langserver", "pyright-langserver"]);
    }

    /// JavaScript, TSX and TypeScript declare TypeScript 7's own server as their
    /// ONLY candidate: detection takes the first candidate that spawns, so any
    /// second candidate would be unreachable behind a `tsc` that spawns.
    #[tokio::test]
    async fn typescript_family_declares_tsc_lsp_only() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        for language in ["javascript", "tsx", "typescript"] {
            let decl = db.lsp_declaration(language).await.expect("declared");
            assert_eq!(
                decl.candidates(),
                [LspCandidate {
                    install_hint: Some("npm install -g typescript@7".into()),
                    ..LspCandidate::new("tsc", vec!["--lsp".into(), "--stdio".into()])
                }],
                "{language}"
            );
        }
    }

    /// A language declares root markers exactly when its server cannot resolve
    /// a project without one of them, and every declared marker is a file that
    /// server itself loads a project from — never a mere presence signal.
    ///
    /// Measured per language, not assumed. `clangd` with no compilation
    /// database falls back to `clang <file>` and leaves every `#include`
    /// unresolved; `gopls` outside a module answers `could not import … in
    /// GOROOT`. Both answer, so the ingest looks complete and the graph is
    /// thin — which is what the markers refuse. `pyright` and `tsc --lsp`
    /// resolve a cross-file import from the workspace root with no config file
    /// at all, so declaring a marker for them would refuse layouts their server
    /// serves. `.clangd`, `CMakeLists.txt` and `package.json` are NOT markers:
    /// a server that finds one still has no project.
    #[tokio::test]
    async fn a_language_declares_root_markers_iff_its_server_needs_them() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        for language in CODE_LANGUAGES {
            let decl = db.lsp_declaration(language).await.expect("declared");
            let expected: Option<Vec<String>> = match language {
                "rust" => Some(vec!["Cargo.toml".into(), "rust-project.json".into()]),
                "c" | "cpp" => Some(vec![
                    "compile_commands.json".into(),
                    "build/compile_commands.json".into(),
                    "compile_flags.txt".into(),
                ]),
                "go" => Some(vec!["go.mod".into(), "go.work".into()]),
                _ => None,
            };
            assert_eq!(decl.root_markers(), expected.as_deref(), "{language}");
        }
    }

    /// Re-seeding inserts nothing and leaves a user-edited row byte-identical.
    #[tokio::test]
    async fn edited_row_survives_reseed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        let edited = LspDeclaration::new(
            "rust",
            vec![LspCandidate {
                install_hint: Some("build ra-fork".into()),
                ..LspCandidate::new("/opt/ra-fork", vec!["--log".into()])
            }],
            Some(vec!["Cargo.toml".into()]),
        )
        .expect("valid");
        db.lsp_declare(&edited).await.expect("edit");
        let report = db.seed_default_lsp_servers().await.expect("re-seed");
        assert_eq!(report.written(), 0);
        assert_eq!(report.edited_kept, ["rust"]);
        assert_eq!(db.lsp_declaration("rust").await.expect("get"), edited);
    }

    /// The shipped rust-analyzer row asks for its status notifications and
    /// waits on them: without the wait a probe passes mid-load and the server
    /// answers empty. Every other shipped row declares none.
    #[tokio::test]
    async fn rust_analyzer_waits_for_its_own_quiescent_status() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        let rust = db.lsp_declaration("rust").await.expect("rust");
        let [primary] = rust.candidates() else {
            panic!("one rust candidate: {rust:?}");
        };
        assert_eq!(
            primary.experimental_capabilities,
            Some(serde_json::json!({"serverStatusNotification": true}))
        );
        assert_eq!(
            primary.ready_signals,
            [LspReadySignal {
                method: "experimental/serverStatus".into(),
                when: serde_json::json!({"quiescent": true}),
            }]
        );
        assert_eq!(
            primary.ready_failures,
            [LspReadyFailure {
                method: "experimental/serverStatus".into(),
                when: serde_json::json!({"health": "error", "quiescent": true}),
                message_pointer: Some("/message".into()),
            }]
        );
        for decl in db.lsp_declarations(None).await.expect("list").items {
            if decl.language() == "rust" {
                continue;
            }
            for c in decl.candidates() {
                assert!(
                    c.experimental_capabilities.is_none()
                        && c.ready_signals.is_empty()
                        && c.ready_failures.is_empty(),
                    "{} declares status notifications nobody measured",
                    decl.language()
                );
            }
        }
    }

    /// A rust row an earlier release wrote — with or without root markers —
    /// is unedited, so a re-seed moves it to the shipped body; the same row
    /// with one member changed is the user's and stays as it is.
    #[tokio::test]
    async fn an_unedited_earlier_rust_row_takes_the_status_declaration() {
        let earlier = |markers: Option<Vec<String>>| {
            LspDeclaration::new(
                "rust",
                vec![LspCandidate {
                    install_hint: Some("rustup component add rust-analyzer".into()),
                    ..LspCandidate::new("rust-analyzer", vec![])
                }],
                markers,
            )
            .expect("valid")
        };
        let shipped = || async {
            let db = SettingsDb::open_in_memory().await.expect("open");
            db.seed_default_lsp_servers().await.expect("seed");
            db.lsp_declaration("rust").await.expect("rust")
        };
        let shipped = shipped().await;
        for markers in [
            Some(vec!["Cargo.toml".into(), "rust-project.json".into()]),
            None,
        ] {
            let db = SettingsDb::open_in_memory().await.expect("open");
            db.lsp_declare(&earlier(markers.clone()))
                .await
                .expect("earlier row");
            let report = db.seed_default_lsp_servers().await.expect("seed");
            assert_eq!(report.updated, ["rust"], "{markers:?}");
            assert_eq!(db.lsp_declaration("rust").await.expect("rust"), shipped);

            let db = SettingsDb::open_in_memory().await.expect("open");
            let mut edited = earlier(markers.clone());
            edited.candidates[0].args = vec!["--log-file".into()];
            db.lsp_declare(&edited).await.expect("edited row");
            let report = db.seed_default_lsp_servers().await.expect("seed");
            assert_eq!(report.edited_kept, ["rust"], "{markers:?}");
            assert_eq!(db.lsp_declaration("rust").await.expect("rust"), edited);
        }
    }

    /// The status declaration round-trips through the store on the primary AND
    /// on a fallback, and `lsp_set` — a different server — clears it.
    #[tokio::test]
    async fn status_notifications_round_trip_and_reset_with_the_server() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let candidate = |command: &str| LspCandidate {
            experimental_capabilities: Some(serde_json::json!({"statusNotification": 1})),
            ready_signals: vec![LspReadySignal {
                method: "x/status".into(),
                when: serde_json::json!({"state": "idle"}),
            }],
            ready_failures: vec![LspReadyFailure {
                method: "x/status".into(),
                when: serde_json::json!({"state": "dead"}),
                message_pointer: None,
            }],
            ..LspCandidate::new(command, vec![])
        };
        let decl = LspDeclaration::new("zig", vec![candidate("zls"), candidate("zls-old")], None)
            .expect("valid");
        db.lsp_declare(&decl).await.expect("declare");
        assert_eq!(db.lsp_declaration("zig").await.expect("read"), decl);
        db.lsp_set(&LspServer {
            language: "zig".into(),
            command: "other".into(),
            args: vec![],
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("set");
        assert_eq!(
            db.lsp_declaration("zig").await.expect("read").candidates(),
            [LspCandidate::new("other", vec![])]
        );
    }

    /// A removed shipped server stays removed across a reopen and re-seed:
    /// `lsp_remove` reporting success is never silently undone.
    #[tokio::test]
    async fn removed_server_stays_gone_after_reopen_and_reseed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = SettingsDb::open(&path).await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        assert!(db.lsp_remove("rust").await.expect("rm"));
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(
            db.seed_default_lsp_servers()
                .await
                .expect("re-seed")
                .written(),
            0
        );
        assert!(matches!(
            db.lsp_get("rust").await,
            Err(SettingsError::LspNotRegistered { .. })
        ));
    }

    /// A reset row follows the NEXT release too: the reset records the shipped hash, so a
    /// changed shipped body replaces it instead of reading it as the user's edit.
    #[tokio::test]
    async fn a_reset_row_moves_with_the_next_release() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lsp_set(&LspServer {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec![],
            root_markers: Some(vec!["Cargo.toml".into(), "Cargo.lock".into()]),
            install_hint: None,
        })
        .await
        .expect("a row from before any seed");
        let kept = db.seed_default_lsp_servers().await.expect("seed");
        assert_eq!(kept.edited_kept, ["rust"]);

        db.lsp_reset_to_shipped("rust").await.expect("reset");
        let next: Vec<ShippedLsp> = seed_declarations()
            .expect("seed")
            .into_iter()
            .map(|mut s| {
                if s.decl.language() == "rust" {
                    s.decl.candidates[0].args = vec!["--next-release".into()];
                }
                s
            })
            .collect();
        let report = db
            .seed_lsp_servers_from(next, Vec::new())
            .await
            .expect("next release");
        assert_eq!(report.updated, ["rust"], "{report:?}");
        assert!(report.edited_kept.is_empty(), "{report:?}");
    }

    /// A language a newer seed adds is inserted on upgrade; one removed under
    /// the older seed stays removed.
    #[tokio::test]
    async fn new_seed_server_appears_on_upgrade() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let older: Vec<ShippedLsp> = seed_declarations()
            .expect("seed")
            .into_iter()
            .filter(|s| s.decl.language() != "go")
            .collect();
        db.seed_lsp_servers_from(older, Vec::new())
            .await
            .expect("older seed");
        assert!(db.lsp_remove("rust").await.expect("rm"));
        let report = db.seed_default_lsp_servers().await.expect("upgrade");
        assert_eq!(report.inserted, ["go"]);
        assert_eq!(report.written(), 1);
        assert_eq!(db.lsp_get("go").await.expect("go").command, "gopls");
        assert!(matches!(
            db.lsp_get("rust").await,
            Err(SettingsError::LspNotRegistered { .. })
        ));
    }

    /// The Ruby declaration an earlier release shipped.
    const EARLIER_RUBY: &str = r#"[{"language": "ruby", "candidates": [
        {"command": "ruby-lsp", "args": [], "install_hint": "gem install ruby-lsp"}]}]"#;

    /// This release's shipped servers plus the Ruby one an earlier release wrote.
    fn release_that_shipped_ruby() -> Vec<ShippedLsp> {
        let mut seed = seed_declarations().expect("seed");
        seed.extend(parse_seed(EARLIER_RUBY).expect("earlier ruby").0);
        seed
    }

    fn not_registered(result: Result<LspDeclaration, SettingsError>) -> bool {
        matches!(result, Err(SettingsError::LspNotRegistered { .. }))
    }

    /// An install still holding the withdrawn Ruby row as it was seeded loses
    /// it, so its Ruby ingest refuses as undeclared instead of starting a
    /// server that cannot serve; the next seed then has nothing left to do.
    #[tokio::test]
    async fn an_unedited_withdrawn_server_is_removed_on_upgrade() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_lsp_servers_from(release_that_shipped_ruby(), Vec::new())
            .await
            .expect("earlier release");
        assert_eq!(
            db.lsp_get("ruby").await.expect("precondition").command,
            "ruby-lsp"
        );

        let report = db.seed_default_lsp_servers().await.expect("upgrade");
        assert_eq!(report.withdrawn, ["ruby"], "{report:?}");
        assert_eq!(report.written(), 1, "{report:?}");
        assert!(not_registered(db.lsp_declaration("ruby").await));

        let again = db.seed_default_lsp_servers().await.expect("re-seed");
        assert_eq!(again, ShippedSeedReport::default());
    }

    /// A row written before any seed record existed is still known unedited by
    /// the earlier release's body, and is removed the same way.
    #[tokio::test]
    async fn a_withdrawn_row_older_than_the_seed_record_is_removed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lsp_set(&LspServer {
            language: "ruby".into(),
            command: "ruby-lsp".into(),
            args: vec![],
            root_markers: None,
            install_hint: Some("gem install ruby-lsp".into()),
        })
        .await
        .expect("a row from before any seed");
        let report = db.seed_default_lsp_servers().await.expect("seed");
        assert_eq!(report.withdrawn, ["ruby"], "{report:?}");
        assert!(not_registered(db.lsp_declaration("ruby").await));
    }

    /// A server the user declared for a withdrawn language is their
    /// declaration: the seed neither removes it nor reports it.
    #[tokio::test]
    async fn a_server_the_user_declared_for_a_withdrawn_language_stays() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_lsp_servers_from(release_that_shipped_ruby(), Vec::new())
            .await
            .expect("earlier release");
        db.lsp_set(&LspServer {
            language: "ruby".into(),
            command: "their-ruby-server".into(),
            args: vec!["--stdio".into()],
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("the user's own server");

        let report = db.seed_default_lsp_servers().await.expect("upgrade");
        assert!(report.withdrawn.is_empty(), "{report:?}");
        assert!(report.edited_kept.is_empty(), "{report:?}");
        assert_eq!(
            db.lsp_get("ruby").await.expect("kept").command,
            "their-ruby-server"
        );
    }

    /// Withdrawing forgets the key was seeded, so a later release that ships
    /// the language again inserts it rather than reading it as the user's
    /// removal.
    #[tokio::test]
    async fn a_withdrawn_language_shipped_again_is_inserted() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_lsp_servers_from(release_that_shipped_ruby(), Vec::new())
            .await
            .expect("earlier release");
        db.seed_default_lsp_servers().await.expect("withdraw");

        let report = db
            .seed_lsp_servers_from(release_that_shipped_ruby(), Vec::new())
            .await
            .expect("a release shipping ruby again");
        assert_eq!(report.inserted, ["ruby"], "{report:?}");
    }

    /// A withdrawal that declares a server, gives no reason, names no earlier
    /// body, or collides with a shipped entry is a malformed seed.
    #[test]
    fn a_malformed_withdrawal_is_refused() {
        let earlier = r#"[{"candidates": [{"command": "old-ls", "args": []}]}]"#;
        for (seed, says) in [
            (
                format!(
                    r#"[{{"language": "zig", "withdrawn": "why",
                        "candidates": [{{"command": "zls", "args": []}}],
                        "previously_shipped": {earlier}}}]"#
                ),
                "declares a server",
            ),
            (
                format!(
                    r#"[{{"language": "zig", "withdrawn": " ",
                        "previously_shipped": {earlier}}}]"#
                ),
                "no reason",
            ),
            (
                r#"[{"language": "zig", "withdrawn": "why"}]"#.to_owned(),
                "names no body",
            ),
            (
                format!(
                    r#"[{{"language": "zig", "candidates": [{{"command": "zls", "args": []}}]}},
                        {{"language": "zig", "withdrawn": "why",
                          "previously_shipped": {earlier}}}]"#
                ),
                "both shipped and withdrawn",
            ),
        ] {
            let Err(SettingsError::CorruptRow(message)) = parse_seed(&seed) else {
                panic!("accepted a malformed withdrawal: {seed}");
            };
            assert!(message.contains(says), "{message}");
        }
    }

    /// The listed record carries the seeded install hint.
    #[tokio::test]
    async fn listed_server_carries_install_hint() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        for server in db.lsp_list(None).await.expect("list").items {
            assert!(
                server
                    .install_hint
                    .as_deref()
                    .is_some_and(|h| !h.is_empty()),
                "{} lists no install hint",
                server.language
            );
        }
    }

    /// The primary-candidate view reads a seeded row; `lsp_set` replaces the
    /// whole declaration, clearing the hint and fallbacks it no longer owns.
    #[tokio::test]
    async fn lsp_set_over_a_declaration_clears_hint_and_fallbacks() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_servers().await.expect("seed");
        assert_eq!(
            db.lsp_get("python").await.expect("get").command,
            "basedpyright-langserver"
        );
        db.lsp_set(&LspServer {
            language: "python".into(),
            command: "pylsp".into(),
            args: vec![],
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("set");
        let decl = db.lsp_declaration("python").await.expect("decl");
        assert_eq!(decl.candidates(), [LspCandidate::new("pylsp", vec![])]);
    }

    /// A declaration no server could launch from is refused at construction.
    #[test]
    fn invalid_declarations_are_refused() {
        let c = |cmd: &str, hint: Option<&str>| LspCandidate {
            install_hint: hint.map(Into::into),
            ..LspCandidate::new(cmd, vec![])
        };
        assert_eq!(
            LspDeclaration::new("", vec![c("x", None)], None),
            Err(InvalidLspDeclaration::EmptyLanguage)
        );
        assert_eq!(
            LspDeclaration::new("Go", vec![], None),
            Err(InvalidLspDeclaration::NoCandidates {
                language: "go".into()
            })
        );
        assert_eq!(
            LspDeclaration::new("go", vec![c("gopls", None), c("", None)], None),
            Err(InvalidLspDeclaration::EmptyCommand {
                language: "go".into(),
                position: 1
            })
        );
        assert_eq!(
            LspDeclaration::new("go", vec![c("gopls", Some(""))], None),
            Err(InvalidLspDeclaration::EmptyInstallHint {
                language: "go".into(),
                position: 0
            })
        );
        let signal = LspCandidate {
            ready_signals: vec![LspReadySignal {
                method: String::new(),
                when: serde_json::json!({}),
            }],
            ..c("gopls", None)
        };
        assert_eq!(
            LspDeclaration::new("go", vec![c("gopls", None), signal], None),
            Err(InvalidLspDeclaration::EmptyStatusMethod {
                language: "go".into(),
                position: 1
            })
        );
        let failure = |method: &str, pointer: &str| LspCandidate {
            ready_failures: vec![LspReadyFailure {
                method: method.into(),
                when: serde_json::json!({}),
                message_pointer: Some(pointer.into()),
            }],
            ..c("gopls", None)
        };
        assert_eq!(
            LspDeclaration::new("go", vec![failure("", "/m")], None),
            Err(InvalidLspDeclaration::EmptyStatusMethod {
                language: "go".into(),
                position: 0
            })
        );
        assert_eq!(
            LspDeclaration::new("go", vec![failure("s", "message")], None),
            Err(InvalidLspDeclaration::InvalidMessagePointer {
                language: "go".into(),
                position: 0,
                pointer: "message".into()
            })
        );
        for pointer in ["", "/message"] {
            assert!(LspDeclaration::new("go", vec![failure("s", pointer)], None).is_ok());
        }
    }

    /// A stored row with an empty command reads as a corrupt row, never as a
    /// launchable declaration.
    #[tokio::test]
    async fn empty_command_row_reads_as_corrupt() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.conn()
            .execute(
                "INSERT INTO lsp_servers (language, command, args, root_markers, updated_at)
                 VALUES ('go', '', '[]', NULL, 'now')",
                (),
            )
            .await
            .expect("raw insert");
        assert!(matches!(
            db.lsp_declaration("go").await,
            Err(SettingsError::CorruptRow(_))
        ));
    }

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
            install_hint: Some("rustup component add rust-analyzer".into()),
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
            install_hint: None,
        };
        let empty = LspServer {
            language: "py".into(),
            command: "pyright-langserver".into(),
            args: vec!["--stdio".into()],
            root_markers: Some(vec![]),
            install_hint: None,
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
            install_hint: None,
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
            install_hint: None,
        })
        .await
        .expect("s1");
        db.lsp_set(&LspServer {
            language: "rust".into(),
            command: "ra-fork".into(),
            args: vec!["-v".into()],
            root_markers: Some(vec!["Cargo.toml".into()]),
            install_hint: None,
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
            install_hint: None,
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
                install_hint: None,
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
                install_hint: None,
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
