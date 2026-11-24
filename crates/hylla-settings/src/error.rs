//! Typed errors for `settings.db` operations.
//!
//! `thiserror`-derived, library-grade (no `anyhow`): callers branch on the
//! variant, never string-match. Driver/JSON/time failures wrap their source;
//! domain failures (`PromptNotFound`, `UnsupportedSchemaVersion`,
//! `InvalidTimeout`, `CorruptRow`) carry the context needed to act.

use std::fmt;

use thiserror::Error;

/// The storage driver's own failure, sealed.
///
/// Naming the driver's error type in a public variant would put it in the
/// contract of every crate that matches on [`SettingsError`] — the engine would
/// then be unswappable without a rewrite, not a swap. Mirrors
/// `hylla_storage::StorageError::Backend`, which the corpus port already seals
/// this way. The cause stays reachable through [`std::error::Error::source`],
/// so a failure is no harder to diagnose.
#[derive(Debug)]
pub struct BackendError(crate::db::Error);

impl BackendError {
    pub(crate) fn new(source: impl Into<crate::db::Error>) -> Self {
        Self(source.into())
    }

    /// SQLite's own result code for this failure, for the in-crate classifiers
    /// ([`crate::retry`]); `None` when the failure carries none.
    pub(crate) fn code(&self) -> Option<SqliteCode> {
        SqliteCode::of(&self.0)
    }
}

/// SQLite's result code for a failed call: the extended code and the primary
/// family it belongs to.
///
/// Every classifier in this crate branches on this pair, never on the driver's
/// error type, so [`SqliteCode::of`] is the only line that changes when the
/// driver does. Both halves are kept because the busy/locked classifier reads
/// the family (`SQLITE_BUSY_SNAPSHOT` is still busy) while a constraint check
/// may need the exact kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SqliteCode {
    /// The low byte of the extended code: `SQLITE_BUSY`, `SQLITE_CONSTRAINT`, …
    pub(crate) primary: i32,
    /// The full code as SQLite reported it, e.g. `SQLITE_BUSY_RECOVERY` (261).
    pub(crate) extended: i32,
}

impl SqliteCode {
    /// Splits an extended code. A negative value is not an SQLite result, so
    /// it has no code.
    pub(crate) fn from_extended(extended: i32) -> Option<Self> {
        (extended >= 0).then_some(Self {
            primary: extended & 0xff,
            extended,
        })
    }

    /// The code SQLite attached to `error`, if any.
    ///
    /// A statement SQLite refuses to compile arrives as its own driver variant,
    /// which the driver's code accessors skip, so both are read here.
    pub(crate) fn of(error: &crate::db::Error) -> Option<Self> {
        match error {
            crate::db::Error::Driver(
                rusqlite::Error::SqliteFailure(code, _)
                | rusqlite::Error::SqlInputError { error: code, .. },
            ) => Self::from_extended(code.extended_code),
            _ => None,
        }
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl std::error::Error for BackendError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

/// Seals a driver result at the `?` that would otherwise widen
/// [`SettingsError`]'s contract to the driver's error type.
///
/// Spelled at every site rather than left to a `From` blanket over the
/// driver's error: that blanket is itself the leak, since an impl naming the
/// driver's type is public however private the field it feeds.
pub(crate) trait SealDriverError<T> {
    fn seal(self) -> Result<T, SettingsError>;
}

/// A statement that took its own turn.
impl<T> SealDriverError<T> for Result<T, crate::db::Error> {
    fn seal(self) -> Result<T, SettingsError> {
        self.map_err(SettingsError::from_fault)
    }
}

impl SettingsError {
    pub(crate) fn from_fault(source: crate::db::Error) -> Self {
        match source {
            crate::db::Error::Admission(source) => Self::from(source),
            source => Self::Backend(BackendError::new(source)),
        }
    }
}

/// A statement run inside a turn, on the driver's own connection.
impl<T> SealDriverError<T> for Result<T, rusqlite::Error> {
    fn seal(self) -> Result<T, SettingsError> {
        self.map_err(|source| SettingsError::Backend(BackendError::new(source)))
    }
}

/// `?` ergonomics for this crate's OWN unit tests, which drive the driver
/// directly to build corrupt fixtures and to hold real locks.
///
/// Gated so it cannot exist in a shipped build: an ungated impl would be public
/// API naming the driver's error type, which is the whole defect. The lib target
/// compiles without `cfg(test)`, so a production site that forgot [`seal`] still
/// fails to build.
///
/// [`seal`]: SealDriverError::seal
#[cfg(test)]
impl From<crate::db::Error> for SettingsError {
    fn from(source: crate::db::Error) -> Self {
        Self::from_fault(source)
    }
}

/// As the impl above, for a test that runs the driver's own connection.
#[cfg(test)]
impl From<rusqlite::Error> for SettingsError {
    fn from(source: rusqlite::Error) -> Self {
        Self::Backend(BackendError::new(source))
    }
}

/// Everything a `settings.db` repo call can fail with.
#[derive(Debug, Error)]
pub enum SettingsError {
    /// The explicit data root refused the operation before SQLite ran.
    #[error("root admission refused: {0}")]
    Admission(#[from] hylla_sqlite::admission::AdmissionError),

    /// `prompt_get(group, node_type, action)` found no row. There is
    /// deliberately NO generic fallback template ("missing type =
    /// fail-loud"), so a miss is a hard, typed error carrying the exact lookup
    /// key — never a silently-substituted default the caller could mistake for
    /// a real hit.
    ///
    /// The group is carried, not assumed: a caller reading a fixed spelling out
    /// of this error could not tell WHICH group's registry it missed, and the
    /// group is the axis the whole key exists to separate.
    #[error(
        "no prompt template registered for prompt_group={prompt_group:?} node_type={node_type:?} action={action:?}"
    )]
    PromptNotFound {
        /// The group the lookup actually used — a [`crate::ProfileName`], so no
        /// surface can report a raw string the registry never keyed on.
        prompt_group: crate::ProfileName,
        /// The node type half of the missing key.
        node_type: String,
        /// The action half of the missing key.
        action: String,
    },

    /// The opened database's `PRAGMA user_version` is newer than this build
    /// knows how to read. Refusing loudly (rather than reading a v(N+1) file
    /// through v(N) code) prevents silent misinterpretation of columns a
    /// future migration added or reshaped.
    #[error(
        "This settings file is from a newer Hylla. Update Hylla to open it. \
         (settings.db schema version {found}; this Hylla reads up to {supported})"
    )]
    UnsupportedSchemaVersion {
        /// The `user_version` actually found in the file.
        found: i64,
        /// The highest version this build's migrations produce.
        supported: i64,
    },

    /// A harness profile carried `timeout_ms == 0`. Rejected before any write
    /// (fail-loud, ahead of the DB `CHECK(timeout_ms > 0)`) so the typed API
    /// never lets a zero-timeout — which would mean "run forever / never time
    /// out" — reach storage.
    #[error("harness profile {name:?} has timeout_ms=0 (must be > 0)")]
    InvalidTimeout {
        /// The offending profile's name (v11 PK).
        name: String,
    },

    /// A row read back from storage could not be reconstructed into a valid
    /// domain value (unparseable timestamp, unknown enum discriminant, JSON
    /// column that failed to reconstruct). This crate is the sole writer of
    /// every such column, so this signals real corruption — surfaced loudly,
    /// never coerced to a default.
    #[error("stored row failed to reconstruct a valid value: {0}")]
    CorruptRow(String),

    /// A setting a request would change is not what it was when the request
    /// was made, so the person's yes was to something else. Nothing of the
    /// request was applied.
    #[error(
        "{setting} changed after this request was made, so nothing was applied. Ask again, so the person sees what it is now."
    )]
    ChangeStale {
        /// The setting, as the request shows it.
        setting: String,
    },

    /// A settings request takes one decision, and it has one.
    #[error("this settings request was already {decision}; nothing more was done")]
    RequestDecided {
        /// The request: the question that asks it.
        request: String,
        /// `approved` or `denied`.
        decision: String,
    },

    /// A settings request names a table or column `settings.db` does not
    /// have, or carries a row no write could have made. Nothing was applied.
    #[error("this settings request cannot be applied: {0}")]
    ChangeSetRefused(String),

    /// A node-type declaration left a half blank. Every half becomes part of a
    /// prompt coordinate, so a blank one files a template under a key no lookup
    /// can spell — refused at the write rather than read back as a live route.
    #[error("node type {raw:?} declares a blank {part}")]
    BlankNodeTypeDeclaration {
        /// The raw ingest kind the declaration is keyed on.
        raw: String,
        /// Which half was blank.
        part: &'static str,
    },

    /// A prompt body renders to nothing an agent could act on. Refused at the
    /// write under the rule the resolver reads by, so an operator learns at the
    /// edit rather than at the ingest that consumes it.
    #[error("prompt profile {prompt_group:?} holds an empty template for {node_type}/{action}")]
    BlankPromptTemplate {
        /// Group half of the key the write targeted.
        prompt_group: String,
        /// Node type half of the key.
        node_type: String,
        /// Action half of the key.
        action: String,
    },

    /// A prompt body's fence does not enclose its content slot, so the render
    /// path refuses it. Refused at the write under that same rule: the
    /// arrangement is the editor's to fix, and no corpus text can move a marker.
    #[error(
        "prompt profile {prompt_group:?} holds an unservable template for {node_type}/{action}: {source}"
    )]
    UnservablePromptTemplate {
        /// Group half of the key the write targeted.
        prompt_group: String,
        /// Node type half of the key.
        node_type: String,
        /// Action half of the key.
        action: String,
        /// The arrangement fault, naming the offending slot occurrence. Boxed
        /// because an unboxed one widens every `Result` in this crate.
        #[source]
        source: Box<hylla_llm::prompts::PromptError>,
    },

    /// A body written into a component that does not exist: no stored row and
    /// no shipped component under that name. Refused so a body never lands in
    /// a component nobody created, which no listing of components shows.
    #[error(
        "no prompt component named {:?}; create it, with a description, before writing a body into it",
        prompt_group.as_str()
    )]
    UnknownPromptGroup {
        /// The component the write targeted.
        prompt_group: crate::ProfileName,
    },

    /// A body that would give a stored profile two bodies for one kind and
    /// action: another component that profile names already
    /// holds one. Refused before the write, naming each profile and the
    /// components that would both answer.
    #[error(
        "{}",
        crate::prompt_profile::clash_message(prompt_group, node_type, action, clashes)
    )]
    PromptBodyOverlap {
        /// The component the write targeted.
        prompt_group: String,
        /// Node type half of the key.
        node_type: String,
        /// Action half of the key.
        action: String,
        /// Every profile the write would break, ordered by name.
        clashes: Vec<crate::prompt_profile::ProfileClash>,
    },

    /// A trust API call was handed a RELATIVE path. Trust decisions gate
    /// filesystem access and MUST be anchored to an unambiguous absolute
    /// location — a relative path would silently resolve against whatever `cwd`
    /// an agent happened to have, defeating the gate. Rejected fail-loud before
    /// any store/lookup (WAVE2 T1), never coerced against `cwd`.
    #[error("trust path must be absolute, got relative path {path:?}")]
    RelativeTrustPath {
        /// The offending relative path as supplied by the caller.
        path: String,
    },

    /// An artifact-root write was handed a RELATIVE checkout path. The root is
    /// what a root-relative path id resolves against, so a relative one would
    /// resolve against whatever `cwd` the reader happened to have — the same
    /// defect one layer down. Rejected fail-loud before the row is stored.
    #[error("artifact root must be absolute, got relative path {root:?}")]
    RelativeArtifactRoot {
        /// The offending relative root as supplied by the caller.
        root: String,
    },

    /// `trust_set` was asked to persist [`crate::TrustDecision::Unknown`].
    /// `Unknown` is the ABSENCE of a decision (no matching prefix) — it exists
    /// only as a `trust_check` result and can never be stored, else a headless
    /// agent could "record" non-consent as a real row. Rejected fail-loud.
    #[error("cannot store TrustDecision::Unknown for path {path:?} (only Trusted/Denied persist)")]
    UnknownTrustDecision {
        /// The path the caller tried to store an `Unknown` decision for.
        path: String,
    },

    /// A `trust_set`/`trust_check` call handed a path that lexically normalizes
    /// to the filesystem ROOT (`/`, `/..`, `/a/..`, …). A root decision would
    /// blanket EVERY path on the machine from one consent row — an absurd blast
    /// radius in either direction — so trusting AND denying root are rejected
    /// symmetrically, fail-loud (falsifier A6). Simpler than a partial
    /// "deny-root-ok" carve-out and closes the accidental-`/` authority hole.
    #[error("trust path {path:?} normalizes to filesystem root — too broad to trust or deny")]
    TrustPathTooBroad {
        /// The offending path, already normalized to root.
        path: String,
    },

    /// An attachments-folder declaration that cannot say where a file goes:
    /// a project or folder that is not an absolute path, or an in-repo folder
    /// that is absolute or climbs out of the repository.
    #[error("attachments folder {field} {value:?} refused: {reason}")]
    InvalidAttachmentFolder {
        /// Which part of the declaration: `project`, `folder` or `in_repo`.
        field: &'static str,
        /// The value as given.
        value: String,
        /// Why it cannot be stored.
        reason: &'static str,
    },

    /// A default-recipients declaration that would send an item to no one, or
    /// to a name a reader could not tell apart from another.
    #[error("board recipients refused: {reason}")]
    InvalidBoardRecipients {
        /// What is wrong, naming the refused name when there is one.
        reason: String,
    },

    /// An alias or a session name that would leave one name meaning two
    /// sessions, or a name a reader could not tell apart from another.
    #[error("board names refused: {reason}")]
    InvalidBoardNames {
        /// What is wrong, naming the refused name.
        reason: String,
    },

    /// An alias change that would alter what a held name means: a running
    /// serve or an agent Hylla started holds the name. Nothing was written.
    #[error(
        "aliases refused: {name:?} is held by {by}, so what it means cannot change while it is \
         held. Nothing was written"
    )]
    BoardNameHeld {
        /// The held name the change touches.
        name: String,
        /// Who holds it.
        by: &'static str,
    },

    /// An alias change touching a name whose lock could not be read, so it
    /// is not proven free. Nothing was written.
    #[error(
        "aliases refused: who holds {name:?} could not be read ({reason}). Nothing was written"
    )]
    BoardNameOwnershipUnknown {
        /// The name the change touches.
        name: String,
        /// Why its lock could not be read.
        reason: String,
    },

    /// An alias change that could not hold the board's names still: the
    /// admission lock stayed held, or the row moved while it was checked.
    /// Nothing was written.
    #[error("aliases refused: {reason}. Nothing was written")]
    BoardNamesBusy {
        /// What held it up.
        reason: String,
    },

    /// A recipient-picker window that would list no session, not even one
    /// connected now.
    #[error("how long sessions are listed refused: {reason}")]
    InvalidBoardSessions {
        /// What is wrong.
        reason: &'static str,
    },

    /// A `board.queue` declaration the queue could not act on.
    #[error("board queue declaration refused: {reason}")]
    InvalidBoardQueue {
        /// What is wrong.
        reason: String,
    },

    /// A concept-link thresholds row that is incomplete, names a blank model,
    /// or holds a threshold outside 0 to 1 or a zero budget.
    #[error("concept link thresholds refused: {reason}")]
    InvalidConceptAnalogyPolicy {
        /// What is wrong, naming the field.
        reason: String,
    },

    /// The concept-link thresholds row is no longer the one the writer read,
    /// so writing would replace a change the writer never saw. Its words fit a
    /// set, a clear and a model deleted alike, since all three reach it.
    #[error(
        "concept link thresholds changed since they were read; nothing was written. \
         Read them again, then make the change again"
    )]
    ConceptAnalogyPolicyChanged {
        /// No row is stored now, so a read naming one never matches: one that
        /// read none says `null`.
        none_stored: bool,
    },

    /// A row a read needs is absent, so the read refuses rather than guess
    /// what the user meant.
    #[error(
        "settings `{key}` is not declared, so {what}; restore the shipped one with \
         `hylla settings reset {key}`, or set it in Settings"
    )]
    Undeclared {
        /// The absent row.
        key: &'static str,
        /// What cannot be decided without it.
        what: &'static str,
    },

    /// A `trust_acquire_first_write` CAS could not claim the root for the
    /// requesting artifact (F2 refcounted reserve). `bound = Some(other)` = the
    /// root is TRUSTED but already pinned to a DIFFERENT artifact (a genuine
    /// rival lockout → the MCP gate maps this to a `trust_binding_mismatch`);
    /// `bound = None` = the root is no longer acquirable at all (revoked/denied
    /// out from under us, or its trusted row vanished in the gate->reserve
    /// window) — the caller re-reads the effective decision to report
    /// `Denied` vs `Unknown`. Either way the reserve is refused fail-loud, never
    /// coerced into a pin-less write.
    #[error("trust reserve lost for root {root:?}: requested {requested:?}, bound {bound:?}")]
    TrustReserveLost {
        /// The canonical trusted root the CAS targeted.
        root: String,
        /// The artifact currently pinned to the root, or `None` when the root is
        /// no longer trusted+claimable.
        bound: Option<String>,
        /// The artifact the caller tried to reserve for.
        requested: String,
    },

    /// A `trust_release_write`/`trust_settle_durable` targeted a reservation the
    /// caller does NOT hold (no in-flight ref: the row is unbound, bound to a
    /// different artifact, or already at `reserve_refs = 0`). Fail-loud so a
    /// DOUBLE-settle / double-release surfaces as a bug rather than silently
    /// corrupting the refcount (F2). Best-effort MCP settle paths swallow it
    /// (the leg's own error already propagates); direct API callers see it.
    #[error("trust release for path {path:?} artifact {artifact:?} holds no reservation")]
    TrustReleaseNotHeld {
        /// The canonical root the release targeted.
        path: String,
        /// The artifact the caller claimed to hold a reservation for.
        artifact: String,
    },

    /// `lsp_get(language)` found no registered server. Hylla ships seeded,
    /// editable defaults as ordinary rows and no compiled fallback, so an absent
    /// language — never seeded, or removed by the user — is a hard, typed miss
    /// carrying the exact lookup key; the gate branches on this variant to
    /// refuse/prompt, NEVER substitutes a built-in the caller could mistake for
    /// a real registration.
    #[error("no LSP server registered for language {language:?}")]
    LspNotRegistered {
        /// The language key that had no `lsp_servers` row.
        language: String,
    },

    /// A reset named a row this release ships no default for, so there is
    /// nothing to reset it to.
    #[error(
        "`{id}` has no shipped default to reset to; `hylla settings review` lists settings you \
         can reset"
    )]
    NotShipped {
        /// The `<set>/<key>` the caller named.
        id: String,
    },

    /// A caller tried to persist a [`crate::HarnessProfile`] carrying a
    /// non-empty `env`. Resolved env VALUES are secrets and must never reach
    /// disk (key NAMES persist, values stay in the environment
    /// and are resolved at spawn time only) — the pre-existing plaintext `env`
    /// column was a live defect, so the write is refused fail-loud rather than
    /// silently dropped, which would hide a caller still expecting persistence.
    /// `names` carries ONLY the offending keys' NAMES — never their values —
    /// so the error itself cannot leak what the column would have.
    #[error("harness profile {name:?} cannot persist env values; offending names: {names:?}")]
    EnvValuesNotPersistable {
        /// The offending profile's name (v11 PK).
        name: String,
        /// NAMES of the populated `env` entries. Values deliberately omitted.
        names: Vec<String>,
    },

    /// A caller tried to persist a [`crate::HarnessProfile`] whose
    /// `api_key_env_var` is not a canonical variable NAME. settings.db holds
    /// NAMES only, and length plus character class is the one
    /// signal separating a name from a pasted credential, so the write is
    /// refused before serialization rather than storing a possible secret.
    /// The rejected string is NEVER carried here — it may BE the secret. That
    /// covers `name`: one caller declares both fields, so the label is minted
    /// through [`SettingsError::api_key_refusal_label`] rather than copied.
    /// Boxed: `SettingsError` is the `Err` of every fallible call in this crate,
    /// so an inline `ConfigError` would widen every `Result` in the crate and its
    /// dependents.
    #[error("harness profile {name:?} declares an invalid api_key_env_var: {source}")]
    InvalidApiKeyEnvVar {
        /// The offending profile's name (v11 PK), or the redaction
        /// [`SettingsError::api_key_refusal_label`] substitutes for it.
        name: String,
        /// The shared validator's refusal, naming the declaration only.
        #[source]
        source: Box<hylla_config::ConfigError>,
    },

    /// A schema migration found an `api_key_env_var` already stored in
    /// `harness_profiles` that is not a canonical variable NAME. The write
    /// doors validate every NEW declaration, so such a row predates them and may
    /// BE a pasted credential; carrying it into the rebuilt table would launder
    /// a secret forward unexamined. The whole migration aborts with ZERO
    /// mutation instead — a silent drop, blank, or quarantine would repair a
    /// credential leak without telling the operator it happened.
    /// The rejected string is NEVER carried here — it may BE the secret. That
    /// covers `name`: one paste can populate the row's PK and its
    /// `api_key_env_var` alike, so the label is minted through
    /// [`SettingsError::api_key_refusal_label`] rather than copied.
    /// Boxed for the same reason as [`SettingsError::InvalidApiKeyEnvVar`].
    #[error(
        "settings.db migration refused: harness_profiles row {name:?} holds an invalid api_key_env_var: {source}"
    )]
    StoredApiKeyEnvVarInvalid {
        /// The offending row's `prefix` (v10 PK), or the redaction
        /// [`SettingsError::api_key_refusal_label`] substitutes for it.
        name: String,
        /// The shared validator's refusal, naming the row only.
        #[source]
        source: Box<hylla_config::ConfigError>,
    },

    /// `PRAGMA secure_delete=ON` was issued but read back as something other
    /// than `1`. The pragma is per-connection and OFF by default (probed,
    /// `docs/evidence/D2A_V10_MECHANISM.txt` at commit 54510fe6e:
    /// `secure_delete_default=0`, and
    /// the pragma IS honoured today), so every downstream claim that dropped
    /// secret bytes were actually zeroed rests on it. An engine that
    /// silently ignored the pragma would make those erase claims vacuous;
    /// asserting the read-back turns that into a detectable, typed failure.
    #[error("PRAGMA secure_delete read back as {observed} (expected 1); byte erasure unavailable")]
    SecureDeleteUnavailable {
        /// The value the connection actually reported for `secure_delete`.
        observed: i64,
    },

    /// `PRAGMA foreign_keys=ON` was issued but read back as something other
    /// than `1`. The pragma is per-connection and silently a NO-OP inside an
    /// open transaction, so a connection can hold references nothing enforces
    /// while every write still succeeds. `agent_routes.profile_name` -> `harness_profiles`
    /// is the live case: unenforced, a route names a profile that does not
    /// exist and the assembly path resolves nothing at spawn time. Declaring it
    /// at open rather than inheriting the driver default turns a future default
    /// flip into a typed failure instead of silent dangling state (the read-back
    /// is locked by `enable_foreign_keys_refuses_when_the_pragma_cannot_take`).
    #[error(
        "PRAGMA foreign_keys read back as {observed} (expected 1); referential enforcement unavailable"
    )]
    ForeignKeysUnavailable {
        /// The value the connection actually reported for `foreign_keys`.
        observed: i64,
    },

    /// `PRAGMA journal_mode=WAL` answered another mode. Without WAL a settings
    /// commit holds every reader until it ends, so a board read on any surface
    /// would stall behind a write; the open refuses rather than run that way.
    #[error(
        "PRAGMA journal_mode=WAL answered {observed:?}; settings.db cannot keep reads from waiting on writes"
    )]
    WriteAheadLogUnavailable {
        /// The journal mode the connection reported instead.
        observed: String,
    },

    /// `routes_set` was handed an `agent_type` that is empty or is not identical
    /// to its [`str::trim`]ed form. The key IS the lookup identity, so a padded
    /// declaration mints a second row nobody can resolve by the name they wrote
    /// — refused before any statement executes rather than stored and silently
    /// unreachable (locked by `routes_set_refuses_a_blank_or_padded_agent_type`).
    /// Case and Unicode form are deliberately NOT folded: `trust.rs` folds
    /// because one filesystem location has several spellings, whereas two
    /// differently-spelled `agent_type`s are two DECLARATIONS, and collapsing
    /// them would compile in the vocabulary the hardcode-nothing rule forbids. The offending
    /// string is omitted because it is by construction blank or a padded form of
    /// a name the caller already holds; `reason` carries the rule it broke.
    /// RESIDUAL, declared rather than closed: [`str::trim`] strips Unicode
    /// `White_Space` only, so a key padded with a format character — U+200B,
    /// U+FEFF, U+2060 — is accepted and is then a row nobody resolves by the
    /// name they wrote (locked by
    /// `zero_width_padded_agent_type_persists_as_an_unresolvable_key`).
    /// Refusing every `Cf`/`Zs`/`Zl`/`Zp` char instead needs a Unicode
    /// general-category table this crate does not carry, and the wider rule
    /// would decide which spellings of a DECLARATION exist — the compiled
    /// vocabulary the hardcode-nothing rule forbids.
    #[error("agent_type is not a usable route key: {reason}")]
    InvalidRouteKey {
        /// Which half of the rule the key broke.
        reason: &'static str,
    },

    /// An `agent_routes.upstream_env_names` element is not a canonical variable
    /// NAME. The column holds NAMES so values stay in the environment,
    /// and a VALUE written where a NAME belongs is a secret this
    /// crate would otherwise serialize — so the write is refused before any
    /// statement executes rather than stored and later read back.
    /// The rejected element is NEVER carried: it may BE the secret. `position`
    /// locates it in the declared vector, which the caller still holds, and the
    /// column name is what reaches the shared validator as its declaration
    /// site, so the `source` chain also renders only the column and the rule.
    /// Boxed for the same reason as [`SettingsError::InvalidApiKeyEnvVar`].
    #[error("agent_routes.{column} element {position} is not a variable name: {source}")]
    InvalidRouteEnvName {
        /// The offending element's column.
        column: &'static str,
        /// The offending element's index in the declared vector.
        position: usize,
        /// The shared validator's refusal, naming the column and the rule only.
        #[source]
        source: Box<hylla_config::ConfigError>,
    },

    /// A stored settings row does not read as the declaration its key names.
    /// Refused rather than skipped: skipping it would silently restore the
    /// shipped value the row exists to replace. Boxed for the same reason as
    /// [`SettingsError::InvalidApiKeyEnvVar`].
    #[error("a stored settings row is not a valid declaration: {source}")]
    UnreadableDeclaration {
        /// The declaration's own refusal, naming the row.
        #[source]
        source: Box<hylla_config::ConfigError>,
    },

    /// A declared `agent_routes.effort` is blank or holds whitespace. It reaches the harness as
    /// one `--effort=<level>` token, so either shape would launch at a level nobody named.
    /// Refused at the write so the mistake surfaces where it was made, not at the next run.
    #[error("agent_routes.effort is not a usable level: {reason}")]
    InvalidRouteEffort {
        /// Which half of the rule the level broke.
        reason: &'static str,
    },

    /// A `harness_profiles.env_names` element is not a canonical variable NAME.
    /// Same contract as [`SettingsError::InvalidRouteEnvName`]: the element is
    /// never carried, `position` locates it.
    #[error("harness_profiles.env_names element {position} is not a variable name: {source}")]
    InvalidProfileEnvName {
        /// The offending element's index in the declared vector.
        position: usize,
        /// The shared validator's refusal, naming the column and the rule only.
        #[source]
        source: Box<hylla_config::ConfigError>,
    },

    /// `harness_delete` targeted a profile that `agent_routes` rows still name.
    /// Deleting it would strand every one of those declarations with a referent
    /// the assembly path cannot resolve at spawn time, so the delete is refused
    /// and the caller is told exactly which routes to retire first: a bare
    /// foreign-key failure reaches a caller as [`SettingsError::Backend`], which
    /// it can neither branch on nor act on.
    /// `agent_types` carries the referencing KEYS only. Every other route column
    /// is the user's declaration (`upstream_args` verbatim, `upstream_env_names`,
    /// the sealed policy ref), and a diagnostic is no place to reproduce it.
    #[error("harness profile {name:?} is still named by agent routes {agent_types:?}")]
    ProfileInUse {
        /// The profile the delete targeted (v11 PK).
        name: String,
        /// `agent_routes.agent_type` of every referencing route, ascending.
        agent_types: Vec<String>,
    },

    /// A lagom ceiling or deny set failed the rule every door applies: an
    /// unusable name, a document lagom refuses, an open ceiling, or a floor env
    /// entry that is not a listed switch. Nothing was written.
    #[error("{kind} {name:?} refused: {reason}")]
    InvalidLagomAsset {
        /// Which kind of document.
        kind: crate::LagomAsset,
        /// The name it was to be stored under.
        name: String,
        /// The rule it broke. Names a variable, never an env value.
        reason: String,
    },

    /// A route or an agent type names a ceiling or deny set that no row and no
    /// shipped definition declares, so the spawn could not resolve it.
    #[error(
        "{table}.{column} names {kind} {name:?}, which is not declared; \
         `hylla settings list` shows the declared names"
    )]
    UnknownLagomAsset {
        /// Which kind of document.
        kind: crate::LagomAsset,
        /// The table whose row named it.
        table: &'static str,
        /// The column that named it.
        column: &'static str,
        /// The name that resolved to nothing.
        name: String,
    },

    /// A route names a harness profile that no `harness_profiles` row declares.
    /// The column is a live foreign key, so without this refusal the driver's
    /// constraint failure would reach the caller as an untyped fault for what
    /// is the caller's own input.
    #[error("route names harness profile {profile_name:?}, which is not declared")]
    UnknownRouteProfile {
        /// The profile name the route named.
        profile_name: String,
    },

    /// A route names no harness profile. Every route a write accepts runs
    /// through a harness, so a route without one could not start.
    #[error("route {agent_type:?} names no harness profile; a route needs one")]
    RouteNeedsProfile {
        /// The key of the refused route.
        agent_type: String,
    },

    /// A route declares its own turn limit. Only a route without a harness
    /// profile takes one, and no write accepts such a route yet.
    #[error("route {agent_type:?} declares max_turns, which no route accepts yet")]
    RouteMaxTurnsNotAccepted {
        /// The key of the refused route.
        agent_type: String,
    },

    /// An agent type's name is empty, or is not identical to its trimmed form.
    /// The name is how a person finds the type, so a padded name would be a
    /// second entry nobody finds by the name they wrote.
    #[error("agent type name is not usable: {reason}")]
    InvalidAgentTypeName {
        /// Which half of the rule the name broke.
        reason: &'static str,
    },

    /// Another agent type already has this name.
    #[error("an agent type named {name:?} already exists")]
    AgentTypeNameTaken {
        /// The name the write asked for.
        name: String,
    },

    /// An update named an agent type id that no row has.
    #[error("no agent type has id {id:?}")]
    AgentTypeNotFound {
        /// The id the update named.
        id: String,
    },

    /// An agent type update left out a field. An update replaces the whole
    /// entry, so a left-out field would silently overwrite what is stored.
    #[error("an agent type update must give {field}")]
    AgentTypeFieldRequired {
        /// The field the update left out.
        field: &'static str,
    },

    /// An agent type names a start profile that no `start_profiles` row
    /// holds, so no start line could be built for an agent of that type. An
    /// empty profile names none and is not refused.
    #[error("agent type profile names start profile {name:?}, which does not exist")]
    UnknownStartProfile {
        /// The profile name the type gave.
        name: String,
    },

    /// A reset of a shipped agent type found the row under the shipped id
    /// renamed by the user. The reset would take that name away, so nothing
    /// is written.
    #[error("agent type {id:?} is now named {name:?}; rename it back or remove it, then reset it")]
    AgentTypeRenamed {
        /// The shipped id the row has.
        id: String,
        /// The name the row has now.
        name: String,
    },

    /// A reset of a shipped start component or start profile was refused by the
    /// start rows' own rules: the row is the user's own, a component the profile
    /// names is missing, or the shipped body would break a profile. Nothing is
    /// written. The refusal shows no stored text a key screen matches.
    #[error(transparent)]
    StartRowRefused(Box<crate::StartRowsError>),

    /// A fresh-or-kept value spelled as none of its field's values. The
    /// spelling is left out: it is caller content, and the field and its
    /// values say what to write.
    #[error("{field} must be {allowed}")]
    InvalidFreshOrKept {
        /// The field the value was given for.
        field: &'static str,
        /// The spellings the field takes.
        allowed: &'static str,
    },

    /// An agent type's naming rule does not parse, so no agent of the type
    /// could be named. The rule is left out: the reason names at most the
    /// slot it used.
    #[error("{field} is not usable: {reason}")]
    InvalidNamingRule {
        /// The field the rule was given for.
        field: &'static str,
        /// Why the rule does not parse.
        reason: crate::NamingRuleError,
    },

    /// A declared run's name is empty, or is not identical to its trimmed
    /// form. A padded name would be an entry nobody finds by the name they
    /// wrote.
    #[error("declared run name is not usable: {reason}")]
    InvalidDeclaredRunName {
        /// Which half of the rule the name broke.
        reason: &'static str,
    },

    /// A declared run's argv is empty, or its program is blank, so there is
    /// nothing to run.
    #[error("declared run argv is not usable: {reason}")]
    InvalidDeclaredRunArgv {
        /// What is wrong with it: `empty` or `blank program`.
        reason: &'static str,
    },

    /// Another declared run already has this name.
    #[error("a declared run named {name:?} already exists")]
    DeclaredRunNameTaken {
        /// The name the write asked for.
        name: String,
    },

    /// An update named a declared run id that no row has.
    #[error("no declared run has id {id:?}")]
    DeclaredRunNotFound {
        /// The id the update named.
        id: String,
    },

    /// A new agent's record has a field it cannot store: an empty name or
    /// terminal, a type id no stored type has, or a folder that is not an
    /// absolute path. The value is left out: the field and the reason say
    /// what to give. Nothing was written.
    #[error("agent record {field} is not usable: {reason}")]
    InvalidAgentRecord {
        /// The field at fault.
        field: &'static str,
        /// What is wrong with it.
        reason: &'static str,
    },

    /// A new agent's short id was given before, or an agent that is starting
    /// or living holds its name or its terminal. Nothing was written.
    #[error("agent record {field} {value:?} is already taken")]
    AgentRecordTaken {
        /// The field at fault: `short_id`, `name` or `terminal`.
        field: &'static str,
        /// The value the save asked for.
        value: String,
    },

    /// No agent record has this short id.
    #[error("no agent has short id {short_id:?}")]
    AgentRecordNotFound {
        /// The short id the write named.
        short_id: String,
    },

    /// A write that expects an agent in one state found it in another, so
    /// nothing changed.
    #[error("agent {short_id:?} cannot be {action}: it is {}", found.as_str())]
    AgentStateRefused {
        /// The short id the write named.
        short_id: String,
        /// What the write would have done.
        action: &'static str,
        /// The state the agent is in.
        found: crate::AgentState,
    },

    /// The record a start's proof names does not admit the bind of its board name: it ended,
    /// was marked lost or was removed after the claim read it, holds another name, is of
    /// another type than the proof, or the proof comes from another store. Nothing is bound.
    #[error(
        "agent {short_id} cannot be bound to the board name {name}: it is {found}. \
         Cooperative: this check stops a mistake, not a hostile program of the same Mac user. \
         The full fix is card \
         core-a-trusted-core-process-owns-the-started-agents-board-connection-guard-2026-11-23."
    )]
    StartBindRefused {
        /// The board name the bind would have stored.
        name: String,
        /// The short id the start's proof names.
        short_id: String,
        /// What the record was found to be: `ended`, `lost`, `missing`, `holding another
        /// name`, `of another type` or `from another store`.
        found: &'static str,
    },

    /// A stored agent record holds a state word this build does not know.
    /// The word is left out; the record is never read as ended.
    #[error("agent_records.state holds an unknown value for agent {short_id:?}")]
    UnknownAgentState {
        /// The record's short id.
        short_id: String,
    },

    /// A reset targeted a ceiling or deny set with no shipped default that
    /// routes or agent types still name; removing it would strand them.
    #[error("{kind} {name:?} is still named by agent routes {agent_types:?}")]
    LagomAssetInUse {
        /// Which kind of document.
        kind: crate::LagomAsset,
        /// The name the reset targeted.
        name: String,
        /// `agent_type` of every route naming it, ascending; then
        /// `agent type <name>` for every agent type whose lagom limit names
        /// it, ascending by name.
        agent_types: Vec<String>,
    },

    /// `harness_delete` re-ran its whole attempt the capped number of times and
    /// every run came back racing: the profile was still present, still
    /// unreferenced, and still not removed by the delete. Each individual race
    /// is a rival writing the profile or one of its routes inside the
    /// delete/classify window, which a re-run settles; sustaining it takes such
    /// a rival writing without pause for the whole budget. Contention, not a
    /// state the caller can repair — a later retry is what settles it.
    /// Reported fail-loud with the budget actually spent
    /// rather than collapsed into `Ok(false)`, which would tell the caller a
    /// profile it can still read does not exist.
    #[error("harness profile {name:?} delete raced {attempts} times without settling")]
    DeleteRaceExhausted {
        /// The profile the delete targeted (v11 PK).
        name: String,
        /// Attempts actually spent — the cap, since exhaustion is the only way
        /// here.
        attempts: usize,
    },

    /// One atomic write statement met SQLite's busy/locked family on every one
    /// of `retry::LOCK_RETRY_MAX_ATTEMPTS` runs. SQLite admits one
    /// writer, so a rival connection held the write lock for the whole budget:
    /// contention no caller supplied and none can repair, which a later attempt
    /// settles. Typed rather than the raw driver error so a caller can branch
    /// on "retry me" instead of reading it as a server fault.
    /// `primary_code` is the masked primary result code (5 `SQLITE_BUSY` or 6
    /// `SQLITE_LOCKED`) — the family, never the driver's message, which carries
    /// SQL text.
    #[error("settings.db write stayed locked for {attempts} attempts (SQLite code {primary_code})")]
    LockRetryExhausted {
        /// Attempts actually spent — the cap, since exhaustion is the only way
        /// here.
        attempts: u32,
        /// Masked primary result code of the last refusal: 5 or 6.
        primary_code: i32,
    },

    /// Opening `settings.db` met SQLite's busy/locked family on every attempt of
    /// the DECLARED open budget ([`crate::OpenLockBudget`], resolved from the
    /// `storage.write.*` declaration). Another connection — the CLI, the desktop
    /// app, the MCP server, a devserver — held the database lock throughout.
    /// Distinct from [`SettingsError::LockRetryExhausted`] because the budget
    /// spent is the operator's declaration, not the per-statement cap, and the
    /// operator must be told which knob bounded the wait.
    #[error(
        "settings.db open stayed locked by another connection (SQLite code {primary_code}) \
         through the declared storage.write budget: {attempts} attempts, {waited_ms} ms of backoff"
    )]
    OpenLockContended {
        /// Attempts actually spent — the declared `storage.write.max_attempts`.
        attempts: u32,
        /// Total backoff slept between attempts, in ms.
        waited_ms: u64,
        /// Masked primary result code of the last refusal: 5 or 6.
        primary_code: i32,
    },

    /// A board search declaration that cannot be honoured, such as embeddings
    /// turned on with no model named. Refused before it is written.
    #[error("board search setting refused: {reason}")]
    InvalidBoardSearch {
        /// The field at fault.
        field: &'static str,
        /// What is wrong with it.
        reason: &'static str,
    },

    /// The stored board search setting cannot be read as one, such as a row
    /// an older build or a hand edit wrote. Searches that need it refuse
    /// naming the row until it is declared again.
    #[error(
        "settings.db row `board.search` is not a readable board search setting: {reason}; declare it again"
    )]
    UnreadableBoardSearch {
        /// Why it cannot be read.
        reason: String,
    },

    /// A board declaration refused before anything was written: a blank or
    /// padded name, a colour the board does not offer, a name already taken,
    /// or a column order that is not every column once.
    #[error("board {what} {name:?} refused: {reason}")]
    InvalidBoardDeclaration {
        /// What was declared: `column`, `colour`, `card kind` or `entry label`.
        what: &'static str,
        /// The name as given.
        name: String,
        /// Why it cannot be stored.
        reason: String,
    },

    /// A board change named a column, colour, kind or label the board does
    /// not declare. Lists what it does declare, in the user's own words.
    #[error("the board has no {what} {name:?}; it has: {}", declared.join(", "))]
    UnknownBoardDeclaration {
        /// What was named.
        what: &'static str,
        /// The name as given.
        name: String,
        /// Every name the board declares of that kind.
        declared: Vec<String>,
    },

    /// A declaration something still uses, so removing it would strand that.
    #[error("the board {what} {name:?} is still used by {}; nothing was removed", used_by.join(", "))]
    BoardDeclarationInUse {
        /// What removal was asked for.
        what: &'static str,
        /// Its name.
        name: String,
        /// What still uses it.
        used_by: Vec<String>,
    },

    /// An underlying storage-driver failure (SQL, IO, or a `CHECK`/constraint
    /// violation — e.g. `json_valid` rejecting a malformed `definition`).
    /// Callers cannot branch on it by variant; the payload is [`BackendError`],
    /// opaque so the driver never becomes part of a consumer's own contract.
    #[error("settings.db backend error: {0}")]
    Backend(#[from] BackendError),

    /// A JSON column (`value`, `argv`, `mcp_seed`, `definition`) failed
    /// to (de)serialize.
    #[error("failed to (de)serialize a settings.db JSON column: {0}")]
    Json(#[from] serde_json::Error),
}

impl SettingsError {
    /// Whether this refusal is about a value THE CALLER DECLARED, refused
    /// before anything was written.
    ///
    /// A surface with a fault axis — HTTP status, JSON-RPC error code — owes the
    /// distinction: a blank prompt body or a relative trust path is the
    /// operator's own declaration and their edit to make, and reporting it as a
    /// server fault sends them to file a bug about their own input.
    ///
    /// NARROW BY DESIGN. A lookup MISS (`PromptNotFound`, `LspNotRegistered`), a
    /// CONFLICT (`ProfileInUse`), and every store, schema and contention fault
    /// are all `false`: each is caller-visible in its own way, but none is "the
    /// value you declared is not one we can store", and a surface that wants to
    /// branch on those wants a different question.
    ///
    /// EXHAUSTIVE, with no wildcard: a new variant must be classified here
    /// before it compiles, which is the only way a refusal inventory stays
    /// complete.
    #[must_use]
    pub fn is_declaration_refusal(&self) -> bool {
        match self {
            Self::InvalidTimeout { .. }
            | Self::BlankNodeTypeDeclaration { .. }
            | Self::BlankPromptTemplate { .. }
            | Self::UnservablePromptTemplate { .. }
            | Self::UnknownPromptGroup { .. }
            | Self::PromptBodyOverlap { .. }
            | Self::RelativeTrustPath { .. }
            | Self::RelativeArtifactRoot { .. }
            | Self::UnknownTrustDecision { .. }
            | Self::TrustPathTooBroad { .. }
            | Self::InvalidAttachmentFolder { .. }
            | Self::InvalidBoardRecipients { .. }
            | Self::InvalidBoardNames { .. }
            | Self::InvalidBoardSessions { .. }
            | Self::InvalidBoardQueue { .. }
            | Self::InvalidConceptAnalogyPolicy { .. }
            | Self::EnvValuesNotPersistable { .. }
            | Self::InvalidApiKeyEnvVar { .. }
            | Self::InvalidRouteKey { .. }
            | Self::InvalidRouteEnvName { .. }
            | Self::InvalidRouteEffort { .. }
            | Self::InvalidProfileEnvName { .. }
            | Self::InvalidLagomAsset { .. }
            | Self::UnknownLagomAsset { .. }
            | Self::UnknownRouteProfile { .. }
            | Self::RouteNeedsProfile { .. }
            | Self::RouteMaxTurnsNotAccepted { .. }
            | Self::InvalidAgentTypeName { .. }
            | Self::AgentTypeNameTaken { .. }
            | Self::AgentTypeFieldRequired { .. }
            | Self::UnknownStartProfile { .. }
            | Self::InvalidFreshOrKept { .. }
            | Self::InvalidNamingRule { .. }
            | Self::InvalidDeclaredRunName { .. }
            | Self::InvalidDeclaredRunArgv { .. }
            | Self::DeclaredRunNameTaken { .. }
            | Self::InvalidAgentRecord { .. }
            | Self::AgentRecordTaken { .. }
            | Self::InvalidBoardSearch { .. }
            | Self::InvalidBoardDeclaration { .. } => true,
            // A miss, as `PromptNotFound` is.
            Self::AgentTypeNotFound { .. }
            | Self::DeclaredRunNotFound { .. }
            | Self::AgentRecordNotFound { .. }
            | Self::LagomAssetInUse { .. }
            | Self::UnknownBoardDeclaration { .. }
            | Self::BoardDeclarationInUse { .. }
            | Self::PromptNotFound { .. }
            | Self::UnsupportedSchemaVersion { .. }
            | Self::CorruptRow(_)
            // The person's decision, not a value the caller declared.
            | Self::ChangeStale { .. }
            | Self::RequestDecided { .. }
            | Self::ChangeSetRefused(_)
            // A STORED row, refused on read: no write of the caller's caused it.
            | Self::UnreadableBoardSearch { .. }
            | Self::UnknownAgentState { .. }
            | Self::Undeclared { .. }
            | Self::TrustReserveLost { .. }
            | Self::TrustReleaseNotHeld { .. }
            | Self::LspNotRegistered { .. }
            | Self::NotShipped { .. }
            | Self::StoredApiKeyEnvVarInvalid { .. }
            | Self::UnreadableDeclaration { .. }
            | Self::SecureDeleteUnavailable { .. }
            | Self::ForeignKeysUnavailable { .. }
            | Self::WriteAheadLogUnavailable { .. }
            | Self::ProfileInUse { .. }
            // A CONFLICT with another writer, not a value the caller got wrong.
            | Self::ConceptAnalogyPolicyChanged { .. }
            // A CONFLICT with a holder of the name, not a value the caller got wrong.
            | Self::BoardNameHeld { .. }
            | Self::BoardNameOwnershipUnknown { .. }
            | Self::BoardNamesBusy { .. }
            // The user's own rename, which a reset would undo.
            | Self::AgentTypeRenamed { .. }
            // What is stored refuses the reset, not a value the caller declared.
            | Self::StartRowRefused(_)
            // The agent's state, not a value the caller declared.
            | Self::AgentStateRefused { .. }
            | Self::StartBindRefused { .. }
            | Self::DeleteRaceExhausted { .. }
            | Self::LockRetryExhausted { .. }
            | Self::OpenLockContended { .. }
            | Self::Admission(_)
            | Self::Backend(_)
            | Self::Json(_) => false,
        }
    }

    /// Label naming the profile behind an api-key refusal, unless rendering it
    /// would reproduce `rejected`.
    ///
    /// One caller declares the profile name and the `api_key_env_var`, and the
    /// refusal fires precisely because the declaration may BE a credential — so
    /// the same paste in both fields turns the diagnostic label into the
    /// disclosure. Substitution is WHOLESALE: a prefix of a credential is still
    /// credential. An ordinary name is untouched, so the operator still learns
    /// which profile refused. An empty `rejected` is no secret and is not
    /// treated as one; every string would otherwise "contain" it.
    pub(crate) fn api_key_refusal_label(name: &str, rejected: &str) -> String {
        if !rejected.is_empty() && name.contains(rejected) {
            "<undisclosed>".to_owned()
        } else {
            name.to_owned()
        }
    }

    /// Wraps a timestamp-format failure as [`SettingsError::CorruptRow`] on the
    /// write path (formatting `now()` to RFC 3339 cannot realistically fail,
    /// but the fallible API is surfaced rather than `unwrap`-panicked).
    pub(crate) fn time_format(e: time::error::Format) -> Self {
        Self::CorruptRow(format!("failed to format timestamp: {e}"))
    }

    /// Wraps a stored-timestamp parse failure as [`SettingsError::CorruptRow`]
    /// on the read path.
    pub(crate) fn time_parse(e: time::error::Parse) -> Self {
        Self::CorruptRow(format!("failed to parse stored timestamp: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::SettingsError;
    use std::error::Error;

    /// The two api-key refusals exist to reject a pasted credential written
    /// where a variable NAME belongs, so the rejected string may BE the secret
    /// and must survive NO rendering — including the `source()` chain a caller
    /// walks and prints. Every formatter a caller can reach is locked, because
    /// `Debug` and alternate `Debug` expose struct fields the `#[error]`
    /// template never mentions.
    #[test]
    fn api_key_refusals_render_the_declaration_and_never_the_rejected_string() {
        let pasted = "SK7QP2ZM9X4TVB8CNH3GLW6RYD1EJF5AU0KOI2PS9TXQ4MZV7BND8CGH3RLW6YEJ1F5A";
        let refusal = || {
            Box::new(
                hylla_config::EnvVarName::parse("omp", pasted.to_owned())
                    .expect_err("fixture must be refused"),
            )
        };

        for (label, err) in [
            (
                "InvalidApiKeyEnvVar",
                SettingsError::InvalidApiKeyEnvVar {
                    name: "omp".to_owned(),
                    source: refusal(),
                },
            ),
            (
                "StoredApiKeyEnvVarInvalid",
                SettingsError::StoredApiKeyEnvVarInvalid {
                    name: "omp".to_owned(),
                    source: refusal(),
                },
            ),
        ] {
            let chain = err.source().expect("source chain must survive boxing");
            let renderings =
                format!("{err}|{err:#}|{err:?}|{err:#?}|{chain}|{chain:#}|{chain:?}|{chain:#?}");
            assert!(
                !renderings.contains(pasted),
                "{label} leaked the rejected string: {renderings}"
            );
            assert!(
                renderings.contains("omp"),
                "{label} failed to name the declaration: {renderings}"
            );
        }
    }
}
