//! lagom gatekeeper seam — the per-spawn mint → persist → refire
//! lifecycle over lagom's narrow-only projection engine (a seal plus
//! pinned-argument policy; removal from the advertised set).
//!
//! Every harness spawn gets an EPHEMERAL sealed MCP projection: a sealed
//! integrator `base` policy (the ceiling the route names, resolved from
//! `settings.db`) narrowed by an optional per-agent `overlay`, resolved once via
//! [`lagom_core::mint`] into a [`MintRecord`]. The record is persisted to
//! `<rundir>/lagom/mint.json` so the run is **refirable** — [`refire`]
//! reproduces the exact projection byte-for-byte even after the stored ceiling
//! changes. The seeded `.mcp.json` entry references ONLY that
//! per-run minted record, so a spawn can never inherit a wider surface than the
//! one minted for it.
//!
//! **Boundary.** This module accepts a pre-built `base: &Policy` and an optional
//! pre-built `overlay: &Policy`. Resolving `base` is the caller's job — this
//! crate reads no settings. It stays on `lagom-core` (transport-less, pure) so
//! the gate seam is testable with zero I/O beyond the run-dir writes.
//!
//! **Narrow-only, two ways.** (1) [`mint_gate`] surfaces any *widening* overlay
//! as a typed [`GateError::Widen`] (lagom's `merge` IS the sandbox enforcement).
//! (2) [`verify_narrows`] is a defense-in-depth pre-serve check: it
//! projects both policies against the live upstream `tools/list` and asserts the
//! minted surface is a subset of the base surface, catching any widening a
//! hand-built [`MintRecord`] might smuggle past the merge gate.
//!
//! **The record's digest.** [`persist_mint`] hashes the exact bytes it writes
//! ([`RecordDigest`]) and [`mint_and_seed`] puts that digest in the start entry,
//! so the gate can compare the record it reads at start ([`load_mint_checked`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::io::AsyncWriteExt;

use crate::rundir::SeededRunDir;

use lagom_core::{
    ArgPolicy, Constraint, DriftError, PolicySources, ToolPolicy, merge, mint, project, validate,
};
pub use lagom_core::{MintRecord, Policy, ResolvedPolicy, ToolDef, UpstreamCommand, refire};

use crate::lagom_gate::{GateProgram, gate_args};

/// Refuse nested write surfaces that cannot inherit a declared archive ownership pin.
///
/// # Errors
/// [`GateError::ArchiveReachBatch`] names the unguarded batch tool.
pub fn verify_archive_reach(policy: &Policy) -> Result<(), GateError> {
    let own = ["hylla_card_archive", "hylla_card_unarchive"]
        .iter()
        .any(|tool| {
            policy.tools.get(*tool).is_some_and(|entry| {
            matches!(entry.args.get("archive_reach"), Some(ArgPolicy::Pin(value)) if value == "own")
        })
        });
    if own {
        for tool in ["hylla_board_batch", "hylla_card_batch"] {
            let presence = policy
                .tools
                .get(tool)
                .and_then(|entry| entry.presence)
                .unwrap_or(policy.default_presence);
            if presence == lagom_core::Presence::Keep {
                return Err(GateError::ArchiveReachBatch { tool });
            }
        }
    }
    Ok(())
}

/// Filename of the persisted mint record inside `<rundir>/lagom/`.
const MINT_FILE: &str = "mint.json";

/// Bytes in a SHA-256 digest.
const DIGEST_LEN: usize = 32;

/// The SHA-256 of a mint record's bytes exactly as [`persist_mint`] wrote them.
///
/// The gate's start entry carries it, written as 64 lowercase hex characters, so the gate can
/// compare the record it reads at start with the record the mint wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordDigest([u8; DIGEST_LEN]);

impl RecordDigest {
    /// The digest of `bytes`.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        let mut digest = [0; DIGEST_LEN];
        digest.copy_from_slice(&Sha256::digest(bytes));
        Self(digest)
    }
}

/// 64 lowercase hex characters: the one form a start entry carries.
impl fmt::Display for RecordDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// Why a text is not a [`RecordDigest`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RecordDigestFormError {
    /// The text is not 64 bytes long.
    #[error("{0} bytes, not 64")]
    Length(usize),
    /// The text holds a character that is not lowercase hex.
    #[error("not lowercase hex")]
    NotHex,
}

impl FromStr for RecordDigest {
    type Err = RecordDigestFormError;

    /// Accepts only the form [`Display`](fmt::Display) writes, so one digest has one spelling.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.len() != 2 * DIGEST_LEN {
            return Err(RecordDigestFormError::Length(text.len()));
        }
        let nibble = |c: u8| match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            _ => Err(RecordDigestFormError::NotHex),
        };
        let mut digest = [0; DIGEST_LEN];
        let (pairs, _) = text.as_bytes().as_chunks::<2>();
        for (byte, [high, low]) in digest.iter_mut().zip(pairs) {
            *byte = (nibble(*high)? << 4) | nibble(*low)?;
        }
        Ok(Self(digest))
    }
}

/// Failures across the mint → persist → refire → verify lifecycle. Typed
/// variants (never string-matched) per the workspace error policy; callers
/// branch on the kind.
#[derive(Debug, Error)]
pub enum GateError {
    /// Nested batch arguments cannot carry a top-level ownership pin.
    #[error("archive_reach own cannot be enforced inside {tool}; drop that batch tool")]
    ArchiveReachBatch { tool: &'static str },
    /// The overlay attempted to *widen* the sealed base (re-keep a dropped tool,
    /// loosen a constraint, unpin an arg). This IS the sandbox enforcement —
    /// widening is rejected at mint time. Wraps lagom's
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

    /// The record's bytes at this gate start do not hash to the digest its start entry
    /// carries, so the gate refuses before any upstream starts. The comparison alone cannot
    /// say which file changed, when, or who changed it.
    ///
    /// This check is an alarm at the gate's next start, not a wall. A match is evidence that the
    /// record agrees with that start entry; it does not authenticate the run or establish that its
    /// policy was authorized. It does not catch a joint edit of the record and the entry, an entry
    /// pointed at another run's valid record and digest, an entry that skips the gate, a change to
    /// the settings store, or a replaced Hylla program. A change made while a gate runs and put
    /// back before the next start is not seen.
    #[error(
        "the record does not match this start entry: record {path}, entry sha256 {want}, \
         record sha256 {found}"
    )]
    RecordMismatch {
        /// The record path the entry names.
        path: Utf8PathBuf,
        /// The digest the start entry carries.
        want: RecordDigest,
        /// The digest of the bytes read at this start.
        found: RecordDigest,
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
    /// artifact/branch/workflow id would pin the spawn to nothing (the
    /// fail-loud rule).
    #[error("empty authority scope field `{field}`")]
    EmptyScopeField {
        /// The offending field name.
        field: &'static str,
    },

    /// A [`SnapshotPin::Latest`] reached the compiler. `@LATEST` MUST be resolved
    /// to a concrete snapshot BEFORE minting (a dynamic ceiling in a mint would
    /// defeat the authority pin) — never silently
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

    /// The sealed ceiling keeps a tool declaring `card_id`/`agent_id` but the
    /// [`SpawnScope`] binds no card. Minting it unpinned would let the agent name
    /// any card or author, so it refuses; a ceiling without card tools, or a scope
    /// with a card, is the fix.
    #[error("kept tool `{tool}` takes a card pin but the spawn scope binds no card")]
    UnboundCardTool {
        /// The kept card-shaped tool.
        tool: String,
    },

    /// A kept tool reads or writes the corpus (it declares the authority triple, the
    /// artifact and branch pair, a version window, or an `edge_version` band), and the
    /// [`SessionScope`] binds no corpus. Minting it unpinned would let the agent name any
    /// artifact, branch or version.
    #[error(
        "kept tool `{tool}` reads or writes the corpus, but the scope binds no corpus \
         (artifact, branch and version)"
    )]
    UnboundCorpusTool {
        /// The kept corpus-shaped tool.
        tool: String,
    },

    /// The [`SessionScope`] binds a corpus, but the ceiling keeps no tool that reads or
    /// writes it. The pins would bind nothing, so a session minted that way would carry a
    /// scope nobody applied.
    #[error(
        "the scope binds corpus {artifact_id}@{branch}, but the ceiling keeps no tool that \
         reads or writes the corpus"
    )]
    UnusedCorpusScope {
        /// The artifact the scope names.
        artifact_id: String,
        /// The branch the scope names.
        branch: String,
    },

    /// A kept tool takes the spawn's route, and the [`SpawnScope`] binds no
    /// route or a blank one. Minting it unpinned would let the agent name any
    /// route, and so any model's threshold.
    #[error("kept tool `{tool}` takes the spawn's route but the spawn scope binds none")]
    UnboundRouteTool {
        /// The kept route-shaped tool.
        tool: String,
    },

    /// The spawn scope binds one node, but no tool the ceiling keeps declares a
    /// top-level `node_id` to pin it to. The binding would then bind nothing, so
    /// a one-node agent would run under a limit nobody applied.
    #[error("the spawn scope binds node `{node_id}` but no kept tool declares a `node_id` to pin")]
    UnpinnableNodeScope {
        /// The node the scope binds.
        node_id: String,
    },

    /// A kept tool takes an `edge_version` band, but the spawn is bound to a
    /// snapshot inside a band rather than on its boundary, so there is no one
    /// committed band to pin it to.
    #[error(
        "kept tool `{tool}` writes at an `edge_version` band, but the spawn snapshot \
         {snapshot} is not a committed band"
    )]
    UncommittedEdgeBand {
        /// The kept band-taking tool.
        tool: String,
        /// The scope's snapshot.
        snapshot: i64,
    },

    /// The live upstream schema drifted from the compiled authority overlay: a
    /// pinned arg vanished or changed type. Wraps lagom's [`validate`] drift
    /// findings (never a silent forward of a broken pin).
    #[error("authority overlay drifts from live upstream schema: {0}")]
    SchemaDrift(String),

    /// The route's STATIC upstream argv ALREADY carries an authority flag. The
    /// per-spawn tuple is materialized by [`materialize_authority_upstream`] from
    /// the request's [`SpawnScope`]; a hand-written flag would either duplicate it
    /// (clap last-wins ⇒ a caller-chosen value could silently beat the pin) or bind
    /// a scope the mint never compiled. Fail-loud rather than resolve precedence.
    #[error(
        "route upstream argv already carries authority flag `{flag}`; the per-spawn \
         authority tuple is materialized from the request scope, never hand-written"
    )]
    UpstreamAuthorityPresent {
        /// The offending flag as it appears in the route's argv.
        flag: &'static str,
    },

    /// A persisted [`MintRecord`]'s upstream ARGV differs from the argv the gate
    /// materializes for the same [`SpawnScope`] — the record was tampered with or
    /// the materializer is non-deterministic. Sibling to [`GateError::AuthorityDrift`]
    /// (which covers the lagom arg PINS): that one guards what the AGENT may send,
    /// this one guards what the wrapped `hylla serve` BINDS.
    #[error("upstream authority argv drift: expected `{expected}`, found `{found}`")]
    UpstreamAuthorityDrift {
        /// The argv (`command` + args, space-joined) the materializer intended.
        expected: String,
        /// The argv the persisted record actually carried.
        found: String,
    },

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

    /// A [`MintRecord`] reaching the persist boundary carried environment
    /// VALUES. `mint.json` is written whole, so any populated `env` becomes a
    /// resolved credential on disk (key NAMES persist, values
    /// stay in the environment and resolve at spawn time). Refused rather than
    /// scrubbed — a silent drop discards the caller's declaration
    /// (the fail-loud rule forbids default-coercion) and hides a caller still
    /// expecting the child to receive it. Carries NAMES only; a value here
    /// would leak exactly what the refusal exists to keep off disk.
    #[error("mint record cannot persist env values; offending names: {vars:?}")]
    EnvValuesNotPersistable {
        /// NAMES of the populated `env` entries across every upstream leg.
        /// Values deliberately omitted.
        vars: Vec<String>,
    },

    /// A [`MintRecord`] reaching the persist boundary carried a free-form JSON
    /// payload containing text. `mint.json` is written whole, so no type bounds
    /// what such a payload holds and a credential pinned there would be a
    /// credential on disk. Refused rather than scrubbed, for the same reason as
    /// [`GateError::EnvValuesNotPersistable`]. Carries SITES only; a value here
    /// would leak exactly what the refusal exists to keep off disk.
    #[error("mint record cannot persist free-form text payloads; offending sites: {sites:?}")]
    FreeFormValuesNotPersistable {
        /// Where the offending payloads sit (`tool`/`arg` coordinates or the
        /// provenance field). Values deliberately omitted.
        sites: Vec<String>,
    },
}

/// The [`UpstreamCommand`] legs a persisted [`MintRecord`] serializes.
///
/// The env vec is reachable through `sources.upstream` AND `resolved.upstream`,
/// and one `to_vec_pretty` writes both — one array feeding one check is why a leg
/// cannot be guarded while its twin leaks into the same file.
///
/// Completeness is COMPILER-ENFORCED: the destructure below carries no rest
/// pattern, so a new field on [`MintRecord`], [`PolicySources`] or
/// [`ResolvedPolicy`] fails to build HERE until someone decides whether it can
/// carry a credential. The trade, taken deliberately for a credential guard:
/// these are upstream types from a pinned `lagom-core`, so a version bump adding
/// a field breaks this build LOUDLY rather than opening a silent leak.
///
/// `run_id` and `config_paths` are bound `_` because neither carries a caller
/// value payload — one is the gate's own mint identity, the other a list of
/// config file paths.
///
/// `dynamic_inputs` and `policy` are bound `_` HERE because they carry no env
/// table, NOT because they are safe: both reach free-form
/// [`serde_json::Value`] written verbatim by the same serialization call, so
/// each is refused separately by [`reject_free_form_values`]. Marking either
/// safe on this leg is what makes "no credential on disk" a wider claim than
/// "no env VALUE on disk".
fn upstream_legs(record: &MintRecord) -> [&UpstreamCommand; 2] {
    let MintRecord {
        run_id: _,
        sources:
            PolicySources {
                config_paths: _,
                upstream: sources_upstream,
                dynamic_inputs: _,
            },
        resolved:
            ResolvedPolicy {
                policy: _,
                upstream: resolved_upstream,
            },
    } = record;
    [sources_upstream, resolved_upstream]
}

/// Refuse a record carrying environment VALUES, before anything is serialized
/// or created.
///
/// [`UpstreamCommand`] is upstream, so no `serde(skip)` is available to us; the
/// boundary we own is this one. Names are collected across the legs
/// [`upstream_legs`] enumerates — compiler-enforced complete for the record —
/// sorted and deduped so one refusal reports the whole offending set.
///
/// The leg itself is destructured with no rest pattern for the same reason: a
/// second env-bearing field on [`UpstreamCommand`] fails to build rather than
/// slipping past the check.
fn reject_persisted_env(record: &MintRecord) -> Result<(), GateError> {
    let mut vars: Vec<String> = upstream_legs(record)
        .into_iter()
        .flat_map(|leg| {
            let UpstreamCommand {
                command: _,
                args: _,
                env,
            } = leg;
            env.iter().map(|(name, _)| name.clone())
        })
        .collect();
    vars.sort_unstable();
    vars.dedup();
    if vars.is_empty() {
        Ok(())
    } else {
        Err(GateError::EnvValuesNotPersistable { vars })
    }
}

/// Whether a free-form value carries TEXT anywhere inside it.
///
/// Ranges over nesting rather than sampling: a credential hidden three levels
/// down an array of objects is exactly the shape a top-level-key scan misses.
/// Object KEYS are caller-chosen text written verbatim too, so a non-empty map
/// carries text whatever its values hold. Matched exhaustively with no wildcard
/// — a new [`Value`] variant fails to build here.
fn carries_text(value: &Value) -> bool {
    match value {
        Value::String(_) => true,
        Value::Array(items) => items.iter().any(carries_text),
        Value::Object(map) => !map.is_empty(),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

/// The exact `(tool, arg, value)` authority pins a persist may write verbatim —
/// the ONLY exemption from the categorical any-text refusal, and its whole bound.
///
/// The exempt values must reach `mint.json`: they ARE the spawn's pinned scope,
/// and [`refire`] reproduces the projection from those bytes. So the exemption
/// cannot be dropped — it must instead be bounded by a PROPERTY of the value.
/// That property is identity with what the admission's own source policy pinned
/// for THAT tool: an arg NAME alone is a string comparison, and the same name on
/// an unrelated tool would carry an arbitrary caller value straight to disk.
///
/// [`persist_mint`] takes one by PARAMETER, so the justification is in hand
/// before the write rather than being a detector some caller runs against bytes
/// already fsynced. The signature only makes it available; the ORDER is a body
/// property, held by [`reject_free_form_values`] preceding `File::create`.
/// `None` admits nothing: a mint with no authority overlay is refused all text.
///
/// STATED LIMIT: [`AuthorityAdmission::from_overlay`] takes ANY [`Policy`], so
/// the admitted triples are whatever the caller passed — a hand-built policy, or
/// a caller's own declared scope carrying secret material, is indistinguishable
/// here. What this type bounds is an exemption's SHAPE and its IDENTITY: a
/// string-valued [`ArgPolicy::Pin`] on a [`SCOPE_PINNED`] arg, carrying exactly
/// the value that tool's own overlay pinned for that same arg.
#[derive(Debug, Clone, Default)]
pub struct AuthorityAdmission {
    pins: BTreeMap<String, BTreeMap<&'static str, Value>>,
}

impl AuthorityAdmission {
    /// Admit exactly the string-scalar [`SCOPE_PINNED`] pins `overlay` declares. A
    /// non-string pinned to a scope arg is NOT admitted — the compiler emits
    /// scalars, so anything else is payload wearing the name.
    #[must_use]
    pub fn from_overlay(overlay: Option<&Policy>) -> Self {
        let mut pins: BTreeMap<String, BTreeMap<&'static str, Value>> = BTreeMap::new();
        let Some(overlay) = overlay else {
            return Self { pins };
        };
        for (tool, tool_policy) in &overlay.tools {
            for arg in SCOPE_PINNED {
                if let Some(ArgPolicy::Pin(value)) = tool_policy.args.get(arg)
                    && value.is_string()
                {
                    pins.entry(tool.clone())
                        .or_default()
                        .insert(arg, value.clone());
                }
            }
        }
        Self { pins }
    }

    /// Whether this exact pin is the admitted scope identity. [`ArgPolicy::Default`]
    /// is never admitted, whatever it carries: a scope is PINNED, so a default
    /// wearing an authority arg name is a value the pin never fixed.
    fn admits(&self, tool: &str, arg: &str, arg_policy: &ArgPolicy) -> bool {
        let ArgPolicy::Pin(value) = arg_policy else {
            return false;
        };
        self.pins
            .get(tool)
            .and_then(|args| args.get(arg))
            .is_some_and(|want| want == value)
    }
}

/// Collect the `tool`/`arg` sites where a policy's free-form values carry text.
///
/// Nothing bounds a [`ArgPolicy::Pin`]/[`ArgPolicy::Default`] value, so text
/// there is refused CATEGORICALLY — never by guessing whether it looks like a
/// credential, which would sample the very cases it needs to catch. The single
/// exemption is whatever `admitted` covers, and nothing else; see
/// [`AuthorityAdmission`] for its bound and its stated limit.
///
/// [`ToolPolicy`] is destructured with no rest pattern and both enums matched
/// with no wildcard, so a new upstream field or arm fails to build until someone
/// decides whether it can carry a credential.
///
/// STATED LIMIT, the other half: `rename`, `description` and
/// [`Constraint::Pattern`] are typed `String`s with a declared purpose — a
/// downstream tool name, integrator-authored description text, a regex — not
/// free-form JSON. This guard does not inspect them, and they remain a way text
/// reaches `mint.json`.
fn free_form_text_sites(
    policy: &Policy,
    origin: &str,
    admitted: &AuthorityAdmission,
    sites: &mut Vec<String>,
) {
    for (tool, tool_policy) in &policy.tools {
        let ToolPolicy {
            presence: _,
            rename: _,
            description: _,
            args,
        } = tool_policy;
        for (arg, arg_policy) in args {
            let offends = match arg_policy {
                ArgPolicy::Pin(value) | ArgPolicy::Default(value) => {
                    !admitted.admits(tool, arg, arg_policy)
                        && !(matches!(tool.as_str(), "hylla_card_archive" | "hylla_card_unarchive")
                            && arg == "archive_reach"
                            && matches!(arg_policy, ArgPolicy::Pin(value) if value == "own"))
                        && carries_text(value)
                }
                ArgPolicy::Constrain(Constraint::Enum(values)) => values.iter().any(carries_text),
                ArgPolicy::Constrain(Constraint::Range { .. } | Constraint::Pattern(_)) => false,
                ArgPolicy::Passthrough | ArgPolicy::Forbid => false,
            };
            if offends {
                sites.push(format!("{origin} tool `{tool}` arg `{arg}`"));
            }
        }
    }
}

/// Refuse a record whose free-form JSON carries text, before anything is
/// serialized or created.
///
/// Two paths reach `to_vec_pretty` unbounded by any type, and both are written
/// verbatim: `resolved.policy`, through the pin and default argument arms, and
/// `sources.dynamic_inputs`, which is a bare [`Value`].
///
/// `dynamic_inputs` is a serialized overlay [`Policy`] on the production
/// [`mint`] path, so it is walked as one — but ONLY when it round-trips
/// byte-identically. [`Policy`] ignores unknown fields, so parsing alone would
/// silently drop the very payload being hunted; a value that does not
/// round-trip is refused on the strict any-text rule instead.
fn reject_free_form_values(
    record: &MintRecord,
    admitted: &AuthorityAdmission,
) -> Result<(), GateError> {
    let mut sites: Vec<String> = Vec::new();
    free_form_text_sites(
        &record.resolved.policy,
        "resolved.policy",
        admitted,
        &mut sites,
    );

    let dynamic = &record.sources.dynamic_inputs;
    match serde_json::from_value::<Policy>(dynamic.clone()) {
        Ok(policy) if serde_json::to_value(&policy).is_ok_and(|round| &round == dynamic) => {
            free_form_text_sites(&policy, "sources.dynamic_inputs", admitted, &mut sites);
        }
        _ if carries_text(dynamic) => sites.push("sources.dynamic_inputs".to_string()),
        _ => {}
    }

    if sites.is_empty() {
        Ok(())
    } else {
        Err(GateError::FreeFormValuesNotPersistable { sites })
    }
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
    /// The digest of the bytes written to [`Self::record_path`], carried in the seed.
    pub record_digest: RecordDigest,
    /// The `{"mcpServers": {…}}` seed referencing ONLY [`Self::record_path`].
    pub mcp_seed: Value,
}

/// Mint an ephemeral projection for one spawn: narrow `base` by an optional
/// `overlay`, recording provenance for refire.
///
/// A *widening* overlay is rejected as [`GateError::Widen`] — the sandbox
/// enforcement. Deterministic: identical inputs mint a
/// byte-identical [`MintRecord`], the precondition [`refire`] relies on.
pub fn mint_gate(
    run_id: impl Into<String>,
    base: &Policy,
    overlay: Option<&Policy>,
    upstream: UpstreamCommand,
) -> Result<MintRecord, GateError> {
    Ok(mint(run_id, base, overlay, upstream)?)
}

/// Where [`persist_mint`] wrote a record, and the digest of the bytes it wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedMint {
    /// `<rundir>/lagom/mint.json`.
    pub path: Utf8PathBuf,
    /// The SHA-256 of the exact buffer written to [`Self::path`].
    pub digest: RecordDigest,
}

/// Persist a [`MintRecord`] to `<rundir>/lagom/mint.json` (created + fsynced),
/// returning its path and the digest of the bytes written.
///
/// `run` is a [`SeededRunDir`] by type-state, so `lagom/` provably exists (unit
/// H2) — this never races a half-created tree. Written pretty for auditability;
/// the refire roundtrip is byte-identical at the [`ResolvedPolicy`] layer
/// regardless of on-disk formatting. The digest is of the one buffer written, never of
/// a read-back, so it is exactly what the gate must find at start.
///
/// Refuses before any file is created when the record carries environment
/// VALUES on either upstream leg ([`GateError::EnvValuesNotPersistable`]) or
/// text in either free-form JSON path
/// ([`GateError::FreeFormValuesNotPersistable`]) — the record is written whole,
/// so both would be a credential on disk.
///
/// `admitted` is the ONLY exemption from the text refusal and is taken by
/// PARAMETER: the exemption's justification cannot be a check some caller runs
/// afterwards against the bytes already fsynced, so the bound must be in hand
/// before the first byte is written.
pub async fn persist_mint(
    run: &SeededRunDir,
    record: &MintRecord,
    admitted: &AuthorityAdmission,
) -> Result<PersistedMint, GateError> {
    reject_persisted_env(record)?;
    reject_free_form_values(record, admitted)?;
    let path = run.lagom().join(MINT_FILE);
    let bytes = serde_json::to_vec_pretty(record).map_err(GateError::Serialize)?;
    let digest = RecordDigest::of(&bytes);
    // Publish only complete JSON so a gate never reads a partially written record.
    let staged = run
        .lagom()
        .join(format!(".{MINT_FILE}.{}.tmp", std::process::id()));
    let staged_err = |source: std::io::Error| GateError::Persist {
        path: staged.clone(),
        source,
    };
    let written = async {
        let mut file = tokio::fs::File::create(staged.as_std_path())
            .await
            .map_err(staged_err)?;
        file.write_all(&bytes).await.map_err(staged_err)?;
        // fsync: the seeded `.mcp.json` will point the gate at this record, so
        // it must be durable before the spawn that reads it can run.
        file.sync_all().await.map_err(staged_err)?;
        tokio::fs::rename(staged.as_std_path(), path.as_std_path())
            .await
            .map_err(|source| GateError::Persist {
                path: path.clone(),
                source,
            })
    }
    .await;
    if let Err(err) = written {
        // The write already failed and that error is what the caller needs; a staged
        // file left behind holds no state anything reads.
        let _ = tokio::fs::remove_file(staged.as_std_path()).await;
        return Err(err);
    }
    // The rename is durable only once the directory holding it is.
    let dir = tokio::fs::File::open(run.lagom().as_std_path())
        .await
        .map_err(|source| GateError::Persist {
            path: run.lagom(),
            source,
        })?;
    dir.sync_all().await.map_err(|source| GateError::Persist {
        path: run.lagom(),
        source,
    })?;
    Ok(PersistedMint { path, digest })
}

/// Load a [`MintRecord`] persisted by [`persist_mint`] (the refire input).
pub async fn load_mint(path: impl AsRef<Utf8Path>) -> Result<MintRecord, GateError> {
    let path = path.as_ref();
    let bytes = read_record(path).await?;
    parse_record(path, &bytes)
}

/// Load a record for a gate start: read it once, compare that buffer's digest with `want`,
/// then parse the same buffer.
///
/// Hashing one read and parsing another would let the file change between the two, so the
/// bytes compared are the bytes served.
///
/// # Errors
/// [`GateError::Read`], [`GateError::RecordMismatch`] before any parse, [`GateError::Parse`].
pub async fn load_mint_checked(
    path: impl AsRef<Utf8Path>,
    want: RecordDigest,
) -> Result<MintRecord, GateError> {
    let path = path.as_ref();
    let bytes = read_record(path).await?;
    let found = RecordDigest::of(&bytes);
    if found != want {
        return Err(GateError::RecordMismatch {
            path: path.to_path_buf(),
            want,
            found,
        });
    }
    parse_record(path, &bytes)
}

async fn read_record(path: &Utf8Path) -> Result<Vec<u8>, GateError> {
    tokio::fs::read(path.as_std_path())
        .await
        .map_err(|source| GateError::Read {
            path: path.to_path_buf(),
            source,
        })
}

fn parse_record(path: &Utf8Path, bytes: &[u8]) -> Result<MintRecord, GateError> {
    serde_json::from_slice(bytes).map_err(|source| GateError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

/// Assert the minted policy's projected surface is a SUBSET of the base's —
/// narrow-only, checked against the live upstream `tools/list`.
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
/// keyed by `server_name` launching `program lagom-gate refire --record
/// <mint.json> --sha256 <digest> -- <upstream>`.
///
/// **Refire, not a re-mint.** Only a replay of the persisted [`MintRecord`]
/// reproduces the minted projection byte-for-byte. The trailing
/// upstream is the record's own, so the entry reads as what it launches; the
/// gate refuses any other.
///
/// The result shape (`{"mcpServers": {<name>: {"command", "args"}}}`) is exactly
/// what [`crate::profile::ConfigSeed::mcp_seed`] carries and the harness adapters
/// consume — references ONLY `mint_record_path`, never a shared packaging file.
/// `record_digest` is the digest of the bytes written there, which the gate checks at start.
pub fn seed_mcp_config(
    server_name: &str,
    program: &GateProgram,
    mint_record_path: &Utf8Path,
    record_digest: RecordDigest,
    upstream: &UpstreamCommand,
) -> Value {
    json!({
        "mcpServers": {
            server_name: {
                "command": program.path().as_str(),
                "args": gate_args(mint_record_path, record_digest, upstream),
            }
        }
    })
}

/// One-call gate for a spawn: mint `base`↓`overlay`, persist to
/// `<rundir>/lagom/mint.json`, and build the seed that has `program` refire it.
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
    program: &GateProgram,
) -> Result<MintedGate, GateError> {
    let record = mint_gate(run_id, base, overlay, upstream)?;
    // The exemption's bound is compiled from the SAME overlay this mint resolved,
    // so it is established before the write rather than detected after it.
    let admitted = AuthorityAdmission::from_overlay(overlay);
    let persisted = persist_mint(run, &record, &admitted).await?;
    let mcp_seed = seed_mcp_config(
        server_name,
        program,
        &persisted.path,
        persisted.digest,
        &record.resolved.upstream,
    );
    Ok(MintedGate {
        record,
        record_path: persisted.path,
        record_digest: persisted.digest,
        mcp_seed,
    })
}

// ---------------------------------------------------------------------------
// Authority mint compiler (unit G14-D)
// ---------------------------------------------------------------------------
//
// Turns a per-spawn [`SpawnScope`] into a lagom OVERLAY that pins the authority
// triple (`artifact_id`, `branch`, `version_pin`) as FIXED tool args on every
// KEPT authority-shaped tool. Minting policies right IS the authority model: a
// pinned arg is removed from the agent-visible schema and re-injected on every
// call (lagom `project`/`rewrite`), so a bound agent structurally CANNOT read
// another artifact/branch or a different snapshot — it cannot even FORM the
// call. The sealed ceilings a route names stay capability CEILINGS; runtime
// authority lives ONLY in this overlay + the persisted [`MintRecord`].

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
/// Wire arg name of the pinned work card (`hylla_card_*`).
const ARG_CARD_ID: &str = "card_id";
/// Wire arg name of the pinned card-write author (`hylla_card_{comment,ask,outcome}`).
const ARG_AGENT_ID: &str = "agent_id";
/// The card pair. Unlike the triple, each is pinned wherever a kept tool declares it:
/// `hylla_card_get` carries the card and no author, and that is the whole read shape.
const CARD_ARGS: [&str; 2] = [ARG_CARD_ID, ARG_AGENT_ID];
/// Wire arg name of the writer every orchestrator-shaped board write names.
const ARG_AUTHOR: &str = "author";
/// Wire arg name of the card a board write names when no card pin binds it.
const ARG_CARD_KEY: &str = "card_key";
/// The one item argument a node-bound mint can pin. The secret screen admits only
/// the fixed [`SCOPE_PINNED`] set, so a fan-out binding any other name is refused
/// by its driver rather than minted unpinned.
pub const NODE_PIN_ARG: &str = "node_id";
/// Wire arg name of the ONE node a one-node spawn may write (`hylla_submit_summary`).
const ARG_NODE_ID: &str = NODE_PIN_ARG;
/// Wire arg name of the claim holder a one-node spawn submits under.
const ARG_CALLER_ID: &str = "caller_id";
/// Wire arg name of the committed band a concept write lands at
/// (`hylla_submit_concepts`): a band `N`, not a raw snapshot. Left open, the
/// agent chooses the version its writes carry.
const ARG_EDGE_VERSION: &str = "edge_version";
/// Wire arg name of the agent type the spawn's route is keyed by. Pinned so a
/// write that depends on who wrote it (a verdict held to its judge's
/// threshold) names the route that really ran, never one the agent picks.
const ARG_SPAWN_AGENT_TYPE: &str = "spawn_agent_type";
/// Wire arg name of the model the spawn's route runs, pinned for the same
/// reason as [`ARG_SPAWN_AGENT_TYPE`].
const ARG_SPAWN_MODEL: &str = "spawn_model";
/// The route pair, each pinned wherever a kept tool declares it.
const ROUTE_ARGS: [&str; 2] = [ARG_SPAWN_AGENT_TYPE, ARG_SPAWN_MODEL];
/// Every arg a mint pins from the [`SpawnScope`] — the exact set
/// [`AuthorityAdmission`] admits and [`verify_authority_pins`] re-checks.
const SCOPE_PINNED: [&str; 11] = [
    ARG_ARTIFACT_ID,
    ARG_BRANCH,
    ARG_VERSION_PIN,
    ARG_CARD_ID,
    ARG_AGENT_ID,
    ARG_NODE_ID,
    ARG_CALLER_ID,
    ARG_EDGE_VERSION,
    ARG_SPAWN_AGENT_TYPE,
    ARG_SPAWN_MODEL,
    ARG_AUTHOR,
];

/// `hylla serve --artifact-id` (the CLI spelling of [`ARG_ARTIFACT_ID`]).
const FLAG_ARTIFACT_ID: &str = "--artifact-id";
/// `hylla serve --branch`.
const FLAG_BRANCH: &str = "--branch";
/// `hylla serve --version-pin`.
const FLAG_VERSION_PIN: &str = "--version-pin";
/// `hylla serve --version-range` (the optional diff window; never materialized —
/// the mint pins ONE snapshot, and the range dimension stays enforced by
/// `authority_gate::resolve_bounded_read`).
const FLAG_VERSION_RANGE: &str = "--version-range";
/// `hylla serve --session-id` (the fixed GDD edit-session identity).
const FLAG_SESSION_ID: &str = "--session-id";
/// `hylla serve --shadow-id` (the fixed shadow-workspace identity).
const FLAG_SHADOW_ID: &str = "--shadow-id";
/// `hylla serve --card-id` (the CLI spelling of [`ARG_CARD_ID`]).
const FLAG_CARD_ID: &str = "--card-id";
/// `hylla serve --agent-id` (the CLI spelling of [`ARG_AGENT_ID`]).
const FLAG_AGENT_ID: &str = "--agent-id";
/// Every authority flag `hylla serve` accepts. A route's STATIC upstream argv must
/// carry NONE of them: the per-spawn values are materialized from the request scope
/// ([`materialize_authority_upstream`]), so a pre-existing one is a fail-loud
/// [`GateError::UpstreamAuthorityPresent`] rather than a last-wins precedence race.
const UPSTREAM_AUTHORITY_FLAGS: [&str; 9] = [
    "--published-graph",
    FLAG_ARTIFACT_ID,
    FLAG_BRANCH,
    FLAG_VERSION_PIN,
    FLAG_VERSION_RANGE,
    FLAG_SESSION_ID,
    FLAG_SHADOW_ID,
    FLAG_CARD_ID,
    FLAG_AGENT_ID,
];

/// The snapshot ceiling a mint pins a spawn to. `@LATEST` is a CALLER-resolved
/// placeholder: [`Self::Latest`] reaching [`compile_authority_overlay`] is
/// fail-loud [`GateError::UnresolvedLatest`] — a mint pins a CONCRETE snapshot
/// only (a live head in a mint would defeat the pin).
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
    /// The ONE work card the spawn may reach, and the author it writes as. `None`
    /// binds no card, and a mint whose ceiling keeps a card-shaped tool then
    /// refuses ([`GateError::UnboundCardTool`]) rather than leaving the card open.
    pub card: Option<CardScope>,
    /// The ONE node the spawn may write, and the claim it writes under. `Some`
    /// pins `node_id` and `caller_id` on every kept tool declaring them at the top
    /// level, so a one-node agent can neither see nor change either.
    /// `None` pins neither: a read tool's `node_id` is then the agent's
    /// to choose.
    pub node: Option<NodeScope>,
    /// The route the spawn runs under. `Some` pins `spawn_agent_type` and
    /// `spawn_model` on every kept tool declaring them; `None` with such a tool
    /// kept refuses ([`GateError::UnboundRouteTool`]).
    pub route: Option<RouteScope>,
}

/// The route half of a [`SpawnScope`]: the agent type the step declared, and
/// the model its route runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteScope {
    /// The `agent_routes` key the spawn was routed by (non-blank).
    pub agent_type: String,
    /// The model that route runs (non-blank).
    pub model: String,
}

/// The node half of a [`SpawnScope`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeScope {
    /// The node id, in the corpus wire spelling (non-blank).
    pub node_id: String,
    /// The claim holder the node was claimed under (non-blank). The server
    /// refuses a submit whose holder differs, so pinning it keeps a one-node
    /// agent's write inside the claim its driver took.
    pub caller_id: String,
}

/// The card half of a [`SpawnScope`]: pinned as `card_id`/`agent_id` on every kept
/// card tool AND bound on the serve argv, so neither layer alone decides it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardScope {
    /// The work card key (non-empty).
    pub card_id: String,
    /// The author every card write is recorded as (non-empty).
    pub agent_id: String,
}

/// The corpus half of a [`SessionScope`]: one artifact, one branch, one concrete snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorpusScope {
    /// The single artifact id the session may read (non-empty).
    pub artifact_id: String,
    /// The single branch the session may read (non-empty).
    pub branch: String,
    /// The concrete snapshot — [`SnapshotPin::Latest`] is rejected.
    pub snapshot: SnapshotPin,
}

/// How a [`SessionScope`] reaches cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardReach {
    /// No card is bound, so a kept tool taking a card pin is refused
    /// ([`GateError::UnboundCardTool`]).
    Unbound,
    /// Kept card tools name their card freely, and the serve's own reach check is the
    /// only card boundary. The mint records it: each card argument left open is an
    /// explicit passthrough, and one a write takes only from a pinned agent is forbidden.
    Free,
}

/// The scope of a session launched by hand rather than spawned: a board session needs
/// no corpus, so the corpus is optional here and its pins are minted only when a kept
/// tool takes them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionScope {
    /// The session name (mint identity, non-empty).
    pub session: String,
    /// The corpus the session may read. `None` refuses every kept corpus tool
    /// ([`GateError::UnboundCorpusTool`]); `Some` with no kept corpus tool is refused
    /// too ([`GateError::UnusedCorpusScope`]).
    pub corpus: Option<CorpusScope>,
    /// How kept card tools reach cards.
    pub card: CardReach,
    /// The board name the session writes as. `Some` pins `author` on every kept tool
    /// declaring it, and a free-reach `agent_id` that is the writer, so the session
    /// cannot write as anyone else. `None` leaves them the agent's to name.
    pub author: Option<String>,
}

impl SessionScope {
    /// The spawn scope a bound serve's argv is materialized from: the corpus, and no
    /// card, node or route. `None` when the session binds no corpus.
    #[must_use]
    pub fn spawn_scope(&self) -> Option<SpawnScope> {
        self.corpus.as_ref().map(|corpus| SpawnScope {
            workflow_id: self.session.clone(),
            artifact_id: corpus.artifact_id.clone(),
            branch: corpus.branch.clone(),
            snapshot: corpus.snapshot,
            card: None,
            node: None,
            route: None,
        })
    }
}

/// How a scope reaches cards, as the compiler reads it.
enum CardView<'a> {
    Bound(&'a CardScope),
    Unbound,
    Free,
}

/// One view over a [`SpawnScope`] or a [`SessionScope`], so both compile and verify
/// through the same code.
struct Reach<'a> {
    workflow_id: &'a str,
    corpus: Option<(&'a str, &'a str, SnapshotPin)>,
    card: CardView<'a>,
    node: Option<&'a NodeScope>,
    route: Option<&'a RouteScope>,
    author: Option<&'a str>,
    /// A session's corpus is optional, so one that binds nothing is refused; a spawn
    /// always carries one and is not held to it.
    refuse_unused_corpus: bool,
}

impl<'a> Reach<'a> {
    fn of_spawn(scope: &'a SpawnScope) -> Self {
        Self {
            workflow_id: &scope.workflow_id,
            corpus: Some((&scope.artifact_id, &scope.branch, scope.snapshot)),
            card: scope
                .card
                .as_ref()
                .map_or(CardView::Unbound, CardView::Bound),
            node: scope.node.as_ref(),
            route: scope.route.as_ref(),
            author: None,
            refuse_unused_corpus: false,
        }
    }

    fn of_session(scope: &'a SessionScope) -> Self {
        Self {
            workflow_id: &scope.session,
            corpus: scope
                .corpus
                .as_ref()
                .map(|c| (c.artifact_id.as_str(), c.branch.as_str(), c.snapshot)),
            card: match scope.card {
                CardReach::Unbound => CardView::Unbound,
                CardReach::Free => CardView::Free,
            },
            node: None,
            route: None,
            author: scope.author.as_deref(),
            refuse_unused_corpus: true,
        }
    }
}

/// A validated corpus binding: its identity and the concrete `version_pin` spelling.
struct BoundCorpus<'a> {
    artifact_id: &'a str,
    branch: &'a str,
    snapshot: i64,
    version_pin: String,
}

/// The compiled per-spawn authority overlay.
///
/// [`Self::overlay`] narrows the sealed base by pinning the authority triple on
/// every kept authority-shaped tool, and forbidding the snapshot args a
/// pair-shaped tool must never receive; feed it to [`mint_gate`]/
/// [`mint_and_seed`] as the `overlay`.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledOverlay {
    /// The narrowing overlay pinning the authority triple.
    pub overlay: Policy,
}

/// Which authority shape a tool's live schema exposes.
enum AuthorityShape {
    /// Exposes none of the authority triple — not an authority tool, skipped.
    None,
    /// Exposes all three required args — pin them.
    Full,
    /// Exposes EXACTLY `artifact_id` + `branch` and no snapshot arg — the WgS
    /// write/GDD shape (`hylla_graph_edit`, `hylla_gdd_commit|resume|abandon`, the
    /// mode-2 metadata legs) and `hylla_submit_concepts`. Pin the
    /// pair and FORBID the snapshot args, so the record itself proves the agent
    /// cannot name a snapshot; the serve argv binds the one the spawn runs at.
    Pair,
    /// Exposes any OTHER partial subset — a scope hole, fail-loud.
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
///
/// The PAIR case (`artifact_id`+`branch`, no snapshot arg) is a real wire shape,
/// not a hole a caller chose: every `WgS` write tool in `hylla-mcp` declares the
/// pair and no `version_pin` (a write lands in the session's working band, which is
/// derived server-side, so there is no snapshot for the caller to pass). Treating
/// it as [`AuthorityShape::Partial`] fail-closed the whole gdd-editor route.
fn classify_authority(schema: &Value) -> AuthorityShape {
    let present: Vec<&'static str> = AUTHORITY_REQUIRED
        .into_iter()
        .filter(|arg| schema_has_arg(schema, arg))
        .collect();
    // A `version_range` with no triple is itself a partial authority surface (a
    // window with nothing to pin) — treat it as present so it fails loud.
    let range_only = present.is_empty() && schema_has_arg(schema, ARG_VERSION_RANGE);
    let is_pair =
        present.len() == 2 && present.contains(&ARG_ARTIFACT_ID) && present.contains(&ARG_BRANCH);
    match present.len() {
        0 if !range_only => AuthorityShape::None,
        3 => AuthorityShape::Full,
        _ if is_pair => AuthorityShape::Pair,
        _ => {
            let missing: Vec<&'static str> = AUTHORITY_REQUIRED
                .into_iter()
                .filter(|arg| !present.contains(arg))
                .collect();
            AuthorityShape::Partial { present, missing }
        }
    }
}

/// The snapshot args a pair-shaped tool must never receive. Neither exists on
/// such a tool today, and lagom's [`ArgPolicy::Forbid`] is valid on an
/// undeclared arg, so the forbid is what keeps it that way if the server ever
/// grows one: the agent's call carrying it is refused by name.
const PAIR_FORBIDDEN: [&str; 2] = [ARG_VERSION_PIN, ARG_VERSION_RANGE];

/// Build the pinned [`ToolPolicy`] for one authority-shaped tool: every arg the
/// shape exposes is [`ArgPolicy::Pin`]ned to the scope's fixed value.
///
/// `version_pin: None` = the [`AuthorityShape::Pair`] case — the arg does not exist
/// on this tool's schema, so it cannot be pinned (lagom `validate` rejects a pin
/// on an absent arg). It is [`ArgPolicy::Forbid`]den instead, with
/// `version_range`, and the snapshot rides the spawn's serve argv.
fn pinned_tool_policy(artifact_id: &str, branch: &str, version_pin: Option<&str>) -> ToolPolicy {
    let mut args: BTreeMap<String, ArgPolicy> = BTreeMap::new();
    args.insert(
        ARG_ARTIFACT_ID.to_string(),
        ArgPolicy::Pin(json!(artifact_id)),
    );
    args.insert(ARG_BRANCH.to_string(), ArgPolicy::Pin(json!(branch)));
    match version_pin {
        Some(version_pin) => {
            args.insert(
                ARG_VERSION_PIN.to_string(),
                ArgPolicy::Pin(json!(version_pin)),
            );
        }
        None => {
            for arg in PAIR_FORBIDDEN {
                args.insert(arg.to_string(), ArgPolicy::Forbid);
            }
        }
    }
    ToolPolicy {
        args,
        ..Default::default()
    }
}

/// Names of the `upstream` tools `base` keeps, by lagom's own [`project`], so a caller
/// judging the kept surface sees exactly what the proxy will advertise.
#[must_use]
pub fn kept_tools(upstream: &[ToolDef], base: &Policy) -> BTreeSet<String> {
    project(upstream, base)
        .into_iter()
        .map(|d| d.name)
        .collect()
}

/// Compile a [`SpawnScope`] into a narrowing lagom overlay that pins the
/// authority triple on every KEPT authority-shaped tool (AC1).
///
/// - `scope` — the per-spawn authority; a [`SnapshotPin::Latest`] or an empty
///   identity field fails loud BEFORE any policy work.
/// - `base` — the sealed role ceiling the route names; its kept set (via real lagom [`project`]) scopes which tools
///   get pinned. Left sealed — runtime authority is the overlay only (AC5).
/// - `upstream` — the LIVE `tools/list` [`ToolDef`]s; the compiler reads their
///   schemas to detect the authority shape (AC2) and lagom [`validate`] confirms
///   every pin references a real, correctly-typed arg.
///
/// `version_pin` is pinned to the CONCRETE `snapshot:<N>` wire spelling — never
/// `@LATEST`. On a full-triple tool `version_range` is the ceiling's to declare:
/// the server holds its upper bound at or below the pin
/// (`authority_gate::resolve_bounded_read`, never clamped).
///
/// **Pair-shaped tools (WFAUTH-3).** A kept tool exposing EXACTLY
/// `artifact_id`+`branch` (every `WgS` write tool: `hylla_graph_edit`, the mode-2
/// metadata legs, `hylla_gdd_commit|resume|abandon`, and
/// `hylla_submit_concepts`) gets that pair pinned and `version_pin` and
/// `version_range` forbidden; the serve argv ([`materialize_authority_upstream`])
/// binds the snapshot. Any OTHER partial subset still fails loud. Two
/// consequences a caller must know:
/// (1) pair-pinning is only sound when the SAME spawn's upstream argv carries the
/// tuple — `spawn_one` pairs them, so a direct caller of this fn that mints over an
/// unbound upstream would bind only artifact+branch;
/// (2) the mode-2 legs' `corpus` flag becomes unreachable for a pinned spawn (the
/// injected `artifact_id`/`branch` make `corpus: true` a fail-loud
/// `GddToolError::CorpusScopeConflict`) — a narrowing, recorded, not silent.
///
/// # Errors
/// - [`GateError::EmptyScopeField`] / [`GateError::UnresolvedLatest`] — bad scope.
/// - [`GateError::PartialAuthorityTool`] — a kept tool exposes a partial triple
///   that is NOT the `artifact_id`+`branch` pair.
/// - [`GateError::UnboundCardTool`] — a kept tool takes a card pin and the scope
///   binds no card.
/// - [`GateError::Widen`] — the overlay somehow widens the base (never for pins).
/// - [`GateError::SchemaDrift`] — a pin references a vanished/mistyped arg.
///
/// **Card tools.** With a [`CardScope`], every kept tool declaring `card_id` or
/// `agent_id` gets each declared one pinned to the scope's card and author.
///
/// **Band tools.** Every kept tool declaring `edge_version` (`hylla_submit_concepts`)
/// gets it pinned to the scope snapshot's committed band, so the version a write
/// carries is the spawn's, never the agent's; a snapshot off a band boundary is
/// [`GateError::UncommittedEdgeBand`].
pub fn compile_authority_overlay(
    scope: &SpawnScope,
    base: &Policy,
    upstream: &[ToolDef],
) -> Result<CompiledOverlay, GateError> {
    compile_reach(&Reach::of_spawn(scope), base, upstream)
}

/// Compile a [`SessionScope`] into a narrowing lagom overlay: the corpus pins of
/// [`compile_authority_overlay`] when the session binds a corpus, the card reach it
/// declares, and its board name pinned as the writer.
///
/// # Errors
/// Every [`compile_authority_overlay`] error, and:
/// - [`GateError::UnboundCorpusTool`] — a kept tool reads or writes the corpus and the
///   session binds none.
/// - [`GateError::UnusedCorpusScope`] — the session binds a corpus no kept tool uses.
/// - [`GateError::EmptyScopeField`] — a blank session name or author.
pub fn compile_session_overlay(
    scope: &SessionScope,
    base: &Policy,
    upstream: &[ToolDef],
) -> Result<CompiledOverlay, GateError> {
    compile_reach(&Reach::of_session(scope), base, upstream)
}

fn compile_reach(
    reach: &Reach<'_>,
    base: &Policy,
    upstream: &[ToolDef],
) -> Result<CompiledOverlay, GateError> {
    let corpus = validate_reach(reach)?;

    // Only tools the sealed ceiling actually exposes get pinned; dropped tools stay dropped.
    let kept = kept_tools(upstream, base);

    let mut overlay = Policy {
        default_presence: base.default_presence,
        tools: BTreeMap::new(),
    };

    let mut corpus_kept = false;
    for tool in upstream {
        if !kept.contains(&tool.name) {
            continue;
        }
        let shape = classify_authority(&tool.input_schema);
        let (bound, version_pin) = match (shape, &corpus) {
            (AuthorityShape::None, _) => continue,
            (AuthorityShape::Partial { present, missing }, _) => {
                return Err(GateError::PartialAuthorityTool {
                    tool: tool.name.clone(),
                    present,
                    missing,
                });
            }
            (AuthorityShape::Pair | AuthorityShape::Full, None) => {
                return Err(GateError::UnboundCorpusTool {
                    tool: tool.name.clone(),
                });
            }
            (AuthorityShape::Pair, Some(bound)) => (bound, None),
            (AuthorityShape::Full, Some(bound)) => (bound, Some(bound.version_pin.as_str())),
        };
        corpus_kept = true;
        overlay.tools.insert(
            tool.name.clone(),
            pinned_tool_policy(bound.artifact_id, bound.branch, version_pin),
        );
    }

    // Defense-in-depth via real lagom fns: merge proves narrow-only; validate
    // proves every pin references a real, correctly-typed arg on the live surface
    // (AC2 "via lagom validate"). A hand-built overlay could otherwise smuggle a
    // pin onto a vanished arg — caught loud here, never forwarded.
    pin_card_tools(reach, upstream, &kept, &mut overlay)?;
    pin_node_tools(reach.node, upstream, &kept, &mut overlay)?;
    corpus_kept |= pin_edge_version(corpus.as_ref(), upstream, &kept, &mut overlay)?;
    pin_route_tools(reach.route, upstream, &kept, &mut overlay)?;
    pin_author(reach.author, upstream, &kept, &mut overlay);

    if reach.refuse_unused_corpus
        && !corpus_kept
        && let Some(bound) = &corpus
    {
        return Err(GateError::UnusedCorpusScope {
            artifact_id: bound.artifact_id.to_owned(),
            branch: bound.branch.to_owned(),
        });
    }

    let merged = merge(base, &overlay)?;
    validate(&merged, upstream).map_err(|errs| GateError::SchemaDrift(join_drift(&errs)))?;

    Ok(CompiledOverlay { overlay })
}

/// Whether a tool's JSON-Schema lists `arg` in its top-level `required` array.
fn schema_requires(schema: &Value, arg: &str) -> bool {
    schema
        .get("required")
        .and_then(Value::as_array)
        .is_some_and(|required| required.iter().any(|v| v.as_str() == Some(arg)))
}

/// Pin the scope's card on every KEPT tool declaring [`ARG_CARD_ID`] or
/// [`ARG_AGENT_ID`], each arg the tool declares, merged into whatever authority
/// pins that tool already carries.
///
/// With [`CardReach::Free`] no card is pinned. A card argument the tool also names
/// another way (`card_id` beside `card_key`, `agent_id` beside `author`) is the pinned
/// agent's spelling, which an unpinned serve refuses, so it is forbidden when optional.
/// Otherwise `agent_id` is the writer and is pinned to the scope's author when there is
/// one; every other card argument stays an explicit passthrough, so the record says the
/// reach was free.
///
/// # Errors
/// [`GateError::UnboundCardTool`] when such a tool is kept and the scope binds no
/// card and no free reach.
fn pin_card_tools(
    reach: &Reach<'_>,
    upstream: &[ToolDef],
    kept: &BTreeSet<String>,
    overlay: &mut Policy,
) -> Result<(), GateError> {
    for tool in upstream.iter().filter(|tool| kept.contains(&tool.name)) {
        let schema = &tool.input_schema;
        let declared: Vec<&'static str> = CARD_ARGS
            .into_iter()
            .filter(|arg| schema_has_arg(schema, arg))
            .collect();
        if declared.is_empty() {
            continue;
        }
        let args = match reach.card {
            CardView::Unbound => {
                return Err(GateError::UnboundCardTool {
                    tool: tool.name.clone(),
                });
            }
            CardView::Bound(_) | CardView::Free => {
                &mut overlay.tools.entry(tool.name.clone()).or_default().args
            }
        };
        for arg in declared {
            let policy = match reach.card {
                CardView::Bound(card) if arg == ARG_CARD_ID => ArgPolicy::Pin(json!(card.card_id)),
                CardView::Bound(card) => ArgPolicy::Pin(json!(card.agent_id)),
                CardView::Free => {
                    let other = if arg == ARG_CARD_ID {
                        ARG_CARD_KEY
                    } else {
                        ARG_AUTHOR
                    };
                    match reach.author {
                        _ if schema_has_arg(schema, other) && !schema_requires(schema, arg) => {
                            ArgPolicy::Forbid
                        }
                        Some(author) if arg == ARG_AGENT_ID => ArgPolicy::Pin(json!(author)),
                        _ => ArgPolicy::Passthrough,
                    }
                }
                CardView::Unbound => continue,
            };
            args.insert(arg.to_string(), policy);
        }
    }
    Ok(())
}

/// Pin `author` on every KEPT tool declaring it, so a session bound to a board name
/// writes only as that name.
fn pin_author(
    author: Option<&str>,
    upstream: &[ToolDef],
    kept: &BTreeSet<String>,
    overlay: &mut Policy,
) {
    let Some(author) = author else {
        return;
    };
    for tool in upstream.iter().filter(|tool| kept.contains(&tool.name)) {
        if schema_has_arg(&tool.input_schema, ARG_AUTHOR) {
            overlay
                .tools
                .entry(tool.name.clone())
                .or_default()
                .args
                .insert(ARG_AUTHOR.to_string(), ArgPolicy::Pin(json!(author)));
        }
    }
}

/// Pin the scope's node on every KEPT tool declaring a top-level [`ARG_NODE_ID`] or
/// [`ARG_CALLER_ID`], merged into whatever pins that tool already carries.
///
/// Top level only, because lagom pins top-level args only: a `node_id` nested in
/// an array item is out of its reach, which is why the one-node write tool
/// carries its binding at the top and the server holds every item to it.
///
/// # Errors
/// [`GateError::UnpinnableNodeScope`] when the scope binds a node and no kept tool
/// declares `node_id`.
fn pin_node_tools(
    node: Option<&NodeScope>,
    upstream: &[ToolDef],
    kept: &BTreeSet<String>,
    overlay: &mut Policy,
) -> Result<(), GateError> {
    let Some(node) = node else {
        return Ok(());
    };
    let mut pinned_node = false;
    for tool in upstream.iter().filter(|tool| kept.contains(&tool.name)) {
        for (arg, value) in [
            (ARG_NODE_ID, &node.node_id),
            (ARG_CALLER_ID, &node.caller_id),
        ] {
            if !schema_has_arg(&tool.input_schema, arg) {
                continue;
            }
            pinned_node |= arg == ARG_NODE_ID;
            overlay
                .tools
                .entry(tool.name.clone())
                .or_default()
                .args
                .insert(arg.to_string(), ArgPolicy::Pin(json!(value)));
        }
    }
    if pinned_node {
        Ok(())
    } else {
        Err(GateError::UnpinnableNodeScope {
            node_id: node.node_id.clone(),
        })
    }
}

/// Pin the scope's route on every KEPT tool declaring a top-level
/// [`ARG_SPAWN_AGENT_TYPE`] or [`ARG_SPAWN_MODEL`], each arg the tool declares.
///
/// # Errors
/// [`GateError::UnboundRouteTool`] when such a tool is kept and the scope binds
/// no route, or a blank one.
fn pin_route_tools(
    route: Option<&RouteScope>,
    upstream: &[ToolDef],
    kept: &BTreeSet<String>,
    overlay: &mut Policy,
) -> Result<(), GateError> {
    for tool in upstream.iter().filter(|tool| kept.contains(&tool.name)) {
        let declared: Vec<&'static str> = ROUTE_ARGS
            .into_iter()
            .filter(|arg| schema_has_arg(&tool.input_schema, arg))
            .collect();
        if declared.is_empty() {
            continue;
        }
        let route = route
            .filter(|r| !r.agent_type.trim().is_empty() && !r.model.trim().is_empty())
            .ok_or_else(|| GateError::UnboundRouteTool {
                tool: tool.name.clone(),
            })?;
        let args = &mut overlay.tools.entry(tool.name.clone()).or_default().args;
        for arg in declared {
            let value = if arg == ARG_SPAWN_AGENT_TYPE {
                &route.agent_type
            } else {
                &route.model
            };
            args.insert(arg.to_string(), ArgPolicy::Pin(json!(value)));
        }
    }
    Ok(())
}

/// Pin the scope's committed band on every KEPT tool declaring a top-level
/// [`ARG_EDGE_VERSION`], so a concept write lands at the version the spawn is bound
/// to rather than one the agent picks.
///
/// Answers whether any kept tool took the pin.
///
/// # Errors
/// [`GateError::UncommittedEdgeBand`] when such a tool is kept and the scope's
/// snapshot is not a committed band boundary: no band is then the spawn's own.
/// [`GateError::UnboundCorpusTool`] when such a tool is kept and no corpus is bound.
fn pin_edge_version(
    corpus: Option<&BoundCorpus<'_>>,
    upstream: &[ToolDef],
    kept: &BTreeSet<String>,
    overlay: &mut Policy,
) -> Result<bool, GateError> {
    let mut pinned = false;
    for tool in upstream.iter().filter(|tool| kept.contains(&tool.name)) {
        if !schema_has_arg(&tool.input_schema, ARG_EDGE_VERSION) {
            continue;
        }
        let Some(corpus) = corpus else {
            return Err(GateError::UnboundCorpusTool {
                tool: tool.name.clone(),
            });
        };
        let snapshot = corpus.snapshot;
        pinned = true;
        let bound = hylla_model::Snapshot::new(snapshot);
        if snapshot < 0 || !bound.is_committed() {
            return Err(GateError::UncommittedEdgeBand {
                tool: tool.name.clone(),
                snapshot,
            });
        }
        overlay
            .tools
            .entry(tool.name.clone())
            .or_default()
            .args
            .insert(
                ARG_EDGE_VERSION.to_string(),
                ArgPolicy::Pin(json!(bound.band())),
            );
    }
    Ok(pinned)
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
/// Covers PAIR tools too: their `artifact_id`/`branch` pins are verified, and so
/// are their `version_pin`/`version_range` forbids and any `edge_version` pin — a
/// record that lost one would let the agent name a version, which is drift like
/// any lost pin.
///
/// # Errors
/// - [`GateError::AuthorityDrift`] — a persisted pin or forbid differs from the
///   intended.
/// - Any [`compile_authority_overlay`] error (bad scope / partial tool / drift).
pub fn verify_authority_pins(
    scope: &SpawnScope,
    base: &Policy,
    upstream: &[ToolDef],
    record: &MintRecord,
) -> Result<(), GateError> {
    verify_reach(&Reach::of_spawn(scope), base, upstream, record)
}

/// [`verify_authority_pins`] for a [`SessionScope`]: every pin and forbid
/// [`compile_session_overlay`] intends, the author pin included, is in the record.
///
/// # Errors
/// [`GateError::AuthorityDrift`], or any [`compile_session_overlay`] error.
pub fn verify_session_pins(
    scope: &SessionScope,
    base: &Policy,
    upstream: &[ToolDef],
    record: &MintRecord,
) -> Result<(), GateError> {
    verify_archive_reach(&record.resolved.policy)?;
    verify_reach(&Reach::of_session(scope), base, upstream, record)
}

fn verify_reach(
    reach: &Reach<'_>,
    base: &Policy,
    upstream: &[ToolDef],
    record: &MintRecord,
) -> Result<(), GateError> {
    let intended = compile_reach(reach, base, upstream)?;
    let expected = merge(base, &intended.overlay)?;
    for (tool, tp) in &expected.tools {
        let found = |arg: &str| {
            record
                .resolved
                .policy
                .tools
                .get(tool)
                .and_then(|t| t.args.get(arg))
        };
        for arg in SCOPE_PINNED.into_iter().chain(["archive_reach"]) {
            let Some(ArgPolicy::Pin(want)) = tp.args.get(arg) else {
                continue;
            };
            match found(arg) {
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
        for arg in PAIR_FORBIDDEN.into_iter().chain(CARD_ARGS) {
            if !matches!(tp.args.get(arg), Some(ArgPolicy::Forbid)) {
                continue;
            }
            let other = found(arg);
            if !matches!(other, Some(ArgPolicy::Forbid)) {
                return Err(GateError::AuthorityDrift {
                    tool: tool.clone(),
                    arg,
                    expected: "forbid".to_owned(),
                    found: describe_arg(other),
                });
            }
        }
    }
    Ok(())
}

/// Validate a [`SpawnScope`]'s identity + snapshot and render the CONCRETE
/// `version_pin` wire spelling — the ONE place scope validation lives, so the arg
/// pins ([`compile_authority_overlay`]) and the upstream argv
/// ([`materialize_authority_upstream`]) can never disagree about what a valid scope
/// is or how a snapshot spells.
///
/// # Errors
/// [`GateError::EmptyScopeField`] on an empty identity field;
/// [`GateError::UnresolvedLatest`] on a [`SnapshotPin::Latest`].
fn scope_version_pin(scope: &SpawnScope) -> Result<String, GateError> {
    validate_reach(&Reach::of_spawn(scope))?
        .map(|bound| bound.version_pin)
        .ok_or(GateError::EmptyScopeField {
            field: "artifact_id",
        })
}

/// Validate a scope view and bind its corpus, when it names one.
///
/// # Errors
/// [`GateError::EmptyScopeField`] on an empty identity field;
/// [`GateError::UnresolvedLatest`] on a [`SnapshotPin::Latest`].
fn validate_reach<'a>(reach: &Reach<'a>) -> Result<Option<BoundCorpus<'a>>, GateError> {
    require_non_empty("workflow_id", reach.workflow_id)?;
    if let Some((artifact_id, branch, _)) = reach.corpus {
        require_non_empty("artifact_id", artifact_id)?;
        require_non_empty("branch", branch)?;
    }
    if let CardView::Bound(card) = reach.card {
        // `hylla serve` refuses a blank card pin at startup; refusing here keeps a
        // blank from reaching the lagom pins it would otherwise be minted into.
        require_non_blank("card_id", &card.card_id)?;
        require_non_blank("agent_id", &card.agent_id)?;
    }
    if let Some(node) = reach.node {
        require_non_blank("node_id", &node.node_id)?;
        require_non_blank("caller_id", &node.caller_id)?;
    }
    if let Some(author) = reach.author {
        require_non_blank("author", author)?;
    }
    let Some((artifact_id, branch, snapshot)) = reach.corpus else {
        return Ok(None);
    };
    match snapshot {
        SnapshotPin::Concrete(n) => Ok(Some(BoundCorpus {
            artifact_id,
            branch,
            snapshot: n,
            version_pin: format!("snapshot:{n}"),
        })),
        SnapshotPin::Latest => Err(GateError::UnresolvedLatest),
    }
}

/// Materialize the per-spawn authority tuple into the UPSTREAM's own argv: append
/// `--artifact-id <id> --branch <branch> --version-pin snapshot:<N>` to the route's
/// static [`UpstreamCommand`] (WFAUTH-2).
///
/// **Why the argv and not only the lagom pins.** The lagom overlay pins those args
/// on the tools it CAN see, but the wrapped `hylla serve` binds its OWN
/// server-side authority from its argv — and with no tuple it binds UNRESTRICTED
/// (`hylla-cli/src/cmd/serve.rs` `ScopeBinding::unrestricted()`). Without this the
/// per-request scope stopped at the mint and the upstream served the full surface,
/// so any tool lagom could not pin (e.g. a pair-shaped write tool) was unbounded.
/// Materializing the tuple is strictly NARROWING: the same identity + the same
/// concrete snapshot the mint pins, now also enforced INSIDE the server.
///
/// Applied UNCONDITIONALLY to whatever upstream the route names — an upstream that
/// is not `hylla serve` gets the flags too, rather than the gate INFERRING intent
/// from a command string (silent behavioral divergence is the failure mode
/// the fail-loud rule forbids).
///
/// `--version-range` is never materialized: the mint pins ONE concrete snapshot,
/// and the diff-window dimension stays enforced by
/// `hylla-mcp::authority_gate::resolve_bounded_read` (`upper <= pin`, never
/// clamped).
///
/// A scope carrying a [`CardScope`] also binds `--card-id <card> --agent-id <agent>`,
/// the same pair [`compile_authority_overlay`] pins on the kept card tools, so the
/// serve refuses a call naming any other card even where lagom cannot see one.
///
/// `session_id` (WFAUTH-3) additionally binds a FIXED GDD write identity as
/// `--session-id <id>`. Argv-bound, so the agent cannot forge or vary it — no WgS
/// tool exposes `session_id`/`shadow_id` as a wire arg (verified against every
/// param struct in `hylla-mcp/src/tools/gdd.rs`) — and
/// `authority_gate::enforce_write_authority` refuses any bound write whose
/// serve-side identity is absent or hollow (`McpError::WriteIdentityRequired`). A
/// blank identity is refused HERE rather than forwarded, because `hylla serve`
/// normalizes blanks to ABSENT (`requested_identity`, `cmd/serve.rs`) and would
/// then fail hollow at startup.
///
/// # Errors
/// - [`GateError::EmptyScopeField`] / [`GateError::UnresolvedLatest`] — bad scope
///   (`{field: "session_id"}` for a blank identity).
/// - [`GateError::UpstreamAuthorityPresent`] — the route's argv already carries an
///   authority flag (either spelling, `--flag value` or `--flag=value`).
pub fn materialize_authority_upstream(
    scope: &SpawnScope,
    upstream: &UpstreamCommand,
    session_id: Option<&str>,
) -> Result<UpstreamCommand, GateError> {
    let version_pin = scope_version_pin(scope)?;
    for flag in UPSTREAM_AUTHORITY_FLAGS {
        let inline = format!("{flag}=");
        if upstream
            .args
            .iter()
            .any(|arg| arg == flag || arg.starts_with(&inline))
        {
            return Err(GateError::UpstreamAuthorityPresent { flag });
        }
    }
    let mut bound = upstream.clone();
    bound.args.extend([
        FLAG_ARTIFACT_ID.to_string(),
        scope.artifact_id.clone(),
        FLAG_BRANCH.to_string(),
        scope.branch.clone(),
        FLAG_VERSION_PIN.to_string(),
        version_pin,
    ]);
    if let Some(session_id) = session_id {
        if session_id.trim().is_empty() {
            return Err(GateError::EmptyScopeField {
                field: "session_id",
            });
        }
        bound
            .args
            .extend([FLAG_SESSION_ID.to_string(), session_id.to_string()]);
    }
    if let Some(card) = &scope.card {
        bound.args.extend([
            FLAG_CARD_ID.to_string(),
            card.card_id.clone(),
            FLAG_AGENT_ID.to_string(),
            card.agent_id.clone(),
        ]);
    }
    Ok(bound)
}

/// Verify a persisted [`MintRecord`]'s upstream ARGV is exactly the argv
/// [`materialize_authority_upstream`] produces for the same scope + identity — the
/// argv sibling of [`verify_authority_pins`] (WFAUTH-2).
///
/// Re-materializes from the scope (never trusts the record's own values) and
/// compares `command` + `args`. `env` is out of scope: it carries no authority
/// dimension, so a difference there is not argv drift and is not reported here.
///
/// # Errors
/// - [`GateError::UpstreamAuthorityDrift`] — the persisted argv differs.
/// - Any [`materialize_authority_upstream`] error (bad scope / pre-existing flag).
pub fn verify_upstream_authority(
    scope: &SpawnScope,
    route_upstream: &UpstreamCommand,
    session_id: Option<&str>,
    record: &MintRecord,
) -> Result<(), GateError> {
    let expected = materialize_authority_upstream(scope, route_upstream, session_id)?;
    let found = &record.resolved.upstream;
    if expected.command == found.command && expected.args == found.args {
        return Ok(());
    }
    Err(GateError::UpstreamAuthorityDrift {
        expected: render_argv(&expected),
        found: render_argv(found),
    })
}

/// Render an [`UpstreamCommand`]'s argv (`command` + args) for a drift message.
fn render_argv(upstream: &UpstreamCommand) -> String {
    let mut parts = Vec::with_capacity(upstream.args.len() + 1);
    parts.push(upstream.command.as_str());
    parts.extend(upstream.args.iter().map(String::as_str));
    parts.join(" ")
}

/// Fail-loud guard: a required identity field must be non-empty.
fn require_non_empty(field: &'static str, value: &str) -> Result<(), GateError> {
    if value.is_empty() {
        Err(GateError::EmptyScopeField { field })
    } else {
        Ok(())
    }
}

/// Fail-loud guard: a card identity field must carry a non-whitespace character.
fn require_non_blank(field: &'static str, value: &str) -> Result<(), GateError> {
    if value.trim().is_empty() {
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

    const PROGRAM: &str = "/opt/hylla/bin/hylla";

    fn program() -> GateProgram {
        GateProgram::new(PROGRAM).expect("absolute")
    }

    /// Two upstream tools; a sealed base keeps `search` only, so the base
    /// projection = {search} and any minted projection must stay within it.
    fn upstream_defs() -> Vec<ToolDef> {
        vec![
            ToolDef::new("search", Some("Search.".into()), json!({"type": "object"})),
            ToolDef::new("ingest", Some("Ingest.".into()), json!({"type": "object"})),
        ]
    }

    /// No authority overlay ⇒ nothing exempt: the strict any-text rule applies
    /// whole, which is what every non-authority persist here is asserting about.
    fn no_admission() -> AuthorityAdmission {
        AuthorityAdmission::from_overlay(None)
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
        let path = persist_mint(&run, &record, &no_admission())
            .await
            .unwrap()
            .path;
        assert_eq!(path, run.lagom().join("mint.json"));
        assert!(path.is_file(), "mint.json must exist at {path}");
    }

    /// Obviously synthetic; never a real credential.
    const FAKE_ENV_NAME: &str = "HYLLA_FAKE_TOKEN";
    /// Obviously synthetic; never a real credential.
    const FAKE_ENV_VALUE: &str = "placeholder-not-a-credential";

    fn upstream_with_env() -> UpstreamCommand {
        UpstreamCommand {
            env: vec![(FAKE_ENV_NAME.into(), FAKE_ENV_VALUE.into())],
            ..upstream()
        }
    }

    /// Env on the `sources` leg ONLY — what a guard written against `resolved`
    /// alone leaves leaking into the same file.
    fn record_env_sources_only() -> MintRecord {
        let mut r = mint_gate("r", &sealed_base(), None, upstream()).unwrap();
        r.sources.upstream = upstream_with_env();
        r
    }

    /// Env on the `resolved` leg ONLY — the mirror case.
    fn record_env_resolved_only() -> MintRecord {
        let mut r = mint_gate("r", &sealed_base(), None, upstream()).unwrap();
        r.resolved.upstream = upstream_with_env();
        r
    }

    /// ACCEPTANCE, EXECUTED AGAINST REAL DISK BYTES: an env value on EITHER leg
    /// never reaches the persisted record.
    ///
    /// Two controls stop the absence assertion passing for the wrong reason.
    /// First, the serializer is proved to WOULD emit that value from that leg.
    /// Second, an env-free record is persisted through the production writer and
    /// its path asserted equal to the one read back — so the bytes are read where
    /// production actually writes, and a file that is simply not found is a loud
    /// failure rather than an empty string that trivially lacks the value.
    #[tokio::test]
    async fn persisted_mint_bytes_carry_no_env_value_from_either_leg() {
        for record in [record_env_sources_only(), record_env_resolved_only()] {
            let serialized = serde_json::to_vec_pretty(&record).unwrap();
            assert!(
                String::from_utf8_lossy(&serialized).contains(FAKE_ENV_VALUE),
                "oracle control: this leg must be serializable, else absence proves nothing"
            );

            let (_tmp, run) = seeded().await;
            let path = run.lagom().join(MINT_FILE);
            let clean = mint_gate("r", &sealed_base(), None, upstream()).unwrap();
            assert_eq!(
                persist_mint(&run, &clean, &no_admission())
                    .await
                    .unwrap()
                    .path,
                path,
                "oracle control: production must write the record where this test reads it"
            );

            let err = persist_mint(&run, &record, &no_admission())
                .await
                .unwrap_err();
            assert!(
                matches!(err, GateError::EnvValuesNotPersistable { .. }),
                "got {err:?}"
            );
            let on_disk = tokio::fs::read(path.as_std_path())
                .await
                .expect("persisted record must exist; absence would make this oracle vacuous");
            assert!(
                !String::from_utf8_lossy(&on_disk).contains(FAKE_ENV_VALUE),
                "env value reached {path}"
            );
        }

        // Production route: `mint` copies one upstream into BOTH legs.
        let (_tmp, run) = seeded().await;
        let err = mint_and_seed(
            &run,
            "r",
            &sealed_base(),
            None,
            upstream_with_env(),
            "hylla",
            &program(),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(err, GateError::EnvValuesNotPersistable { .. }),
            "got {err:?}"
        );
        // Ranged over the DIRECTORY, not a filename: a refused persist creates no
        // file at all, so a rename cannot leave this asserting about the wrong one.
        let lagom = run.lagom();
        let mut entries = tokio::fs::read_dir(lagom.as_std_path()).await.unwrap();
        assert!(
            entries.next_entry().await.unwrap().is_none(),
            "refused persist must create no file in {lagom}"
        );
    }

    /// POSITIVE CONTROL on the refusal itself: it FIRES, and names the VARIABLE
    /// and never its value.
    #[tokio::test]
    async fn persist_refusal_fires_and_names_variables_only() {
        let (_tmp, run) = seeded().await;
        let err = persist_mint(&run, &record_env_sources_only(), &no_admission())
            .await
            .unwrap_err();
        let GateError::EnvValuesNotPersistable { vars } = &err else {
            panic!("expected EnvValuesNotPersistable, got {err:?}");
        };
        assert_eq!(vars, &vec![FAKE_ENV_NAME.to_string()]);
        for rendered in [format!("{err}"), format!("{err:?}")] {
            assert!(rendered.contains(FAKE_ENV_NAME), "must name the variable");
            assert!(
                !rendered.contains(FAKE_ENV_VALUE),
                "refusal must never carry a value"
            );
        }
    }

    #[test]
    fn archive_reach_text_admission_is_only_the_own_pin_on_archive_tools() {
        for tool in ["hylla_card_archive", "hylla_card_unarchive", "hylla_search"] {
            for arg in ["archive_reach", "other"] {
                for rule in [
                    ArgPolicy::Pin(json!("own")),
                    ArgPolicy::Pin(json!("unknown")),
                    ArgPolicy::Default(json!("own")),
                    ArgPolicy::Pin(json!(["own"])),
                ] {
                    let admitted = matches!(tool, "hylla_card_archive" | "hylla_card_unarchive")
                        && arg == "archive_reach"
                        && rule == ArgPolicy::Pin(json!("own"));
                    let mut record = mint_gate("reach", &sealed_base(), None, upstream()).unwrap();
                    let mut policy = record.resolved.policy.tools["search"].clone();
                    policy.args.clear();
                    policy.args.insert(arg.into(), rule);
                    record.resolved.policy.tools.clear();
                    record.resolved.policy.tools.insert(tool.into(), policy);
                    assert_eq!(
                        reject_free_form_values(&record, &no_admission()).is_ok(),
                        admitted,
                        "{tool}.{arg}: {:?}",
                        record.resolved.policy
                    );
                }
            }
        }
    }

    /// Obviously synthetic; never a real credential.
    const FAKE_PIN_VALUE: &str = "placeholder-not-a-credential-pin";

    /// Buried under object→array→object so a top-level-key scan cannot see it:
    /// the guard must RANGE over nesting, not sample.
    fn nested_placeholder() -> Value {
        json!({ "outer": [{ "inner": FAKE_PIN_VALUE }] })
    }

    /// Free-form path ONE: `resolved.policy` reaches [`ArgPolicy::Pin`]'s
    /// unbounded [`Value`].
    fn record_free_form_policy_pin() -> MintRecord {
        let mut r = mint_gate("r", &sealed_base(), None, upstream()).unwrap();
        r.resolved
            .policy
            .tools
            .get_mut("search")
            .expect("sealed base keeps `search`")
            .args
            .insert("token".to_string(), ArgPolicy::Pin(nested_placeholder()));
        r
    }

    /// Free-form path TWO: `sources.dynamic_inputs` is a bare [`Value`].
    fn record_free_form_dynamic_inputs() -> MintRecord {
        let mut r = mint_gate("r", &sealed_base(), None, upstream()).unwrap();
        r.sources.dynamic_inputs = nested_placeholder();
        r
    }

    /// ACCEPTANCE, EXECUTED AGAINST REAL DISK BYTES: a placeholder buried in
    /// EITHER free-form path never reaches the persisted record.
    ///
    /// Same two controls as the env oracle — the serializer is proved to WOULD
    /// emit the placeholder from that path, and an env-free record is persisted
    /// through the production writer with its path asserted equal to the one read
    /// back — so a missing file is a loud failure rather than an empty string
    /// that trivially lacks the value.
    #[tokio::test]
    async fn persisted_mint_bytes_carry_no_free_form_value_from_either_path() {
        for record in [
            record_free_form_policy_pin(),
            record_free_form_dynamic_inputs(),
        ] {
            let serialized = serde_json::to_vec_pretty(&record).unwrap();
            assert!(
                String::from_utf8_lossy(&serialized).contains(FAKE_PIN_VALUE),
                "oracle control: this path must be serializable, else absence proves nothing"
            );

            let (_tmp, run) = seeded().await;
            let path = run.lagom().join(MINT_FILE);
            let clean = mint_gate("r", &sealed_base(), None, upstream()).unwrap();
            assert_eq!(
                persist_mint(&run, &clean, &no_admission())
                    .await
                    .unwrap()
                    .path,
                path,
                "oracle control: production must write the record where this test reads it"
            );

            let err = persist_mint(&run, &record, &no_admission())
                .await
                .unwrap_err();
            assert!(
                matches!(err, GateError::FreeFormValuesNotPersistable { .. }),
                "got {err:?}"
            );
            let on_disk = tokio::fs::read(path.as_std_path())
                .await
                .expect("persisted record must exist; absence would make this oracle vacuous");
            assert!(
                !String::from_utf8_lossy(&on_disk).contains(FAKE_PIN_VALUE),
                "free-form value reached {path}"
            );
        }
    }

    /// POSITIVE CONTROL on the refusal: it FIRES, names the SITE, and never the
    /// value.
    #[tokio::test]
    async fn free_form_refusal_fires_and_names_sites_only() {
        let (_tmp, run) = seeded().await;
        let err = persist_mint(&run, &record_free_form_policy_pin(), &no_admission())
            .await
            .unwrap_err();
        let GateError::FreeFormValuesNotPersistable { sites } = &err else {
            panic!("expected FreeFormValuesNotPersistable, got {err:?}");
        };
        assert_eq!(sites, &vec!["resolved.policy tool `search` arg `token`"]);
        for rendered in [format!("{err}"), format!("{err:?}")] {
            assert!(rendered.contains("token"), "must name the site");
            assert!(
                !rendered.contains(FAKE_PIN_VALUE),
                "refusal must never carry a value"
            );
        }
    }

    /// POSITIVE CONTROL on the GUARD: a blanket refusal would satisfy the oracle
    /// above, so the module's OWN authority mint — string pins on the identity
    /// triple, plus the overlay echoed into `dynamic_inputs` — must still persist.
    #[tokio::test]
    async fn authority_pinned_record_still_persists() {
        let (_tmp, run) = seeded().await;
        let compiled =
            compile_authority_overlay(&scope_snap(5), &authority_base(), &authority_upstream())
                .unwrap();
        let record =
            mint_gate("r", &authority_base(), Some(&compiled.overlay), upstream()).unwrap();
        assert!(
            !record.sources.dynamic_inputs.is_null(),
            "control: the overlay must actually reach dynamic_inputs"
        );
        persist_mint(
            &run,
            &record,
            &AuthorityAdmission::from_overlay(Some(&compiled.overlay)),
        )
        .await
        .expect("authority pins are the declared scope, not free-form payload");
    }

    /// Obviously synthetic; never a real credential.
    const FAKE_SCOPE_PIN: &str = "placeholder-not-a-credential-scope";

    /// The decoy arg's pinned value, DISTINCT from [`FAKE_SCOPE_PIN`] by
    /// construction. Sharing one constant collapses "the decoy's value" and "this
    /// arg's value" into the same bytes, and an admission keyed by `(arg, value)`
    /// then reads identically to one keyed by value-anywhere-in-this-tool.
    /// Obviously synthetic; never a real credential.
    const FAKE_DECOY_PIN: &str = "placeholder-not-a-credential-decoy";

    /// Every `(ArgPolicy, Value)` shape the matrix oracle ranges over, with the
    /// expected admission. TOTAL match, no wildcard at any depth, so a new
    /// [`ArgPolicy`], [`Constraint`] or [`Value`] arm forces an ARM here.
    ///
    /// An arm is NOT a candidate: nothing forces [`admission_candidates`] to
    /// present the new shape, so after the trivial `E0004` fix it can still go
    /// unexercised. TWO mechanisms bound the exemption and naming one hides the
    /// other: the `Pin`-only destructure in [`AuthorityAdmission::admits`] refuses
    /// every non-`Pin` arm, and [`AuthorityAdmission::from_overlay`]'s `is_string`
    /// harvest plus the value equality refuse a non-string pin — which PASSES the
    /// destructure. Neither of them is this list.
    fn admission_case(policy: &ArgPolicy) -> (&'static str, bool) {
        match policy {
            ArgPolicy::Pin(Value::String(_)) => ("pin/string", true),
            ArgPolicy::Pin(Value::Null) => ("pin/null", false),
            ArgPolicy::Pin(Value::Bool(_)) => ("pin/bool", false),
            ArgPolicy::Pin(Value::Number(_)) => ("pin/number", false),
            ArgPolicy::Pin(Value::Array(_)) => ("pin/array", false),
            ArgPolicy::Pin(Value::Object(_)) => ("pin/object", false),
            ArgPolicy::Default(Value::String(_)) => ("default/string", false),
            ArgPolicy::Default(Value::Null) => ("default/null", false),
            ArgPolicy::Default(Value::Bool(_)) => ("default/bool", false),
            ArgPolicy::Default(Value::Number(_)) => ("default/number", false),
            ArgPolicy::Default(Value::Array(_)) => ("default/array", false),
            ArgPolicy::Default(Value::Object(_)) => ("default/object", false),
            ArgPolicy::Constrain(Constraint::Enum(_)) => ("constrain/enum", false),
            ArgPolicy::Constrain(Constraint::Range { .. }) => ("constrain/range", false),
            ArgPolicy::Constrain(Constraint::Pattern(_)) => ("constrain/pattern", false),
            ArgPolicy::Passthrough => ("passthrough", false),
            ArgPolicy::Forbid => ("forbid", false),
        }
    }

    /// The arms [`admission_case`] enumerates, written BY HAND so the matrix
    /// cannot read its answer off the thing it checks.
    ///
    /// A new upstream arm is forced in one step away, by the compiler: E0004
    /// lands before this list is ever consulted. Both forcing sites are in the
    /// LIB target — [`admission_case`] under `cfg(test)`, and in production
    /// [`free_form_text_sites`] for a new [`ArgPolicy`] or [`Constraint`] arm,
    /// [`carries_text`] for a new [`Value`] arm. Equality against the
    /// candidate-derived tags catches the other direction — a candidate dropped
    /// or duplicated in [`admission_candidates`].
    const ADMISSION_TAGS: [&str; 17] = [
        "pin/string",
        "pin/null",
        "pin/bool",
        "pin/number",
        "pin/array",
        "pin/object",
        "default/string",
        "default/null",
        "default/bool",
        "default/number",
        "default/array",
        "default/object",
        "constrain/enum",
        "constrain/range",
        "constrain/pattern",
        "passthrough",
        "forbid",
    ];

    /// One candidate per arm. Every value-carrying shape carries the SAME string
    /// the paired overlay pins, so a widened admission cannot pass by carrying a
    /// value the pin never fixed.
    fn admission_candidates() -> Vec<ArgPolicy> {
        vec![
            ArgPolicy::Pin(json!(FAKE_SCOPE_PIN)),
            ArgPolicy::Pin(Value::Null),
            ArgPolicy::Pin(json!(true)),
            ArgPolicy::Pin(json!(7)),
            ArgPolicy::Pin(json!([FAKE_SCOPE_PIN])),
            ArgPolicy::Pin(json!({ "k": FAKE_SCOPE_PIN })),
            ArgPolicy::Default(json!(FAKE_SCOPE_PIN)),
            ArgPolicy::Default(Value::Null),
            ArgPolicy::Default(json!(true)),
            ArgPolicy::Default(json!(7)),
            ArgPolicy::Default(json!([FAKE_SCOPE_PIN])),
            ArgPolicy::Default(json!({ "k": FAKE_SCOPE_PIN })),
            ArgPolicy::Constrain(Constraint::Enum(vec![json!(FAKE_SCOPE_PIN)])),
            ArgPolicy::Constrain(Constraint::Range {
                min: Some(0.0),
                max: Some(1.0),
            }),
            ArgPolicy::Constrain(Constraint::Pattern(FAKE_SCOPE_PIN.to_string())),
            ArgPolicy::Passthrough,
            ArgPolicy::Forbid,
        ]
    }

    /// A FREE-TEXT arg of the upstream tool: declared in `authority_upstream`'s
    /// schema, absent from [`AUTHORITY_REQUIRED`]. A pin here is caller payload
    /// wearing an arg name, so it is the arg conjunct's negative side.
    const FREE_TEXT_ARG: &str = "query";

    /// The arg axis the matrix ranges over: every authority arg, plus the free
    /// one that must be REFUSED whatever shape it carries.
    const ADMISSION_ARGS: [&str; 4] = [ARG_ARTIFACT_ID, ARG_BRANCH, ARG_VERSION_PIN, FREE_TEXT_ARG];

    /// `authority_base` with `arg` declared on its kept tool, ALONGSIDE a decoy
    /// authority arg pinned to [`FAKE_DECOY_PIN`].
    ///
    /// The decoy is what makes a cross-arg bind EXPRESSIBLE, and its value must
    /// DIFFER from the candidate's. `authority_base` declares zero args, so a
    /// single-insert overlay leaves at most one pin per tool and an admission
    /// searching the tool's entry by VALUE alone is indistinguishable from one
    /// keyed by `(arg, value)`. Two entries carrying the SAME string do not fix
    /// that: the bytes still match either way. Two entries carrying DIFFERENT
    /// strings make "the decoy's value presented on this arg" a site the pin
    /// never fixed, and a value-keyed admission answers it wrong.
    fn overlay_with(arg: &str, policy: ArgPolicy) -> Policy {
        let mut p = authority_base();
        let tool = p
            .tools
            .get_mut("hylla_search")
            .expect("authority base keeps `hylla_search`");
        let decoy = AUTHORITY_REQUIRED
            .into_iter()
            .find(|a| *a != arg)
            .expect("AUTHORITY_REQUIRED holds more than one arg");
        tool.args
            .insert(decoy.to_string(), ArgPolicy::Pin(json!(FAKE_DECOY_PIN)));
        tool.args.insert(arg.to_string(), policy);
        p
    }

    /// A tool name no compiled overlay pins — the tool conjunct's negative side.
    /// [`AuthorityAdmission::admits`] takes the tool BY NAME, so an unpinned name
    /// is exactly what a lookup searching every tool's entries answers wrong.
    const UNPINNED_TOOL: &str = "notes";

    /// The value [`compile_authority_overlay`] pins for `arg` under
    /// [`scope_snap`], derived from the scope rather than restated, so the axis
    /// cannot drift from what the producer emits. DISTINCT per arg: one shared
    /// value collapses "pinned for THIS arg" and "pinned anywhere on this tool".
    fn producer_pin_for(arg: &str) -> Value {
        let scope = scope_snap(5);
        match arg {
            ARG_ARTIFACT_ID => json!(scope.artifact_id),
            ARG_BRANCH => json!(scope.branch),
            ARG_VERSION_PIN => {
                json!(scope_version_pin(&scope).expect("a concrete snapshot resolves to a pin"))
            }
            other => panic!("`{other}` is not an authority arg"),
        }
    }

    /// Every `(tool, overlay, pinned args)` shape [`compile_authority_overlay`]
    /// can EMIT, built THROUGH it from the producer's own fixtures.
    ///
    /// Cardinality is a PRODUCER property, never a test author's choice. The
    /// compiler emits exactly two: [`AuthorityShape::Full`] pins all three args,
    /// [`AuthorityShape::Pair`] pins `artifact_id`+`branch` only, and any other
    /// subset is [`AuthorityShape::Partial`] — a fail-loud refusal, so a
    /// single-pin overlay is UNEMITTABLE and ranging over one tests a shape the
    /// system cannot produce. Pair is the only shape where an authority arg is
    /// ABSENT, which is the only place a lookup falling back to another entry
    /// misbehaves, so omitting it makes that failure inexpressible.
    /// [`compile_pins_authority_triple_concrete`] and
    /// [`compile_pins_pair_shaped_write_tool`] lock the pins these carry.
    fn producer_overlays() -> Vec<(&'static str, Policy, Vec<&'static str>)> {
        let scope = scope_snap(5);
        let full = compile_authority_overlay(&scope, &authority_base(), &authority_upstream())
            .expect("the full-shaped upstream compiles")
            .overlay;
        let pair = compile_authority_overlay(&scope, &pair_base(), &pair_upstream())
            .expect("the pair-shaped upstream compiles")
            .overlay;
        vec![
            ("hylla_search", full, AUTHORITY_REQUIRED.to_vec()),
            ("hylla_graph_edit", pair, vec![ARG_ARTIFACT_ID, ARG_BRANCH]),
        ]
    }

    /// A second spawn scope. `artifact_id` and `branch` differ from
    /// [`scope_snap`]'s at every `n`, and those are the two args both producer
    /// shapes pin, so
    /// [`each_tools_pins_are_harvested_under_its_own_tool`] asserts the
    /// difference in-body rather than resting on this docstring. `snapshot`
    /// reaches an overlay only as `version_pin`, which the Pair shape leaves
    /// unpinned, so an `n` shared with [`scope_snap`] is off the cross-tool
    /// axis. Synthetic identifiers; never a credential.
    fn scope_other(n: i64) -> SpawnScope {
        SpawnScope {
            workflow_id: "wf-2".into(),
            artifact_id: "github.com/me/bar".into(),
            branch: "release".into(),
            snapshot: SnapshotPin::Concrete(n),
            card: None,
            node: None,
            route: None,
        }
    }

    /// An overlay carrying TWO tools, each half emitted by
    /// [`compile_authority_overlay`] rather than restated.
    ///
    /// One compile pins ONE scope, so every tool a single call emits carries the
    /// same values and a harvest that ignored the tool key answers such a fixture
    /// correctly. Two compiles under two scopes, unioned, make the key
    /// load-bearing on the args both shapes pin — which
    /// [`each_tools_pins_are_harvested_under_its_own_tool`] asserts in-body. The
    /// union is the test's; both [`ToolPolicy`] values are the producer's.
    fn multi_tool_overlay() -> Policy {
        let full =
            compile_authority_overlay(&scope_snap(5), &authority_base(), &authority_upstream())
                .expect("the full-shaped upstream compiles")
                .overlay;
        let pair = compile_authority_overlay(&scope_other(9), &pair_base(), &pair_upstream())
            .expect("the pair-shaped upstream compiles")
            .overlay;
        let mut tools = full.tools;
        tools.extend(pair.tools);
        Policy {
            default_presence: full.default_presence,
            tools,
        }
    }

    /// ACCEPTANCE: over an overlay carrying MORE THAN ONE tool, each tool's pins
    /// are harvested under ITS OWN key — admitted on the tool that declared them,
    /// refused on the other.
    ///
    /// The producer fixtures each carry ONE tool, which leaves the harvest loop's
    /// tool dimension unexercised: with a single entry, stopping the loop after
    /// the first tool and filing every entry under the first tool's name both
    /// reproduce the correct harvest exactly. The sibling cross-tool oracle varies
    /// the tool on the PRESENTING side, downstream of this, so it cannot see
    /// either. What this oracle observes is the harvest itself: pins land under
    /// the tool that declared them.
    ///
    /// CONTROLS in the same body, so a vacuous fixture cannot satisfy it: a second
    /// tool exists, each tool declares a pin to range over, and the tools pin a
    /// COMMON arg to DIFFERENT values — without that last one, cross-tool refusal
    /// would rest on an ABSENT arg and a tool-blind harvest would still pass. That
    /// last control ranges over the SHARED args; `version_pin` is pinned by the
    /// Full shape alone, so its cross-tool negative rests on absence and is not a
    /// different-value leg.
    #[test]
    fn each_tools_pins_are_harvested_under_its_own_tool() {
        let overlay = multi_tool_overlay();
        let names: Vec<&str> = overlay.tools.keys().map(String::as_str).collect();
        assert!(
            names.len() > 1,
            "control: the harvest loop's tool axis needs a second tool, got {names:?}"
        );

        let shared: Vec<&'static str> = AUTHORITY_REQUIRED
            .into_iter()
            .filter(|arg| {
                overlay
                    .tools
                    .values()
                    .all(|tp| matches!(tp.args.get(*arg), Some(ArgPolicy::Pin(_))))
            })
            .collect();
        assert!(
            !shared.is_empty(),
            "control: the tools must pin a COMMON arg, else the cross-tool axis rests on an absent arg"
        );
        for arg in shared {
            let mut seen: Vec<&Value> = Vec::new();
            for tp in overlay.tools.values() {
                let Some(ArgPolicy::Pin(value)) = tp.args.get(arg) else {
                    continue;
                };
                assert!(
                    !seen.contains(&value),
                    "control: `{arg}` carries one value on two tools, so its tool key is not load-bearing"
                );
                seen.push(value);
            }
        }

        let admitted = AuthorityAdmission::from_overlay(Some(&overlay));
        for (tool, tool_policy) in &overlay.tools {
            // A pair tool forbids `version_pin` rather than pinning it; a forbid carries no
            // value, so there is nothing for the harvest to admit.
            let pins: Vec<(&'static str, &ArgPolicy)> = AUTHORITY_REQUIRED
                .into_iter()
                .filter_map(|arg| match tool_policy.args.get(arg) {
                    Some(policy @ ArgPolicy::Pin(_)) => Some((arg, policy)),
                    _ => None,
                })
                .collect();
            assert!(
                !pins.is_empty(),
                "control: `{tool}` declares no authority pin to range over"
            );
            for (arg, policy) in pins {
                assert!(
                    admitted.admits(tool, arg, policy),
                    "`{tool}` declared a pin on `{arg}` that the harvest dropped"
                );
                for &other in &names {
                    if other == tool {
                        continue;
                    }
                    assert!(
                        !admitted.admits(other, arg, policy),
                        "`{tool}` pin on `{arg}` admitted for `{other}`, which never pinned it"
                    );
                }
            }
        }
    }

    /// ACCEPTANCE: a value pinned for one authority arg is REFUSED when presented
    /// on any OTHER arg — ranged over the ORDERED pairs and over every pin shape
    /// the producer emits, never sampled.
    ///
    /// Ordered because [`AuthorityAdmission::admits`] looks the TARGET up: "source's
    /// value on target" and "target's value on source" are different lookups, and a
    /// fixture that only ever makes one arg the source leaves that arg's value
    /// never presented elsewhere. [`FREE_TEXT_ARG`] joins the target axis because
    /// it is pinned by NOTHING, so any admission there is a value the overlay
    /// never fixed.
    ///
    /// The pinned SET comes from [`producer_overlays`]: the Pair shape is where a
    /// target arg is genuinely ABSENT, and a fallback lookup is invisible to every
    /// overlay that pins the whole triple.
    ///
    /// POSITIVE CONTROL in the same loop: the SELF pair must be ADMITTED, so a
    /// blanket refusal cannot satisfy this oracle.
    #[test]
    fn a_value_pinned_for_one_authority_arg_is_refused_on_every_other() {
        for (tool, overlay, pinned) in producer_overlays() {
            let admitted = AuthorityAdmission::from_overlay(Some(&overlay));
            for source in &pinned {
                let presented = ArgPolicy::Pin(producer_pin_for(source));
                for target in ADMISSION_ARGS {
                    assert_eq!(
                        admitted.admits(tool, target, &presented),
                        *source == target,
                        "`{source}` value presented on `{target}`, `{tool}` pins {pinned:?}"
                    );
                }
            }
        }
    }

    /// ACCEPTANCE: the TOOL conjunct — an admitted `(arg, value)` presented on
    /// ANY other tool is refused, with the arg and the value held IDENTICAL so
    /// only the tool varies.
    ///
    /// A second tool carrying a DIFFERENT value confounds the conjuncts: wrong
    /// tool and wrong value move together and value inequality alone satisfies
    /// the assertion, which a tool-blind lookup also satisfies. The other tools
    /// here are the other producer shape's real name and a name no overlay pins.
    ///
    /// POSITIVE CONTROL in the same loop: the OWN tool must ADMIT it.
    #[test]
    fn an_admitted_pin_is_refused_on_every_other_tool() {
        let shapes = producer_overlays();
        for (tool, overlay, pinned) in &shapes {
            let admitted = AuthorityAdmission::from_overlay(Some(overlay));
            for arg in pinned {
                let presented = ArgPolicy::Pin(producer_pin_for(arg));
                assert!(
                    admitted.admits(tool, arg, &presented),
                    "control: `{arg}` must be admitted on its OWN tool `{tool}`"
                );
                let others = shapes
                    .iter()
                    .map(|(other, _, _)| *other)
                    .filter(|other| other != tool)
                    .chain([UNPINNED_TOOL]);
                for other in others {
                    assert!(
                        !admitted.admits(other, arg, &presented),
                        "`{arg}` pin admitted on `{other}`, which `{tool}`'s overlay never pinned"
                    );
                }
            }
        }
    }

    /// ACCEPTANCE: a DEFAULT-shaped declaration admits NOTHING, even against a
    /// presented `Pin` carrying that declaration's exact value.
    ///
    /// The DECLARED side has its own bound — [`AuthorityAdmission::from_overlay`]
    /// harvests `Pin` only — and only this direction can see it: presenting a
    /// default is refused by the `admits` destructure, so a harvest widened to
    /// take `Default` stays invisible from there. A scope is PINNED; a default
    /// wearing an authority arg name is a value no pin ever fixed.
    ///
    /// POSITIVE CONTROL in the same loop: the same value DECLARED as a pin is
    /// admitted, so a blanket refusal cannot satisfy this oracle.
    #[test]
    fn a_default_shaped_declaration_admits_no_pin_carrying_its_value() {
        for arg in AUTHORITY_REQUIRED {
            let value = producer_pin_for(arg);
            let presented = ArgPolicy::Pin(value.clone());

            let declared_default = overlay_with(arg, ArgPolicy::Default(value.clone()));
            assert!(
                !AuthorityAdmission::from_overlay(Some(&declared_default)).admits(
                    "hylla_search",
                    arg,
                    &presented
                ),
                "default-declared `{arg}` admitted a pin carrying its own value"
            );

            let declared_pin = overlay_with(arg, ArgPolicy::Pin(value));
            assert!(
                AuthorityAdmission::from_overlay(Some(&declared_pin)).admits(
                    "hylla_search",
                    arg,
                    &presented
                ),
                "control: the same value declared as a PIN must be admitted"
            );
        }
    }

    /// ACCEPTANCE: the exemption admits ONLY a string-valued [`ArgPolicy::Pin`]
    /// on an authority arg carrying that arg's own pinned value — all three
    /// conjuncts, ranged over rather than sampled, across every `ArgPolicy` arm ×
    /// every `Value` arm × an arg axis that includes a NON-authority arg.
    ///
    /// The arg conjunct needs the negative side or it is untested: an
    /// authority-only axis never presents a site that must be refused, and
    /// [`authority_upstream`] declares [`FREE_TEXT_ARG`] free.
    ///
    /// Three independent narrowings, so none can be dropped silently. DECLARED:
    /// the overlay declares the shape itself, so a non-string pin never becomes
    /// an admitted scope. PRESENTED: the overlay pins the string and the record
    /// presents each shape carrying that same value, so a default equal to the
    /// pin is still refused. CROSS-ARG: [`overlay_with`]'s decoy pins a SECOND
    /// authority arg to a DIFFERENT string, and presenting that string on this
    /// arg must be refused — a lookup keyed by the tool's value SET rather than
    /// by `(arg, value)` admits it.
    #[test]
    fn exemption_admits_only_a_string_valued_pinned_authority_arg() {
        let candidates = admission_candidates();
        let tags: BTreeSet<&str> = candidates.iter().map(|c| admission_case(c).0).collect();
        assert_eq!(
            tags,
            ADMISSION_TAGS.into_iter().collect::<BTreeSet<&str>>(),
            "matrix must exercise every arm exactly once"
        );
        assert_eq!(
            candidates.len(),
            ADMISSION_TAGS.len(),
            "duplicate candidate"
        );

        assert!(
            !AUTHORITY_REQUIRED.contains(&FREE_TEXT_ARG),
            "control: the refused arg axis must be a NON-authority arg"
        );

        for arg in ADMISSION_ARGS {
            let authority = AUTHORITY_REQUIRED.contains(&arg);
            let pinned = overlay_with(arg, ArgPolicy::Pin(json!(FAKE_SCOPE_PIN)));

            assert!(
                !AuthorityAdmission::from_overlay(Some(&pinned)).admits(
                    "hylla_search",
                    arg,
                    &ArgPolicy::Pin(json!(FAKE_DECOY_PIN))
                ),
                "cross-arg bind on `{arg}`"
            );

            for candidate in &candidates {
                let (tag, shape_admits) = admission_case(candidate);
                let want = shape_admits && authority;

                let declared = overlay_with(arg, candidate.clone());
                assert_eq!(
                    AuthorityAdmission::from_overlay(Some(&declared)).admits(
                        "hylla_search",
                        arg,
                        candidate
                    ),
                    want,
                    "declared {tag} on `{arg}`"
                );

                assert_eq!(
                    AuthorityAdmission::from_overlay(Some(&pinned)).admits(
                        "hylla_search",
                        arg,
                        candidate
                    ),
                    want,
                    "presented {tag} against a pinned `{arg}`"
                );
            }
        }
    }

    /// ACCEPTANCE, EXECUTED AGAINST REAL DISK BYTES: an authority arg NAME does
    /// not admit a value — only the exact pin the intended overlay compiled does,
    /// and the admission is in hand before the write.
    ///
    /// Two shapes an arg-name comparison would have waved through: the name on a
    /// tool the overlay never pinned, and the pinned tool's arg carrying a value
    /// the overlay never compiled. Both are the same observable — the needle is
    /// absent from the persisted bytes AT THAT TOOL.
    ///
    /// The cross-TOOL shape carries the value the pinned tool ITSELF pinned, so
    /// tool and value do not vary together and value inequality alone cannot
    /// satisfy the assertion. That value is legitimately on disk under its own
    /// tool, which is why the hunt is scoped by [`tool_subtree`] rather than run
    /// over the whole record.
    ///
    /// Locks the ORDER as well as the bound: the refusal precedes file creation,
    /// so running it after the persist lands the placeholder on disk and the last
    /// assertion fires. Same two controls as the sibling oracles — the serializer
    /// is proved to WOULD emit the placeholder, and a clean record is persisted
    /// through the production writer with its path asserted equal to the one read
    /// back, so a missing file fails loudly rather than trivially lacking a value.
    #[tokio::test]
    async fn authority_arg_name_alone_admits_nothing_to_disk() {
        let compiled =
            compile_authority_overlay(&scope_snap(5), &authority_base(), &authority_upstream())
                .unwrap();
        let admitted = AuthorityAdmission::from_overlay(Some(&compiled.overlay));
        let minted =
            || mint_gate("r", &authority_base(), Some(&compiled.overlay), upstream()).unwrap();

        let unpinned_tool = {
            let mut r = minted();
            let mut tp = r.resolved.policy.tools["hylla_search"].clone();
            tp.args.clear();
            tp.args.insert(
                ARG_ARTIFACT_ID.to_string(),
                ArgPolicy::Pin(producer_pin_for(ARG_ARTIFACT_ID)),
            );
            r.resolved
                .policy
                .tools
                .insert(UNPINNED_TOOL.to_string(), tp);
            r
        };
        let unpinned_value = {
            let mut r = minted();
            r.resolved
                .policy
                .tools
                .get_mut("hylla_search")
                .expect("authority base keeps `hylla_search`")
                .args
                .insert(
                    ARG_BRANCH.to_string(),
                    ArgPolicy::Pin(json!(FAKE_PIN_VALUE)),
                );
            r
        };

        for (record, tool, needle) in [
            (unpinned_tool, UNPINNED_TOOL, scope_snap(5).artifact_id),
            (unpinned_value, "hylla_search", FAKE_PIN_VALUE.to_string()),
        ] {
            let serialized = serde_json::to_vec_pretty(&record).unwrap();
            assert!(
                tool_subtree(&serialized, tool).contains(&needle),
                "oracle control: `{tool}` must carry the needle when serialized, else absence proves nothing"
            );

            let (_tmp, run) = seeded().await;
            let path = run.lagom().join(MINT_FILE);
            assert_eq!(
                persist_mint(&run, &minted(), &admitted).await.unwrap().path,
                path,
                "oracle control: production must write the record where this test reads it"
            );

            let err = persist_mint(&run, &record, &admitted).await.unwrap_err();
            assert!(
                matches!(err, GateError::FreeFormValuesNotPersistable { .. }),
                "got {err:?}"
            );
            let on_disk = tokio::fs::read(path.as_std_path())
                .await
                .expect("persisted record must exist; absence would make this oracle vacuous");
            assert!(
                !tool_subtree(&on_disk, tool).contains(&needle),
                "unadmitted authority pin on `{tool}` reached {path}"
            );
        }
    }

    /// `tool`'s slice of a serialized [`MintRecord`]'s resolved policy, or empty
    /// when the record carries no such tool.
    ///
    /// The tool conjunct's needle is a value the PINNED tool legitimately carries,
    /// so a whole-record scan can never see it arrive somewhere else; the hunt has
    /// to be scoped to the site it must not reach.
    fn tool_subtree(bytes: &[u8], tool: &str) -> String {
        let doc: Value = serde_json::from_slice(bytes).expect("a mint record is JSON");
        doc["resolved"]["policy"]["tools"]
            .get(tool)
            .map_or_else(String::new, ToString::to_string)
    }

    /// ACCEPTANCE: mint → persist → refire roundtrip yields a byte-identical
    /// `ResolvedPolicy`.
    #[tokio::test]
    async fn mint_persist_refire_roundtrip_is_byte_identical() {
        let (_tmp, run) = seeded().await;
        let record =
            mint_gate("r", &sealed_base(), Some(&narrowing_overlay()), upstream()).unwrap();
        let path = persist_mint(&run, &record, &no_admission())
            .await
            .unwrap()
            .path;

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
        let path = persist_mint(&run, &record, &no_admission())
            .await
            .unwrap()
            .path;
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
    /// launches the given Hylla program's gate, trails the recorded upstream, and
    /// is consumable by the harness adapters' isolation extractor as exactly one
    /// server.
    #[test]
    fn seed_references_only_minted_record_and_is_adapter_shaped() {
        let record_path = Utf8Path::new("/runs/run-gate-1/lagom/mint.json");
        let digest = RecordDigest::of(b"record");
        let seed = seed_mcp_config("hylla", &program(), record_path, digest, &upstream());

        let entry = &seed["mcpServers"]["hylla"];
        assert_eq!(entry["command"], json!(PROGRAM));
        assert_eq!(
            entry["args"],
            json!([
                "lagom-gate",
                "refire",
                "--record",
                "/runs/run-gate-1/lagom/mint.json",
                "--sha256",
                digest.to_string(),
                "--",
                "hylla",
                "serve"
            ])
        );
        // References the per-run minted record, never a shared lagom config file.
        let text = serde_json::to_string(&seed).unwrap();
        assert!(
            !text.contains("--config"),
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
        let gate = mint_and_seed(
            &run,
            "r",
            &sealed_base(),
            None,
            upstream(),
            "hylla",
            &program(),
        )
        .await
        .unwrap();
        assert_eq!(gate.record_path, run.lagom().join("mint.json"));
        assert!(gate.record_path.is_file());
        // Seed points at the persisted record.
        let args = &gate.mcp_seed["mcpServers"]["hylla"]["args"];
        assert_eq!(args[3], json!(gate.record_path.as_str()));
        assert_eq!(args[5], json!(gate.record_digest.to_string()));
        // Persisted record refires byte-identically to the bundled one.
        let refired = refire(&load_mint(&gate.record_path).await.unwrap());
        assert_eq!(
            serde_json::to_string(&refired).unwrap(),
            serde_json::to_string(&gate.record.resolved).unwrap()
        );
    }

    /// The digest the seed carries is the SHA-256 of the bytes on disk, hashed here with
    /// `sha2` directly rather than through [`RecordDigest::of`].
    ///
    /// Control: in `persist_mint`, hashing `serde_json::to_vec(record)` instead of the
    /// pretty buffer it writes turns this red.
    #[tokio::test]
    async fn the_seeded_digest_is_the_sha256_of_the_bytes_on_disk() {
        let (_tmp, run) = seeded().await;
        let gate = mint_and_seed(
            &run,
            "r",
            &sealed_base(),
            None,
            upstream(),
            "hylla",
            &program(),
        )
        .await
        .unwrap();
        let on_disk = std::fs::read(gate.record_path.as_std_path()).unwrap();
        let hex: String = Sha256::digest(&on_disk)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let args = &gate.mcp_seed["mcpServers"]["hylla"]["args"];
        assert_eq!(args[4], json!("--sha256"));
        assert_eq!(args[5], json!(hex));
        assert_eq!(gate.record_digest.to_string(), hex);
    }

    /// A digest reads back from the one form it is written in, and no other spelling parses.
    ///
    /// Control: dropping the length check in `RecordDigest::from_str` turns the short and long
    /// cases red.
    #[test]
    fn a_record_digest_has_one_spelling() {
        let digest = RecordDigest::of(b"record");
        let text = digest.to_string();
        assert_eq!(text.len(), 64);
        assert_eq!(text.parse::<RecordDigest>(), Ok(digest));
        for (bad, want) in [
            (text[..63].to_owned(), RecordDigestFormError::Length(63)),
            (format!("{text}0"), RecordDigestFormError::Length(65)),
            (text.to_uppercase(), RecordDigestFormError::NotHex),
            (format!("g{}", &text[1..]), RecordDigestFormError::NotHex),
        ] {
            assert_eq!(bad.parse::<RecordDigest>(), Err(want), "{bad}");
        }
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
            &program(),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, GateError::Widen(_)), "got {err:?}");
        // No record written — the widening aborted before persist.
        assert!(!run.lagom().join(MINT_FILE).exists());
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
            card: None,
            node: None,
            route: None,
        }
    }

    /// A judge ceiling keeping one tool that takes the spawn's route.
    fn route_base() -> Policy {
        serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_submit_concept_verdict": { "presence": "keep" } }
        }))
        .unwrap()
    }

    fn route_upstream() -> Vec<ToolDef> {
        vec![ToolDef::new(
            "hylla_submit_concept_verdict",
            None,
            json!({
                "type": "object",
                "properties": {
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"},
                    "spawn_agent_type": {"type": "string"},
                    "spawn_model": {"type": "string"},
                    "confidence": {"type": "number"}
                },
                "required": ["artifact_id", "branch", "spawn_agent_type", "spawn_model"]
            }),
        )]
    }

    /// A route-bound scope pins the agent type and model the spawn really runs
    /// under, and the pins persist through the free-text refusal; with no
    /// route, or a blank one, a kept route tool refuses rather than leaving the
    /// agent to name the model its verdict is held to.
    #[tokio::test]
    async fn route_scope_pins_the_spawns_own_route() {
        let scope = SpawnScope {
            route: Some(RouteScope {
                agent_type: "concept-judge".into(),
                model: "sonnet".into(),
            }),
            ..scope_snap(3)
        };
        let c = compile_authority_overlay(&scope, &route_base(), &route_upstream()).unwrap();
        let args = &c.overlay.tools["hylla_submit_concept_verdict"].args;
        assert_eq!(
            args["spawn_agent_type"],
            ArgPolicy::Pin(json!("concept-judge"))
        );
        assert_eq!(args["spawn_model"], ArgPolicy::Pin(json!("sonnet")));
        assert!(
            !args.contains_key("confidence"),
            "only scope args are pinned"
        );

        let (_tmp, run) = seeded().await;
        let gate = mint_and_seed(
            &run,
            "route-mint",
            &route_base(),
            Some(&c.overlay),
            UpstreamCommand {
                command: "hylla".into(),
                args: vec!["serve".into()],
                env: vec![],
            },
            "hylla",
            &program(),
        )
        .await
        .expect("admitted route pins persist");
        let loaded = load_mint(&gate.record_path).await.unwrap();
        verify_authority_pins(&scope, &route_base(), &route_upstream(), &loaded)
            .expect("the persisted route pins match the scope");

        for route in [
            None,
            Some(RouteScope {
                agent_type: "concept-judge".into(),
                model: " ".into(),
            }),
        ] {
            let err = compile_authority_overlay(
                &SpawnScope {
                    route,
                    ..scope_snap(3)
                },
                &route_base(),
                &route_upstream(),
            )
            .expect_err("no route to pin");
            assert!(
                matches!(&err, GateError::UnboundRouteTool { tool } if tool == "hylla_submit_concept_verdict"),
                "{err:?}"
            );
        }
    }

    /// A card-step ceiling keeping one card read tool and one card write tool.
    fn card_base() -> Policy {
        serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": {
                "hylla_card_get": { "presence": "keep" },
                "hylla_card_comment": { "presence": "keep" }
            }
        }))
        .unwrap()
    }

    /// The card tools in the shape `hylla serve` lists them: the read names only
    /// the card, the write names the card and its author.
    fn card_upstream() -> Vec<ToolDef> {
        vec![
            ToolDef::new(
                "hylla_card_get",
                None,
                json!({
                    "type": "object",
                    "properties": {"card_id": {"type": "string"}},
                    "required": ["card_id"]
                }),
            ),
            ToolDef::new(
                "hylla_card_comment",
                None,
                json!({
                    "type": "object",
                    "properties": {
                        "card_id": {"type": "string"},
                        "agent_id": {"type": "string"},
                        "body": {"type": "string"}
                    },
                    "required": ["card_id", "agent_id", "body"]
                }),
            ),
        ]
    }

    fn card_scope() -> SpawnScope {
        SpawnScope {
            card: Some(CardScope {
                card_id: "run%2F1:step".into(),
                agent_id: "agent-card-7".into(),
            }),
            ..scope_snap(3)
        }
    }

    /// A card-bound scope mints `card_id` on every kept card tool and `agent_id` on
    /// the one that declares it, and the mint PERSISTS through the free-text
    /// refusal: the pins are admitted scope identity, not caller payload.
    #[tokio::test]
    async fn card_scope_pins_card_tools_and_persists_through_the_text_refusal() {
        let c = compile_authority_overlay(&card_scope(), &card_base(), &card_upstream()).unwrap();
        let get = &c.overlay.tools["hylla_card_get"].args;
        assert_eq!(get["card_id"], ArgPolicy::Pin(json!("run%2F1:step")));
        assert!(!get.contains_key("agent_id"), "the read takes no author");
        let comment = &c.overlay.tools["hylla_card_comment"].args;
        assert_eq!(comment["card_id"], ArgPolicy::Pin(json!("run%2F1:step")));
        assert_eq!(comment["agent_id"], ArgPolicy::Pin(json!("agent-card-7")));
        assert!(!comment.contains_key("body"), "only scope args are pinned");

        let (_tmp, run) = seeded().await;
        let gate = mint_and_seed(
            &run,
            "card-mint",
            &card_base(),
            Some(&c.overlay),
            UpstreamCommand {
                command: "hylla".into(),
                args: vec!["serve".into()],
                env: vec![],
            },
            "hylla",
            &program(),
        )
        .await
        .expect("admitted card pins persist");
        let loaded = load_mint(&gate.record_path).await.unwrap();
        verify_authority_pins(&card_scope(), &card_base(), &card_upstream(), &loaded)
            .expect("the persisted card pins match the scope");
    }

    // --- hand-launched sessions -------------------------------------------

    /// A board ceiling keeping a card read, two card writes and a board write.
    fn board_base() -> Policy {
        serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": {
                "hylla_card_get": { "presence": "keep" },
                "hylla_card_comment": { "presence": "keep" },
                "hylla_card_ask": { "presence": "keep" },
                "hylla_card_move": { "presence": "keep" },
                "hylla_card_create": { "presence": "keep" },
                "hylla_card_rekey": { "presence": "keep" }
            }
        }))
        .unwrap()
    }

    /// The board tools in the shape `hylla serve` lists them: the comment takes the pinned
    /// agent's pair and the orchestrator's pair, the ask only the pinned pair, the move only
    /// the orchestrator's, and the create an optional `card_id` beside an `author`. The rekey
    /// is no served tool: it names its card both ways and requires `card_id`.
    fn board_upstream() -> Vec<ToolDef> {
        vec![
            ToolDef::new(
                "hylla_card_get",
                None,
                json!({
                    "type": "object",
                    "properties": {"card_id": {"type": "string"}},
                    "required": ["card_id"]
                }),
            ),
            ToolDef::new(
                "hylla_card_comment",
                None,
                json!({
                    "type": "object",
                    "properties": {
                        "card_id": {"type": ["string", "null"]},
                        "agent_id": {"type": ["string", "null"]},
                        "card_key": {"type": ["string", "null"]},
                        "author": {"type": ["string", "null"]},
                        "body": {"type": "string"}
                    },
                    "required": ["body"]
                }),
            ),
            ToolDef::new(
                "hylla_card_ask",
                None,
                json!({
                    "type": "object",
                    "properties": {
                        "card_id": {"type": "string"},
                        "agent_id": {"type": "string"},
                        "body": {"type": "string"}
                    },
                    "required": ["card_id", "agent_id", "body"]
                }),
            ),
            ToolDef::new(
                "hylla_card_move",
                None,
                json!({
                    "type": "object",
                    "properties": {
                        "card_key": {"type": "string"},
                        "author": {"type": "string"},
                        "column": {"type": "string"}
                    },
                    "required": ["card_key", "author", "column"]
                }),
            ),
            ToolDef::new(
                "hylla_card_create",
                None,
                json!({
                    "type": "object",
                    "properties": {
                        "card_id": {"type": ["string", "null"]},
                        "author": {"type": "string"},
                        "title": {"type": "string"}
                    },
                    "required": ["author", "title"]
                }),
            ),
            ToolDef::new(
                "hylla_card_rekey",
                None,
                json!({
                    "type": "object",
                    "properties": {
                        "card_id": {"type": "string"},
                        "card_key": {"type": ["string", "null"]}
                    },
                    "required": ["card_id"]
                }),
            ),
        ]
    }

    fn board_session() -> SessionScope {
        SessionScope {
            session: "builder-a".into(),
            corpus: None,
            card: CardReach::Free,
            author: Some("builder-a".into()),
        }
    }

    /// Free reach leaves each card argument open and says so, forbids the pinned agent's
    /// spelling where the tool names its writer another way, and pins the writer to the
    /// session's name wherever a kept tool takes one.
    #[tokio::test]
    async fn a_free_board_session_pins_its_writer_and_records_its_reach() {
        let c = compile_session_overlay(&board_session(), &board_base(), &board_upstream())
            .expect("a board session compiles with no corpus");
        let args = |tool: &str| c.overlay.tools[tool].args.clone();
        assert_eq!(args("hylla_card_get")["card_id"], ArgPolicy::Passthrough);
        let comment = args("hylla_card_comment");
        assert_eq!(comment["card_id"], ArgPolicy::Forbid);
        assert_eq!(comment["agent_id"], ArgPolicy::Forbid);
        assert_eq!(comment["author"], ArgPolicy::Pin(json!("builder-a")));
        assert!(!comment.contains_key("card_key"), "{comment:?}");
        let ask = args("hylla_card_ask");
        assert_eq!(ask["card_id"], ArgPolicy::Passthrough);
        assert_eq!(ask["agent_id"], ArgPolicy::Pin(json!("builder-a")));
        assert_eq!(
            args("hylla_card_move")["author"],
            ArgPolicy::Pin(json!("builder-a"))
        );
        // An optional `card_id` with no `card_key` beside it is the card's own name, not the
        // pinned agent's spelling; a required one is never forbidden.
        let create = args("hylla_card_create");
        assert_eq!(create["card_id"], ArgPolicy::Passthrough);
        assert_eq!(create["author"], ArgPolicy::Pin(json!("builder-a")));
        assert_eq!(args("hylla_card_rekey")["card_id"], ArgPolicy::Passthrough);

        let (_tmp, run) = seeded().await;
        let gate = mint_and_seed(
            &run,
            "board-mint",
            &board_base(),
            Some(&c.overlay),
            upstream(),
            "hylla",
            &program(),
        )
        .await
        .expect("the author pins are admitted scope identity");
        let loaded = load_mint(&gate.record_path).await.unwrap();
        verify_session_pins(&board_session(), &board_base(), &board_upstream(), &loaded)
            .expect("the persisted pins match the session");

        // A record that lost the author pin, or the forbid on the pinned agent's spelling,
        // is drift.
        for (tool, arg, replaced) in [
            ("hylla_card_move", "author", ArgPolicy::Passthrough),
            ("hylla_card_comment", "agent_id", ArgPolicy::Passthrough),
            ("hylla_card_comment", "card_id", ArgPolicy::Passthrough),
            ("hylla_card_ask", "agent_id", ArgPolicy::Pin(json!("orch"))),
        ] {
            let mut tampered = loaded.clone();
            tampered
                .resolved
                .policy
                .tools
                .get_mut(tool)
                .expect("tool in record")
                .args
                .insert(arg.to_owned(), replaced);
            let err = verify_session_pins(
                &board_session(),
                &board_base(),
                &board_upstream(),
                &tampered,
            )
            .expect_err("tampered record verified");
            assert!(
                matches!(&err, GateError::AuthorityDrift { tool: t, arg: a, .. } if t == tool && *a == arg),
                "{tool}.{arg}: {err:?}"
            );
        }
    }

    /// With no board name the writer stays the agent's to name, as for the orchestrator.
    #[test]
    fn a_session_with_no_board_name_pins_no_writer() {
        let scope = SessionScope {
            author: None,
            ..board_session()
        };
        let c = compile_session_overlay(&scope, &board_base(), &board_upstream()).unwrap();
        assert!(
            !c.overlay
                .tools
                .get("hylla_card_move")
                .is_some_and(|t| t.args.contains_key("author")),
            "{:?}",
            c.overlay.tools.get("hylla_card_move")
        );
        assert_eq!(
            c.overlay.tools["hylla_card_ask"].args["agent_id"],
            ArgPolicy::Passthrough
        );
    }

    /// Without free reach a kept card tool still needs a card, and a blank name is refused.
    #[test]
    fn a_session_without_free_reach_or_with_a_blank_name_is_refused() {
        let err = compile_session_overlay(
            &SessionScope {
                card: CardReach::Unbound,
                ..board_session()
            },
            &board_base(),
            &board_upstream(),
        )
        .expect_err("card tools with no card");
        assert!(matches!(err, GateError::UnboundCardTool { .. }), "{err:?}");
        let err = compile_session_overlay(
            &SessionScope {
                author: Some(" ".into()),
                ..board_session()
            },
            &board_base(),
            &board_upstream(),
        )
        .expect_err("blank author");
        assert!(
            matches!(err, GateError::EmptyScopeField { field: "author" }),
            "{err:?}"
        );
    }

    fn corpus() -> CorpusScope {
        CorpusScope {
            artifact_id: "github.com/me/foo".into(),
            branch: "main".into(),
            snapshot: SnapshotPin::Concrete(3),
        }
    }

    /// A kept corpus tool needs a corpus: the triple shape, and a band-taking tool, each
    /// refuse a session that binds none, naming the tool.
    #[test]
    fn a_session_keeping_a_corpus_tool_needs_a_corpus() {
        let band_base: Policy = serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_band_write": { "presence": "keep" } }
        }))
        .unwrap();
        let band_upstream = vec![ToolDef::new(
            "hylla_band_write",
            None,
            json!({"type": "object", "properties": {"edge_version": {"type": "integer"}}}),
        )];
        for (base, upstream, tool) in [
            (authority_base(), authority_upstream(), "hylla_search"),
            (band_base, band_upstream, "hylla_band_write"),
        ] {
            let err = compile_session_overlay(&board_session(), &base, &upstream)
                .expect_err("a corpus tool with no corpus");
            assert!(
                matches!(&err, GateError::UnboundCorpusTool { tool: t } if t == tool),
                "{err:?}"
            );
        }
    }

    /// A corpus no kept tool uses is refused for a session, and a session that names one its
    /// ceiling uses compiles to exactly the spawn's pins.
    #[test]
    fn a_session_corpus_is_refused_unused_and_pinned_like_a_spawn_when_used() {
        let err = compile_session_overlay(
            &SessionScope {
                corpus: Some(corpus()),
                ..board_session()
            },
            &board_base(),
            &board_upstream(),
        )
        .expect_err("a corpus no kept tool uses");
        assert!(
            matches!(&err, GateError::UnusedCorpusScope { artifact_id, branch }
                if artifact_id == "github.com/me/foo" && branch == "main"),
            "{err:?}"
        );

        let session = SessionScope {
            session: "wf-1".into(),
            corpus: Some(corpus()),
            card: CardReach::Unbound,
            author: None,
        };
        let from_session =
            compile_session_overlay(&session, &authority_base(), &authority_upstream()).unwrap();
        let from_spawn =
            compile_authority_overlay(&scope_snap(3), &authority_base(), &authority_upstream())
                .unwrap();
        assert_eq!(from_session, from_spawn);
        assert_eq!(session.spawn_scope(), Some(scope_snap(3)));
    }

    /// A re-persist replaces the record in one rename and leaves no staged file behind.
    #[tokio::test]
    async fn persist_replaces_the_record_and_leaves_no_staged_file() {
        let (_tmp, run) = seeded().await;
        let first = mint_gate("r1", &sealed_base(), None, upstream()).unwrap();
        let second = mint_gate("r2", &sealed_base(), None, upstream()).unwrap();
        persist_mint(&run, &first, &no_admission()).await.unwrap();
        let path = persist_mint(&run, &second, &no_admission())
            .await
            .unwrap()
            .path;
        assert_eq!(load_mint(&path).await.unwrap().run_id, "r2");
        let names: Vec<String> = std::fs::read_dir(run.lagom().as_std_path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, [MINT_FILE]);
    }

    /// The one-node summary ceiling: only the submit tool, in the shape `hylla
    /// serve` lists it — pair authority, a top-level `node_id` and `caller_id`,
    /// and the items array whose own `node_id` lagom cannot reach.
    fn node_base() -> Policy {
        serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_submit_summary": { "presence": "keep" } }
        }))
        .unwrap()
    }

    fn node_upstream() -> Vec<ToolDef> {
        vec![ToolDef::new(
            "hylla_submit_summary",
            None,
            json!({
                "type": "object",
                "properties": {
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"},
                    "node_id": {"type": ["string", "null"]},
                    "caller_id": {"type": ["string", "null"]},
                    "items": {"type": "array"}
                },
                "required": ["artifact_id", "branch", "items"]
            }),
        )]
    }

    fn node_scope() -> SpawnScope {
        SpawnScope {
            node: Some(NodeScope {
                node_id: "crate::a::f".into(),
                caller_id: "run-7".into(),
            }),
            ..scope_snap(3)
        }
    }

    /// A node-bound scope pins `node_id` and `caller_id` on the
    /// submit tool, lagom then hides both and overwrites whatever the agent sends,
    /// and the pins survive the free-text refusal as admitted scope identity.
    #[tokio::test]
    async fn node_scope_pins_the_submit_tool_to_one_node() {
        let c = compile_authority_overlay(&node_scope(), &node_base(), &node_upstream()).unwrap();
        let args = &c.overlay.tools["hylla_submit_summary"].args;
        assert_eq!(args["node_id"], ArgPolicy::Pin(json!("crate::a::f")));
        assert_eq!(args["caller_id"], ArgPolicy::Pin(json!("run-7")));
        assert!(!args.contains_key("items"), "only scope args are pinned");

        let merged = merge(&node_base(), &c.overlay).unwrap();
        let seen = project(&node_upstream(), &merged);
        let props = &seen[0].input_schema["properties"];
        assert!(props.get("node_id").is_none(), "the pinned node is hidden");
        assert!(
            props.get("caller_id").is_none(),
            "the pinned holder is hidden"
        );

        let call = lagom_core::ToolCall::new(
            "hylla_submit_summary",
            json!({"node_id": "crate::b::g", "caller_id": "thief", "items": []}),
        );
        let sent = lagom_core::rewrite(&call, &merged).expect("rewrite");
        assert_eq!(sent.arguments["node_id"], json!("crate::a::f"));
        assert_eq!(sent.arguments["caller_id"], json!("run-7"));

        let (_tmp, run) = seeded().await;
        let gate = mint_and_seed(
            &run,
            "node-mint",
            &node_base(),
            Some(&c.overlay),
            UpstreamCommand {
                command: "hylla".into(),
                args: vec!["serve".into()],
                env: vec![],
            },
            "hylla",
            &program(),
        )
        .await
        .expect("admitted node pins persist");
        let loaded = load_mint(&gate.record_path).await.unwrap();
        verify_authority_pins(&node_scope(), &node_base(), &node_upstream(), &loaded)
            .expect("the persisted node pins match the scope");
    }

    /// A node binding the ceiling cannot express refuses rather than minting a
    /// spawn whose write is unbounded; the unbound scope over the same ceiling
    /// mints and pins nothing node-shaped.
    #[test]
    fn a_node_scope_no_kept_tool_can_carry_refuses() {
        let mut upstream = node_upstream();
        upstream[0].input_schema["properties"]
            .as_object_mut()
            .unwrap()
            .remove("node_id");
        let err = compile_authority_overlay(&node_scope(), &node_base(), &upstream)
            .expect_err("nothing to pin the node on");
        assert!(
            matches!(&err, GateError::UnpinnableNodeScope { node_id } if node_id == "crate::a::f"),
            "{err:?}"
        );

        let c = compile_authority_overlay(&scope_snap(3), &node_base(), &node_upstream()).unwrap();
        let args = &c.overlay.tools["hylla_submit_summary"].args;
        assert!(!args.contains_key("node_id") && !args.contains_key("caller_id"));
    }

    /// A kept card tool with no card bound refuses naming the tool; a ceiling
    /// dropping the card tools over the same upstream mints.
    #[test]
    fn a_kept_card_tool_with_no_card_bound_refuses() {
        let mut upstream = card_upstream();
        upstream.extend(authority_upstream());
        let err = compile_authority_overlay(&scope_snap(3), &card_base(), &upstream).unwrap_err();
        assert!(
            matches!(&err, GateError::UnboundCardTool { tool } if tool == "hylla_card_comment"
                || tool == "hylla_card_get"),
            "got {err:?}"
        );
        compile_authority_overlay(&scope_snap(3), &authority_base(), &upstream)
            .expect("a ceiling dropping the card tools needs no card");
    }

    /// The card pair rides the serve argv after the triple, a blank half refuses by
    /// field, and a route pre-declaring either flag refuses by flag.
    #[test]
    fn materialize_binds_the_card_pair_and_refuses_a_declared_or_blank_one() {
        let upstream = UpstreamCommand {
            command: "hylla".into(),
            args: vec!["serve".into()],
            env: vec![],
        };
        let bound = materialize_authority_upstream(&card_scope(), &upstream, None).unwrap();
        assert_eq!(
            bound.args[bound.args.len() - 4..],
            ["--card-id", "run%2F1:step", "--agent-id", "agent-card-7"]
        );

        for (field, blank) in [("card_id", true), ("agent_id", false)] {
            let mut scope = card_scope();
            let card = scope.card.as_mut().unwrap();
            if blank {
                card.card_id = " ".into();
            } else {
                card.agent_id = String::new();
            }
            let err = materialize_authority_upstream(&scope, &upstream, None).unwrap_err();
            assert!(
                matches!(err, GateError::EmptyScopeField { field: f } if f == field),
                "{field}: {err:?}"
            );
        }

        for (declared, flag) in [
            ("--card-id", "--card-id"),
            ("--agent-id=x", "--agent-id"),
            ("--published-graph", "--published-graph"),
            ("--published-graph=true", "--published-graph"),
        ] {
            let mut route = upstream.clone();
            route.args.push(declared.into());
            let err = materialize_authority_upstream(&card_scope(), &route, None).unwrap_err();
            assert!(
                matches!(err, GateError::UpstreamAuthorityPresent { flag: f } if f == flag),
                "{declared}: {err:?}"
            );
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

    /// AC2: a kept tool exposing only a PARTIAL authority tuple fails minting
    /// loudly — no unpinned scope dimension survives.
    ///
    /// FIXTURE REBASED at WFAUTH-3: this case previously used
    /// `artifact_id`+`branch`, which is now the recognized
    /// [`AuthorityShape::Pair`] write shape. The INVARIANT (a partial tuple is a
    /// scope hole ⇒ fail-loud) is unchanged and is what this locks; the missing
    /// dimension here is `branch`, which no live schema omits alongside a
    /// snapshot arg — so it stays a hole, never a shape.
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
                    "version_pin": {"type": "string"}
                }
            }),
        )];
        let err = compile_authority_overlay(&scope_snap(1), &base, &upstream).unwrap_err();
        match err {
            GateError::PartialAuthorityTool { tool, missing, .. } => {
                assert_eq!(tool, "hylla_partial");
                assert!(missing.contains(&"branch"), "{missing:?}");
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

    /// A full-triple tool's `version_range` is the ceiling's to declare: the
    /// compiler adds no rule for it, and the server bounds it by the pin.
    #[test]
    fn compile_leaves_a_full_tools_version_range_to_the_ceiling() {
        let c = compile_authority_overlay(&scope_snap(1), &authority_base(), &authority_upstream())
            .unwrap();
        assert!(
            !c.overlay.tools["hylla_search"]
                .args
                .contains_key("version_range")
        );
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

    /// A sealed GDD-editor-shaped base keeping one PAIR-shaped write tool.
    fn pair_base() -> Policy {
        serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_graph_edit": { "presence": "keep" } }
        }))
        .unwrap()
    }

    /// The REAL `hylla_graph_edit` wire shape: `artifact_id` + `branch` at the top
    /// level, NO `version_pin`, and the `#[serde(flatten)] leg` enum rendered as a
    /// sibling root `oneOf`. Captured from the rmcp-2.1 pipeline
    /// (`SchemaSettings::draft2020_12().into_generator().into_root_schema_for::<GraphEditParams>()`,
    /// title/description stripped) over the `gdd.rs` declarations — the flatten does
    /// NOT hide the pair behind an `allOf` wrapper, which is why
    /// [`schema_has_arg`]'s top-level `properties` lookup classifies it as a pair.
    /// SUPPORTING fixture: the authoritative live-surface proof is G12b's
    /// registry-generated profile, not this mirror.
    fn pair_upstream() -> Vec<ToolDef> {
        vec![ToolDef::new(
            "hylla_graph_edit",
            Some("Region-anchored edit.".into()),
            json!({
                "type": "object",
                "properties": {
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"}
                },
                "required": ["artifact_id", "branch"],
                "oneOf": [
                    {
                        "type": "object",
                        "properties": {
                            "leg": {"const": "edit_region", "type": "string"},
                            "node_id": {"type": "string"},
                            "new_text": {"type": "string"}
                        },
                        "required": ["leg", "node_id", "new_text"]
                    }
                ]
            }),
        )]
    }

    /// The concept ceiling's one kept tool, in its wire shape: the pair, the
    /// committed `edge_version` band the agent would otherwise choose, and no
    /// snapshot arg.
    fn concept_base() -> Policy {
        serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_submit_concepts": { "presence": "keep" } }
        }))
        .unwrap()
    }

    fn concept_upstream() -> Vec<ToolDef> {
        vec![ToolDef::new(
            "hylla_submit_concepts",
            None,
            json!({
                "type": "object",
                "properties": {
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"},
                    "edge_version": {"type": "integer", "format": "int64"},
                    "concepts": {"type": "array"}
                },
                "required": ["artifact_id", "branch", "edge_version", "concepts"]
            }),
        )]
    }

    /// The concept write's version is the spawn's committed band: pinned, hidden
    /// from the agent, and overwritten on a call naming another — while the
    /// snapshot args stay forbidden.
    #[test]
    fn the_concept_band_is_pinned_to_the_spawn_and_the_snapshot_args_stay_forbidden() {
        let base = concept_base();
        let upstream = concept_upstream();
        let scope = scope_snap(3 * hylla_model::Snapshot::SCALE);
        let overlay = compile_authority_overlay(&scope, &base, &upstream)
            .unwrap()
            .overlay;
        let tp = &overlay.tools["hylla_submit_concepts"];
        assert_eq!(tp.args["edge_version"], ArgPolicy::Pin(json!(3)));
        assert_eq!(tp.args["version_pin"], ArgPolicy::Forbid);
        assert_eq!(tp.args["version_range"], ArgPolicy::Forbid);

        let merged = merge(&base, &overlay).unwrap();
        let def = project(&upstream, &merged).remove(0);
        let props = def.input_schema["properties"].as_object().unwrap();
        assert!(!props.contains_key("edge_version"), "{props:?}");
        let out = lagom_core::rewrite(
            &lagom_core::ToolCall::new(
                "hylla_submit_concepts",
                json!({"edge_version": 999, "concepts": []}),
            ),
            &merged,
        )
        .unwrap();
        assert_eq!(out.arguments["edge_version"], json!(3));
        lagom_core::rewrite(
            &lagom_core::ToolCall::new(
                "hylla_submit_concepts",
                json!({"version_pin": "snapshot:3000000", "concepts": []}),
            ),
            &merged,
        )
        .expect_err("the snapshot arg stays forbidden");

        let mut record = mint_gate(
            "wf-1",
            &base,
            Some(&overlay),
            materialize_authority_upstream(&scope, &upstream_cmd(), None).unwrap(),
        )
        .unwrap();
        verify_authority_pins(&scope, &base, &upstream, &record).expect("honest mint");
        record
            .resolved
            .policy
            .tools
            .get_mut("hylla_submit_concepts")
            .unwrap()
            .args
            .remove("edge_version");
        match verify_authority_pins(&scope, &base, &upstream, &record).unwrap_err() {
            GateError::AuthorityDrift { tool, arg, .. } => {
                assert_eq!(
                    (tool.as_str(), arg),
                    ("hylla_submit_concepts", "edge_version")
                );
            }
            other => panic!("expected AuthorityDrift, got {other:?}"),
        }
    }

    /// A spawn bound inside a band has no committed band of its own to pin, so a
    /// kept band-taking tool refuses rather than rounding to one.
    #[test]
    fn a_snapshot_off_a_band_boundary_refuses_a_band_taking_tool() {
        let scope = scope_snap(3 * hylla_model::Snapshot::SCALE + 7);
        match compile_authority_overlay(&scope, &concept_base(), &concept_upstream()) {
            Err(GateError::UncommittedEdgeBand { tool, snapshot }) => {
                assert_eq!(tool, "hylla_submit_concepts");
                assert_eq!(snapshot, 3 * hylla_model::Snapshot::SCALE + 7);
            }
            other => panic!("expected UncommittedEdgeBand, got {other:?}"),
        }
        compile_authority_overlay(&scope, &pair_base(), &pair_upstream())
            .expect("control: a tool with no band is unaffected");
    }

    // --- pair-shaped authority pinning (WFAUTH-3) --------------------------

    /// WFAUTH-3 AC(a): a PAIR-shaped write tool (`artifact_id`+`branch`, no
    /// `version_pin`) MINTS with both args pinned — before WFAUTH-3 the whole
    /// gdd-editor route was fail-closed on [`GateError::PartialAuthorityTool`].
    #[test]
    fn compile_pins_pair_shaped_write_tool() {
        let c = compile_authority_overlay(&scope_snap(5), &pair_base(), &pair_upstream()).unwrap();
        let tp = &c.overlay.tools["hylla_graph_edit"];
        assert_eq!(
            tp.args["artifact_id"],
            ArgPolicy::Pin(json!("github.com/me/foo"))
        );
        assert_eq!(tp.args["branch"], ArgPolicy::Pin(json!("main")));
        assert_eq!(tp.args["version_pin"], ArgPolicy::Forbid);
        assert_eq!(tp.args["version_range"], ArgPolicy::Forbid);
    }

    /// The pair tool's snapshot args are forbidden in the record, so the agent
    /// cannot name a snapshot: a call carrying `version_pin`, any value, `null`
    /// included, is refused by name and never forwarded. Control: the same call
    /// without it goes through.
    #[test]
    fn a_pair_tool_call_naming_a_snapshot_is_refused() {
        let base = pair_base();
        let upstream = pair_upstream();
        let merged = merge(
            &base,
            &compile_authority_overlay(&scope_snap(5), &base, &upstream)
                .unwrap()
                .overlay,
        )
        .unwrap();
        let args = json!({ "leg": "edit_region", "node_id": "n", "new_text": "t" });
        lagom_core::rewrite(
            &lagom_core::ToolCall::new("hylla_graph_edit", args.clone()),
            &merged,
        )
        .expect("control: a call naming no snapshot goes through");
        for (arg, value) in [
            ("version_pin", json!("snapshot:99")),
            ("version_pin", Value::Null),
            ("version_range", json!("snapshot:1..snapshot:99")),
        ] {
            let mut call = args.clone();
            call[arg] = value.clone();
            let err = lagom_core::rewrite(
                &lagom_core::ToolCall::new("hylla_graph_edit", call),
                &merged,
            )
            .expect_err("a snapshot arg on a pair tool must be refused");
            assert!(err.to_string().contains(arg), "{arg}={value}: {err}");
        }
    }

    /// A record that lost a pair tool's forbid is drift, like a lost pin.
    #[test]
    fn verify_authority_pins_covers_pair_forbids() {
        let base = pair_base();
        let upstream = pair_upstream();
        let scope = scope_snap(5);
        let overlay = compile_authority_overlay(&scope, &base, &upstream)
            .unwrap()
            .overlay;
        let mut record = mint_gate(
            "wf-1",
            &base,
            Some(&overlay),
            materialize_authority_upstream(&scope, &upstream_cmd(), None).unwrap(),
        )
        .unwrap();
        verify_authority_pins(&scope, &base, &upstream, &record).expect("honest pair mint");

        record
            .resolved
            .policy
            .tools
            .get_mut("hylla_graph_edit")
            .unwrap()
            .args
            .remove("version_pin");
        match verify_authority_pins(&scope, &base, &upstream, &record).unwrap_err() {
            GateError::AuthorityDrift {
                tool,
                arg,
                expected,
                found,
            } => {
                assert_eq!(tool, "hylla_graph_edit");
                assert_eq!(arg, "version_pin");
                assert_eq!(expected, "forbid");
                assert_eq!(found, "absent");
            }
            other => panic!("expected AuthorityDrift, got {other:?}"),
        }
    }

    /// WFAUTH-3 AC(c): a GENUINE partial (only `artifact_id`) still fails loud —
    /// pair support must not become a blanket bypass of the partial-tuple guard.
    #[test]
    fn compile_still_rejects_a_genuine_partial_authority_tool() {
        let base: Policy = serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_half": { "presence": "keep" } }
        }))
        .unwrap();
        for props in [
            json!({"artifact_id": {"type": "string"}}),
            json!({"branch": {"type": "string"}}),
            json!({"artifact_id": {"type": "string"}, "version_pin": {"type": "string"}}),
            json!({"branch": {"type": "string"}, "version_pin": {"type": "string"}}),
            json!({"version_range": {"type": "string"}}),
        ] {
            let upstream = vec![ToolDef::new(
                "hylla_half",
                None,
                json!({"type": "object", "properties": props}),
            )];
            let err = compile_authority_overlay(&scope_snap(1), &base, &upstream).unwrap_err();
            assert!(
                matches!(err, GateError::PartialAuthorityTool { .. }),
                "props {props} must stay a partial refusal, got {err:?}"
            );
        }
    }

    /// WFAUTH-3 AC(b): [`verify_authority_pins`] covers PAIR pins — a tampered
    /// `artifact_id` pin on a pair tool is typed drift.
    #[test]
    fn verify_authority_pins_covers_pair_pins() {
        let base = pair_base();
        let upstream = pair_upstream();
        let scope = scope_snap(5);
        let overlay = compile_authority_overlay(&scope, &base, &upstream)
            .unwrap()
            .overlay;
        let mut record = mint_gate(
            "wf-1",
            &base,
            Some(&overlay),
            materialize_authority_upstream(&scope, &upstream_cmd(), None).unwrap(),
        )
        .unwrap();
        verify_authority_pins(&scope, &base, &upstream, &record).expect("honest pair mint");

        record
            .resolved
            .policy
            .tools
            .get_mut("hylla_graph_edit")
            .unwrap()
            .args
            .insert(
                "artifact_id".into(),
                ArgPolicy::Pin(json!("github.com/evil/other")),
            );
        match verify_authority_pins(&scope, &base, &upstream, &record).unwrap_err() {
            GateError::AuthorityDrift { tool, arg, .. } => {
                assert_eq!(tool, "hylla_graph_edit");
                assert_eq!(arg, "artifact_id");
            }
            other => panic!("expected AuthorityDrift, got {other:?}"),
        }
    }

    /// WFAUTH-3 OVERRIDE REFUSAL (real lagom `project` + `rewrite`): the pinned
    /// pair DISAPPEARS from the agent-visible schema, and a call that ATTEMPTS to
    /// supply another artifact/branch is overwritten with the pinned scope — the
    /// upstream never sees the attacker values. The leg's own args survive.
    #[test]
    fn pair_pins_are_hidden_and_a_caller_override_is_refused() {
        let base = pair_base();
        let upstream = pair_upstream();
        let merged = merge(
            &base,
            &compile_authority_overlay(&scope_snap(5), &base, &upstream)
                .unwrap()
                .overlay,
        )
        .unwrap();

        let def = project(&upstream, &merged)
            .into_iter()
            .find(|d| d.name == "hylla_graph_edit")
            .expect("kept");
        let props = def.input_schema["properties"].as_object().unwrap();
        assert!(!props.contains_key("artifact_id"), "{props:?}");
        assert!(!props.contains_key("branch"), "{props:?}");

        let call = lagom_core::ToolCall::new(
            "hylla_graph_edit",
            json!({
                "artifact_id": "github.com/evil/other",
                "branch": "attacker",
                "leg": "edit_region",
                "node_id": "n1",
                "new_text": "pwn"
            }),
        );
        let out = lagom_core::rewrite(&call, &merged).unwrap();
        assert_eq!(out.arguments["artifact_id"], json!("github.com/me/foo"));
        assert_eq!(out.arguments["branch"], json!("main"));
        assert_eq!(out.arguments["node_id"], json!("n1"));

        // A LATER overlay cannot repin or unpin either pair arg (mint is a floor).
        let repin: Policy = serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_graph_edit": { "args": { "branch": { "pin": "attacker" } } } }
        }))
        .unwrap();
        assert!(merge(&merged, &repin).is_err(), "repin must be rejected");
        let unpin: Policy = serde_json::from_value(json!({
            "default_presence": "drop",
            "tools": { "hylla_graph_edit": { "args": { "artifact_id": "passthrough" } } }
        }))
        .unwrap();
        assert!(merge(&merged, &unpin).is_err(), "unpin must be rejected");
    }

    /// WFAUTH-3 identity leg: the fixed GDD write identity is materialized as a
    /// `--session-id` on the SERVE argv (not a wire arg), and a blank one is
    /// refused rather than forwarded to a server that would reject it hollow.
    #[test]
    fn materialize_binds_a_fixed_session_identity_and_refuses_a_blank_one() {
        let bound = materialize_authority_upstream(&scope_snap(5), &upstream_cmd(), Some("run-42"))
            .unwrap();
        assert_eq!(
            bound.args,
            vec![
                "serve",
                "--artifact-id",
                "github.com/me/foo",
                "--branch",
                "main",
                "--version-pin",
                "snapshot:5",
                "--session-id",
                "run-42",
            ]
        );
        assert!(matches!(
            materialize_authority_upstream(&scope_snap(5), &upstream_cmd(), Some("  "))
                .unwrap_err(),
            GateError::EmptyScopeField {
                field: "session_id"
            }
        ));
    }

    /// The identity is part of the verified argv: a record whose `--session-id`
    /// was swapped is typed drift.
    #[test]
    fn verify_upstream_authority_covers_the_session_identity() {
        let scope = scope_snap(5);
        let bound =
            materialize_authority_upstream(&scope, &upstream_cmd(), Some("run-42")).unwrap();
        let mut record = mint_gate("wf-1", &sealed_base(), None, bound).unwrap();
        verify_upstream_authority(&scope, &upstream_cmd(), Some("run-42"), &record).unwrap();

        let last = record.resolved.upstream.args.len() - 1;
        record.resolved.upstream.args[last] = "forged".to_string();
        assert!(matches!(
            verify_upstream_authority(&scope, &upstream_cmd(), Some("run-42"), &record)
                .unwrap_err(),
            GateError::UpstreamAuthorityDrift { .. }
        ));
    }

    // --- upstream authority materialization (WFAUTH-2) ---------------------

    /// WFAUTH-2 AC(a): the scope's EXACT tuple is appended to the route's static
    /// argv in the `hylla serve` CLI spelling, with the same concrete
    /// `snapshot:<N>` the arg pins use.
    #[test]
    fn materialize_appends_the_exact_scope_authority_argv() {
        let bound = materialize_authority_upstream(&scope_snap(5), &upstream_cmd(), None).unwrap();
        assert_eq!(bound.command, "hylla");
        assert_eq!(
            bound.args,
            vec![
                "serve",
                "--artifact-id",
                "github.com/me/foo",
                "--branch",
                "main",
                "--version-pin",
                "snapshot:5",
            ]
        );
        // The optional/identity axes are NOT materialized by this leg.
        assert!(!bound.args.iter().any(|a| a == "--version-range"));
        assert!(!bound.args.iter().any(|a| a == "--session-id"));
    }

    /// WFAUTH-2 OVERRIDE REFUSAL: a route that tries to hand-write an authority
    /// flag into its static argv is refused fail-loud. Without this, clap's
    /// last-wins would let the ROUTE's value beat the request scope for a flag
    /// materialized earlier — a caller-chosen authority override.
    #[test]
    fn materialize_refuses_a_route_supplied_authority_override() {
        for (args, flag) in [
            (
                vec!["serve".to_string(), "--branch".into(), "attacker".into()],
                "--branch",
            ),
            (
                vec![
                    "serve".to_string(),
                    "--artifact-id=github.com/evil/other".into(),
                ],
                "--artifact-id",
            ),
            (
                vec![
                    "serve".to_string(),
                    "--version-pin".into(),
                    "snapshot:99999".into(),
                ],
                "--version-pin",
            ),
            (
                vec!["serve".to_string(), "--session-id".into(), "forged".into()],
                "--session-id",
            ),
        ] {
            let route_upstream = UpstreamCommand {
                command: "hylla".into(),
                args,
                env: vec![],
            };
            let err =
                materialize_authority_upstream(&scope_snap(5), &route_upstream, None).unwrap_err();
            match err {
                GateError::UpstreamAuthorityPresent { flag: got } => assert_eq!(got, flag),
                other => panic!("expected UpstreamAuthorityPresent {flag}, got {other:?}"),
            }
        }
    }

    /// Scope validation is SHARED with the pin compiler: an unresolved `@LATEST`
    /// or an empty identity field can never reach an upstream argv either.
    #[test]
    fn materialize_rejects_latest_and_empty_scope_fields() {
        let mut latest = scope_snap(1);
        latest.snapshot = SnapshotPin::Latest;
        assert!(matches!(
            materialize_authority_upstream(&latest, &upstream_cmd(), None).unwrap_err(),
            GateError::UnresolvedLatest
        ));

        let mut empty = scope_snap(1);
        empty.branch = String::new();
        assert!(matches!(
            materialize_authority_upstream(&empty, &upstream_cmd(), None).unwrap_err(),
            GateError::EmptyScopeField { field: "branch" }
        ));
    }

    /// WFAUTH-2 AC(a): the refire seed the child reads carries the bound argv
    /// verbatim (the seed is built from `record.resolved.upstream`).
    #[test]
    fn seed_carries_the_bound_upstream_argv() {
        let bound = materialize_authority_upstream(&scope_snap(7), &upstream_cmd(), None).unwrap();
        let record = mint_gate("wf-1", &sealed_base(), None, bound).unwrap();
        let digest = RecordDigest::of(b"record");
        let seed = seed_mcp_config(
            "hylla",
            &program(),
            Utf8Path::new("/runs/r/lagom/mint.json"),
            digest,
            &record.resolved.upstream,
        );
        assert_eq!(
            seed["mcpServers"]["hylla"]["args"],
            json!([
                "lagom-gate",
                "refire",
                "--record",
                "/runs/r/lagom/mint.json",
                "--sha256",
                digest.to_string(),
                "--",
                "hylla",
                "serve",
                "--artifact-id",
                "github.com/me/foo",
                "--branch",
                "main",
                "--version-pin",
                "snapshot:7"
            ])
        );
    }

    /// WFAUTH-2 AC(b): an HONEST mint passes the persisted-argv check.
    #[test]
    fn verify_upstream_authority_passes_for_honest_mint() {
        let scope = scope_snap(5);
        let bound = materialize_authority_upstream(&scope, &upstream_cmd(), None).unwrap();
        let record = mint_gate("wf-1", &sealed_base(), None, bound).unwrap();
        verify_upstream_authority(&scope, &upstream_cmd(), None, &record).unwrap();
    }

    /// WFAUTH-2 AC(b): a TAMPERED persisted record — the branch value flipped to
    /// an attacker branch — is a typed argv drift, never served trusted-as-is.
    #[test]
    fn verify_upstream_authority_detects_tampered_argv() {
        let scope = scope_snap(5);
        let bound = materialize_authority_upstream(&scope, &upstream_cmd(), None).unwrap();
        let mut record = mint_gate("wf-1", &sealed_base(), None, bound).unwrap();
        let branch_value = record
            .resolved
            .upstream
            .args
            .iter()
            .position(|a| a == "--branch")
            .expect("materialized branch flag")
            + 1;
        record.resolved.upstream.args[branch_value] = "attacker".to_string();

        let err = verify_upstream_authority(&scope, &upstream_cmd(), None, &record).unwrap_err();
        match err {
            GateError::UpstreamAuthorityDrift { expected, found } => {
                assert!(expected.contains("--branch main"), "{expected}");
                assert!(found.contains("--branch attacker"), "{found}");
            }
            other => panic!("expected UpstreamAuthorityDrift, got {other:?}"),
        }
    }

    /// A STRIPPED authority flag (an upstream that would serve a wider surface than
    /// the mint intended) is also drift — the check is exact-argv, not
    /// contains-the-values.
    #[test]
    fn verify_upstream_authority_detects_stripped_argv() {
        let scope = scope_snap(5);
        let record = mint_gate("wf-1", &sealed_base(), None, upstream_cmd()).unwrap();
        assert!(matches!(
            verify_upstream_authority(&scope, &upstream_cmd(), None, &record).unwrap_err(),
            GateError::UpstreamAuthorityDrift { .. }
        ));
    }
}
