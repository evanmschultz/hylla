//! lagom gatekeeper seam (unit H6) — the per-spawn mint → persist → refire
//! lifecycle over lagom's narrow-only projection engine (SPEC §14.1;
//! §1.1.28-29 sandboxed spawns).
//!
//! Every harness spawn gets an EPHEMERAL sealed MCP projection: a sealed
//! integrator `base` policy (the ceiling every role starts from —
//! `packaging/lagom/{researcher,enrichment,gdd-editor}.toml`) narrowed by an
//! optional per-agent `overlay`, resolved once via [`lagom_core::mint`] into a
//! [`MintRecord`]. The record is persisted to `<rundir>/lagom/mint.json` so the
//! run is **refirable** — [`refire`] reproduces the exact projection
//! byte-for-byte even after the on-disk config drifts (SPEC §8.2). The seeded
//! `.mcp.json` entry references ONLY that per-run minted record (never the
//! shared packaging TOML), so a spawn can never inherit a wider surface than the
//! one minted for it.
//!
//! **Boundary.** This module accepts a pre-built `base: &Policy` and an optional
//! pre-built `overlay: &Policy`. Loading `base` from `packaging/lagom/*.toml`
//! (lagom's flat human TOML surface) is the canonical `lagom_config::load`'s job
//! — a dep the workflow lane wires in; the recipe→overlay compiler is likewise
//! the workflow lane's. This crate stays on `lagom-core` (transport-less, pure)
//! so the gate seam is testable with zero I/O beyond the run-dir writes.
//!
//! **Narrow-only, two ways.** (1) [`mint_gate`] surfaces any *widening* overlay
//! as a typed [`GateError::Widen`] (lagom's `merge` IS the sandbox enforcement,
//! SPEC §5.2). (2) [`verify_narrows`] is a defense-in-depth pre-serve check: it
//! projects both policies against the live upstream `tools/list` and asserts the
//! minted surface is a subset of the base surface, catching any widening a
//! hand-built [`MintRecord`] might smuggle past the merge gate.

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::io::AsyncWriteExt;

use crate::rundir::SeededRunDir;

use lagom_core::{ArgPolicy, DriftError, ToolPolicy, merge, mint, project, validate};
pub use lagom_core::{MintRecord, Policy, ResolvedPolicy, ToolDef, UpstreamCommand, refire};

/// Filename of the persisted mint record inside `<rundir>/lagom/`.
const MINT_FILE: &str = "mint.json";

/// The lagom binary a seeded `.mcp.json` entry launches (wraps the upstream
/// `hylla serve` child; SPEC §14.1 isolation).
const LAGOM_CMD: &str = "lagom";

/// Failures across the mint → persist → refire → verify lifecycle. Typed
/// variants (never string-matched) per the workspace error policy; callers
/// branch on the kind (HYLLA.md §8).
#[derive(Debug, Error)]
pub enum GateError {
    /// The overlay attempted to *widen* the sealed base (re-keep a dropped tool,
    /// loosen a constraint, unpin an arg). This IS the sandbox enforcement —
    /// widening is rejected at mint time (SPEC §5.2). Wraps lagom's
    /// [`lagom_core::MergeError`].
    #[error("overlay widens sealed base policy: {0}")]
    Widen(#[from] lagom_core::MergeError),

    /// Defense-in-depth: the minted projection exposes a downstream tool the base
    /// projection does not — a narrow-only violation [`verify_narrows`] caught
    /// against the live upstream surface before serve. Carries the offending
    /// tool name(s).
    #[error("minted projection widens base surface; extra tool(s): {0}")]
    ProjectionWidens(String),

    /// Serializing the [`MintRecord`] to JSON failed (should be infallible for a
    /// well-formed record; surfaced rather than unwrapped).
    #[error("serializing mint record: {0}")]
    Serialize(#[source] serde_json::Error),

    /// Writing the mint record to `<rundir>/lagom/mint.json` failed.
    #[error("persisting mint record to {path}: {source}")]
    Persist {
        /// The record path that failed to write.
        path: Utf8PathBuf,
        /// The underlying I/O error.
        #[source]
        source: std::io::Error,
    },

    /// Reading a persisted mint record from disk failed.
    #[error("reading mint record {path}: {source}")]
    Read {
        /// The record path that failed to read.
        path: Utf8PathBuf,
        /// The underlying I/O error.
        #[source]
        source: std::io::Error,
    },

    /// A persisted mint record was not valid [`MintRecord`] JSON.
    #[error("parsing mint record {path}: {source}")]
    Parse {
        /// The record path whose contents were malformed.
        path: Utf8PathBuf,
        /// The underlying JSON error.
        #[source]
        source: serde_json::Error,
    },

    /// A required [`SpawnScope`] identity field was empty. Fail-loud: an empty
    /// artifact/branch/workflow id would pin the spawn to nothing (HYLLA.md
    /// fail-loud rule).
    #[error("empty authority scope field `{field}`")]
    EmptyScopeField {
        /// The offending field name.
        field: &'static str,
    },

    /// A [`SnapshotPin::Latest`] reached the compiler. `@LATEST` MUST be resolved
    /// to a concrete snapshot BEFORE minting (a dynamic ceiling in a mint would
    /// defeat the authority pin, SPEC §3.1.3 / HYLLA.md §14.1) — never silently
    /// pinned as a live head.
    #[error("unresolved @LATEST snapshot in authority mint: resolve to a concrete snapshot first")]
    UnresolvedLatest,

    /// A KEPT tool exposes SOME but not ALL of the required authority triple
    /// (`artifact_id`, `branch`, `version_pin`) — a partial tuple is a scope
    /// hole (an unpinned dimension the agent could widen), fail-loud at mint
    /// (AC2). Names the present + missing args.
    #[error(
        "kept tool `{tool}` exposes partial authority tuple: present {present:?}, missing {missing:?}"
    )]
    PartialAuthorityTool {
        /// The offending kept tool name.
        tool: String,
        /// Which required authority args the tool DOES expose.
        present: Vec<&'static str>,
        /// Which required authority args are MISSING (the scope hole).
        missing: Vec<&'static str>,
    },

    /// The live upstream schema drifted from the compiled authority overlay: a
    /// pinned arg vanished or changed type. Wraps lagom's [`validate`] drift
    /// findings (never a silent forward of a broken pin, SPEC §5.3).
    #[error("authority overlay drifts from live upstream schema: {0}")]
    SchemaDrift(String),

    /// A persisted [`MintRecord`]'s authority pins DIFFER from the intended pins
    /// the compiler produced for the same [`SpawnScope`] — the mint was tampered
    /// or the compiler is non-deterministic. Defense-in-depth sibling to
    /// [`verify_narrows`] (AC4): drift between intended pins and the persisted
    /// record is a typed refusal, never a trusted-as-is serve.
    #[error(
        "authority pin drift on tool `{tool}` arg `{arg}`: expected pin {expected}, found {found}"
    )]
    AuthorityDrift {
        /// The tool whose pin drifted.
        tool: String,
        /// The authority arg whose pin drifted.
        arg: &'static str,
        /// The pin value the compiler intended (JSON).
        expected: String,
        /// What the persisted record actually carried.
        found: String,
    },
}

/// A minted, persisted, seed-ready gate for one spawn — the bundle
/// [`mint_and_seed`] returns.
///
/// Groups the three artifacts a spawn needs: the [`MintRecord`] (provenance +
/// resolved policy), the on-disk `mint.json` path it was persisted to, and the
/// `.mcp.json` `mcpServers` seed referencing that path. Feed [`Self::mcp_seed`]
/// straight into a profile's [`crate::profile::ConfigSeed::mcp_seed`].
#[derive(Debug, Clone)]
pub struct MintedGate {
    /// The resolved projection + provenance minted for this spawn.
    pub record: MintRecord,
    /// Absolute path the record was persisted to (`<rundir>/lagom/mint.json`).
    pub record_path: Utf8PathBuf,
    /// The `{"mcpServers": {…}}` seed referencing ONLY [`Self::record_path`].
    pub mcp_seed: Value,
}

/// Mint an ephemeral projection for one spawn: narrow `base` by an optional
/// `overlay`, recording provenance for refire (SPEC §8.1-8.2).
///
/// A *widening* overlay is rejected as [`GateError::Widen`] — the sandbox
/// enforcement (SPEC §5.2). Deterministic: identical inputs mint a
/// byte-identical [`MintRecord`], the precondition [`refire`] relies on.
pub fn mint_gate(
    run_id: impl Into<String>,
    base: &Policy,
    overlay: Option<&Policy>,
    upstream: UpstreamCommand,
) -> Result<MintRecord, GateError> {
    Ok(mint(run_id, base, overlay, upstream)?)
}

/// Persist a [`MintRecord`] to `<rundir>/lagom/mint.json` (created + fsynced),
/// returning its path (SPEC §8.2).
///
/// `run` is a [`SeededRunDir`] by type-state, so `lagom/` provably exists (unit
/// H2) — this never races a half-created tree. Written pretty for auditability;
/// the refire roundtrip is byte-identical at the [`ResolvedPolicy`] layer
/// regardless of on-disk formatting.
pub async fn persist_mint(
    run: &SeededRunDir,
    record: &MintRecord,
) -> Result<Utf8PathBuf, GateError> {
    let path = run.lagom().join(MINT_FILE);
    let bytes = serde_json::to_vec_pretty(record).map_err(GateError::Serialize)?;
    let persist_err = |source: std::io::Error| GateError::Persist {
        path: path.clone(),
        source,
    };
    let mut file = tokio::fs::File::create(path.as_std_path())
        .await
        .map_err(persist_err)?;
    file.write_all(&bytes).await.map_err(persist_err)?;
    // fsync: the seeded `.mcp.json` will point `lagom refire` at this record, so
    // it must be durable before the spawn that reads it can run.
    file.sync_all().await.map_err(persist_err)?;
    Ok(path)
}

/// Load a [`MintRecord`] persisted by [`persist_mint`] (the refire input,
/// SPEC §8.2).
pub async fn load_mint(path: impl AsRef<Utf8Path>) -> Result<MintRecord, GateError> {
    let path = path.as_ref();
    let bytes = tokio::fs::read(path.as_std_path())
        .await
        .map_err(|source| GateError::Read {
            path: path.to_path_buf(),
            source,
        })?;
    serde_json::from_slice(&bytes).map_err(|source| GateError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

/// Assert the minted policy's projected surface is a SUBSET of the base's —
/// narrow-only, checked against the live upstream `tools/list` (SPEC §5.2,
/// §5.3).
///
/// Defense-in-depth beyond [`mint_gate`]'s merge gate: projects `base` and
/// `minted` against the same probed `upstream` surface and errors
/// ([`GateError::ProjectionWidens`]) if the minted projection exposes any
/// downstream (post-rename) tool name the base projection does not. A pass means
/// the minted surface can never let an agent *see* a tool the sealed ceiling
/// dropped.
pub fn verify_narrows(
    upstream: &[ToolDef],
    base: &Policy,
    minted: &Policy,
) -> Result<(), GateError> {
    let base_names: BTreeSet<String> = project(upstream, base)
        .into_iter()
        .map(|d| d.name)
        .collect();
    let extra: Vec<String> = project(upstream, minted)
        .into_iter()
        .map(|d| d.name)
        .filter(|name| !base_names.contains(name))
        .collect();
    if extra.is_empty() {
        Ok(())
    } else {
        Err(GateError::ProjectionWidens(extra.join(", ")))
    }
}

/// Build the `.mcp.json` `mcpServers` seed for a minted spawn: a single entry
/// keyed by `server_name` launching `lagom refire --record <mint.json> --
/// <upstream>` (SPEC §14.1).
///
/// **Refire, not `serve --config`.** The per-run artifact is a [`MintRecord`]
/// (JSON), not a `lagom.toml`; only `lagom refire --record` consumes it, and
/// only refire reproduces the minted projection byte-for-byte (`serve --config`
/// re-resolves + drift-validates against the live upstream, which is not the
/// byte-identical guarantee this seam promises — SPEC §8.2). The trailing `--`
/// upstream is the record's own recorded launch command, passed explicitly so
/// the entry is self-documenting and the binary is relocatable.
///
/// The result shape (`{"mcpServers": {<name>: {"command", "args"}}}`) is exactly
/// what [`crate::profile::ConfigSeed::mcp_seed`] carries and the harness adapters
/// consume — references ONLY `mint_record_path`, never a shared packaging file.
pub fn seed_mcp_config(
    server_name: &str,
    mint_record_path: &Utf8Path,
    upstream: &UpstreamCommand,
) -> Value {
    let mut args: Vec<Value> = vec![
        json!("refire"),
        json!("--record"),
        json!(mint_record_path.as_str()),
        json!("--"),
        json!(upstream.command),
    ];
    args.extend(upstream.args.iter().map(|a| json!(a)));
    json!({
        "mcpServers": {
            server_name: {
                "command": LAGOM_CMD,
                "args": args,
            }
        }
    })
}

/// One-call gate for a spawn: mint `base`↓`overlay`, persist to
/// `<rundir>/lagom/mint.json`, and build the refire seed referencing it.
///
/// Returns a [`MintedGate`] bundling the record, its path, and the
/// `mcpServers` seed. Widening overlays fail as [`GateError::Widen`] before any
/// disk write. The narrow-only projection check ([`verify_narrows`]) stays a
/// SEPARATE caller step because it needs the live upstream `tools/list`, probed
/// at spawn — not available here.
pub async fn mint_and_seed(
    run: &SeededRunDir,
    run_id: impl Into<String>,
    base: &Policy,
    overlay: Option<&Policy>,
    upstream: UpstreamCommand,
    server_name: &str,
) -> Result<MintedGate, GateError> {
    let record = mint_gate(run_id, base, overlay, upstream)?;
    let record_path = persist_mint(run, &record).await?;
    let mcp_seed = seed_mcp_config(server_name, &record_path, &record.resolved.upstream);
    Ok(MintedGate {
        record,
        record_path,
        mcp_seed,
    })
}

// ---------------------------------------------------------------------------
// Authority mint compiler (unit G14-D, SPEC §3.1.3 / HYLLA.md §14.1)
// ---------------------------------------------------------------------------
//
// Turns a per-spawn [`SpawnScope`] into a lagom OVERLAY that pins the authority
// triple (`artifact_id`, `branch`, `version_pin`) as FIXED tool args on every
// KEPT authority-shaped tool. Minting policies right IS the authority model: a
// pinned arg is removed from the agent-visible schema and re-injected on every
// call (lagom `project`/`rewrite`), so a bound agent structurally CANNOT read
// another artifact/branch or a different snapshot — it cannot even FORM the
// call. The sealed role TOMLs (`packaging/lagom/*.toml`) stay capability
// CEILINGS; runtime authority lives ONLY in this overlay + the persisted
// [`MintRecord`].

/// Wire arg name of the pinned artifact identity (matches the enforcement tools'
/// `artifact_id` param, G14-B3).
const ARG_ARTIFACT_ID: &str = "artifact_id";
/// Wire arg name of the pinned branch identity.
const ARG_BRANCH: &str = "branch";
/// Wire arg name of the pinned snapshot ceiling/base (CLI/wire spelling
/// `snapshot:<N>`, matching `hylla-mcp` `VersionPin`).
const ARG_VERSION_PIN: &str = "version_pin";
/// Wire arg name of the optional diff window — the authority CEILING GUARD.
const ARG_VERSION_RANGE: &str = "version_range";
/// The three args that TOGETHER pin a bound read; an authority-shaped tool must
/// expose ALL or NONE (a partial subset is a scope hole → fail-loud).
const AUTHORITY_REQUIRED: [&str; 3] = [ARG_ARTIFACT_ID, ARG_BRANCH, ARG_VERSION_PIN];

/// The snapshot ceiling a mint pins a spawn to. `@LATEST` is a CALLER-resolved
/// placeholder: [`Self::Latest`] reaching [`compile_authority_overlay`] is
/// fail-loud [`GateError::UnresolvedLatest`] — a mint pins a CONCRETE snapshot
/// only (a live head in a mint would defeat the pin, SPEC §3.1.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotPin {
    /// A concrete ingest-count snapshot — the ONLY form a mint accepts.
    Concrete(i64),
    /// `@LATEST`, unresolved — MUST be resolved to a concrete snapshot before
    /// minting; rejected by the compiler.
    Latest,
}

/// The per-spawn authority a mint pins: ONE workflow, ONE artifact+branch, ONE
/// concrete snapshot ceiling. Compiled into a lagom overlay by
/// [`compile_authority_overlay`]; the overlay pins these as fixed tool args so
/// the bound agent cannot widen any dimension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnScope {
    /// The workflow this spawn belongs to (provenance / mint identity).
    pub workflow_id: String,
    /// The single artifact id the spawn may read (identity key, non-empty).
    pub artifact_id: String,
    /// The single branch the spawn may read (identity key, non-empty).
    pub branch: String,
    /// The concrete snapshot ceiling/base — [`SnapshotPin::Latest`] is rejected.
    pub snapshot: SnapshotPin,
}

/// A lagom capability the compiler NEEDED but lagom v0.1.0 cannot express. Per
/// the standing "we OWN lagom — fix it, never work around it" rule (AC3), the
/// gap is SURFACED as a typed value carried in [`CompiledOverlay::capability_gaps`]
/// (never patched over with a hylla-side regex/wrapper). It is a typed
/// [`std::error::Error`] so a caller may log/escalate it verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error(
    "lagom v0.1.0 cannot {capability} for arg `{arg}` on kept tool `{tool}`; \
     that dimension stays enforced by {fallback}"
)]
pub struct CapabilityGap {
    /// The kept tool the missing capability was needed on.
    pub tool: String,
    /// The authority arg the missing capability was needed for.
    pub arg: &'static str,
    /// The EXACT lagom capability that is missing.
    pub capability: &'static str,
    /// Where authority for this dimension is enforced instead (so the gap is a
    /// documented defense-in-depth hole, not an unguarded one).
    pub fallback: &'static str,
}

/// The compiled per-spawn authority overlay + any surfaced [`CapabilityGap`]s.
///
/// [`Self::overlay`] narrows the sealed base by pinning the authority triple on
/// every kept authority-shaped tool; feed it to [`mint_gate`]/[`mint_and_seed`]
/// as the `overlay`. [`Self::capability_gaps`] is the AC3 report surface — a
/// non-empty list means a lagom capability was missing (e.g. pin-to-absent for
/// `version_range`) and the caller should record/escalate it.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledOverlay {
    /// The narrowing overlay pinning the authority triple.
    pub overlay: Policy,
    /// Missing-lagom-capability findings (AC3) — surfaced, never worked around.
    pub capability_gaps: Vec<CapabilityGap>,
}

/// Which authority shape a tool's live schema exposes.
enum AuthorityShape {
    /// Exposes none of the authority triple — not an authority tool, skipped.
    None,
    /// Exposes all three required args — pin them.
    Full,
    /// Exposes a partial subset — a scope hole, fail-loud.
    Partial {
        present: Vec<&'static str>,
        missing: Vec<&'static str>,
    },
}

/// Whether a tool's JSON-Schema `properties` object declares `arg`.
fn schema_has_arg(schema: &Value, arg: &str) -> bool {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .is_some_and(|props| props.contains_key(arg))
}

/// Classify a tool's live schema by which authority-triple args it exposes.
fn classify_authority(schema: &Value) -> AuthorityShape {
    let present: Vec<&'static str> = AUTHORITY_REQUIRED
        .into_iter()
        .filter(|arg| schema_has_arg(schema, arg))
        .collect();
    // A `version_range` with no triple is itself a partial authority surface (a
    // window with nothing to pin) — treat it as present so it fails loud.
    let range_only = present.is_empty() && schema_has_arg(schema, ARG_VERSION_RANGE);
    match present.len() {
        0 if !range_only => AuthorityShape::None,
        3 => AuthorityShape::Full,
        _ => {
            let missing: Vec<&'static str> = AUTHORITY_REQUIRED
                .into_iter()
                .filter(|arg| !present.contains(arg))
                .collect();
            AuthorityShape::Partial { present, missing }
        }
    }
}

/// Build the pinned [`ToolPolicy`] for one authority-shaped tool: the triple is
/// [`ArgPolicy::Pin`]ned to the scope's fixed values.
fn pinned_tool_policy(artifact_id: &str, branch: &str, version_pin: &str) -> ToolPolicy {
    let mut args: BTreeMap<String, ArgPolicy> = BTreeMap::new();
    args.insert(
        ARG_ARTIFACT_ID.to_string(),
        ArgPolicy::Pin(json!(artifact_id)),
    );
    args.insert(ARG_BRANCH.to_string(), ArgPolicy::Pin(json!(branch)));
    args.insert(
        ARG_VERSION_PIN.to_string(),
        ArgPolicy::Pin(json!(version_pin)),
    );
    ToolPolicy {
        args,
        ..Default::default()
    }
}

/// Compile a [`SpawnScope`] into a narrowing lagom overlay that pins the
/// authority triple on every KEPT authority-shaped tool (AC1).
///
/// - `scope` — the per-spawn authority; a [`SnapshotPin::Latest`] or an empty
///   identity field fails loud BEFORE any policy work.
/// - `base` — the sealed role ceiling (`packaging/lagom/*.toml` loaded to a
///   [`Policy`]); its kept set (via real lagom [`project`]) scopes which tools
///   get pinned. Left sealed — runtime authority is the overlay only (AC5).
/// - `upstream` — the LIVE `tools/list` [`ToolDef`]s; the compiler reads their
///   schemas to detect the authority shape (AC2) and lagom [`validate`] confirms
///   every pin references a real, correctly-typed arg.
///
/// `version_pin` is pinned to the CONCRETE `snapshot:<N>` wire spelling — never
/// `@LATEST`. `version_range` (the ceiling guard) is NOT pinned: the strict
/// posture is pin-to-absent, which lagom v0.1.0's [`ArgPolicy`] cannot express
/// (Pin injects a value, cannot OMIT an optional arg), so that gap is SURFACED
/// as a [`CapabilityGap`] (AC3) — the runtime `authority_gate::resolve_bounded_read`
/// remains its enforcement (`upper <= pin`, never clamped).
///
/// # Errors
/// - [`GateError::EmptyScopeField`] / [`GateError::UnresolvedLatest`] — bad scope.
/// - [`GateError::PartialAuthorityTool`] — a kept tool exposes a partial triple.
/// - [`GateError::Widen`] — the overlay somehow widens the base (never for pins).
/// - [`GateError::SchemaDrift`] — a pin references a vanished/mistyped arg.
pub fn compile_authority_overlay(
    scope: &SpawnScope,
    base: &Policy,
    upstream: &[ToolDef],
) -> Result<CompiledOverlay, GateError> {
    require_non_empty("workflow_id", &scope.workflow_id)?;
    require_non_empty("artifact_id", &scope.artifact_id)?;
    require_non_empty("branch", &scope.branch)?;
    let snapshot = match scope.snapshot {
        SnapshotPin::Concrete(n) => n,
        SnapshotPin::Latest => return Err(GateError::UnresolvedLatest),
    };
    let version_pin = format!("snapshot:{snapshot}");

    // Kept set = the base's projected surface (real lagom project). Only tools
    // the sealed ceiling actually exposes get pinned; dropped tools stay dropped.
    let kept: BTreeSet<String> = project(upstream, base)
        .into_iter()
        .map(|d| d.name)
        .collect();

    let mut overlay = Policy {
        default_presence: base.default_presence,
        tools: BTreeMap::new(),
    };
    let mut capability_gaps = Vec::new();

    for tool in upstream {
        if !kept.contains(&tool.name) {
            continue;
        }
        match classify_authority(&tool.input_schema) {
            AuthorityShape::None => {}
            AuthorityShape::Partial { present, missing } => {
                return Err(GateError::PartialAuthorityTool {
                    tool: tool.name.clone(),
                    present,
                    missing,
                });
            }
            AuthorityShape::Full => {
                overlay.tools.insert(
                    tool.name.clone(),
                    pinned_tool_policy(&scope.artifact_id, &scope.branch, &version_pin),
                );
                if schema_has_arg(&tool.input_schema, ARG_VERSION_RANGE) {
                    capability_gaps.push(CapabilityGap {
                        tool: tool.name.clone(),
                        arg: ARG_VERSION_RANGE,
                        capability: "pin an optional arg to ABSENT (ArgPolicy::Pin injects a value, it cannot omit an arg)",
                        fallback: "authority_gate::resolve_bounded_read (version_range upper <= pin, never clamped)",
                    });
                }
            }
        }
    }

    // Defense-in-depth via real lagom fns: merge proves narrow-only; validate
    // proves every pin references a real, correctly-typed arg on the live surface
    // (AC2 "via lagom validate"). A hand-built overlay could otherwise smuggle a
    // pin onto a vanished arg — caught loud here, never forwarded.
    let merged = merge(base, &overlay)?;
    validate(&merged, upstream).map_err(|errs| GateError::SchemaDrift(join_drift(&errs)))?;

    Ok(CompiledOverlay {
        overlay,
        capability_gaps,
    })
}

/// Verify a persisted [`MintRecord`]'s authority pins MATCH the pins the compiler
/// intends for `scope` — the arg-policy sibling to [`verify_narrows`] (AC4).
///
/// [`verify_narrows`] checks projected tool NAMES survived; this checks the
/// authority ARG PINS survived. Recompiles the intended overlay, merges it onto
/// `base`, and asserts every intended [`ArgPolicy::Pin`] is present + identical
/// in `record.resolved.policy`. Any divergence (a dropped, changed, or
/// non-`Pin` arg) is [`GateError::AuthorityDrift`] — a tampered or drifted mint
/// never serves trusted-as-is.
///
/// # Errors
/// - [`GateError::AuthorityDrift`] — a persisted pin differs from the intended.
/// - Any [`compile_authority_overlay`] error (bad scope / partial tool / drift).
pub fn verify_authority_pins(
    scope: &SpawnScope,
    base: &Policy,
    upstream: &[ToolDef],
    record: &MintRecord,
) -> Result<(), GateError> {
    let intended = compile_authority_overlay(scope, base, upstream)?;
    let expected = merge(base, &intended.overlay)?;
    for (tool, tp) in &expected.tools {
        for arg in AUTHORITY_REQUIRED {
            let Some(ArgPolicy::Pin(want)) = tp.args.get(arg) else {
                continue;
            };
            let found = record
                .resolved
                .policy
                .tools
                .get(tool)
                .and_then(|t| t.args.get(arg));
            match found {
                Some(ArgPolicy::Pin(have)) if have == want => {}
                other => {
                    return Err(GateError::AuthorityDrift {
                        tool: tool.clone(),
                        arg,
                        expected: want.to_string(),
                        found: describe_arg(other),
                    });
                }
            }
        }
    }
    Ok(())
}

/// Fail-loud guard: a required identity field must be non-empty.
fn require_non_empty(field: &'static str, value: &str) -> Result<(), GateError> {
    if value.is_empty() {
        Err(GateError::EmptyScopeField { field })
    } else {
        Ok(())
    }
}

/// Render a set of lagom [`DriftError`]s into one message for
/// [`GateError::SchemaDrift`].
fn join_drift(errs: &[DriftError]) -> String {
    errs.iter()
        .map(|e| e.message.clone())
        .collect::<Vec<_>>()
        .join("; ")
}

/// Describe the actually-found arg policy for an [`GateError::AuthorityDrift`]
/// message (never panics on a `None`/non-`Pin`).
fn describe_arg(found: Option<&ArgPolicy>) -> String {
    match found {
        None => "absent".to_string(),
        Some(ArgPolicy::Pin(v)) => format!("pin {v}"),
        Some(other) => format!("non-pin {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rundir::RunDir;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    /// Sealed base keeping only `search` (`hylla_search` stand-in); everything
    /// else dropped — the researcher-role ceiling shape.
    fn sealed_base() -> Policy {
        serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "search": { "presence": "keep" } }
        }))
        .unwrap()
    }

    /// Legal narrowing overlay: additionally drop `search` (narrower still).
    fn narrowing_overlay() -> Policy {
        serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "search": { "presence": "drop" } }
        }))
        .unwrap()
    }

    /// Illegal widening overlay: re-key a dropped-by-default tool to `keep`.
    fn widening_overlay() -> Policy {
        serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "ingest": { "presence": "keep" } }
        }))
        .unwrap()
    }

    fn upstream() -> UpstreamCommand {
        UpstreamCommand {
            command: "hylla".into(),
            args: vec!["serve".into()],
            env: vec![],
        }
    }

    /// Two upstream tools; a sealed base keeps `search` only, so the base
    /// projection = {search} and any minted projection must stay within it.
    fn upstream_defs() -> Vec<ToolDef> {
        vec![
            ToolDef::new("search", Some("Search.".into()), json!({"type": "object"})),
            ToolDef::new("ingest", Some("Ingest.".into()), json!({"type": "object"})),
        ]
    }

    async fn seeded() -> (tempfile::TempDir, SeededRunDir) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = camino::Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
        let run = RunDir::new(&base, "run-gate-1").seed().await.expect("seed");
        (tmp, run)
    }

    #[test]
    fn mint_gate_narrows_base_with_overlay() {
        let record =
            mint_gate("r", &sealed_base(), Some(&narrowing_overlay()), upstream()).unwrap();
        assert_eq!(
            record.resolved.policy.tools["search"].presence,
            Some(lagom_core::Presence::Drop)
        );
        assert_eq!(record.resolved.upstream, upstream());
    }

    #[test]
    fn mint_gate_rejects_widening_overlay_as_typed_error() {
        let err =
            mint_gate("r", &sealed_base(), Some(&widening_overlay()), upstream()).unwrap_err();
        assert!(matches!(err, GateError::Widen(_)), "got {err:?}");
    }

    #[test]
    fn mint_gate_without_overlay_is_base() {
        let record = mint_gate("r", &sealed_base(), None, upstream()).unwrap();
        assert_eq!(record.resolved.policy, sealed_base());
    }

    #[tokio::test]
    async fn persist_writes_to_rundir_lagom_mint_json() {
        let (_tmp, run) = seeded().await;
        let record = mint_gate("r", &sealed_base(), None, upstream()).unwrap();
        let path = persist_mint(&run, &record).await.unwrap();
        assert_eq!(path, run.lagom().join("mint.json"));
        assert!(path.is_file(), "mint.json must exist at {path}");
    }

    /// ACCEPTANCE: mint → persist → refire roundtrip yields a byte-identical
    /// `ResolvedPolicy` (SPEC §8.2).
    #[tokio::test]
    async fn mint_persist_refire_roundtrip_is_byte_identical() {
        let (_tmp, run) = seeded().await;
        let record =
            mint_gate("r", &sealed_base(), Some(&narrowing_overlay()), upstream()).unwrap();
        let path = persist_mint(&run, &record).await.unwrap();

        let loaded = load_mint(&path).await.unwrap();
        let refired = refire(&loaded);

        assert_eq!(
            serde_json::to_string(&refired).unwrap(),
            serde_json::to_string(&record.resolved).unwrap(),
            "refired ResolvedPolicy must be byte-identical to the minted one"
        );
        // And the whole record round-trips losslessly through disk.
        assert_eq!(loaded, record);
    }

    /// Refire is deterministic: repeated refires of the same record are
    /// byte-identical (the retry contract).
    #[tokio::test]
    async fn refire_is_deterministic_across_retries() {
        let (_tmp, run) = seeded().await;
        let record = mint_gate("r", &sealed_base(), None, upstream()).unwrap();
        let path = persist_mint(&run, &record).await.unwrap();
        let a = refire(&load_mint(&path).await.unwrap());
        let b = refire(&load_mint(&path).await.unwrap());
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap()
        );
    }

    #[tokio::test]
    async fn load_missing_record_is_read_error() {
        let (_tmp, run) = seeded().await;
        let missing = run.lagom().join("mint.json");
        let err = load_mint(&missing).await.unwrap_err();
        assert!(matches!(err, GateError::Read { .. }), "got {err:?}");
    }

    #[tokio::test]
    async fn load_malformed_record_is_parse_error() {
        let (_tmp, run) = seeded().await;
        let path = run.lagom().join("mint.json");
        tokio::fs::write(path.as_std_path(), b"not json")
            .await
            .unwrap();
        let err = load_mint(&path).await.unwrap_err();
        assert!(matches!(err, GateError::Parse { .. }), "got {err:?}");
    }

    /// ACCEPTANCE: a minted projection ⊆ the base projection passes; a minted
    /// projection exposing a tool the base dropped fails as a typed widening.
    #[test]
    fn verify_narrows_accepts_subset_and_rejects_superset() {
        let base = sealed_base();
        // Minted = base further narrowed (drops search too): {} ⊆ {search}. OK.
        let minted_ok = mint_gate("r", &base, Some(&narrowing_overlay()), upstream())
            .unwrap()
            .resolved
            .policy;
        assert!(verify_narrows(&upstream_defs(), &base, &minted_ok).is_ok());

        // A hand-built "minted" policy that keeps `ingest` (which base drops) —
        // simulates a widening slipping past the merge gate. Must be caught.
        let widened: Policy = serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": {
                "search": { "presence": "keep" },
                "ingest": { "presence": "keep" }
            }
        }))
        .unwrap();
        let err = verify_narrows(&upstream_defs(), &base, &widened).unwrap_err();
        match err {
            GateError::ProjectionWidens(tools) => assert!(tools.contains("ingest"), "{tools}"),
            other => panic!("expected ProjectionWidens, got {other:?}"),
        }
    }

    /// ACCEPTANCE: the seed references ONLY the minted record (refire --record),
    /// launches `lagom`, trails the recorded upstream, and is consumable by the
    /// harness adapters' isolation extractor as exactly one server.
    #[test]
    fn seed_references_only_minted_record_and_is_adapter_shaped() {
        let record_path = Utf8Path::new("/runs/run-gate-1/lagom/mint.json");
        let seed = seed_mcp_config("hylla", record_path, &upstream());

        let entry = &seed["mcpServers"]["hylla"];
        assert_eq!(entry["command"], json!(LAGOM_CMD));
        assert_eq!(
            entry["args"],
            json!([
                "refire",
                "--record",
                "/runs/run-gate-1/lagom/mint.json",
                "--",
                "hylla",
                "serve"
            ])
        );
        // References the per-run minted record, never a shared packaging TOML.
        let text = serde_json::to_string(&seed).unwrap();
        assert!(
            !text.contains("packaging/lagom"),
            "must not reference shared base config"
        );
        assert!(
            text.contains("mint.json"),
            "must reference the minted record"
        );

        // The adapters' isolation extractor accepts it as exactly one server.
        let servers = crate::adapters::support::mcp_servers(&seed).expect("valid seed shape");
        assert_eq!(servers.len(), 1);
        assert!(servers.contains_key("hylla"));
    }

    #[tokio::test]
    async fn mint_and_seed_bundles_record_path_and_seed() {
        let (_tmp, run) = seeded().await;
        let gate = mint_and_seed(&run, "r", &sealed_base(), None, upstream(), "hylla")
            .await
            .unwrap();
        assert_eq!(gate.record_path, run.lagom().join("mint.json"));
        assert!(gate.record_path.is_file());
        // Seed points at the persisted record.
        let args = &gate.mcp_seed["mcpServers"]["hylla"]["args"];
        assert_eq!(args[2], json!(gate.record_path.as_str()));
        // Persisted record refires byte-identically to the bundled one.
        let refired = refire(&load_mint(&gate.record_path).await.unwrap());
        assert_eq!(
            serde_json::to_string(&refired).unwrap(),
            serde_json::to_string(&gate.record.resolved).unwrap()
        );
    }

    #[tokio::test]
    async fn mint_and_seed_rejects_widening_before_write() {
        let (_tmp, run) = seeded().await;
        let err = mint_and_seed(
            &run,
            "r",
            &sealed_base(),
            Some(&widening_overlay()),
            upstream(),
            "hylla",
        )
        .await
        .unwrap_err();
        assert!(matches!(err, GateError::Widen(_)), "got {err:?}");
        // No record written — the widening aborted before persist.
        assert!(!run.lagom().join("mint.json").exists());
    }

    // --- authority mint compiler (G14-D) ----------------------------------

    /// A sealed researcher-shaped base keeping one authority read tool.
    fn authority_base() -> Policy {
        serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_search": { "presence": "keep" } }
        }))
        .unwrap()
    }

    /// An upstream `hylla_search` whose schema exposes the full authority triple
    /// plus the optional `version_range` ceiling guard and a free `query`.
    fn authority_upstream() -> Vec<ToolDef> {
        vec![ToolDef::new(
            "hylla_search",
            Some("Bounded search.".into()),
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string"},
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"},
                    "version_pin": {"type": "string"},
                    "version_range": {"type": "string"}
                },
                "required": ["query", "artifact_id", "branch", "version_pin"]
            }),
        )]
    }

    fn scope_snap(n: i64) -> SpawnScope {
        SpawnScope {
            workflow_id: "wf-1".into(),
            artifact_id: "github.com/me/foo".into(),
            branch: "main".into(),
            snapshot: SnapshotPin::Concrete(n),
        }
    }

    /// AC1: the overlay pins the triple to the scope's concrete values; the pin
    /// spelling is `snapshot:<N>`, never `@LATEST`.
    #[test]
    fn compile_pins_authority_triple_concrete() {
        let c = compile_authority_overlay(&scope_snap(5), &authority_base(), &authority_upstream())
            .unwrap();
        let tp = &c.overlay.tools["hylla_search"];
        assert_eq!(
            tp.args["artifact_id"],
            ArgPolicy::Pin(json!("github.com/me/foo"))
        );
        assert_eq!(tp.args["branch"], ArgPolicy::Pin(json!("main")));
        assert_eq!(tp.args["version_pin"], ArgPolicy::Pin(json!("snapshot:5")));
        assert!(
            !tp.args.contains_key("version_range"),
            "range is not pinned"
        );
    }

    /// AC1/AC5: `@LATEST` reaching the compiler is fail-loud — a mint pins a
    /// concrete snapshot only.
    #[test]
    fn compile_rejects_unresolved_latest() {
        let mut scope = scope_snap(1);
        scope.snapshot = SnapshotPin::Latest;
        let err = compile_authority_overlay(&scope, &authority_base(), &authority_upstream())
            .unwrap_err();
        assert!(matches!(err, GateError::UnresolvedLatest), "got {err:?}");
    }

    /// Empty identity fields fail loud (no pin-to-nothing).
    #[test]
    fn compile_rejects_empty_scope_fields() {
        let mut scope = scope_snap(1);
        scope.artifact_id = String::new();
        let err = compile_authority_overlay(&scope, &authority_base(), &authority_upstream())
            .unwrap_err();
        assert!(
            matches!(
                err,
                GateError::EmptyScopeField {
                    field: "artifact_id"
                }
            ),
            "got {err:?}"
        );
    }

    /// AC2: a kept tool exposing only a PARTIAL authority tuple (missing
    /// `version_pin`) fails minting loudly — no unpinned scope dimension survives.
    #[test]
    fn compile_rejects_partial_authority_tool() {
        let base: Policy = serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_partial": { "presence": "keep" } }
        }))
        .unwrap();
        let upstream = vec![ToolDef::new(
            "hylla_partial",
            None,
            json!({
                "type": "object",
                "properties": {
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"}
                }
            }),
        )];
        let err = compile_authority_overlay(&scope_snap(1), &base, &upstream).unwrap_err();
        match err {
            GateError::PartialAuthorityTool { tool, missing, .. } => {
                assert_eq!(tool, "hylla_partial");
                assert!(missing.contains(&"version_pin"), "{missing:?}");
            }
            other => panic!("expected PartialAuthorityTool, got {other:?}"),
        }
    }

    /// A kept non-authority tool (no triple args) is left untouched — not every
    /// kept tool is authority-shaped.
    #[test]
    fn compile_skips_non_authority_tools() {
        let base: Policy = serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_graph_stats": { "presence": "keep" } }
        }))
        .unwrap();
        let upstream = vec![ToolDef::new(
            "hylla_graph_stats",
            None,
            json!({"type": "object", "properties": {}}),
        )];
        let c = compile_authority_overlay(&scope_snap(1), &base, &upstream).unwrap();
        assert!(
            c.overlay.tools.is_empty(),
            "no pins on a non-authority tool"
        );
    }

    /// AC3: `version_range` cannot be pinned-to-absent by lagom v0.1.0 — the gap
    /// is SURFACED (typed [`CapabilityGap`]), never worked around.
    #[test]
    fn compile_surfaces_version_range_capability_gap() {
        let c = compile_authority_overlay(&scope_snap(1), &authority_base(), &authority_upstream())
            .unwrap();
        let gap = c
            .capability_gaps
            .iter()
            .find(|g| g.arg == "version_range")
            .expect("range gap surfaced");
        assert_eq!(gap.tool, "hylla_search");
        assert!(gap.capability.contains("ABSENT"), "{}", gap.capability);
        assert!(gap.fallback.contains("authority_gate"), "{}", gap.fallback);
    }

    /// AC6 projection (real lagom `project`): the pinned triple DISAPPEARS from
    /// the agent-visible schema — a bound agent cannot even form a cross-scope
    /// call. `query` survives; `version_range` (unpinned) survives.
    #[test]
    fn compile_projected_schema_hides_pinned_args() {
        let base = authority_base();
        let upstream = authority_upstream();
        let c = compile_authority_overlay(&scope_snap(5), &base, &upstream).unwrap();
        let merged = merge(&base, &c.overlay).unwrap();
        let projected = project(&upstream, &merged);
        let def = projected.iter().find(|d| d.name == "hylla_search").unwrap();
        let props = def.input_schema["properties"].as_object().unwrap();
        assert!(!props.contains_key("artifact_id"));
        assert!(!props.contains_key("branch"));
        assert!(!props.contains_key("version_pin"));
        assert!(props.contains_key("query"));
        assert!(props.contains_key("version_range"));
    }

    /// AC6 rewrite (real lagom `rewrite`): a malicious call supplying another
    /// branch + a future snapshot is OVERWRITTEN to the pinned scope — the
    /// upstream never sees the attacker values.
    #[test]
    fn compile_rewrite_overwrites_malicious_branch_and_snapshot() {
        let base = authority_base();
        let upstream = authority_upstream();
        let c = compile_authority_overlay(&scope_snap(5), &base, &upstream).unwrap();
        let merged = merge(&base, &c.overlay).unwrap();
        let call = lagom_core::ToolCall::new(
            "hylla_search",
            json!({
                "query": "secrets",
                "artifact_id": "github.com/evil/other",
                "branch": "attacker",
                "version_pin": "snapshot:99999"
            }),
        );
        let out = lagom_core::rewrite(&call, &merged).unwrap();
        assert_eq!(out.arguments["artifact_id"], json!("github.com/me/foo"));
        assert_eq!(out.arguments["branch"], json!("main"));
        assert_eq!(out.arguments["version_pin"], json!("snapshot:5"));
        assert_eq!(out.arguments["query"], json!("secrets"));
    }

    /// AC6 merge (real lagom `merge`): once pinned, a LATER overlay cannot unpin
    /// or repin the authority triple — the mint is a floor.
    #[test]
    fn compile_pins_cannot_be_unpinned_or_repinned() {
        let base = authority_base();
        let upstream = authority_upstream();
        let merged = merge(
            &base,
            &compile_authority_overlay(&scope_snap(5), &base, &upstream)
                .unwrap()
                .overlay,
        )
        .unwrap();

        // Repin branch to another value → widening → rejected.
        let repin: Policy = serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_search": { "args": { "branch": { "pin": "attacker" } } } }
        }))
        .unwrap();
        assert!(merge(&merged, &repin).is_err(), "repin must be rejected");

        // Unpin version_pin (passthrough) → widening → rejected.
        let unpin: Policy = serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_search": { "args": { "version_pin": "passthrough" } } }
        }))
        .unwrap();
        assert!(merge(&merged, &unpin).is_err(), "unpin must be rejected");
    }

    /// AC4: an HONEST mint of the compiled overlay passes pin verification.
    #[test]
    fn verify_authority_pins_passes_for_honest_mint() {
        let base = authority_base();
        let upstream = authority_upstream();
        let scope = scope_snap(5);
        let overlay = compile_authority_overlay(&scope, &base, &upstream)
            .unwrap()
            .overlay;
        let record = mint_gate("wf-1", &base, Some(&overlay), upstream_cmd()).unwrap();
        verify_authority_pins(&scope, &base, &upstream, &record).unwrap();
    }

    /// AC4: a TAMPERED persisted record (a pin flipped to an attacker value)
    /// fails pin verification with a typed drift error.
    #[test]
    fn verify_authority_pins_detects_tampered_pin() {
        let base = authority_base();
        let upstream = authority_upstream();
        let scope = scope_snap(5);
        let overlay = compile_authority_overlay(&scope, &base, &upstream)
            .unwrap()
            .overlay;
        let mut record = mint_gate("wf-1", &base, Some(&overlay), upstream_cmd()).unwrap();
        // Tamper: flip the branch pin in the persisted resolved policy.
        record
            .resolved
            .policy
            .tools
            .get_mut("hylla_search")
            .unwrap()
            .args
            .insert("branch".into(), ArgPolicy::Pin(json!("attacker")));
        let err = verify_authority_pins(&scope, &base, &upstream, &record).unwrap_err();
        match err {
            GateError::AuthorityDrift { tool, arg, .. } => {
                assert_eq!(tool, "hylla_search");
                assert_eq!(arg, "branch");
            }
            other => panic!("expected AuthorityDrift, got {other:?}"),
        }
    }

    /// AC2 ("via lagom validate"): a pin onto an arg the live schema does NOT
    /// declare is caught as schema drift, never forwarded. Constructed by pinning
    /// against an upstream missing `version_pin` while the base declares the
    /// tool — the partial-tool guard fires first, so drive validate directly on a
    /// hand-built widened-shape overlay whose pinned arg vanished upstream.
    #[test]
    fn compile_schema_drift_on_vanished_pinned_arg() {
        // Upstream advertises artifact_id/branch/version_pin, so compile succeeds…
        let base = authority_base();
        let upstream = authority_upstream();
        let scope = scope_snap(5);
        let overlay = compile_authority_overlay(&scope, &base, &upstream)
            .unwrap()
            .overlay;
        // …but if the live surface later drops `version_pin`, validate must flag
        // the now-dangling pin (the drift guard the compiler runs internally).
        let drifted = vec![ToolDef::new(
            "hylla_search",
            None,
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string"},
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"}
                }
            }),
        )];
        let merged = merge(&base, &overlay).unwrap();
        let errs = validate(&merged, &drifted).unwrap_err();
        assert!(
            errs.iter().any(|e| e.message.contains("version_pin")),
            "{errs:?}"
        );
    }

    fn upstream_cmd() -> UpstreamCommand {
        UpstreamCommand {
            command: "hylla".into(),
            args: vec!["serve".into()],
            env: vec![],
        }
    }
}
