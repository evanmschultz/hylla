//! Headless harness runner: profile, rundir, spawn, adapters,
//! parse, gate. The shipped default profiles are hylla-settings' `seed/harness_profiles.json`.
//!
//! ## Settings boundary (unit H8)
//!
//! This crate owns the [`profile::HarnessProfile`] type + its validation;
//! `hylla-settings` (a sibling crate) owns the `settings.db` relational table that
//! persists harness tuples. **No crate dependency crosses either direction** — `hylla-harness`
//! does not depend on `hylla-settings` or `hylla-config`, and `hylla-settings` does not depend on
//! this crate's Rust types. The two sides are wired exclusively through typed `serde`
//! (de)serialization: see [`settings_boundary`] for the canonical `HarnessProfile ⇄
//! serde_json::Value` conversion fns a higher wiring layer (bin/service/glue crate) calls.
//!
//! Env resolution follows the same no-cross-dep discipline: this crate reads no `std::env`
//! anywhere (`hylla-config` is the sole env authority per the workspace invariant); every caller
//! — including whatever wires `hylla-settings` rows into a spawned [`profile::HarnessProfile`] —
//! injects an already-resolved `env` map rather than asking this crate to resolve one.

pub mod adapters;
pub mod deny;
pub mod gate;
pub mod lagom_gate;
pub mod outcome;
pub mod parse;
#[cfg(target_os = "macos")]
pub mod proc_probe;
pub mod profile;
pub mod promote;
pub mod rundir;
pub mod seed;
pub mod settings_boundary;
pub mod spawn;
pub mod workflow;

pub use adapters::{
    AdapterError, ArgOrigin, ClaudeAdapter, CodexAdapter, HarnessAdapter, HarnessKind, OmpAdapter,
    PreparedSpawn, SeedFile, adapter_for,
};
pub use deny::{
    BuiltinDenySet, DenySetDocument, FLOOR_ENV_SWITCH_ON, FLOOR_ENV_SWITCHES, FloorEnvError,
};
pub use gate::{
    AuthorityAdmission, CardReach, CardScope, CompiledOverlay, CorpusScope, GateError, MintRecord,
    MintedGate, NODE_PIN_ARG, NodeScope, PersistedMint, Policy, RecordDigest,
    RecordDigestFormError, ResolvedPolicy, RouteScope, SessionScope, SnapshotPin, SpawnScope,
    ToolDef, UpstreamCommand, compile_authority_overlay, compile_session_overlay, kept_tools,
    load_mint, load_mint_checked, materialize_authority_upstream, mint_and_seed, mint_gate,
    persist_mint, refire, seed_mcp_config, verify_authority_pins, verify_narrows,
    verify_session_pins, verify_upstream_authority,
};
pub use lagom_gate::{
    GATE_ACTION, GATE_SUBCOMMAND, GateInvocation, GateProgram, LagomGateError, gate_args,
    gate_invocation, serve_gate,
};
pub use outcome::{CapturedStderr, OutcomeError, OutcomeStatus, RunEvent, RunOutcome, Usage};
pub use parse::{ClaudeJsonParser, CodexJsonlParser, TextParser, parser_for_mode};
pub use profile::{
    ApiConfig, AuthMode, ConfigSeed, HarnessProfile, HarnessProfileError, OutputMode,
};
pub use promote::{
    PromoteError, RecoveryReport, promote_on_completion, recover_pending_promotions,
};
pub use rundir::{
    ExtraSeedError, ExtraSeedFile, RunDir, RunDirError, SeededRunDir, SpawnSpec, fresh_run_id,
};
pub use seed::{SensitiveCopy, SensitiveCopyError, SpawnCredentials};
pub use settings_boundary::{from_settings_json, to_settings_json};
pub use spawn::{
    CapturedRun, ChildEnd, ChildFate, GroupSeen, LineParser, RawLineParser, SpawnEngine,
    SpawnError, SpawnRequest, TracedRun, TranscriptCapture, TranscriptOptions,
};
pub use workflow::{
    AgentRoute, AgentRunEnd, PreparedAgentRun, WorkflowAgentSpawner, WorkflowSpawnError,
};
