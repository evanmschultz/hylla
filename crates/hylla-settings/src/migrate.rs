//! Versioned schema migrations driven by SQLite `PRAGMA user_version`.
//!
//! A fresh file opens at `user_version = 0`; [`migrate`] applies every step
//! from the current version up to [`SCHEMA_VERSION`] and stamps the new
//! version. Re-opening an already-current file is a no-op. A file whose
//! version is *newer* than this build fails loudly
//! ([`SettingsError::UnsupportedSchemaVersion`]) rather than being read
//! through stale column assumptions.
//!
//! The probes cited below as `docs/evidence/D2A_V10_*.txt` and
//! `docs/evidence/D2B_V11_PROBE.txt` are read at commit 54510fe6e; that
//! folder is not tracked.
//!
//! [`SCHEMA_VERSION`] versions today (v1 base tables, v2
//! `trusted_paths`, v3 `workflow_events`, v4 `lsp_servers`, v5
//! `trusted_paths.artifact_id` target-binding, v6 the `reserve_refs` and
//! `bound_durable` refcounted first-write reserves on `trusted_paths`, v7
//! `gdd_sessions` identity registry, v8 `gdd_sessions.generation` owner token, v9
//! `usage_skills` harness usage-skill store, v10 drops the plaintext
//! `harness_profiles.env` column after harvesting its variable NAMES to the
//! durable `migration.v10.env_dropped` marker, under `secure_delete` + a
//! truncating checkpoint so freed pages cannot retain secret VALUES, v11
//! rebuilds `harness_profiles` as `name` PK + ONE `argv` array, collapsing
//! `prefix|cmd|headless_cmd|args`, v12 `agent_routes`, the user-declared
//! agent-type route surface, v13 rebuilds `prompt_templates` onto the
//! user-named PROMPT GROUP axis, widening its PK to
//! `(prompt_group, node_type, action)`, v14 `summary_granularity`, the
//! per-`(prompt_group, node_type)` summarization granularity the user
//! declares, v15 `prompt_groups`, the registry of the group names themselves,
//! so a group a user created is resolvable without any template row, v16
//! `agent_routes.deny_set_ref`, the nullable per-route builtin-tool deny-set
//! reference that ends the compiled deny constant, v17
//! `workflow_composites`, the store for a user's OWN composite node
//! definitions, so the shipped composites become overridable defaults rather
//! than the only ones that can exist, v18 `workflow_board_columns` and
//! `workflow_event_names`, the declared event vocabulary seeded with the
//! shipped default names and columns, v19 `workflow_events.caused_by`, the
//! recorded cause of each event, v20 `workflow_gates`, the durable continuation
//! state of a run suspended at a human gate, v21 `workflow_run_replay`, the
//! seed and definition digest a resume must match, v22 the declared install
//! hint and ordered fallback servers on `lsp_servers`, plus `unit_kind_rules`,
//! the per-language unit/container/graph-only declaration, v23
//! `shipped_seed_rows`, the per-key record of shipped defaults ever seeded, v24
//! `unit_language_rules`, the per-language `requires_server` declaration, v25
//! moves the unedited shipped JavaScript/TSX/TypeScript server rows to
//! `tsc --lsp --stdio`, v26 `enrichment_claims`, the leased per-node holds on
//! the enrichment ready frontier, v27 `unit_language_rules.container_kind` and
//! `.container_scope`, the per-language declaration of the container above the
//! file, v28 fills the still-unspecified `lsp_servers.root_markers` of the
//! shipped C, C++ and Go rows with the project files those servers actually
//! load a project from, v29 `lsp_servers.initialization_options` and
//! `.send_process_id`, the two `initialize` handshake members that belong to
//! the server rather than to a timing bound, v30 `artifact_roots`, the checkout
//! an artifact was last ingested from — the machine-local anchor a root-relative
//! path id resolves against, v31 a `uuid` on every row of every table created
//! before `uuid` was part of each new table's shape, then [`SEEDED_HASH_STEP`]
//! `shipped_seed_rows.seeded_hash`, the hash of the body a seed last wrote, so
//! an unedited shipped row can take a newer shipped body, then the
//! prompt-profiles step ([`PROMPT_PROFILES_STEP_FROM`]) a `description` on
//! every prompt group (component) and `prompt_profiles`, the named ordered
//! lists of components, then [`PHONE_LINK_RECHECK_STEP`] writes the shipped
//! `tuning.settings_recheck_ms` into a `phone_link` row that predates it, then
//! [`UUID_MINT_TOTAL_STEP`] makes every stored uuid mint total, then
//! [`PROFILE_ENV_NAMES_STEP`] `harness_profiles.env_names`, the variable NAMES
//! a profile passes from the spawning environment, then [`ARTIFACT_TYPES_STEP`]
//! the declared artifact-type registry, then [`ROUTE_EFFORT_STEP`]
//! `agent_routes.effort`, the reasoning effort a route declares, then
//! [`LAGOM_ASSET_NAMES_STEP`], route refs to lagom assets as names, then
//! [`LSP_STATUS_STEP`] `lsp_servers.experimental_capabilities`,
//! `.ready_signals` and `.ready_failures`, the server status notifications a
//! declaration watches to know when its server has finished loading, then
//! [`TRUST_REQUESTS_STEP`] `trust_requests`, the paths a refused GDD leg asks
//! the owner about, then [`NOTICES_STEP`] the shipped `notices` row into a file
//! that predates it, then [`NEEDS_HUMAN_STEP`] `workflow_board_columns.needs_human`,
//! the declared column property that makes a card entering it ask the
//! developer, then [`TYPE_SPLIT_STEP`] `artifact_types.splitter` and
//! `.split_max_chars`, the break points a type declares, then
//! [`RETIRED_LANGUAGES_STEP`] removes the shipped C, C++, C#, Java and Ruby declarations,
//! which the shipped language set no longer holds, then [`COLUMN_LABEL_STEP`]
//! `workflow_board_columns.label`, the words a board shows for a column, then
//! [`FILE_TRUST_STEP`] `file_trust`, the owner's answer to whether one file may
//! be opened to view, then [`PHONE_LINK_REPAINT_STEP`] writes the shipped
//! `tuning.repaint_hold_ms` into a `phone_link` row that predates it, then
//! [`PHONE_LINK_REPLAY_STEP`] raises a `phone_link` replay size still at the
//! earlier shipped value to the one this release ships, then
//! [`LSP_IN_FLIGHT_STEP`] writes the shipped `query_in_flight` into an
//! `lsp.session_pool` row that predates it, then [`LSP_QUERY_WAIT_STEP`]
//! raises `lsp.session_bounds` request waits still at the earlier shipped
//! value, then [`LSP_PRIVATE_HOME_STEP`] `lsp_servers.private_home`, whether a
//! server runs with a home directory of its own, then [`LSP_WORKSPACE_STEP`]
//! `lsp_servers.workspace`, what a server's workspace copy needs and how it is
//! told its projects, then [`TERMINAL_SESSIONS_STEP`] writes the shipped
//! `name_max_chars` and `close_grace_ms` into a `terminal.sessions` row that
//! predates them, then [`BOARD_CONTROL_STEP`] the board's colours, card
//! kinds and entry labels, each column's hidden, private and colour, the
//! Drafts column, then [`WORKBENCH_CHOSEN_STEP`] each sidebar's chosen view
//! into a `ui.workbench` row that predates it, then [`PHONE_LINK_PARTS_STEP`]
//! the shipped frame bound, part size, held-answer ceiling and idle time into a
//! `phone_link` row that predates them, then [`SETTINGS_DECISIONS_STEP`]
//! `settings_decisions`, the person's answer to each settings change an agent
//! asked for, then [`LSP_QUERY_BOUNDS_STEP`] `lsp_servers.query_bounds`, a
//! server's own limits on a code-navigation query, then
//! [`FILE_TRUST_OWN_ATTACH_STEP`] `file_trust.own_attach`, whether a per-file
//! "trusted" came from the person attaching the file themselves, then
//! [`TERMINAL_LIVENESS_STEP`] the shipped `liveness_check_ms` into a
//! `terminal.sessions` row that predates it), then
//! [`BOARD_SEARCH_DEADLINE_STEP`] the shipped `search_deadline_ms` into a
//! `board.search` row that lacks it, with a durable migration record, then
//! [`AGENT_TYPES_STEP`] `agent_types`, the types of agent a user defines, then
//! [`DECLARED_RUNS_STEP`] `declared_runs`, the runs a user or a workflow declares
//! by name, then [`AGENT_FRESH_OR_KEPT_STEP`] `agent_types.fresh_or_kept`,
//! whether a type's agents end once their work is done, then
//! [`AGENT_RECORDS_STEP`] `agent_records` and `agent_short_ids_given`, one row
//! per started agent and every short id ever given, then [`ROUTE_MAX_TURNS_STEP`]
//! rebuilds `agent_routes` with a nullable `profile_name` and a `max_turns`
//! column, a route's own turn limit, then [`PHONE_LINK_REPAINT_WAIT_STEP`] a
//! `tuning.repaint_wait_limit_ms` no shorter than the row's own hold into a
//! `phone_link` row that predates it, then [`START_ROWS_STEP`] `start_components`
//! and `start_profiles`, the stored parts of a start line, then
//! [`AGENT_RECORD_HOST_STEP`] `agent_records.host` and `agent_records.host_lock`, the
//! host process that saved a record and the file it holds locked, then
//! [`EVENT_STEP_INDEX_STEP`] the `(run_id, step_key, id)` index on `workflow_events`, which
//! answers the events of one step of one run, then [`AGENT_TYPE_MODEL_STEP`]
//! `agent_types.model`, the model a type's start line names, then [`LAUNCH_CALL_STEP`]
//! `start_profiles.model`, a profile's default model, and `agent_records.launch_call`, the
//! call one launch asked for, then [`PROJECT_START_ROWS_STEP`] `project_start_components`,
//! `project_start_profiles` and `project_type_profiles`, the start rows one project keeps,
//! then [`AGENT_RECORD_HOST_BOOT_STEP`] `agent_records.host_boot`, the boot the saving host
//! ran in, then [`LSP_POOL_IDLE_STEP`] moves an `lsp.session_pool` row still exactly as an
//! earlier release shipped it to the idle time this release ships, then
//! [`CONDITIONAL_EVALUATING_STEP`] seeds the `conditional_evaluating` event name, then
//! [`AGENT_RECORD_EXIT_STEP`] `agent_records.exit_code` and `.exit_signal`, how an agent's
//! program ended, then [`COMMAND_TABLES_DROP_STEP`] drops the three command tables nothing
//! reads or writes. [`BOARD_START_WAIT_STEP`] adds the separate first-answer wait to saved
//! device link settings. Each future change
//! appends a `DDL_V{n}` step keyed on the pre-step version in [`migrate`] and bumps
//! [`SCHEMA_VERSION`]; every shipped `DDL_V*` block is FROZEN once released — later reshapes
//! are new steps, never edits to an old block.

use std::collections::BTreeSet;

use hylla_config::EnvVarName;
use serde_json::Value as JsonValue;

use crate::db::{Connection, Query, Transaction, TransactionBehavior, Value};
use crate::{SealDriverError, SettingsError, retry, util};
use hylla_sqlite::upgrade::{self, Probe, UpgradeLeave};

#[cfg(test)]
mod race_tests;

/// The schema version this build produces. Bumped once per shipped migration.
pub const SCHEMA_VERSION: i64 = AGENT_PROCESS_IDENTITY_STEP;

/// A child process identity is absent on records created before capture was possible.
const AGENT_PROCESS_IDENTITY_STEP: i64 = BOARD_START_WAIT_STEP + 1;

/// Adds the first-answer wait to saved device link settings.
pub(crate) const BOARD_START_WAIT_STEP: i64 = COMMAND_TABLES_DROP_STEP + 1;

/// The version the step dropping the three command tables stamps.
pub(crate) const COMMAND_TABLES_DROP_STEP: i64 = AGENT_RECORD_EXIT_STEP + 1;

/// Each agent record keeps how its agent's program ended, so a notice of its end can say it.
pub(crate) const AGENT_RECORD_EXIT_STEP: i64 = CONDITIONAL_EVALUATING_STEP + 1;

/// The first [`AGENT_RECORD_EXIT_STEP`] column: the exit code the program ended with. NULL
/// when a signal ended it, when its end was not read, when it has not ended, and in every
/// record stored before it, so such a record reads as an unknown end, never as exit 0.
/// `ALTER TABLE ADD COLUMN` is not idempotent, so its step checks for the column first.
/// FROZEN once shipped.
const DDL_AGENT_RECORD_EXIT_CODE: &str = "ALTER TABLE agent_records ADD COLUMN exit_code INTEGER";

/// The second [`AGENT_RECORD_EXIT_STEP`] column: the number of the signal that ended the
/// program. NULL otherwise, as [`DDL_AGENT_RECORD_EXIT_CODE`] says. At most one of the two
/// is set. FROZEN once shipped.
const DDL_AGENT_RECORD_EXIT_SIGNAL: &str =
    "ALTER TABLE agent_records ADD COLUMN exit_signal INTEGER";

/// The version the step seeding the `conditional_evaluating` event name stamps.
pub(crate) const CONDITIONAL_EVALUATING_STEP: i64 = LSP_POOL_IDLE_STEP + 1;

/// The version the step moving an unedited `lsp.session_pool` row to the idle time this
/// release ships stamps. ONE constant, so its place in the sequence moves in one place.
pub(crate) const LSP_POOL_IDLE_STEP: i64 = AGENT_RECORD_HOST_BOOT_STEP + 1;

/// Each agent record names the machine's boot its host ran in, so a later boot proves that
/// host gone with no lock to read.
pub(crate) const AGENT_RECORD_HOST_BOOT_STEP: i64 = PROJECT_START_ROWS_STEP + 1;

/// The [`AGENT_RECORD_HOST_BOOT_STEP`] column: the boot id the host read at its claim.
/// Nullable: a record saved before it, or by a host that could not read its boot, holds none.
/// `ALTER TABLE ADD COLUMN` is not idempotent, so its step checks for the column first.
/// FROZEN once shipped.
const DDL_AGENT_RECORD_HOST_BOOT: &str = "ALTER TABLE agent_records ADD COLUMN host_boot TEXT";

/// One project keeps start components and start profiles of its own, and its own choice of
/// the profile each agent type starts with, read before the user's own rows.
pub(crate) const PROJECT_START_ROWS_STEP: i64 = LAUNCH_CALL_STEP + 1;

/// The [`PROJECT_START_ROWS_STEP`] tables. `project` is the real path of the project's root
/// folder. A row has the columns of its user's row in `start_components` or
/// `start_profiles`, keyed by the project and the name, so one name may stand in many
/// projects. `project_type_profiles.agent_type` holds the type's id. Additive
/// `CREATE TABLE IF NOT EXISTS`, so it is self-idempotent. FROZEN once shipped.
fn project_start_rows_ddl() -> String {
    let uuid = command_uuid_sql();
    format!(
        "CREATE TABLE IF NOT EXISTS project_start_components (
    project    TEXT NOT NULL,
    name       TEXT NOT NULL,
    words      TEXT NOT NULL CHECK (json_valid(words) AND json_type(words) = 'array'),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    uuid       TEXT NOT NULL UNIQUE DEFAULT {uuid},
    PRIMARY KEY (project, name)
);
CREATE TABLE IF NOT EXISTS project_start_profiles (
    project     TEXT NOT NULL,
    name        TEXT NOT NULL,
    before_text TEXT NOT NULL,
    components  TEXT NOT NULL
                CHECK (json_valid(components) AND json_type(components) = 'array'),
    model       TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    uuid        TEXT NOT NULL UNIQUE DEFAULT {uuid},
    PRIMARY KEY (project, name)
);
CREATE TABLE IF NOT EXISTS project_type_profiles (
    project    TEXT NOT NULL,
    agent_type TEXT NOT NULL,
    profile    TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    uuid       TEXT NOT NULL UNIQUE DEFAULT {uuid},
    PRIMARY KEY (project, agent_type)
);
"
    )
}

/// A start profile names a default model of its own, and an agent's record keeps the call its
/// launch asked for, so a later start of the same agent asks the same.
pub(crate) const LAUNCH_CALL_STEP: i64 = AGENT_TYPE_MODEL_STEP + 1;

/// The first [`LAUNCH_CALL_STEP`] column. A profile stored before it reads with no default
/// model. `ALTER TABLE ADD COLUMN` is not idempotent, so its step checks for the column first.
/// FROZEN once shipped.
const DDL_START_PROFILE_MODEL: &str =
    "ALTER TABLE start_profiles ADD COLUMN model TEXT NOT NULL DEFAULT ''";

/// The second [`LAUNCH_CALL_STEP`] column: the launch's call as JSON, NULL when the launch
/// asked for nothing of its own. A record stored before it reads with no call. FROZEN once
/// shipped.
const DDL_AGENT_RECORD_LAUNCH_CALL: &str = "ALTER TABLE agent_records ADD COLUMN launch_call TEXT";

/// Each agent type holds the model its agents run on, which fills the `{model}` slot of its
/// start line.
pub(crate) const AGENT_TYPE_MODEL_STEP: i64 = EVENT_STEP_INDEX_STEP + 1;

/// The [`AGENT_TYPE_MODEL_STEP`] column. A type stored before it reads with no model, the
/// value a create that leaves the field out stores. `ALTER TABLE ADD COLUMN` is not
/// idempotent, so its step checks for the column first. FROZEN once shipped.
const DDL_AGENT_TYPE_MODEL: &str =
    "ALTER TABLE agent_types ADD COLUMN model TEXT NOT NULL DEFAULT ''";

/// Each agent record names the host process that saved it, and the file that host holds
/// locked for its whole life, so a later start can prove that host gone.
pub(crate) const AGENT_RECORD_HOST_STEP: i64 = START_ROWS_STEP + 1;

/// The [`AGENT_RECORD_HOST_STEP`] columns. `host` is the id of the host that saved the
/// record; `host_lock` is the device and inode of that host's lock file, as `<dev>:<ino>`.
/// Both are nullable: SQLite adds no `NOT NULL` column without a default, and a record no
/// host claims holds neither. Each `ALTER` runs under its own [`column_exists`] probe.
/// FROZEN once shipped.
const DDL_AGENT_RECORD_HOST: &str = "ALTER TABLE agent_records ADD COLUMN host TEXT";

/// The second [`AGENT_RECORD_HOST_STEP`] column, as [`DDL_AGENT_RECORD_HOST`] says.
/// FROZEN once shipped.
const DDL_AGENT_RECORD_HOST_LOCK: &str = "ALTER TABLE agent_records ADD COLUMN host_lock TEXT";

/// The engine reads the events of one step of one run before it starts an agent of a type
/// there, and the `(run_id, id)` index alone makes that read walk the run's whole log.
pub(crate) const EVENT_STEP_INDEX_STEP: i64 = AGENT_RECORD_HOST_STEP + 1;

/// The [`EVENT_STEP_INDEX_STEP`] index. Equality on `run_id` and `step_key`, then `id`
/// in order, so [`crate::SettingsDb::events_of_step`] reads only that step's rows and needs
/// no sort. `IF NOT EXISTS`, so it is self-idempotent. FROZEN once shipped.
const DDL_EVENT_STEP_INDEX: &str = r#"
CREATE INDEX IF NOT EXISTS idx_workflow_events_run_step ON workflow_events (run_id, step_key, id);
"#;

/// Start components and start profiles, the stored parts of a start line,
/// need tables of their own.
pub(crate) const START_ROWS_STEP: i64 = PHONE_LINK_REPAINT_WAIT_STEP + 1;

/// The [`START_ROWS_STEP`] tables. `start_components.words` is a JSON array of
/// words, each word an array of parts, each part `{"text": ...}` or
/// `{"slot": ...}`. `start_profiles.before_text` runs before the command, and
/// `start_profiles.components` is a JSON array of
/// `{"component": name, "optional": bool}` in launch order, where one
/// component may stand more than once. The names carry no foreign key: the
/// store checks them in the write, so its refusal can name the profile.
/// Additive `CREATE TABLE IF NOT EXISTS`, so it is self-idempotent. FROZEN
/// once shipped.
fn start_rows_ddl() -> String {
    let uuid = command_uuid_sql();
    format!(
        "CREATE TABLE IF NOT EXISTS start_components (
    name       TEXT PRIMARY KEY NOT NULL,
    words      TEXT NOT NULL CHECK (json_valid(words) AND json_type(words) = 'array'),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    uuid       TEXT NOT NULL UNIQUE DEFAULT {uuid}
);
CREATE TABLE IF NOT EXISTS start_profiles (
    name        TEXT PRIMARY KEY NOT NULL,
    before_text TEXT NOT NULL,
    components  TEXT NOT NULL
                CHECK (json_valid(components) AND json_type(components) = 'array'),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    uuid        TEXT NOT NULL UNIQUE DEFAULT {uuid}
);
"
    )
}

/// Existing phone links need a declared bound on how long a repaint waits for
/// a program to answer the taller size.
pub(crate) const PHONE_LINK_REPAINT_WAIT_STEP: i64 = ROUTE_MAX_TURNS_STEP + 1;

/// A route may be stored without a harness profile, carrying its own turn
/// limit instead. The write door still refuses both until such a route is
/// ruled in.
pub(crate) const ROUTE_MAX_TURNS_STEP: i64 = AGENT_RECORDS_STEP + 1;

/// The [`ROUTE_MAX_TURNS_STEP`] table under its staging name. The copy of
/// every stored route into it is [`DDL_ROUTE_MAX_TURNS_COPY`].
///
/// SQLite cannot drop a `NOT NULL` in place, hence the rebuild. Every other
/// column, type, default and `CHECK` is the table as the earlier steps left
/// it: the v12 nine, then `deny_set_ref`, the v31 `uuid` and `effort`, in that
/// order. The v31 index and triggers go with the old table, so
/// [`rebuild_agent_routes_for_max_turns`] makes them again after the rename.
///
/// The three table `CHECK`s hold the shape on every write path, the seed and
/// the reset included: a route has a profile or a turn limit, never both and
/// never neither; a turn limit is an integer from 1 to `u32::MAX`, the range
/// the reader takes, so no raw write can store a cell that breaks the listing;
/// a route without a profile
/// declares no effort and no deny set, which only a harness reads. No `CHECK`
/// names a kind.
///
/// `DROP TABLE IF EXISTS` first, on the v11 argument: the staging name is only
/// reached while the original is intact, so residue there is garbage, never
/// data. FROZEN once shipped.
const DDL_ROUTE_MAX_TURNS: &str = r#"
DROP TABLE IF EXISTS agent_routes_v70;

CREATE TABLE agent_routes_v70 (
    agent_type         TEXT PRIMARY KEY NOT NULL,
    kind               TEXT NOT NULL,
    profile_name       TEXT REFERENCES harness_profiles(name),
    model              TEXT NOT NULL,
    base_policy_ref    TEXT NOT NULL,
    upstream_command   TEXT NOT NULL,
    upstream_args      TEXT NOT NULL CHECK (json_valid(upstream_args)),
    upstream_env_names TEXT NOT NULL CHECK (json_valid(upstream_env_names)),
    updated_at         TEXT NOT NULL,
    deny_set_ref       TEXT,
    uuid               TEXT,
    effort             TEXT,
    max_turns          INTEGER,
    CHECK ((profile_name IS NULL) = (max_turns IS NOT NULL)),
    CHECK (max_turns IS NULL OR
        (typeof(max_turns) = 'integer' AND max_turns BETWEEN 1 AND 4294967295)),
    CHECK (profile_name IS NOT NULL OR (effort IS NULL AND deny_set_ref IS NULL))
);
"#;

/// The copy of every stored route into the [`DDL_ROUTE_MAX_TURNS`] table, the
/// turn limit NULL. FROZEN once shipped.
const DDL_ROUTE_MAX_TURNS_COPY: &str = r#"
INSERT INTO agent_routes_v70 (agent_type, kind, profile_name, model, base_policy_ref,
    upstream_command, upstream_args, upstream_env_names, updated_at, deny_set_ref, uuid,
    effort, max_turns)
SELECT agent_type, kind, profile_name, model, base_policy_ref,
    upstream_command, upstream_args, upstream_env_names, updated_at, deny_set_ref, uuid,
    effort, NULL
FROM agent_routes;
"#;

/// Rebuilds `agent_routes` onto [`DDL_ROUTE_MAX_TURNS`], keeping every row,
/// its uuid included, then makes the v31 uuid index and triggers again on the
/// renamed table, with the total mint the uuid-mint step left in every file.
///
/// FIVE ENTRY STATES, as in [`regroup_prompt_templates`] plus two:
/// 1. source present without `max_turns`: copy, drop, rename;
/// 2. source present without `max_turns`, no `harness_profiles` table and no
///    route: drop, rename, no copy. Fixtures building only `settings` produce
///    it. With keys on, SQLite will not prepare an insert into a child whose
///    parent table is missing, and an empty source has nothing to copy. A
///    source that holds routes in that state still runs the copy, and its
///    refusal comes through;
/// 3. source present with `max_turns`: already rebuilt, nothing to do;
/// 4. source absent, staging present: a replay between the drop and the
///    rename, so the probe is the SURVIVOR, as in v11;
/// 5. neither present: a file that reached this step without routes. Nothing
///    to carry, so nothing is made, as on the `15` arm.
///
/// Foreign keys are deferred to the commit for the copy. A route naming a
/// profile that no longer exists, which a file written with keys off can
/// hold, is carried as it was rather than refusing the whole file: its copy
/// counts one violation and the drop of the old row clears it, so the commit
/// sees the same file the step found.
///
/// # Errors
/// Driver failures, including BUSY, and the copy's refusal in state 2 with routes.
fn rebuild_agent_routes_for_max_turns(tx: &Transaction) -> Result<(), SettingsError> {
    if table_exists(tx, "agent_routes")? {
        if column_exists(tx, "agent_routes", "max_turns")? {
            return Ok(());
        }
        let copy = table_exists(tx, "harness_profiles")? || holds_a_route(tx)?;
        // Reset by SQLite at the step's commit or rollback.
        tx.execute_batch("PRAGMA defer_foreign_keys = ON").seal()?;
        tx.execute_batch(DDL_ROUTE_MAX_TURNS).seal()?;
        if copy {
            tx.execute_batch(DDL_ROUTE_MAX_TURNS_COPY).seal()?;
        }
        tx.execute_batch("DROP TABLE agent_routes").seal()?;
    } else if !table_exists(tx, "agent_routes_v70")? {
        return Ok(());
    }
    tx.execute_batch("ALTER TABLE agent_routes_v70 RENAME TO agent_routes")
        .seal()?;
    let uuid_ddl = v31_uuid_ddl("agent_routes").replace("abs(random()) % 4", "random() & 3");
    tx.execute_batch(&uuid_ddl).seal()?;
    Ok(())
}

/// Whether `agent_routes` holds at least one row.
fn holds_a_route(tx: &Transaction) -> Result<bool, SettingsError> {
    let mut rows = tx.query("SELECT 1 FROM agent_routes LIMIT 1", ()).seal()?;
    Ok(rows.next().is_some())
}

/// Each agent Hylla starts needs a stored record, and every short id ever
/// given must stay given.
pub(crate) const AGENT_RECORDS_STEP: i64 = AGENT_FRESH_OR_KEPT_STEP + 1;

/// The [`crate::migrate::AGENT_RECORDS_STEP`] tables. `agent_records` holds one row per
/// started agent, keyed by its short id; `state` has no `CHECK` list, so a
/// later state is a new value, not a table rebuild, and the reader refuses a
/// word it does not know. `type_id` has no foreign key: what a type delete
/// does to a record is decided elsewhere. `holds_name` is its own column, and
/// the two partial unique indexes over it keep a name and a terminal to one
/// holding agent. `agent_short_ids_given` is never deleted from. `uuid` is
/// the row id every table carries. Additive `IF NOT EXISTS`, so it is
/// self-idempotent. FROZEN once shipped.
fn agent_records_ddl() -> String {
    let uuid = command_uuid_sql();
    format!(
        "CREATE TABLE IF NOT EXISTS agent_records (
    short_id                TEXT PRIMARY KEY NOT NULL,
    name                    TEXT NOT NULL,
    type_id                 TEXT NOT NULL,
    terminal                TEXT,
    start_folder            TEXT NOT NULL,
    hylla_made_start_folder INTEGER NOT NULL CHECK (hylla_made_start_folder IN (0, 1)),
    working_folder          TEXT,
    started_at              TEXT NOT NULL,
    state                   TEXT NOT NULL,
    ended_at                TEXT,
    holds_name              INTEGER NOT NULL CHECK (holds_name IN (0, 1)),
    uuid                    TEXT NOT NULL UNIQUE DEFAULT {uuid}
);
CREATE UNIQUE INDEX IF NOT EXISTS agent_records_held_name
    ON agent_records(name) WHERE holds_name = 1;
CREATE UNIQUE INDEX IF NOT EXISTS agent_records_held_terminal
    ON agent_records(terminal) WHERE holds_name = 1 AND terminal IS NOT NULL;
CREATE TABLE IF NOT EXISTS agent_short_ids_given (
    short_id TEXT PRIMARY KEY NOT NULL,
    uuid     TEXT NOT NULL UNIQUE DEFAULT {uuid}
);
"
    )
}

/// Each agent type holds whether its agents end once their work is done, or
/// follow the board's switch.
pub(crate) const AGENT_FRESH_OR_KEPT_STEP: i64 = DECLARED_RUNS_STEP + 1;

/// The [`AGENT_FRESH_OR_KEPT_STEP`] column. A type stored before it follows
/// the board, the value a create that leaves the field out stores. `ALTER
/// TABLE ADD COLUMN` is not idempotent, so its step checks for the column
/// first. FROZEN once shipped.
const DDL_AGENT_FRESH_OR_KEPT: &str = "ALTER TABLE agent_types ADD COLUMN fresh_or_kept TEXT \
     NOT NULL DEFAULT 'follow_board' CHECK (fresh_or_kept IN ('fresh', 'kept', 'follow_board'));";

/// The runs a user or a workflow declares by name need a table of their own.
pub(crate) const DECLARED_RUNS_STEP: i64 = AGENT_TYPES_STEP + 1;

/// The [`DECLARED_RUNS_STEP`] table: one row per run a user or a workflow
/// declares. `uuid` is the id Hylla makes at create and never changes. `argv`
/// is a non-empty JSON array of strings: the program, then its arguments.
/// Additive `CREATE TABLE IF NOT EXISTS`, so it is self-idempotent. FROZEN once
/// shipped.
fn declared_runs_ddl() -> String {
    let uuid = command_uuid_sql();
    format!(
        "CREATE TABLE IF NOT EXISTS declared_runs (
    uuid        TEXT PRIMARY KEY NOT NULL DEFAULT {uuid},
    name        TEXT NOT NULL UNIQUE
                CHECK (length(trim(name)) > 0 AND name = trim(name)),
    argv        TEXT NOT NULL
                CHECK (json_valid(argv) AND json_type(argv) = 'array'
                       AND json_array_length(argv) > 0),
    folder_rule TEXT NOT NULL,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
"
    )
}

/// The types of agent a user defines need a table of their own.
pub(crate) const AGENT_TYPES_STEP: i64 = BOARD_COMMENT_TIMEOUT_STEP + 1;

/// The [`AGENT_TYPES_STEP`] table: one row per type of agent the user defines.
/// `uuid` is the id Hylla makes at create and never changes; everything that
/// names a type stores it, so a rename breaks no reference. The name lists are
/// JSON arrays of strings. Additive `CREATE TABLE IF NOT EXISTS`, so it is
/// self-idempotent. FROZEN once shipped.
fn agent_types_ddl() -> String {
    let uuid = command_uuid_sql();
    format!(
        "CREATE TABLE IF NOT EXISTS agent_types (
    uuid                TEXT PRIMARY KEY NOT NULL DEFAULT {uuid},
    name                TEXT NOT NULL UNIQUE
                        CHECK (length(trim(name)) > 0 AND name = trim(name)),
    constitutions       TEXT NOT NULL
                        CHECK (json_valid(constitutions) AND json_type(constitutions) = 'array'),
    lagom_limit         TEXT NOT NULL,
    profile             TEXT NOT NULL,
    prompt_parts        TEXT NOT NULL
                        CHECK (json_valid(prompt_parts) AND json_type(prompt_parts) = 'array'),
    skills              TEXT NOT NULL
                        CHECK (json_valid(skills) AND json_type(skills) = 'array'),
    naming_rule         TEXT NOT NULL,
    start_folder_rule   TEXT NOT NULL,
    working_folder_rule TEXT NOT NULL,
    when_cut_off        TEXT NOT NULL CHECK (when_cut_off IN ('bring_back', 'offer')),
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL
);
"
    )
}

/// Existing board sync declarations need an editable comment confirmation wait.
pub(crate) const BOARD_COMMENT_TIMEOUT_STEP: i64 = BOARD_SEARCH_DEADLINE_STEP + 1;

/// Existing board search declarations need an explicit, editable deadline.
pub(crate) const BOARD_SEARCH_DEADLINE_STEP: i64 = COMMAND_CONTINUATION_STEP + 1;

pub(crate) const COMMAND_CONTINUATION_STEP: i64 = TERMINAL_LIVENESS_STEP + 1;

pub(crate) fn command_uuid_sql() -> String {
    UUID_V4_SQL.replace("abs(random()) % 4", "random() & 3")
}

fn command_continuation_ddl() -> String {
    let uuid = command_uuid_sql();
    format!(
        "CREATE TABLE command_continuations (
        request_id TEXT PRIMARY KEY NOT NULL CHECK(length(trim(request_id)) > 0),
        body TEXT NOT NULL CHECK(json_valid(body)),
        uuid TEXT NOT NULL UNIQUE DEFAULT {uuid}
    );
    CREATE TABLE command_outbox (
        request_id TEXT NOT NULL REFERENCES command_continuations(request_id),
        cause TEXT NOT NULL CHECK(length(trim(cause)) > 0),
        body TEXT NOT NULL CHECK(json_valid(body)),
        uuid TEXT NOT NULL UNIQUE DEFAULT {uuid}
    );
    CREATE INDEX command_outbox_request ON command_outbox(request_id);
    CREATE TABLE command_reattach_operations (
        request_id TEXT NOT NULL REFERENCES command_continuations(request_id),
        operation_id TEXT NOT NULL CHECK(length(trim(operation_id)) > 0),
        controller_id TEXT NOT NULL,
        epoch INTEGER NOT NULL,
        body TEXT NOT NULL CHECK(json_valid(body)),
        uuid TEXT NOT NULL UNIQUE DEFAULT {uuid},
        PRIMARY KEY(request_id, operation_id)
    );"
    )
}

/// The version the step writing the shipped `liveness_check_ms` into a
/// `terminal.sessions` row that predates it stamps. ONE constant, so its place
/// in the sequence moves in one place.
pub(crate) const TERMINAL_LIVENESS_STEP: i64 = LSP_MISSING_EXECUTABLE_PATTERNS_STEP + 1;

/// The primary candidate's missing-tool grammar must survive settings storage.
pub(crate) const LSP_MISSING_EXECUTABLE_PATTERNS_STEP: i64 = FILE_TRUST_OWN_ATTACH_STEP + 1;

const DDL_LSP_MISSING_EXECUTABLE_PATTERNS: &str = "ALTER TABLE lsp_servers ADD COLUMN missing_executable_patterns TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(missing_executable_patterns));";

/// The version the step adding `file_trust.own_attach` stamps: whether a
/// per-file "trusted" is the person's own attach, the one per-file
/// answer a folder marked "don't trust" does not override.
/// ONE constant, so its place in the sequence moves in one place.
pub(crate) const FILE_TRUST_OWN_ATTACH_STEP: i64 = LSP_QUERY_BOUNDS_STEP + 1;

/// The version the step adding `lsp_servers.query_bounds`, the primary
/// candidate's own limits on a code-navigation query, stamps. ONE constant, so
/// its place in the sequence moves in one place.
pub(crate) const LSP_QUERY_BOUNDS_STEP: i64 = SETTINGS_DECISIONS_STEP + 1;

/// The version the step adding `settings_decisions`, the person's one answer
/// to each settings change an agent asked for, stamps. ONE constant, so its
/// place in the sequence moves in one place.
pub(crate) const SETTINGS_DECISIONS_STEP: i64 = PHONE_LINK_PARTS_STEP + 1;

/// The version the step writing the shipped `max_frame_bytes`,
/// `reply_part_bytes`, `held_reply_bytes` and `held_reply_idle_ms` into a
/// `phone_link` row that
/// predates them stamps. ONE constant, so its place in the sequence moves in
/// one place.
pub(crate) const PHONE_LINK_PARTS_STEP: i64 = WORKBENCH_CHOSEN_STEP + 1;

/// The version the step writing each sidebar's chosen view into a
/// `ui.workbench` row that predates it stamps. ONE constant, so its place in
/// the sequence moves in one place.
pub(crate) const WORKBENCH_CHOSEN_STEP: i64 = BOARD_CONTROL_STEP + 1;

/// The version the step adding the board registries, the column flags, the
/// Drafts column stamps. ONE constant, so its place
/// in the sequence moves in one place.
pub(crate) const BOARD_CONTROL_STEP: i64 = TERMINAL_SESSIONS_STEP + 1;

/// The version the step writing the shipped `name_max_chars` and
/// `close_grace_ms` into a `terminal.sessions` row that predates them stamps.
/// ONE constant, so its place in the sequence moves in one place.
pub(crate) const TERMINAL_SESSIONS_STEP: i64 = LSP_WORKSPACE_STEP + 1;

/// The version the step adding `lsp_servers.workspace` stamps. ONE constant,
/// so its place in the sequence moves in one place.
pub(crate) const LSP_WORKSPACE_STEP: i64 = LSP_PRIVATE_HOME_STEP + 1;

/// The version the step adding `lsp_servers.private_home` stamps. ONE
/// constant, so its place in the sequence moves in one place.
pub(crate) const LSP_PRIVATE_HOME_STEP: i64 = LSP_QUERY_WAIT_STEP + 1;

/// The version the step raising unedited `lsp.session_bounds` request waits
/// stamps. ONE constant, so its place in the sequence moves in one place.
pub(crate) const LSP_QUERY_WAIT_STEP: i64 = LSP_IN_FLIGHT_STEP + 1;

/// The version the step writing the shipped `query_in_flight` into an
/// `lsp.session_pool` row that predates it stamps. ONE constant, so its place
/// in the sequence moves in one place.
pub(crate) const LSP_IN_FLIGHT_STEP: i64 = PHONE_LINK_REPLAY_STEP + 1;

/// The version the step raising an unedited `phone_link` replay size stamps.
/// ONE constant, so its place in the sequence moves in one place.
pub(crate) const PHONE_LINK_REPLAY_STEP: i64 = PHONE_LINK_REPAINT_STEP + 1;

/// The version the `phone_link` `repaint_hold_ms` step stamps. ONE constant,
/// so its place in the sequence moves in one place.
pub(crate) const PHONE_LINK_REPAINT_STEP: i64 = FILE_TRUST_STEP + 1;

/// The version the `file_trust` table step stamps. ONE constant, so its place
/// in the sequence moves in one place.
pub(crate) const FILE_TRUST_STEP: i64 = COLUMN_LABEL_STEP + 1;

/// The version the step adding `workflow_board_columns.label` stamps. ONE
/// constant, so its place in the sequence moves in one place.
pub(crate) const COLUMN_LABEL_STEP: i64 = RETIRED_LANGUAGES_STEP + 1;

/// The version the step removing the shipped C, C++, C#, Java and Ruby
/// declarations stamps. ONE constant, so its place in the sequence moves in one place.
pub(crate) const RETIRED_LANGUAGES_STEP: i64 = TYPE_SPLIT_STEP + 1;

/// The version the step adding each artifact type's declared splitter and
/// size stamps. ONE constant, so its place in the sequence moves in one place.
pub(crate) const TYPE_SPLIT_STEP: i64 = NEEDS_HUMAN_STEP + 1;

/// The version the step adding `workflow_board_columns.needs_human` stamps. ONE
/// constant, so its place in the sequence moves in one place.
pub(crate) const NEEDS_HUMAN_STEP: i64 = NOTICES_STEP + 1;

/// The version the step writing the shipped `notices` row into an older file
/// stamps. ONE constant, so its place in the sequence moves in one place.
pub(crate) const NOTICES_STEP: i64 = TRUST_REQUESTS_STEP + 1;

/// The version the step adding the declared status notifications to
/// `lsp_servers` stamps. ONE constant, so its place in the sequence moves in
/// one place.
pub(crate) const LSP_STATUS_STEP: i64 = LAGOM_ASSET_NAMES_STEP + 1;

/// The version the `harness_profiles.env_names` step stamps. Shipped; frozen.
pub(crate) const PROFILE_ENV_NAMES_STEP: i64 = 36;

/// The version the artifact-type registry step stamps. Shipped; frozen.
pub(crate) const ARTIFACT_TYPES_STEP: i64 = PROFILE_ENV_NAMES_STEP + 1;

/// The version the `agent_routes.effort` step stamps. ONE constant, so its
/// place in the sequence moves in one place.
pub(crate) const ROUTE_EFFORT_STEP: i64 = ARTIFACT_TYPES_STEP + 1;

/// The version the step that moved lagom assets into `settings.db` stamps:
/// route refs become names and the retired `lagom` row goes. ONE constant, so
/// its place in the sequence moves in one place.
pub(crate) const LAGOM_ASSET_NAMES_STEP: i64 = ROUTE_EFFORT_STEP + 1;

/// The version the `trust_requests` table step stamps. ONE constant, so its
/// place in the sequence moves in one place.
pub(crate) const TRUST_REQUESTS_STEP: i64 = LSP_STATUS_STEP + 1;

/// The version the `seeded_hash` step produces. The ONE place its number
/// lives: the step arm, the DDL and the tests all derive from it.
pub(crate) const SEEDED_HASH_STEP: i64 = 32;

/// The pre-step version of the prompt-profiles step: the ONE place its number
/// lives, so a renumber at landing edits this line alone.
const PROMPT_PROFILES_STEP_FROM: i64 = 32;

/// The version the `phone_link` `settings_recheck_ms` step stamps. ONE constant,
/// so its place in the sequence moves in one place.
pub(crate) const PHONE_LINK_RECHECK_STEP: i64 = 34;

/// The version the uuid-mint repair stamps. ONE constant, so its place in the
/// sequence moves in one place.
pub(crate) const UUID_MINT_TOTAL_STEP: i64 = 35;
/// The v1 DDL: the four table definitions, applied by [`migrate`] as one
/// `execute_batch` inside the step transaction that also carries the
/// `user_version` stamp, so schema and version land together or not at all.
/// Every `CREATE` stays `IF NOT EXISTS` regardless: a rolled-back step replays,
/// and so does a file an older non-transactional build left part-stamped.
///
/// Column contract (the harness tuple and the template registry — FROZEN):
/// - `settings`: KV, `value` is arbitrary JSON gated by `CHECK(json_valid)`.
/// - `harness_profiles`: the harness tuple; `cwd` NULL = per-run tmp dir;
///   `api_key_env_var` holds a variable *NAME*, its value read from the
///   environment at spawn time. The `env` column here is the plaintext one the
///   v10 step drops. The SECRET-BEARING screens the write path runs before
///   serialization are the env MAP by variable NAME and an `env` table at ANY
///   depth inside `mcp_seed` by variable NAME (both `reject_env_values`, the
///   depth arm through the recursive `collect_declared_env_names`), plus
///   `api_key_env_var` by name SHAPE (`reject_non_name_key_var`, through
///   `EnvVarName::parse`). The declared command line is screened by
///   neither kind: `args` here, `argv` from v11, stored exactly as declared
///   (the secrets rule). `timeout_ms` `CHECK(> 0)`.
/// - `prompt_templates`: per node-TYPE × ACTION template, composite PK, NO
///   generic-fallback row (missing key = fail-loud in the repo).
/// - `workflow_defs`: declarative DAG envelope; `definition` JSON gated by
///   `CHECK(json_valid)` — invalid JSON is rejected at the storage boundary.
const DDL_V1: &str = r#"
CREATE TABLE IF NOT EXISTS settings (
    key        TEXT PRIMARY KEY NOT NULL,
    value      TEXT NOT NULL CHECK (json_valid(value)),
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS harness_profiles (
    prefix          TEXT PRIMARY KEY NOT NULL,
    cmd             TEXT NOT NULL,
    headless_cmd    TEXT NOT NULL,
    args            TEXT NOT NULL CHECK (json_valid(args)),
    env             TEXT NOT NULL CHECK (json_valid(env)),
    cwd             TEXT,
    config_dir      TEXT NOT NULL,
    mcp_seed        TEXT CHECK (mcp_seed IS NULL OR json_valid(mcp_seed)),
    output_mode     TEXT NOT NULL,
    timeout_ms      INTEGER NOT NULL CHECK (timeout_ms > 0),
    api_auth_mode   TEXT NOT NULL,
    api_key_env_var TEXT,
    api_base_url    TEXT,
    updated_at      TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS prompt_templates (
    node_type  TEXT NOT NULL,
    action     TEXT NOT NULL,
    template   TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (node_type, action)
);

CREATE TABLE IF NOT EXISTS workflow_defs (
    id             TEXT PRIMARY KEY NOT NULL,
    name           TEXT NOT NULL,
    schema_version INTEGER NOT NULL,
    definition     TEXT NOT NULL CHECK (json_valid(definition)),
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
"#;

/// The v2 DDL: the `trusted_paths` table backing the GDD/edit trust gate.
/// Rows are canonical-absolute paths (see [`crate::trust`]) with a
/// coarse `kind` (a `repo` covers its subtree exactly like a `dir`; the label
/// is UX metadata) and an explicit `trusted`/`denied` `decision`. The domain
/// `CHECK`s mirror the typed enums as defense-in-depth: a raw insert that
/// bypasses the typed repo still cannot store an out-of-domain `kind`/`decision`.
/// FROZEN once shipped.
const DDL_V2: &str = r#"
CREATE TABLE IF NOT EXISTS trusted_paths (
    path       TEXT PRIMARY KEY NOT NULL,
    kind       TEXT NOT NULL CHECK (kind IN ('dir','repo')),
    decision   TEXT NOT NULL CHECK (decision IN ('trusted','denied')),
    decided_at TEXT NOT NULL
);
"#;

/// The v3 DDL: the append-only `workflow_events` log backing the workflow
/// engine's event taxonomy + kanban fold. Workflow event metadata lives in
/// settings.db; audit.db stays tool-call ground-truth only.
///
/// Append-only by contract: the typed repo issues INSERT exclusively (no
/// UPDATE/DELETE), so `id` (a monotonic UUIDv7 string minted per emitter) is a
/// stable subscription CURSOR — `events_after(id)` streams strictly-later rows
/// and replaying from `"0"` reproduces any pure-fold projection (the kanban
/// board) byte-for-byte. `payload` is JSON gated by `CHECK(json_valid)`: a raw
/// malformed insert is rejected at the storage boundary. The
/// `(run_id, id)` index serves per-run cursored subscription without a full
/// scan. FROZEN once shipped.
const DDL_V3: &str = r#"
CREATE TABLE IF NOT EXISTS workflow_events (
    id        TEXT PRIMARY KEY NOT NULL,
    ts_ms     INTEGER NOT NULL,
    scope     TEXT NOT NULL,
    run_id    TEXT,
    workflow  TEXT,
    step_key  TEXT,
    name      TEXT NOT NULL,
    payload   TEXT NOT NULL CHECK (json_valid(payload))
);
CREATE INDEX IF NOT EXISTS idx_workflow_events_run ON workflow_events (run_id, id);
"#;

/// The v4 DDL: the `lsp_servers` table backing the BYO LSP registry —
/// settings.db is its home. One row per `language` (PK), holding the launch
/// `command`, its `args` (a JSON array), and optional `root_markers` (a JSON
/// array of workspace-root sentinel filenames, e.g. `Cargo.toml`; NULL = the
/// caller falls back to its own default anchor).
///
/// BYO-ONLY by contract: ZERO rows ship pre-seeded — an absent language is a
/// typed [`crate::SettingsError::LspNotRegistered`] miss the caller branches
/// on, NEVER a silent built-in fallback.
///
/// COLUMN-SHAPE LAYERING (two guards, distinct strength — NOT one):
///   1. The DB `CHECK(json_valid)` is a JSON-VALIDITY FLOOR only: it rejects a
///      raw insert of non-JSON bytes (`'not-json'`) but ADMITS any valid JSON
///      of the WRONG shape — `json_valid('5')` / `json_valid('{}')` are TRUE,
///      so a raw `args = '5'` insert bypassing [`crate::lsp`] IS storable. The
///      CHECK does not (and a `json_valid` CHECK cannot) enforce array-of-string
///      shape.
///   2. Array-of-string SHAPE is enforced by the TYPED Rust boundary, not the
///      CHECK: [`crate::SettingsDb::lsp_set`] takes `Vec<String>` and
///      serializes it, so the write path STRUCTURALLY cannot emit a non-array;
///      and the read path [`crate::lsp`]'s `row_to_lsp` reconstructs via
///      `Vec<String>`, so a raw-inserted valid-but-non-array blob surfaces as a
///      typed [`crate::SettingsError::Json`] at read — never a silent bad value.
///
/// FROZEN once shipped.
const DDL_V4: &str = r#"
CREATE TABLE IF NOT EXISTS lsp_servers (
    language     TEXT PRIMARY KEY NOT NULL,
    command      TEXT NOT NULL,
    args         TEXT NOT NULL CHECK (json_valid(args)),
    root_markers TEXT CHECK (root_markers IS NULL OR json_valid(root_markers)),
    updated_at   TEXT NOT NULL
);
"#;

/// The v5 DDL: adds the nullable `artifact_id` binding column to
/// `trusted_paths` — the write-target binding. A trusted ROOT binds
/// (TOFU on first GDD write, or explicit `trust_bind`) to the `artifact_id` a
/// leg writes; a later write claiming a DIFFERENT artifact under that root is
/// refused (the [`crate::trust`] gate). NULL = unbound (every pre-v5 row, and
/// every `denied` row). Branch is deliberately NOT part of the key.
///
/// UNLIKE the CREATE-IF-NOT-EXISTS steps, `ALTER TABLE ADD COLUMN` is NOT
/// self-idempotent (a re-run raises "duplicate column"), so [`migrate`] guards
/// it with a `PRAGMA table_info` presence check ([`column_exists`]) — a crash
/// between this ALTER and its `user_version` stamp re-runs the step cleanly,
/// preserving the module's crash-recovery contract without string-matching the
/// duplicate-column driver error. FROZEN once shipped.
const DDL_V5: &str = r#"
ALTER TABLE trusted_paths ADD COLUMN artifact_id TEXT;
"#;

/// The v6 DDL: adds the two REFCOUNTED first-write-reserve columns to
/// `trusted_paths`. Binding and unbinding the whole `artifact_id` under ONE CAS
/// conflates two concepts: a concurrent SAME-artifact leg that loses the bind
/// CAS proceeds PIN-LESS while a releasing winner nulls the binding out from
/// under it, and that leg's write then lands on an unbound root. Two columns
/// split them:
/// - `reserve_refs` = count of IN-FLIGHT first-write reservations pinning the
///   root. A pre-durable-write FAILURE decrements; the binding is nulled ONLY
///   when it hits 0 (no holder left), so a co-holder's release can never strand
///   another in-flight leg. Normally returns to 0 once a leg settles — a `> 0`
///   row seen after a crash is a STALE in-flight reserve. It is NOT auto-cleared
///   at open (that would clobber a LIVE cross-process holder's ref); it is left
///   conservative-safe (`> 0` blocks the unbind guard, so
///   the binding is retained) and DIAGNOSABLE via [`crate::SettingsDb::trust_list`],
///   cleared only by the EXPLICIT [`crate::SettingsDb::trust_repair_stale_reserves`]
///   operator repair.
/// - `bound_durable` = 1 once ANY leg DURABLY mutated under the root (the
///   permanent TOFU pin). Once set, a later leg's `reserve_refs`-hits-0 release
///   NEVER unbinds — a failed subsequent edit cannot un-TOFU a root an artifact
///   already wrote to.
///
/// Both carry domain `CHECK`s (`reserve_refs >= 0`, `bound_durable IN (0,1)`)
/// as defense-in-depth. Like the v5 step, each `ALTER ADD COLUMN` is NOT
/// self-idempotent, so [`migrate`] guards EACH with its own `column_exists`
/// probe (a crash between the two ALTERs re-runs only the missing one). FROZEN
/// once shipped.
const DDL_V6_REFS: &str = r#"
ALTER TABLE trusted_paths ADD COLUMN reserve_refs INTEGER NOT NULL DEFAULT 0
    CHECK (reserve_refs >= 0);
"#;

/// The second half of the v6 step (see [`DDL_V6_REFS`]): the durable-pin flag.
/// Guarded independently so a crash between the two ADD COLUMNs recovers.
///
/// Existing BOUND rows (`artifact_id IS NOT NULL`) migrate as `bound_durable = 1`,
/// NOT the column's `0` default: such a binding comes predominantly from an
/// explicit `trust_bind` or a landed first-write — real, already-written claims —
/// and defaulting one to nondurable lets the next
/// acquire-then-pre-mutation-failure cycle unbind it (the `reserve_refs=0 AND
/// bound_durable=0` unbind guard fires) and hand the root to a rival. New/unbound
/// rows keep the `0` default.
///
/// NOT literally "durable by construction": a pre-v6 row is CAS-bound at ACQUIRE
/// time, so a crash-orphan (acquire-bound, crashed BEFORE the write) — and a
/// denied row that PRESERVED a prior `artifact_id` — also carry a non-null
/// `artifact_id` and thus migrate to `bound_durable = 1`, becoming a false-pin for
/// a root never written under. This is the CONSERVATIVE-SAFE direction (a false
/// pin locks rivals out — no authority hole; the opposite default would OPEN one),
/// reconcilable only by a manual `trust_bind` re-run — `hylla trust repair` never
/// clears a `bound_durable = 1` row. Accepted operator-surprise, not a correctness
/// hole.
///
/// The `ALTER` + backfill `UPDATE` are one unit: a crash between them would
/// leave the column added but the backfill unapplied, which the
/// `column_exists` guard then skips forever. The block carries no `BEGIN` of
/// its own — [`migrate`] already runs every step inside a transaction and a
/// nested `BEGIN` is a driver error.
const DDL_V6_DURABLE: &str = r#"
ALTER TABLE trusted_paths ADD COLUMN bound_durable INTEGER NOT NULL DEFAULT 0
    CHECK (bound_durable IN (0,1));
UPDATE trusted_paths SET bound_durable = 1 WHERE artifact_id IS NOT NULL;
"#;

/// The v7 DDL: the `gdd_sessions` table backing the GDD edit-session identity
/// registry — it closes the cross-shadow-session clobber. One row per WORKING
/// BAND (`(artifact_id, branch, band)` composite PK), pinning the FIRST identity
/// (`session_id` / `shadow_id`, either nullable) that writes it; a later write by
/// a DIFFERENT identity is a fail-loud conflict in [`crate::session`]. Band-keyed
/// (not identity-keyed) is load-bearing: the question asked is band→identity.
/// FROZEN once shipped.
const DDL_V7: &str = r#"
CREATE TABLE IF NOT EXISTS gdd_sessions (
    artifact_id TEXT NOT NULL,
    branch      TEXT NOT NULL,
    band        INTEGER NOT NULL,
    session_id  TEXT,
    shadow_id   TEXT,
    bound_at    TEXT NOT NULL,
    PRIMARY KEY (artifact_id, branch, band)
);
"#;

/// The v8 DDL: adds `gdd_sessions.generation` — the OWNER TOKEN that makes the
/// session-pin release a GENERATION-CONDITIONED delete, closing an ABA window.
/// A key-only clear can delete a LIVE successor's pin: request A binds a band,
/// fails early, and queues an ASYNC drop-clear; a same-identity request B then
/// re-binds/continues the band and lands rows; A's delayed key-only clear would
/// then erase B's live pin, handing the band to a rival. `bind_or_check` claims a
/// FRESH generation ATOMICALLY on every bind AND every same-identity continuation
/// (so B's claim invalidates A's captured generation), and the release clears
/// ONLY `WHERE generation = <captured>` — A's stale clear no-ops. `DEFAULT 0` back-
/// fills any v7 row (a pre-upgrade pin the next bind re-stamps). Guarded ADD COLUMN
/// (crash-replay idempotent). FROZEN once shipped.
const DDL_V8: &str = r#"
ALTER TABLE gdd_sessions ADD COLUMN generation INTEGER NOT NULL DEFAULT 0;
"#;

/// The v9 DDL: the `usage_skills` table backing Hylla's harness usage-skill store. One row per
/// skill `name` (PK), holding the rendered skill `content` (markdown, opaque to this crate) +
/// `updated_at`. Purely ADDITIVE (`CREATE TABLE IF NOT EXISTS`, self-idempotent — no guarded
/// ALTER), so a rolled-back or otherwise replayed step re-runs cleanly. `hylla skill install`
/// upserts the rendered onboarding skill here (the canonical editable copy) and also writes it
/// to an explicit `--dest`. FROZEN once shipped.
const DDL_V9: &str = r#"
CREATE TABLE IF NOT EXISTS usage_skills (
    name       TEXT PRIMARY KEY NOT NULL,
    content    TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
"#;

/// The v10 DDL: DROPS the plaintext `harness_profiles.env` column (env NAMES
/// persist, VALUES stay in env/keychain and never land on disk).
/// Runs only AFTER [`record_dropped_env_names`] has harvested the names.
///
/// Shape after the drop: 14 -> 13 columns; PK `prefix` SURVIVES, the
/// `timeout_ms > 0` CHECK SURVIVES, `mcp_seed` stays NULLABLE.
/// SQLite's `DROP COLUMN` rewrites the table, so those survivals are asserted,
/// not assumed. The column-level `CHECK (json_valid(env))` does NOT block the
/// drop on this engine — `dropped_env_column_replays_as_noop` executes this
/// exact ALTER, so no manual table rebuild is needed.
///
/// THE DROP DOES NOT ERASE. With `secure_delete=OFF` the sentinel value stays
/// readable at `offset=130091` at all four measurement points AFTER the drop
/// (`docs/evidence/D2A_V10_DELETE_MODE.txt` M4). Byte erasure comes from
/// [`enable_secure_delete`], never from this ALTER.
///
/// NOT self-idempotent — the bare replay measures as
/// `no such column: "env"` (`docs/evidence/D2A_V10_DELETE_MODE.txt` M5), so any
/// re-entry over an already-dropped column would hard-fail the db FOREVER — and
/// a file an older non-transactional build left dropped-but-unstamped is exactly
/// that. [`migrate`] therefore guards it with the same [`column_exists`] probe
/// as v5/v6/v8. FROZEN once shipped.
const DDL_V10_DROP_ENV: &str = r#"
ALTER TABLE harness_profiles DROP COLUMN env;
"#;

/// The v11 DDL: the REBUILT `harness_profiles` under its staging name, plus the
/// column copy. Collapses `prefix|cmd|headless_cmd|args` into `name` (PK) +
/// ONE `argv` JSON array: *calling an agent is JUST running a CLI
/// command*, and the split shape is structurally disjoint from
/// `hylla-harness/src/profile.rs`'s `Vec<String>` argv, and that crate's
/// `deny_unknown_fields` boundary makes every shipped row un-spawnable).
///
/// `argv` here is only the PLACEHOLDER `json_array(cmd)`; the real
/// `[cmd] ++ args` value is bound per row by [`collapse_profiles_to_argv`].
/// WHY not in SQL: argv ORDER is the entire semantic, and the only pure-SQL
/// prepend (`json_group_array` over a `UNION ALL` with an ordering column)
/// rests on aggregate input order, which SQLite does not guarantee. The whole
/// rebuild runs in ONE transaction, so the placeholder never ships.
///
/// `DROP TABLE IF EXISTS` first: reached only while the ORIGINAL table is still
/// intact (the `prefix` probe in [`collapse_profiles_to_argv`]), so any staging
/// residue is garbage, never data. `mcp_seed` NULLability and the
/// `timeout_ms > 0` CHECK are carried across deliberately — a rebuild silently
/// dropping a CHECK is invisible to a column count. FROZEN once shipped.
const DDL_V11: &str = r#"
DROP TABLE IF EXISTS harness_profiles_v11;

CREATE TABLE harness_profiles_v11 (
    name            TEXT PRIMARY KEY NOT NULL,
    argv            TEXT NOT NULL CHECK (json_valid(argv)),
    cwd             TEXT,
    config_dir      TEXT NOT NULL,
    mcp_seed        TEXT CHECK (mcp_seed IS NULL OR json_valid(mcp_seed)),
    output_mode     TEXT NOT NULL,
    timeout_ms      INTEGER NOT NULL CHECK (timeout_ms > 0),
    api_auth_mode   TEXT NOT NULL,
    api_key_env_var TEXT,
    api_base_url    TEXT,
    updated_at      TEXT NOT NULL
);

INSERT INTO harness_profiles_v11 (name, argv, cwd, config_dir, mcp_seed, output_mode,
    timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at)
SELECT prefix, json_array(cmd), cwd, config_dir, mcp_seed, output_mode,
    timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at
FROM harness_profiles;
"#;

/// The v12 DDL: `agent_routes`, the user-DECLARED binding from an
/// `agent_type` to the harness profile, model, sealed base policy and upstream
/// command a spawn uses. Without it every one of those bindings is a
/// compiled-in convention, which the hardcode-nothing rule forbids outright.
///
/// The column set is EXACTLY these nine, and its
/// ABSENCES are the load-bearing half. No `task_text`/`extra_seed_files`
/// (per-invocation, not per-route), no `agent_id` (per workflow × node), no
/// `pin_tools` (in-process), no `bind_gdd_identity` (derivable from the sealed
/// policy, so a column would be a second source of truth), and NO credentials
/// column OF ANY KIND INCLUDING A DISCRIMINANT — the auth mode already lives on
/// `harness_profiles.api_auth_mode`, and a value never lands on disk
/// (the secrets rule). `upstream_env_names` therefore holds variable NAMES only;
/// `lagom_core::UpstreamCommand` carries `env` VALUES, so persisting it whole
/// would reintroduce the leak the v10 step exists to have closed.
///
/// `base_policy_ref` names a lagom policy asset rather than embedding it: the
/// policy is loaded and SEALED at spawn, and a copy on this row could diverge
/// from the file the seal actually reads.
///
/// Additive `CREATE TABLE IF NOT EXISTS` — self-idempotent, so unlike v5/v6/v8
/// (`ALTER ADD COLUMN`) and v10 (`DROP COLUMN`) it needs no [`column_exists`]
/// guard: a rolled-back step re-enters cleanly. FROZEN once shipped.
const DDL_V12: &str = r#"
CREATE TABLE IF NOT EXISTS agent_routes (
    agent_type         TEXT PRIMARY KEY NOT NULL,
    kind               TEXT NOT NULL,
    profile_name       TEXT NOT NULL REFERENCES harness_profiles(name),
    model              TEXT NOT NULL,
    base_policy_ref    TEXT NOT NULL,
    upstream_command   TEXT NOT NULL,
    upstream_args      TEXT NOT NULL CHECK (json_valid(upstream_args)),
    upstream_env_names TEXT NOT NULL CHECK (json_valid(upstream_env_names)),
    updated_at         TEXT NOT NULL
);
"#;

/// The v13 DDL: the REBUILT `prompt_templates` under its staging name, keyed on
/// `(prompt_group, node_type, action)` (a prompt group is
/// a user-named, unbounded set, so the same `(node_type, action)` must be
/// declarable once per group).
///
/// SQLite cannot widen a PK in place, hence the rebuild. NO `UNIQUE(node_type,
/// action)` and no SQL `DEFAULT` on `prompt_group`: the first would refute the
/// axis by making two groups' rows collide, the second would assign surviving
/// rows to a group name nobody declared, out of a literal restated here rather
/// than the one [`crate::DEFAULT_PROFILE`] spells. The carried group is BOUND
/// per copy by [`regroup_prompt_templates`] for exactly that reason.
///
/// `DROP TABLE IF EXISTS` first, on the v11 argument: the staging name is only
/// reachable while the ORIGINAL is intact, so residue there is garbage, never
/// data. FROZEN once shipped.
const DDL_V13: &str = r#"
DROP TABLE IF EXISTS prompt_templates_v13;

CREATE TABLE prompt_templates_v13 (
    prompt_group TEXT NOT NULL,
    node_type    TEXT NOT NULL,
    action       TEXT NOT NULL,
    template     TEXT NOT NULL,
    updated_at   TEXT NOT NULL,
    PRIMARY KEY (prompt_group, node_type, action)
);
"#;

/// The v13 copy: every surviving row onto the reserved default group, whose
/// spelling is BOUND as `?1` from [`crate::DEFAULT_PROFILE`].
const V13_CARRY_SQL: &str = "INSERT INTO prompt_templates_v13 \
     (prompt_group, node_type, action, template, updated_at) \
     SELECT ?1, node_type, action, template, updated_at FROM prompt_templates";

/// True iff `table` exists, via `sqlite_master`. Backs the SURVIVOR probe of the
/// v13 rebuild, which cannot use [`column_exists`] on the vanished source.
fn table_exists(tx: &Transaction, table: &str) -> Result<bool, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [Value::Text(table.to_string())],
        )
        .seal()?;
    Ok(rows.next().is_some())
}

/// Rebuilds `prompt_templates` onto the `(prompt_group, node_type, action)` key,
/// carrying every surviving row onto [`crate::DEFAULT_PROFILE`].
///
/// THE GROUP IS BOUND, NEVER SPELLED: a literal in [`DDL_V13`] or an SQL
/// `DEFAULT` would be a second spelling of the reserved name, free to drift from
/// the one `ProfileName::parse` normalizes, and would silently file the user's
/// existing templates under a group they never declared.
///
/// THREE ENTRY STATES, all reachable, none a failure:
/// 1. source present — copy, drop, rename;
/// 2. source absent, staging present — a replay between the drop and the rename
///    (the v11 lesson: probe the SURVIVOR, since an absent source alone would
///    read as "already done" and lose the table forever);
/// 3. NEITHER present — a db that reached this step without the table at all,
///    which fixtures building only `settings` really do produce. Nothing to
///    carry either way, so the step MATERIALIZES the staging table and resumes.
///    Hard-failing here would refuse a file with no data to lose.
///
/// Takes the STEP's transaction: a nested `BEGIN` is a driver error, and the
/// rename must commit with the version stamp. Busy posture matches v11 — a
/// schema rebuild fails loud and the operator quiesces.
///
/// # Errors
/// Driver failures, including BUSY.
fn regroup_prompt_templates(tx: &Transaction) -> Result<(), SettingsError> {
    if table_exists(tx, "prompt_templates")? {
        tx.execute_batch(DDL_V13).seal()?;
        tx.execute(
            V13_CARRY_SQL,
            [Value::Text(crate::DEFAULT_PROFILE.as_str().to_string())],
        )
        .seal()?;
        tx.execute_batch("DROP TABLE prompt_templates").seal()?;
    } else if !table_exists(tx, "prompt_templates_v13")? {
        tx.execute_batch(DDL_V13).seal()?;
    }
    tx.execute_batch("ALTER TABLE prompt_templates_v13 RENAME TO prompt_templates")
        .seal()?;
    Ok(())
}

/// The v14 DDL: `summary_granularity`, the granularity at which each node type
/// is summarized, keyed on the same `(prompt_group, node_type)` group axis the
/// v13 template registry uses so one declared group carries both.
///
/// `granularity` is an OPAQUE user-declared string. NO `CHECK` enumerating
/// values and NO SQL `DEFAULT`: a compiled vocabulary would be Hylla deciding
/// the granularity, and a default would hand back a value nobody declared where
/// the repo owes a fail-loud miss.
///
/// The key is `(prompt_group, node_type)` and NOT node type alone, for the
/// reason the v13 rebuild widened its own PK: two groups must be able to
/// summarize the same node type differently.
///
/// Additive `CREATE TABLE IF NOT EXISTS` — self-idempotent, so unlike v5/v6/v8
/// (`ALTER ADD COLUMN`) and v10 (`DROP COLUMN`) it needs no [`column_exists`]
/// guard: a rolled-back step re-enters cleanly. FROZEN once shipped.
const DDL_V14: &str = r#"
CREATE TABLE IF NOT EXISTS summary_granularity (
    prompt_group TEXT NOT NULL,
    node_type    TEXT NOT NULL,
    granularity  TEXT NOT NULL,
    updated_at   TEXT NOT NULL,
    PRIMARY KEY (prompt_group, node_type)
);
"#;

/// The v15 DDL: `prompt_groups`, the registry of the group names the v13
/// template key and the v14 granularity key are filed under. A group exists
/// because it was CREATED, not because some row happens to reference it: a
/// template miss cannot otherwise distinguish an unknown group from a known
/// empty one.
///
/// `name` is an OPAQUE user-declared string. NO `CHECK` enumerating names and
/// NO SQL `DEFAULT`: a compiled vocabulary would be Hylla deciding which groups
/// may exist, and a default would mint a group nobody declared where the repo
/// owes a fail-loud miss.
///
/// No foreign key from `prompt_templates.prompt_group` to here: the referencing
/// tables are shipped shapes this step may not reshape, and SQLite enforces FKs
/// only under a pragma this connection does not own, so a declared key would
/// read as protection nobody applies. The referential refusal belongs to the
/// repo that deletes a group.
///
/// Additive `CREATE TABLE IF NOT EXISTS` — self-idempotent, so unlike v5/v6/v8
/// (`ALTER ADD COLUMN`) and v10 (`DROP COLUMN`) it needs no [`column_exists`]
/// guard: a rolled-back step re-enters cleanly. FROZEN once shipped.
const DDL_V15: &str = r#"
CREATE TABLE IF NOT EXISTS prompt_groups (
    name       TEXT PRIMARY KEY NOT NULL,
    updated_at TEXT NOT NULL
);
"#;

/// The v16 DDL: adds the nullable `deny_set_ref` column to `agent_routes`, the
/// builtin-tool deny set a route DECLARES. The v12 column set can express which
/// profile, model, sealed policy and upstream command a spawn uses and nothing
/// about which builtin tools it withholds, so that policy can only live as a
/// compiled constant, which the hardcode-nothing rule forbids.
///
/// It names a packaging asset rather than embedding a deny LIST, on the same
/// argument [`DDL_V12`] gives for `base_policy_ref`: the set is loaded at spawn,
/// and a copy on this row could diverge from the file the spawn actually reads.
///
/// NULLABLE and NO SQL `DEFAULT`, and that is the load-bearing half. NULL is
/// ABSENCE — a route that declared nothing — and it must stay distinguishable
/// from a route that declared something, or the compiled constant survives as a
/// silent fallback under a new name. A default would be Hylla assigning every
/// surviving route a tool policy its owner never wrote (the reason [`DDL_V14`]
/// and [`DDL_V15`] carry too). NO `CHECK` enumerating references either: which
/// assets may exist is the user's, and an unresolvable reference is a typed
/// refusal at the resolve layer, not a constraint that turns a bad declaration
/// into a migration failure.
///
/// UNLIKE the CREATE-IF-NOT-EXISTS steps, `ALTER TABLE ADD COLUMN` is NOT
/// self-idempotent (a re-run raises "duplicate column"), so [`migrate`] guards
/// it with a [`column_exists`] presence check — a crash between this ALTER and
/// its `user_version` stamp re-runs the step cleanly. FROZEN once shipped.
const DDL_V16: &str = r#"
ALTER TABLE agent_routes ADD COLUMN deny_set_ref TEXT;
"#;

/// The v17 DDL: `workflow_composites`, the durable home for a composite node
/// definition a USER wrote. The composites Hylla ships are packaging assets, so
/// without this table a developer cannot add one without a recompile — the
/// compiled-policy shape the hardcode-nothing rule forbids. With it the resolvable library is
/// `shipped ∪ stored` and STORED WINS ON NAME, which is what demotes the shipped
/// set from a constant to an overridable DEFAULT.
///
/// Its OWN table rather than a row in `workflow_defs`: that key is a workflow
/// `id` and its columns are a workflow ENVELOPE, so a composite filed there
/// would collide its name against an unrelated id space.
///
/// `name` is an OPAQUE user-declared string. NO `CHECK` enumerating names and
/// NO SQL `DEFAULT`, on the same argument [`DDL_V15`] gives for `prompt_groups`:
/// a compiled vocabulary of legal composite names would be Hylla deciding which
/// composites may exist — the exact decision this table exists to hand back —
/// and a default would mint a composite nobody declared.
///
/// `body` is `CHECK(json_valid(...))`-gated like [`DDL_V1`]'s workflow
/// `definition`: this layer guarantees well-formed bytes only. Whether the body
/// expands to the executable node kinds is a semantic gate one layer up, where the DAG
/// shape is visible.
///
/// Additive `CREATE TABLE IF NOT EXISTS` — self-idempotent, so unlike v5/v6/v8
/// (`ALTER ADD COLUMN`) and v10 (`DROP COLUMN`) it needs no [`column_exists`]
/// guard: a rolled-back step re-enters cleanly. FROZEN once shipped.
const DDL_V17: &str = r#"
CREATE TABLE IF NOT EXISTS workflow_composites (
    name       TEXT PRIMARY KEY NOT NULL,
    body       TEXT NOT NULL CHECK(json_valid(body)),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
"#;

/// The v18 DDL: the workflow event VOCABULARY — `workflow_board_columns` and
/// `workflow_event_names`, the open registries an event name and a kanban
/// column must be declared in before the engine will emit or fold them. A
/// compiled enum would be Hylla deciding which events and columns may exist;
/// these tables hand that decision to the user and let an undeclared name be
/// refused loudly one layer up.
///
/// `name` columns are OPAQUE strings — no `CHECK` enumerating them, on the
/// argument [`DDL_V15`] gives. `scope` is likewise opaque here; its typed
/// meaning lives in `hylla-workflow`, which refuses a scope it cannot read.
/// `board_column` is NULLABLE: NULL is an event that moves no step. It is a
/// foreign key with the default NO ACTION, so retiring a column still named by
/// an event fails loud rather than stranding the event on a column that no
/// longer exists.
///
/// `uuid` is minted by an expression `DEFAULT` so every row carries one without
/// a dependency this crate does not have: RFC 4122 v4 shape, version nibble `4`,
/// variant nibble drawn from `89ab`.
///
/// The seed rows ARE the shipped default definition: the names and columns the
/// engine emitted before the vocabulary was declarable, so an upgraded file
/// behaves as it did. `INSERT OR IGNORE` keeps a replayed step from clobbering a
/// row the user already redeclared. FROZEN once shipped.
const DDL_V18: &str = r#"
CREATE TABLE IF NOT EXISTS workflow_board_columns (
    name     TEXT PRIMARY KEY NOT NULL CHECK(length(name) > 0),
    position INTEGER NOT NULL,
    uuid     TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))))
);
CREATE TABLE IF NOT EXISTS workflow_event_names (
    name         TEXT PRIMARY KEY NOT NULL CHECK(length(name) > 0),
    scope        TEXT NOT NULL CHECK(length(scope) > 0),
    board_column TEXT REFERENCES workflow_board_columns(name),
    uuid         TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))))
);
INSERT OR IGNORE INTO workflow_board_columns (name, position) VALUES
    ('backlog', 0),
    ('ready', 1),
    ('running', 2),
    ('blocked', 3),
    ('waiting_on_human', 4),
    ('failed', 5),
    ('skipped', 6),
    ('done', 7);
INSERT OR IGNORE INTO workflow_event_names (name, scope, board_column) VALUES
    ('run_started', 'run', NULL),
    ('run_failed', 'run', NULL),
    ('run_cancelled', 'run', NULL),
    ('workflow_completed', 'run', NULL),
    ('step_scheduled', 'step', 'ready'),
    ('step_started', 'step', 'running'),
    ('step_completed', 'step', 'done'),
    ('step_failed', 'step', 'failed'),
    ('step_retrying', 'step', 'ready'),
    ('step_skipped', 'step', 'skipped'),
    ('gate_passed', 'gate', 'ready'),
    ('gate_blocked', 'gate', 'blocked'),
    ('human_gate_waiting', 'gate', 'waiting_on_human'),
    ('human_gate_resumed', 'gate', 'running'),
    ('qa_failed_repeated', 'verification', NULL),
    ('audit_discrepancy', 'verification', NULL),
    ('fusion_panel_completed', 'fusion', NULL),
    ('fusion_degraded', 'fusion', NULL),
    ('agent_spawned', 'agent', NULL),
    ('agent_promoted_to_audit', 'agent', NULL);
"#;

/// The v19 DDL: `workflow_events.caused_by`, the id of the event that caused
/// this one. Ordering is not causality — an output-driven loop reproduces
/// "event preceded activation" exactly — so only a recorded id can answer why
/// a step ran.
///
/// NULLABLE with no `DEFAULT`: a row written before the column existed has no
/// recorded cause, and inventing one would be a false join. `REFERENCES` the
/// log itself so a cause that was never logged is refused at the write rather
/// than stored as a dangling join; the log is append-only, so the reference
/// can never be orphaned by a delete. The index serves the "what did event X
/// cause" query without a full scan.
///
/// `ALTER ADD COLUMN` is not self-idempotent, so [`migrate`] guards it with a
/// [`column_exists`] probe; the index is `IF NOT EXISTS`. FROZEN once shipped.
const DDL_V19_COLUMN: &str = r#"
ALTER TABLE workflow_events ADD COLUMN caused_by TEXT REFERENCES workflow_events(id);
"#;

/// The second half of the v19 step (see [`DDL_V19_COLUMN`]).
const DDL_V19_INDEX: &str = r#"
CREATE INDEX IF NOT EXISTS idx_workflow_events_caused_by ON workflow_events (caused_by, id);
"#;

/// The v20 DDL: `workflow_gates`, the durable continuation state of a run
/// suspended at a declared human gate, plus the seeded `human_gate_expired`
/// event the engine logs when a gate's declared timeout lapses.
///
/// A suspended run holds no process, so this row is what a restart resumes
/// from; `(run_id, step_key)` is the PK because a gate is one step of one run.
/// `status` enumerates the engine's own settlement states — NOT a user
/// vocabulary — so a `CHECK` is the honest shape. Both event columns
/// `REFERENCES` the append-only log, so a gate can never cite an event that was
/// not logged. `human_gate_expired` moves no card (NULL column): the events the
/// declared expiry action produces do.
///
/// Additive `CREATE TABLE IF NOT EXISTS` + `INSERT OR IGNORE` — self-idempotent.
/// FROZEN once shipped.
const DDL_V20: &str = r#"
CREATE TABLE IF NOT EXISTS workflow_gates (
    run_id        TEXT NOT NULL CHECK(length(run_id) > 0),
    step_key      TEXT NOT NULL CHECK(length(step_key) > 0),
    workflow_id   TEXT NOT NULL,
    recipient     TEXT NOT NULL CHECK(length(recipient) > 0),
    timeout_ms    INTEGER NOT NULL CHECK(timeout_ms > 0),
    deadline_ms   INTEGER NOT NULL,
    on_expiry     TEXT NOT NULL CHECK(json_valid(on_expiry)),
    waiting_event TEXT NOT NULL REFERENCES workflow_events(id),
    status        TEXT NOT NULL CHECK(status IN ('waiting', 'answered', 'expired')),
    answer        TEXT CHECK(answer IS NULL OR json_valid(answer)),
    settled_event TEXT REFERENCES workflow_events(id),
    uuid          TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))),
    PRIMARY KEY (run_id, step_key)
);
CREATE INDEX IF NOT EXISTS idx_workflow_gates_waiting ON workflow_gates (status, deadline_ms);
INSERT OR IGNORE INTO workflow_event_names (name, scope, board_column) VALUES
    ('human_gate_expired', 'gate', NULL);
"#;

/// The v21 DDL: `workflow_run_replay`, the REPLAY BINDING of a workflow run —
/// the `hook_seed` it was driven with and the SHA-256 of the exact definition it
/// executed.
///
/// A resume that re-keys either one silently diverges from the run it claims
/// to continue: a different seed re-keys every conditional's cache, a changed
/// definition runs steps nobody suspended. Keyed by RUN, not by gate: the row is
/// written BEFORE the run is driven, so every gate the run can open already has
/// a binding to be checked against, and no crash between opening a gate and
/// recording a binding can leave a gate nothing can check.
///
/// `hook_seed` is a `u64` stored bit-for-bit in SQLite's signed INTEGER.
///
/// Additive `CREATE TABLE IF NOT EXISTS` — self-idempotent. FROZEN once shipped.
const DDL_V21: &str = r#"
CREATE TABLE IF NOT EXISTS workflow_run_replay (
    run_id          TEXT PRIMARY KEY NOT NULL CHECK(length(run_id) > 0),
    hook_seed       INTEGER NOT NULL,
    definition_hash TEXT NOT NULL CHECK(length(definition_hash) > 0),
    uuid            TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))))
);
"#;

/// The first v22 column: `lsp_servers.install_hint`, the declared command a user
/// runs to install the primary server, so a missing server's error can say how
/// to fix it. NULLABLE: a row registered without one declares no hint, and
/// inventing one would be a false instruction.
///
/// `ALTER ADD COLUMN` is not self-idempotent, so [`migrate`] guards each v22
/// column with a [`column_exists`] probe. FROZEN once shipped.
const DDL_V22_INSTALL_HINT: &str = r#"
ALTER TABLE lsp_servers ADD COLUMN install_hint TEXT CHECK (install_hint IS NULL OR length(install_hint) > 0);
"#;

/// The second v22 column: `lsp_servers.fallbacks`, the ORDERED candidates tried
/// after the primary `command`, each `{command, args, install_hint}`. A JSON
/// array because order is the declaration; `'[]'` = no fallback.
const DDL_V22_FALLBACKS: &str = r#"
ALTER TABLE lsp_servers ADD COLUMN fallbacks TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(fallbacks));
"#;

/// The v22 table: `unit_kind_rules`, the per-language declaration of which
/// parser node kinds are embedded units, summary-only containers, or graph-only.
///
/// `(language, kind)` is the PK, so one kind carries exactly one class. `class`
/// enumerates the three classes the ingest model itself defines — not a user
/// vocabulary — so a `CHECK` is the honest shape; languages and kinds stay
/// opaque. Rows are shipped by the explicit seed, never here, so a user's
/// removal of a row is not undone by a replayed step. Additive and
/// self-idempotent. FROZEN once shipped.
const DDL_V22_UNIT_RULES: &str = r#"
CREATE TABLE IF NOT EXISTS unit_kind_rules (
    language   TEXT NOT NULL CHECK(length(language) > 0),
    kind       TEXT NOT NULL CHECK(length(kind) > 0),
    class      TEXT NOT NULL CHECK(class IN ('unit', 'container', 'graph_only')),
    updated_at TEXT NOT NULL,
    uuid       TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))),
    PRIMARY KEY (language, kind)
);
"#;

/// The v23 table: `shipped_seed_rows`, one row per shipped-default key ever
/// written, per seed set (`unit_kind_rules`, `lsp_servers`).
///
/// Insert-if-absent alone cannot tell "never seeded" from "the user removed
/// it", so a removal would be undone on the next open. A per-key record, not a
/// per-set version, because a later release adding one row must insert exactly
/// that row and nothing the user already removed. Additive and
/// self-idempotent. FROZEN once shipped.
const DDL_V23_SEEDED: &str = r#"
CREATE TABLE IF NOT EXISTS shipped_seed_rows (
    seed_set   TEXT NOT NULL CHECK(length(seed_set) > 0),
    seed_key   TEXT NOT NULL CHECK(length(seed_key) > 0),
    seeded_at  TEXT NOT NULL,
    uuid       TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))),
    PRIMARY KEY (seed_set, seed_key)
);
"#;

/// The v24 table: `unit_language_rules`, the per-language half of the unit-rule
/// declaration — today whether the language's code is ingested only with a
/// runnable language server.
///
/// Per language, not per `(language, kind)`, because a server is a property of
/// the language. Rows are shipped by the explicit seed, never here, so a
/// user's edit is not undone by a replayed step. Additive and self-idempotent.
/// FROZEN once shipped.
const DDL_V24_UNIT_LANGUAGES: &str = r#"
CREATE TABLE IF NOT EXISTS unit_language_rules (
    language        TEXT PRIMARY KEY NOT NULL CHECK(length(language) > 0),
    requires_server INTEGER NOT NULL CHECK(requires_server IN (0, 1)),
    updated_at      TEXT NOT NULL,
    uuid            TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))))
);
"#;

/// The v25 rewrite: the JavaScript/TSX/TypeScript `lsp_servers` rows still
/// holding the prior shipped `typescript-language-server` declaration move to
/// TypeScript 7's own server, `tsc --lsp --stdio`.
///
/// `typescript-language-server` drives `tsserver`, which TypeScript 7 no longer
/// ships, so the prior default cannot start against a current install. The
/// seed never rewrites a key it already wrote, so without this step every
/// existing file keeps the dead default. The `WHERE` matches the prior shipped
/// value byte for byte — command, args, hint, no fallbacks, no root markers — so
/// a row the user edited in any column is left as the user left it; a removed
/// row stays removed. `?1` is the stamp. Self-idempotent: a rewritten row no
/// longer matches. FROZEN once shipped.
const DDL_V25_TSC_LSP: &str = r#"
UPDATE lsp_servers
   SET command = 'tsc', args = '["--lsp","--stdio"]',
       install_hint = 'npm install -g typescript@7', updated_at = ?1
 WHERE language IN ('javascript', 'tsx', 'typescript')
   AND command = 'typescript-language-server'
   AND args = '["--stdio"]'
   AND install_hint = 'npm install -g typescript-language-server typescript'
   AND fallbacks = '[]'
   AND root_markers IS NULL
"#;

/// The v26 table: `enrichment_claims`, one row per node an enrichment caller
/// holds off the shared ready frontier until its lease expires.
///
/// Coordination, not completion: a summary is durable on the node itself, so a
/// lost row costs at most a duplicated unit, never a lost summary. Per node
/// rather than per unit, because a cycle's members complete one submission at a
/// time and each releases only itself. Expiry is a stored instant compared at
/// read time, so a restart keeps a live lease and re-offers a lapsed one with no
/// sweep. Additive and self-idempotent. FROZEN once shipped.
const DDL_V26_ENRICHMENT_CLAIMS: &str = r#"
CREATE TABLE IF NOT EXISTS enrichment_claims (
    artifact_id   TEXT NOT NULL CHECK(length(artifact_id) > 0),
    branch        TEXT NOT NULL CHECK(length(branch) > 0),
    node_id       TEXT NOT NULL CHECK(length(node_id) > 0),
    claim_id      TEXT NOT NULL CHECK(length(claim_id) > 0),
    caller        TEXT NOT NULL CHECK(length(caller) > 0),
    claimed_at_ms INTEGER NOT NULL,
    expires_at_ms INTEGER NOT NULL CHECK(expires_at_ms > claimed_at_ms),
    uuid          TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6)))),
    PRIMARY KEY (artifact_id, branch, node_id)
);
"#;

/// The v27 columns: the container a language forms ABOVE its files — the
/// language's own word for it and how its members group.
///
/// Nullable together: a language declaring neither forms no container, which is
/// how a language whose grouping Hylla cannot yet form stays honest instead of
/// borrowing another language's rule. Rows are written by the seed, never here.
/// Non-idempotent `ALTER`, so each column probes its own presence. FROZEN once
/// shipped.
const DDL_V27_CONTAINER_KIND: &str = r#"
ALTER TABLE unit_language_rules ADD COLUMN container_kind TEXT;
"#;

const DDL_V27_CONTAINER_SCOPE: &str = r#"
ALTER TABLE unit_language_rules ADD COLUMN container_scope TEXT;
"#;

/// The v28 fill: the shipped C, C++ and Go `lsp_servers` rows whose
/// `root_markers` is still NULL receive the project files their server loads a
/// project from.
///
/// WHY a migration and not a seed edit: the seed records one key per language
/// and never writes that key again, so a marker added to the shipped JSON
/// reaches a FRESH file only. Without this step every existing settings.db —
/// the developer's own included — keeps an unspecified layout and the gate stays
/// inert exactly where code already exists.
///
/// `root_markers IS NULL` is the decisive clause and carries the whole safety
/// argument: NULL is the "unspecified" sentinel, DISTINCT from `'[]'`, which is
/// a user's explicit "this language needs no layout". A user who declared either
/// their own markers or none at all is untouched; only the unanswered case is
/// answered. `command`/`args`/`fallbacks` pin the row to the shipped
/// declaration, so a swapped server keeps whatever its declarer chose.
/// `install_hint` is deliberately NOT matched: it is orthogonal to layout, and a
/// row seeded before v22 carries NULL there.
///
/// `?1` is the stamp. Self-idempotent: a filled row no longer matches. FROZEN
/// once shipped.
const DDL_V28_CLANGD_MARKERS: &str = r#"
UPDATE lsp_servers
   SET root_markers = '["compile_commands.json","build/compile_commands.json","compile_flags.txt"]',
       updated_at = ?1
 WHERE language IN ('c', 'cpp')
   AND root_markers IS NULL
   AND command = 'clangd'
   AND args = '[]'
   AND fallbacks = '[]'
"#;

const DDL_V28_GOPLS_MARKERS: &str = r#"
UPDATE lsp_servers
   SET root_markers = '["go.mod","go.work"]', updated_at = ?1
 WHERE language = 'go'
   AND root_markers IS NULL
   AND command = 'gopls'
   AND args = '[]'
   AND fallbacks = '[]'
"#;

/// The first v29 column: `lsp_servers.initialization_options`, the
/// `initializationOptions` member of the `initialize` handshake, held for the
/// PRIMARY candidate (a fallback carries its own inside `fallbacks`).
///
/// NULLABLE, and NULL omits the member — which is the wire Hylla sent before
/// this column existed, so an unmigrated file and a silent declaration behave
/// alike. `json_valid` only, never a shape: the shape belongs to the server, so
/// validating one here would compile a policy in.
const DDL_V29_INIT_OPTIONS: &str = r#"
ALTER TABLE lsp_servers ADD COLUMN initialization_options TEXT CHECK (initialization_options IS NULL OR json_valid(initialization_options));
"#;

/// The second v29 column: `lsp_servers.send_process_id`, whether `initialize`
/// carries this process's id or `null`.
///
/// DEFAULT 1, because a server given a live pid is what every release so far
/// sent; a server in another pid namespace reads the host's pid as already
/// dead and needs 0.
///
/// `ALTER ADD COLUMN` is not self-idempotent, so [`migrate`] guards each v29
/// column with a [`column_exists`] probe. FROZEN once shipped.
const DDL_V29_SEND_PROCESS_ID: &str = r#"
ALTER TABLE lsp_servers ADD COLUMN send_process_id INTEGER NOT NULL DEFAULT 1 CHECK (send_process_id IN (0, 1));
"#;

/// The v30 DDL: `artifact_roots`, the checkout an artifact@branch was last
/// ingested from.
///
/// A path id is relative to the ARTIFACT root, so nothing in the
/// corpus names a directory on this machine — which is the point, and which
/// leaves every disk-touching surface (GDD) with no way back to the file. The
/// anchor belongs HERE rather than in the corpus: it is machine-local state, and
/// a corpus carrying it would stop being portable for exactly the reason the
/// ruling made ids relative.
///
/// `root` is absolute (the write path refuses a relative one). One row per
/// `(artifact_id, branch)`: a branch is a line of development with its own
/// checkout, and a re-ingest from elsewhere REPLACES the row rather
/// than accumulating candidates a reader would have to choose between.
/// Additive `CREATE TABLE IF NOT EXISTS` — self-idempotent. FROZEN once shipped.
const DDL_V30_ARTIFACT_ROOTS: &str = r#"
CREATE TABLE IF NOT EXISTS artifact_roots (
    artifact_id TEXT NOT NULL,
    branch      TEXT NOT NULL,
    root        TEXT NOT NULL,
    recorded_at TEXT NOT NULL,
    PRIMARY KEY (artifact_id, branch)
);
"#;

/// The [`NOTICES_STEP`] write: the shipped `notices` row, never replacing one
/// already there. `?1` the key, `?2` the shipped body, `?3` the timestamp.
/// Self-idempotent. FROZEN once shipped.
const DDL_NOTICES_DEFAULT: &str = r#"
INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
ON CONFLICT(key) DO NOTHING
"#;

/// The [`NEEDS_HUMAN_STEP`] column: `workflow_board_columns.needs_human`, whether a
/// board card entering the column asks the developer — a phone push and a question
/// he can answer. `0` default: a column declared before it asked nobody. FROZEN once
/// shipped.
const DDL_NEEDS_HUMAN: &str = r#"
ALTER TABLE workflow_board_columns ADD COLUMN needs_human INTEGER NOT NULL DEFAULT 0
    CHECK (needs_human IN (0, 1));
"#;

/// The [`NEEDS_HUMAN_STEP`] seed: the shipped column that means "needs you" asks.
/// A seeded default like the v18 rows, and the user may turn it off. FROZEN once
/// shipped.
const DDL_NEEDS_HUMAN_SEED: &str = r#"
UPDATE workflow_board_columns SET needs_human = 1 WHERE name = 'waiting_on_human';
"#;

/// The [`COLUMN_LABEL_STEP`] column: `workflow_board_columns.label`, the words a
/// board shows for the column. Its `name` is an id that cards and events store,
/// so it cannot be reworded; the label can. NULL is a column declared with no
/// label, which a board shows by its name. FROZEN once shipped.
const DDL_COLUMN_LABEL: &str = r#"
ALTER TABLE workflow_board_columns ADD COLUMN label TEXT
    CHECK (label IS NULL OR length(trim(label)) > 0);
"#;

/// The [`COLUMN_LABEL_STEP`] seed: plain words for the shipped columns. A seeded
/// default like the v18 rows, and the user may reword any of them. Only a row
/// with no label is written, so a column the user declared under a shipped name
/// keeps whatever it holds. FROZEN once shipped.
const DDL_COLUMN_LABEL_SEED: &str = r#"
UPDATE workflow_board_columns SET label = CASE name
    WHEN 'backlog' THEN 'Backlog'
    WHEN 'ready' THEN 'Ready'
    WHEN 'running' THEN 'Running'
    WHEN 'blocked' THEN 'Blocked'
    WHEN 'waiting_on_human' THEN 'Waiting on you'
    WHEN 'failed' THEN 'Failed'
    WHEN 'skipped' THEN 'Skipped'
    WHEN 'done' THEN 'Done'
END
WHERE label IS NULL
  AND name IN ('backlog', 'ready', 'running', 'blocked', 'waiting_on_human',
               'failed', 'skipped', 'done');
"#;

/// The [`PHONE_LINK_RECHECK_STEP`] step: a `phone_link` row written before `tuning.settings_recheck_ms`
/// existed gains the shipped value, written into the row where the panel and
/// MCP show it. Without it every such row reads as corrupt and the link goes
/// off. A row with no `tuning` object is left as it is: it is corrupt either
/// way, and filling one field would not make it whole. `?1` the value, `?2`
/// the timestamp. Self-idempotent. FROZEN once shipped.
const DDL_PHONE_LINK_RECHECK: &str = r#"
UPDATE settings
   SET value = json_set(value, '$.tuning.settings_recheck_ms', ?1),
       updated_at = ?2
 WHERE key = 'phone_link'
   AND json_type(value, '$.tuning') = 'object'
   AND json_type(value, '$.tuning.settings_recheck_ms') IS NULL
"#;

/// The [`PHONE_LINK_REPAINT_STEP`] step: as [`DDL_PHONE_LINK_RECHECK`], for
/// `tuning.repaint_hold_ms`. `?1` the value, `?2` the timestamp.
/// Self-idempotent. FROZEN once shipped.
const DDL_PHONE_LINK_REPAINT: &str = r#"
UPDATE settings
   SET value = json_set(value, '$.tuning.repaint_hold_ms', ?1),
       updated_at = ?2
 WHERE key = 'phone_link'
   AND json_type(value, '$.tuning') = 'object'
   AND json_type(value, '$.tuning.repaint_hold_ms') IS NULL
"#;

/// The [`PHONE_LINK_REPLAY_STEP`] step: a `phone_link` row still holding
/// 262144, the replay size every earlier release shipped, takes the size this
/// release ships, so a shipped default change reaches an existing install. Any
/// other value is a size the user chose and is left as it is. `?1` the value,
/// `?2` the timestamp. Self-idempotent. FROZEN once shipped: the old size is
/// history, so it is written here, never read from the seed.
const DDL_PHONE_LINK_REPLAY: &str = r#"
UPDATE settings
   SET value = json_set(value, '$.tuning.replay_ring_bytes', ?1),
       updated_at = ?2
 WHERE key = 'phone_link'
   AND json_type(value, '$.tuning.replay_ring_bytes') = 'integer'
   AND json_extract(value, '$.tuning.replay_ring_bytes') = 262144
"#;

/// The [`LSP_IN_FLIGHT_STEP`] step: an `lsp.session_pool` row saved before
/// `query_in_flight` existed takes the shipped window, so an existing install
/// keeps reading cleanly; a row that still lacks it is refused by name. `?1`
/// the value, `?2` the timestamp. Self-idempotent. FROZEN once shipped.
const DDL_LSP_IN_FLIGHT: &str = r#"
UPDATE settings
   SET value = json_set(value, '$.query_in_flight', ?1),
       updated_at = ?2
 WHERE key = 'lsp.session_pool'
   AND json_type(value) = 'object'
   AND json_type(value, '$.query_in_flight') IS NULL
"#;

/// The [`LSP_QUERY_WAIT_STEP`] step, once per field: an `lsp.session_bounds`
/// row still holding 30000, the value every earlier release shipped for
/// `call_timeout_ms` and `query_deadline_ms`, takes the value this release
/// ships, so a shipped default change reaches an existing install. Any other
/// value is one the user chose and is left as it is. `?1` the JSON path, `?2`
/// the value, `?3` the timestamp. Self-idempotent. FROZEN once shipped: the
/// old value is history, so it is written here, never read from the seed.
const DDL_LSP_QUERY_WAIT: &str = r#"
UPDATE settings
   SET value = json_set(value, ?1, ?2),
       updated_at = ?3
 WHERE key = 'lsp.session_bounds'
   AND json_type(value, ?1) = 'integer'
   AND json_extract(value, ?1) = 30000
"#;

/// The [`LSP_POOL_IDLE_STEP`] step: an `lsp.session_pool` row that is still
/// exactly the body earlier releases shipped (idle 600000, 4 warm branches, 4
/// servers queried, 8 requests in flight, no other key) takes the idle time this
/// release ships. The first pool seed lacked `query_in_flight`; the
/// [`LSP_IN_FLIGHT_STEP`] step has written 8 into it before this step runs, so
/// it reads as the same body; that 8 is the seed's `query_in_flight`, which
/// that step reads, and a test pins the two together. A row with any field the
/// user changed is theirs and is left as it is. `?1` the value
/// ([`LSP_POOL_IDLE_MS`]), `?2` the timestamp. Self-idempotent. FROZEN once
/// shipped: the old body and the new value are history, so both are written
/// here, never read from the seed. `json_each` has a `value` column of its
/// own, so the row's is named by its table.
const DDL_LSP_POOL_IDLE: &str = r#"
UPDATE settings
   SET value = json_set(value, '$.idle_timeout_ms', ?1),
       updated_at = ?2
 WHERE key = 'lsp.session_pool'
   AND CASE WHEN json_valid(value) THEN
       json_type(value) = 'object'
       AND (SELECT count(*) FROM json_each(settings.value)) = 4
       AND json_type(value, '$.idle_timeout_ms') = 'integer'
       AND json_extract(value, '$.idle_timeout_ms') = 600000
       AND json_type(value, '$.max_idle_sessions') = 'integer'
       AND json_extract(value, '$.max_idle_sessions') = 4
       AND json_type(value, '$.query_parallelism') = 'integer'
       AND json_extract(value, '$.query_parallelism') = 4
       AND json_type(value, '$.query_in_flight') = 'integer'
       AND json_extract(value, '$.query_in_flight') = 8
   ELSE 0 END
"#;

/// The idle time the [`LSP_POOL_IDLE_STEP`] step writes: two hours.
const LSP_POOL_IDLE_MS: i64 = 7_200_000;

/// The [`CONDITIONAL_EVALUATING_STEP`] step: the shipped event a conditional
/// logs when it begins to check its predicates. Scope `gate`, as the
/// `gate_passed` the same conditional logs next; NULL column, so it moves no
/// card. `INSERT OR IGNORE` keeps a row of that name the user declared first.
/// Self-idempotent. FROZEN once shipped.
const DDL_CONDITIONAL_EVALUATING: &str = r#"
INSERT OR IGNORE INTO workflow_event_names (name, scope, board_column) VALUES
    ('conditional_evaluating', 'gate', NULL);
"#;

/// The [`COMMAND_TABLES_DROP_STEP`] step: the three tables the
/// [`COMMAND_CONTINUATION_STEP`] step made, which nothing reads or writes.
/// The two that reference `command_continuations` go first, so a row in them
/// never holds up the drop of the one they reference; the
/// `command_outbox_request` index goes with its table. Self-idempotent.
/// FROZEN once shipped.
const DDL_DROP_COMMAND_TABLES: &str = r#"
DROP TABLE IF EXISTS command_reattach_operations;
DROP TABLE IF EXISTS command_outbox;
DROP TABLE IF EXISTS command_continuations;
"#;

/// The [`TERMINAL_SESSIONS_STEP`] step, once per field: a `terminal.sessions`
/// row saved before the field existed takes the shipped value, so an existing
/// install keeps reading cleanly and can see and edit it; a row that holds the
/// field keeps its own. `?1` the JSON path, `?2` the value, `?3` the
/// timestamp. Self-idempotent. FROZEN once shipped.
const DDL_TERMINAL_SESSIONS_FIELD: &str = r#"
UPDATE settings
   SET value = json_set(value, ?1, ?2),
       updated_at = ?3
 WHERE key = 'terminal.sessions'
   AND json_type(value) = 'object'
   AND json_type(value, ?1) IS NULL
"#;

/// The [`PHONE_LINK_REPAINT_WAIT_STEP`] step: a `phone_link` row saved before
/// `tuning.repaint_wait_limit_ms` existed takes the shipped value, or its own
/// `repaint_hold_ms` where that is longer, since a wait under the hold is
/// refused. A row that holds the field keeps its own; one that is not a JSON
/// object with a `tuning` object is left to the read path, which names it.
/// `?1` the shipped value, `?2` the timestamp. Self-idempotent. FROZEN once
/// shipped.
const DDL_PHONE_LINK_REPAINT_WAIT: &str = r#"
UPDATE settings
   SET value = json_set(
           value,
           '$.tuning.repaint_wait_limit_ms',
           CASE
               WHEN json_type(value, '$.tuning.repaint_hold_ms') = 'integer'
                AND json_extract(value, '$.tuning.repaint_hold_ms') > ?1
               THEN json_extract(value, '$.tuning.repaint_hold_ms')
               ELSE ?1
           END
       ),
       updated_at = ?2
 WHERE key = 'phone_link'
   AND CASE WHEN json_valid(value) THEN
       json_type(value, '$.tuning') = 'object'
       AND json_type(value, '$.tuning.repaint_wait_limit_ms') IS NULL
   ELSE 0 END
"#;

/// The [`PHONE_LINK_PARTS_STEP`] step, once per field: a `phone_link` row
/// saved before the field existed takes the shipped value, so an existing
/// install keeps reading cleanly; a row that holds the field keeps its own.
/// `?1` the JSON path, `?2` the value, `?3` the timestamp. Self-idempotent.
/// FROZEN once shipped.
const DDL_PHONE_LINK_PARTS_FIELD: &str = r#"
UPDATE settings
   SET value = json_set(value, ?1, ?2),
       updated_at = ?3
 WHERE key = 'phone_link'
   AND json_type(value, '$.tuning') = 'object'
   AND json_type(value, ?1) IS NULL
"#;

/// The [`WORKBENCH_CHOSEN_STEP`] step: a `ui.workbench` row saved before
/// `chosen` existed takes its showing views as each sidebar's choice, the most
/// the row knows of what the person chose, so an existing install keeps
/// reading cleanly; a row that holds `chosen` keeps its own. `?1` the
/// timestamp. Self-idempotent. FROZEN once shipped.
const DDL_WORKBENCH_CHOSEN: &str = r#"
UPDATE settings
   SET value = json_set(value, '$.chosen', json(json_extract(value, '$.active'))),
       updated_at = ?1
 WHERE key = 'ui.workbench'
   AND json_type(value) = 'object'
   AND json_type(value, '$.active') = 'object'
   AND json_type(value, '$.chosen') IS NULL
"#;

/// The [`LSP_PRIVATE_HOME_STEP`] column: `lsp_servers.private_home`, whether
/// the PRIMARY candidate runs with a home directory of its own. DEFAULT 0,
/// because every server so far inherited Hylla's home. FROZEN once shipped.
const DDL_LSP_PRIVATE_HOME: &str = r#"
ALTER TABLE lsp_servers ADD COLUMN private_home INTEGER NOT NULL DEFAULT 0
    CHECK (private_home IN (0, 1));
"#;

/// The [`LSP_WORKSPACE_STEP`] column: `lsp_servers.workspace`, the PRIMARY
/// candidate's JSON declaration of what its workspace copy needs and how it is
/// told its projects. NULL, because no server so far declared either. FROZEN
/// once shipped.
const DDL_LSP_WORKSPACE: &str = r#"
ALTER TABLE lsp_servers ADD COLUMN workspace TEXT
    CHECK (workspace IS NULL OR json_valid(workspace));
"#;

/// The [`LSP_QUERY_BOUNDS_STEP`] column: `lsp_servers.query_bounds`, the
/// PRIMARY candidate's own JSON limits on a code-navigation query. NULL, which
/// keeps the session-wide limits every server had before. FROZEN once shipped.
const DDL_LSP_QUERY_BOUNDS: &str = r#"
ALTER TABLE lsp_servers ADD COLUMN query_bounds TEXT
    CHECK (query_bounds IS NULL OR json_valid(query_bounds));
"#;

/// The [`FILE_TRUST_OWN_ATTACH_STEP`] column: `file_trust.own_attach`, 1 when
/// a "trusted" row records the person attaching the file themselves. A row
/// that predates the column reads 0, an old per-file answer, so a folder
/// marked "don't trust" now holds it back: the safer reading when the source
/// is not known. FROZEN once shipped.
const DDL_FILE_TRUST_OWN_ATTACH: &str = r#"
ALTER TABLE file_trust ADD COLUMN own_attach INTEGER NOT NULL DEFAULT 0
    CHECK (own_attach IN (0, 1));
"#;

/// The [`BOARD_CONTROL_STEP`] registries: the colours a board offers, the
/// kinds a card may be, and the labels a thread entry may carry. Each is the
/// user's: seeded below, every row editable.
/// A kind's or a label's colour must be an offered colour, so a colour still in
/// use cannot be withdrawn. FROZEN once shipped.
fn board_registries_ddl() -> String {
    // The total mint, as on `trust_requests`.
    let uuid = UUID_V4_SQL.replace("abs(random()) % 4", "random() & 3");
    let name = "TEXT PRIMARY KEY NOT NULL CHECK (length(trim(name)) > 0 AND trim(name) = name)";
    let label = "TEXT CHECK (label IS NULL OR length(trim(label)) > 0)";
    format!(
        "CREATE TABLE IF NOT EXISTS board_colours (
    name     {name},
    position INTEGER NOT NULL,
    uuid     TEXT NOT NULL UNIQUE DEFAULT {uuid}
);
CREATE TABLE IF NOT EXISTS board_card_kinds (
    name     {name},
    label    {label},
    colour   TEXT REFERENCES board_colours(name),
    position INTEGER NOT NULL,
    uuid     TEXT NOT NULL UNIQUE DEFAULT {uuid}
);
CREATE TABLE IF NOT EXISTS board_entry_labels (
    name     {name},
    label    {label},
    colour   TEXT REFERENCES board_colours(name),
    position INTEGER NOT NULL,
    uuid     TEXT NOT NULL UNIQUE DEFAULT {uuid}
);
"
    )
}

/// The [`BOARD_CONTROL_STEP`] seed: the shipped colours, card kinds and entry
/// labels. `INSERT OR IGNORE` keeps a row the user already declared under a
/// shipped name. FROZEN once shipped.
const DDL_BOARD_REGISTRIES_SEED: &str = r#"
INSERT OR IGNORE INTO board_colours (name, position) VALUES
    ('red', 0), ('orange', 1), ('yellow', 2), ('green', 3), ('teal', 4),
    ('blue', 5), ('purple', 6), ('pink', 7), ('grey', 8);
INSERT OR IGNORE INTO board_card_kinds (name, label, colour, position) VALUES
    ('question', 'Question', 'blue', 0),
    ('note', 'Note', 'grey', 1),
    ('command', 'Command', 'purple', 2),
    ('attention', 'Attention', 'red', 3);
INSERT OR IGNORE INTO board_entry_labels (name, label, colour, position) VALUES
    ('question', 'Question', 'blue', 0),
    ('escalation', 'Escalation', 'red', 1),
    ('note', 'Note', 'grey', 2);
"#;

/// The [`BOARD_CONTROL_STEP`] columns on `workflow_board_columns`: whether the
/// board hides the column, whether its cards are the person's
/// alone, which no agent reads, and its colour. FROZEN once
/// shipped.
const DDL_BOARD_COLUMN_FLAGS: [(&str, &str); 3] = [
    (
        "hidden",
        "ALTER TABLE workflow_board_columns ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0 \
         CHECK (hidden IN (0, 1));",
    ),
    (
        "private",
        "ALTER TABLE workflow_board_columns ADD COLUMN private INTEGER NOT NULL DEFAULT 0 \
         CHECK (private IN (0, 1));",
    ),
    (
        "colour",
        "ALTER TABLE workflow_board_columns ADD COLUMN colour TEXT \
         REFERENCES board_colours(name);",
    ),
];

/// The [`BOARD_CONTROL_STEP`] column seed: "Drafts", the person's scratch pad,
/// private and placed after every column the file holds. Rides
/// the column guard, so a user who later removes it does not get it back.
/// FROZEN once shipped.
const DDL_BOARD_DRAFTS_SEED: &str = r#"
INSERT OR IGNORE INTO workflow_board_columns (name, position, label, private)
SELECT 'drafts', COALESCE(MAX(position), -1) + 1, 'Drafts', 1 FROM workflow_board_columns;
"#;

/// The [`PROFILE_ENV_NAMES_STEP`] column: `harness_profiles.env_names`, the
/// variable NAMES a profile passes from the spawning environment to its
/// harness. Names only, never values: the value is read at spawn. `'[]'`
/// default, so a row that predates the column passes nothing, which is what it
/// declared. FROZEN once shipped.
const DDL_PROFILE_ENV_NAMES: &str = r#"
ALTER TABLE harness_profiles ADD COLUMN env_names TEXT NOT NULL DEFAULT '[]'
    CHECK (json_valid(env_names));
"#;

/// The [`ROUTE_EFFORT_STEP`] column: `agent_routes.effort`, the reasoning effort a
/// route's harness is launched at. Nullable: NULL is a route declaring none, so the
/// harness runs its own default. FROZEN once shipped.
const DDL_ROUTE_EFFORT: &str = r#"
ALTER TABLE agent_routes ADD COLUMN effort TEXT;
"#;

/// The first [`LSP_STATUS_STEP`] column: `lsp_servers.experimental_capabilities`,
/// the `capabilities.experimental` member of `initialize` for the PRIMARY
/// candidate. NULL omits it, the wire every earlier release sent. `json_valid`
/// only: the shape is the server's. FROZEN once shipped.
const DDL_LSP_EXPERIMENTAL: &str = r#"
ALTER TABLE lsp_servers ADD COLUMN experimental_capabilities TEXT
    CHECK (experimental_capabilities IS NULL OR json_valid(experimental_capabilities));
"#;

/// The second [`LSP_STATUS_STEP`] column: `lsp_servers.ready_signals`, the
/// status notifications that must report "done loading" before readiness is
/// probed. `'[]'` default: a row that predates it declared none, so readiness
/// stays decided by probing alone. FROZEN once shipped.
const DDL_LSP_READY_SIGNALS: &str = r#"
ALTER TABLE lsp_servers ADD COLUMN ready_signals TEXT NOT NULL DEFAULT '[]'
    CHECK (json_valid(ready_signals));
"#;

/// The third [`LSP_STATUS_STEP`] column: `lsp_servers.ready_failures`, the
/// status notifications that fail readiness at once. `'[]'` default, as
/// above. FROZEN once shipped.
const DDL_LSP_READY_FAILURES: &str = r#"
ALTER TABLE lsp_servers ADD COLUMN ready_failures TEXT NOT NULL DEFAULT '[]'
    CHECK (json_valid(ready_failures));
"#;

/// The [`UUID_MINT_TOTAL_STEP`] step: every stored uuid mint — the column
/// `DEFAULT`s from v18 on and the v31 mint triggers — draws its variant nibble
/// from `random() & 3` instead of `abs(random()) % 4`.
///
/// `random()` can return `i64::MIN`, and `abs` of that raises an integer
/// overflow, so the old mint failed the insert it was minting for. The frozen
/// blocks still spell it; this step repairs what they left in every file.
///
/// A rewrite of the stored schema text rather than a rebuild: a `DEFAULT` or a
/// trigger body changes no row format, and SQLite documents `writable_schema`
/// plus a `schema_version` bump as the procedure for changing a default. A
/// rebuild would have to restate every `CHECK`, key and index of nine tables.
/// The arm then bumps `schema_version`, so every open connection reloads the
/// schema. Self-idempotent: a rewritten row no longer matches. FROZEN once
/// shipped.
const DDL_UUID_MINT_TOTAL: &str = r#"
PRAGMA writable_schema = ON;
UPDATE sqlite_schema
   SET sql = replace(sql, 'abs(random()) % 4', 'random() & 3')
 WHERE type IN ('table', 'trigger')
   AND instr(sql, 'abs(random()) % 4') > 0;
PRAGMA writable_schema = OFF;
"#;

/// The [`SEEDED_HASH_STEP`] column: `shipped_seed_rows.seeded_hash`, the hash
/// of the body a seed last wrote under a key.
///
/// A later seed compares it with the row's CURRENT body: equal means the user
/// never edited the row, so a newer shipped body may replace it; different
/// means the edit is theirs and is kept. NULLABLE with no backfill: a key
/// seeded before this column existed has no record of what was written, and
/// guessing one would let a later seed overwrite a user's edit. FROZEN once
/// shipped.
const DDL_SEEDED_HASH: &str = r#"
ALTER TABLE shipped_seed_rows ADD COLUMN seeded_hash TEXT;
"#;

/// An RFC 4122 v4 uuid minted in SQL — the expression every `uuid DEFAULT`
/// from v18 on spells inline, so a row gets one on every write path, raw
/// inserts included, without a dependency this crate does not have.
const UUID_V4_SQL: &str = "(lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))))";

/// The [`ARTIFACT_TYPES_STEP`] tables: the open artifact-type
/// registry, which types each prompt set serves, and the user's declared
/// per-type prompt set.
///
/// `prompt_group_types` names the group by TEXT with no foreign key: shipped
/// served-type rows seed before the shipped group does, and a group delete
/// clears its rows itself. The type side is keyed, so a type a set serves
/// cannot vanish under it.
fn artifact_types_ddl() -> String {
    // The total mint: `abs(random())` overflows on `i64::MIN` (see
    // [`DDL_UUID_MINT_TOTAL`]).
    let uuid = UUID_V4_SQL.replace("abs(random()) % 4", "random() & 3");
    format!(
        "CREATE TABLE IF NOT EXISTS artifact_types (
    name        TEXT PRIMARY KEY NOT NULL,
    description TEXT NOT NULL CHECK (length(trim(description)) > 0),
    covers      TEXT NOT NULL CHECK (json_valid(covers) AND json_type(covers) = 'array'
                                     AND json_array_length(covers) > 0),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    uuid        TEXT NOT NULL UNIQUE DEFAULT {uuid}
);
CREATE TABLE IF NOT EXISTS prompt_group_types (
    prompt_group  TEXT NOT NULL,
    artifact_type TEXT NOT NULL REFERENCES artifact_types(name) ON DELETE RESTRICT,
    uuid          TEXT NOT NULL UNIQUE DEFAULT {uuid},
    PRIMARY KEY (prompt_group, artifact_type)
);
CREATE TABLE IF NOT EXISTS artifact_type_default_prompt (
    artifact_type TEXT PRIMARY KEY NOT NULL REFERENCES artifact_types(name) ON DELETE CASCADE,
    prompt_group  TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    uuid          TEXT NOT NULL UNIQUE DEFAULT {uuid}
);
"
    )
}

/// The first [`TYPE_SPLIT_STEP`] column: `artifact_types.splitter`, the name of
/// the splitting rule a type declares. Nullable: a row an earlier release wrote
/// has none until one is declared, and an ingest of it refuses by name.
/// FROZEN once shipped.
const DDL_TYPE_SPLITTER: &str = r#"
ALTER TABLE artifact_types ADD COLUMN splitter TEXT;
"#;

/// The second [`TYPE_SPLIT_STEP`] column: `artifact_types.split_max_chars`, the
/// size in characters the type's content is cut at. Nullable as above.
/// FROZEN once shipped.
const DDL_TYPE_SPLIT_MAX_CHARS: &str = r#"
ALTER TABLE artifact_types ADD COLUMN split_max_chars INTEGER
    CHECK (split_max_chars IS NULL OR split_max_chars > 0);
"#;

/// The [`RETIRED_LANGUAGES_STEP`] unit-rule delete: C, C++, C#, Java and Ruby
/// are outside the shipped language set, and a language with no declaration
/// is refused by ingest, so their code refuses instead of ingesting.
///
/// WHY a migration and not a seed edit: the seed never writes or removes a key
/// it recorded, so a language dropped from the shipped JSON would stay declared
/// in every existing file — the developer's own included.
///
/// The kind rows, the requirement row and the call-hierarchy and re-export
/// settings go together: half a declaration is not one. The unit-rule seed
/// records no hash, so a user's edit to these rows cannot be told from the
/// shipped body; the language is retired either way. The seed records stay,
/// so no later seed brings the rows back. Self-idempotent. FROZEN once shipped.
const DDL_RETIRE_UNIT_KINDS: &str = r#"
DELETE FROM unit_kind_rules WHERE language IN ('c', 'cpp', 'csharp', 'java', 'ruby');
"#;

const DDL_RETIRE_UNIT_LANGUAGES: &str = r#"
DELETE FROM unit_language_rules WHERE language IN ('c', 'cpp', 'csharp', 'java', 'ruby');
"#;

const DDL_RETIRE_UNIT_SETTINGS: &str = r#"
DELETE FROM settings WHERE key IN (
    'unit_rules.call_hierarchy.c', 'unit_rules.call_hierarchy.cpp',
    'unit_rules.call_hierarchy.csharp', 'unit_rules.call_hierarchy.java',
    'unit_rules.call_hierarchy.ruby', 'unit_rules.re_exports.c',
    'unit_rules.re_exports.cpp', 'unit_rules.re_exports.csharp',
    'unit_rules.re_exports.java', 'unit_rules.re_exports.ruby'
);
"#;

/// The [`RETIRED_LANGUAGES_STEP`] server delete. Pinned to the shipped
/// command and layout, as the v28 fill is, and to every later column's
/// shipped value, so a server, layout or option the user declared stays
/// theirs; with no unit rules beside it, such a row ingests nothing.
/// `install_hint` is not matched: it changes nothing a server does, and a row
/// seeded before v22 carries NULL there. Self-idempotent. FROZEN once shipped.
const DDL_RETIRE_LSP_SERVERS: &str = r#"
DELETE FROM lsp_servers
 WHERE ((language IN ('c', 'cpp') AND command = 'clangd'
         AND (root_markers IS NULL
              OR root_markers = '["compile_commands.json","build/compile_commands.json","compile_flags.txt"]'))
        OR (language = 'csharp' AND command = 'csharp-ls' AND root_markers IS NULL)
        OR (language = 'java' AND command = 'jdtls' AND root_markers IS NULL)
        OR (language = 'ruby' AND command = 'ruby-lsp' AND root_markers IS NULL))
   AND args = '[]'
   AND fallbacks = '[]'
   AND initialization_options IS NULL
   AND send_process_id = 1
   AND experimental_capabilities IS NULL
   AND ready_signals = '[]'
   AND ready_failures = '[]';
"#;

/// The [`TRUST_REQUESTS_STEP`] table: one row per path a refused GDD leg asks
/// the owner to decide. `path` is the canonical key, so asking twice keeps one
/// row. A request grants nothing — decisions live in `trusted_paths` only.
/// Additive `CREATE TABLE IF NOT EXISTS` — self-idempotent. FROZEN once shipped.
fn trust_requests_ddl() -> String {
    // The total mint: `abs(random())` overflows on `i64::MIN` (see
    // [`DDL_UUID_MINT_TOTAL`]).
    let uuid = UUID_V4_SQL.replace("abs(random()) % 4", "random() & 3");
    format!(
        "CREATE TABLE IF NOT EXISTS trust_requests (
    path         TEXT PRIMARY KEY NOT NULL,
    kind         TEXT NOT NULL CHECK (kind IN ('dir', 'repo')),
    requested_at TEXT NOT NULL,
    uuid         TEXT NOT NULL UNIQUE DEFAULT {uuid}
);
"
    )
}

/// One row per settings request the person decided. The row and the changes
/// an approval applies commit in one transaction, so a request is applied
/// once or not at all, whichever process answers it. `recipients` is whom the
/// answer goes to, a JSON array of names, written in that same transaction so
/// whichever process later writes the answer, after a restart included,
/// reaches them; `NULL` when the decision named no one, and the answer then
/// goes to the declared recipients.
fn settings_decisions_ddl() -> String {
    // The total mint, as on `trust_requests`.
    let uuid = UUID_V4_SQL.replace("abs(random()) % 4", "random() & 3");
    format!(
        "CREATE TABLE IF NOT EXISTS settings_decisions (
    request    TEXT PRIMARY KEY NOT NULL,
    decision   TEXT NOT NULL CHECK (decision IN ('approved', 'denied')),
    comment    TEXT,
    changed    INTEGER NOT NULL CHECK (changed >= 0),
    decided_at TEXT NOT NULL,
    recipients TEXT CHECK (recipients IS NULL OR json_type(recipients) = 'array'),
    uuid       TEXT NOT NULL UNIQUE DEFAULT {uuid}
);
"
    )
}

/// The [`FILE_TRUST_STEP`] table: one row per file the owner decided on, keyed
/// by its path, with the hash of the content the decision was about so new
/// content at that path is asked about again. The two `CHECK`s keep out a row
/// no decision could mean. Additive `CREATE TABLE IF NOT EXISTS` —
/// self-idempotent. FROZEN once shipped.
fn file_trust_ddl() -> String {
    // The total mint, as on `trust_requests`.
    let uuid = UUID_V4_SQL.replace("abs(random()) % 4", "random() & 3");
    format!(
        "CREATE TABLE IF NOT EXISTS file_trust (
    path       TEXT PRIMARY KEY NOT NULL,
    sha256     TEXT NOT NULL CHECK (length(sha256) = 64),
    decision   TEXT NOT NULL CHECK (decision IN ('trusted', 'denied')),
    decided_at TEXT NOT NULL,
    uuid       TEXT NOT NULL UNIQUE DEFAULT {uuid}
);
"
    )
}

/// The v31 tables: every settings.db table created before `uuid` became part
/// of each new table's shape. Every row in every Hylla database carries a uuid.
const V31_UUID_TABLES: [&str; 14] = [
    "settings",
    "harness_profiles",
    "prompt_templates",
    "workflow_defs",
    "trusted_paths",
    "workflow_events",
    "lsp_servers",
    "gdd_sessions",
    "usage_skills",
    "agent_routes",
    "summary_granularity",
    "prompt_groups",
    "workflow_composites",
    "artifact_roots",
];

/// The v31 step for ONE table of [`V31_UUID_TABLES`]: backfill, uniqueness, and
/// the two triggers that keep a uuid on every row.
///
/// Triggers rather than a table rebuild: `ALTER TABLE ADD COLUMN` refuses a
/// `UNIQUE` column and a non-constant `DEFAULT`, and rebuilding fourteen shipped
/// tables would have to restate every `CHECK`, key and index they carry — a
/// dropped constraint is invisible to a column count. The mint trigger fills a
/// row inserted without a uuid on EVERY write path, so no insert site can
/// forget one; the guard refuses an update back to NULL, standing in for the
/// `NOT NULL` the ALTER cannot declare; the unique index refuses a duplicate.
///
/// Self-idempotent apart from the ALTER, which [`apply_step_on`] guards with
/// [`column_exists`]. Each trigger sits on ONE line with its `CREATE TRIGGER`
/// so the transaction-opener scan can tell its body keyword from an opener.
/// FROZEN once shipped.
fn v31_uuid_ddl(table: &str) -> String {
    format!(
        "UPDATE {table} SET uuid = {UUID_V4_SQL} WHERE uuid IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_{table}_uuid ON {table} (uuid);
CREATE TRIGGER IF NOT EXISTS {table}_uuid_mint AFTER INSERT ON {table} FOR EACH ROW WHEN NEW.uuid IS NULL BEGIN UPDATE {table} SET uuid = {UUID_V4_SQL} WHERE rowid = NEW.rowid; END;
CREATE TRIGGER IF NOT EXISTS {table}_uuid_required BEFORE UPDATE OF uuid ON {table} FOR EACH ROW WHEN NEW.uuid IS NULL BEGIN SELECT RAISE(ABORT, '{table}.uuid may not be NULL'); END;
"
    )
}

/// The prompt-profiles step's column: `prompt_groups.description`, what a
/// component is for.
///
/// DEFAULT `''` rather than NULL: a row that predates the column has no
/// description, and the repo reads the empty string as MISSING and says so
/// rather than hiding the row. No `CHECK` on length or wording — a description
/// is the user's text.
///
/// `ALTER ADD COLUMN` is not self-idempotent, so [`apply_step_on`] guards it with
/// [`column_exists`]. FROZEN once shipped.
const DDL_PROMPT_GROUP_DESCRIPTION: &str = r#"
ALTER TABLE prompt_groups ADD COLUMN description TEXT NOT NULL DEFAULT '';
"#;

/// The prompt-profiles step's table: `prompt_profiles`, a named, ordered list
/// of prompt components.
///
/// `components` is a JSON array of component names in the user's order: one
/// row per profile, so a profile carries one uuid and its order is the array's.
/// Which component supplies a body when two supply the same kind is NOT decided
/// here — the list is stored as declared.
///
/// A profile with no description, or with no components — it could serve no
/// kind — is refused by a `CHECK`, so no write path, raw inserts and seeding
/// included, can store one. No `CHECK` enumerating names.
///
/// Additive `CREATE TABLE IF NOT EXISTS` — self-idempotent. FROZEN once shipped.
const DDL_PROMPT_PROFILES: &str = r#"
CREATE TABLE IF NOT EXISTS prompt_profiles (
    name        TEXT PRIMARY KEY NOT NULL,
    description TEXT NOT NULL CHECK (length(trim(description)) > 0),
    components  TEXT NOT NULL CHECK (json_valid(components) AND json_type(components) = 'array'
                                     AND json_array_length(components) > 0),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    uuid        TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (abs(random()) % 4), 1) || substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))))
);
"#;

/// True iff `table` already has a column named `column`, via `PRAGMA
/// table_info`. Backs the idempotent guard for the non-idempotent v5 `ALTER
/// TABLE ADD COLUMN` step. `table`/`column` are in-crate constants (never user
/// input), so the interpolated PRAGMA is injection-free.
fn column_exists(
    conn: &rusqlite::Connection,
    table: &str,
    column: &str,
) -> Result<bool, SettingsError> {
    let rows = conn
        .query(&format!("PRAGMA table_info({table})"), ())
        .seal()?;
    for row in rows {
        // table_info columns: (cid, name, type, notnull, dflt_value, pk).
        let name: String = row.get(1).seal()?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Turns ON `PRAGMA secure_delete` for THIS connection and PROVES it took.
///
/// The pragma is per-connection and OFF by default (`secure_delete_default=0`,
/// `secure_delete=1` once set — `docs/evidence/D2A_V10_MECHANISM.txt`), so
/// nothing inherits it from the file and the migration connection must set it
/// ITSELF. The READ-BACK is the load-bearing half: with the pragma off, that
/// same probe finds a dropped 100 KB secret still readable at byte 130059 of
/// the live `.db` at EVERY scan point, including after close. An engine that
/// silently ignored the pragma would make every downstream byte-erasure claim
/// vacuous — asserting the read-back turns that into a typed, detectable
/// failure instead.
///
/// # Errors
/// Driver failures, a missing pragma row, or a read-back other than `1`
/// ([`SettingsError::SecureDeleteUnavailable`]).
fn enable_secure_delete(conn: &rusqlite::Connection) -> Result<(), SettingsError> {
    conn.execute_batch("PRAGMA secure_delete=ON").seal()?;
    let mut rows = conn.query("PRAGMA secure_delete", ()).seal()?;
    let row = rows
        .next()
        .ok_or_else(|| SettingsError::CorruptRow("PRAGMA secure_delete returned no row".into()))?;
    let observed: i64 = row.get(0).seal()?;
    if observed != 1 {
        return Err(SettingsError::SecureDeleteUnavailable { observed });
    }
    Ok(())
}

/// Turns ON `PRAGMA foreign_keys` for THIS connection and PROVES it took.
///
/// The pragma is per-connection, and SQLite makes it a silent NO-OP inside an
/// open transaction — so "issued" and "in force" are different facts and only
/// the read-back distinguishes them. Unenforced, `agent_routes.profile_name` can name
/// a `harness_profiles` row that does not exist and every write still succeeds,
/// leaving a declaration the assembly path cannot resolve at spawn time.
/// Declaring it here rather than trusting the engine's default also means a
/// build that defaults it OFF fails loudly instead of silently admitting
/// dangling references.
///
/// # Errors
/// Driver failures, a missing pragma row, or a read-back other than `1`
/// ([`SettingsError::ForeignKeysUnavailable`]).
fn enable_foreign_keys(conn: &rusqlite::Connection) -> Result<(), SettingsError> {
    conn.execute_batch("PRAGMA foreign_keys=ON").seal()?;
    let mut rows = conn.query("PRAGMA foreign_keys", ()).seal()?;
    let row = rows
        .next()
        .ok_or_else(|| SettingsError::CorruptRow("PRAGMA foreign_keys returned no row".into()))?;
    let observed: i64 = row.get(0).seal()?;
    if observed != 1 {
        return Err(SettingsError::ForeignKeysUnavailable { observed });
    }
    Ok(())
}

/// Harvests env-var NAMES out of the legacy `harness_profiles.env` blobs into
/// the durable `migration.v10.env_dropped` marker, ahead of the v10 column
/// DROP that destroys them.
///
/// NAMES ONLY, and that is the whole point: the dropped column held plaintext
/// VALUES (names persist, values stay in env). A value is never
/// bound, formatted, logged, or embedded in an error here — hence the
/// `JsonValue::Object` walk instead of a `BTreeMap<String, String>` decode,
/// whose serde type-mismatch message would quote the offending VALUE verbatim.
///
/// The missing-column branch is REPLAY tolerance: a file an older
/// non-transactional build left dropped-but-unstamped re-enters this step with
/// `env` already gone; recording is then already done and the marker must be
/// left as-is.
///
/// Merge, never overwrite — an earlier partial run's names would otherwise be
/// lost. Empty harvest writes nothing (no vacuous marker on an env-less db).
///
/// PRIOR MARKER = UNTRUSTED, AND ITS DECODE MUST NEVER ABORT. `setting_set`
/// admits any key/value, so `migration.v10.env_dropped` can pre-exist with
/// arbitrary user-authored JSON. Two rules, both deliberate, DO NOT "fix" them
/// back into a hard failure:
/// 1. non-string array entries are DROPPED SILENTLY — a non-string is not a
///    variable name, so nothing of value is lost, whereas a serde type-mismatch
///    error would quote the offending element VERBATIM (same leak class as the
///    `env` walk above);
/// 2. an unparseable marker, or one that is not a JSON array, is treated as
///    EMPTY and the harvest + DROP proceed. TRADEOFF, stated explicitly:
///    aborting here leaves the plaintext-value `env` column ON DISK — a
///    denial-of-migration that is strictly worse than an imperfect names list.
///    Erasing the secret outranks completeness of the marker.
///
/// # Errors
/// Driver failures, a non-object/invalid-JSON `env` blob, or timestamp
/// formatting. A malformed prior marker is NOT an error (above).
fn record_dropped_env_names(conn: &rusqlite::Connection) -> Result<(), SettingsError> {
    if !column_exists(conn, "harness_profiles", "env")? {
        return Ok(());
    }
    let mut names: BTreeSet<String> = BTreeSet::new();
    let rows = conn.query("SELECT env FROM harness_profiles", ()).seal()?;
    for row in rows {
        let raw: String = row.get(0).seal()?;
        let parsed: JsonValue = serde_json::from_str(&raw).map_err(|_| {
            SettingsError::CorruptRow("harness_profiles.env is not valid JSON".into())
        })?;
        let JsonValue::Object(map) = parsed else {
            return Err(SettingsError::CorruptRow(
                "harness_profiles.env is not a JSON object".into(),
            ));
        };
        names.extend(map.into_iter().map(|(name, _value)| name));
    }
    if names.is_empty() {
        return Ok(());
    }
    let key = Value::Text("migration.v10.env_dropped".to_string());
    let mut prior = conn
        .query("SELECT value FROM settings WHERE key = ?1", [key.clone()])
        .seal()?;
    if let Some(row) = prior.next() {
        let raw: String = row.get(0).seal()?;
        // Serde error DISCARDED, never wrapped: its `Display` quotes the
        // offending element and `SettingsError`'s source rendering would carry
        // it out to any caller that logs. Non-array => empty, never abort.
        let prior_items = match serde_json::from_str::<JsonValue>(&raw) {
            Ok(JsonValue::Array(items)) => items,
            Ok(_) | Err(_) => Vec::new(),
        };
        names.extend(prior_items.into_iter().filter_map(|item| match item {
            JsonValue::String(name) => Some(name),
            _ => None,
        }));
    }
    // `settings.value` is CHECK(json_valid) — the marker is a JSON array, never
    // a bare string. Raw upsert: `migrate` holds only a connection, so
    // `SettingsDb::setting_set` is out of reach here — but it carries the SAME
    // shared budget, because a rival process locking the file during an open
    // must reach the caller as the typed exhausted budget rather than a fault.
    // Bound once and cloned per attempt: the retry re-executes the statement.
    let params = vec![
        key,
        Value::Text(serde_json::to_string(&names)?),
        Value::Text(util::now_rfc3339()?),
    ];
    retry::run_in_turn_with_lock_retry(
        || {
            conn.run(
                "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params.clone(),
            )
        },
        |_| (),
    )?;
    Ok(())
}

/// `PRAGMA wal_checkpoint(TRUNCATE)`, hard-failing a BUSY return.
///
/// [`migrate`]'s v10 arm calls this UNCONDITIONALLY, OUTSIDE the
/// [`column_exists`] DROP guard, as a guard — **not** to close a crash window.
/// The v10 step runs under the rollback journal: [`switch_to_wal`] is the only
/// thing that puts `settings.db` in WAL, and the openers call it only once
/// every step has committed, so a file still at v9 has never been in WAL.
/// There the pragma is a safe no-op: one row,
/// `busy=0 log=-1 checkpointed=-1`, and the dropped secret is ALREADY gone
/// BEFORE the checkpoint (`point=2 found=false`); `secure_delete=ON` is the
/// load-bearing element, this call is not. Under WAL the probe measured the
/// secret still readable pre-checkpoint, which is why the step must never run
/// there and why this call stays. Evidence:
/// `docs/evidence/D2A_V10_DELETE_MODE.txt` M1/M2/M3.
///
/// # Errors
/// Driver failures, a missing pragma row, or `busy != 0`
/// ([`SettingsError::CorruptRow`]) — BUSY means frames were left unretired, so
/// it is surfaced, never logged-and-continued.
fn checkpoint_truncate(conn: &rusqlite::Connection) -> Result<(), SettingsError> {
    // RETURNS A ROW (busy, log, checkpointed) — `execute` would discard it, and
    // the BUSY signal with it.
    let mut rows = conn.query("PRAGMA wal_checkpoint(TRUNCATE)", ()).seal()?;
    let row = rows.next().ok_or_else(|| {
        SettingsError::CorruptRow("PRAGMA wal_checkpoint(TRUNCATE) returned no row".into())
    })?;
    let busy: i64 = row.get(0).seal()?;
    if busy != 0 {
        // Typed fail-loud. `CorruptRow` rather than a dedicated variant — the
        // same treatment the other pragma anomalies in this module get.
        return Err(SettingsError::CorruptRow(format!(
            "PRAGMA wal_checkpoint(TRUNCATE) returned busy={busy}; WAL frames not retired"
        )));
    }
    Ok(())
}

/// Puts the `settings.db` file in write-ahead-log mode and PROVES it took.
///
/// Under the rollback journal a commit takes the file's EXCLUSIVE lock and
/// syncs it, and every reader waits in its busy handler until it ends: one
/// settings write stalls every board read on every surface. Under WAL readers
/// read the last committed state while a writer works, so no read waits on a
/// write.
///
/// Run by [`migrate_file`] only after every step has committed,
/// so the v10 `env` drop, the step that erases secret bytes, runs under the
/// rollback journal, where `secure_delete` zeroes them in the main file at
/// once. A step added later runs under WAL on a file already in it. The mode
/// is stored in the file, so every later connection, in any process, reads it
/// from there.
///
/// The pragma answers the mode in force: an engine or VFS that cannot run WAL
/// answers the old mode, and that is refused rather than run on silently.
/// Converting needs a moment alone with the file, so a rival's lock is met
/// through the shared budget like any other statement.
///
/// It changes the file, so it takes the leave only
/// [`hylla_sqlite::upgrade::guarded`] makes: production reaches it through
/// [`migrate_file`] alone.
///
/// # Errors
/// Driver failures, [`SettingsError::LockRetryExhausted`], or
/// [`SettingsError::WriteAheadLogUnavailable`] naming the mode in force.
fn switch_to_wal(conn: &rusqlite::Connection, _leave: &UpgradeLeave) -> Result<(), SettingsError> {
    let observed: String = retry::run_in_turn_with_lock_retry(
        || conn.query_row("PRAGMA journal_mode=WAL", (), |row| row.get(0)),
        |_| (),
    )?;
    if !observed.eq_ignore_ascii_case("wal") {
        return Err(SettingsError::WriteAheadLogUnavailable { observed });
    }
    Ok(())
}

/// [`switch_to_wal`] and [`ready_for_checkpoint`] alone, for a test that
/// switches a file it made itself.
#[cfg(test)]
pub(crate) fn enable_wal(conn: &rusqlite::Connection) -> Result<(), SettingsError> {
    switch_to_wal(conn, &UpgradeLeave::for_test())?;
    ready_for_checkpoint(conn)
}

/// One read on a connection whose file is in WAL, at every file open.
///
/// # Errors
/// Driver failures or [`SettingsError::LockRetryExhausted`].
fn ready_for_checkpoint(conn: &rusqlite::Connection) -> Result<(), SettingsError> {
    // A checkpoint that is this connection's first statement after the switch
    // is refused with SQLITE_LOCKED, while one after any read runs. One read
    // here leaves the handle ready for every statement, a checkpoint included.
    retry::run_in_turn_with_lock_retry(
        || {
            conn.query_row("SELECT count(*) FROM sqlite_schema", (), |row| {
                row.get::<_, i64>(0)
            })
        },
        |_| (),
    )?;
    Ok(())
}

/// Refuses the v11 rebuild when a stored `api_key_env_var` is not a canonical
/// variable NAME, through the SAME [`EnvVarName::parse`] the write doors and the
/// config cascade use — one definition, so a row that could not be WRITTEN today
/// cannot be MIGRATED forward either.
///
/// Runs BEFORE any DDL: the transaction never opens, so the file stays on v10
/// with no staging residue and the operator can correct the row and re-run.
/// Repairing the column here — dropping, blanking, quarantining — would silence
/// exactly the credential leak this refusal exists to surface.
///
/// The row's `prefix` reaches both the validator's declaration-site label and
/// the refusal, and a v10 row could be written with the same paste in the PK and
/// the key column alike — so it is minted once through
/// [`SettingsError::api_key_refusal_label`] and that one value feeds both.
///
/// # Errors
/// Driver failures, or [`SettingsError::StoredApiKeyEnvVarInvalid`] naming the
/// first offending row. The stored string is never read into the error: it may
/// BE the secret.
fn reject_stored_key_var_names(conn: &rusqlite::Connection) -> Result<(), SettingsError> {
    let rows = conn
        .query(
            "SELECT prefix, api_key_env_var FROM harness_profiles \
             WHERE api_key_env_var IS NOT NULL ORDER BY prefix",
            (),
        )
        .seal()?;
    for row in rows {
        let (prefix, declared): (String, String) = (row.get(0).seal()?, row.get(1).seal()?);
        let label = SettingsError::api_key_refusal_label(&prefix, &declared);
        if let Err(source) = EnvVarName::parse(&label, declared) {
            return Err(SettingsError::StoredApiKeyEnvVarInvalid {
                name: label,
                source: Box::new(source),
            });
        }
    }
    Ok(())
}

/// THE ONLY place a migration opens a transaction, and it opens `IMMEDIATE`:
/// the write lock is held from `BEGIN` rather than from the first write
/// statement inside it.
///
/// A `DEFERRED` begin leaves the file unlocked until that first write, so a
/// rival connection can land a write INSIDE the window a multi-statement
/// rebuild believes it already owns. Centralised rather than spelled at each
/// site because lock mode chosen per call is a habit: the next migration author
/// inherits the driver's `DEFERRED` default by saying nothing.
///
/// BUSY POSTURE = the shared budget, then FAIL LOUD. The lock is taken at
/// `BEGIN`, so the acquisition itself contends; it goes through [`crate::retry`]'s
/// shared budget rather than being refused outright, because a refused
/// BEGIN opens nothing and so replays no partial work. Exhaustion is the typed
/// [`SettingsError::LockRetryExhausted`], never `Backend`: a contended startup
/// must stay distinguishable from a corrupt file.
///
/// A step has TWO contended acquisitions, and BOTH are budgeted. This `BEGIN`
/// is the first, and a rival WRITER is what refuses it. The second is the
/// step's COMMIT, which under the rollback journal upgrades to EXCLUSIVE and is
/// refused while any other connection holds SHARED — so a concurrent READER
/// contends it. A file not yet in WAL migrates under that journal, since
/// [`switch_to_wal`] runs only after every step; in WAL no reader refuses a commit.
/// The commit acquires through the same budget in
/// [`commit_migration_tx`]. The statements BETWEEN the two run under the write
/// lock this call already holds, so no rival writer can make them busy and a
/// budgeted executor one of them carries buys nothing there. A lock is never
/// overwrite authority.
///
/// # Errors
/// Driver failures, or [`SettingsError::LockRetryExhausted`] when another
/// connection holds the write lock for the whole budget.
pub(crate) fn begin_migration_tx(
    conn: &rusqlite::Connection,
) -> Result<Transaction<'_>, SettingsError> {
    retry::begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())
}

/// THE ONLY place a migration commits a step, through the SAME shared budget
/// [`begin_migration_tx`] acquires under: [`retry::commit_with_lock_retry`],
/// which says why re-running a refused `COMMIT` is sound. Executed, not
/// assumed: `a_step_commit_exhausts_the_shared_budget_under_a_held_reader`
/// observes every attempt of the budget in the busy family.
///
/// # Errors
/// Driver failures, or [`SettingsError::LockRetryExhausted`] when another
/// connection holds a lock refusing the upgrade for the whole budget.
pub(crate) fn commit_migration_tx(tx: Transaction<'_>) -> Result<(), SettingsError> {
    retry::commit_with_lock_retry(tx)
}

/// Rebuilds `harness_profiles` into the v11 shape: `name` PK + ONE `argv`
/// (`[cmd] ++ args` — never a whitespace split of `headless_cmd`, the
/// shell-splitting `hylla-harness/src/profile.rs` forbids).
///
/// DIVERGENT `headless_cmd != cmd` = LOUD REFUSAL naming the ROWS, issued
/// BEFORE any DDL: two commands cannot collapse into one argv, and guessing
/// which survives would be silent data loss. Lossless for all three shipped
/// defaults (each has `headless_cmd == cmd`); only user-edited rows block.
///
/// Takes the STEP's open transaction rather than the connection: a nested
/// `BEGIN` is a driver error, and the rename must commit with the version stamp.
///
/// CRASH MODEL — two guards, both load-bearing:
/// 1. the rebuild runs inside that one `BEGIN IMMEDIATE` transaction, so
///    `execute_batch`'s per-statement autocommit can never expose a
///    dropped-but-unrenamed state;
/// 2. the replay probe tests the SURVIVING artifact, not the vanished one. The
///    v10-style `column_exists` guard is correct for a single `DROP COLUMN`
///    (column gone ⇒ done) and WRONG here: probed on `prefix` alone, a replay
///    over a dropped-but-unrenamed db reports "already v11" and loses
///    `harness_profiles` FOREVER while `user_version` is still 10 (measured,
///    `docs/evidence/D2B_V11_PROBE.txt` LEG E). So an absent `prefix` plus a
///    present `harness_profiles_v11` RESUMES the rename.
///
/// BUSY POSTURE = FAIL LOUD, no retry (DECIDED, not defaulted) for the
/// STATEMENTS: a schema rebuild is not the create-only-INSERT case, so the
/// operator must quiesce, not have Hylla spin. A lock is not overwrite
/// authority. `docs/evidence/D2B_V11_PROBE.txt` LEG D. Only the ACQUISITION is
/// budgeted, in [`begin_migration_tx`] — a refused BEGIN applied nothing, so
/// retrying it cannot replay part-applied DDL.
///
/// # Errors
/// Driver failures (incl. BUSY), a divergent `headless_cmd`, a non-array
/// `args`, or an argv update that fails to touch exactly its row — all
/// [`SettingsError::CorruptRow`], matching [`checkpoint_truncate`]. Messages
/// name ROWS and COLUMNS rather than stored content; the
/// `args` decode is untyped (`JsonValue`) with the serde error DISCARDED, since
/// a type-mismatch `Display` quotes stored content verbatim.
fn collapse_profiles_to_argv(tx: &Transaction) -> Result<(), SettingsError> {
    if !column_exists(tx, "harness_profiles", "prefix")? {
        let mut rows = tx
            .query(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [Value::Text("harness_profiles_v11".to_string())],
            )
            .seal()?;
        let staged = rows.next().is_some();
        if staged {
            tx.execute_batch("ALTER TABLE harness_profiles_v11 RENAME TO harness_profiles")
                .seal()?;
        }
        return Ok(());
    }
    reject_stored_key_var_names(tx)?;
    let diverged: Vec<String> = tx
        .query(
            "SELECT prefix FROM harness_profiles WHERE headless_cmd <> cmd ORDER BY prefix",
            (),
        )
        .seal()?
        .map(|row| row.get(0).seal())
        .collect::<Result<_, _>>()?;
    if !diverged.is_empty() {
        return Err(SettingsError::CorruptRow(format!(
            "v11 refused: headless_cmd differs from cmd in harness_profiles row(s): [{}] \
             — declare ONE argv for each before upgrading",
            diverged.join(", ")
        )));
    }
    let mut collapsed: Vec<(String, String)> = Vec::new();
    let rows = tx
        .query("SELECT prefix, cmd, args FROM harness_profiles", ())
        .seal()?;
    for row in rows {
        let (prefix, cmd, raw): (String, String, String) =
            (row.get(0).seal()?, row.get(1).seal()?, row.get(2).seal()?);
        let Ok(JsonValue::Array(args)) = serde_json::from_str::<JsonValue>(&raw) else {
            return Err(SettingsError::CorruptRow(format!(
                "harness_profiles.args is not a JSON array in row {prefix}"
            )));
        };
        let argv: Vec<JsonValue> = std::iter::once(JsonValue::String(cmd))
            .chain(args)
            .collect();
        collapsed.push((prefix, serde_json::to_string(&argv)?));
    }
    tx.execute_batch(DDL_V11).seal()?;
    for (name, argv) in collapsed {
        // Counted from the rows the update itself returns, never from the
        // connection's change counter.
        let touched = tx
            .query(
                "UPDATE harness_profiles_v11 SET argv = ?2 WHERE name = ?1 RETURNING name",
                [Value::Text(name.clone()), Value::Text(argv)],
            )
            .seal()?
            .len();
        if touched != 1 {
            // Fail loud: a miss would ship the `json_array(cmd)` placeholder,
            // silently discarding that row's declared args.
            return Err(SettingsError::CorruptRow(format!(
                "v11 argv update touched {touched} rows for profile {name}"
            )));
        }
    }
    tx.execute_batch(
        "DROP TABLE harness_profiles; \
         ALTER TABLE harness_profiles_v11 RENAME TO harness_profiles",
    )
    .seal()?;
    Ok(())
}

/// Reads the current `PRAGMA user_version` (0 on a fresh file).
pub(crate) fn user_version(conn: &rusqlite::Connection) -> Result<i64, SettingsError> {
    let mut rows = conn.query("PRAGMA user_version", ()).seal()?;
    let row = rows
        .next()
        .ok_or_else(|| SettingsError::CorruptRow("PRAGMA user_version returned no row".into()))?;
    row.get::<i64>(0).seal()
}

/// The SQL that records a completed step, run inside that step's transaction.
///
/// A string handed to [`migrate_with_stamp`] rather than a call spelled inline,
/// because all-or-nothing is only OBSERVABLE when the version write lands and
/// the batch then fails — a seam a test can poison and production cannot.
///
/// `PRAGMA user_version = ?` accepts no bound parameter; `version` is a trusted
/// in-crate step counter, never user input.
fn stamp_sql(version: i64) -> String {
    format!("PRAGMA user_version = {version}")
}

/// [`apply_step_on`] as one open of a file found at `from` runs it: a test that
/// steps a file one version at a time stands for one open per version.
#[cfg(test)]
fn apply_step(tx: &Transaction, from: i64) -> Result<(), SettingsError> {
    apply_step_on(tx, from, from == 0, &UpgradeLeave::for_test())
}

/// Applies the ONE step that leaves `from`, inside the step's transaction.
/// `fresh` is whether this open found the file at version 0, so no host has
/// ever seeded it.
///
/// Takes the transaction, never the connection: a step running in autocommit
/// would commit its DDL ahead of the version stamp, and a step opening its own
/// transaction would be a nested `BEGIN`, which is a driver error.
///
/// Takes the leave [`hylla_sqlite::upgrade::guarded`] makes, so production
/// reaches a step only through the guarded upgrade; a test that runs one step
/// alone makes its own.
fn apply_step_on(
    tx: &Transaction,
    from: i64,
    fresh: bool,
    _leave: &UpgradeLeave,
) -> Result<(), SettingsError> {
    match from {
        0 => {
            tx.execute_batch(DDL_V1).seal()?;
        }
        1 => {
            tx.execute_batch(DDL_V2).seal()?;
        }
        2 => {
            tx.execute_batch(DDL_V3).seal()?;
        }
        3 => {
            tx.execute_batch(DDL_V4).seal()?;
        }
        4 => {
            // Guarded: `ALTER ADD COLUMN` is not self-idempotent, so skip it
            // when an older build already added the column. Fail-loud on any
            // driver error, never a swallow.
            if !column_exists(tx, "trusted_paths", "artifact_id")? {
                tx.execute_batch(DDL_V5).seal()?;
            }
        }
        5 => {
            // Two guarded ADD COLUMNs (the reserve refcount). Each probes its OWN
            // column, so a file an older build left with one of the two applied
            // re-runs only the missing half — never a "duplicate column".
            if !column_exists(tx, "trusted_paths", "reserve_refs")? {
                tx.execute_batch(DDL_V6_REFS).seal()?;
            }
            if !column_exists(tx, "trusted_paths", "bound_durable")? {
                tx.execute_batch(DDL_V6_DURABLE).seal()?;
            }
        }
        6 => {
            tx.execute_batch(DDL_V7).seal()?;
        }
        7 => {
            // Guarded for the same reason as the `4` arm: `generation` may
            // already exist on a file an older build left part-applied.
            if !column_exists(tx, "gdd_sessions", "generation")? {
                tx.execute_batch(DDL_V8).seal()?;
            }
        }
        8 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(DDL_V9).seal()?;
        }
        9 => {
            // Harvest env NAMES BEFORE the v10 DROP destroys the column:
            // afterwards there is nothing left to name.
            record_dropped_env_names(tx)?;
            // Guarded: `DROP COLUMN` is not self-idempotent (measured replay =
            // `no such column: "env"`), so a file an older non-transactional
            // build left dropped-but-unstamped must re-enter cleanly.
            if column_exists(tx, "harness_profiles", "env")? {
                tx.execute_batch(DDL_V10_DROP_ENV).seal()?;
            }
        }
        10 => {
            // NOT a `column_exists` guard — see `collapse_profiles_to_argv`:
            // a multi-step rebuild must probe the SURVIVOR.
            collapse_profiles_to_argv(tx)?;
        }
        11 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(DDL_V12).seal()?;
        }
        12 => {
            // NOT a `column_exists` guard — like v11 this is a multi-statement
            // rebuild, so the probe must be the SURVIVOR.
            regroup_prompt_templates(tx)?;
        }
        13 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(DDL_V14).seal()?;
        }
        14 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(DDL_V15).seal()?;
        }
        15 => {
            // TWO guards, both reachable. The TABLE probe: a db that reached
            // this step without `agent_routes` — fixtures building only
            // `settings` really do produce one — has no route that could be
            // missing a deny reference, so hard-failing would refuse a file
            // with nothing to lose. The COLUMN probe, as on the `4` arm:
            // `ALTER ADD COLUMN` is not self-idempotent, so a file left
            // part-applied must re-enter cleanly.
            if table_exists(tx, "agent_routes")?
                && !column_exists(tx, "agent_routes", "deny_set_ref")?
            {
                tx.execute_batch(DDL_V16).seal()?;
            }
        }
        16 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(DDL_V17).seal()?;
        }
        17 => {
            // CREATE-IF-NOT-EXISTS + INSERT OR IGNORE — self-idempotent.
            tx.execute_batch(DDL_V18).seal()?;
        }
        18 => {
            // TWO guards, as on the `15` arm: a file that reached this step
            // without the log has no event that could lack a cause, and a file
            // left part-applied must re-enter cleanly. The index is
            // self-idempotent but needs the column.
            if table_exists(tx, "workflow_events")? {
                if !column_exists(tx, "workflow_events", "caused_by")? {
                    tx.execute_batch(DDL_V19_COLUMN).seal()?;
                }
                tx.execute_batch(DDL_V19_INDEX).seal()?;
            }
        }
        19 => {
            // Additive CREATE-IF-NOT-EXISTS + INSERT OR IGNORE — self-idempotent.
            tx.execute_batch(DDL_V20).seal()?;
        }
        20 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(DDL_V21).seal()?;
        }
        21 => {
            // TABLE guard as on the `15` arm: a file that reached this step
            // without a registry has no row that could lack a hint. Each column
            // then probes its OWN presence, as on the `5` arm, so a file left
            // with one of the two applied re-runs only the missing half.
            if table_exists(tx, "lsp_servers")? {
                if !column_exists(tx, "lsp_servers", "install_hint")? {
                    tx.execute_batch(DDL_V22_INSTALL_HINT).seal()?;
                }
                if !column_exists(tx, "lsp_servers", "fallbacks")? {
                    tx.execute_batch(DDL_V22_FALLBACKS).seal()?;
                }
            }
            tx.execute_batch(DDL_V22_UNIT_RULES).seal()?;
        }
        22 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(DDL_V23_SEEDED).seal()?;
        }
        23 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(DDL_V24_UNIT_LANGUAGES).seal()?;
        }
        24 => {
            // TABLE guard as on the `21` arm: a file without a registry has no
            // prior default to rewrite. The v22 columns the `WHERE` reads exist
            // wherever the table does, because the `21` arm adds them.
            if table_exists(tx, "lsp_servers")? {
                tx.execute(DDL_V25_TSC_LSP, [Value::Text(util::now_rfc3339()?)])
                    .seal()?;
            }
        }
        25 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(DDL_V26_ENRICHMENT_CLAIMS).seal()?;
        }
        26 => {
            // TABLE guard as on the `21` arm, then a per-column probe so a file
            // left with one of the two applied re-runs only the missing half.
            if table_exists(tx, "unit_language_rules")? {
                if !column_exists(tx, "unit_language_rules", "container_kind")? {
                    tx.execute_batch(DDL_V27_CONTAINER_KIND).seal()?;
                }
                if !column_exists(tx, "unit_language_rules", "container_scope")? {
                    tx.execute_batch(DDL_V27_CONTAINER_SCOPE).seal()?;
                }
            }
        }
        27 => {
            // TABLE guard as on the `21` arm: a file without a registry has no
            // row whose layout could be unspecified.
            if table_exists(tx, "lsp_servers")? {
                let now = util::now_rfc3339()?;
                tx.execute(DDL_V28_CLANGD_MARKERS, [Value::Text(now.clone())])
                    .seal()?;
                tx.execute(DDL_V28_GOPLS_MARKERS, [Value::Text(now)])
                    .seal()?;
            }
        }
        28 => {
            // TABLE guard as on the `21` arm, then a per-column probe so a file
            // left with one of the two applied re-runs only the missing half.
            if table_exists(tx, "lsp_servers")? {
                if !column_exists(tx, "lsp_servers", "initialization_options")? {
                    tx.execute_batch(DDL_V29_INIT_OPTIONS).seal()?;
                }
                if !column_exists(tx, "lsp_servers", "send_process_id")? {
                    tx.execute_batch(DDL_V29_SEND_PROCESS_ID).seal()?;
                }
            }
        }
        29 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(DDL_V30_ARTIFACT_ROOTS).seal()?;
        }
        30 => {
            // TABLE guard as on the `15` arm: a table a file never had carries
            // no row to give a uuid. The ALTER is not self-idempotent, so it
            // probes the column, as on the `4` arm.
            for table in V31_UUID_TABLES {
                if !table_exists(tx, table)? {
                    continue;
                }
                if !column_exists(tx, table, "uuid")? {
                    tx.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN uuid TEXT"))
                        .seal()?;
                }
                tx.execute_batch(&v31_uuid_ddl(table)).seal()?;
            }
        }
        from if from == SEEDED_HASH_STEP - 1 => {
            // Guarded as on the `4` arm: `ALTER ADD COLUMN` is not
            // self-idempotent. The table exists wherever the `22` arm ran.
            if !column_exists(tx, "shipped_seed_rows", "seeded_hash")? {
                tx.execute_batch(DDL_SEEDED_HASH).seal()?;
            }
        }
        PROMPT_PROFILES_STEP_FROM => {
            // TABLE guard as on the `15` arm, then the column probe as on the
            // `4` arm, so a part-applied file re-enters cleanly.
            if table_exists(tx, "prompt_groups")?
                && !column_exists(tx, "prompt_groups", "description")?
            {
                tx.execute_batch(DDL_PROMPT_GROUP_DESCRIPTION).seal()?;
            }
            tx.execute_batch(DDL_PROMPT_PROFILES).seal()?;
        }
        from if from == PHONE_LINK_RECHECK_STEP - 1 => {
            // TABLE guard as on the `15` arm: a file without `settings` has no
            // row to complete.
            if table_exists(tx, "settings")? {
                let shipped = crate::shipped_phone_link()?.tuning.settings_recheck_ms;
                let shipped = i64::try_from(shipped).map_err(|e| {
                    SettingsError::CorruptRow(format!(
                        "shipped phone_link settings_recheck_ms {shipped}: {e}"
                    ))
                })?;
                tx.execute(
                    DDL_PHONE_LINK_RECHECK,
                    [Value::Integer(shipped), Value::Text(util::now_rfc3339()?)],
                )
                .seal()?;
            }
        }
        from if from == UUID_MINT_TOTAL_STEP - 1 => {
            tx.execute_batch(DDL_UUID_MINT_TOTAL).seal()?;
            // Bumped unconditionally: a replay that rewrote nothing costs one
            // schema reload, and a skipped bump would leave other connections
            // minting from the text they already parsed.
            let mut rows = tx.query("PRAGMA schema_version", ()).seal()?;
            let cookie: i64 = rows
                .next()
                .ok_or_else(|| {
                    SettingsError::CorruptRow("PRAGMA schema_version returned no row".into())
                })?
                .get(0)
                .seal()?;
            tx.execute_batch(&format!("PRAGMA schema_version = {}", cookie + 1))
                .seal()?;
        }
        from if from == PROFILE_ENV_NAMES_STEP - 1 => {
            // Guarded as on the `4` arm: `ALTER ADD COLUMN` is not self-idempotent.
            if table_exists(tx, "harness_profiles")?
                && !column_exists(tx, "harness_profiles", "env_names")?
            {
                tx.execute_batch(DDL_PROFILE_ENV_NAMES).seal()?;
            }
        }
        from if from == ARTIFACT_TYPES_STEP - 1 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(&artifact_types_ddl()).seal()?;
        }
        from if from == ROUTE_EFFORT_STEP - 1 => {
            // Guarded as on the `4` arm: `ALTER ADD COLUMN` is not self-idempotent.
            if table_exists(tx, "agent_routes")? && !column_exists(tx, "agent_routes", "effort")? {
                tx.execute_batch(DDL_ROUTE_EFFORT).seal()?;
            }
        }
        from if from == LAGOM_ASSET_NAMES_STEP - 1 => {
            // TABLE guards as on the `15` arm: a file without a table has no row to rename or
            // delete. Both writes are idempotent, so a replay after a crash re-enters cleanly.
            if table_exists(tx, "agent_routes")? {
                crate::lagom_assets::rename_route_refs(tx)?;
            }
            if table_exists(tx, "settings")? {
                crate::lagom_assets::delete_policy_root_row(tx)?;
            }
        }
        from if from == LSP_STATUS_STEP - 1 => {
            // TABLE guard as on the `21` arm, then a per-column probe as on the `5` arm, so a
            // file left with some of the three applied re-runs only the missing ones.
            if table_exists(tx, "lsp_servers")? {
                for (column, ddl) in [
                    ("experimental_capabilities", DDL_LSP_EXPERIMENTAL),
                    ("ready_signals", DDL_LSP_READY_SIGNALS),
                    ("ready_failures", DDL_LSP_READY_FAILURES),
                ] {
                    if !column_exists(tx, "lsp_servers", column)? {
                        tx.execute_batch(ddl).seal()?;
                    }
                }
            }
        }
        from if from == TRUST_REQUESTS_STEP - 1 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(&trust_requests_ddl()).seal()?;
        }
        from if from == NOTICES_STEP - 1 => {
            // An older file can hold no `notices` row even where its seed record says one was
            // written, and the host seed never writes a recorded key twice, so every question
            // push from it would be refused. A fresh file gets the row from the host seed, as
            // every shipped default does. TABLE guard as on the `15` arm.
            if !fresh && table_exists(tx, "settings")? {
                tx.execute(
                    DDL_NOTICES_DEFAULT,
                    [
                        Value::Text(crate::NOTICES_KEY.to_owned()),
                        Value::Text(crate::notices::shipped_notices_text()?),
                        Value::Text(util::now_rfc3339()?),
                    ],
                )
                .seal()?;
            }
        }
        from if from == NEEDS_HUMAN_STEP - 1 => {
            // Guarded as on the `4` arm: `ALTER ADD COLUMN` is not self-idempotent. The seed
            // rides the same guard, so a file that already has the column keeps the choice
            // stored in it.
            if table_exists(tx, "workflow_board_columns")?
                && !column_exists(tx, "workflow_board_columns", "needs_human")?
            {
                tx.execute_batch(DDL_NEEDS_HUMAN).seal()?;
                tx.execute_batch(DDL_NEEDS_HUMAN_SEED).seal()?;
            }
        }
        from if from == TYPE_SPLIT_STEP - 1 => {
            // Per-column probe as on the `LSP_STATUS_STEP` arm: `ALTER ADD
            // COLUMN` is not self-idempotent.
            if table_exists(tx, "artifact_types")? {
                for (column, ddl) in [
                    ("splitter", DDL_TYPE_SPLITTER),
                    ("split_max_chars", DDL_TYPE_SPLIT_MAX_CHARS),
                ] {
                    if !column_exists(tx, "artifact_types", column)? {
                        tx.execute_batch(ddl).seal()?;
                    }
                }
            }
        }
        from if from == RETIRED_LANGUAGES_STEP - 1 => {
            // TABLE guards as on the `15` arm: a file without a table has no
            // row to remove.
            for (table, ddl) in [
                ("unit_kind_rules", DDL_RETIRE_UNIT_KINDS),
                ("unit_language_rules", DDL_RETIRE_UNIT_LANGUAGES),
                ("settings", DDL_RETIRE_UNIT_SETTINGS),
                ("lsp_servers", DDL_RETIRE_LSP_SERVERS),
            ] {
                if table_exists(tx, table)? {
                    tx.execute_batch(ddl).seal()?;
                }
            }
        }
        from if from == COLUMN_LABEL_STEP - 1 => {
            // Guarded as on the `NEEDS_HUMAN_STEP` arm: `ALTER ADD COLUMN` is not
            // self-idempotent, and the seed rides the guard so a replay never
            // rewrites a label the user cleared.
            if table_exists(tx, "workflow_board_columns")?
                && !column_exists(tx, "workflow_board_columns", "label")?
            {
                tx.execute_batch(DDL_COLUMN_LABEL).seal()?;
                tx.execute_batch(DDL_COLUMN_LABEL_SEED).seal()?;
            }
        }
        from if from == FILE_TRUST_STEP - 1 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(&file_trust_ddl()).seal()?;
        }
        from if from == PHONE_LINK_REPAINT_STEP - 1 => {
            // TABLE guard as on the `PHONE_LINK_RECHECK_STEP` arm.
            if table_exists(tx, "settings")? {
                let shipped = crate::shipped_phone_link()?.tuning.repaint_hold_ms;
                let shipped = i64::try_from(shipped).map_err(|e| {
                    SettingsError::CorruptRow(format!(
                        "shipped phone_link repaint_hold_ms {shipped}: {e}"
                    ))
                })?;
                tx.execute(
                    DDL_PHONE_LINK_REPAINT,
                    [Value::Integer(shipped), Value::Text(util::now_rfc3339()?)],
                )
                .seal()?;
            }
        }
        from if from == PHONE_LINK_REPLAY_STEP - 1 => {
            // TABLE guard as on the `PHONE_LINK_RECHECK_STEP` arm.
            if table_exists(tx, "settings")? {
                let shipped = crate::shipped_phone_link()?.tuning.replay_ring_bytes;
                let shipped = i64::try_from(shipped).map_err(|e| {
                    SettingsError::CorruptRow(format!(
                        "shipped phone_link replay_ring_bytes {shipped}: {e}"
                    ))
                })?;
                tx.execute(
                    DDL_PHONE_LINK_REPLAY,
                    [Value::Integer(shipped), Value::Text(util::now_rfc3339()?)],
                )
                .seal()?;
            }
        }
        from if from == LSP_IN_FLIGHT_STEP - 1 => {
            // TABLE guard as on the `PHONE_LINK_RECHECK_STEP` arm.
            if table_exists(tx, "settings")? {
                let shipped = crate::shipped_lsp_session_pool()?.query_in_flight.get();
                let shipped = i64::try_from(shipped).map_err(|e| {
                    SettingsError::CorruptRow(format!(
                        "shipped lsp.session_pool query_in_flight {shipped}: {e}"
                    ))
                })?;
                tx.execute(
                    DDL_LSP_IN_FLIGHT,
                    [Value::Integer(shipped), Value::Text(util::now_rfc3339()?)],
                )
                .seal()?;
            }
        }
        from if from == LSP_QUERY_WAIT_STEP - 1 => {
            // TABLE guard as on the `PHONE_LINK_RECHECK_STEP` arm.
            if table_exists(tx, "settings")? {
                let shipped = crate::shipped_lsp_session_bounds()?;
                let now = util::now_rfc3339()?;
                for (path, value) in [
                    ("$.call_timeout_ms", shipped.call_timeout_ms),
                    ("$.query_deadline_ms", shipped.query_deadline_ms),
                ] {
                    let value = i64::try_from(value).map_err(|e| {
                        SettingsError::CorruptRow(format!(
                            "shipped lsp.session_bounds {path} {value}: {e}"
                        ))
                    })?;
                    tx.execute(
                        DDL_LSP_QUERY_WAIT,
                        [
                            Value::Text(path.to_owned()),
                            Value::Integer(value),
                            Value::Text(now.clone()),
                        ],
                    )
                    .seal()?;
                }
            }
        }
        from if from == LSP_PRIVATE_HOME_STEP - 1 => {
            // TABLE guard as on the `21` arm, then a column probe as on the
            // `LSP_STATUS_STEP` arm: `ALTER ADD COLUMN` is not self-idempotent.
            if table_exists(tx, "lsp_servers")?
                && !column_exists(tx, "lsp_servers", "private_home")?
            {
                tx.execute_batch(DDL_LSP_PRIVATE_HOME).seal()?;
            }
        }
        from if from == LSP_WORKSPACE_STEP - 1 => {
            // As on the `LSP_PRIVATE_HOME_STEP` arm.
            if table_exists(tx, "lsp_servers")? && !column_exists(tx, "lsp_servers", "workspace")? {
                tx.execute_batch(DDL_LSP_WORKSPACE).seal()?;
            }
        }
        from if from == TERMINAL_SESSIONS_STEP - 1 => {
            // TABLE guard as on the `PHONE_LINK_RECHECK_STEP` arm.
            if table_exists(tx, "settings")? {
                let shipped = crate::shipped_terminal_sessions()?;
                let now = util::now_rfc3339()?;
                for (path, value) in [
                    ("$.name_max_chars", shipped.name_max_chars),
                    ("$.close_grace_ms", shipped.close_grace_ms),
                ] {
                    let value = i64::try_from(value.get()).map_err(|e| {
                        SettingsError::CorruptRow(format!(
                            "shipped terminal.sessions {path} {value}: {e}"
                        ))
                    })?;
                    tx.execute(
                        DDL_TERMINAL_SESSIONS_FIELD,
                        [
                            Value::Text(path.to_owned()),
                            Value::Integer(value),
                            Value::Text(now.clone()),
                        ],
                    )
                    .seal()?;
                }
            }
        }
        from if from == BOARD_CONTROL_STEP - 1 => {
            // The registries are CREATE IF NOT EXISTS and their seed is OR
            // IGNORE: both self-idempotent. Each column is probed, as on the
            // `LSP_STATUS_STEP` arm, and the Drafts seed rides the probe of the
            // `private` column, so a replay never brings back a column the user
            // removed.
            tx.execute_batch(&board_registries_ddl()).seal()?;
            tx.execute_batch(DDL_BOARD_REGISTRIES_SEED).seal()?;
            if table_exists(tx, "workflow_board_columns")? {
                let seed_drafts = !column_exists(tx, "workflow_board_columns", "private")?;
                for (column, ddl) in DDL_BOARD_COLUMN_FLAGS {
                    if !column_exists(tx, "workflow_board_columns", column)? {
                        tx.execute_batch(ddl).seal()?;
                    }
                }
                if seed_drafts {
                    tx.execute_batch(DDL_BOARD_DRAFTS_SEED).seal()?;
                }
            }
        }
        from if from == WORKBENCH_CHOSEN_STEP - 1 => {
            // TABLE guard as on the `PHONE_LINK_RECHECK_STEP` arm.
            if table_exists(tx, "settings")? {
                tx.execute(DDL_WORKBENCH_CHOSEN, [Value::Text(util::now_rfc3339()?)])
                    .seal()?;
            }
        }
        from if from == PHONE_LINK_PARTS_STEP - 1 => {
            // TABLE guard as on the `PHONE_LINK_RECHECK_STEP` arm.
            if table_exists(tx, "settings")? {
                let shipped = crate::shipped_phone_link()?.tuning;
                let now = util::now_rfc3339()?;
                for (path, value) in [
                    ("$.tuning.max_frame_bytes", shipped.max_frame_bytes),
                    ("$.tuning.reply_part_bytes", shipped.reply_part_bytes),
                    ("$.tuning.held_reply_bytes", shipped.held_reply_bytes),
                    ("$.tuning.held_reply_idle_ms", shipped.held_reply_idle_ms),
                ] {
                    let value = i64::try_from(value).map_err(|e| {
                        SettingsError::CorruptRow(format!("shipped phone_link {path} {value}: {e}"))
                    })?;
                    tx.execute(
                        DDL_PHONE_LINK_PARTS_FIELD,
                        [
                            Value::Text(path.to_owned()),
                            Value::Integer(value),
                            Value::Text(now.clone()),
                        ],
                    )
                    .seal()?;
                }
            }
        }
        from if from == SETTINGS_DECISIONS_STEP - 1 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(&settings_decisions_ddl()).seal()?;
        }
        from if from == LSP_QUERY_BOUNDS_STEP - 1 => {
            // As on the `LSP_PRIVATE_HOME_STEP` arm.
            if table_exists(tx, "lsp_servers")?
                && !column_exists(tx, "lsp_servers", "query_bounds")?
            {
                tx.execute_batch(DDL_LSP_QUERY_BOUNDS).seal()?;
            }
        }
        from if from == FILE_TRUST_OWN_ATTACH_STEP - 1 => {
            // As on the `LSP_PRIVATE_HOME_STEP` arm.
            if table_exists(tx, "file_trust")? && !column_exists(tx, "file_trust", "own_attach")? {
                tx.execute_batch(DDL_FILE_TRUST_OWN_ATTACH).seal()?;
            }
        }
        from if from == LSP_MISSING_EXECUTABLE_PATTERNS_STEP - 1 => {
            if table_exists(tx, "lsp_servers")?
                && !column_exists(tx, "lsp_servers", "missing_executable_patterns")?
            {
                tx.execute_batch(DDL_LSP_MISSING_EXECUTABLE_PATTERNS)
                    .seal()?;
            }
        }
        from if from == TERMINAL_LIVENESS_STEP - 1 => {
            // As on the `TERMINAL_SESSIONS_STEP` arm, whose field SQL it reuses.
            if table_exists(tx, "settings")? {
                let shipped = crate::shipped_terminal_sessions()?;
                let value = i64::try_from(shipped.liveness_check_ms.get()).map_err(|e| {
                    SettingsError::CorruptRow(format!(
                        "shipped terminal.sessions $.liveness_check_ms {}: {e}",
                        shipped.liveness_check_ms
                    ))
                })?;
                tx.execute(
                    DDL_TERMINAL_SESSIONS_FIELD,
                    [
                        Value::Text("$.liveness_check_ms".to_owned()),
                        Value::Integer(value),
                        Value::Text(util::now_rfc3339()?),
                    ],
                )
                .seal()?;
            }
        }
        from if from == COMMAND_CONTINUATION_STEP - 1 => {
            tx.execute_batch(&command_continuation_ddl()).seal()?;
        }
        from if from == BOARD_SEARCH_DEADLINE_STEP - 1 => {
            // A fresh file has no legacy declaration to migrate or record.
            if !fresh && table_exists(tx, "settings")? {
                let shipped = crate::shipped_board_search()?;
                shipped.validate()?;
                let deadline = shipped.search_deadline_ms.ok_or_else(|| {
                    SettingsError::CorruptRow(
                        "shipped board.search search_deadline_ms is absent".to_owned(),
                    )
                })?;
                let deadline = i64::try_from(deadline).map_err(|_| {
                    SettingsError::CorruptRow(
                        "shipped board.search search_deadline_ms exceeds SQLite integer range"
                            .to_owned(),
                    )
                })?;
                let now = util::now_rfc3339()?;
                // A present JSON null is a declaration error, not an absent field.
                let changed_rows = tx
                    .execute(
                        "UPDATE settings
                         SET value = json_set(value, '$.search_deadline_ms', ?1),
                             updated_at = ?2
                         WHERE key = 'board.search'
                           AND CASE WHEN json_valid(value) THEN
                               json_type(value) = 'object'
                               AND json_type(value, '$.search_deadline_ms') IS NULL
                           ELSE 0 END",
                        [Value::Integer(deadline), Value::Text(now.clone())],
                    )
                    .seal()?;
                let record = serde_json::json!({
                    "source_definition": "seed/board_search.json",
                    "changed_rows": changed_rows,
                });
                tx.execute(
                    "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT(key) DO UPDATE SET
                         value = excluded.value, updated_at = excluded.updated_at",
                    [
                        Value::Text("migration.board_search_deadline".to_owned()),
                        Value::Text(serde_json::to_string(&record)?),
                        Value::Text(now),
                    ],
                )
                .seal()?;
            }
        }
        from if from == BOARD_COMMENT_TIMEOUT_STEP - 1 => {
            if !fresh && table_exists(tx, "settings")? {
                let timeout = i64::try_from(crate::shipped_board_sync()?.comment_timeout_ms.get())
                    .map_err(|_| {
                        SettingsError::CorruptRow(
                            "shipped board.sync comment_timeout_ms exceeds SQLite integer range"
                                .to_owned(),
                        )
                    })?;
                tx.execute(
                    "UPDATE settings
                     SET value = json_set(value, '$.comment_timeout_ms', ?1), updated_at = ?2
                     WHERE key = 'board.sync'
                       AND CASE WHEN json_valid(value) THEN
                           json_type(value) = 'object'
                           AND json_type(value, '$.comment_timeout_ms') IS NULL
                       ELSE 0 END",
                    [Value::Integer(timeout), Value::Text(util::now_rfc3339()?)],
                )
                .seal()?;
            }
        }
        from if from == AGENT_TYPES_STEP - 1 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(&agent_types_ddl()).seal()?;
        }
        from if from == DECLARED_RUNS_STEP - 1 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(&declared_runs_ddl()).seal()?;
        }
        from if from == AGENT_FRESH_OR_KEPT_STEP - 1 => {
            if table_exists(tx, "agent_types")?
                && !column_exists(tx, "agent_types", "fresh_or_kept")?
            {
                tx.execute_batch(DDL_AGENT_FRESH_OR_KEPT).seal()?;
            }
        }
        from if from == AGENT_RECORDS_STEP - 1 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(&agent_records_ddl()).seal()?;
        }
        from if from == ROUTE_MAX_TURNS_STEP - 1 => {
            // NOT a `column_exists` guard alone — like v11 this is a
            // multi-statement rebuild, so the probe is the SURVIVOR.
            rebuild_agent_routes_for_max_turns(tx)?;
        }
        from if from == PHONE_LINK_REPAINT_WAIT_STEP - 1 => {
            if !fresh && table_exists(tx, "settings")? {
                let shipped = crate::shipped_phone_link()?.tuning.repaint_wait_limit_ms;
                let shipped = i64::try_from(shipped).map_err(|e| {
                    SettingsError::CorruptRow(format!(
                        "shipped phone_link repaint_wait_limit_ms {shipped}: {e}"
                    ))
                })?;
                tx.execute(
                    DDL_PHONE_LINK_REPAINT_WAIT,
                    [Value::Integer(shipped), Value::Text(util::now_rfc3339()?)],
                )
                .seal()?;
            }
        }
        from if from == START_ROWS_STEP - 1 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(&start_rows_ddl()).seal()?;
        }
        from if from == AGENT_RECORD_HOST_STEP - 1 => {
            if table_exists(tx, "agent_records")? {
                if !column_exists(tx, "agent_records", "host")? {
                    tx.execute_batch(DDL_AGENT_RECORD_HOST).seal()?;
                }
                if !column_exists(tx, "agent_records", "host_lock")? {
                    tx.execute_batch(DDL_AGENT_RECORD_HOST_LOCK).seal()?;
                }
            }
        }
        from if from == EVENT_STEP_INDEX_STEP - 1 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            // TABLE guard: a file with no events table has nothing to index.
            if table_exists(tx, "workflow_events")? {
                tx.execute_batch(DDL_EVENT_STEP_INDEX).seal()?;
            }
        }
        from if from == AGENT_TYPE_MODEL_STEP - 1 => {
            if table_exists(tx, "agent_types")? && !column_exists(tx, "agent_types", "model")? {
                tx.execute_batch(DDL_AGENT_TYPE_MODEL).seal()?;
            }
        }
        from if from == LAUNCH_CALL_STEP - 1 => {
            if table_exists(tx, "start_profiles")? && !column_exists(tx, "start_profiles", "model")?
            {
                tx.execute_batch(DDL_START_PROFILE_MODEL).seal()?;
            }
            if table_exists(tx, "agent_records")?
                && !column_exists(tx, "agent_records", "launch_call")?
            {
                tx.execute_batch(DDL_AGENT_RECORD_LAUNCH_CALL).seal()?;
            }
        }
        from if from == PROJECT_START_ROWS_STEP - 1 => {
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            tx.execute_batch(&project_start_rows_ddl()).seal()?;
        }
        from if from == AGENT_RECORD_HOST_BOOT_STEP - 1 => {
            if table_exists(tx, "agent_records")?
                && !column_exists(tx, "agent_records", "host_boot")?
            {
                tx.execute_batch(DDL_AGENT_RECORD_HOST_BOOT).seal()?;
            }
        }
        from if from == LSP_POOL_IDLE_STEP - 1 => {
            // A fresh file has no row an earlier release seeded.
            if !fresh && table_exists(tx, "settings")? {
                tx.execute(
                    DDL_LSP_POOL_IDLE,
                    [
                        Value::Integer(LSP_POOL_IDLE_MS),
                        Value::Text(util::now_rfc3339()?),
                    ],
                )
                .seal()?;
            }
        }
        from if from == CONDITIONAL_EVALUATING_STEP - 1 => {
            // A fresh file seeds the earlier names at v18 and this one here,
            // so no `fresh` guard. TABLE guard: a file with no vocabulary
            // table has nothing to seed into.
            if table_exists(tx, "workflow_event_names")? {
                tx.execute_batch(DDL_CONDITIONAL_EVALUATING).seal()?;
            }
        }
        from if from == AGENT_RECORD_EXIT_STEP - 1 => {
            if table_exists(tx, "agent_records")? {
                if !column_exists(tx, "agent_records", "exit_code")? {
                    tx.execute_batch(DDL_AGENT_RECORD_EXIT_CODE).seal()?;
                }
                if !column_exists(tx, "agent_records", "exit_signal")? {
                    tx.execute_batch(DDL_AGENT_RECORD_EXIT_SIGNAL).seal()?;
                }
            }
        }
        from if from == COMMAND_TABLES_DROP_STEP - 1 => {
            // A fresh file makes the tables at the command step and drops them
            // here, so no `fresh` guard; `IF EXISTS` makes a replay a no-op.
            tx.execute_batch(DDL_DROP_COMMAND_TABLES).seal()?;
        }
        from if from == BOARD_START_WAIT_STEP - 1 => {
            if table_exists(tx, "settings")? {
                let wait = crate::shipped_phone_link()?.tuning.board_start_wait_ms;
                let value = i64::try_from(wait).map_err(|e| {
                    SettingsError::CorruptRow(format!("shipped board_start_wait_ms {wait}: {e}"))
                })?;
                tx.execute(
                    DDL_PHONE_LINK_PARTS_FIELD,
                    [
                        Value::Text("$.tuning.board_start_wait_ms".into()),
                        Value::Integer(value),
                        Value::Text(util::now_rfc3339()?),
                    ],
                )
                .seal()?;
            }
        }
        from if from == AGENT_PROCESS_IDENTITY_STEP - 1 => {
            if table_exists(tx, "agent_records")? {
                // Only records already present at upgrade qualify for the legacy takeover policy.
                // A new launch may also have no child identity yet.
                if !column_exists(tx, "agent_records", "legacy_process_record")? {
                    tx.execute_batch("ALTER TABLE agent_records ADD COLUMN legacy_process_record INTEGER NOT NULL DEFAULT 0 CHECK (legacy_process_record IN (0, 1));
                                      UPDATE agent_records SET legacy_process_record = 1;").seal()?;
                }
                if !column_exists(tx, "agent_records", "agent_pid")? {
                    tx.execute_batch("ALTER TABLE agent_records ADD COLUMN agent_pid INTEGER CHECK(agent_pid > 0)").seal()?;
                }
                if !column_exists(tx, "agent_records", "agent_start_time")? {
                    tx.execute_batch("ALTER TABLE agent_records ADD COLUMN agent_start_time INTEGER CHECK ((agent_pid IS NULL) = (agent_start_time IS NULL) AND agent_start_time >= 0)").seal()?;
                }
            }
        }
        // Unreachable while every version below SCHEMA_VERSION has a step above.
        other => {
            return Err(SettingsError::CorruptRow(format!(
                "no migration step from schema version {other}"
            )));
        }
    }
    Ok(())
}

/// A fixture of the file a release left at `version`: every step below it run
/// and stamped, each in its own transaction, as [`migrate`] runs them.
#[cfg(test)]
pub(crate) async fn migrate_to(conn: &Connection, version: i64) -> Result<(), SettingsError> {
    for from in 0..version {
        conn.with_conn(move |conn| {
            let tx = begin_migration_tx(conn)?;
            apply_step(&tx, from)?;
            tx.execute_batch(&stamp_sql(from + 1)).seal()?;
            commit_migration_tx(tx)
        })
        .await?;
    }
    Ok(())
}

/// A fixture with no command tables, stamped as the file before the command
/// step: the current schema, which has dropped them, under that older stamp.
#[cfg(test)]
pub(crate) async fn before_command_step(conn: &Connection) -> Result<(), SettingsError> {
    migrate(conn).await?;
    conn.with_conn(|conn| {
        let tx = begin_migration_tx(conn)?;
        tx.execute_batch(&stamp_sql(COMMAND_CONTINUATION_STEP - 1))
            .seal()?;
        commit_migration_tx(tx)
    })
    .await
}

/// Migrates the connection's database up to [`SCHEMA_VERSION`].
///
/// Idempotent: a file already at the target version returns `Ok` untouched.
/// A file at a version this build does not know is refused with
/// [`SettingsError::UnsupportedSchemaVersion`].
///
/// # Errors
/// Driver failures, a `user_version` above [`SCHEMA_VERSION`], an unavailable
/// `secure_delete` ([`SettingsError::SecureDeleteUnavailable`]), unavailable
/// `foreign_keys` ([`SettingsError::ForeignKeysUnavailable`]), a BUSY
/// checkpoint ([`checkpoint_truncate`]), or a contended `BEGIN` or `COMMIT`
/// ([`SettingsError::LockRetryExhausted`] — see [`migrate_with_stamp`]).
pub(crate) async fn migrate(conn: &Connection) -> Result<(), SettingsError> {
    migrate_with_stamp(conn, stamp_sql).await
}

/// [`migrate`] for a file the openers leave in WAL: the pending steps, then
/// the switch to WAL, as ONE guarded upgrade on one turn. The file is changed only when
/// a step is due or its journal mode is not WAL; a current file already in WAL
/// is opened by reads alone.
///
/// # Errors
/// As [`migrate`], or [`SettingsError::WriteAheadLogUnavailable`].
pub(crate) async fn migrate_file(conn: &Connection) -> Result<(), SettingsError> {
    conn.with_conn(|conn| {
        enable_secure_delete(conn)?;
        enable_foreign_keys(conn)?;
        upgrade::guarded(conn, probe_file, |conn, steps_from, leave| {
            if let Some(found) = steps_from {
                apply_pending(conn, found, stamp_sql, leave)?;
            }
            switch_to_wal(conn, leave)
        })?;
        ready_for_checkpoint(conn)
    })
    .await
}

/// [`probe`], and for a file with no step due whether its journal mode is
/// still to be switched. `Due` carries the version the steps start from, or
/// `None` when only the mode is due.
///
/// # Errors
/// As [`probe`].
fn probe_file(conn: &rusqlite::Connection) -> Result<Probe<Option<i64>>, SettingsError> {
    if let Probe::Due(found) = probe(conn)? {
        return Ok(Probe::Due(Some(found)));
    }
    // The first statement of an open that needs the file's pages, so a rival's
    // brief lock is met through the shared budget, as the switch itself is.
    let mode: String = retry::run_in_turn_with_lock_retry(
        || conn.query_row("PRAGMA journal_mode", (), |row| row.get(0)),
        |_| (),
    )?;
    Ok(if mode.eq_ignore_ascii_case("wal") {
        Probe::Current
    } else {
        Probe::Due(None)
    })
}

/// [`migrate_on`] as ONE operation on `conn`: the pragmas, the version read and
/// every pending step run on one turn, so no other caller of the handle can run
/// a statement between two steps.
async fn migrate_with_stamp(
    conn: &Connection,
    stamp: fn(i64) -> String,
) -> Result<(), SettingsError> {
    conn.with_conn(move |conn| migrate_on(conn, stamp)).await
}

/// The per-connection pragmas, then the guarded upgrade: [`probe`] reads the version with no
/// lock, and [`apply_pending`] runs only on a file it found below [`SCHEMA_VERSION`].
fn migrate_on(conn: &rusqlite::Connection, stamp: fn(i64) -> String) -> Result<(), SettingsError> {
    // FIRST, ahead of the version read: `secure_delete` is per-connection, so an ALREADY-CURRENT
    // file (which skips every step below) needs it just as much as an upgrading one, and it must
    // be established before ANY page of this connection's lifetime can be freed.
    enable_secure_delete(conn)?;
    // Same reasoning, same place: per-connection, and it must hold before any route write lands.
    enable_foreign_keys(conn)?;
    upgrade::guarded(conn, probe, |conn, found, leave| {
        apply_pending(conn, found, stamp, leave)
    })
}

/// Whether the file is below [`SCHEMA_VERSION`], and the version found. It
/// takes no lock, so a current file opens without one.
///
/// # Errors
/// Driver failures, or a `user_version` above [`SCHEMA_VERSION`].
fn probe(conn: &rusqlite::Connection) -> Result<Probe<i64>, SettingsError> {
    let found = user_version(conn)?;
    if found > SCHEMA_VERSION {
        return Err(SettingsError::UnsupportedSchemaVersion {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    Ok(if found == SCHEMA_VERSION {
        Probe::Current
    } else {
        Probe::Due(found)
    })
}

/// THE STEP RUNNER: one transaction per step, carrying that step's DDL and the
/// `user_version` stamp that records it, so neither can be observed without the
/// other. `stamp` is the injectable half — production passes [`stamp_sql`].
///
/// ONE RUN OF EACH STEP, however many connections migrate the file at once: each step reads
/// `user_version` again under its write lock and runs the step THAT version calls for, so a
/// rival's finished step never runs twice and the stamp never goes below the file's. `found`
/// is what [`probe`] read with no lock.
///
/// CONTENTION COST IS PER ACQUISITION, and a step has TWO: `BEGIN` through [`begin_migration_tx`]
/// and `COMMIT` through [`commit_migration_tx`], each one budget of
/// [`retry::LOCK_RETRY_MAX_ATTEMPTS`] attempts (63 ms of waits, plus SQLite's own wait per
/// attempt). A lock held THROUGHOUT does not multiply: the first acquisition exhausts and the
/// open fails loud with [`SettingsError::LockRetryExhausted`].
///
/// # Errors
/// As [`migrate`].
fn apply_pending(
    conn: &rusqlite::Connection,
    found: i64,
    stamp: fn(i64) -> String,
    leave: &UpgradeLeave,
) -> Result<(), SettingsError> {
    // `fresh` is fixed at the probe's read: right when every opener is this build. An older build
    // seeding in between is rare, card edge-settings-migration-freshness-mixed-builds-2026-11-14.
    let mut v = found;
    let fresh = v == 0;
    // Step-wise from the on-disk version to SCHEMA_VERSION, ONE TRANSACTION PER STEP: the DDL and
    // the stamp that records it commit together, so no crash and no reader can see a migrated
    // schema still carrying the old version, or the reverse. An error leaves the transaction to
    // drop, which rolls it back, as does a version a rival already took to the end. Per step
    // rather than one for the whole run, because the v10 arm's checkpoint sits between commits.
    while v != SCHEMA_VERSION {
        if v > SCHEMA_VERSION {
            return Err(SettingsError::UnsupportedSchemaVersion {
                found: v,
                supported: SCHEMA_VERSION,
            });
        }
        let tx = begin_migration_tx(conn)?;
        v = user_version(&tx)?;
        if v < SCHEMA_VERSION {
            apply_step_on(&tx, v, fresh, leave)?;
            tx.execute_batch(&stamp(v + 1)).seal()?;
            commit_migration_tx(tx)?;
            if v == 9 {
                // AFTER the commit and outside the v10 DROP guard: a checkpoint retires WAL
                // frames, which it cannot do from inside a transaction. A no-op under the
                // rollback journal this step runs in (`docs/evidence/D2A_V10_DELETE_MODE.txt`
                // M2). See `checkpoint_truncate`.
                checkpoint_truncate(conn)?;
            }
            v += 1;
        }
    }
    // NO auto-reap here. `settings.db` is NOT single-process — a concurrent `hylla trust list` (or
    // a second serve) opening the same file must NOT clear a LIVE holder's in-flight ref, which a
    // boot reap would do (it cannot tell a crash-stale ref from a live one). A stale
    // `reserve_refs > 0` is left conservative-safe (it blocks the unbind guard, so the binding is
    // retained, never handed to a rival) and DIAGNOSABLE via `trust_list`; the operator clears it
    // with the EXPLICIT [`crate::SettingsDb::trust_repair_stale_reserves`] repair. Lease-based
    // automatic repair = roadmap (docs/DEFERRED.md).
    Ok(())
}

/// EXPLICIT operator repair for the first-write reserve refcount. A
/// `reserve_refs > 0` row left after a CRASH permanently blocks rivals (the `reserve_refs = 0` unbind
/// guard in [`crate::SettingsDb::trust_release_write`] is unsatisfiable). This
/// clears every in-flight ref AND unbinds any root whose pin never became
/// durable (`bound_durable = 0`, no leg ever wrote under it), while KEEPING a
/// `bound_durable = 1` root pinned — that pin is a real, already-written claim.
///
/// Caller-INITIATED (`hylla trust repair`), so running it IS the operator's
/// assertion that NO live holder exists — never run
/// automatically where it could clobber a concurrent process's live ref. Returns
/// the row count cleared (0 = nothing stale). The columns are present because the
/// caller opened through [`migrate`] (>= v6).
pub(crate) async fn repair_stale_reserves(conn: &Connection) -> Result<u64, SettingsError> {
    // Counted from the rows the update itself returns, never from the
    // connection's change counter.
    let cleared = conn
        .query(
            "UPDATE trusted_paths
                SET reserve_refs = 0,
                    artifact_id = CASE WHEN bound_durable = 0 THEN NULL ELSE artifact_id END
              WHERE reserve_refs > 0
          RETURNING path",
            (),
        )
        .await
        .seal()?
        .len();
    Ok(cleared as u64)
}

/// A REAL v9 file: every shipped DDL through [`DDL_V9`], stamped 9, carrying one
/// legacy `harness_profiles` row with an `env` blob — the only shape on which a
/// later [`crate::SettingsDb::open`] actually reaches the v10 harvest's settings
/// upsert.
///
/// Here rather than in a test module because the `DDL_V*` blocks are private and
/// FROZEN: `retry.rs` locks that upsert's contention budget and must contend the
/// shape the real producer left on disk, not a hand-built imitation.
#[cfg(test)]
pub(crate) async fn seed_v9_file_with_env(path: &camino::Utf8Path) -> Result<(), SettingsError> {
    let conn = Connection::open(path.as_std_path()).await?;
    for ddl in [
        DDL_V1,
        DDL_V2,
        DDL_V3,
        DDL_V4,
        DDL_V5,
        DDL_V6_REFS,
        DDL_V6_DURABLE,
        DDL_V7,
        DDL_V8,
        DDL_V9,
    ] {
        conn.execute_batch(ddl).await?;
    }
    conn.execute(
        "INSERT INTO harness_profiles (prefix, cmd, headless_cmd, args, env, cwd, config_dir, \
         mcp_seed, output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, \
         updated_at) VALUES ('a', 'c', 'c', '[]', '{\"A\":\"1\"}', NULL, '/cfg', NULL, 'text', \
         1000, 'none', NULL, NULL, '2020-01-01T00:00:00Z')",
        (),
    )
    .await?;
    conn.execute_batch("PRAGMA user_version = 9").await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // The helpers below take the names of the production functions they run,
    // so a test reads as the migration does. Production runs each inside the
    // migration's own turn; a test asks for one alone, on a turn of its own.

    async fn user_version(conn: &Connection) -> Result<i64, SettingsError> {
        conn.with_conn(super::user_version).await
    }

    async fn column_exists(
        conn: &Connection,
        table: &str,
        column: &str,
    ) -> Result<bool, SettingsError> {
        let (table, column) = (table.to_owned(), column.to_owned());
        conn.with_conn(move |conn| super::column_exists(conn, &table, &column))
            .await
    }

    async fn enable_secure_delete(conn: &Connection) -> Result<(), SettingsError> {
        conn.with_conn(super::enable_secure_delete).await
    }

    async fn enable_foreign_keys(conn: &Connection) -> Result<(), SettingsError> {
        conn.with_conn(super::enable_foreign_keys).await
    }

    async fn record_dropped_env_names(conn: &Connection) -> Result<(), SettingsError> {
        conn.with_conn(super::record_dropped_env_names).await
    }

    async fn checkpoint_truncate(conn: &Connection) -> Result<(), SettingsError> {
        conn.with_conn(super::checkpoint_truncate).await
    }

    /// Runs the ONE step that leaves `from` in its own transaction and commits
    /// it WITHOUT the version stamp: the state a replay of that step meets.
    async fn run_step(conn: &Connection, from: i64) -> Result<(), SettingsError> {
        conn.with_conn(move |conn| {
            let tx = begin_migration_tx(conn)?;
            apply_step(&tx, from)?;
            commit_migration_tx(tx)
        })
        .await
    }

    /// Runs the ONE step that leaves `from`, stamped `from + 1`, in one
    /// transaction, as [`migrate`] does.
    async fn advance(conn: &Connection, from: i64) -> Result<(), SettingsError> {
        conn.with_conn(move |conn| {
            let tx = begin_migration_tx(conn)?;
            apply_step(&tx, from)?;
            tx.execute_batch(&stamp_sql(from + 1)).seal()?;
            commit_migration_tx(tx)
        })
        .await
    }

    /// Over a made-up file of every earlier format: the probe says due; after
    /// the apply it says current; and a second apply, on the now current file,
    /// leaves its bytes as they were.
    #[tokio::test]
    async fn every_earlier_format_is_due_once_and_a_current_file_is_left_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ladder_path = dir.path().join("ladder.db");
        let ladder = Connection::open(&ladder_path).await.expect("open");
        for format in 0..=SCHEMA_VERSION {
            // The ladder file is at `format` and idle, so its bytes are a whole file.
            let path = dir.path().join(format!("format-{format}.db"));
            if ladder_path.exists() {
                std::fs::copy(&ladder_path, &path).expect("copy the earlier format");
            }
            let conn = Connection::open(&path).await.expect("open");
            let due = conn.with_conn(probe).await.expect("probe");
            assert_eq!(
                due,
                if format < SCHEMA_VERSION {
                    Probe::Due(format)
                } else {
                    Probe::Current
                },
                "format {format}"
            );

            migrate(&conn).await.expect("upgrade");
            assert_eq!(
                conn.with_conn(probe).await.expect("probe"),
                Probe::Current,
                "format {format}: still due after its apply"
            );

            let before = std::fs::read(&path).expect("read the file");
            conn.with_conn(move |conn| {
                // The stale version an opener read before a rival finished the upgrade: the
                // apply takes its write lock, reads the version again and must then write nothing.
                apply_pending(conn, format, stamp_sql, &UpgradeLeave::for_test())
            })
            .await
            .expect("apply on a current file");
            let after = std::fs::read(&path).expect("read the file");
            assert!(
                before == after,
                "format {format}: an apply changed a current file"
            );

            if format < SCHEMA_VERSION {
                advance(&ladder, format).await.expect("the next format");
            }
        }
    }

    /// The public open upgrades a made-up file of every earlier format: the
    /// handle it returns reads a phone link saved before the newest step with
    /// that step's value, and a second, plain connection reads this build's
    /// version from the file.
    #[tokio::test]
    async fn the_public_open_upgrades_every_earlier_format() {
        /// The first step makes the `settings` table.
        const FIRST_FORMAT_WITH_SETTINGS: i64 = 1;
        let dir = tempfile::tempdir().expect("tempdir");
        let ladder_path = dir.path().join("ladder.db");
        let ladder = Connection::open(&ladder_path).await.expect("open");
        for format in 0..SCHEMA_VERSION {
            // The ladder file is at `format` and idle, so its bytes are a whole file.
            let path = dir.path().join(format!("format-{format}.db"));
            if ladder_path.exists() {
                std::fs::copy(&ladder_path, &path).expect("copy the earlier format");
            }
            let utf8 = camino::Utf8PathBuf::from_path_buf(path.clone()).expect("utf8");
            // Before the repaint step, the wait must be derived from this long hold.
            // From that step on, later migrations must preserve an explicit wait.
            let mut saved =
                serde_json::to_value(crate::shipped_phone_link().expect("shipped")).expect("json");
            let tuning = saved["tuning"].as_object_mut().expect("tuning");
            let expected_wait = if format < PHONE_LINK_REPAINT_WAIT_STEP {
                tuning.remove("repaint_wait_limit_ms").expect("the field");
                3_600_000
            } else {
                tuning.insert("repaint_wait_limit_ms".to_owned(), 3_700_000.into());
                3_700_000
            };
            tuning.insert("repaint_hold_ms".to_owned(), 3_600_000.into());
            let seeded = rusqlite::Connection::open(&path)
                .expect("a plain connection")
                .execute(
                    "INSERT INTO settings (key, value, updated_at) \
                     VALUES ('phone_link', ?1, '2020-01-01T00:00:00Z')",
                    [saved.to_string()],
                )
                .is_ok();
            assert_eq!(
                seeded,
                format >= FIRST_FORMAT_WITH_SETTINGS,
                "format {format}: whether the earlier file can hold a settings row"
            );

            let db = crate::SettingsDb::open(&utf8)
                .await
                .unwrap_or_else(|e| panic!("format {format}: the open failed: {e}"));
            let link = db.phone_link().await.unwrap_or_else(|e| {
                panic!("format {format}: the phone link could not be read: {e}")
            });
            assert_eq!(
                link.map(|link| (
                    link.tuning.repaint_hold_ms,
                    link.tuning.repaint_wait_limit_ms
                )),
                seeded.then_some((3_600_000, expected_wait)),
                "format {format}: the phone link read through the opened handle"
            );
            drop(db);

            let seen = rusqlite::Connection::open(&path).expect("a plain connection");
            let version: i64 = seen
                .query_row("PRAGMA user_version", (), |row| row.get(0))
                .expect("the version");
            assert_eq!(
                version, SCHEMA_VERSION,
                "format {format}: the open left the file at an earlier format"
            );

            advance(&ladder, format).await.expect("the next format");
        }
    }

    #[tokio::test]
    async fn board_comment_timeout_upgrade_preserves_edits_and_invalid_values() {
        for (before, expected) in [
            (
                serde_json::json!({"mark_poll_ms": 1234, "archived_page_bytes": 5678}),
                serde_json::json!({"mark_poll_ms": 1234, "archived_page_bytes": 5678, "comment_timeout_ms": 60000}),
            ),
            (
                serde_json::json!({"mark_poll_ms": 1234, "archived_page_bytes": 5678, "comment_timeout_ms": 73000}),
                serde_json::json!({"mark_poll_ms": 1234, "archived_page_bytes": 5678, "comment_timeout_ms": 73000}),
            ),
            (
                serde_json::json!({"comment_timeout_ms": null}),
                serde_json::json!({"comment_timeout_ms": null}),
            ),
            (
                serde_json::json!({"comment_timeout_ms": 0}),
                serde_json::json!({"comment_timeout_ms": 0}),
            ),
        ] {
            let conn = Connection::open_in_memory().await.expect("open");
            for from in 0..BOARD_COMMENT_TIMEOUT_STEP - 1 {
                advance(&conn, from).await.expect("earlier step");
            }
            conn.execute(
                "INSERT INTO settings (key, value, updated_at) VALUES ('board.sync', ?1, 'then')",
                [Value::Text(serde_json::to_string(&before).expect("JSON"))],
            )
            .await
            .expect("legacy declaration");
            migrate(&conn).await.expect("upgrade");
            migrate(&conn).await.expect("reopen");
            let mut rows = conn
                .query("SELECT value FROM settings WHERE key='board.sync'", ())
                .await
                .expect("read");
            let actual: String = rows.next().expect("row").get(0).expect("value");
            assert_eq!(
                serde_json::from_str::<JsonValue>(&actual).expect("JSON"),
                expected
            );
            assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
        }
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..BOARD_COMMENT_TIMEOUT_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        migrate(&conn).await.expect("absent stays absent");
        let mut rows = conn
            .query("SELECT key FROM settings WHERE key='board.sync'", ())
            .await
            .expect("read");
        assert!(rows.next().is_none());
    }

    #[tokio::test]
    async fn board_comment_timeout_upgrade_preserves_non_object_rows() {
        for raw in ["[]", "[1,2]", "null", "42"] {
            let conn = Connection::open_in_memory().await.expect("open");
            for from in 0..BOARD_COMMENT_TIMEOUT_STEP - 1 {
                advance(&conn, from).await.expect("earlier step");
            }
            conn.execute(
                "INSERT INTO settings (key, value, updated_at) VALUES ('board.sync', ?1, 'then')",
                [Value::Text(raw.to_owned())],
            )
            .await
            .expect("legacy invalid declaration");
            migrate(&conn).await.expect("upgrade preserves invalid row");
            migrate(&conn).await.expect("reopen");
            let mut rows = conn
                .query(
                    "SELECT value, updated_at FROM settings WHERE key='board.sync'",
                    (),
                )
                .await
                .expect("read");
            let row = rows.next().expect("row");
            assert_eq!(row.get::<String>(0).expect("value"), raw);
            assert_eq!(row.get::<String>(1).expect("timestamp"), "then");
            assert!(
                serde_json::from_str::<crate::BoardSync>(raw).is_err(),
                "invalid declaration must not become valid: {raw}"
            );
            assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
            drop(rows);
            let settings = crate::SettingsDb::over(conn);
            assert!(
                settings.board_sync().await.is_err(),
                "the settings reader must refuse: {raw}"
            );
        }
    }

    #[tokio::test]
    async fn command_schema_upgrade_is_atomic_and_preserves_legacy_rows() {
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..COMMAND_CONTINUATION_STEP - 1 {
            advance(&conn, from).await.expect("legacy step");
        }
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES ('legacy', 'true', 'then')",
            (),
        )
        .await
        .expect("legacy row");
        migrate(&conn).await.expect("upgrade");
        for table in [
            "command_continuations",
            "command_outbox",
            "command_reattach_operations",
        ] {
            assert!(
                !table_present(&conn, table).await,
                "the drop step leaves {table}"
            );
        }
        migrate(&conn).await.expect("current reopen");
        let mut rows = conn
            .query("SELECT value FROM settings WHERE key = 'legacy'", ())
            .await
            .expect("query");
        assert_eq!(
            rows.next().expect("row").get::<String>(0).expect("value"),
            "true"
        );
        assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
    }

    #[tokio::test]
    async fn command_schema_stamp_failure_rolls_back_all_command_tables() {
        fn fail_command_stamp(version: i64) -> String {
            if version == COMMAND_CONTINUATION_STEP {
                format!(
                    "{}; INSERT INTO no_such_stamp_target VALUES (1)",
                    stamp_sql(version)
                )
            } else {
                stamp_sql(version)
            }
        }
        let conn = Connection::open_in_memory().await.expect("open");
        before_command_step(&conn).await.expect("legacy schema");
        assert!(migrate_with_stamp(&conn, fail_command_stamp).await.is_err());
        assert_eq!(
            user_version(&conn).await.expect("version"),
            COMMAND_CONTINUATION_STEP - 1
        );
        for table in [
            "command_continuations",
            "command_outbox",
            "command_reattach_operations",
        ] {
            assert!(!table_present(&conn, table).await, "partial {table}");
        }
        migrate(&conn).await.expect("retry succeeds");
    }

    #[tokio::test]
    async fn command_schema_refuses_partial_schema_without_stamping_or_new_tables() {
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..COMMAND_CONTINUATION_STEP - 1 {
            advance(&conn, from).await.expect("legacy step");
        }
        conn.execute_batch("CREATE TABLE command_continuations (request_id TEXT);")
            .await
            .expect("inconsistent schema");
        assert!(migrate(&conn).await.is_err());
        assert_eq!(
            user_version(&conn).await.expect("version"),
            COMMAND_CONTINUATION_STEP - 1
        );
        assert!(!table_present(&conn, "command_outbox").await);
        assert!(!table_present(&conn, "command_reattach_operations").await);
    }

    /// A file the previous build left has no `agent_types`; opening it adds the
    /// table, keeps what was stored, and a replay of the step changes nothing.
    #[tokio::test]
    async fn agent_types_step_adds_the_table_to_a_file_from_the_previous_build() {
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..AGENT_TYPES_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        assert!(
            !table_present(&conn, "agent_types").await,
            "the previous build's file must lack the table, or this test proves nothing"
        );
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES ('legacy', 'true', 'then')",
            (),
        )
        .await
        .expect("legacy row");
        migrate(&conn).await.expect("upgrade");
        assert!(table_present(&conn, "agent_types").await);
        assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
        run_step(&conn, AGENT_TYPES_STEP - 1)
            .await
            .expect("a replayed step is a no-op");
        migrate(&conn).await.expect("reopen");
        let mut rows = conn
            .query("SELECT value FROM settings WHERE key = 'legacy'", ())
            .await
            .expect("query");
        assert_eq!(
            rows.next().expect("row").get::<String>(0).expect("value"),
            "true"
        );
    }

    /// A file the previous build left has no `declared_runs`; opening it adds
    /// the table and keeps what was stored, including an agent type.
    #[tokio::test]
    async fn declared_runs_step_adds_the_table_and_keeps_rows() {
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..DECLARED_RUNS_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        assert!(
            !table_present(&conn, "declared_runs").await,
            "the previous build's file must lack the table, or this test proves nothing"
        );
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES ('legacy', 'true', 'then')",
            (),
        )
        .await
        .expect("legacy row");
        conn.execute(
            "INSERT INTO agent_types (name, constitutions, lagom_limit, profile, prompt_parts,
                 skills, naming_rule, start_folder_rule, working_folder_rule, when_cut_off,
                 created_at, updated_at)
             VALUES ('kept-type', '[]', 'builder', 'p', '[]', '[]', 'n', 's', 'w', 'offer',
                 'then', 'then')",
            (),
        )
        .await
        .expect("agent type row");
        migrate(&conn).await.expect("upgrade");
        assert!(table_present(&conn, "declared_runs").await);
        assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
        let mut rows = conn
            .query("SELECT value FROM settings WHERE key = 'legacy'", ())
            .await
            .expect("query");
        assert_eq!(
            rows.next().expect("row").get::<String>(0).expect("value"),
            "true"
        );
        let mut rows = conn
            .query(
                "SELECT when_cut_off FROM agent_types WHERE name = 'kept-type'",
                (),
            )
            .await
            .expect("query");
        assert_eq!(
            rows.next().expect("row").get::<String>(0).expect("value"),
            "offer"
        );
    }

    /// A replay of the declared-runs step changes nothing: a stored entry
    /// stays, and the table is not made twice.
    #[tokio::test]
    async fn declared_runs_step_replay_changes_nothing() {
        let conn = Connection::open_in_memory().await.expect("open");
        migrate(&conn).await.expect("fresh");
        assert!(table_present(&conn, "declared_runs").await);
        conn.execute(
            "INSERT INTO declared_runs (name, argv, folder_rule, created_at, updated_at)
             VALUES ('kept-run', '[\"cargo\",\"test\"]', 'the asked folder', 'then', 'then')",
            (),
        )
        .await
        .expect("declared run row");
        run_step(&conn, DECLARED_RUNS_STEP - 1)
            .await
            .expect("a replayed step is a no-op");
        migrate(&conn).await.expect("reopen");
        assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
        let mut rows = conn
            .query("SELECT name, argv, folder_rule FROM declared_runs", ())
            .await
            .expect("query");
        let row = rows.next().expect("the stored entry stays");
        assert_eq!(row.get::<String>(0).expect("name"), "kept-run");
        assert_eq!(row.get::<String>(1).expect("argv"), "[\"cargo\",\"test\"]");
        assert_eq!(row.get::<String>(2).expect("rule"), "the asked folder");
        assert!(rows.next().is_none(), "the replay wrote a row");
    }

    /// A type the previous build stored has no `fresh_or_kept`; opening the
    /// file adds the column, the type reads as following the board, and a
    /// replay of the step changes nothing.
    #[tokio::test]
    async fn fresh_or_kept_step_reads_an_existing_type_as_following_the_board() {
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..AGENT_FRESH_OR_KEPT_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        assert!(
            !column_exists(&conn, "agent_types", "fresh_or_kept")
                .await
                .expect("table_info"),
            "the previous build's file must lack the column, or this test proves nothing"
        );
        conn.execute(
            "INSERT INTO agent_types (name, constitutions, lagom_limit, profile, prompt_parts,
                 skills, naming_rule, start_folder_rule, working_folder_rule, when_cut_off,
                 created_at, updated_at)
             VALUES ('kept-type', '[]', 'builder', 'p', '[]', '[]', 'n', 's', 'w', 'offer',
                 '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("agent type row");
        migrate(&conn).await.expect("upgrade");
        assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
        run_step(&conn, AGENT_FRESH_OR_KEPT_STEP - 1)
            .await
            .expect("a replayed step is a no-op");
        migrate(&conn).await.expect("reopen");
        let settings = crate::SettingsDb::over(conn);
        let row = settings
            .agent_type_get_by_name("kept-type")
            .await
            .expect("read")
            .expect("the stored type stays");
        assert_eq!(
            row.declaration.fresh_or_kept,
            crate::AgentTypeFreshOrKept::FollowBoard
        );
        assert_eq!(row.declaration.when_cut_off, crate::WhenCutOff::Offer);
    }

    /// A file the previous build left has neither agent-record table; opening
    /// it adds both and keeps what was stored, including an agent type.
    #[tokio::test]
    async fn agent_record_step_adds_both_tables_and_keeps_rows() {
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..AGENT_RECORDS_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        assert_eq!(
            user_version(&conn).await.expect("version"),
            AGENT_FRESH_OR_KEPT_STEP
        );
        assert!(
            !table_present(&conn, "agent_records").await
                && !table_present(&conn, "agent_short_ids_given").await,
            "the previous build's file must lack the tables, or this test proves nothing"
        );
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES ('legacy', 'true', 'then')",
            (),
        )
        .await
        .expect("legacy row");
        conn.execute(
            "INSERT INTO agent_types (name, constitutions, lagom_limit, profile, prompt_parts,
                 skills, naming_rule, start_folder_rule, working_folder_rule, when_cut_off,
                 fresh_or_kept, created_at, updated_at)
             VALUES ('kept-type', '[]', 'builder', 'p', '[]', '[]', 'n', 's', 'w', 'offer',
                 'kept', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("agent type row");
        migrate(&conn).await.expect("upgrade");
        assert!(table_present(&conn, "agent_records").await);
        assert!(table_present(&conn, "agent_short_ids_given").await);
        assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
        let mut rows = conn
            .query("SELECT value FROM settings WHERE key = 'legacy'", ())
            .await
            .expect("query");
        assert_eq!(
            rows.next().expect("row").get::<String>(0).expect("value"),
            "true"
        );
        let mut rows = conn
            .query(
                "SELECT when_cut_off, fresh_or_kept FROM agent_types WHERE name = 'kept-type'",
                (),
            )
            .await
            .expect("query");
        let row = rows.next().expect("the stored type stays");
        assert_eq!(row.get::<String>(0).expect("when_cut_off"), "offer");
        assert_eq!(row.get::<String>(1).expect("fresh_or_kept"), "kept");
    }

    /// A file the previous build left has neither start table; the step adds
    /// both, empty, and a replay keeps a stored row and makes no table twice.
    #[tokio::test]
    async fn start_rows_step_adds_both_tables_empty() {
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..START_ROWS_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        assert_eq!(
            user_version(&conn).await.expect("version"),
            PHONE_LINK_REPAINT_WAIT_STEP
        );
        let tables = ["start_components", "start_profiles"];
        for table in tables {
            assert!(
                !table_present(&conn, table).await,
                "the previous build's file must lack {table}, or this test proves nothing"
            );
        }
        advance(&conn, START_ROWS_STEP - 1).await.expect("the step");
        assert_eq!(user_version(&conn).await.expect("version"), START_ROWS_STEP);
        async fn count(conn: &Connection, table: &str) -> i64 {
            let mut rows = conn
                .query(&format!("SELECT count(*) FROM {table}"), ())
                .await
                .expect("count");
            rows.next().expect("row").get::<i64>(0).expect("count")
        }
        for table in tables {
            assert!(table_present(&conn, table).await, "{table} missing");
            assert_eq!(count(&conn, table).await, 0, "{table} is not empty");
        }

        conn.execute(
            "INSERT INTO start_components (name, words, created_at, updated_at)
             VALUES ('tool', '[[{\"text\":\"tool\"}]]', 'then', 'then')",
            (),
        )
        .await
        .expect("stored component");
        run_step(&conn, START_ROWS_STEP - 1)
            .await
            .expect("a replayed step is a no-op");
        migrate(&conn).await.expect("reopen");
        assert_eq!(
            count(&conn, "start_components").await,
            1,
            "the replay lost the row"
        );
        assert_eq!(count(&conn, "start_profiles").await, 0);
    }

    /// A file the previous build left has agent records with no host columns; the step adds
    /// both, a stored record reads them as NULL and keeps every other cell, the file is stamped
    /// at the new version, and a replay adds no column twice. Fails when the step is missing,
    /// or when either `ALTER` runs without its guard.
    #[tokio::test]
    async fn agent_record_host_step_adds_both_columns_and_keeps_rows() {
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..AGENT_RECORD_HOST_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        assert_eq!(user_version(&conn).await.expect("version"), START_ROWS_STEP);
        for column in ["host", "host_lock"] {
            assert!(
                !column_exists(&conn, "agent_records", column)
                    .await
                    .expect("table_info"),
                "the previous build's file must lack {column}, or this test proves nothing"
            );
        }
        conn.execute(
            "INSERT INTO agent_records (short_id, name, type_id, terminal, start_folder,
                 hylla_made_start_folder, working_folder, started_at, state, ended_at,
                 holds_name)
             VALUES ('abcdef', 'builder-1', 'type-id', NULL, '/start', 1, NULL,
                 '2026-01-01T00:00:00Z', 'living', NULL, 1)",
            (),
        )
        .await
        .expect("a stored record");
        migrate(&conn).await.expect("upgrade");
        assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
        for column in ["host", "host_lock"] {
            assert!(
                column_exists(&conn, "agent_records", column)
                    .await
                    .expect("table_info"),
                "{column} missing"
            );
        }
        run_step(&conn, AGENT_RECORD_HOST_STEP - 1)
            .await
            .expect("a replayed step is a no-op");
        migrate(&conn).await.expect("reopen");
        let mut rows = conn
            .query(
                "SELECT short_id, name, state, holds_name, host, host_lock FROM agent_records",
                (),
            )
            .await
            .expect("query");
        let row = rows.next().expect("the stored record stays");
        assert_eq!(row.get::<String>(0).expect("short_id"), "abcdef");
        assert_eq!(row.get::<String>(1).expect("name"), "builder-1");
        assert_eq!(row.get::<String>(2).expect("state"), "living");
        assert_eq!(row.get::<i64>(3).expect("holds_name"), 1);
        assert_eq!(row.get::<Option<String>>(4).expect("host"), None);
        assert_eq!(row.get::<Option<String>>(5).expect("host_lock"), None);
        assert!(rows.next().is_none(), "the step wrote a record");
    }

    /// A file the previous build left lacks the run-and-step index on `workflow_events`; the
    /// step adds it, a stored event stays, and a replay makes no index twice. Fails if the step
    /// arm is missing (the migration refuses the version) or makes another index.
    #[tokio::test]
    async fn event_step_index_step_adds_the_index_and_keeps_events() {
        async fn index_present(conn: &Connection) -> bool {
            let mut rows = conn
                .query(
                    "SELECT name FROM sqlite_master WHERE type = 'index' AND name = ?1",
                    ["idx_workflow_events_run_step"],
                )
                .await
                .expect("query index");
            rows.next().is_some()
        }
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..EVENT_STEP_INDEX_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        let version = user_version(&conn).await.expect("version");
        assert_eq!(version, AGENT_RECORD_HOST_STEP);
        assert!(
            !index_present(&conn).await,
            "the previous build's file must lack the index, or this test proves nothing"
        );
        conn.execute(
            "INSERT INTO workflow_events
                 (id, ts_ms, scope, run_id, workflow, step_key, name, payload)
             VALUES ('e1', 1, 'step', 'r', 'wf', 's', 'step_started', '{}')",
            (),
        )
        .await
        .expect("stored event");

        advance(&conn, EVENT_STEP_INDEX_STEP - 1)
            .await
            .expect("the step");
        assert_eq!(
            user_version(&conn).await.expect("version"),
            EVENT_STEP_INDEX_STEP
        );
        assert!(index_present(&conn).await, "index missing");

        run_step(&conn, EVENT_STEP_INDEX_STEP - 1)
            .await
            .expect("a replayed step is a no-op");
        migrate(&conn).await.expect("reopen");
        let mut rows = conn
            .query("SELECT id FROM workflow_events", ())
            .await
            .expect("query");
        let first = rows.next().expect("the stored event stays");
        assert_eq!(first.get::<String>(0).expect("id"), "e1");
        assert!(rows.next().is_none(), "one event only");
    }

    /// A type the previous build stored has no `model`; opening the file adds the column, the
    /// type reads with no model, and a replay of the step changes nothing.
    ///
    /// Red: in `apply_step_on`, change `tx.execute_batch(DDL_AGENT_TYPE_MODEL).seal()?;` to
    /// `let _ = DDL_AGENT_TYPE_MODEL;`.
    #[tokio::test]
    async fn model_step_reads_an_existing_type_with_no_model() {
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..AGENT_TYPE_MODEL_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        assert_eq!(
            user_version(&conn).await.expect("version"),
            EVENT_STEP_INDEX_STEP
        );
        assert!(
            !column_exists(&conn, "agent_types", "model")
                .await
                .expect("table_info"),
            "the previous build's file must lack the column, or this test proves nothing"
        );
        conn.execute(
            "INSERT INTO agent_types (name, constitutions, lagom_limit, profile, prompt_parts,
                 skills, naming_rule, start_folder_rule, working_folder_rule, when_cut_off,
                 fresh_or_kept, created_at, updated_at)
             VALUES ('kept-type', '[]', 'builder', 'p', '[]', '[]', 'n', 's', 'w', 'offer',
                 'kept', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("agent type row");
        migrate(&conn).await.expect("upgrade");
        assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
        run_step(&conn, AGENT_TYPE_MODEL_STEP - 1)
            .await
            .expect("a replayed step is a no-op");
        migrate(&conn).await.expect("reopen");
        let settings = crate::SettingsDb::over(conn);
        let row = settings
            .agent_type_get_by_name("kept-type")
            .await
            .expect("read")
            .expect("the stored type stays");
        assert_eq!(row.declaration.model, "");
        assert_eq!(
            row.declaration.fresh_or_kept,
            crate::AgentTypeFreshOrKept::Kept
        );
    }

    /// A profile and a record the previous build stored have no `model` and no `launch_call`;
    /// opening the file adds both columns, the profile reads with no default model, the record
    /// with no call, and a replay of the step changes nothing.
    ///
    /// Red: in `apply_step_on`, change `tx.execute_batch(DDL_START_PROFILE_MODEL).seal()?;` to
    /// `let _ = DDL_START_PROFILE_MODEL;`.
    #[tokio::test]
    async fn launch_call_step_reads_an_existing_profile_and_record_with_neither() {
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..LAUNCH_CALL_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        assert_eq!(
            user_version(&conn).await.expect("version"),
            AGENT_TYPE_MODEL_STEP
        );
        for (table, column) in [
            ("start_profiles", "model"),
            ("agent_records", "launch_call"),
        ] {
            assert!(
                !column_exists(&conn, table, column)
                    .await
                    .expect("table_info"),
                "the previous build's file must lack {table}.{column}, or this test proves nothing"
            );
        }
        conn.execute_batch(
            "INSERT INTO start_components (name, words, created_at, updated_at)
                 VALUES ('kept-program', '[[{\"text\":\"claude\"}]]', '2026-01-01T00:00:00Z',
                     '2026-01-01T00:00:00Z');
             INSERT INTO start_profiles (name, before_text, components, created_at, updated_at)
                 VALUES ('kept-profile', 'A=1',
                     '[{\"component\":\"kept-program\",\"optional\":false}]',
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
             INSERT INTO agent_short_ids_given (short_id) VALUES ('abcdef');
             INSERT INTO agent_records (short_id, name, type_id, terminal, start_folder,
                 hylla_made_start_folder, working_folder, started_at, state, ended_at,
                 holds_name)
             VALUES ('abcdef', 'builder-1', 'type-id', NULL, '/start', 0, NULL,
                 '2026-01-01T00:00:00Z', 'starting', NULL, 1);",
        )
        .await
        .expect("stored rows");
        migrate(&conn).await.expect("upgrade");
        assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
        run_step(&conn, LAUNCH_CALL_STEP - 1)
            .await
            .expect("a replayed step is a no-op");
        migrate(&conn).await.expect("reopen");
        let settings = crate::SettingsDb::over(conn);
        let profile = settings
            .start_profile_get(&crate::ProfileName::parse("kept-profile").expect("a name"))
            .await
            .expect("the stored profile stays");
        assert_eq!(profile.model, "");
        assert_eq!(profile.before, "A=1");
        let short_id = crate::ShortId::parse("abcdef").expect("an id");
        let kept = settings
            .agent_record_launch_call(&short_id)
            .await
            .expect("the stored record reads");
        assert!(kept.call.is_empty() && kept.layout.is_none(), "{kept:?}");
    }

    /// The project start rows step adds the three project tables to a file of the previous
    /// build and leaves its start rows as they were: the stored profile still reads, and the
    /// new tables start empty. A replay of the step changes nothing, a row written since too.
    ///
    /// Red: in `apply_step`, change `tx.execute_batch(&project_start_rows_ddl()).seal()?;`
    /// to `let _ = project_start_rows_ddl();`.
    #[tokio::test]
    async fn project_start_rows_step_adds_empty_tables_and_keeps_the_users_rows() {
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..PROJECT_START_ROWS_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        assert_eq!(
            user_version(&conn).await.expect("version"),
            LAUNCH_CALL_STEP
        );
        let tables = [
            "project_start_components",
            "project_start_profiles",
            "project_type_profiles",
        ];
        async fn present(conn: &Connection, table: &str) -> bool {
            let mut rows = conn
                .query(
                    &format!(
                        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = '{table}'"
                    ),
                    (),
                )
                .await
                .expect("sqlite_master");
            rows.next().is_some()
        }
        for table in tables {
            assert!(
                !present(&conn, table).await,
                "the previous build's file must lack {table}, or this test proves nothing"
            );
        }
        conn.execute_batch(
            "INSERT INTO start_components (name, words, created_at, updated_at)
                 VALUES ('kept-program', '[[{\"text\":\"claude\"}]]', '2026-01-01T00:00:00Z',
                     '2026-01-01T00:00:00Z');
             INSERT INTO start_profiles (name, before_text, components, created_at, updated_at,
                 model)
                 VALUES ('kept-profile', 'A=1',
                     '[{\"component\":\"kept-program\",\"optional\":false}]',
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'claude-made-up-1');",
        )
        .await
        .expect("stored rows");
        migrate(&conn).await.expect("upgrade");
        assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
        for table in tables {
            assert!(present(&conn, table).await, "the step made no {table}");
            let mut rows = conn
                .query(&format!("SELECT count(*) FROM {table}"), ())
                .await
                .expect("count");
            let count: i64 = rows.next().expect("a count").get(0).expect("count");
            assert_eq!(count, 0, "{table} starts empty");
        }
        conn.execute_batch(
            "INSERT INTO project_start_components (project, name, words, created_at, updated_at)
                 VALUES ('/p', 'kept-program', '[[{\"text\":\"codex\"}]]',
                     '2026-01-02T00:00:00Z', '2026-01-02T00:00:00Z');",
        )
        .await
        .expect("a project row");
        run_step(&conn, PROJECT_START_ROWS_STEP - 1)
            .await
            .expect("a replayed step is a no-op");
        migrate(&conn).await.expect("reopen");
        let mut rows = conn
            .query(
                "SELECT words, uuid FROM project_start_components WHERE project = '/p'",
                (),
            )
            .await
            .expect("query");
        let row = rows.next().expect("the project row stays");
        assert_eq!(
            row.get::<String>(0).expect("words"),
            "[[{\"text\":\"codex\"}]]"
        );
        assert!(!row.get::<String>(1).expect("uuid").is_empty());
        let settings = crate::SettingsDb::over(conn);
        let profile = settings
            .start_profile_get(&crate::ProfileName::parse("kept-profile").expect("a name"))
            .await
            .expect("the stored profile stays");
        assert_eq!(profile.model, "claude-made-up-1");
        assert_eq!(profile.before, "A=1");
    }

    /// A file the previous build left has agent records with no boot column; the step adds it,
    /// a stored record with a host reads its boot as none and keeps its host, the file is
    /// stamped at the new version, and a replay adds no column twice. Fails when the step is
    /// missing, or when its `ALTER` runs without its guard.
    #[tokio::test]
    async fn agent_record_host_boot_step_adds_the_column_and_keeps_rows() {
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..AGENT_RECORD_HOST_BOOT_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        assert_eq!(
            user_version(&conn).await.expect("version"),
            PROJECT_START_ROWS_STEP
        );
        assert!(
            !column_exists(&conn, "agent_records", "host_boot")
                .await
                .expect("table_info"),
            "the previous build's file must lack host_boot, or this test proves nothing"
        );
        conn.execute(
            "INSERT INTO agent_records (short_id, name, type_id, terminal, start_folder,
                 hylla_made_start_folder, working_folder, started_at, state, ended_at,
                 holds_name, host, host_lock)
             VALUES ('abcdef', 'builder-1', 'type-id', NULL, '/start', 1, NULL,
                 '2026-01-01T00:00:00Z', 'living', NULL, 1, '12-34-0', '7:42')",
            (),
        )
        .await
        .expect("a stored record");
        migrate(&conn).await.expect("upgrade");
        assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
        assert!(
            column_exists(&conn, "agent_records", "host_boot")
                .await
                .expect("table_info"),
            "host_boot missing"
        );
        run_step(&conn, AGENT_RECORD_HOST_BOOT_STEP - 1)
            .await
            .expect("a replayed step is a no-op");
        migrate(&conn).await.expect("reopen");
        let settings = crate::SettingsDb::over(conn);
        let short_id = crate::ShortId::parse("abcdef").expect("a short id");
        let record = settings
            .agent_record_get(&short_id)
            .await
            .expect("the stored record reads")
            .expect("the stored record stays");
        assert_eq!(record.state, crate::AgentState::Living);
        assert!(record.holds_name);
        assert_eq!(
            record.agent.host,
            Some(crate::AgentHostMark {
                id: "12-34-0".to_owned(),
                lock: crate::HostLockIdentity { dev: 7, ino: 42 },
                boot: None,
            })
        );
    }

    /// A file the previous build left has an ended agent record with no exit columns; the
    /// step adds both, that record reads its end as unknown and keeps every other field, the
    /// file is stamped at the new version, and a replay adds no column twice. Fails when the
    /// step is missing, when its `ALTER`s run without their guards, or when an old record
    /// reads as a clean exit.
    #[tokio::test]
    async fn legacy_lost_record_keeps_its_name_without_an_invented_process_identity() {
        let conn = Connection::open_in_memory()
            .await
            .expect("private settings database");
        for from in 0..BOARD_START_WAIT_STEP {
            advance(&conn, from).await.expect("prior schema");
        }
        conn.execute("INSERT INTO agent_records (short_id,name,type_id,start_folder,hylla_made_start_folder,started_at,state,holds_name) VALUES ('abcdef','builder-1','type-id','/start',0,'2026-01-01T00:00:00Z','lost',1)", ()).await.expect("legacy record without terminal");
        migrate(&conn).await.expect("upgrade");
        let preserved: i64 = conn.with_conn(|db| db.query_row("SELECT COUNT(*) FROM agent_records WHERE short_id='abcdef' AND state='lost' AND holds_name=1 AND terminal IS NULL AND agent_pid IS NULL AND agent_start_time IS NULL", (), |row| row.get(0)).seal()).await.expect("read upgraded record");
        assert_eq!(preserved, 1);
        conn.execute("INSERT INTO agent_records (short_id,name,type_id,start_folder,hylla_made_start_folder,started_at,state,holds_name) VALUES ('abcdeg','builder-2','type-id','/start',0,'2026-01-01T00:00:00Z','starting',1)", ()).await.expect("new launch before child capture");
        let legacy: String = conn
            .with_conn(|db| {
                db.query_row(
                    "SELECT short_id FROM agent_records WHERE legacy_process_record = 1",
                    (),
                    |row| row.get(0),
                )
                .seal()
            })
            .await
            .expect("legacy record");
        assert_eq!(legacy, "abcdef");
        let pending: i64 = conn.with_conn(|db| db.query_row("SELECT COUNT(*) FROM agent_records WHERE short_id='abcdeg' AND legacy_process_record=0 AND agent_pid IS NULL AND agent_start_time IS NULL", (), |row| row.get(0)).seal()).await.expect("pending capture");
        assert_eq!(pending, 1);
    }

    #[tokio::test]
    async fn agent_record_exit_step_adds_the_columns_and_an_old_end_reads_unknown() {
        let conn = Connection::open_in_memory().await.expect("open");
        for from in 0..AGENT_RECORD_EXIT_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        assert_eq!(
            user_version(&conn).await.expect("version"),
            CONDITIONAL_EVALUATING_STEP
        );
        for column in ["exit_code", "exit_signal"] {
            assert!(
                !column_exists(&conn, "agent_records", column)
                    .await
                    .expect("table_info"),
                "the previous build's file must lack {column}, or this test proves nothing"
            );
        }
        conn.execute(
            "INSERT INTO agent_records (short_id, name, type_id, terminal, start_folder,
                 hylla_made_start_folder, working_folder, started_at, state, ended_at,
                 holds_name, host, host_lock, host_boot)
             VALUES ('abcdef', 'builder-1', 'type-id', 'term-1', '/start', 1, NULL,
                 '2026-01-01T00:00:00Z', 'ended', '2026-01-01T01:00:00Z', 0, NULL, NULL, NULL)",
            (),
        )
        .await
        .expect("a stored ended record");
        migrate(&conn).await.expect("upgrade");
        assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
        for column in ["exit_code", "exit_signal"] {
            assert!(
                column_exists(&conn, "agent_records", column)
                    .await
                    .expect("table_info"),
                "{column} missing"
            );
        }
        run_step(&conn, AGENT_RECORD_EXIT_STEP - 1)
            .await
            .expect("a replayed step is a no-op");
        migrate(&conn).await.expect("reopen");
        let settings = crate::SettingsDb::over(conn);
        let short_id = crate::ShortId::parse("abcdef").expect("a short id");
        let record = settings
            .agent_record_get(&short_id)
            .await
            .expect("the stored record reads")
            .expect("the stored record stays");
        assert_eq!(record.state, crate::AgentState::Ended);
        assert!(!record.holds_name);
        assert_eq!(record.agent.terminal.as_deref(), Some("term-1"));
        assert_eq!(record.exit, crate::AgentExit::Unknown);
    }

    /// A replay of the agent-record step changes nothing: a stored record and
    /// a given id stay, and no table or index is made twice.
    #[tokio::test]
    async fn agent_record_step_replay_changes_nothing() {
        let conn = Connection::open_in_memory().await.expect("open");
        migrate(&conn).await.expect("fresh");
        conn.execute_batch(
            "INSERT INTO agent_short_ids_given (short_id) VALUES ('abcdef');
             INSERT INTO agent_records (short_id, name, type_id, terminal, start_folder,
                 hylla_made_start_folder, working_folder, started_at, state, ended_at,
                 holds_name)
             VALUES ('abcdef', 'builder-1', 'type-id', 'term-1', '/start', 1, '/work',
                 '2026-01-01T00:00:00Z', 'living', NULL, 1);",
        )
        .await
        .expect("stored rows");
        run_step(&conn, AGENT_RECORDS_STEP - 1)
            .await
            .expect("a replayed step is a no-op");
        migrate(&conn).await.expect("reopen");
        assert_eq!(user_version(&conn).await.expect("version"), SCHEMA_VERSION);
        let mut rows = conn
            .query("SELECT short_id, name, state FROM agent_records", ())
            .await
            .expect("query");
        let row = rows.next().expect("the stored record stays");
        assert_eq!(row.get::<String>(0).expect("short_id"), "abcdef");
        assert_eq!(row.get::<String>(1).expect("name"), "builder-1");
        assert_eq!(row.get::<String>(2).expect("state"), "living");
        assert!(rows.next().is_none(), "the replay wrote a record");
        let rows = conn
            .query("SELECT short_id FROM agent_short_ids_given", ())
            .await
            .expect("query");
        let given: Vec<String> = rows
            .map(|row| row.get::<String>(0).expect("short_id"))
            .collect();
        assert_eq!(given, ["abcdef"], "the replay changed the given ids");
    }

    /// The partial unique indexes hold a name and a terminal to one row with
    /// `holds_name = 1`, under a write that goes around the store. A row that
    /// holds nothing may share both: that is the control.
    #[tokio::test]
    async fn agent_record_indexes_refuse_a_second_holder_only() {
        let conn = Connection::open_in_memory().await.expect("open");
        migrate(&conn).await.expect("fresh");
        let conn = &conn;
        let insert = move |short_id: &'static str, terminal: Option<&'static str>, holds: i64| {
            conn.execute(
                "INSERT INTO agent_records (short_id, name, type_id, terminal, start_folder,
                     hylla_made_start_folder, working_folder, started_at, state, ended_at,
                     holds_name)
                 VALUES (?1, 'builder-1', 't', ?2, '/start', 0, NULL,
                     '2026-01-01T00:00:00Z', 'living', NULL, ?3)",
                (short_id, terminal, holds),
            )
        };
        insert("aaaaaa", Some("term-1"), 1)
            .await
            .expect("first holder");
        insert("bbbbbb", Some("term-1"), 0)
            .await
            .expect("control: a row that holds nothing shares the name and terminal");
        insert("cccccc", Some("term-2"), 1)
            .await
            .expect_err("a second holder of the name must refuse");
        insert("dddddd", None, 1)
            .await
            .expect_err("a second holder of the name with no terminal must refuse");
        conn.execute(
            "INSERT INTO agent_records (short_id, name, type_id, terminal, start_folder,
                 hylla_made_start_folder, working_folder, started_at, state, ended_at,
                 holds_name)
             VALUES ('eeeeee', 'builder-2', 't', 'term-1', '/start', 0, NULL,
                 '2026-01-01T00:00:00Z', 'living', NULL, 1)",
            (),
        )
        .await
        .expect_err("a second holder of the terminal must refuse");
        conn.execute(
            "INSERT INTO agent_records (short_id, name, type_id, terminal, start_folder,
                 hylla_made_start_folder, working_folder, started_at, state, ended_at,
                 holds_name)
             VALUES ('gggggg', 'builder-4', 't', NULL, '/start', 0, NULL,
                 '2026-01-01T00:00:00Z', 'living', NULL, 1)",
            (),
        )
        .await
        .expect("a first holder with no terminal");
        conn.execute(
            "INSERT INTO agent_records (short_id, name, type_id, terminal, start_folder,
                 hylla_made_start_folder, working_folder, started_at, state, ended_at,
                 holds_name)
             VALUES ('ffffff', 'builder-3', 't', NULL, '/start', 0, NULL,
                 '2026-01-01T00:00:00Z', 'living', NULL, 1)",
            (),
        )
        .await
        .expect("control: two holders with no terminal do not clash on it");
    }

    /// The table refuses an argv that is not a non-empty JSON array, so a
    /// write that went around the store still cannot store nothing to run.
    /// A one-item array is the control, so the argv alone causes the refusal.
    #[tokio::test]
    async fn declared_runs_table_refuses_an_empty_argv() {
        let conn = Connection::open_in_memory().await.expect("open");
        migrate(&conn).await.expect("fresh");
        conn.execute(
            "INSERT INTO declared_runs (name, argv, folder_rule, created_at, updated_at)
             VALUES ('control-run', '[\"cargo\"]', 'f', 'then', 'then')",
            (),
        )
        .await
        .expect("control: a one-item argv is stored");
        for argv in ["[]", "\"cargo test\"", "not json"] {
            let refused = conn
                .execute(
                    "INSERT INTO declared_runs (name, argv, folder_rule, created_at, updated_at)
                     VALUES ('raw-run', ?1, 'f', 'then', 'then')",
                    [Value::Text(argv.to_owned())],
                )
                .await;
            assert!(refused.is_err(), "{argv:?} was stored");
        }
    }

    /// Upgrade path: a real v4-shaped db (base + trust + events + lsp,
    /// `user_version = 4`) carrying a pre-v5 `trusted_paths` row migrates UP
    /// through v5 AND v6 on `migrate` — the `artifact_id` column materializes,
    /// the legacy row SURVIVES with `artifact_id` NULL (a valid unbound root),
    /// and a second `migrate` is an idempotent no-op (no guarded ALTER
    /// double-fires).
    #[tokio::test]
    async fn v4_file_migrates_to_v6_row_survives_binding_null() {
        let conn = Connection::open_in_memory().await.expect("open");

        // Build a v4-shaped db directly (frozen DDL v1..v4 + stamp 4), then seed
        // a pre-v5 trusted_paths row WITHOUT an artifact_id column value.
        conn.execute_batch(DDL_V1).await.expect("v1");
        conn.execute_batch(DDL_V2).await.expect("v2");
        conn.execute_batch(DDL_V3).await.expect("v3");
        conn.execute_batch(DDL_V4).await.expect("v4");
        conn.execute_batch("PRAGMA user_version = 4")
            .await
            .expect("stamp 4");
        conn.execute(
            "INSERT INTO trusted_paths (path, kind, decision, decided_at)
             VALUES ('/legacy/repo', 'repo', 'trusted', '2020-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("seed legacy row");

        migrate(&conn).await.expect("migrate 4 -> current");
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        for col in ["artifact_id", "reserve_refs", "bound_durable"] {
            assert!(
                column_exists(&conn, "trusted_paths", col)
                    .await
                    .expect("col"),
                "v5/v6 added the {col} column"
            );
        }

        // Legacy row preserved: binding NULL, refs 0, not durable — the
        // defaults a pre-v6 row upgrades into.
        let mut rows = conn
            .query(
                "SELECT artifact_id, reserve_refs, bound_durable \
                 FROM trusted_paths WHERE path = '/legacy/repo'",
                (),
            )
            .await
            .expect("query");
        let row = rows.next().expect("row exists");
        let bound: Option<String> = row.get(0).expect("artifact_id");
        let refs: i64 = row.get(1).expect("reserve_refs");
        let durable: i64 = row.get(2).expect("bound_durable");
        assert_eq!(bound, None, "legacy trusted root is unbound after upgrade");
        assert_eq!((refs, durable), (0, 0), "F2 columns default to 0");

        // Idempotent re-run: no guarded ALTER re-fires (would raise "duplicate
        // column"), so a second migrate is a clean no-op.
        migrate(&conn).await.expect("re-migrate is idempotent");
        assert_eq!(user_version(&conn).await.expect("uv2"), SCHEMA_VERSION);
    }

    /// Upgrade lock: a real v5-shaped db (`user_version = 5`, base + trust incl.
    /// `artifact_id`, no refcount columns) carrying a BOUND `trusted_paths` row
    /// migrates UP to v6 — the existing binding row (path + artifact_id)
    /// SURVIVES, `reserve_refs` defaults to `0`, and `bound_durable` backfills to
    /// `1`, so a later acquire+failure cycle cannot unbind a pin that predates
    /// the refcount columns.
    #[tokio::test]
    async fn v5_file_migrates_to_v6_bound_row_survives() {
        let conn = Connection::open_in_memory().await.expect("open");

        // Build a v5-shaped db directly (frozen DDL v1..v5 + stamp 5) and seed a
        // BOUND trusted row (artifact_id set) WITHOUT the v6 refcount columns.
        conn.execute_batch(DDL_V1).await.expect("v1");
        conn.execute_batch(DDL_V2).await.expect("v2");
        conn.execute_batch(DDL_V3).await.expect("v3");
        conn.execute_batch(DDL_V4).await.expect("v4");
        conn.execute_batch(DDL_V5).await.expect("v5");
        conn.execute_batch("PRAGMA user_version = 5")
            .await
            .expect("stamp 5");
        conn.execute(
            "INSERT INTO trusted_paths (path, kind, decision, artifact_id, decided_at)
             VALUES ('/legacy/bound', 'repo', 'trusted', 'github.com/me/A', '2020-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("seed bound v5 row");

        migrate(&conn).await.expect("migrate 5 -> current");
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);

        // Bound row survives; `reserve_refs` defaults to 0, but `bound_durable`
        // backfills to 1 — such a binding is a real prior claim, never left
        // nondurable where a later acquire+failure could unbind it.
        let mut rows = conn
            .query(
                "SELECT artifact_id, reserve_refs, bound_durable \
                 FROM trusted_paths WHERE path = '/legacy/bound'",
                (),
            )
            .await
            .expect("query");
        let row = rows.next().expect("row exists");
        let bound: Option<String> = row.get(0).expect("artifact_id");
        let refs: i64 = row.get(1).expect("reserve_refs");
        let durable: i64 = row.get(2).expect("bound_durable");
        assert_eq!(
            bound.as_deref(),
            Some("github.com/me/A"),
            "binding survives"
        );
        assert_eq!(
            (refs, durable),
            (0, 1),
            "reserve_refs defaults 0; bound_durable backfills 1 for the existing binding"
        );
    }

    /// Upgrade lock: a real v7-shaped db (`user_version = 7`) carrying a
    /// `gdd_sessions` pin row WITHOUT the `generation` column migrates UP to v8 —
    /// the column materializes, the legacy pin SURVIVES with `generation` backfilled
    /// to `0`, and a second `migrate` is an idempotent no-op (the guarded ALTER
    /// never double-fires).
    #[tokio::test]
    async fn v7_file_migrates_to_v8_pin_row_gains_generation() {
        let conn = Connection::open_in_memory().await.expect("open");

        conn.execute_batch(DDL_V1).await.expect("v1");
        conn.execute_batch(DDL_V2).await.expect("v2");
        conn.execute_batch(DDL_V3).await.expect("v3");
        conn.execute_batch(DDL_V4).await.expect("v4");
        conn.execute_batch(DDL_V5).await.expect("v5");
        conn.execute_batch(DDL_V6_REFS).await.expect("v6 refs");
        conn.execute_batch(DDL_V6_DURABLE)
            .await
            .expect("v6 durable");
        conn.execute_batch(DDL_V7).await.expect("v7");
        conn.execute_batch("PRAGMA user_version = 7")
            .await
            .expect("stamp 7");
        conn.execute(
            "INSERT INTO gdd_sessions (artifact_id, branch, band, session_id, shadow_id, bound_at)
             VALUES ('github.com/me/A', 'main', 1, 'sess-a', NULL, '2020-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("seed legacy v7 pin");

        migrate(&conn).await.expect("migrate 7 -> current");
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert!(
            column_exists(&conn, "gdd_sessions", "generation")
                .await
                .expect("col"),
            "v8 added the generation column"
        );

        let mut rows = conn
            .query(
                "SELECT session_id, generation FROM gdd_sessions \
                 WHERE artifact_id = 'github.com/me/A' AND branch = 'main' AND band = 1",
                (),
            )
            .await
            .expect("query");
        let row = rows.next().expect("row exists");
        let session: Option<String> = row.get(0).expect("session_id");
        let generation: i64 = row.get(1).expect("generation");
        assert_eq!(session.as_deref(), Some("sess-a"), "legacy pin survives");
        assert_eq!(generation, 0, "generation backfills to 0 for a pre-v8 pin");

        migrate(&conn).await.expect("re-migrate is idempotent");
        assert_eq!(user_version(&conn).await.expect("uv2"), SCHEMA_VERSION);
    }

    /// Upgrade lock: a real v8-shaped db (`user_version = 8`, every table
    /// through `gdd_sessions.generation`) carrying pre-existing rows migrates UP to v9 —
    /// `usage_skills` MATERIALIZES additively, the pre-existing data is INTACT, and a second
    /// `migrate` is an idempotent no-op (the CREATE-IF-NOT-EXISTS never double-fails).
    #[tokio::test]
    async fn v8_file_migrates_to_v9_adds_usage_skills_data_intact() {
        let conn = Connection::open_in_memory().await.expect("open");

        for ddl in [
            DDL_V1,
            DDL_V2,
            DDL_V3,
            DDL_V4,
            DDL_V5,
            DDL_V6_REFS,
            DDL_V6_DURABLE,
            DDL_V7,
            DDL_V8,
        ] {
            conn.execute_batch(ddl).await.expect("v1..v8 ddl");
        }
        conn.execute_batch("PRAGMA user_version = 8")
            .await
            .expect("stamp 8");
        // Seed a pre-upgrade row in an unrelated table — must survive the additive step.
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) \
             VALUES ('probe', '\"kept\"', '2020-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("seed settings row");

        migrate(&conn).await.expect("migrate 8 -> current");
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);

        // usage_skills now exists.
        let mut t = conn
            .query(
                "SELECT name FROM sqlite_master WHERE type='table' AND name='usage_skills'",
                (),
            )
            .await
            .expect("query master");
        assert!(t.next().is_some(), "usage_skills created");

        // Pre-existing data intact across the upgrade.
        let mut r = conn
            .query("SELECT value FROM settings WHERE key = 'probe'", ())
            .await
            .expect("query settings");
        let row = r.next().expect("probe row survives");
        let value: String = row.get(0).expect("value");
        assert_eq!(value, "\"kept\"", "pre-v9 data preserved");

        migrate(&conn).await.expect("re-migrate is idempotent");
        assert_eq!(user_version(&conn).await.expect("uv2"), SCHEMA_VERSION);
    }

    /// Reads `PRAGMA secure_delete` back off a live connection. Deliberately
    /// INDEPENDENT of `enable_secure_delete`'s own read-back so the assertions
    /// below observe the connection, never the setter's return value.
    async fn read_secure_delete(conn: &Connection) -> i64 {
        let mut rows = conn
            .query("PRAGMA secure_delete", ())
            .await
            .expect("query secure_delete");
        let row = rows.next().expect("pragma row");
        row.get(0).expect("secure_delete value")
    }

    /// A FILE-backed `SettingsDb::open` leaves the connection
    /// with `secure_delete = 1`. Asserts the OBSERVED pragma, never that the
    /// call merely returned `Ok` — the pragma is per-connection and off by
    /// default, so an un-read "success" would be vacuous evidence.
    #[tokio::test]
    async fn open_file_leaves_secure_delete_on() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = crate::SettingsDb::open(&path).await.expect("open");
        assert_eq!(read_secure_delete(db.conn()).await, 1);

        // Re-open: an ALREADY-CURRENT file skips every migration step, so this
        // is what proves the pragma precedes the `user_version` read.
        let db2 = crate::SettingsDb::open(&path).await.expect("re-open");
        assert_eq!(read_secure_delete(db2.conn()).await, 1);
    }

    /// Same guarantee on the in-memory substrate.
    #[tokio::test]
    async fn open_in_memory_leaves_secure_delete_on() {
        let db = crate::SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(read_secure_delete(db.conn()).await, 1);
    }

    /// Builds a real v9-shaped in-memory db (every shipped DDL, stamped 9) —
    /// the exact substrate the v10 step will run against.
    async fn v9_conn() -> Connection {
        let conn = Connection::open_in_memory().await.expect("open");
        for ddl in [
            DDL_V1,
            DDL_V2,
            DDL_V3,
            DDL_V4,
            DDL_V5,
            DDL_V6_REFS,
            DDL_V6_DURABLE,
            DDL_V7,
            DDL_V8,
            DDL_V9,
        ] {
            conn.execute_batch(ddl).await.expect("v1..v9 ddl");
        }
        conn.execute_batch("PRAGMA user_version = 9")
            .await
            .expect("stamp 9");
        conn
    }

    /// Seeds one legacy `harness_profiles` row carrying `env`. `headless_cmd`
    /// EQUALS `cmd`, as every shipped default does — a divergent fixture is
    /// refused by the v11 collapse, so it would test the refusal, not the step
    /// under assertion.
    async fn seed_profile(conn: &Connection, prefix: &str, env: &str) {
        conn.execute(
            "INSERT INTO harness_profiles (prefix, cmd, headless_cmd, args, env, cwd, config_dir, \
             mcp_seed, output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, \
             updated_at) VALUES (?1, 'c', 'c', '[]', ?2, NULL, '/cfg', NULL, 'text', 1000, \
             'none', NULL, NULL, '2020-01-01T00:00:00Z')",
            [
                Value::Text(prefix.to_string()),
                Value::Text(env.to_string()),
            ],
        )
        .await
        .expect("seed profile");
    }

    /// Reads the marker back, or `None` when absent.
    async fn read_marker(conn: &Connection) -> Option<String> {
        let mut rows = conn
            .query(
                "SELECT value FROM settings WHERE key = 'migration.v10.env_dropped'",
                (),
            )
            .await
            .expect("query marker");
        rows.next()
            .map(|r| r.get::<String>(0).expect("marker value"))
    }

    /// Union of two rows' KEYS, sorted + deduped;
    /// a second call is idempotent, and a pre-seeded name is MERGED not clobbered
    /// (a blind overwrite would drop an earlier partial run's harvest).
    #[tokio::test]
    async fn records_sorted_deduped_env_names_and_merges_idempotently() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", r#"{"A":"1"}"#).await;
        seed_profile(&conn, "b", r#"{"B":"2","A":"9"}"#).await;

        record_dropped_env_names(&conn).await.expect("first pass");
        assert_eq!(read_marker(&conn).await.as_deref(), Some(r#"["A","B"]"#));

        record_dropped_env_names(&conn).await.expect("second pass");
        assert_eq!(
            read_marker(&conn).await.as_deref(),
            Some(r#"["A","B"]"#),
            "re-run must not duplicate"
        );

        conn.execute(
            "UPDATE settings SET value = '[\"Z\"]' WHERE key = 'migration.v10.env_dropped'",
            (),
        )
        .await
        .expect("seed prior marker");
        record_dropped_env_names(&conn).await.expect("merge pass");
        assert_eq!(
            read_marker(&conn).await.as_deref(),
            Some(r#"["A","B","Z"]"#),
            "prior names must survive"
        );
    }

    /// NO VALUE LEAK. The marker's bytes contain none of the seeded env VALUES —
    /// the security property the harvest exists for.
    #[tokio::test]
    async fn marker_never_contains_env_values() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", r#"{"A":"1"}"#).await;
        seed_profile(&conn, "b", r#"{"B":"2","A":"9"}"#).await;

        record_dropped_env_names(&conn).await.expect("record");
        let marker = read_marker(&conn).await.expect("marker");
        for leaked in ["1", "2", "9"] {
            assert!(
                !marker.contains(leaked),
                "value {leaked} leaked into marker {marker}"
            );
        }
    }

    /// REPLAY tolerance. After the v10 DROP the call is a
    /// no-op `Ok` and leaves an existing marker byte-identical — a crash between
    /// the DROP and its `user_version` stamp re-enters this step.
    #[tokio::test]
    async fn dropped_env_column_replays_as_noop() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", r#"{"A":"1"}"#).await;
        record_dropped_env_names(&conn).await.expect("record");
        let before = read_marker(&conn).await.expect("marker");

        conn.execute_batch("ALTER TABLE harness_profiles DROP COLUMN env")
            .await
            .expect("drop env");
        record_dropped_env_names(&conn).await.expect("replay is Ok");
        assert_eq!(read_marker(&conn).await.as_deref(), Some(before.as_str()));
    }

    /// Empty `env` maps contribute nothing and create NO vacuous marker row.
    #[tokio::test]
    async fn empty_env_maps_write_no_marker() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", "{}").await;
        seed_profile(&conn, "b", "{}").await;

        record_dropped_env_names(&conn).await.expect("record");
        assert!(read_marker(&conn).await.is_none(), "no marker warranted");
    }

    /// Writes a raw `migration.v10.env_dropped` row — the hostile-input seam.
    /// `setting_set` admits any `json_valid` value, so this models a real user
    /// row, not an invented shape.
    async fn seed_marker(conn: &Connection, value: &str) {
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES \
             ('migration.v10.env_dropped', ?1, '2020-01-01T00:00:00Z')",
            [Value::Text(value.to_string())],
        )
        .await
        .expect("seed marker");
    }

    /// THE HOSTILE-MARKER LOCK. A pre-existing marker of `[9876543210]` is what
    /// a `Vec<String>` decode chokes on: the `?` would carry
    /// `invalid type: integer '9876543210', expected a string` out of production
    /// `SettingsDb::open`, leaking the row's content AND aborting the migration
    /// BEFORE the DROP, leaving the plaintext `env` column on disk. A real FILE
    /// through the production open path, because that is where such an abort
    /// surfaces.
    ///
    /// DISCRIMINATES: a build that decodes the marker TYPED returns `Err` from
    /// `open` and nothing reaches v10.
    #[tokio::test]
    async fn hostile_prior_marker_cannot_abort_the_v10_migration() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        {
            let conn = Connection::open(path.as_std_path())
                .await
                .expect("build v9 file");
            for ddl in [
                DDL_V1,
                DDL_V2,
                DDL_V3,
                DDL_V4,
                DDL_V5,
                DDL_V6_REFS,
                DDL_V6_DURABLE,
                DDL_V7,
                DDL_V8,
                DDL_V9,
            ] {
                conn.execute_batch(ddl).await.expect("v1..v9 ddl");
            }
            conn.execute_batch("PRAGMA user_version = 9")
                .await
                .expect("stamp 9");
            seed_profile(&conn, "a", r#"{"KEEP_ME":"s3cret"}"#).await;
            seed_marker(&conn, "[9876543210]").await;
        }

        let db = match crate::SettingsDb::open(&path).await {
            Ok(db) => db,
            Err(err) => panic!("hostile marker aborted the migration: {err}"),
        };
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let cols = profile_columns(db.conn()).await;
        assert!(
            !cols.iter().any(|(name, _)| name == "env"),
            "DROP skipped — secret still on disk: {cols:?}"
        );
        let marker = read_marker(db.conn()).await.expect("marker");
        assert!(marker.contains("KEEP_ME"), "harvest lost: {marker}");
        assert!(
            !marker.contains("9876543210"),
            "hostile content re-emitted: {marker}"
        );
        assert!(!marker.contains("s3cret"), "VALUE leaked: {marker}");
    }

    /// A marker that is valid JSON but NOT an array is
    /// treated as EMPTY — `migrate` still reaches v10 and still drops `env`.
    /// Both shapes pass the `json_valid` CHECK, so both are reachable.
    #[tokio::test]
    async fn non_array_prior_marker_still_completes_the_migration() {
        for value in [r#"{"a":1}"#, r#""hello""#] {
            let conn = v9_conn().await;
            seed_profile(&conn, "a", r#"{"A":"1"}"#).await;
            seed_marker(&conn, value).await;

            migrate(&conn).await.expect("migrate must not abort");
            assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
            assert!(
                !column_exists(&conn, "harness_profiles", "env")
                    .await
                    .expect("probe"),
                "env survived for marker {value}"
            );
        }
    }

    /// Mixed array — JSON strings are KEPT, non-strings
    /// DROPPED SILENTLY, harvested names still merged.
    #[tokio::test]
    async fn mixed_prior_marker_keeps_strings_and_drops_non_strings() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", r#"{"A":"1"}"#).await;
        seed_marker(&conn, r#"["KEEP_ME", 42, {"x":1}]"#).await;

        record_dropped_env_names(&conn).await.expect("record");
        let marker = read_marker(&conn).await.expect("marker");
        assert_eq!(marker, r#"["A","KEEP_ME"]"#, "unexpected marker {marker}");
    }

    /// Column names of `harness_profiles`, in `PRAGMA table_info` order, paired
    /// with each column's `pk` flag.
    async fn profile_columns(conn: &Connection) -> Vec<(String, i64)> {
        let rows = conn
            .query("PRAGMA table_info(harness_profiles)", ())
            .await
            .expect("table_info");
        let mut out = Vec::new();
        for row in rows {
            out.push((row.get(1).expect("name"), row.get(5).expect("pk")));
        }
        out
    }

    /// The v10 DDL takes `harness_profiles` 14 -> 13
    /// columns with `env` GONE, while the table rewrite `DROP COLUMN` performs
    /// preserves the `prefix` PK and the `timeout_ms > 0` CHECK (a lost CHECK
    /// would be a silent constraint regression, invisible to a column count).
    #[tokio::test]
    async fn v10_ddl_drops_env_keeping_pk_and_checks() {
        let conn = v9_conn().await;
        assert_eq!(profile_columns(&conn).await.len(), 14, "v9 shape");

        conn.execute_batch(DDL_V10_DROP_ENV)
            .await
            .expect("drop env");

        let cols = profile_columns(&conn).await;
        assert_eq!(cols.len(), 13, "14 -> 13 columns");
        assert!(
            !cols.iter().any(|(name, _)| name == "env"),
            "env column absent: {cols:?}"
        );
        assert!(
            cols.iter().any(|(name, pk)| name == "prefix" && *pk == 1),
            "prefix PK survives: {cols:?}"
        );
        conn.execute(
            "INSERT INTO harness_profiles (prefix, cmd, headless_cmd, args, cwd, config_dir, \
             mcp_seed, output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, \
             updated_at) VALUES ('bad', 'c', 'h', '[]', NULL, '/cfg', NULL, 'text', 0, 'none', \
             NULL, NULL, '2020-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect_err("timeout_ms > 0 CHECK survives the rewrite");
    }

    /// The GUARDED step is replay-safe: a second pass over an already-dropped
    /// column is a clean no-op, never the measured bare-ALTER
    /// `no such column: "env"` (`docs/evidence/D2A_V10_DELETE_MODE.txt` M5).
    /// Invokes the guard directly rather than via `migrate`, so REPLAY is
    /// asserted over a v9 fixture — `migrate` reaches its `9 =>` arm exactly
    /// once per file.
    #[tokio::test]
    async fn v10_guarded_drop_replays_as_noop() {
        let conn = v9_conn().await;
        for pass in 1..=2 {
            if column_exists(&conn, "harness_profiles", "env")
                .await
                .expect("probe")
            {
                conn.execute_batch(DDL_V10_DROP_ENV)
                    .await
                    .unwrap_or_else(|e| panic!("pass {pass} must not error: {e}"));
            }
        }
        assert_eq!(
            profile_columns(&conn).await.len(),
            13,
            "still 13 after replay"
        );
    }

    /// Opens a REAL file-backed db through the production `SettingsDb::open`
    /// — in-memory dbs have different journal behaviour, so checkpoint claims
    /// must be made on a file. THE NAME IS A MISNOMER: the file lands at
    /// [`SCHEMA_VERSION`] with `env` already dropped, so a caller needing a
    /// pre-drop shape must build that fixture itself.
    async fn v9_file_db(dir: &tempfile::TempDir) -> crate::SettingsDb {
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        crate::SettingsDb::open(&path).await.expect("open")
    }

    /// Effective `journal_mode`.
    async fn journal_mode(conn: &Connection) -> String {
        let mut rows = conn
            .query("PRAGMA journal_mode", ())
            .await
            .expect("journal_mode");
        let row = rows.next().expect("pragma row");
        row.get(0).expect("mode")
    }

    /// Raw `PRAGMA wal_checkpoint(TRUNCATE)` busy code, read INDEPENDENTLY of
    /// `checkpoint_truncate` so the assertion observes the pragma, not the
    /// wrapper's return value.
    async fn raw_checkpoint_busy(conn: &Connection) -> i64 {
        let mut rows = conn
            .query("PRAGMA wal_checkpoint(TRUNCATE)", ())
            .await
            .expect("checkpoint");
        let row = rows.next().expect("pragma row");
        row.get(0).expect("busy")
    }

    /// On a real FILE-backed db, in the WAL the open leaves it in, the
    /// checkpoint returns `busy == 0` with no other connection open, and a
    /// second call is a clean no-op.
    #[tokio::test]
    async fn checkpoint_truncate_is_not_busy_and_replays_clean() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = v9_file_db(&dir).await;

        checkpoint_truncate(db.conn()).await.expect("first");
        assert_eq!(raw_checkpoint_busy(db.conn()).await, 0, "M2 busy=0");
        checkpoint_truncate(db.conn())
            .await
            .expect("second is a clean no-op");
    }

    /// The whole v10 sequence — `secure_delete ON` ->
    /// guarded DROP -> unconditional checkpoint — completes with no error in
    /// the journal mode a real `SettingsDb::open` leaves the file in, which is
    /// asserted here rather than assumed: WAL, where the checkpoint is what
    /// retires the frames a drop writes.
    #[tokio::test]
    async fn v10_sequence_completes_in_the_shipped_journal_mode() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = v9_file_db(&dir).await;
        let conn = db.conn();

        assert_eq!(journal_mode(conn).await, "wal", "the mode every open sets");

        enable_secure_delete(conn).await.expect("secure_delete ON");
        if column_exists(conn, "harness_profiles", "env")
            .await
            .expect("probe")
        {
            conn.execute_batch(DDL_V10_DROP_ENV).await.expect("drop");
        }
        checkpoint_truncate(conn)
            .await
            .expect("checkpoint after drop");
        assert!(
            !column_exists(conn, "harness_profiles", "env")
                .await
                .expect("probe2"),
            "env gone after the sequence"
        );
    }

    /// The read-back in [`enable_foreign_keys`] is load-bearing, not ceremony:
    /// SQLite makes `PRAGMA foreign_keys=ON` a silent no-op inside an open
    /// transaction, so the FIRING leg here BEGINs one and the helper must report
    /// the typed refusal naming `observed: 0` rather than returning Ok over an
    /// unenforced connection. The control leg runs the same call outside a
    /// transaction and gets Ok, so the refusal is attributable to the pragma
    /// failing to take and not to the helper refusing unconditionally.
    #[tokio::test]
    async fn enable_foreign_keys_refuses_when_the_pragma_cannot_take() {
        let conn = Connection::open_in_memory().await.expect("open");

        conn.execute_batch("PRAGMA foreign_keys=OFF")
            .await
            .expect("off");
        // One turn: the transaction the helper is called inside must begin and
        // end with it.
        let err = conn
            .with_conn(|conn| {
                conn.execute_batch("BEGIN").expect("begin");
                let refused = super::enable_foreign_keys(conn);
                conn.execute_batch("ROLLBACK").expect("rollback");
                refused
            })
            .await
            .expect_err("in a transaction the ON is a no-op and must be refused");
        assert!(
            matches!(err, SettingsError::ForeignKeysUnavailable { observed: 0 }),
            "expected ForeignKeysUnavailable{{observed:0}}, got {err:?}"
        );

        enable_foreign_keys(&conn)
            .await
            .expect("outside a transaction the pragma takes");
    }

    /// The 11 `harness_profiles` columns in v11 order (the four split columns
    /// collapsed to `name` + `argv`). A STRUCT, not a tuple: std's
    /// `Debug`/`PartialEq` impls stop at 12 elements, and a field-named diff is
    /// what makes a salvage mismatch readable. `cwd`/`mcp_seed`/`api_*` are
    /// NULLable, hence `Option<String>`.
    #[derive(Debug, PartialEq, Eq)]
    struct ProfileRow {
        name: String,
        argv: String,
        cwd: Option<String>,
        config_dir: String,
        mcp_seed: Option<String>,
        output_mode: String,
        timeout_ms: i64,
        api_auth_mode: String,
        api_key_env_var: Option<String>,
        api_base_url: Option<String>,
        updated_at: String,
    }

    /// Reads one profile back through the v11 column list.
    async fn read_profile_row(conn: &Connection, name: &str) -> ProfileRow {
        let mut rows = conn
            .query(
                "SELECT name, argv, cwd, config_dir, mcp_seed, output_mode, \
                 timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at \
                 FROM harness_profiles WHERE name = ?1",
                [Value::Text(name.to_string())],
            )
            .await
            .expect("query profile");
        let row = rows.next().expect("profile row exists");
        ProfileRow {
            name: row.get(0).expect("name"),
            argv: row.get(1).expect("argv"),
            cwd: row.get(2).expect("cwd"),
            config_dir: row.get(3).expect("config_dir"),
            mcp_seed: row.get(4).expect("mcp_seed"),
            output_mode: row.get(5).expect("output_mode"),
            timeout_ms: row.get(6).expect("timeout_ms"),
            api_auth_mode: row.get(7).expect("api_auth_mode"),
            api_key_env_var: row.get(8).expect("api_key_env_var"),
            api_base_url: row.get(9).expect("api_base_url"),
            updated_at: row.get(10).expect("updated_at"),
        }
    }

    /// THE END-TO-END v10 LOCK, and the only remaining exercise of legacy
    /// plaintext: a raw INSERT of an `env` value is a hard SQL error once the
    /// column is gone, so a real v9-shaped db migrated FORWARD is the sole route
    /// to that data.
    ///
    /// A v9 db carrying one profile with a plaintext `OPENROUTER_API_KEY` value
    /// and DISTINCT values in all 13 surviving columns migrates to v10: version
    /// stamped, `env` gone, NAME harvested, VALUE absent, and every other column
    /// byte-identical. Salvage is asserted by VALUE, never by a column count — a
    /// migration that replaced the row with a shipped default would satisfy a
    /// count, hence the explicit `prefix != "claude"` check.
    ///
    /// DISCRIMINATES by construction: a build whose `9 =>` arm never runs stamps
    /// 9, leaves `env` in place, and never writes
    /// `migration.v10.env_dropped`.
    #[tokio::test]
    async fn v9_file_migrates_to_v10_env_column_dropped_names_recorded() {
        let conn = v9_conn().await;
        conn.execute_batch(
            r#"INSERT INTO harness_profiles (
                 prefix, cmd, headless_cmd, args, env, cwd, config_dir, mcp_seed,
                 output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at
               ) VALUES (
                 'legacy-omp', 'omp-cmd', 'omp-cmd', '["--flag","--two"]',
                 '{"OPENROUTER_API_KEY":"sk-d3p12-unique-plaintext"}',
                 '/legacy/cwd', '/legacy/cfg', '{"mcpServers":{}}',
                 'jsonl', 4242, 'api_key', 'OPENROUTER_API_KEY',
                 'https://legacy.example/v1', '2019-05-06T07:08:09Z'
               )"#,
        )
        .await
        .expect("seed legacy v9 profile");

        migrate(&conn).await.expect("migrate 9 -> current");

        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        let cols = profile_columns(&conn).await;
        assert!(
            !cols.iter().any(|(name, _)| name == "env"),
            "env absent from table_info: {cols:?}"
        );

        let marker = read_marker(&conn).await.expect("marker written");
        assert!(
            marker.contains("OPENROUTER_API_KEY"),
            "harvested NAME missing from marker {marker}"
        );
        assert!(
            !marker.contains("sk-d3p12-unique-plaintext"),
            "plaintext VALUE leaked into marker {marker}"
        );

        let got = read_profile_row(&conn, "legacy-omp").await;
        assert_eq!(
            got,
            ProfileRow {
                name: "legacy-omp".to_string(),
                argv: r#"["omp-cmd","--flag","--two"]"#.to_string(),
                cwd: Some("/legacy/cwd".to_string()),
                config_dir: "/legacy/cfg".to_string(),
                mcp_seed: Some(r#"{"mcpServers":{}}"#.to_string()),
                output_mode: "jsonl".to_string(),
                timeout_ms: 4242,
                api_auth_mode: "api_key".to_string(),
                api_key_env_var: Some("OPENROUTER_API_KEY".to_string()),
                api_base_url: Some("https://legacy.example/v1".to_string()),
                updated_at: "2019-05-06T07:08:09Z".to_string(),
            },
            "every non-secret column survives the v10 DROP COLUMN + v11 rebuild byte-for-byte"
        );
        assert_ne!(
            got.name, "claude",
            "the fixture row survived; it was not replaced by a shipped default"
        );
    }

    /// CRASH REPLAY. A file an older non-transactional build left with the v10
    /// DROP applied and the stamp still at 9 re-enters the `9 =>` arm with
    /// `env` already gone. Simulated by dropping the column while leaving the
    /// stamp at 9. `migrate` must return `Ok` (never the measured bare-ALTER
    /// `no such column: "env"`), reach 10, and leave the already-harvested marker
    /// byte-identical — a re-harvest over a missing column would clobber it.
    #[tokio::test]
    async fn v10_migration_replays_after_crash_between_drop_and_stamp() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", r#"{"OPENROUTER_API_KEY":"sk-crash"}"#).await;
        record_dropped_env_names(&conn)
            .await
            .expect("pre-crash harvest");
        let before = read_marker(&conn).await.expect("marker");

        // Crash point: DDL applied, stamp never landed.
        conn.execute_batch(DDL_V10_DROP_ENV)
            .await
            .expect("drop env");
        assert_eq!(user_version(&conn).await.expect("uv"), 9, "stamp still 9");

        migrate(&conn)
            .await
            .expect("replay must be Ok, not `no such column`");
        assert_eq!(user_version(&conn).await.expect("uv2"), SCHEMA_VERSION);
        assert_eq!(
            read_marker(&conn).await.as_deref(),
            Some(before.as_str()),
            "marker unchanged by the replay"
        );
    }

    /// A second `migrate` over an already-migrated db is a clean no-op:
    /// no unguarded ALTER re-fires, and the marker is not rewritten.
    #[tokio::test]
    async fn v10_migration_is_idempotent() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", r#"{"OPENROUTER_API_KEY":"sk-idem"}"#).await;

        migrate(&conn).await.expect("first migrate");
        let after_first = read_marker(&conn).await.expect("marker");

        migrate(&conn).await.expect("second migrate is a no-op");
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert_eq!(
            profile_columns(&conn).await.len(),
            13,
            "current shape unchanged"
        );
        assert_eq!(
            read_marker(&conn).await.as_deref(),
            Some(after_first.as_str())
        );
    }

    /// ZERO ELIGIBLE. A v9 db with NO `harness_profiles` rows
    /// migrates to 10 and writes NO `migration.v10.env_dropped` row. An empty
    /// marker would be a false durable claim that names were erased.
    #[tokio::test]
    async fn zero_eligible_v9_migrates_to_v10_with_no_marker() {
        let conn = v9_conn().await;

        migrate(&conn).await.expect("migrate 9 -> current");

        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert!(
            !profile_columns(&conn)
                .await
                .iter()
                .any(|(name, _)| name == "env"),
            "env still dropped on an empty table"
        );
        assert!(
            read_marker(&conn).await.is_none(),
            "no rows harvested, so no marker may be claimed"
        );
    }

    /// The four artifacts SQLite may write beside a `settings.db`. Scanned
    /// UNCONDITIONALLY by [`scan_artifacts`] — an absent sidecar is
    /// `found = false`, never a skip.
    const DISK_ARTIFACTS: [&str; 4] = [
        "settings.db",
        "settings.db-wal",
        "settings.db-shm",
        "settings.db-journal",
    ];

    /// `(sentinel_found, control_found, rendered)` across all four artifacts.
    /// Naive whole-buffer scan: a line/UTF-8 reader would skip the freelist and
    /// overflow-page residue where a dropped secret would actually survive.
    fn scan_artifacts(
        dir: &std::path::Path,
        sentinel: &str,
        control: &str,
    ) -> (bool, bool, String) {
        let mut hit = false;
        let mut ctl = false;
        let mut rendered = Vec::new();
        for name in DISK_ARTIFACTS {
            let (s, c, size) = match std::fs::read(dir.join(name)) {
                Ok(b) => (
                    b.windows(sentinel.len()).any(|w| w == sentinel.as_bytes()),
                    b.windows(control.len()).any(|w| w == control.as_bytes()),
                    i64::try_from(b.len()).unwrap_or(i64::MAX),
                ),
                Err(_) => (false, false, -1),
            };
            hit |= s;
            ctl |= c;
            rendered.push(format!("file={name} sentinel={s} control={c} size={size}"));
        }
        (hit, ctl, rendered.join(" | "))
    }

    /// Builds a REAL v9 FILE at `path`: frozen `DDL_V1..DDL_V9` (private, hence
    /// in-crate), stamped 9, one legacy profile whose `env` holds `value` and
    /// whose `api_base_url` is `control`. Built by a plain connection that
    /// never sets WAL, so the file is on the rollback journal, as every v9 file
    /// is. A FILE, not `v9_conn()`'s `:memory:`: zero bytes reach disk there.
    async fn build_v9_file_with_env_value(path: &camino::Utf8Path, value: &str, control: &str) {
        let conn = Connection::open(path.as_std_path())
            .await
            .expect("build v9 file");
        for ddl in [
            DDL_V1,
            DDL_V2,
            DDL_V3,
            DDL_V4,
            DDL_V5,
            DDL_V6_REFS,
            DDL_V6_DURABLE,
            DDL_V7,
            DDL_V8,
            DDL_V9,
        ] {
            conn.execute_batch(ddl).await.expect("v1..v9 ddl");
        }
        conn.execute_batch("PRAGMA user_version = 9")
            .await
            .expect("stamp 9");
        let env = serde_json::json!({ "OPENROUTER_API_KEY": value }).to_string();
        conn.execute(
            "INSERT INTO harness_profiles (prefix, cmd, headless_cmd, args, env, cwd, \
             config_dir, mcp_seed, output_mode, timeout_ms, api_auth_mode, api_key_env_var, \
             api_base_url, updated_at) VALUES ('legacy', 'c', 'c', '[]', ?1, '/legacy/cwd', \
             '/cfg', NULL, 'jsonl', 4242, 'api_key', 'OPENROUTER_API_KEY', ?2, \
             '2019-05-06T07:08:09Z')",
            [Value::Text(env), Value::Text(control.to_owned())],
        )
        .await
        .expect("seed legacy env value");
        assert_eq!(
            journal_mode(&conn).await,
            "delete",
            "a v9 file is on the rollback journal"
        );
    }

    /// THE ORDER the file openers rest on: the v10 erasure runs, and commits,
    /// under the rollback journal, where `secure_delete` zeroes the value in
    /// the main file at once; only then does the file go to WAL.
    ///
    /// The openers' `migrate_file` runs the steps and then the switch. This drives
    /// those two halves on a real v9 file and looks BETWEEN them: the whole
    /// migration, v10 included, leaves the mode `delete` and no `-wal` file,
    /// with the value already gone from every artifact. A step run under WAL
    /// would have needed the mode to be `wal` here, and [`migrate`] never sets
    /// it. Then WAL converts a file holding no secret byte, and scans with the
    /// sidecars live, and after the production door reopens and closes the
    /// file, find none either.
    ///
    /// NON-VACUITY: the value is ≥100 KB with the sentinel mid-value, the
    /// pre-migration scan finds it, and `api_base_url` is a positive control
    /// every scan must find.
    #[tokio::test]
    async fn a_v9_file_erases_under_the_rollback_journal_before_wal_is_on() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock >= epoch")
            .as_nanos();
        let sentinel = format!("sk-ORDER-{nanos}");
        let control = format!("https://d2a-order-ctl-{nanos}.example/v1");
        let filler = "f".repeat(50_000);
        let value = format!("{filler}{sentinel}{filler}");

        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        build_v9_file_with_env_value(&path, &value, &control).await;
        let (pre_hit, pre_ctl, pre) = scan_artifacts(dir.path(), &sentinel, &control);
        assert!(pre_hit, "fixture never reached disk — vacuous probe: {pre}");
        assert!(pre_ctl, "control never reached disk: {pre}");

        let conn = Connection::open(path.as_std_path())
            .await
            .expect("open the v9 file");
        migrate(&conn).await.expect("migrate 9 -> current");
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert_eq!(
            journal_mode(&conn).await,
            "delete",
            "every step, v10 included, ran under the rollback journal"
        );
        assert!(
            !dir.path().join("settings.db-wal").exists(),
            "no WAL file exists before WAL is turned on"
        );
        let (hit, ctl, migrated) = scan_artifacts(dir.path(), &sentinel, &control);
        assert!(
            ctl,
            "POSITIVE CONTROL gone — the grep is broken: {migrated}"
        );
        assert!(
            !hit,
            "env VALUE still on disk once v10 committed, before WAL: {migrated}"
        );

        conn.with_conn(enable_wal)
            .await
            .expect("the file takes WAL");
        assert_eq!(journal_mode(&conn).await, "wal");
        let (hit, ctl, live) = scan_artifacts(dir.path(), &sentinel, &control);
        assert!(ctl, "POSITIVE CONTROL gone — the grep is broken: {live}");
        assert!(!hit, "env VALUE on disk with WAL on: {live}");
        drop(conn);

        let db = crate::SettingsDb::open(&path)
            .await
            .expect("the production door reopens the file");
        assert_eq!(journal_mode(db.conn()).await, "wal");
        let (hit, ctl, reopened) = scan_artifacts(dir.path(), &sentinel, &control);
        assert!(
            ctl,
            "POSITIVE CONTROL gone — the grep is broken: {reopened}"
        );
        assert!(!hit, "env VALUE on disk, sidecars live: {reopened}");
        drop(db);
        let (hit, ctl, closed) = scan_artifacts(dir.path(), &sentinel, &control);
        assert!(ctl, "POSITIVE CONTROL gone — the grep is broken: {closed}");
        assert!(!hit, "env VALUE on disk after the close: {closed}");
    }

    /// THE ERASURE LOCK — the standing, in-suite form of the one-shot probe
    /// artifact `docs/evidence/D2A_V10_DELETE_MODE.txt`.
    ///
    /// A REAL v9 FILE (frozen `DDL_V1..DDL_V9`, stamped 9 — private, hence
    /// in-crate) carrying a plaintext env VALUE is migrated by the production
    /// `SettingsDb::open`, and the value's bytes are then absent from
    /// `settings.db` AND all three sidecars, while a non-secret salvaged column
    /// is still findable.
    ///
    /// NON-VACUITY, three ways: the PRE-migration scan asserts the sentinel IS
    /// on disk (a broken fixture goes red before the claim is made); the value is
    /// ≥100 KB with the sentinel MID-value so it lands in overflow pages rather
    /// than whatever page a scrub happens to touch; and `api_base_url` is a
    /// positive control that must survive the same grep. The control is NOT
    /// `OPENROUTER_API_KEY` — that NAME is also written into
    /// `migration.v10.env_dropped`, so a name-based control could be satisfied by
    /// the marker row alone.
    ///
    /// DISCRIMINATES: a build whose `9 =>` arm never runs leaves `env` in place
    /// and the post-migration scan finds the sentinel.
    #[tokio::test]
    async fn v9_file_upgrade_erases_env_value_from_disk() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock >= epoch")
            .as_nanos();
        // Dep-free uniqueness: `uuid` is not a dependency.
        let sentinel = format!("sk-PROBE-{nanos}");
        let control = format!("https://d2a-ctl-{nanos}.example/v1");
        let filler = "f".repeat(50_000);
        let value = format!("{filler}{sentinel}{filler}");

        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        build_v9_file_with_env_value(&path, &value, &control).await;

        let (pre_hit, pre_ctl, pre) = scan_artifacts(dir.path(), &sentinel, &control);
        assert!(pre_hit, "fixture never reached disk — vacuous probe: {pre}");
        assert!(pre_ctl, "control never reached disk: {pre}");

        let db = crate::SettingsDb::open(&path)
            .await
            .expect("migrate 9 -> current");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let cols = profile_columns(db.conn()).await;
        assert!(
            !cols.iter().any(|(name, _)| name == "env"),
            "env column survived: {cols:?}"
        );
        let marker = read_marker(db.conn()).await.expect("marker written");
        assert!(marker.contains("OPENROUTER_API_KEY"), "NAME not harvested");
        assert!(!marker.contains(&sentinel), "VALUE leaked into marker");
        let got = read_profile_row(db.conn(), "legacy").await;
        assert_eq!(got.api_base_url.as_deref(), Some(control.as_str()));
        assert_eq!(got.cwd.as_deref(), Some("/legacy/cwd"));
        assert_eq!(got.timeout_ms, 4242);
        drop(db); // close BEFORE the grep: pending journal state must be settled.

        let (hit, ctl, post) = scan_artifacts(dir.path(), &sentinel, &control);
        assert!(ctl, "POSITIVE CONTROL gone — the grep is broken: {post}");
        assert!(!hit, "env VALUE still on disk after v10: {post}");

        // Co-located with the grep: the open leaves the file in WAL, which
        // puts bytes in the `-wal` and `-shm` sidecars DISK_ARTIFACTS scans; a
        // mode with other sidecars would turn "not found" into a vacuous pass.
        // Re-audit DISK_ARTIFACTS before changing this. Opened AFTER the grep
        // so the probe cannot create what it would measure.
        let probe_conn = Connection::open(path.as_std_path())
            .await
            .expect("probe open");
        assert_eq!(
            journal_mode(&probe_conn).await,
            "wal",
            "shipped journal mode changed; re-audit DISK_ARTIFACTS: {post}"
        );
    }

    /// A REAL FILE-backed v10 db (frozen `DDL_V1..DDL_V9` + the v10 `env` drop,
    /// stamped 10) — the exact substrate the v11 step runs against. FILE, never
    /// `:memory:`: an in-memory fixture writes zero bytes and cannot exercise
    /// the transaction/rename semantics this step rests on.
    async fn v10_file_conn(dir: &tempfile::TempDir) -> Connection {
        let conn = Connection::open(dir.path().join("settings.db"))
            .await
            .expect("build v10 file");
        for ddl in [
            DDL_V1,
            DDL_V2,
            DDL_V3,
            DDL_V4,
            DDL_V5,
            DDL_V6_REFS,
            DDL_V6_DURABLE,
            DDL_V7,
            DDL_V8,
            DDL_V9,
        ] {
            conn.execute_batch(ddl).await.expect("v1..v9 ddl");
        }
        conn.execute_batch(DDL_V10_DROP_ENV).await.expect("v10");
        conn.execute_batch("PRAGMA user_version = 10")
            .await
            .expect("stamp 10");
        conn
    }

    /// Seeds one v10-shaped `harness_profiles` row (post-`env`-drop columns).
    async fn seed_v10_profile(conn: &Connection, prefix: &str, cmd: &str, hl: &str, args: &str) {
        conn.execute(
            "INSERT INTO harness_profiles (prefix, cmd, headless_cmd, args, cwd, config_dir, \
             mcp_seed, output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, \
             updated_at) VALUES (?1, ?2, ?3, ?4, NULL, '/cfg', NULL, 'json', 120000, \
             'subscription', NULL, NULL, '2020-01-01T00:00:00Z')",
            [
                Value::Text(prefix.to_string()),
                Value::Text(cmd.to_string()),
                Value::Text(hl.to_string()),
                Value::Text(args.to_string()),
            ],
        )
        .await
        .expect("seed v10 profile");
    }

    /// Seeds one v10-shaped row carrying `api_key_env_var` verbatim.
    async fn seed_v10_key_var(conn: &Connection, prefix: &str, key_var: Option<&str>) {
        conn.execute(
            "INSERT INTO harness_profiles (prefix, cmd, headless_cmd, args, cwd, config_dir, \
             mcp_seed, output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, \
             updated_at) VALUES (?1, 'claude', 'claude', '[\"-p\"]', NULL, '/cfg', NULL, 'json', \
             120000, 'api_key', ?2, NULL, '2020-01-01T00:00:00Z')",
            [
                Value::Text(prefix.to_string()),
                key_var.map_or(Value::Null, |k| Value::Text(k.to_string())),
            ],
        )
        .await
        .expect("seed v10 key_var row");
    }

    /// One row's `api_key_env_var` by v11 PK.
    async fn read_key_var(conn: &Connection, name: &str) -> Option<String> {
        let mut rows = conn
            .query(
                "SELECT api_key_env_var FROM harness_profiles WHERE name = ?1",
                [Value::Text(name.to_string())],
            )
            .await
            .expect("query key_var");
        rows.next()
            .expect("row present")
            .get::<Option<String>>(0)
            .expect("key_var")
    }

    /// A v10 row whose `api_key_env_var` holds a PASTED CREDENTIAL
    /// must not migrate forward. The rebuild refuses naming the ROW, the
    /// credential appears nowhere in the rendering, and the file stays on v10
    /// with no staging table — never a silent drop or blank of the column.
    #[tokio::test]
    async fn v11_refuses_a_pasted_credential_in_api_key_env_var() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        let pasted = format!("sk-proj-{}", "aB3xQ7".repeat(10));
        assert_eq!(pasted.len(), 68, "fixture must exceed EnvVarName::MAX_LEN");
        seed_v10_key_var(&conn, "leaky", Some(&pasted)).await;

        let err = migrate(&conn).await.expect_err("must refuse");
        let msg = format!("{err}");

        assert!(
            matches!(err, SettingsError::StoredApiKeyEnvVarInvalid { .. }),
            "untyped refusal: {msg}"
        );
        // The QUOTED rendering, not containment: a message that omitted the row
        // field entirely would still contain a short name as a substring of its
        // own prose.
        assert!(
            msg.contains("row \"leaky\""),
            "offending row unnamed: {msg}"
        );
        assert!(
            !msg.contains(&pasted),
            "CREDENTIAL LEAKED into error: {msg}"
        );
        assert_eq!(profile_column_list(&conn).await, V10_COLUMNS);
        assert!(
            !table_present(&conn, "harness_profiles_v11").await,
            "orphan staging table left behind"
        );

        // A FRESH observer on the same path: the migrating handle stays bound to
        // whatever it opened and cannot tell an uncommitted stamp from a
        // committed one.
        drop(conn);
        let reopened = Connection::open(dir.path().join("settings.db"))
            .await
            .expect("reopen v10 file");
        assert_eq!(user_version(&reopened).await.expect("uv"), 10, "no stamp");
    }

    /// One paste can populate a v10 row's PK and its `api_key_env_var` alike —
    /// nothing validated either when the row was written, which is why the
    /// refusal exists. So the argument most likely to BE the credential is the
    /// one the refusal names, and it must survive NO rendering a caller reaches.
    #[tokio::test]
    async fn v11_refusal_redacts_a_row_prefix_that_is_itself_the_credential() {
        // CHARACTER CLASS, not length: a fixture past MAX_LEN is refused by a
        // rule that never inspects the prefix, so it would pass while the
        // prefix leaked.
        let pasted = format!("sk-proj-{}", "aB3xQ7".repeat(5));
        assert!(
            pasted.len() <= EnvVarName::MAX_LEN,
            "fixture must be refused on character class, not length"
        );

        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_key_var(&conn, &pasted, Some(&pasted)).await;

        let err = migrate(&conn).await.expect_err("must refuse");

        let mut renderings = format!("{err}|{err:#}|{err:?}|{err:#?}");
        let mut link: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(&err);
        while let Some(e) = link {
            renderings.push_str(&format!("|{e}|{e:#}|{e:?}|{e:#?}"));
            link = e.source();
        }
        assert!(
            !renderings.contains(&pasted),
            "CREDENTIAL LEAKED into the migration refusal: {renderings}"
        );

        // Guard: the migration still aborts with ZERO mutation. Redaction must
        // not become a licence to carry the row forward.
        assert_eq!(profile_column_list(&conn).await, V10_COLUMNS);
        assert!(
            !table_present(&conn, "harness_profiles_v11").await,
            "orphan staging table left behind"
        );
        assert_eq!(
            read_v10_key_var(&conn, &pasted).await.as_deref(),
            Some(pasted.as_str()),
            "row was dropped, blanked or quarantined"
        );
        drop(conn);
        let reopened = Connection::open(dir.path().join("settings.db"))
            .await
            .expect("reopen v10 file");
        assert_eq!(user_version(&reopened).await.expect("uv"), 10, "no stamp");
    }

    /// Guard: an ORDINARY row prefix is not redacted, so an operator still
    /// learns which row choked the migration. EQUALITY, not containment — a
    /// wholesale `<undisclosed>` contains no row name at all.
    #[tokio::test]
    async fn v11_refusal_names_an_ordinary_row_prefix_verbatim() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_key_var(&conn, "leaky", Some("sk-proj-aB3xQ7aB3xQ7")).await;

        let err = migrate(&conn).await.expect_err("must refuse");

        match err {
            SettingsError::StoredApiKeyEnvVarInvalid { name, .. } => assert_eq!(name, "leaky"),
            other => panic!("untyped refusal: {other}"),
        }
    }

    /// One row's `api_key_env_var` by v10 PK.
    async fn read_v10_key_var(conn: &Connection, prefix: &str) -> Option<String> {
        let mut rows = conn
            .query(
                "SELECT api_key_env_var FROM harness_profiles WHERE prefix = ?1",
                [Value::Text(prefix.to_string())],
            )
            .await
            .expect("query v10 key_var");
        rows.next()
            .expect("row present")
            .get::<Option<String>>(0)
            .expect("key_var")
    }

    /// The CONTROL: a guard that refuses everything satisfies the refusal test
    /// and fails here. A valid NAME and a NULL both migrate forward intact.
    #[tokio::test]
    async fn v11_carries_valid_and_null_api_key_env_var_forward() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_key_var(&conn, "named", Some("ANTHROPIC_API_KEY")).await;
        seed_v10_key_var(&conn, "unset", None).await;

        migrate(&conn).await.expect("valid names must migrate");

        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert_eq!(
            read_key_var(&conn, "named").await.as_deref(),
            Some("ANTHROPIC_API_KEY")
        );
        assert_eq!(read_key_var(&conn, "unset").await, None);
    }

    /// Comma-joined `harness_profiles` column names, in `table_info` order.
    async fn profile_column_list(conn: &Connection) -> String {
        profile_columns(conn)
            .await
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>()
            .join(",")
    }

    /// True iff `table` exists in `sqlite_master`.
    async fn table_present(conn: &Connection, table: &str) -> bool {
        let mut rows = conn
            .query(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [Value::Text(table.to_string())],
            )
            .await
            .expect("query master");
        rows.next().is_some()
    }

    /// One profile's `argv` by `name` (v11 shape), or `None`.
    async fn read_argv(conn: &Connection, name: &str) -> Option<String> {
        let mut rows = conn
            .query(
                "SELECT argv FROM harness_profiles WHERE name = ?1",
                [Value::Text(name.to_string())],
            )
            .await
            .expect("query argv");
        rows.next().map(|r| r.get::<String>(0).expect("argv"))
    }

    /// The v11 shape plus the v31 `uuid` and `env_names`: what a migrated file
    /// carries today.
    const CURRENT_PROFILE_COLUMNS: &str = "name,argv,cwd,config_dir,mcp_seed,output_mode,\
                               timeout_ms,api_auth_mode,api_key_env_var,api_base_url,updated_at,uuid,\
                               env_names";
    const V10_COLUMNS: &str = "prefix,cmd,headless_cmd,args,cwd,config_dir,mcp_seed,output_mode,\
                               timeout_ms,api_auth_mode,api_key_env_var,api_base_url,updated_at";

    /// A real v10 FILE reaches the current version with `name`(PK) + `argv`
    /// present and every split column GONE, and `argv` is byte-exact
    /// `[cmd] ++ args`.
    #[tokio::test]
    async fn v10_file_migrates_to_v11_argv_is_cmd_then_args() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_profile(&conn, "claude", "claude", "claude", r#"["-p"]"#).await;
        seed_v10_profile(&conn, "codex", "codex", "codex", r#"["exec","--json"]"#).await;

        migrate(&conn).await.expect("migrate 10 -> current");

        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert_eq!(profile_column_list(&conn).await, CURRENT_PROFILE_COLUMNS);
        assert!(
            profile_columns(&conn)
                .await
                .iter()
                .any(|(name, pk)| name == "name" && *pk == 1),
            "name is the PK"
        );
        assert_eq!(
            read_argv(&conn, "claude").await.as_deref(),
            Some(r#"["claude","-p"]"#)
        );
        assert_eq!(
            read_argv(&conn, "codex").await.as_deref(),
            Some(r#"["codex","exec","--json"]"#)
        );
    }

    /// A row whose `headless_cmd` differs from
    /// `cmd` cannot collapse into ONE argv, so the migration REFUSES, naming
    /// that row and no other — `user_version` stays 10, the v10 shape and every
    /// value are byte-identical, and NO staging table is left behind.
    #[tokio::test]
    async fn v11_refuses_divergent_headless_cmd_and_mutates_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_profile(&conn, "claude", "claude", "claude", r#"["-p"]"#).await;
        seed_v10_profile(&conn, "omp", "omp", "omp-headless", r#"["-p"]"#).await;

        let msg = migrate(&conn).await.expect_err("must refuse").to_string();

        assert!(msg.contains("omp"), "offending row unnamed: {msg}");
        assert!(!msg.contains("claude"), "conforming row named: {msg}");
        assert_eq!(user_version(&conn).await.expect("uv"), 10, "no stamp");
        assert_eq!(profile_column_list(&conn).await, V10_COLUMNS);
        assert!(
            !table_present(&conn, "harness_profiles_v11").await,
            "orphan staging table left behind"
        );
        // v10 columns, read inline: `read_profile_row` projects the v11 shape,
        // which by construction does not exist after a refusal.
        let mut rows = conn
            .query(
                "SELECT cmd, headless_cmd, args FROM harness_profiles WHERE prefix = 'omp'",
                (),
            )
            .await
            .expect("query omp");
        let row = rows.next().expect("omp row survives");
        let got: (String, String, String) = (
            row.get(0).expect("cmd"),
            row.get(1).expect("headless_cmd"),
            row.get(2).expect("args"),
        );
        assert_eq!(
            (got.0.as_str(), got.1.as_str(), got.2.as_str()),
            ("omp", "omp-headless", r#"["-p"]"#),
            "rows must be byte-identical after a refusal"
        );
    }

    /// THE SURVIVOR-PROBE LOCK. Hand-built crash state: staging table populated
    /// with the FINAL argv, `harness_profiles` DROPPED, RENAME never issued,
    /// `user_version` still 10. A v10-style `column_exists("prefix")` guard
    /// reports "already v11" here and loses the table permanently; the SURVIVOR
    /// probe must instead RESUME the rename.
    ///
    /// DISCRIMINATES: any guard that probes the vanished column goes red.
    #[tokio::test]
    async fn v11_crash_between_drop_and_rename_recovers_the_table_on_replay() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_profile(&conn, "claude", "claude", "claude", r#"["-p"]"#).await;

        conn.execute_batch(DDL_V11).await.expect("stage");
        conn.execute_batch(r#"UPDATE harness_profiles_v11 SET argv = '["claude","-p"]'"#)
            .await
            .expect("argv");
        conn.execute_batch("DROP TABLE harness_profiles")
            .await
            .expect("crash point");
        assert!(!table_present(&conn, "harness_profiles").await);

        migrate(&conn).await.expect("replay must recover, not skip");

        assert!(
            table_present(&conn, "harness_profiles").await,
            "F3: harness_profiles PERMANENTLY LOST"
        );
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert_eq!(profile_column_list(&conn).await, CURRENT_PROFILE_COLUMNS);
        assert_eq!(
            read_argv(&conn, "claude").await.as_deref(),
            Some(r#"["claude","-p"]"#)
        );
    }

    /// A second full `migrate` over an already-current file is a
    /// clean no-op — no re-rebuild, no argv rewrite, no staging residue.
    #[tokio::test]
    async fn v11_migration_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_profile(&conn, "codex", "codex", "codex", r#"["exec","--json"]"#).await;

        migrate(&conn).await.expect("first migrate");
        migrate(&conn).await.expect("second migrate is a no-op");

        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert_eq!(profile_column_list(&conn).await, CURRENT_PROFILE_COLUMNS);
        assert!(!table_present(&conn, "harness_profiles_v11").await);
        assert_eq!(
            read_argv(&conn, "codex").await.as_deref(),
            Some(r#"["codex","exec","--json"]"#)
        );
    }

    /// PERMANENT LOCK. `column_exists` on a table that does not exist is
    /// `Ok(false)`, NOT `Err` — probed as `missing_table_rows=0
    /// missing_table_err=none` (`docs/evidence/D2A_V10_MECHANISM.txt` P5:
    /// `PRAGMA table_info(<missing>)` returns an EMPTY result set, no error).
    /// The guarded-ALTER replay model for v5/v6/v8/v10 all rests on this;
    /// nothing else locks it.
    #[tokio::test]
    async fn column_exists_missing_table_returns_false() {
        let conn = Connection::open_in_memory().await.expect("open");
        assert!(
            !column_exists(&conn, "no_such_table_d2a", "x")
                .await
                .expect("missing table must not error"),
        );
    }

    /// Every ruled `agent_routes` column, in `table_info` order: the nine
    /// route columns, then the deny-set reference held PER ROUTE, then the
    /// route's declared effort, then its own turn limit.
    const ROUTE_COLUMNS: &str = "agent_type,kind,profile_name,model,base_policy_ref,\
                                 upstream_command,upstream_args,upstream_env_names,updated_at,\
                                 deny_set_ref,uuid,effort,max_turns";

    /// Comma-joined column names of `table`, in `PRAGMA table_info` order.
    async fn table_column_list(conn: &Connection, table: &str) -> String {
        let rows = conn
            .query(&format!("PRAGMA table_info({table})"), ())
            .await
            .expect("table_info");
        let mut names = Vec::new();
        for row in rows {
            names.push(row.get::<String>(1).expect("name"));
        }
        names.join(",")
    }

    /// One prompt template's body by its composite PK, or `None`.
    async fn read_template(conn: &Connection, node_type: &str, action: &str) -> Option<String> {
        let mut rows = conn
            .query(
                "SELECT template FROM prompt_templates WHERE node_type = ?1 AND action = ?2",
                [
                    Value::Text(node_type.to_string()),
                    Value::Text(action.to_string()),
                ],
            )
            .await
            .expect("query template");
        rows.next().map(|r| r.get::<String>(0).expect("template"))
    }

    /// Advances a seeded v10 FILE to a real v11 file through the PRODUCTION
    /// rebuild, so the v12 step runs against the same bytes a shipped v11
    /// install holds — a hand-written v11 schema could diverge from what
    /// `collapse_profiles_to_argv` actually produces.
    async fn advance_to_v11(conn: &Connection) {
        conn.with_conn(|conn| {
            let tx = begin_migration_tx(conn)?;
            collapse_profiles_to_argv(&tx)?;
            tx.execute_batch(&stamp_sql(11)).seal()?;
            commit_migration_tx(tx)
        })
        .await
        .expect("v11 rebuild, stamped and committed");
    }

    /// THE ORACLE. A v11 file carrying pre-existing `harness_profiles` and
    /// `prompt_templates` rows migrates to the current version, and on a FRESH
    /// CONNECTION every pre-existing row is still readable AND a route written
    /// after the migration reads back column-for-column.
    ///
    /// The REOPEN is the observation: the migrating handle stays bound to what
    /// it opened and cannot tell durable state from its own in-flight view.
    #[tokio::test]
    async fn v11_file_migrates_to_v12_survivors_and_route_survive_a_reopen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_profile(&conn, "claude", "claude", "claude", r#"["-p"]"#).await;
        conn.execute(
            "INSERT INTO prompt_templates (node_type, action, template, updated_at)
             VALUES ('code.fn', 'summarize', ?1, '2020-01-01T00:00:00Z')",
            [Value::Text("⟪HYLLA_DATA⟫ pre-existing body".to_string())],
        )
        .await
        .expect("seed template");
        advance_to_v11(&conn).await;
        assert_eq!(user_version(&conn).await.expect("uv"), 11, "fixture is v11");
        drop(conn);

        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = crate::SettingsDb::open(&path)
            .await
            .expect("migrate 11 -> 12");

        // Read the survivors on the MIGRATING handle first: the route write
        // below has a foreign key into `harness_profiles`, so a migration that
        // destroyed that table would abort the write and never reach an
        // assertion placed after it.
        assert_eq!(
            read_argv(db.conn(), "claude").await.as_deref(),
            Some(r#"["claude","-p"]"#),
            "pre-existing harness_profiles row lost across the migration"
        );
        assert_eq!(
            read_template(db.conn(), "code.fn", "summarize")
                .await
                .as_deref(),
            Some("⟪HYLLA_DATA⟫ pre-existing body"),
            "pre-existing prompt_templates row lost across the migration"
        );

        let declared = crate::AgentRouteRow {
            agent_type: "enricher".to_owned(),
            kind: "claude-code".to_owned(),
            profile_name: Some("claude".to_owned()),
            model: "opus".to_owned(),
            base_policy_ref: "researcher".to_owned(),
            upstream_command: "claude".to_owned(),
            upstream_args: vec!["-p".to_owned(), "--json".to_owned()],
            // Synthetic NAMES; no column on this table can hold a value.
            upstream_env_names: vec!["SYNTHETIC_TOKEN_NAME".to_owned()],
            updated_at: time::OffsetDateTime::UNIX_EPOCH,
            deny_set_ref: None,
            effort: None,
            max_turns: None,
        };
        db.routes_set(&declared).await.expect("write route");
        drop(db);

        let reopened = crate::SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(
            user_version(reopened.conn()).await.expect("uv"),
            SCHEMA_VERSION
        );

        assert_eq!(
            read_argv(reopened.conn(), "claude").await.as_deref(),
            Some(r#"["claude","-p"]"#),
            "pre-existing harness_profiles row lost across the migration"
        );
        assert_eq!(
            read_template(reopened.conn(), "code.fn", "summarize")
                .await
                .as_deref(),
            Some("⟪HYLLA_DATA⟫ pre-existing body"),
            "pre-existing prompt_templates row lost across the migration"
        );

        let read = reopened
            .routes_get("enricher")
            .await
            .expect("read route")
            .expect("route row present after reopen");
        assert_eq!(read.agent_type, declared.agent_type);
        assert_eq!(read.kind, declared.kind);
        assert_eq!(read.profile_name, declared.profile_name);
        assert_eq!(read.model, declared.model);
        assert_eq!(read.base_policy_ref, declared.base_policy_ref);
        assert_eq!(read.upstream_command, declared.upstream_command);
        assert_eq!(read.upstream_args, declared.upstream_args);
        assert_eq!(read.upstream_env_names, declared.upstream_env_names);
        assert!(
            read.updated_at > declared.updated_at,
            "durable updated_at is the repo's stamp"
        );
    }

    /// GUARD. `agent_type` is the key: a row that omits it, and a row that
    /// declares it NULL, are both refused BY THE SCHEMA. Neither is coerced to
    /// an empty-string key, which would make an unnamed route silently
    /// resolvable.
    #[tokio::test]
    async fn agent_routes_refuses_an_absent_or_null_agent_type() {
        let db = crate::SettingsDb::open_in_memory().await.expect("open");
        // `profile_name` is a live foreign key on this driver, so the positive
        // control below needs a real referent or it would fail for a reason
        // that says nothing about the key under test.
        db.seed_default_harness_profiles()
            .await
            .expect("seed referents");
        let tail = "'k', 'claude', 'm', 'policy', 'claude', '[]', '[]', '2020-01-01T00:00:00Z'";

        let omitted = db
            .conn()
            .execute(
                &format!(
                    "INSERT INTO agent_routes (kind, profile_name, model, base_policy_ref,
                     upstream_command, upstream_args, upstream_env_names, updated_at)
                     VALUES ({tail})"
                ),
                (),
            )
            .await
            .expect_err("an absent agent_type must be refused");
        let omitted = format!("{omitted}");
        assert!(
            omitted.contains("agent_routes.agent_type"),
            "refusal must name the key column: {omitted}"
        );

        let nulled = db
            .conn()
            .execute(
                &format!(
                    "INSERT INTO agent_routes (agent_type, kind, profile_name, model,
                     base_policy_ref, upstream_command, upstream_args, upstream_env_names,
                     updated_at) VALUES (NULL, {tail})"
                ),
                (),
            )
            .await
            .expect_err("a NULL agent_type must be refused");
        let nulled = format!("{nulled}");
        assert!(
            nulled.contains("agent_routes.agent_type"),
            "refusal must name the key column: {nulled}"
        );

        // The refusals left NOTHING — in particular no row keyed to "".
        assert!(
            db.routes_list(None).await.expect("list").items.is_empty(),
            "a refused insert must leave no row, empty-keyed or otherwise"
        );

        // Positive control: the same tail with a real key DOES insert, so the
        // two refusals above are the missing key and not a malformed statement.
        db.conn()
            .execute(
                &format!(
                    "INSERT INTO agent_routes (agent_type, kind, profile_name, model,
                     base_policy_ref, upstream_command, upstream_args, upstream_env_names,
                     updated_at) VALUES ('enricher', {tail})"
                ),
                (),
            )
            .await
            .expect("a declared agent_type inserts");
        assert_eq!(db.routes_list(None).await.expect("list").items.len(), 1);
    }

    /// GUARD. The table holds EXACTLY the ruled columns. Equality is the
    /// oracle — it forbids an unruled column as strongly as it requires a ruled
    /// one — and the named FORK fields are checked separately only so the
    /// diagnostic says which one appeared.
    #[tokio::test]
    async fn agent_routes_columns_are_exactly_the_ruled_set() {
        let db = crate::SettingsDb::open_in_memory().await.expect("open");
        let columns = table_column_list(db.conn(), "agent_routes").await;
        assert_eq!(columns, ROUTE_COLUMNS);

        // A column minted to hold an unruled field is the compiled-in policy
        // the hardcode-nothing rule forbids; `credentials` additionally reintroduces the
        // secret-on-disk hazard the v10 step closed.
        let present: Vec<&str> = columns.split(',').collect();
        for forked in [
            "task_text",
            "agent_id",
            "pin_tools",
            "bind_gdd_identity",
            "extra_seed_files",
            "credentials",
            "api_auth_mode",
            "env",
        ] {
            assert!(
                !present.contains(&forked),
                "FORK-classified field {forked} minted as a column"
            );
        }
    }

    /// A stamp that writes the version and then fails, so the step commits
    /// nothing. The failure is the SECOND statement of the batch: the version
    /// write has already been issued when it fires, which is the only way to
    /// observe that the stamp rolls back WITH its step rather than ahead of it.
    /// Advances a real v11 FILE to a real v12 file through the PRODUCTION step,
    /// so the v13 rebuild runs against the bytes a shipped v12 install holds.
    async fn advance_to_v12(conn: &Connection) {
        advance(conn, 11).await.expect("v12 step");
    }

    /// `(node_type, action, updated_at)` for every row [`v12_file_conn`] seeds.
    /// MULTI-ROW with a DISTINCT timestamp each: a carry that keeps only the
    /// first row, or that re-stamps `updated_at` to now, cannot survive the
    /// byte-for-byte comparison. Row 0 is `("code.fn", "summarize")`, the pair
    /// every caller asserting on its own `body` reads back.
    const V12_SEED: [(&str, &str, &str); 3] = [
        ("code.fn", "summarize", "2020-01-01T00:00:00Z"),
        ("code.mod", "summarize", "2021-06-15T12:30:00Z"),
        ("doc.section", "enrich", "2022-11-30T23:59:59Z"),
    ];

    /// The body seeded for `V12_SEED[i]`; row 0 carries the caller's own.
    fn v12_seed_body(i: usize, body: &str) -> String {
        if i == 0 {
            body.to_owned()
        } else {
            format!("{body} :: seeded row {i}")
        }
    }

    /// A REAL file at the PRE-CHANGE version 12, carrying the [`V12_SEED`]
    /// legacy `prompt_templates` rows seeded through the FROZEN v1 shape.
    async fn v12_file_conn(dir: &tempfile::TempDir, body: &str) -> Connection {
        let conn = v10_file_conn(dir).await;
        seed_v10_profile(&conn, "claude", "claude", "claude", r#"["-p"]"#).await;
        for (i, (node_type, action, updated_at)) in V12_SEED.iter().enumerate() {
            conn.execute(
                "INSERT INTO prompt_templates (node_type, action, template, updated_at)
                 VALUES (?1, ?2, ?3, ?4)",
                [
                    Value::Text((*node_type).to_string()),
                    Value::Text((*action).to_string()),
                    Value::Text(v12_seed_body(i, body)),
                    Value::Text((*updated_at).to_string()),
                ],
            )
            .await
            .expect("seed template");
        }
        advance_to_v11(&conn).await;
        advance_to_v12(&conn).await;
        assert_eq!(user_version(&conn).await.expect("uv"), 12, "fixture is v12");
        conn
    }

    /// `(name, pk_ordinal)` for every column of `table`, in `table_info` order.
    /// `pk` is 0 for a non-key column and 1-based within the primary key.
    async fn table_key_ordinals(conn: &Connection, table: &str) -> Vec<(String, i64)> {
        let rows = conn
            .query(&format!("PRAGMA table_info({table})"), ())
            .await
            .expect("table_info");
        let mut out = Vec::new();
        for row in rows {
            out.push((
                row.get::<String>(1).expect("name"),
                row.get::<i64>(5).expect("pk"),
            ));
        }
        out
    }

    /// The column tuple of every UNIQUE index on `table` (a PK-backing index
    /// included), read from `PRAGMA index_list` / `index_info`.
    async fn unique_index_columns(conn: &Connection, table: &str) -> Vec<Vec<String>> {
        let rows = conn
            .query(&format!("PRAGMA index_list({table})"), ())
            .await
            .expect("index_list");
        let mut names = Vec::new();
        for row in rows {
            // index_list columns: (seq, name, unique, origin, partial).
            if row.get::<i64>(2).expect("unique") == 1 {
                names.push(row.get::<String>(1).expect("index name"));
            }
        }
        let mut out = Vec::new();
        for index in names {
            let mut cols = rows_of_index(conn, &index).await;
            cols.shrink_to_fit();
            out.push(cols);
        }
        out
    }

    /// The column names of one index, in key order.
    async fn rows_of_index(conn: &Connection, index: &str) -> Vec<String> {
        let rows = conn
            .query(&format!("PRAGMA index_info({index})"), ())
            .await
            .expect("index_info");
        let mut cols = Vec::new();
        for row in rows {
            cols.push(row.get::<String>(2).expect("column name"));
        }
        cols
    }

    /// One `(group, template)` pair by the FULL key, or `None`.
    async fn read_grouped_template(
        conn: &Connection,
        group: &str,
        node_type: &str,
        action: &str,
    ) -> Option<String> {
        let mut rows = conn
            .query(
                "SELECT template FROM prompt_templates \
                 WHERE prompt_group = ?1 AND node_type = ?2 AND action = ?3",
                [
                    Value::Text(group.to_string()),
                    Value::Text(node_type.to_string()),
                    Value::Text(action.to_string()),
                ],
            )
            .await
            .expect("query grouped template");
        rows.next().map(|r| r.get::<String>(0).expect("template"))
    }

    /// Every `prompt_templates` row as RAW column TEXT, in key order. Raw
    /// rather than through [`crate::SettingsDb::prompt_list`] because the typed
    /// reader parses `updated_at` into a datetime, and a byte-for-byte carry
    /// claim is about the stored bytes.
    async fn raw_prompt_rows(conn: &Connection) -> Vec<(String, String, String, String, String)> {
        let rows = conn
            .query(
                "SELECT prompt_group, node_type, action, template, updated_at \
                 FROM prompt_templates ORDER BY prompt_group, node_type, action",
                (),
            )
            .await
            .expect("raw prompt rows");
        let mut out = Vec::new();
        for row in rows {
            out.push((
                row.get::<String>(0).expect("prompt_group"),
                row.get::<String>(1).expect("node_type"),
                row.get::<String>(2).expect("action"),
                row.get::<String>(3).expect("template"),
                row.get::<String>(4).expect("updated_at"),
            ));
        }
        out
    }

    /// THE ORACLE for the carry. A v12 file's `prompt_templates` rows survive
    /// the v13 rebuild BYTE FOR BYTE, filed under the group
    /// [`crate::DEFAULT_PROFILE`] spells — read back at that exact key, so a
    /// copy writing any other group name (or none) fails here.
    #[tokio::test]
    async fn v12_prompt_rows_carry_onto_the_default_group_byte_for_byte() {
        let dir = tempfile::tempdir().expect("tempdir");
        let body = "⟪HYLLA_DATA⟫ pre-existing body";
        let conn = v12_file_conn(&dir, body).await;
        drop(conn);

        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = crate::SettingsDb::open(&path)
            .await
            .expect("migrate 12 -> 13");
        assert_eq!(
            user_version(db.conn()).await.expect("uv"),
            SCHEMA_VERSION,
            "the step must complete, not stall"
        );

        assert_eq!(
            read_grouped_template(
                db.conn(),
                crate::DEFAULT_PROFILE.as_str(),
                "code.fn",
                "summarize"
            )
            .await
            .as_deref(),
            Some(body),
            "the surviving row must be readable at the DEFAULT_PROFILE group, body unchanged"
        );

        // EVERY seeded row, as stored bytes. A carry restricted to the first
        // row, one that drops a row, one that writes a stray row, and one that
        // re-stamps `updated_at` each fail here; a single-row fixture reading
        // the template alone caught none of them.
        let expected: Vec<(String, String, String, String, String)> = V12_SEED
            .iter()
            .enumerate()
            .map(|(i, (node_type, action, updated_at))| {
                (
                    crate::DEFAULT_PROFILE.as_str().to_owned(),
                    (*node_type).to_owned(),
                    (*action).to_owned(),
                    v12_seed_body(i, body),
                    (*updated_at).to_owned(),
                )
            })
            .collect();
        let mut expected_sorted = expected;
        expected_sorted.sort();
        assert_eq!(
            raw_prompt_rows(db.conn()).await,
            expected_sorted,
            "every seeded row must survive byte for byte — body AND updated_at — \
             on the DEFAULT_PROFILE group, with nothing added or lost"
        );

        let all = db.prompt_list(None, None).await.expect("list");
        assert_eq!(all.items.len(), V12_SEED.len());
    }

    /// THE ORACLE for the key. Read from the LIVE MIGRATED CONNECTION via
    /// PRAGMA — never from the DDL string, which a rebuild could diverge from —
    /// the primary key is `(prompt_group, node_type, action)` in that order, and
    /// NO unique index spans `(node_type, action)`. The behavioural half is the
    /// point of the axis: two rows differing only in group both persist.
    #[tokio::test]
    async fn v13_key_is_the_group_triple_and_no_narrow_unique_survives() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v12_file_conn(&dir, "body").await;
        migrate(&conn).await.expect("migrate 12 -> 13");

        let ordinals = table_key_ordinals(&conn, "prompt_templates").await;
        assert_eq!(
            ordinals,
            vec![
                ("prompt_group".to_owned(), 1),
                ("node_type".to_owned(), 2),
                ("action".to_owned(), 3),
                ("template".to_owned(), 0),
                ("updated_at".to_owned(), 0),
                ("uuid".to_owned(), 0),
            ],
            "the live table's PK must be the full triple, in key order"
        );

        for cols in unique_index_columns(&conn, "prompt_templates").await {
            assert_ne!(
                cols,
                vec!["node_type".to_owned(), "action".to_owned()],
                "a UNIQUE(node_type, action) would collapse two groups into one row"
            );
        }

        conn.execute(
            "INSERT INTO prompt_templates (prompt_group, node_type, action, template, updated_at)
             VALUES ('math-books', 'code.fn', 'summarize', 'math body', '2020-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("a second group's row must be insertable");
        assert_eq!(
            read_grouped_template(
                &conn,
                crate::DEFAULT_PROFILE.as_str(),
                "code.fn",
                "summarize"
            )
            .await
            .as_deref(),
            Some("body")
        );
        assert_eq!(
            read_grouped_template(&conn, "math-books", "code.fn", "summarize")
                .await
                .as_deref(),
            Some("math body")
        );
    }

    /// THE ORACLE for the absence of an SQL default. Every production write
    /// BINDS `prompt_group`, so a `DEFAULT` added to the DDL would be invisible
    /// to every other assertion here while silently reinstating the compiled
    /// default group a user-named group set forbids. A raw insert that OMITS the column is the
    /// only shape that can see it, and it must be REFUSED.
    #[tokio::test]
    async fn a_raw_insert_omitting_the_group_column_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v12_file_conn(&dir, "body").await;
        migrate(&conn).await.expect("migrate 12 -> 13");

        let err = conn
            .execute(
                "INSERT INTO prompt_templates (node_type, action, template, updated_at)
                 VALUES ('code.fn', 'ungrouped', 'body', '2020-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect_err(
                "an omitted prompt_group must fail — a DEFAULT here is the silent \
                 default-group behaviour, which is ruled out",
            );
        assert!(
            err.to_string().contains("prompt_group"),
            "the refusal must name the column, got: {err}"
        );

        // CONTROL: the same insert WITH the group bound succeeds, so the
        // refusal above is the missing column and not a broken table.
        conn.execute(
            "INSERT INTO prompt_templates (prompt_group, node_type, action, template, updated_at)
             VALUES (?1, 'code.fn', 'ungrouped', 'body', '2020-01-01T00:00:00Z')",
            [Value::Text(crate::DEFAULT_PROFILE.as_str().to_string())],
        )
        .await
        .expect("the same row WITH a bound group must insert");
    }

    /// A file that reaches this step with NO `prompt_templates` at all — a real
    /// shape, since fixtures may build only `settings` — materializes the table
    /// and resumes. Hard-failing would refuse a db with nothing to lose.
    #[tokio::test]
    async fn v12_file_without_the_source_table_materializes_and_resumes() {
        let conn = Connection::open_in_memory().await.expect("open");
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, \
             value TEXT NOT NULL CHECK (json_valid(value)), updated_at TEXT NOT NULL); \
             PRAGMA user_version = 12",
        )
        .await
        .expect("settings-only fixture");

        migrate(&conn)
            .await
            .expect("an absent source table is nothing to carry, not a failure");

        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert!(table_present(&conn, "prompt_templates").await);
        assert!(!table_present(&conn, "prompt_templates_v13").await);
        assert_eq!(
            table_key_ordinals(&conn, "prompt_templates").await[0],
            ("prompt_group".to_owned(), 1)
        );
    }

    /// A crash between the DROP and the RENAME leaves only the staging table;
    /// the replay must RESUME the rename, never read the absent source as
    /// "already done" and lose the table forever (the v11 lesson).
    #[tokio::test]
    async fn v13_crash_between_drop_and_rename_recovers_the_table_on_replay() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v12_file_conn(&dir, "carried body").await;

        conn.execute_batch(DDL_V13).await.expect("stage");
        conn.execute(
            "INSERT INTO prompt_templates_v13 \
             (prompt_group, node_type, action, template, updated_at) \
             SELECT ?1, node_type, action, template, updated_at FROM prompt_templates",
            [Value::Text(crate::DEFAULT_PROFILE.as_str().to_string())],
        )
        .await
        .expect("carry");
        conn.execute_batch("DROP TABLE prompt_templates")
            .await
            .expect("crash point");
        assert!(!table_present(&conn, "prompt_templates").await);

        migrate(&conn).await.expect("replay must recover, not skip");

        assert!(
            table_present(&conn, "prompt_templates").await,
            "prompt_templates PERMANENTLY LOST"
        );
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert_eq!(
            read_grouped_template(
                &conn,
                crate::DEFAULT_PROFILE.as_str(),
                "code.fn",
                "summarize"
            )
            .await
            .as_deref(),
            Some("carried body")
        );
    }

    /// A second full `migrate` over an already-current file is a clean no-op —
    /// no re-rebuild, no duplicated row, no staging residue.
    #[tokio::test]
    async fn v13_migration_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v12_file_conn(&dir, "carried body").await;

        migrate(&conn).await.expect("first migrate");
        migrate(&conn).await.expect("second migrate is a no-op");

        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert!(!table_present(&conn, "prompt_templates_v13").await);
        assert_eq!(
            read_grouped_template(
                &conn,
                crate::DEFAULT_PROFILE.as_str(),
                "code.fn",
                "summarize"
            )
            .await
            .as_deref(),
            Some("carried body")
        );
    }

    /// Advances a real v12 FILE through the PRODUCTION v13 and v14 steps, so the
    /// v15 step runs against the bytes a shipped v14 install holds rather than
    /// against a hand-built table.
    async fn advance_to_v14(conn: &Connection) {
        for from in [12, 13] {
            advance(conn, from).await.expect("step");
        }
    }

    /// A REAL file at the PRE-CHANGE version 14, carrying the [`V12_SEED`] rows
    /// already regrouped by the v13 rebuild.
    async fn v14_file_conn(dir: &tempfile::TempDir, body: &str) -> Connection {
        let conn = v12_file_conn(dir, body).await;
        advance_to_v14(&conn).await;
        assert_eq!(user_version(&conn).await.expect("uv"), 14, "fixture is v14");
        conn
    }

    /// THE ORACLE for the step. A real on-disk v14 file migrates up and the
    /// group registry EXISTS with its declared shape, read from the LIVE
    /// MIGRATED CONNECTION via PRAGMA — never from [`DDL_V15`], which the
    /// applied table could diverge from.
    #[tokio::test]
    async fn v15_registry_table_exists_with_its_declared_shape() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v14_file_conn(&dir, "carried body").await;
        drop(conn);

        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = crate::SettingsDb::open(&path)
            .await
            .expect("migrate 14 -> 15");
        assert_eq!(
            user_version(db.conn()).await.expect("uv"),
            SCHEMA_VERSION,
            "the step must complete, not stall"
        );

        assert!(
            table_present(db.conn(), "prompt_groups").await,
            "a version stamp without the registry table is a db that claims a \
             capability it does not have"
        );
        assert_eq!(
            table_key_ordinals(db.conn(), "prompt_groups").await,
            vec![
                ("name".to_owned(), 1),
                ("updated_at".to_owned(), 0),
                ("uuid".to_owned(), 0),
                ("description".to_owned(), 0)
            ],
            "the live table must key on the group NAME alone"
        );
    }

    /// A second full `migrate` over an already-current file is a clean no-op,
    /// and every carried `prompt_templates` row still reads back BYTE FOR BYTE:
    /// this step only adds a table, so a step that touches the template rows
    /// fails here.
    #[tokio::test]
    async fn v15_replays_cleanly_and_leaves_the_carried_template_rows_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let body = "⟪HYLLA_DATA⟫ pre-existing body";
        let conn = v14_file_conn(&dir, body).await;
        let before = raw_prompt_rows(&conn).await;
        assert_eq!(before.len(), V12_SEED.len(), "fixture carries every row");

        migrate(&conn).await.expect("first migrate");
        migrate(&conn).await.expect("replay from the applied state");

        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert!(table_present(&conn, "prompt_groups").await);
        assert_eq!(
            raw_prompt_rows(&conn).await,
            before,
            "every template row — group, key, body AND updated_at — must be \
             untouched by a step that only adds a table"
        );
    }

    /// Advances a real v14 FILE through the PRODUCTION v15 step, so the v16
    /// step runs against the bytes a shipped v15 install holds.
    async fn advance_to_v15(conn: &Connection) {
        advance(conn, 14).await.expect("v15 step");
    }

    /// The `agent_routes` row every v16 fixture carries. A route that predates
    /// the column is the ONLY row shape that can witness absence surviving the
    /// step, so the fixture is worthless without one.
    const V15_ROUTE: (&str, &str) = ("cascade.builder", "opus");

    /// A REAL file at the PRE-CHANGE version 15, carrying one `agent_routes`
    /// row declared through the FROZEN v12 nine-column shape.
    async fn v15_file_conn(dir: &tempfile::TempDir) -> Connection {
        let conn = v14_file_conn(dir, "carried body").await;
        advance_to_v15(&conn).await;
        conn.execute(
            "INSERT INTO agent_routes (agent_type, kind, profile_name, model, base_policy_ref, \
             upstream_command, upstream_args, upstream_env_names, updated_at) \
             VALUES (?1, 'builder', 'claude', ?2, 'policies/builder.json', 'claude', '[\"-p\"]', \
             '[]', '2020-01-01T00:00:00Z')",
            [
                Value::Text(V15_ROUTE.0.to_string()),
                Value::Text(V15_ROUTE.1.to_string()),
            ],
        )
        .await
        .expect("seed v15 route");
        assert_eq!(user_version(&conn).await.expect("uv"), 15, "fixture is v15");
        conn
    }

    /// `(model, deny_set_ref)` for the carried route, or `None` if the row is
    /// gone. Reads the VALUE, so a step that assigned one fails here.
    async fn carried_route(conn: &Connection) -> Option<(String, Option<String>)> {
        let mut rows = conn
            .query(
                "SELECT model, deny_set_ref FROM agent_routes WHERE agent_type = ?1",
                [Value::Text(V15_ROUTE.0.to_string())],
            )
            .await
            .expect("query route");
        rows.next().map(|r| {
            (
                r.get::<String>(0).expect("model"),
                r.get::<Option<String>>(1).expect("deny_set_ref"),
            )
        })
    }

    /// THE ORACLE for the step. A real on-disk v15 file carrying a route opens
    /// at the new version with that route still readable and its deny-set
    /// reference reading NULL — ABSENCE, the state a route that declared no
    /// deny set must be in. A value here is Hylla handing back a tool policy
    /// nobody declared, which is the compiled constant surviving under a new
    /// name.
    ///
    /// COVERAGE LIMIT: the v15 -> v16 step over a staged file only. It says
    /// nothing about fresh-file creation, and nothing about whether any
    /// consumer reads the column.
    #[tokio::test]
    async fn v16_carries_the_route_and_its_deny_set_reference_reads_null() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v15_file_conn(&dir).await;
        drop(conn);

        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = crate::SettingsDb::open(&path)
            .await
            .expect("migrate 15 -> 16");
        assert_eq!(
            user_version(db.conn()).await.expect("uv"),
            SCHEMA_VERSION,
            "the step must complete, not stall"
        );

        assert_eq!(
            carried_route(db.conn()).await,
            Some((V15_ROUTE.1.to_owned(), None)),
            "the pre-column route must survive with its deny-set reference \
             ABSENT, never defaulted"
        );
    }

    /// The guard the non-idempotent `ALTER ADD COLUMN` owes: replaying the step
    /// against an already-migrated file re-enters cleanly instead of raising
    /// "duplicate column".
    #[tokio::test]
    async fn v16_replays_cleanly_against_an_already_migrated_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v15_file_conn(&dir).await;

        migrate(&conn).await.expect("first migrate");
        migrate(&conn).await.expect("replay from the applied state");

        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert_eq!(
            carried_route(&conn).await,
            Some((V15_ROUTE.1.to_owned(), None))
        );
    }

    /// A REAL file at the PRE-CHANGE version 18 carrying one event row written
    /// through the FROZEN v3 shape, which has no `caused_by` column.
    async fn v18_file_with_legacy_event(dir: &tempfile::TempDir) -> Connection {
        let conn = Connection::open(dir.path().join("settings.db"))
            .await
            .expect("open");
        conn.execute_batch(DDL_V3).await.expect("v3 ddl");
        conn.execute_batch(DDL_V18).await.expect("v18 ddl");
        conn.execute(
            "INSERT INTO workflow_events (id, ts_ms, scope, run_id, workflow, step_key, name, \
             payload) VALUES ('legacy', 1, 'run', 'r', 'wf', NULL, 'run_started', '{}')",
            (),
        )
        .await
        .expect("seed legacy event");
        conn.execute_batch(&stamp_sql(18)).await.expect("stamp 18");
        conn
    }

    /// THE ORACLE for the v19 step: a pre-column event survives, reads back
    /// with NO recorded cause, and the causal index exists on the live file.
    #[tokio::test]
    async fn v19_legacy_event_reads_with_no_cause_and_the_index_exists() {
        let dir = tempfile::tempdir().expect("tempdir");
        drop(v18_file_with_legacy_event(&dir).await);

        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = crate::SettingsDb::open(&path)
            .await
            .expect("migrate 18 -> 19");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);

        let log = db.events_after(None, None, None).await.expect("replay");
        let rows: Vec<_> = log
            .items
            .iter()
            .map(|e| (e.id.as_str(), e.caused_by.clone()))
            .collect();
        assert_eq!(rows, [("legacy", None)]);

        let mut idx = db
            .conn()
            .query(
                "SELECT name FROM sqlite_master WHERE type='index' AND name=?1",
                ["idx_workflow_events_caused_by"],
            )
            .await
            .expect("query index");
        assert!(idx.next().is_some(), "index missing");
    }

    /// The non-idempotent `ALTER ADD COLUMN` re-enters cleanly on replay.
    #[tokio::test]
    async fn v19_replays_cleanly_against_an_already_migrated_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v18_file_with_legacy_event(&dir).await;
        migrate(&conn).await.expect("first migrate");
        run_step(&conn, 18).await.expect("replayed v19 step");
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
    }

    /// THE ORACLE for the v22 step: a registration written before the step
    /// survives it as a one-candidate declaration with NO invented hint, the
    /// rule table exists, and the step replays cleanly.
    #[tokio::test]
    async fn v22_carries_a_legacy_registration_without_inventing_a_hint() {
        let db = crate::SettingsDb::memory_before_command_step()
            .await
            .expect("open");
        db.lsp_set(&crate::LspServer {
            language: "rust".into(),
            command: "ra-fork".into(),
            args: vec!["-v".into()],
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("set");
        db.conn()
            .execute_batch(
                "ALTER TABLE lsp_servers DROP COLUMN install_hint; \
                 ALTER TABLE lsp_servers DROP COLUMN fallbacks; \
                 DROP TABLE unit_kind_rules; \
                 PRAGMA user_version = 21",
            )
            .await
            .expect("rewind to a v21 shape");

        migrate(db.conn()).await.expect("migrate 21 -> 22");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        assert!(table_present(db.conn(), "unit_kind_rules").await);
        let decl = db.lsp_declaration("rust").await.expect("decl");
        assert_eq!(
            decl.candidates(),
            [crate::LspCandidate::new("ra-fork", vec!["-v".into()])]
        );

        run_step(db.conn(), 21).await.expect("replayed v22 step");
    }

    /// THE ORACLE for the v25 step: a row still holding the prior shipped
    /// `typescript-language-server` default moves to `tsc --lsp --stdio`, a row
    /// edited in any one column keeps the user's bytes, and a replay changes
    /// nothing further.
    #[tokio::test]
    async fn v25_moves_unedited_typescript_defaults_and_keeps_edits() {
        let db = crate::SettingsDb::memory_before_command_step()
            .await
            .expect("open");
        let prior = |language: &str, hint: &str| {
            format!(
                "INSERT INTO lsp_servers \
                 (language, command, args, root_markers, install_hint, fallbacks, updated_at) \
                 VALUES ('{language}', 'typescript-language-server', '[\"--stdio\"]', NULL, \
                 '{hint}', '[]', 'then');"
            )
        };
        let shipped = "npm install -g typescript-language-server typescript";
        db.conn()
            .execute_batch(&format!(
                "{}{}{}PRAGMA user_version = 24",
                prior("typescript", shipped),
                prior("javascript", shipped),
                prior("tsx", "pnpm add -g typescript-language-server"),
            ))
            .await
            .expect("stage a v24 file holding the prior defaults");

        migrate(db.conn()).await.expect("migrate 24 -> 25");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let tsc = [crate::LspCandidate {
            install_hint: Some("npm install -g typescript@7".into()),
            ..crate::LspCandidate::new("tsc", vec!["--lsp".into(), "--stdio".into()])
        }];
        for language in ["typescript", "javascript"] {
            let decl = db.lsp_declaration(language).await.expect("decl");
            assert_eq!(decl.candidates(), tsc, "{language}");
        }
        let edited = [crate::LspCandidate {
            install_hint: Some("pnpm add -g typescript-language-server".into()),
            ..crate::LspCandidate::new("typescript-language-server", vec!["--stdio".into()])
        }];
        assert_eq!(
            db.lsp_declaration("tsx").await.expect("tsx").candidates(),
            edited,
            "a user-edited row was overwritten"
        );

        run_step(db.conn(), 24).await.expect("replayed v25 step");
        assert_eq!(
            db.lsp_declaration("tsx").await.expect("tsx").candidates(),
            edited
        );
    }

    /// THE ORACLE for the v28 step, and the whole reason it exists: an EXISTING
    /// settings.db — not a fresh seed — ends up with the markers.
    ///
    /// Three rows stage the three cases. Unspecified (NULL) is filled. A user's
    /// explicit "no layout" (`'[]'`) survives, which is the clause that keeps
    /// the fill from overruling a declaration. A swapped command survives, NULL
    /// or not. The replay then changes nothing further.
    #[tokio::test]
    async fn v28_fills_unspecified_clangd_and_gopls_layouts_only() {
        let db = crate::SettingsDb::open_in_memory().await.expect("open");
        let row = |language: &str, command: &str, markers: &str| {
            format!(
                "INSERT INTO lsp_servers \
                 (language, command, args, root_markers, install_hint, fallbacks, updated_at) \
                 VALUES ('{language}', '{command}', '[]', {markers}, 'hint', '[]', 'then');"
            )
        };
        db.conn()
            .execute_batch(&format!(
                "{}{}{}PRAGMA user_version = 27",
                row("c", "clangd", "NULL"),
                row("cpp", "clangd", "'[]'"),
                row("go", "my-gopls-fork", "NULL"),
            ))
            .await
            .expect("stage a v27 file holding the prior marker-less rows");

        // One step, not the whole run: a later step retires the shipped C and
        // C++ rows this one fills.
        advance(db.conn(), 27).await.expect("v28 step");
        assert_eq!(user_version(db.conn()).await.expect("uv"), 28);
        assert_eq!(
            db.lsp_declaration("c").await.expect("c").root_markers(),
            Some(
                [
                    "compile_commands.json".to_owned(),
                    "build/compile_commands.json".to_owned(),
                    "compile_flags.txt".to_owned(),
                ]
                .as_slice()
            ),
            "an existing install never received the markers"
        );
        let untouched: Option<&[String]> = Some(&[]);
        assert_eq!(
            db.lsp_declaration("cpp").await.expect("cpp").root_markers(),
            untouched,
            "an explicit `no layout` declaration was overruled"
        );
        assert_eq!(
            db.lsp_declaration("go").await.expect("go").root_markers(),
            None,
            "a swapped server was given another server's layout"
        );

        run_step(db.conn(), 27).await.expect("replayed v28 step");
        assert_eq!(
            db.lsp_declaration("cpp").await.expect("cpp").root_markers(),
            untouched
        );
    }

    fn poisoned_stamp(version: i64) -> String {
        format!(
            "PRAGMA user_version = {version};\n\
             INSERT INTO no_such_table_the_poisoned_stamp_names (id) VALUES (1);"
        )
    }

    /// THE ORACLE. A step whose DDL succeeds and whose stamp then fails leaves
    /// a REOPENED file with NEITHER the step's table NOR the new version —
    /// `PRAGMA user_version` is a page-one write and rolls back with the step.
    ///
    /// The REOPEN is the observation: the failing handle cannot tell durable
    /// state from its own rolled-back view. The CONTROL re-runs the identical
    /// step on that same file with the real stamp and gets BOTH, so a fixture
    /// that could never have migrated cannot pass this.
    #[tokio::test]
    async fn a_failing_stamp_leaves_neither_the_step_ddl_nor_the_new_version() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.db");
        let conn = v10_file_conn(&dir).await;
        seed_v10_profile(&conn, "claude", "claude", "claude", r#"["-p"]"#).await;
        advance_to_v11(&conn).await;

        let err = migrate_with_stamp(&conn, poisoned_stamp)
            .await
            .expect_err("the poisoned stamp must fail the step");
        assert!(
            matches!(err, SettingsError::Backend(_)),
            "expected the driver error from the poisoned batch, got {err:?}"
        );
        drop(conn);

        let after = Connection::open(&path).await.expect("reopen");
        assert_eq!(
            user_version(&after).await.expect("uv"),
            11,
            "the version stamp survived a step that did not commit"
        );
        assert!(
            !table_present(&after, "agent_routes").await,
            "the step's DDL survived a step that did not commit"
        );

        migrate_with_stamp(&after, stamp_sql)
            .await
            .expect("control: the same step with the real stamp");
        drop(after);
        let control = Connection::open(&path).await.expect("reopen 2");
        assert_eq!(
            user_version(&control).await.expect("uv control"),
            SCHEMA_VERSION,
            "control must reach the current version"
        );
        assert!(
            table_present(&control, "agent_routes").await,
            "control must carry the step's table"
        );
    }

    /// THE LOCK IS TAKEN AT `BEGIN`, and it takes TWO connections to see it: A
    /// opens through [`begin_migration_tx`] and executes NOTHING inside the
    /// transaction, so a refusal on B can only come from the begin itself.
    /// The control — the identical write with no transaction open on A — is the
    /// same observation run once more, and is what separates a held lock from a
    /// fixture in which B could never write at all.
    #[tokio::test]
    async fn migration_helper_holds_the_write_lock_from_begin() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.db");
        let conn_a = Connection::open(&path).await.expect("open a");
        conn_a
            .execute_batch("CREATE TABLE lock_probe (id INTEGER PRIMARY KEY)")
            .await
            .expect("probe table");

        // A SECOND connection to the same FILE: a reentry on A's own connection
        // sees no lock, so `:memory:` or a single connection cannot observe this.
        let conn_b = rusqlite::Connection::open(&path).expect("open b");
        // Refuse, never spin — a busy timeout would turn the refusal into a hang
        // and the oracle into a wall-clock race.
        conn_b
            .busy_timeout(std::time::Duration::ZERO)
            .expect("busy_timeout");

        // A's transaction lives inside A's turn, so B writes from inside it.
        let conn_b = conn_a
            .with_conn(move |conn_a| {
                let tx = begin_migration_tx(conn_a)?;
                let refused = conn_b
                    .execute("INSERT INTO lock_probe (id) VALUES (1)", ())
                    .expect_err("B must be refused while A holds the write lock");
                // The TYPED busy/locked family, never a message substring: any
                // other driver error would mean the write failed for an
                // unrelated reason.
                let refused = crate::db::Error::from(refused);
                assert!(
                    crate::retry::is_retryable_lock(&refused),
                    "refusal is outside the busy/locked family: {refused}"
                );
                tx.rollback().seal()?;
                Ok::<_, SettingsError>(conn_b)
            })
            .await
            .expect("A begins and rolls back");

        conn_b
            .execute("INSERT INTO lock_probe (id) VALUES (1)", ())
            .expect("control write must succeed once A holds no transaction");
    }

    /// A v11 file on disk, plus a SECOND connection holding SHARED on it
    /// through a read transaction it has not ended.
    ///
    /// SHARED, never a write lock: `BEGIN IMMEDIATE` takes RESERVED, which
    /// coexists with readers, so a refusal on this fixture can only come from
    /// the COMMIT's EXCLUSIVE upgrade. The reader's connection is handed back
    /// because dropping it ends the read and releases the very lock the fixture
    /// exists to hold.
    async fn v11_file_under_a_held_reader(
        dir: &tempfile::TempDir,
    ) -> (Connection, rusqlite::Connection) {
        let conn_a = v10_file_conn(dir).await;
        seed_v10_profile(&conn_a, "claude", "claude", "claude", r#"["-p"]"#).await;
        advance_to_v11(&conn_a).await;

        let reader = rusqlite::Connection::open(dir.path().join("settings.db")).expect("open b");
        // A deferred transaction takes SHARED at its first read and keeps it
        // until the transaction ends.
        reader.execute_batch("BEGIN").expect("open the read");
        let tables: i64 = reader
            .query_row("SELECT count(name) FROM sqlite_master", (), |row| {
                row.get(0)
            })
            .expect("read inside the transaction");
        assert!(tables > 0, "the read touched the file, so SHARED is held");
        (conn_a, reader)
    }

    mod real_wait {
        use super::*;

        /// THE ORACLE. A step's COMMIT is a contended acquisition, and it exhausts
        /// the SHARED budget as the typed [`SettingsError::LockRetryExhausted`]
        /// rather than handing the busy file up as [`SettingsError::Backend`] — the
        /// variant reserved for server faults, which no caller above can tell from
        /// a corrupt database.
        ///
        /// A READER is the contender, and only a reader can be: under the rollback
        /// journal a file not yet in WAL migrates in, a step holds RESERVED from
        /// its `BEGIN`, and the
        /// EXCLUSIVE upgrade the commit needs is refused while any other connection
        /// holds SHARED.
        ///
        /// CONTROL: the same fixture with the reader's transaction ended migrates,
        /// and a REOPENED connection carries both the step's table and the new
        /// version — so the refusal above is the reader, and a fixture that could
        /// never have migrated cannot pass. A commit that meets a reader and lands
        /// once it leaves is `retry`'s own test:
        /// `a_commit_refused_by_a_reader_lands_once_the_reader_leaves`.
        #[tokio::test]
        async fn a_step_commit_exhausts_the_shared_budget_under_a_held_reader() {
            let dir = tempfile::tempdir().expect("tempdir");
            let (conn_a, _reader) = v11_file_under_a_held_reader(&dir).await;

            let outcome = tokio::time::timeout(std::time::Duration::from_secs(5), migrate(&conn_a))
                .await
                .expect("the contended step must not hang");

            match outcome {
                Err(SettingsError::LockRetryExhausted {
                    attempts,
                    primary_code,
                }) => {
                    assert_eq!(attempts, retry::LOCK_RETRY_MAX_ATTEMPTS);
                    assert!(
                        matches!(primary_code, 5 | 6),
                        "exhaustion must report the busy/locked family, got {primary_code}"
                    );
                }
                Err(other) => panic!("expected LockRetryExhausted, got {other:?}"),
                Ok(()) => {
                    panic!("expected LockRetryExhausted, got a migration under a held reader")
                }
            }

            let control = tempfile::tempdir().expect("tempdir control");
            let path = control.path().join("settings.db");
            let (conn_a, reader) = v11_file_under_a_held_reader(&control).await;
            reader.execute_batch("ROLLBACK").expect("end the read");
            migrate(&conn_a)
                .await
                .expect("with the reader gone the step commits");
            drop(conn_a);

            let after = Connection::open(&path).await.expect("reopen");
            assert_eq!(
                user_version(&after).await.expect("uv"),
                SCHEMA_VERSION,
                "the control's commit must have landed the version stamp"
            );
            assert!(
                table_present(&after, "agent_routes").await,
                "the control's commit must have landed the step's DDL"
            );
        }
    }

    /// GUARD, may only say NO. EVERY transaction opened in this file is inside
    /// the one helper, so the lock mode is a file invariant rather than a habit
    /// at one call site. The needles are split across `concat!` so this
    /// assertion's own source can never satisfy the property it checks.
    ///
    /// TWO SPELLINGS, because an opener is not only a method call: SQL TEXT
    /// opens one too, and `execute_batch` runs its text as written, so a
    /// keyword inside a DDL const is a real `DEFERRED` transaction no
    /// method-name needle sees. The keyword scan therefore ranges over the
    /// whole production region, and its EXCLUSION of the test module is itself
    /// asserted — a scan that silently stopped matching would pass both halves
    /// vacuously.
    #[test]
    fn every_transaction_opener_in_this_file_is_inside_the_helper() {
        const SRC: &str = include_str!("migrate.rs");
        const HELPER: &str = "pub(crate) fn begin_migration_tx";

        let lines: Vec<&str> = SRC.lines().collect();
        let start = lines
            .iter()
            .position(|line| line.starts_with(HELPER))
            .expect("helper declaration must exist at column 0");
        let end = start
            + 1
            + lines[start + 1..]
                .iter()
                .position(|line| *line == "}")
                .expect("helper body must close at column 0");

        let openers = [
            concat!("transaction_with", "_behavior"),
            concat!(".transaction", "("),
            concat!("unchecked_", "transaction"),
            concat!("new_", "unchecked"),
            concat!("begin_with", "_lock_retry"),
        ];
        let mut hits = 0_usize;
        for (index, line) in lines.iter().enumerate() {
            if !openers.iter().any(|needle| line.contains(needle)) {
                continue;
            }
            hits += 1;
            assert!(
                (start..=end).contains(&index),
                "migrate.rs:{} opens a transaction outside the helper: {}",
                index + 1,
                line.trim()
            );
        }
        // Positive control on the instrument itself: a scan matching NOTHING
        // would satisfy the loop above vacuously.
        assert!(hits > 0, "no opener matched; the needles no longer bind");

        // The SQL-TEXT spelling. Production region only: the test module below
        // deliberately opens one by string to prove another helper's read-back
        // fires, and that line is this scan's positive control.
        let cfg_test = lines
            .iter()
            .position(|line| line.trim_start().starts_with(concat!("#[cfg(", "test)]")))
            .expect("the test module must exist");
        let keyword = concat!("beg", "in");
        let word = |c: char| c.is_alphanumeric() || c == '_';
        // Whole-word and case-insensitive: the SQL keyword in any casing is a
        // hit, while `begin_migration_tx` and friends are identifiers, not
        // openers. `//` lines are prose about the keyword, never SQL. A trigger
        // body opens with the same keyword and cannot hold a transaction
        // statement, so the FIRST whole-word hit after a `CREATE TRIGGER` on the
        // same line is its body; any further hit on that line still counts.
        let trigger = concat!("create ", "trigger");
        let keyword_lines = |from: usize, to: usize| -> Vec<usize> {
            let mut found = Vec::new();
            for (index, line) in lines[from..to].iter().enumerate() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                let lower = line.to_lowercase();
                let mut trigger_at = lower.find(trigger);
                let mut at = 0;
                while let Some(found_at) = lower[at..].find(keyword) {
                    let start = at + found_at;
                    let end = start + keyword.len();
                    if !lower[..start].chars().next_back().is_some_and(word)
                        && !lower[end..].chars().next().is_some_and(word)
                    {
                        if trigger_at.is_some_and(|t| t < start) {
                            trigger_at = None;
                            at = end;
                            continue;
                        }
                        found.push(from + index + 1);
                        break;
                    }
                    at = end;
                }
            }
            found
        };

        let in_production = keyword_lines(0, cfg_test);
        assert!(
            in_production.is_empty(),
            "migrate.rs opens a transaction as SQL text at line(s) {in_production:?}"
        );

        // POSITIVE CONTROL ON THE EXCLUSION, pinned to the exact line rather
        // than to "some hit exists": if that statement moves to the helper or
        // is reworded, this scan has no proof it still binds and must be
        // re-pointed rather than left green.
        let control = lines
            .iter()
            .position(|line| {
                line.trim()
                    == concat!(
                        "conn.execute",
                        "_batch(\"BE",
                        "GIN\").expect(\"be",
                        "gin\");"
                    )
            })
            .expect("the test module's bare SQL opener must exist as the control");
        assert!(
            control > cfg_test,
            "the control must sit in the excluded region"
        );
        assert!(
            keyword_lines(cfg_test, lines.len()).contains(&(control + 1)),
            "the keyword scan no longer matches its own control at line {}",
            control + 1
        );
    }

    /// Every row of every table carries a well-formed v4 uuid, unique across
    /// the whole file. Ranges over `sqlite_master` rather than a list, so a
    /// table added later without a uuid fails here by name. Returns the rows
    /// checked so a caller can refuse a vacuous pass.
    async fn assert_every_row_has_a_unique_uuid(conn: &Connection) -> usize {
        let mut tables = Vec::new();
        let rows = conn
            .query(
                r"SELECT name FROM sqlite_master
                  WHERE type = 'table' AND name NOT LIKE 'sqlite\_%' ESCAPE '\'
                  ORDER BY name",
                (),
            )
            .await
            .expect("table inventory");
        for row in rows {
            tables.push(row.get::<String>(0).expect("table name"));
        }
        for expected in V31_UUID_TABLES {
            assert!(
                tables.iter().any(|t| t == expected),
                "{expected} missing from the inventory: {tables:?}"
            );
        }
        let mut seen = BTreeSet::new();
        for table in &tables {
            assert!(
                column_exists(conn, table, "uuid").await.expect("probe"),
                "{table} has no uuid column"
            );
            let rows = conn
                .query(&format!("SELECT uuid FROM {table}"), ())
                .await
                .expect("read uuids");
            for row in rows {
                let uuid = row
                    .get::<Option<String>>(0)
                    .expect("uuid cell")
                    .unwrap_or_else(|| panic!("{table} holds a row with no uuid"));
                let b = uuid.as_bytes();
                assert!(
                    b.len() == 36
                        && [8, 13, 18, 23].iter().all(|&i| b[i] == b'-')
                        && b[14] == b'4'
                        && matches!(b[19], b'8' | b'9' | b'a' | b'b'),
                    "{table}: malformed uuid {uuid}"
                );
                assert!(seen.insert(uuid.clone()), "{table}: duplicate uuid {uuid}");
            }
        }
        seen.len()
    }

    /// One row's uuid, by a key predicate the caller spells.
    async fn uuid_where(conn: &Connection, table: &str, predicate: &str) -> Option<String> {
        let mut rows = conn
            .query(&format!("SELECT uuid FROM {table} WHERE {predicate}"), ())
            .await
            .expect("read uuid");
        rows.next()
            .and_then(|row| row.get::<Option<String>>(0).expect("uuid cell"))
    }

    /// THE ORACLE for the v31 step on an OLD file: a real v9 file holding a
    /// row in every table it has migrates to a uuid on every row, and a
    /// replayed step leaves those uuids exactly as they were.
    #[tokio::test]
    async fn v31_gives_every_pre_existing_row_a_unique_uuid() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        seed_v9_file_with_env(&path).await.expect("seed v9 file");
        {
            let conn = Connection::open(path.as_std_path())
                .await
                .expect("reopen v9 file");
            conn.execute_batch(
                "INSERT INTO settings (key, value, updated_at) VALUES ('legacy.key', '1', 't');
                 INSERT INTO prompt_templates (node_type, action, template, updated_at)
                     VALUES ('fn', 'summarize', 'body', 't');
                 INSERT INTO workflow_defs (id, name, schema_version, definition, created_at,
                     updated_at) VALUES ('wf', 'wf', 1, '{}', 't', 't');
                 INSERT INTO trusted_paths (path, kind, decision, decided_at)
                     VALUES ('/legacy', 'dir', 'trusted', 't');
                 INSERT INTO workflow_events (id, ts_ms, scope, name, payload)
                     VALUES ('e1', 1, 'run', 'run_started', '{}');
                 INSERT INTO lsp_servers (language, command, args, updated_at)
                     VALUES ('legacylang', 'srv', '[]', 't');
                 INSERT INTO gdd_sessions (artifact_id, branch, band, bound_at)
                     VALUES ('a', 'main', 1, 't');
                 INSERT INTO usage_skills (name, content, updated_at) VALUES ('s', 'c', 't');",
            )
            .await
            .expect("a row in every v9 table");
        }

        let db = crate::SettingsDb::open(&path)
            .await
            .expect("migrate 9 -> current");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let legacy = [
            ("settings", "key = 'legacy.key'"),
            ("harness_profiles", "name = 'a'"),
            ("prompt_templates", "node_type = 'fn'"),
            ("workflow_defs", "id = 'wf'"),
            ("trusted_paths", "path = '/legacy'"),
            ("workflow_events", "id = 'e1'"),
            ("lsp_servers", "language = 'legacylang'"),
            ("gdd_sessions", "artifact_id = 'a'"),
            ("usage_skills", "name = 's'"),
        ];
        let mut before = Vec::new();
        for (table, predicate) in legacy {
            let uuid = uuid_where(db.conn(), table, predicate).await;
            assert!(uuid.is_some(), "legacy {table} row carries no uuid");
            before.push(uuid);
        }
        assert!(assert_every_row_has_a_unique_uuid(db.conn()).await >= legacy.len());

        run_step(db.conn(), 30).await.expect("replayed v31 step");
        for ((table, predicate), uuid) in legacy.iter().zip(before) {
            assert_eq!(
                uuid_where(db.conn(), table, predicate).await,
                uuid,
                "a replay re-minted {table}'s uuid"
            );
        }
    }

    /// THE ORACLE for the prompt-profiles step on an OLD file: a real file at
    /// the step's pre-version — every earlier step applied, nothing newer —
    /// holding groups and their templates migrates to groups with a MISSING
    /// description, templates byte-identical, and a working profile table whose
    /// rows carry uuids. A replayed step is a no-op.
    #[tokio::test]
    async fn prompt_profiles_step_describes_nothing_it_was_not_told_and_keeps_every_template() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        {
            let conn = Connection::open(path.as_std_path()).await.expect("open");
            for from in 0..PROMPT_PROFILES_STEP_FROM {
                advance(&conn, from).await.expect("shipped step");
            }
            assert_eq!(
                user_version(&conn).await.expect("uv"),
                PROMPT_PROFILES_STEP_FROM
            );
            assert!(
                !column_exists(&conn, "prompt_groups", "description")
                    .await
                    .expect("probe")
            );
            conn.execute_batch(
                "INSERT INTO prompt_groups (name, updated_at) VALUES ('rust', '2020-01-01T00:00:00Z');
                 INSERT INTO prompt_groups (name, updated_at) VALUES ('math-books', '2020-01-02T00:00:00Z');
                 INSERT INTO prompt_templates (prompt_group, node_type, action, template, updated_at)
                     VALUES ('rust', 'code.function', 'summarize', 'rust body', '2020-01-01T00:00:00Z');
                 INSERT INTO prompt_templates (prompt_group, node_type, action, template, updated_at)
                     VALUES ('math-books', 'book.chapter', 'summarize', 'math body', '2020-01-02T00:00:00Z');
                 INSERT INTO workflow_composites (name, body, created_at, updated_at)
                     VALUES ('judge', '{\"k\":1}', '2020-01-03T00:00:00Z', '2020-01-03T00:00:00Z');
                 INSERT INTO shipped_seed_rows (seed_set, seed_key, seeded_at, seeded_hash)
                     VALUES ('workflow_composites', 'judge', '2020-01-03T00:00:00Z', 'abc123');
                 INSERT INTO shipped_seed_rows (seed_set, seed_key, seeded_at)
                     VALUES ('lsp_servers', 'rust', '2020-01-03T00:00:00Z');",
            )
            .await
            .expect("pre-step rows");
        }
        let before = template_rows(&path).await;
        assert_eq!(before.len(), 5, "two templates, one composite, two records");

        let db = crate::SettingsDb::open(&path)
            .await
            .expect("migrate across the prompt-profiles step");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let groups = db.group_list(None).await.expect("groups").items;
        assert_eq!(
            groups
                .iter()
                .map(|g| (g.name.as_str(), g.description.is_none()))
                .collect::<Vec<_>>(),
            vec![("math-books", true), ("rust", true)],
            "every pre-existing group must list, marked missing"
        );
        assert_eq!(template_rows(&path).await, before, "a template moved");

        let rust = crate::ProfileName::parse("rust").expect("name");
        let described = crate::Description::parse("Rust code.").expect("description");
        db.profile_create(&[], &rust, &described, std::slice::from_ref(&rust))
            .await
            .expect("the new table works on a migrated file");
        assert!(
            uuid_where(db.conn(), "prompt_profiles", "name = 'rust'")
                .await
                .is_some()
        );
        assert!(assert_every_row_has_a_unique_uuid(db.conn()).await >= 5);

        run_step(db.conn(), PROMPT_PROFILES_STEP_FROM)
            .await
            .expect("replayed prompt-profiles step");
        assert_eq!(template_rows(&path).await, before);
        assert_eq!(db.profile_list(None).await.expect("list").items.len(), 1);
    }

    /// A file at the phone-link step's pre-version — every earlier step applied,
    /// prompt profiles and seed hashes included — holding a phone_link row saved
    /// before `settings_recheck_ms`, plus a template, a composite and a seed
    /// record: the step completes the phone_link row and touches nothing else.
    #[tokio::test]
    async fn phone_link_step_completes_the_row_and_keeps_every_template_and_composite() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let saved = crate::PhoneLink {
            enabled: true,
            listen: Some("100.64.0.1:4960".to_owned()),
            ..crate::shipped_phone_link().expect("seed parses")
        };
        let mut old_shape = serde_json::to_value(&saved).expect("json");
        old_shape["tuning"]
            .as_object_mut()
            .expect("an object")
            .remove("settings_recheck_ms");
        {
            let conn = Connection::open(path.as_std_path()).await.expect("open");
            for from in 0..PHONE_LINK_RECHECK_STEP - 1 {
                advance(&conn, from).await.expect("shipped step");
            }
            assert_eq!(
                user_version(&conn).await.expect("uv"),
                PHONE_LINK_RECHECK_STEP - 1
            );
            conn.execute_batch(
                "INSERT INTO prompt_groups (name, updated_at) VALUES ('rust', '2020-01-01T00:00:00Z');
                 INSERT INTO prompt_templates (prompt_group, node_type, action, template, updated_at)
                     VALUES ('rust', 'code.function', 'summarize', 'rust body', '2020-01-01T00:00:00Z');
                 INSERT INTO workflow_composites (name, body, created_at, updated_at)
                     VALUES ('judge', '{\"k\":1}', '2020-01-03T00:00:00Z', '2020-01-03T00:00:00Z');
                 INSERT INTO shipped_seed_rows (seed_set, seed_key, seeded_at, seeded_hash)
                     VALUES ('workflow_composites', 'judge', '2020-01-03T00:00:00Z', 'abc123');",
            )
            .await
            .expect("pre-step rows");
            conn.execute(
                "INSERT INTO settings (key, value, updated_at) VALUES ('phone_link', ?1, '2020-01-04T00:00:00Z')",
                [Value::Text(old_shape.to_string())],
            )
            .await
            .expect("the pre-step phone_link row");
        }
        let before = template_rows(&path).await;
        assert_eq!(before.len(), 3, "one template, one composite, one record");

        let db = crate::SettingsDb::open(&path)
            .await
            .expect("migrate across the phone-link step");
        let shipped = crate::shipped_phone_link()
            .expect("seed parses")
            .tuning
            .settings_recheck_ms;

        assert_eq!(
            (
                user_version(db.conn()).await.expect("uv"),
                db.phone_link().await.expect("reads cleanly"),
                template_rows(&path).await == before,
            ),
            (
                SCHEMA_VERSION,
                Some(crate::PhoneLink {
                    tuning: crate::PhoneLinkTuning {
                        settings_recheck_ms: shipped,
                        ..saved.tuning.clone()
                    },
                    ..saved
                }),
                true,
            )
        );
    }

    /// Every template, composite and seed-record row, whole, in key order —
    /// read from a second connection so nothing the repo caches can stand in
    /// for the bytes.
    async fn template_rows(path: &camino::Utf8Path) -> Vec<Vec<String>> {
        let conn = Connection::open(path.as_std_path()).await.expect("open");
        let mut out = Vec::new();
        for (sql, width) in [
            (
                "SELECT prompt_group, node_type, action, template, updated_at, uuid
                 FROM prompt_templates ORDER BY prompt_group, node_type, action",
                6,
            ),
            (
                "SELECT name, body, created_at, updated_at, uuid
                 FROM workflow_composites ORDER BY name",
                5,
            ),
            (
                "SELECT seed_set, seed_key, seeded_at, coalesce(seeded_hash, '<null>'), uuid
                 FROM shipped_seed_rows ORDER BY seed_set, seed_key",
                5,
            ),
        ] {
            let rows = conn.query(sql, ()).await.expect("read rows");
            for row in rows {
                out.push(
                    (0..width)
                        .map(|i| row.get::<String>(i).expect("text cell"))
                        .collect(),
                );
            }
        }
        out
    }

    /// THE ORACLE for the v31 step on FRESH writes: rows the typed write paths
    /// and a raw insert add after migration each carry a uuid; an upsert keeps
    /// the row's uuid; a NULL or duplicate uuid is refused.
    #[tokio::test]
    async fn v31_mints_a_uuid_on_every_fresh_insert() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = camino::Utf8PathBuf::from_path_buf(
            dir.path().canonicalize().expect("canonical tempdir"),
        )
        .expect("utf8 path");
        let db = crate::SettingsDb::open_in_memory().await.expect("open");
        db.setting_set("probe.key", &serde_json::json!(1))
            .await
            .expect("setting");
        let first = uuid_where(db.conn(), "settings", "key = 'probe.key'")
            .await
            .expect("typed setting insert carries a uuid");
        db.setting_set("probe.key", &serde_json::json!(2))
            .await
            .expect("setting upsert");
        assert_eq!(
            uuid_where(db.conn(), "settings", "key = 'probe.key'").await,
            Some(first.clone()),
            "an upsert re-minted the row's uuid"
        );
        db.lsp_set(&crate::LspServer {
            language: "probelang".into(),
            command: "srv".into(),
            args: vec![],
            root_markers: None,
            install_hint: None,
        })
        .await
        .expect("lsp");
        db.trust_set(&root, crate::TrustKind::Dir, crate::TrustDecision::Trusted)
            .await
            .expect("trust");
        db.artifact_root_set("art", "main", &root)
            .await
            .expect("artifact root");
        db.conn()
            .execute(
                "INSERT INTO usage_skills (name, content, updated_at, uuid) \
                 VALUES ('raw', 'c', 't', NULL)",
                (),
            )
            .await
            .expect("raw insert naming a NULL uuid");
        for (table, predicate) in [
            ("lsp_servers", "language = 'probelang'"),
            ("trusted_paths", "decision = 'trusted'"),
            ("artifact_roots", "artifact_id = 'art'"),
            ("usage_skills", "name = 'raw'"),
        ] {
            assert!(
                uuid_where(db.conn(), table, predicate).await.is_some(),
                "fresh {table} row carries no uuid"
            );
        }
        assert!(assert_every_row_has_a_unique_uuid(db.conn()).await >= 5);

        db.conn()
            .execute(
                "UPDATE settings SET uuid = NULL WHERE key = 'probe.key'",
                (),
            )
            .await
            .expect_err("a uuid cleared to NULL must be refused");
        db.conn()
            .execute(
                "INSERT INTO settings (key, value, updated_at, uuid) VALUES ('dup', '1', 't', ?1)",
                [Value::Text(first)],
            )
            .await
            .expect_err("a duplicate uuid must be refused");
    }

    /// `random()`'s most negative value, spelled so the parser reads an integer
    /// instead of overflowing a literal.
    const MOST_NEGATIVE_RANDOM: &str = "(-9223372036854775807 - 1)";

    /// `expr` evaluated with every `random()` forced to its most negative value.
    async fn mint_at_the_edge(conn: &Connection, expr: &str) -> Result<String, crate::db::Error> {
        assert!(expr.contains("random()"), "nothing to force in {expr}");
        let sql = format!("SELECT {}", expr.replace("random()", MOST_NEGATIVE_RANDOM));
        let mut rows = conn.query(&sql, ()).await?;
        let row = rows
            .next()
            .expect("a SELECT of one expression yields a row");
        Ok(row.get::<String>(0)?)
    }

    /// Every uuid mint the file stores, as `(owner, expression)`: each column
    /// `DEFAULT` on a `uuid` column, and each v31 mint trigger's `SET` expression.
    /// Ranges over `sqlite_schema`, so a table added later is checked too.
    async fn stored_uuid_mints(
        conn: &Connection,
    ) -> (Vec<(String, String)>, Vec<(String, String)>) {
        let mut defaults = Vec::new();
        let rows = conn
            .query(
                "SELECT m.name, p.dflt_value FROM sqlite_schema m, pragma_table_info(m.name) p
                 WHERE m.type = 'table' AND p.name = 'uuid' AND p.dflt_value IS NOT NULL
                 ORDER BY m.name",
                (),
            )
            .await
            .expect("uuid defaults");
        for row in rows {
            defaults.push((row.get(0).expect("name"), row.get(1).expect("dflt")));
        }
        let mut triggers = Vec::new();
        let rows = conn
            .query(
                "SELECT name, sql FROM sqlite_schema
                 WHERE type = 'trigger' AND name LIKE '%\\_uuid\\_mint' ESCAPE '\\'
                 ORDER BY name",
                (),
            )
            .await
            .expect("mint triggers");
        for row in rows {
            let (name, sql): (String, String) =
                (row.get(0).expect("name"), row.get(1).expect("sql"));
            let expr = sql
                .split_once("SET uuid = ")
                .and_then(|(_, rest)| rest.split_once(" WHERE rowid"))
                .map(|(expr, _)| expr.to_owned())
                .unwrap_or_else(|| panic!("{name} carries no mint expression: {sql}"));
            triggers.push((name, expr));
        }
        (defaults, triggers)
    }

    /// Every stored mint yields a v4-shaped uuid when `random()` is at its edge.
    async fn assert_every_uuid_mint_is_total(conn: &Connection) {
        let (defaults, triggers) = stored_uuid_mints(conn).await;
        assert!(
            !defaults.is_empty(),
            "no uuid DEFAULT found; the scan binds nothing"
        );
        assert_eq!(
            triggers.len(),
            V31_UUID_TABLES.len(),
            "one mint trigger per v31 table: {triggers:?}"
        );
        for (owner, expr) in defaults.iter().chain(&triggers) {
            let uuid = mint_at_the_edge(conn, expr)
                .await
                .unwrap_or_else(|e| panic!("{owner}'s uuid mint fails at the edge: {e}"));
            let bytes = uuid.as_bytes();
            assert!(
                bytes.len() == 36 && bytes[14] == b'4' && b"89ab".contains(&bytes[19]),
                "{owner} minted a non-v4 uuid at the edge: {uuid}"
            );
        }
    }

    /// CONTROL: the forced edge really is the overflow — the frozen mint fails
    /// there, so a pass below is the repair and not an edge never reached.
    #[tokio::test]
    async fn the_frozen_uuid_mint_overflows_at_the_edge() {
        let db = crate::SettingsDb::open_in_memory().await.expect("open");
        let err = mint_at_the_edge(db.conn(), UUID_V4_SQL)
            .await
            .expect_err("abs(i64::MIN) must overflow");
        assert!(err.to_string().contains("integer overflow"), "{err}");
    }

    /// A fresh file: every mint it stores — frozen blocks included — is total.
    #[tokio::test]
    async fn every_stored_uuid_mint_is_total_on_a_fresh_file() {
        let db = crate::SettingsDb::open_in_memory().await.expect("open");
        assert_every_uuid_mint_is_total(db.conn()).await;
    }

    /// A file left at the prior version: the step repairs every stored mint, a
    /// connection already open before the upgrade reloads the repaired schema,
    /// the file stays sound, and a replay changes nothing.
    #[tokio::test]
    async fn the_uuid_mint_step_repairs_a_file_at_the_prior_version() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..UUID_MINT_TOTAL_STEP - 1 {
            advance(&early, from).await.expect("shipped step");
        }
        let (before, _) = stored_uuid_mints(&early).await;
        assert!(
            mint_at_the_edge(&early, &before[0].1).await.is_err(),
            "the prior-version file must carry the overflowing mint, or this test proves nothing"
        );

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        assert_every_uuid_mint_is_total(db.conn()).await;
        assert_every_uuid_mint_is_total(&early).await;

        early
            .execute(
                "INSERT INTO workflow_board_columns (name, position) VALUES ('probe', 99)",
                (),
            )
            .await
            .expect("the repaired DEFAULT mints on the early connection");
        assert!(
            uuid_where(&early, "workflow_board_columns", "name = 'probe'")
                .await
                .is_some()
        );

        let mut rows = early
            .query("PRAGMA integrity_check", ())
            .await
            .expect("check");
        let verdict: String = rows.next().expect("row").get(0).expect("text");
        assert_eq!(verdict, "ok");

        let schema_before = schema_text(&early).await;
        run_step(&early, UUID_MINT_TOTAL_STEP - 1)
            .await
            .expect("replayed step");
        assert_eq!(schema_text(&early).await, schema_before);
    }

    /// The uuid-mint step rewrites stored schema text, so it rests on what the
    /// engine this build links does with `writable_schema`:
    ///
    /// 1. the stored text refuses a write while the pragma is off;
    /// 2. it takes the same write while the pragma is on;
    /// 3. the ladder leaves the pragma off, so nothing after an open can write
    ///    there by accident.
    #[tokio::test]
    async fn the_schema_text_is_writable_only_while_a_step_declares_it() {
        const REWRITE: &str = "UPDATE sqlite_schema SET sql = sql WHERE name = 'settings'";
        // SQLITE_ERROR: the engine refuses to compile the statement.
        const REFUSED: Option<i32> = Some(1);
        async fn writable(conn: &Connection) -> i64 {
            let mut rows = conn
                .query("PRAGMA writable_schema", ())
                .await
                .expect("pragma");
            rows.next().expect("row").get(0).expect("flag")
        }
        fn code<T: std::fmt::Debug>(refusal: Result<T, crate::db::Error>) -> Option<i32> {
            let error = refusal.expect_err("the engine must refuse");
            crate::error::SqliteCode::of(&error).map(|code| code.extended)
        }

        let db = crate::SettingsDb::open_in_memory().await.expect("open");
        let conn = db.conn();
        let mut rows = conn
            .query("SELECT sqlite_version()", ())
            .await
            .expect("version");
        let version: String = rows.next().expect("row").get(0).expect("text");
        assert_eq!(version, "3.54.1");
        // Only the replaced engine defines this function.
        assert_eq!(
            code(conn.query("SELECT libsql_version()", ()).await),
            REFUSED
        );

        assert_eq!(writable(conn).await, 0, "the ladder left the schema open");
        assert_eq!(code(conn.execute(REWRITE, ()).await), REFUSED);

        conn.execute_batch("PRAGMA writable_schema = ON")
            .await
            .expect("declare");
        assert_eq!(writable(conn).await, 1);
        assert_eq!(conn.execute(REWRITE, ()).await.expect("rewrite"), 1);

        conn.execute_batch("PRAGMA writable_schema = OFF")
            .await
            .expect("withdraw");
        assert_eq!(code(conn.execute(REWRITE, ()).await), REFUSED);
    }

    /// Step numbers ship: a released build left files at the uuid-mint step, so
    /// the `env_names` column must come AFTER it or those files skip the column.
    #[tokio::test]
    async fn env_names_step_runs_after_the_shipped_uuid_mint_step() {
        assert_eq!(
            UUID_MINT_TOTAL_STEP, 35,
            "a shipped step number never moves"
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..UUID_MINT_TOTAL_STEP {
            advance(&early, from).await.expect("shipped step");
        }
        assert_eq!(user_version(&early).await.expect("uv"), 35);
        assert!(
            !column_exists(&early, "harness_profiles", "env_names")
                .await
                .expect("probe"),
            "a file the shipped build left at 35 carries no env_names column"
        );
        drop(early);

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        assert!(
            column_exists(db.conn(), "harness_profiles", "env_names")
                .await
                .expect("probe"),
            "upgrading a 35 file must add env_names"
        );
    }

    /// Step numbers ship, so their ORDER is locked by value: swapping two steps
    /// would skip a column on every file a released build left between them.
    #[test]
    fn shipped_step_order_is_locked() {
        assert_eq!(
            [
                UUID_MINT_TOTAL_STEP,
                PROFILE_ENV_NAMES_STEP,
                ARTIFACT_TYPES_STEP,
                ROUTE_EFFORT_STEP,
                LAGOM_ASSET_NAMES_STEP,
                LSP_STATUS_STEP,
                TRUST_REQUESTS_STEP,
                NOTICES_STEP,
                NEEDS_HUMAN_STEP,
                TYPE_SPLIT_STEP,
                RETIRED_LANGUAGES_STEP,
                COLUMN_LABEL_STEP,
                FILE_TRUST_STEP,
                PHONE_LINK_REPAINT_STEP,
                PHONE_LINK_REPLAY_STEP,
                LSP_IN_FLIGHT_STEP,
                LSP_QUERY_WAIT_STEP,
                LSP_PRIVATE_HOME_STEP,
                LSP_WORKSPACE_STEP,
                TERMINAL_SESSIONS_STEP,
                BOARD_CONTROL_STEP,
                WORKBENCH_CHOSEN_STEP,
                PHONE_LINK_PARTS_STEP,
                SETTINGS_DECISIONS_STEP,
                LSP_QUERY_BOUNDS_STEP,
                FILE_TRUST_OWN_ATTACH_STEP,
                LSP_MISSING_EXECUTABLE_PATTERNS_STEP,
                TERMINAL_LIVENESS_STEP,
                COMMAND_CONTINUATION_STEP,
                BOARD_SEARCH_DEADLINE_STEP,
                BOARD_COMMENT_TIMEOUT_STEP,
                AGENT_TYPES_STEP,
                DECLARED_RUNS_STEP,
                AGENT_FRESH_OR_KEPT_STEP,
                AGENT_RECORDS_STEP,
                ROUTE_MAX_TURNS_STEP,
                PHONE_LINK_REPAINT_WAIT_STEP,
                START_ROWS_STEP,
                AGENT_RECORD_HOST_STEP,
                EVENT_STEP_INDEX_STEP,
                AGENT_TYPE_MODEL_STEP,
                LAUNCH_CALL_STEP,
                PROJECT_START_ROWS_STEP,
                AGENT_RECORD_HOST_BOOT_STEP,
                LSP_POOL_IDLE_STEP,
                CONDITIONAL_EVALUATING_STEP,
                AGENT_RECORD_EXIT_STEP,
                COMMAND_TABLES_DROP_STEP,
                BOARD_START_WAIT_STEP,
                AGENT_PROCESS_IDENTITY_STEP,
            ],
            [
                35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55,
                56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76,
                77, 78, 79, 80, 81, 82, 83, 84
            ],
            "a shipped step number never moves; a new step appends"
        );
    }

    /// A file an earlier build seeded with C, C++, C#, Java and Ruby loses
    /// those shipped declarations, so their code refuses as undeclared; every
    /// other language, a C++ server the user swapped in and a Ruby server the
    /// user configured are untouched.
    #[tokio::test]
    async fn retired_languages_step_removes_the_shipped_non_mvp_languages() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..RETIRED_LANGUAGES_STEP - 1 {
            advance(&early, from).await.expect("shipped step");
        }
        let now = "2026-01-01T00:00:00Z";
        for language in ["c", "cpp", "csharp", "go", "java", "ruby"] {
            early
                .execute(
                    "INSERT INTO settings (key, value, updated_at) VALUES (?1, '{}', ?2)",
                    [format!("unit_rules.re_exports.{language}").as_str(), now],
                )
                .await
                .expect("re-export row");
            early
                .execute(
                    "INSERT INTO unit_kind_rules (language, kind, class, updated_at)
                     VALUES (?1, 'file.Source', 'container', ?2)",
                    [language, now],
                )
                .await
                .expect("kind row");
            early
                .execute(
                    "INSERT INTO unit_language_rules (language, requires_server, updated_at)
                     VALUES (?1, 1, ?2)",
                    [language, now],
                )
                .await
                .expect("language row");
            early
                .execute(
                    "INSERT INTO settings (key, value, updated_at) VALUES (?1, '[\"x\"]', ?2)",
                    [
                        format!("unit_rules.call_hierarchy.{language}").as_str(),
                        now,
                    ],
                )
                .await
                .expect("call hierarchy row");
        }
        // `c` holds the layout the shipped seed and the v28 fill wrote, which is
        // what every existing install holds; `cpp` a server the user swapped in.
        // Serialized as every write path serializes it, so the pin is checked
        // against the bytes an install really holds.
        let shipped_layout = serde_json::to_string(&[
            "compile_commands.json",
            "build/compile_commands.json",
            "compile_flags.txt",
        ])
        .expect("serialize");
        for (language, command, markers) in [
            ("c", "clangd", Some(shipped_layout.as_str())),
            ("cpp", "/opt/my-clangd", Some(shipped_layout.as_str())),
            ("csharp", "csharp-ls", None),
            ("go", "gopls", Some(r#"["go.mod","go.work"]"#)),
            ("java", "jdtls", None),
            ("ruby", "ruby-lsp", None),
        ] {
            early
                .execute(
                    "INSERT INTO lsp_servers (language, command, args, root_markers, updated_at)
                     VALUES (?1, ?2, '[]', ?3, ?4)",
                    (language, command, markers, now),
                )
                .await
                .expect("server row");
        }
        // The shipped command with an option the user added is their row.
        early
            .execute(
                "UPDATE lsp_servers SET initialization_options = '{\"x\":1}'
                 WHERE language = 'ruby'",
                (),
            )
            .await
            .expect("user option");
        drop(early);

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let column = |sql: &'static str| {
            let conn = db.conn();
            async move {
                let rows = conn.query(sql, ()).await.expect("select");
                let mut out = Vec::new();
                for row in rows {
                    out.push(row.get::<String>(0).expect("text"));
                }
                out
            }
        };
        assert_eq!(
            column("SELECT DISTINCT language FROM unit_kind_rules ORDER BY 1").await,
            ["go"]
        );
        assert_eq!(
            column("SELECT language FROM unit_language_rules ORDER BY 1").await,
            ["go"]
        );
        assert_eq!(
            column(
                "SELECT key FROM settings WHERE key LIKE 'unit_rules.call_hierarchy.%' ORDER BY 1"
            )
            .await,
            ["unit_rules.call_hierarchy.go"]
        );
        assert_eq!(
            column("SELECT key FROM settings WHERE key LIKE 'unit_rules.re_exports.%' ORDER BY 1")
                .await,
            ["unit_rules.re_exports.go"]
        );
        assert_eq!(
            column("SELECT language || '=' || command FROM lsp_servers ORDER BY 1").await,
            ["cpp=/opt/my-clangd", "go=gopls", "ruby=ruby-lsp"],
            "only the shipped servers go; a swapped-in or configured one is the user's"
        );
    }

    /// A file a released build left at the column-label step gains `file_trust`,
    /// and a raw insert there carries a uuid.
    #[tokio::test]
    async fn file_trust_step_upgrades_a_shipped_file() {
        assert_eq!(COLUMN_LABEL_STEP, 46, "a shipped step number never moves");
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..COLUMN_LABEL_STEP {
            advance(&early, from).await.expect("shipped step");
        }
        assert!(
            !column_exists(&early, "file_trust", "path")
                .await
                .expect("probe"),
            "the prior-version file must lack the table, or this test proves nothing"
        );

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let hash = "a".repeat(64);
        db.conn()
            .execute(
                "INSERT INTO file_trust (path, sha256, decision, decided_at) \
                 VALUES ('/w/paper.pdf', ?1, 'denied', '2026-01-01T00:00:00Z')",
                [hash.as_str()],
            )
            .await
            .expect("insert");
        let mut rows = db
            .conn()
            .query("SELECT uuid FROM file_trust", ())
            .await
            .expect("select");
        let uuid: String = rows.next().expect("one row").get(0).expect("uuid");
        assert_eq!(uuid.len(), 36, "a v4 uuid: {uuid}");
        assert_every_uuid_mint_is_total(db.conn()).await;
    }

    /// A file left just before the private-home step gains the column, and a
    /// server it already declared reads back inheriting Hylla's home, which is
    /// what it ran with.
    #[tokio::test]
    async fn private_home_step_upgrades_a_file_to_inherited_homes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..LSP_PRIVATE_HOME_STEP - 1 {
            advance(&early, from).await.expect("earlier step");
        }
        assert!(
            !column_exists(&early, "lsp_servers", "private_home")
                .await
                .expect("probe"),
            "the prior-version file must lack the column, or this test proves nothing"
        );
        early
            .execute(
                "INSERT INTO lsp_servers (language, command, args, updated_at)
                 VALUES ('typescript', 'tsc', '[\"--lsp\",\"--stdio\"]', '2026-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("server row");
        drop(early);

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let decl = db.lsp_declaration("typescript").await.expect("reads");
        assert!(!decl.candidates()[0].private_home);
    }

    /// A file left just before the workspace step gains the column, and a
    /// server it already declared reads back declaring no workspace needs,
    /// which is what it ran with.
    #[tokio::test]
    async fn workspace_step_upgrades_a_file_to_servers_declaring_none() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..LSP_WORKSPACE_STEP - 1 {
            advance(&early, from).await.expect("earlier step");
        }
        assert!(
            !column_exists(&early, "lsp_servers", "workspace")
                .await
                .expect("probe"),
            "the prior-version file must lack the column, or this test proves nothing"
        );
        early
            .execute(
                "INSERT INTO lsp_servers (language, command, args, updated_at)
                 VALUES ('rust', 'rust-analyzer', '[]', '2026-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("server row");
        drop(early);

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let decl = db.lsp_declaration("rust").await.expect("reads");
        assert_eq!(decl.candidates()[0].workspace, None);
    }

    /// A newer build's schema must not be opened with incomplete readers.
    #[tokio::test]
    async fn the_last_step_and_a_later_version_are_refused() {
        assert_eq!(SCHEMA_VERSION, AGENT_PROCESS_IDENTITY_STEP);
        let conn = Connection::open_in_memory().await.expect("open");
        let past_last = run_step(&conn, SCHEMA_VERSION)
            .await
            .expect_err("no step leaves the last version");
        assert!(
            matches!(&past_last, SettingsError::CorruptRow(m)
                if m == &format!("no migration step from schema version {SCHEMA_VERSION}")),
            "{past_last:?}"
        );

        let later = Connection::open_in_memory().await.expect("open");
        later
            .execute_batch(&stamp_sql(SCHEMA_VERSION + 1))
            .await
            .expect("stamp");
        let refused = migrate(&later)
            .await
            .expect_err("a later build's file is refused");
        assert!(
            matches!(
                refused,
                SettingsError::UnsupportedSchemaVersion { found, supported }
                    if found == SCHEMA_VERSION + 1
                        && supported == SCHEMA_VERSION
            ),
            "{refused:?}"
        );
    }

    /// A file left just before the own-attach step keeps its per-file answers
    /// and reads each one as an old answer, not an own attach: the reading a
    /// folder marked "don't trust" may override.
    #[tokio::test]
    async fn own_attach_step_keeps_rows_and_reads_them_as_old_answers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..FILE_TRUST_OWN_ATTACH_STEP - 1 {
            advance(&early, from).await.expect("earlier step");
        }
        assert!(
            !column_exists(&early, "file_trust", "own_attach")
                .await
                .expect("probe"),
            "the prior-version file must lack the column, or this test proves nothing"
        );
        let hash = "a".repeat(64);
        early
            .execute(
                "INSERT INTO file_trust (path, sha256, decision, decided_at) \
                 VALUES ('/w/paper.pdf', ?1, 'trusted', '2026-01-01T00:00:00Z')",
                [hash.as_str()],
            )
            .await
            .expect("file row");
        drop(early);

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let mut rows = db
            .conn()
            .query("SELECT decision, own_attach FROM file_trust", ())
            .await
            .expect("select");
        let row = rows.next().expect("the row is kept");
        let decision: String = row.get(0).expect("decision");
        let own: i64 = row.get(1).expect("own_attach");
        assert_eq!((decision.as_str(), own), ("trusted", 0));
    }

    #[tokio::test]
    async fn missing_tool_patterns_step_preserves_existing_server_with_empty_grammar() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..LSP_MISSING_EXECUTABLE_PATTERNS_STEP - 1 {
            advance(&early, from).await.expect("earlier step");
        }
        assert!(
            !column_exists(&early, "lsp_servers", "missing_executable_patterns")
                .await
                .expect("probe")
        );
        early.execute(
            "INSERT INTO lsp_servers (language, command, args, updated_at) VALUES ('custom', 'custom-server', '[]', '2026-01-01T00:00:00Z')",
            (),
        ).await.expect("server");
        drop(early);
        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        let stored = db.lsp_declaration("custom").await.expect("server retained");
        assert_eq!(stored.candidates()[0].command, "custom-server");
        assert!(
            stored.candidates()[0]
                .missing_executable_patterns
                .is_empty()
        );
    }

    /// A file left just before the query-bounds step gains the column, and a
    /// server it already declared reads back keeping the session-wide limits,
    /// which is what it ran with.
    #[tokio::test]
    async fn query_bounds_step_upgrades_a_file_to_servers_declaring_none() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..LSP_QUERY_BOUNDS_STEP - 1 {
            advance(&early, from).await.expect("earlier step");
        }
        assert!(
            !column_exists(&early, "lsp_servers", "query_bounds")
                .await
                .expect("probe"),
            "the prior-version file must lack the column, or this test proves nothing"
        );
        early
            .execute(
                "INSERT INTO lsp_servers (language, command, args, updated_at)
                 VALUES ('rust', 'rust-analyzer', '[]', '2026-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("server row");
        drop(early);

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let decl = db.lsp_declaration("rust").await.expect("reads");
        assert_eq!(decl.candidates()[0].query_bounds, None);
    }

    /// A file main's build left at its own schema, holding the session rows and
    /// a server exactly as that build seeded them, takes every later step in
    /// one open: the pool row gains the shipped window and the shipped idle time,
    /// request waits still at
    /// the old shipped value are raised, the server inherits Hylla's home, and
    /// every row reads back through the reader each ingest uses.
    #[tokio::test]
    async fn a_file_at_mains_schema_with_its_seeded_rows_upgrades_cleanly() {
        assert_eq!(
            PHONE_LINK_REPLAY_STEP, 49,
            "main's schema version; a shipped step number never moves"
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..PHONE_LINK_REPLAY_STEP {
            advance(&early, from).await.expect("shipped step");
        }
        assert_eq!(user_version(&early).await.expect("uv"), 49);
        // Main's seeds, verbatim: no `query_in_flight`, request waits at 30 s.
        let mains_pool =
            r#"{"idle_timeout_ms":600000,"max_idle_sessions":4,"query_parallelism":4}"#;
        let mains_bounds = r#"{"initialize_timeout_ms":30000,"call_timeout_ms":30000,
            "rename_deadline_ms":30000,"rename_retry_ms":300,"query_deadline_ms":30000,
            "query_retry_ms":300,"ready_deadline_ms":120000,"ready_retry_ms":500,
            "shutdown_timeout_ms":2000,"exit_deadline_ms":3000,"exit_poll_ms":50}"#;
        for (key, value) in [
            ("lsp.session_pool", mains_pool),
            ("lsp.session_bounds", mains_bounds),
        ] {
            early
                .execute(
                    "INSERT INTO settings (key, value, updated_at)
                     VALUES (?1, json(?2), '2026-10-06T00:00:00Z')",
                    [key, value],
                )
                .await
                .expect("main's row");
        }
        early
            .execute(
                "INSERT INTO lsp_servers (language, command, args, updated_at)
                 VALUES ('typescript', 'tsc', '[\"--lsp\",\"--stdio\"]', '2026-10-06T00:00:00Z')",
                (),
            )
            .await
            .expect("main's server row");
        drop(early);

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let shipped_pool = crate::shipped_lsp_session_pool().expect("seed parses");
        assert_eq!(
            db.lsp_session_pool().await.expect("pool reads cleanly"),
            Some(crate::LspSessionPoolPolicy {
                idle_timeout_ms: 7_200_000,
                max_idle_sessions: 4,
                query_parallelism: std::num::NonZeroUsize::new(4).expect("nonzero"),
                query_in_flight: shipped_pool.query_in_flight,
            })
        );
        let mut raised: serde_json::Value = serde_json::from_str(mains_bounds).expect("json");
        raised["call_timeout_ms"] = serde_json::json!(120_000);
        raised["query_deadline_ms"] = serde_json::json!(120_000);
        assert_eq!(
            db.lsp_session_bounds()
                .await
                .expect("bounds read cleanly")
                .map(|b| serde_json::to_value(b).expect("json")),
            Some(raised)
        );
        let decl = db.lsp_declaration("typescript").await.expect("reads");
        assert!(!decl.candidates()[0].private_home);
    }

    /// The idle-time step writes its own literal, and matches only an old body
    /// whose `query_in_flight` is 8, the value the in-flight step took from the
    /// seed: a seed edit turns this red rather than silently changing either step.
    #[test]
    fn the_pool_idle_step_agrees_with_the_shipped_pool_seed() {
        let shipped = crate::shipped_lsp_session_pool().expect("seed parses");
        assert_eq!(
            u64::try_from(LSP_POOL_IDLE_MS).expect("positive"),
            shipped.idle_timeout_ms,
            "the step's literal is the seed's idle time"
        );
        assert_eq!(
            shipped.query_in_flight.get(),
            8,
            "the in-flight step writes the seed's window; the idle step matches 8"
        );
        assert!(
            DDL_LSP_POOL_IDLE.contains("json_extract(value, '$.query_in_flight') = 8"),
            "the idle step matches the 8 the in-flight step wrote"
        );
    }

    /// The idle-time step run again finds nothing left to move: the row and its
    /// stamp stay as the first run left them.
    #[tokio::test]
    async fn the_pool_idle_step_run_twice_changes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let conn = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..LSP_POOL_IDLE_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES ('lsp.session_pool', ?1, 'then')",
            [Value::Text(
                r#"{"idle_timeout_ms":600000,"max_idle_sessions":4,"query_parallelism":4,"query_in_flight":8}"#
                    .to_owned(),
            )],
        )
        .await
        .expect("an old shipped row");
        let pool_row = || async {
            let mut rows = conn
                .query(
                    "SELECT value, updated_at FROM settings WHERE key = 'lsp.session_pool'",
                    (),
                )
                .await
                .expect("read");
            let row = rows.next().expect("row");
            (
                row.get::<String>(0).expect("value"),
                row.get::<String>(1).expect("updated_at"),
            )
        };

        run_step(&conn, LSP_POOL_IDLE_STEP - 1)
            .await
            .expect("first run");
        let first = pool_row().await;
        let moved: JsonValue = serde_json::from_str(&first.0).expect("json");
        assert_eq!(moved["idle_timeout_ms"], 7_200_000, "{first:?}");
        run_step(&conn, LSP_POOL_IDLE_STEP - 1)
            .await
            .expect("second run");
        assert_eq!(pool_row().await, first);
    }

    /// Every `workflow_event_names` row as `(name, scope, board_column, uuid)`, by name.
    async fn event_name_rows(conn: &Connection) -> Vec<(String, String, Option<String>, String)> {
        conn.query(
            "SELECT name, scope, board_column, uuid FROM workflow_event_names ORDER BY name",
            (),
        )
        .await
        .expect("read")
        .map(|row| {
            (
                row.get::<String>(0).expect("name"),
                row.get::<String>(1).expect("scope"),
                row.get::<Option<String>>(2).expect("board_column"),
                row.get::<String>(3).expect("uuid"),
            )
        })
        .collect()
    }

    /// A file a released build left just before the step gains the
    /// `conditional_evaluating` row, scope `gate` and no column; every other
    /// row stays as it was, so a seed the user retired stays retired. A second
    /// run changes nothing.
    #[tokio::test]
    async fn the_conditional_evaluating_step_seeds_its_name_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let conn = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..CONDITIONAL_EVALUATING_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        conn.execute(
            "DELETE FROM workflow_event_names WHERE name = 'human_gate_expired'",
            (),
        )
        .await
        .expect("the user retires a seed");
        let before = event_name_rows(&conn).await;
        assert!(
            before.iter().all(|r| r.0 != "conditional_evaluating"),
            "the prior-version file must lack the row, or this test proves nothing"
        );

        advance(&conn, CONDITIONAL_EVALUATING_STEP - 1)
            .await
            .expect("the step");
        let after = event_name_rows(&conn).await;
        let added: Vec<_> = after.iter().filter(|r| !before.contains(r)).collect();
        assert_eq!(added.len(), 1, "{added:?}");
        assert_eq!(
            (
                added[0].0.as_str(),
                added[0].1.as_str(),
                added[0].2.as_deref()
            ),
            ("conditional_evaluating", "gate", None)
        );
        assert_eq!(after.len(), before.len() + 1, "no other row moves");
        assert!(
            after.iter().all(|r| r.0 != "human_gate_expired"),
            "a retired seed stays retired"
        );

        run_step(&conn, CONDITIONAL_EVALUATING_STEP - 1)
            .await
            .expect("second run");
        assert_eq!(event_name_rows(&conn).await, after);
    }

    /// A `conditional_evaluating` the user declared before the step is theirs:
    /// the step keeps its scope, column and uuid.
    #[tokio::test]
    async fn the_conditional_evaluating_step_keeps_a_user_declaration() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let conn = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..CONDITIONAL_EVALUATING_STEP - 1 {
            advance(&conn, from).await.expect("earlier step");
        }
        conn.execute(
            "INSERT INTO workflow_event_names (name, scope, board_column) \
             VALUES ('conditional_evaluating', 'step', 'running')",
            (),
        )
        .await
        .expect("the user declares the name first");
        let before = event_name_rows(&conn).await;

        drop(conn);
        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        assert_eq!(event_name_rows(db.conn()).await, before);
    }

    /// The three command tables a file made at [`COMMAND_CONTINUATION_STEP`]
    /// go at the drop step, empty or holding rows, with their index; every
    /// other row stays, and a replay of the step changes nothing.
    #[tokio::test]
    async fn the_command_tables_drop_step_drops_the_three_tables_empty_or_not() {
        const TABLES: [&str; 3] = [
            "command_continuations",
            "command_outbox",
            "command_reattach_operations",
        ];
        let cases: [(&str, Option<&str>); 2] = [
            ("empty", None),
            (
                "with rows",
                Some(
                    "INSERT INTO command_continuations (request_id, body) VALUES ('r1', '{}');
                     INSERT INTO command_outbox (request_id, cause, body)
                         VALUES ('r1', 'sent', '{}');
                     INSERT INTO command_reattach_operations
                         (request_id, operation_id, controller_id, epoch, body)
                         VALUES ('r1', 'op1', 'c1', 1, '{}');",
                ),
            ),
        ];
        for (case, rows) in cases {
            let conn = Connection::open_in_memory().await.expect("open");
            enable_foreign_keys(&conn).await.expect("foreign keys");
            for from in 0..COMMAND_TABLES_DROP_STEP - 1 {
                advance(&conn, from).await.expect("earlier step");
            }
            conn.execute(
                "INSERT INTO settings (key, value, updated_at) VALUES ('legacy', 'true', 'then')",
                (),
            )
            .await
            .expect("legacy row");
            if let Some(rows) = rows {
                conn.execute_batch(rows).await.expect("command rows");
            }
            for table in TABLES {
                assert!(
                    table_present(&conn, table).await,
                    "{case}: the prior-version file must hold {table}, or this test proves nothing"
                );
            }

            advance(&conn, COMMAND_TABLES_DROP_STEP - 1)
                .await
                .unwrap_or_else(|e| panic!("{case}: the step: {e}"));
            for table in TABLES {
                assert!(!table_present(&conn, table).await, "{case}: {table} stays");
            }
            let mut index = conn
                .query(
                    "SELECT name FROM sqlite_schema WHERE name = 'command_outbox_request'",
                    (),
                )
                .await
                .expect("query schema");
            assert!(index.next().is_none(), "{case}: the index stays");
            assert_eq!(
                user_version(&conn).await.expect("version"),
                COMMAND_TABLES_DROP_STEP,
                "{case}"
            );
            let mut legacy = conn
                .query("SELECT value FROM settings WHERE key = 'legacy'", ())
                .await
                .expect("query");
            assert_eq!(
                legacy.next().expect("row").get::<String>(0).expect("value"),
                "true",
                "{case}: the legacy row is kept"
            );
            let after = schema_text(&conn).await;

            run_step(&conn, COMMAND_TABLES_DROP_STEP - 1)
                .await
                .unwrap_or_else(|e| panic!("{case}: second run: {e}"));
            assert_eq!(
                schema_text(&conn).await,
                after,
                "{case}: a replay changes nothing"
            );
        }
    }

    /// A file a released build left at the lsp-status step gains `trust_requests`,
    /// and a raw insert there carries a uuid and a second request for
    /// the same path is refused by the key rather than duplicated.
    #[tokio::test]
    async fn trust_requests_step_upgrades_a_shipped_file() {
        assert_eq!(LSP_STATUS_STEP, 40, "a shipped step number never moves");
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..LSP_STATUS_STEP {
            advance(&early, from).await.expect("shipped step");
        }
        assert!(
            !column_exists(&early, "trust_requests", "path")
                .await
                .expect("probe"),
            "the prior-version file must lack the table, or this test proves nothing"
        );

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let insert = "INSERT INTO trust_requests (path, kind, requested_at) \
                      VALUES ('/w/repo', 'repo', '2026-01-01T00:00:00Z')";
        db.conn().execute(insert, ()).await.expect("insert");
        let mut rows = db
            .conn()
            .query("SELECT uuid FROM trust_requests", ())
            .await
            .expect("select");
        let uuid: String = rows.next().expect("one row").get(0).expect("uuid");
        assert_eq!(uuid.len(), 36, "a v4 uuid: {uuid}");
        assert!(
            db.conn().execute(insert, ()).await.is_err(),
            "path is the key"
        );
        assert_every_uuid_mint_is_total(db.conn()).await;
    }

    /// A file a released build left at the needs-human step gains the two
    /// split columns; a type it already held reads back declaring no split
    /// until the next seed or edit gives it one.
    #[tokio::test]
    async fn type_split_step_upgrades_a_shipped_file_to_no_declared_split() {
        assert_eq!(NEEDS_HUMAN_STEP, 43, "a shipped step number never moves");
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..NEEDS_HUMAN_STEP {
            advance(&early, from).await.expect("shipped step");
        }
        early
            .execute(
                "INSERT INTO artifact_types (name, description, covers, created_at, updated_at)
                 VALUES ('notes', 'Notes.', '[\"markdown\"]', '2026-01-01T00:00:00Z',
                         '2026-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("a type the prior build held");
        assert!(
            !column_exists(&early, "artifact_types", "splitter")
                .await
                .expect("probe"),
            "the prior-version file must lack the column, or this test proves nothing"
        );
        drop(early);

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let notes = db
            .artifact_type_get(&crate::ProfileName::parse("notes").expect("name"))
            .await
            .expect("the type survives the step");
        assert_eq!(notes.split, None);
        assert!(
            db.conn()
                .execute(
                    "UPDATE artifact_types SET splitter = 'lines', split_max_chars = 0",
                    ()
                )
                .await
                .is_err(),
            "a zero size is refused by the column"
        );
    }

    /// A file a released build left at the artifact-types step gains
    /// `agent_routes.effort`, and a route it already held reads back declaring
    /// no effort.
    #[tokio::test]
    async fn route_effort_step_upgrades_a_shipped_file_to_no_declared_effort() {
        assert_eq!(ARTIFACT_TYPES_STEP, 37, "a shipped step number never moves");
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..ARTIFACT_TYPES_STEP {
            advance(&early, from).await.expect("shipped step");
        }
        assert_eq!(user_version(&early).await.expect("uv"), 37);
        assert!(
            column_exists(&early, "artifact_types", "uuid")
                .await
                .expect("probe"),
            "a file the shipped build left at 37 carries artifact_types"
        );
        assert!(
            !column_exists(&early, "agent_routes", "effort")
                .await
                .expect("probe"),
            "a file the shipped build left at 37 carries no effort column"
        );
        // The route's profile referent is not what this step reads; keys off keeps the fixture
        // to the one row the step must carry.
        early
            .execute_batch("PRAGMA foreign_keys = OFF")
            .await
            .expect("keys off");
        early
            .execute(
                "INSERT INTO agent_routes (agent_type, kind, profile_name, model, base_policy_ref, \
                 upstream_command, upstream_args, upstream_env_names, updated_at) \
                 VALUES ('carried', 'claude', 'claude', 'sonnet', 'summary.toml', 'hylla', \
                 '[\"serve\"]', '[]', '2020-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("a route the shipped build held");
        drop(early);

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let route = db
            .routes_get("carried")
            .await
            .expect("get")
            .expect("the carried route survives the step");
        assert_eq!(route.effort, None);
    }

    /// Every column a route held before the max-turns step, `uuid` included.
    const ROUTE_COLUMNS_BEFORE_MAX_TURNS: &str = "agent_type, kind, profile_name, model, \
         base_policy_ref, upstream_command, upstream_args, upstream_env_names, updated_at, \
         deny_set_ref, uuid, effort";

    /// Every stored route's cells over [`ROUTE_COLUMNS_BEFORE_MAX_TURNS`], as
    /// stored, in key order. Reads the values, so a step that changed any cell
    /// fails a comparison.
    async fn stored_routes(conn: &Connection) -> Vec<Vec<Option<String>>> {
        let rows = conn
            .query(
                &format!(
                    "SELECT {ROUTE_COLUMNS_BEFORE_MAX_TURNS} FROM agent_routes ORDER BY agent_type"
                ),
                (),
            )
            .await
            .expect("stored routes");
        let mut out = Vec::new();
        for row in rows {
            out.push(
                (0..12)
                    .map(|i| row.get::<Option<String>>(i).expect("cell"))
                    .collect(),
            );
        }
        out
    }

    /// A REAL file at version 69, the last version whose routes all need a
    /// profile, holding the `claude` profile a route names.
    async fn v69_file(path: &camino::Utf8Path) -> Connection {
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..ROUTE_MAX_TURNS_STEP - 1 {
            advance(&early, from).await.expect("shipped step");
        }
        assert_eq!(user_version(&early).await.expect("uv"), 69);
        assert!(
            !column_exists(&early, "agent_routes", "max_turns")
                .await
                .expect("probe"),
            "the prior-version file must lack the column, or this test proves nothing"
        );
        early
            .execute(
                "INSERT INTO harness_profiles (name, argv, config_dir, output_mode, timeout_ms, \
                 api_auth_mode, updated_at) VALUES ('claude', '[\"claude\"]', '/cfg', 'json', \
                 120000, 'subscription', '2020-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("the profile a route names");
        early
    }

    /// One route row written straight to the table in a chosen shape, past
    /// every check of the write door, so only the schema can refuse it.
    async fn insert_route_shape(
        conn: &Connection,
        key: &str,
        profile: Option<&str>,
        max_turns: Option<i64>,
        effort: Option<&str>,
        deny_set_ref: Option<&str>,
    ) -> Result<u64, crate::db::Error> {
        conn.execute(
            "INSERT INTO agent_routes (agent_type, kind, profile_name, model, base_policy_ref, \
             upstream_command, upstream_args, upstream_env_names, updated_at, deny_set_ref, \
             effort, max_turns) VALUES (?1, 'k', ?2, 'm', 'policy', 'hylla', '[]', '[]', \
             '2020-01-01T00:00:00Z', ?3, ?4, ?5)",
            (key, profile, deny_set_ref, effort, max_turns),
        )
        .await
    }

    /// The names of the indexes and triggers made for `agent_routes`, the
    /// key's own automatic index left out.
    async fn route_schema_objects(conn: &Connection) -> Vec<String> {
        let rows = conn
            .query(
                "SELECT name FROM sqlite_master WHERE tbl_name = 'agent_routes' \
                 AND type IN ('index', 'trigger') AND sql IS NOT NULL ORDER BY name",
                (),
            )
            .await
            .expect("route schema objects");
        let mut out = Vec::new();
        for row in rows {
            out.push(row.get::<String>(0).expect("name"));
        }
        out
    }

    /// A file a released build left at version 69 holding a route opens at
    /// the new version with that route kept cell for cell, its uuid included,
    /// and no turn limit, on disk across a reopen. The uuid index and both
    /// uuid triggers stand on the rebuilt table and still work.
    #[tokio::test]
    async fn route_max_turns_step_keeps_every_route_cell_and_its_uuid() {
        assert_eq!(AGENT_RECORDS_STEP, 69, "a shipped step number never moves");
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = v69_file(&path).await;
        early
            .execute(
                "INSERT INTO agent_routes (agent_type, kind, profile_name, model, base_policy_ref, \
                 upstream_command, upstream_args, upstream_env_names, updated_at, deny_set_ref, \
                 effort) VALUES ('carried', 'claude', 'claude', 'sonnet', 'summary', '{hylla}', \
                 '[\"serve\"]', '[\"SYNTHETIC_NAME\"]', '2020-01-01T00:00:00Z', \
                 'claude-summary', 'low')",
                (),
            )
            .await
            .expect("a route the shipped build held");
        let before = stored_routes(&early).await;
        assert_eq!(before.len(), 1, "the fixture carries the route");
        assert!(
            before[0].iter().all(Option::is_some),
            "every cell is set, uuid included, so a dropped one shows: {before:?}"
        );
        drop(early);

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        assert_eq!(
            table_column_list(db.conn(), "agent_routes").await,
            ROUTE_COLUMNS
        );
        assert_eq!(stored_routes(db.conn()).await, before);
        let mut rows = db
            .conn()
            .query(
                "SELECT max_turns FROM agent_routes WHERE agent_type = 'carried'",
                (),
            )
            .await
            .expect("max_turns");
        assert_eq!(
            rows.next()
                .expect("row")
                .get::<Option<i64>>(0)
                .expect("cell"),
            None,
            "a carried route declares no turn limit"
        );
        let read = db
            .routes_get("carried")
            .await
            .expect("get")
            .expect("present");
        assert_eq!(read.profile_name.as_deref(), Some("claude"));
        assert_eq!(read.max_turns, None);
        assert_eq!(
            route_schema_objects(db.conn()).await,
            [
                "agent_routes_uuid_mint",
                "agent_routes_uuid_required",
                "idx_agent_routes_uuid"
            ]
        );
        assert_every_uuid_mint_is_total(db.conn()).await;
        insert_route_shape(db.conn(), "fresh", Some("claude"), None, None, None)
            .await
            .expect("a new route");
        let mut rows = db
            .conn()
            .query(
                "SELECT uuid FROM agent_routes WHERE agent_type = 'fresh'",
                (),
            )
            .await
            .expect("uuid");
        assert!(
            rows.next()
                .expect("row")
                .get::<Option<String>>(0)
                .expect("cell")
                .is_some(),
            "the mint trigger gives a new route a uuid"
        );
        assert!(
            db.conn()
                .execute(
                    "UPDATE agent_routes SET uuid = NULL WHERE agent_type = 'carried'",
                    ()
                )
                .await
                .is_err(),
            "the guard trigger refuses a uuid set back to NULL"
        );
        drop(db);

        let reopened = crate::SettingsDb::open(&path).await.expect("reopen");
        let after = stored_routes(reopened.conn()).await;
        assert_eq!(
            after.iter().find(|r| r[0].as_deref() == Some("carried")),
            Some(&before[0]),
            "the carried route is kept on disk"
        );
    }

    /// A route naming a profile that is gone, which a file written with keys
    /// off can hold, is carried as it was; it does not refuse the whole file.
    #[tokio::test]
    async fn route_max_turns_step_keeps_a_route_whose_profile_is_gone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = v69_file(&path).await;
        early
            .execute_batch("PRAGMA foreign_keys = OFF")
            .await
            .expect("keys off");
        early
            .execute(
                "INSERT INTO agent_routes (agent_type, kind, profile_name, model, base_policy_ref, \
                 upstream_command, upstream_args, upstream_env_names, updated_at) \
                 VALUES ('orphan', 'claude', 'gone', 'sonnet', 'summary', 'hylla', '[]', '[]', \
                 '2020-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("a route whose profile is gone");
        let before = stored_routes(&early).await;
        drop(early);

        let db = crate::SettingsDb::open(&path)
            .await
            .expect("a route naming a gone profile does not refuse the file");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        assert_eq!(stored_routes(db.conn()).await, before);
    }

    /// A replay of the step on a rebuilt table changes nothing, and a replay
    /// that finds only the staging table renames it back with the uuid index
    /// and triggers in place.
    #[tokio::test]
    async fn route_max_turns_step_replays_cleanly() {
        let conn = Connection::open_in_memory().await.expect("open");
        migrate(&conn).await.expect("fresh");
        conn.execute(
            "INSERT INTO harness_profiles (name, argv, config_dir, output_mode, timeout_ms, \
             api_auth_mode, updated_at) VALUES ('claude', '[\"claude\"]', '/cfg', 'json', \
             120000, 'subscription', '2020-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("profile");
        insert_route_shape(&conn, "kept", Some("claude"), None, Some("low"), None)
            .await
            .expect("route");
        let before = stored_routes(&conn).await;
        let objects = route_schema_objects(&conn).await;
        assert_eq!(objects.len(), 3, "{objects:?}");

        run_step(&conn, ROUTE_MAX_TURNS_STEP - 1)
            .await
            .expect("a replay on the rebuilt table");
        assert_eq!(stored_routes(&conn).await, before);
        assert_eq!(route_schema_objects(&conn).await, objects);

        conn.execute_batch("ALTER TABLE agent_routes RENAME TO agent_routes_v70")
            .await
            .expect("the state between the drop and the rename");
        run_step(&conn, ROUTE_MAX_TURNS_STEP - 1)
            .await
            .expect("a replay that finds only the staging table");
        assert!(!table_present(&conn, "agent_routes_v70").await);
        assert_eq!(
            table_column_list(&conn, "agent_routes").await,
            ROUTE_COLUMNS
        );
        assert_eq!(stored_routes(&conn).await, before);
        assert_eq!(route_schema_objects(&conn).await, objects);
    }

    /// A file that began with only `settings` at version 1 reaches the step
    /// with an empty `agent_routes` and no `harness_profiles` table. It opens
    /// at the new version with the rebuilt table, its uuid index and triggers.
    #[tokio::test]
    async fn route_max_turns_step_rebuilds_an_empty_table_without_profiles() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        early
            .execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, \
                 value TEXT NOT NULL, updated_at TEXT NOT NULL); \
                 PRAGMA user_version = 1;",
            )
            .await
            .expect("a settings-only v1 file");
        for from in 1..ROUTE_MAX_TURNS_STEP - 1 {
            advance(&early, from).await.expect("shipped step");
        }
        assert_eq!(user_version(&early).await.expect("uv"), 69);
        assert!(
            table_present(&early, "agent_routes").await
                && !table_present(&early, "harness_profiles").await,
            "the step must meet routes without profiles, or this test proves nothing"
        );
        assert!(stored_routes(&early).await.is_empty());
        drop(early);

        let db = crate::SettingsDb::open(&path)
            .await
            .expect("an empty route table without profiles does not refuse the file");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        assert!(!table_present(db.conn(), "agent_routes_v70").await);
        assert_eq!(
            table_column_list(db.conn(), "agent_routes").await,
            ROUTE_COLUMNS
        );
        assert_eq!(
            route_schema_objects(db.conn()).await,
            [
                "agent_routes_uuid_mint",
                "agent_routes_uuid_required",
                "idx_agent_routes_uuid"
            ]
        );
    }

    /// The schema holds a route's shape on every write path: a profile or a
    /// turn limit, never both and never neither; an integer limit from 1 to
    /// `u32::MAX`; no effort
    /// and no deny set without a profile. Both allowed shapes insert, so each
    /// refusal is the rule and not a malformed statement.
    #[tokio::test]
    async fn agent_routes_checks_refuse_every_unruled_shape() {
        let db = crate::SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_harness_profiles()
            .await
            .expect("seed referents");
        let conn = db.conn();
        for (key, profile, max_turns, effort, deny) in [
            ("neither", None, None, None, None),
            ("both", Some("claude"), Some(5), None, None),
            ("zero", None, Some(0), None, None),
            ("negative", None, Some(-1), None, None),
            ("too large", None, Some(i64::from(u32::MAX) + 1), None, None),
            ("effort", None, Some(5), Some("low"), None),
            ("deny", None, Some(5), None, Some("claude-default")),
        ] {
            let err = insert_route_shape(conn, key, profile, max_turns, effort, deny)
                .await
                .expect_err("the schema must refuse this shape");
            assert!(
                err.to_string().contains("CHECK constraint failed"),
                "{key}: {err}"
            );
        }
        // A cell the integer column cannot convert keeps its own type, so the
        // limit's type is checked as well as its range.
        for (key, cell) in [("text", "'x'"), ("real", "5.5")] {
            let err = conn
                .execute(
                    &format!(
                        "INSERT INTO agent_routes (agent_type, kind, profile_name, model, \
                         base_policy_ref, upstream_command, upstream_args, upstream_env_names, \
                         updated_at, max_turns) VALUES ('{key}', 'k', NULL, 'm', 'policy', \
                         'hylla', '[]', '[]', '2020-01-01T00:00:00Z', {cell})"
                    ),
                    (),
                )
                .await
                .expect_err("the schema must refuse a turn limit that is not an integer");
            assert!(
                err.to_string().contains("CHECK constraint failed"),
                "{key}: {err}"
            );
        }
        insert_route_shape(conn, "largest", None, Some(i64::from(u32::MAX)), None, None)
            .await
            .expect("the largest limit the reader takes");
        conn.execute("DELETE FROM agent_routes WHERE agent_type = 'largest'", ())
            .await
            .expect("clear the bound probe");
        assert!(
            db.routes_list(None).await.expect("list").items.is_empty(),
            "a refused shape leaves no row"
        );

        insert_route_shape(conn, "harness", Some("claude"), None, Some("low"), None)
            .await
            .expect("a route with a profile and no turn limit");
        insert_route_shape(conn, "limited", None, Some(5), None, None)
            .await
            .expect("a route with a turn limit and no profile");
        let rows = conn
            .query(
                "SELECT agent_type FROM agent_routes ORDER BY agent_type",
                (),
            )
            .await
            .expect("keys");
        let mut keys = Vec::new();
        for row in rows {
            keys.push(row.get::<String>(0).expect("key"));
        }
        assert_eq!(keys, ["harness", "limited"]);
    }

    /// Puts a current file's `agent_routes` back in the shape a released build
    /// left at version 69, every row kept, through the frozen blocks.
    fn routes_back_to_v69() -> String {
        let uuid = v31_uuid_ddl("agent_routes").replace("abs(random()) % 4", "random() & 3");
        format!(
            "ALTER TABLE agent_routes RENAME TO agent_routes_current;
{DDL_V12}{DDL_V16}ALTER TABLE agent_routes ADD COLUMN uuid TEXT;
{DDL_ROUTE_EFFORT}INSERT INTO agent_routes ({ROUTE_COLUMNS_BEFORE_MAX_TURNS})
SELECT {ROUTE_COLUMNS_BEFORE_MAX_TURNS} FROM agent_routes_current;
DROP TABLE agent_routes_current;
{uuid}PRAGMA user_version = 69;
"
        )
    }

    /// A shipped route seeded before the step still reads as unedited after
    /// it: the rebuild carries the row as stored, and a route with no turn
    /// limit hashes as it did before the column existed.
    #[tokio::test]
    async fn a_shipped_route_reads_as_unedited_after_the_max_turns_step() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = crate::SettingsDb::open(&path).await.expect("open");
        let seeded = db.seed_default_agent_routes().await.expect("seed");
        assert!(
            seeded
                .inserted
                .contains(&"agent_routes/enrichment".to_owned()),
            "{seeded:?}"
        );
        // The hash an older build recorded, built by hand in the shape it
        // rendered: the bare profile name, effort only when declared, and no
        // turn limit key. The reseed compares the new rendering against it.
        let shipped = db
            .routes_get("enrichment")
            .await
            .expect("get")
            .expect("ships");
        let mut old_body = serde_json::json!({
            "kind": shipped.kind,
            "profile_name": shipped.profile_name.clone().expect("a shipped route names a profile"),
            "model": shipped.model,
            "base_policy_ref": shipped.base_policy_ref,
            "upstream_command": shipped.upstream_command,
            "upstream_args": shipped.upstream_args,
            "upstream_env_names": shipped.upstream_env_names,
            "deny_set_ref": shipped.deny_set_ref,
        });
        if let Some(effort) = &shipped.effort {
            old_body["effort"] = serde_json::Value::String(effort.clone());
        }
        let old_hash = crate::seed::canonical_hash(&old_body).expect("hash");
        db.conn()
            .execute(
                "UPDATE shipped_seed_rows SET seeded_hash = ?1 \
                 WHERE seed_set = 'agent_routes' AND seed_key = 'enrichment'",
                [old_hash.as_str()],
            )
            .await
            .expect("the hash an older build recorded");
        db.conn()
            .execute_batch(&routes_back_to_v69())
            .await
            .expect("the shape a released build left");
        assert!(
            !column_exists(db.conn(), "agent_routes", "max_turns")
                .await
                .expect("probe"),
            "the prior-version file must lack the column, or this test proves nothing"
        );
        drop(db);

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert!(
            column_exists(db.conn(), "agent_routes", "max_turns")
                .await
                .expect("probe"),
            "the step ran"
        );
        assert!(
            db.routes_get("enrichment").await.expect("get").is_some(),
            "the shipped route is carried"
        );
        let report = db.seed_default_agent_routes().await.expect("reseed");
        assert!(
            report.edited_kept.is_empty() && report.updated.is_empty(),
            "the carried shipped route must read as unedited: {report:?}"
        );
        // A reseed rewrites the record only when the stored row's hash differs
        // from it, so a kept record proves the new rendering matches the old.
        let mut rows = db
            .conn()
            .query(
                "SELECT seeded_hash FROM shipped_seed_rows \
                 WHERE seed_set = 'agent_routes' AND seed_key = 'enrichment'",
                (),
            )
            .await
            .expect("record");
        let recorded: String = rows
            .next()
            .expect("the shipped route keeps its record")
            .get(0)
            .expect("hash");
        assert_eq!(
            recorded, old_hash,
            "the step must not move a stored route's conffile hash"
        );
    }

    /// A file a released build left at the lagom-assets step gains the three
    /// status columns; the rust row that build seeded reads back declaring no
    /// status notifications, and the next seed moves it to the shipped body
    /// because it was never edited.
    #[tokio::test]
    async fn lsp_status_step_upgrades_a_shipped_rust_row() {
        assert_eq!(
            LAGOM_ASSET_NAMES_STEP, 39,
            "a shipped step number never moves"
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..LAGOM_ASSET_NAMES_STEP {
            advance(&early, from).await.expect("shipped step");
        }
        assert_eq!(user_version(&early).await.expect("uv"), 39);
        assert!(
            !column_exists(&early, "lsp_servers", "ready_signals")
                .await
                .expect("probe"),
            "a file the shipped build left at 39 carries no status columns"
        );
        early
            .execute(
                "INSERT INTO lsp_servers (language, command, args, root_markers, install_hint, \
                 updated_at) VALUES ('rust', 'rust-analyzer', '[]', \
                 '[\"Cargo.toml\",\"rust-project.json\"]', 'rustup component add rust-analyzer', \
                 '2020-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("the rust row the shipped build seeded");
        early
            .execute(
                "INSERT INTO shipped_seed_rows (seed_set, seed_key, seeded_at) \
                 VALUES ('lsp_servers', 'rust', '2020-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("its seed record, which carried no hash");
        drop(early);

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let carried = db.lsp_declaration("rust").await.expect("carried row reads");
        let primary = &carried.candidates()[0];
        assert!(
            primary.experimental_capabilities.is_none()
                && primary.ready_signals.is_empty()
                && primary.ready_failures.is_empty(),
            "a carried row declares nothing it did not: {primary:?}"
        );
        let report = db.seed_default_lsp_servers().await.expect("seed");
        assert!(report.updated.contains(&"rust".to_owned()), "{report:?}");
        let upgraded = db.lsp_declaration("rust").await.expect("rust");
        assert_eq!(upgraded.candidates()[0].ready_signals.len(), 1);
    }

    /// Installed builds carry files stamped 36 by the `env_names` step, so the
    /// artifact-type registry must come AFTER it or those files never get it.
    #[tokio::test]
    async fn artifact_types_step_runs_after_the_shipped_env_names_step() {
        assert_eq!(
            PROFILE_ENV_NAMES_STEP, 36,
            "a shipped step number never moves"
        );
        assert_eq!(ARTIFACT_TYPES_STEP, 37);
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let early = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..PROFILE_ENV_NAMES_STEP {
            advance(&early, from).await.expect("shipped step");
        }
        assert_eq!(user_version(&early).await.expect("uv"), 36);
        assert!(
            column_exists(&early, "harness_profiles", "env_names")
                .await
                .expect("probe"),
            "a file the shipped build left at 36 carries env_names"
        );
        assert!(
            !column_exists(&early, "artifact_types", "uuid")
                .await
                .expect("probe"),
            "a file the shipped build left at 36 carries no artifact_types table"
        );
        drop(early);

        let db = crate::SettingsDb::open(&path).await.expect("migrate");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        for table in [
            "artifact_types",
            "prompt_group_types",
            "artifact_type_default_prompt",
        ] {
            assert!(
                column_exists(db.conn(), table, "uuid")
                    .await
                    .expect("probe"),
                "upgrading a 36 file must add {table}"
            );
        }
    }

    async fn board_search_deadline_legacy_file(
        value: &JsonValue,
    ) -> (tempfile::TempDir, camino::Utf8PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let conn = Connection::open(path.as_std_path()).await.expect("open");
        for from in 0..TERMINAL_LIVENESS_STEP {
            advance(&conn, from).await.expect("shipped step");
        }
        assert_eq!(
            user_version(&conn).await.expect("legacy version"),
            TERMINAL_LIVENESS_STEP
        );
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES ('board.search', ?1, '2020-01-01T00:00:00Z')",
            [Value::Text(value.to_string())],
        )
        .await
        .expect("legacy board declaration");
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES ('deadline.control', '{\"keep\":true}', '2020-01-02T00:00:00Z')",
            (),
        )
        .await
        .expect("unrelated setting");
        drop(conn);
        (dir, path)
    }

    async fn board_search_deadline_setting_rows(
        conn: &Connection,
    ) -> Vec<(String, String, String, String)> {
        conn.query(
            "SELECT key, value, updated_at, uuid FROM settings
             WHERE key IN ('board.search', 'deadline.control', 'migration.board_search_deadline')
             ORDER BY key",
            (),
        )
        .await
        .expect("stored settings")
        .map(|row| {
            (
                row.get(0).expect("key"),
                row.get(1).expect("value"),
                row.get(2).expect("updated_at"),
                row.get(3).expect("uuid"),
            )
        })
        .collect()
    }

    fn board_search_deadline_legacy_declaration() -> JsonValue {
        serde_json::json!({
            "embeddings": true,
            "embedding_model": "user_model",
            "similarity_threshold": 0.37,
            "keyword_weight": 0.23,
            "vector_weight": 0.77
        })
    }

    #[tokio::test]
    async fn board_search_deadline_migration_fills_only_absent_field_from_shipped_definition() {
        let legacy = board_search_deadline_legacy_declaration();
        let (_dir, path) = board_search_deadline_legacy_file(&legacy).await;
        let conn = Connection::open(path.as_std_path())
            .await
            .expect("inspect legacy file");
        let before = board_search_deadline_setting_rows(&conn).await;
        drop(conn);

        let db = crate::SettingsDb::open(&path)
            .await
            .expect("migrate legacy file");
        let after = board_search_deadline_setting_rows(db.conn()).await;
        let row = after
            .iter()
            .find(|row| row.0 == "board.search")
            .expect("board row");
        let actual: JsonValue = serde_json::from_str(&row.1).expect("board JSON");
        let mut expected = legacy;
        expected["search_deadline_ms"] = serde_json::json!(10000);
        assert_eq!(
            actual, expected,
            "fill the deadline without replacing user choices"
        );
        assert_eq!(
            crate::shipped_board_search()
                .expect("shipped declaration")
                .search_deadline_ms,
            Some(10000),
            "the migration value must come from the shipped definition"
        );
        let old_row = before
            .iter()
            .find(|row| row.0 == "board.search")
            .expect("old board row");
        assert_eq!(row.3, old_row.3, "migration preserves row identity");
        assert_eq!(
            after.iter().find(|row| row.0 == "deadline.control"),
            before.iter().find(|row| row.0 == "deadline.control"),
            "unrelated setting stays byte-identical"
        );
        assert_eq!(
            user_version(db.conn()).await.expect("version"),
            SCHEMA_VERSION
        );
        assert!(
            user_version(db.conn()).await.expect("migrated version") > TERMINAL_LIVENESS_STEP,
            "append a versioned step"
        );
    }

    #[tokio::test]
    async fn board_search_deadline_migration_records_source_and_changed_rows_once() {
        let (_dir, path) =
            board_search_deadline_legacy_file(&board_search_deadline_legacy_declaration()).await;
        let db = crate::SettingsDb::open(&path)
            .await
            .expect("migrate legacy file");
        let before = board_search_deadline_setting_rows(db.conn()).await;
        let records: Vec<_> = before
            .iter()
            .filter(|row| row.0 == "migration.board_search_deadline")
            .collect();
        assert_eq!(records.len(), 1, "one visible migration record is required");
        let record: JsonValue = serde_json::from_str(&records[0].1).expect("record JSON");
        assert_eq!(record["source_definition"], "seed/board_search.json");
        assert_eq!(record["changed_rows"], 1);
        drop(db);

        let reopened = crate::SettingsDb::open(&path)
            .await
            .expect("reopen migrated file");
        assert_eq!(
            board_search_deadline_setting_rows(reopened.conn()).await,
            before,
            "reopening must not change the record, timestamps, UUIDs or settings"
        );
    }

    #[tokio::test]
    async fn board_search_deadline_migration_preserves_explicit_positive_value() {
        let mut legacy = board_search_deadline_legacy_declaration();
        legacy["search_deadline_ms"] = serde_json::json!(4321);
        let (_dir, path) = board_search_deadline_legacy_file(&legacy).await;
        let conn = Connection::open(path.as_std_path())
            .await
            .expect("inspect legacy file");
        let before = board_search_deadline_setting_rows(&conn).await;
        drop(conn);

        let db = crate::SettingsDb::open(&path)
            .await
            .expect("migrate explicit declaration");
        let after = board_search_deadline_setting_rows(db.conn()).await;
        for old in before {
            assert_eq!(after.iter().find(|row| row.0 == old.0), Some(&old));
        }
        assert_eq!(
            db.board_search()
                .await
                .expect("valid declaration")
                .expect("board row")
                .search_deadline_ms,
            Some(4321)
        );
    }

    #[tokio::test]
    async fn board_search_deadline_migration_preserves_malformed_present_values() {
        for malformed in [
            serde_json::json!(0),
            JsonValue::Null,
            serde_json::json!("10000"),
            serde_json::json!(true),
            serde_json::json!(-1),
            serde_json::json!(1.5),
        ] {
            let mut legacy = board_search_deadline_legacy_declaration();
            legacy["search_deadline_ms"] = malformed.clone();
            let (_dir, path) = board_search_deadline_legacy_file(&legacy).await;
            let conn = Connection::open(path.as_std_path())
                .await
                .expect("inspect legacy file");
            let before = board_search_deadline_setting_rows(&conn).await;
            drop(conn);

            let db = crate::SettingsDb::open(&path)
                .await
                .expect("open without repairing invalid choices");
            let after = board_search_deadline_setting_rows(db.conn()).await;
            for old in before {
                assert_eq!(
                    after.iter().find(|row| row.0 == old.0),
                    Some(&old),
                    "present malformed deadline {malformed} must not be overwritten"
                );
            }
            assert!(
                db.board_search().await.is_err(),
                "invalid deadline {malformed} stays loud"
            );
        }
    }

    /// Every schema object's stored SQL, in name order.
    async fn schema_text(conn: &Connection) -> Vec<String> {
        let rows = conn
            .query(
                "SELECT coalesce(sql, '') FROM sqlite_schema ORDER BY type, name",
                (),
            )
            .await
            .expect("schema");
        let mut out = Vec::new();
        for row in rows {
            out.push(row.get(0).expect("text"));
        }
        out
    }
}
