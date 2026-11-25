//! Declarative typed-DAG workflow definition.
//!
//! The definition is the FE-renderable, serde-JSON skeleton persisted in
//! `settings.db` and statically validated ([`fn@crate::validate`]) before a run.
//! It is a *nested* graph: container nodes (`parallel`/`pipeline`/`conditional`/
//! `loop`) carry a sub-[`Graph`] body, so nesting depth + loop-scoped cycles are
//! structural properties the validator can enforce.
//!
//! Byte-stability contract: `serde_json` is compiled with `preserve_order`, node
//! `inputs` are a [`BTreeMap`] (sorted keys), and every field is always emitted —
//! so `serialize(deserialize(bytes)) == bytes` for any value this crate produced.
//! Downstream (run-cache keys, def snapshots) depends on that stability, hence
//! the canonical-JSON hashing below is separate from wire serialization.

use std::collections::{BTreeMap, BTreeSet};

use hylla_settings::{SettingsDb, SettingsError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use xxhash_rust::xxh64::xxh64;

use crate::hooks::HookKindDecl;
use crate::selector::Selector;

/// Definition-format schema version stamped into `settings.db` alongside the
/// envelope. Bumped when the DAG serde shape changes (distinct from a workflow's
/// own id/name identity).
///
/// v2: [`Node::Conditional`] carries explicit `inputs` [`Selector`]s and
/// [`Arm::predicate`] is an INLINE JS EXPRESSION.
/// v3: [`Node::Agent`] carries a REQUIRED [`PromptKey`]; a v2 body names no key,
/// so it is refused rather than read as a step with no task.
pub const DEFINITION_SCHEMA_VERSION: i64 = 3;

/// The DECLARED prompt-registry coordinate an agent step's task text renders from:
/// the full `prompt_templates` key. All three halves, because a group alone selects
/// a SET of bodies and picking one out of it would be Hylla choosing the prompt.
///
/// Plain strings: this crate reads no registry, so it cannot check the key exists —
/// the runtime that renders it refuses an undeclared one by name.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct PromptKey {
    /// User-named prompt group.
    pub group: String,
    /// Node-type half of the key.
    pub node_type: String,
    /// Action half of the key.
    pub action: String,
}

impl PromptKey {
    /// The key naming `(group, node_type, action)`.
    pub fn new(
        group: impl Into<String>,
        node_type: impl Into<String>,
        action: impl Into<String>,
    ) -> Self {
        Self {
            group: group.into(),
            node_type: node_type.into(),
            action: action.into(),
        }
    }
}

/// A declared human gate on an agent step: once the step completes, the run
/// SUSPENDS until `recipient` answers or `timeout_ms` lapses, and then either
/// continues with the answer or takes the declared `on_expiry` action. Nothing
/// about who is asked, how long the run waits or what expiry does is compiled
/// in.
///
/// Every field is `Option` at the serde layer ONLY so [`fn@crate::validate`] can
/// refuse an absent one BY NAME, the way `loop.max_iterations` is refused,
/// instead of serde defaulting a gate that waits forever.
///
/// Downstream of a gated step, the step's value is
/// `{"output": <agent output>, "answer": <answer>}`: a successor receives the
/// answer as a DECLARED input (`{"step": <gated id>, "field": "answer"}`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Gate {
    /// Who is asked. Opaque to the engine; carried on the waiting event.
    #[serde(default)]
    pub recipient: Option<String>,
    /// How long the run waits for an answer, in milliseconds (≥ 1).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// What happens when the timeout lapses unanswered.
    #[serde(default)]
    pub on_expiry: Option<GateExpiry>,
}

/// A gate's declared expiry action. Wire: `"fail"` or `{"step": "<id>"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GateExpiry {
    /// The run fails, naming the gate.
    Fail,
    /// The named agent step runs in the recipient's place and its output
    /// becomes the gate's answer. The target is a DORMANT handler: declared in
    /// the gated step's own scope, touched by no edge, and never scheduled
    /// except by this expiry.
    Step(String),
}

/// Ids of the dormant expiry handlers declared directly in `graph`: the
/// [`GateExpiry::Step`] targets its gated agent steps name. Single-sourced so
/// the validator and the engine exclude exactly the same nodes from scheduling.
pub(crate) fn expiry_targets(graph: &Graph) -> BTreeSet<String> {
    graph
        .nodes
        .iter()
        .filter_map(|n| match n.gate()?.on_expiry.as_ref()? {
            GateExpiry::Step(target) => Some(target.clone()),
            GateExpiry::Fail => None,
        })
        .collect()
}

/// Map of named step inputs → the [`Selector`] each resolves from. `BTreeMap`
/// (not `HashMap`) so serialization key order is deterministic — load-bearing
/// for byte-stable round-trips and canonical hashing.
pub type Inputs = BTreeMap<String, Selector>;

/// A complete workflow definition: identity + the root [`Graph`]. Persisted via
/// [`crate::WorkflowDefinition::persist`]; its [`Self::content_hash`] is frozen
/// at run start so mid-run edits cannot perturb an in-flight run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkflowDefinition {
    /// Stable workflow id (settings.db primary key).
    pub id: String,
    /// Human-facing name.
    pub name: String,
    /// Definition-format schema version ([`DEFINITION_SCHEMA_VERSION`]).
    pub schema_version: i64,
    /// The root DAG.
    pub graph: Graph,
    /// Definition-supplied subscribers. Empty = the definition reacts to no
    /// event. Serialized only when non-empty so a definition that declares none
    /// keeps its [`Self::content_hash`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subscriptions: Vec<Subscription>,
    /// Definition-supplied hook kinds, each with the JSON shapes its result may
    /// take. Empty = the shipped seeds alone; a declaration reusing a seeded name
    /// replaces it. Serialized only when non-empty so a definition that declares
    /// none keeps its [`Self::content_hash`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hook_kinds: Vec<HookKindDecl>,
    /// Board semantics are pinned and hashed with the workflow that declares them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<crate::board_decl::BoardDeclaration>,
}

/// A definition-supplied subscriber: when one of `on`'s DECLARED event names is
/// logged for the run, the engine activates `activate` and records the MATCHED
/// EVENT as that activation's cause.
///
/// Both halves come from here, which is the whole point: the engine holds no
/// event→action table and recognises no process concept. It resolves each `on`
/// name against the declared vocabulary — an undeclared one is refused loudly
/// before the run starts — matches, and activates. What the name MEANS is the
/// declaration's business.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Subscription {
    /// Identifies this subscription in refusals and in the activation payload.
    pub id: String,
    /// Declared event names that activate `activate`.
    pub on: Vec<String>,
    /// The dormant root-graph agent step to activate on a match.
    pub activate: String,
}

/// One DAG scope: its `nodes` plus intra-scope `edges`. Edges connect node ids
/// *within the same graph only* (validator-enforced); nesting is expressed by a
/// node owning a child `Graph`, never by an edge crossing scopes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    /// Nodes in this scope.
    pub nodes: Vec<Node>,
    /// Directed dependency edges among `nodes` (readiness = incoming satisfied).
    #[serde(default)]
    pub edges: Vec<Edge>,
}

/// A directed dependency edge `from → to` between two node ids in the same
/// [`Graph`]. Cycles are rejected everywhere except inside a `loop` body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    /// Upstream node id.
    pub from: String,
    /// Downstream node id (runs after `from`).
    pub to: String,
}

/// A conditional arm: an optional predicate guarding a sub-[`Graph`] body.
/// `predicate == None` = the default/else arm (validator-required to be LAST).
///
/// DF-2 (ratified): `predicate` is an INLINE JS EXPRESSION (not a hook name) —
/// evaluated in the capability-scoped sandbox over the owning
/// [`Node::Conditional`]'s resolved `inputs` (exposed as `hylla.input`). The
/// engine picks the FIRST arm whose predicate is `true`, else the default arm.
///
/// `hook_kind` names the DECLARED hook kind the expression runs under
/// ([`crate::hooks::HookKindRegistry`]); absent = the shipped
/// [`SHIPPED_PREDICATE_KIND`](crate::hooks::SHIPPED_PREDICATE_KIND). An arm
/// branches on `true`/`false`, so the run door refuses a kind admitting any
/// other shape rather than reading a non-boolean as "no match".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Arm {
    /// Inline JS boolean predicate gating this arm; `None` = default arm.
    #[serde(default)]
    pub predicate: Option<String>,
    /// Declared hook kind the predicate runs under; `None` = the shipped
    /// `predicate` kind. Omitted from the wire when absent so an arm that names
    /// none keeps its content hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook_kind: Option<String>,
    /// The sub-graph executed when this arm is taken.
    pub body: Graph,
}

/// A declared fan-out: one agent per item a feed tool yields, until it yields
/// none it has not already tried. The engine knows no tool and no process; every
/// name here is the definition's.
///
/// Each item's agent is handed the prompt `context_tool` renders for it, and its
/// mint pins `bind` to that item, so the agent writes that item only.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ForEach {
    /// The tool whose answer yields the items.
    pub feed_tool: String,
    /// The tool that renders one item's prompt, called with `bind` set to it.
    pub context_tool: String,
    /// The argument that carries the item: passed to `context_tool` and pinned
    /// on the spawned agent's tools.
    pub bind: String,
    /// How often an item whose agent failed is tried again, and where it goes
    /// once those tries are spent. Absent declares no retry: one attempt, and a
    /// failed item fails the step. Omitted from the wire when absent, so an
    /// existing step's content hash is unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<ItemRetry>,
}

/// A fan-out's per-item retry. An item fails when its agent
/// fails, or finishes while the feed still offers the item — nothing it wrote
/// was accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ItemRetry {
    /// Attempts after the first. `0` tries each item once.
    pub max_retries: u32,
    /// Where an item goes when its last attempt fails.
    pub on_exhausted: ItemExhausted,
}

impl ItemRetry {
    /// Every attempt an item gets: the first plus the declared retries. `None`
    /// when that count does not fit the attempt counter; validation refuses
    /// such a declaration, and the drive refuses it again rather than wrap.
    #[must_use]
    pub fn max_attempts(&self) -> Option<u32> {
        self.max_retries.checked_add(1)
    }
}

/// Where an item whose every attempt failed goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ItemExhausted {
    /// The step fails, naming every exhausted item.
    FailStep,
    /// The item is handed back to the feed and reported, and the step goes on to
    /// complete.
    Release,
}

impl ForEach {
    /// The first field left blank, if any. A blank name would call or pin nothing.
    #[must_use]
    pub fn blank_field(&self) -> Option<&'static str> {
        [
            ("feed_tool", &self.feed_tool),
            ("context_tool", &self.context_tool),
            ("bind", &self.bind),
        ]
        .into_iter()
        .find(|(_, v)| v.trim().is_empty())
        .map(|(k, _)| k)
    }
}

/// The executable node kinds, internally tagged by `kind`.
/// The leaf kinds (`agent`, `agent_of_type`) carry `inputs` [`Selector`]s; container kinds carry
/// a nested [`Graph`] (or [`Arm`]s). `loop.max_iterations` is `Option` at the
/// serde layer *only* so the validator can reject its absence as a typed error
/// rather than serde silently defaulting an unbounded loop.
///
/// A COMPOSITE (`judge`, `fusion`, anything a user names) is NOT a variant here:
/// it is a [`CompositeDef`] resolved away by [`CompositeLibrary::resolve`] before
/// the engine sees the graph, so a new composite needs an edit, never a recompile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Node {
    /// A typed agent step (resolved to a hylla-harness spawn by W5).
    Agent {
        /// Node id (unique across the whole definition).
        id: String,
        /// Typed agent kind (e.g. `enrichment`, `concept_map`, a workflow role).
        agent_type: String,
        /// The prompt this step's task text renders from. Required: a step with no
        /// declared prompt has no task, and no body may stand in for one.
        prompt: PromptKey,
        /// Named inputs resolved from upstream steps.
        #[serde(default)]
        inputs: Inputs,
        /// Optional human gate the run suspends at once this step completes.
        /// Omitted from the wire when absent so an ungated step's bytes, and
        /// with them its content hash and run-cache keys, are unchanged.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gate: Option<Gate>,
        /// A declared fan-out; `None` runs one agent. Omitted from the wire when
        /// absent, so an existing step's content hash is unchanged. Boxed: most
        /// steps declare none, and inline it would size every node for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        for_each: Option<Box<ForEach>>,
    },
    /// A step that starts one agent of a declared agent type for one task. `agent_type` is the
    /// NAME of an agent type (a settings entry such as `builder`, `researcher` or `orch`),
    /// never a route name: a route is how Hylla calls a harness to enrich a corpus, and only
    /// [`Node::Agent`] names one. The engine starts one through
    /// [`crate::AgentSpawner::start_of_type`]; the runtime refuses a definition that holds one
    /// before its run starts.
    ///
    /// This kind keeps [`DEFINITION_SCHEMA_VERSION`] at 3. It only adds a shape, so every stored
    /// version-3 row still decodes; a bump would refuse every stored and shipped definition,
    /// because nothing converts them.
    AgentOfType {
        /// Node id (unique across the whole definition).
        id: String,
        /// The name of the agent type to start; never a route name.
        agent_type: String,
        /// Optional launch name, passed as declared to the typed start.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// Project that owns the launch space. No ambient project is implied.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        /// Space within the project; omission selects that project's default space.
        #[serde(
            default,
            deserialize_with = "declared_space",
            skip_serializing_if = "Option::is_none"
        )]
        #[schemars(with = "String")]
        space: Option<String>,
        /// Start folder declared for the typed agent, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_folder: Option<String>,
        /// The prompt the task text renders from, rendered as an agent step's `prompt` is.
        task: PromptKey,
        /// Named inputs resolved from upstream steps.
        #[serde(default)]
        inputs: Inputs,
    },
    /// Concurrent fan-out over `body` (bounded map at run time).
    Parallel {
        /// Node id.
        id: String,
        /// Sub-graph run per branch/instance.
        body: Graph,
    },
    /// Sequential sub-DAG.
    Pipeline {
        /// Node id.
        id: String,
        /// Sub-graph run in edge order.
        body: Graph,
    },
    /// Predicate-guarded branch selection over [`Arm`]s.
    Conditional {
        /// Node id.
        id: String,
        /// Explicit selector inputs resolved BEFORE arm evaluation and exposed to
        /// every arm predicate as `hylla.input` (W9-D). Explicit — never an
        /// implicit snapshot of whichever concurrent sibling happened to finish
        /// first — so predicate evaluation is deterministic + replayable; the
        /// validator edge-backs them exactly like leaf `inputs`.
        #[serde(default)]
        inputs: Inputs,
        /// Candidate arms, evaluated in declaration order (first `true` wins;
        /// the final default arm is taken when none match).
        arms: Vec<Arm>,
    },
    /// Bounded iteration of `body`; `max_iterations` is MANDATORY (validator
    /// rejects `None`) — no unbounded loops.
    Loop {
        /// Node id.
        id: String,
        /// Sub-graph re-executed each iteration.
        body: Graph,
        /// Hard iteration cap; absence is a validation error, never defaulted.
        #[serde(default)]
        max_iterations: Option<u32>,
    },
}

// An absent field uses the project default; an explicit null is not a space selection.
fn declared_space<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    String::deserialize(value).map(Some)
}

impl Node {
    /// The node's id (present on every variant).
    pub fn id(&self) -> &str {
        match self {
            Node::Agent { id, .. }
            | Node::AgentOfType { id, .. }
            | Node::Parallel { id, .. }
            | Node::Pipeline { id, .. }
            | Node::Conditional { id, .. }
            | Node::Loop { id, .. } => id,
        }
    }

    /// The human gate this node declares; only an `agent` step can carry one.
    pub fn gate(&self) -> Option<&Gate> {
        match self {
            Node::Agent { gate, .. } => gate.as_ref(),
            _ => None,
        }
    }

    /// This node's `inputs` selector map, or `None` for the pure-container kinds
    /// (`parallel`/`pipeline`/`loop`). `conditional` DOES carry `inputs` (its
    /// predicate feed), so it returns `Some` — this single-sources the same
    /// edge-backed selector validation leaves get (W9-D AC2).
    pub fn inputs(&self) -> Option<&Inputs> {
        match self {
            Node::Agent { inputs, .. }
            | Node::AgentOfType { inputs, .. }
            | Node::Conditional { inputs, .. } => Some(inputs),
            _ => None,
        }
    }

    /// Mutable twin of [`Self::inputs`] — the parameter-binding hook composite
    /// lowering rewrites through, so binding cannot drift from the read side.
    pub fn inputs_mut(&mut self) -> Option<&mut Inputs> {
        match self {
            Node::Agent { inputs, .. }
            | Node::AgentOfType { inputs, .. }
            | Node::Conditional { inputs, .. } => Some(inputs),
            _ => None,
        }
    }

    /// xxHash64 of this node's canonical JSON — the `step_def_hash` half of a
    /// run-cache key ([`input_hash`]). Frozen per node definition.
    pub fn step_def_hash(&self) -> u64 {
        hash_canonical(&to_value(self))
    }
}

impl WorkflowDefinition {
    /// Content hash (xxHash64 of canonical JSON) frozen at run start so editing
    /// the stored def mid-run cannot alter an in-flight run's identity.
    pub fn content_hash(&self) -> u64 {
        hash_canonical(&to_value(self))
    }
}

/// The `input_hash` half of a run-cache key `(run_id, step_key, input_hash)`:
/// `xxh64(JCS(resolved_inputs) ‖ step_def_hash)`. Canonicalizing the inputs makes
/// the hash invariant to object-key order; appending `step_def_hash` ties the
/// cache entry to the exact step definition that produced it.
pub fn input_hash(resolved_inputs: &Value, step_def_hash: u64) -> u64 {
    let mut buf = canonical_json(resolved_inputs).into_bytes();
    buf.extend_from_slice(&step_def_hash.to_le_bytes());
    xxh64(&buf, 0)
}

/// Conditional-completion cache identity: like [`input_hash`] but the hook
/// replay `hook_seed` is folded into the preimage (W9-D AC6). A conditional's
/// cached branch result is ONLY reusable under the SAME seed — a re-seeded run
/// can pick a DIFFERENT arm, so its prior branch output must never be reused
/// (cache MISS by construction). Agent leaves run NO hook and use [`input_hash`]
/// (seed-independent).
pub fn conditional_input_hash(resolved_inputs: &Value, step_def_hash: u64, hook_seed: u64) -> u64 {
    let mut buf = canonical_json(resolved_inputs).into_bytes();
    buf.extend_from_slice(&step_def_hash.to_le_bytes());
    buf.extend_from_slice(&hook_seed.to_le_bytes());
    xxh64(&buf, 0)
}

/// JSON Schema (draft 2020-12, via `schemars` 1.x) for the [`WorkflowDefinition`]
/// wire — the GENERATED artifact FE editors / MCP tool docs contract against
/// (GENERATED TOOL DOCS invariant). Derived straight from the serde
/// types so it can never drift from the wire: `#[serde(deny_unknown_fields)]`
/// surfaces as `"additionalProperties": false`, the internally-tagged [`Node`]
/// (`tag = "kind"`, snake_case) as a `oneOf` of `kind`-const subschemas.
///
/// PUBLICATION-ONLY: runtime raw-JSON validation stays serde `deny_unknown_fields`
/// plus [`fn@crate::validate`] (W1b-1) — NO `jsonschema` runtime dep. `schema_for!`
/// walks the derives, so adding a `Node` variant / field auto-extends the schema.
pub fn definition_json_schema() -> schemars::Schema {
    schemars::schema_for!(WorkflowDefinition)
}

/// The generated schema no longer carries the shape the executable vocabulary is
/// projected out of — a derive/serde change, surfaced rather than fail-open.
#[derive(Debug, thiserror::Error)]
#[error("generated WorkflowDefinition schema shape unexpected at {0}")]
pub struct SchemaShapeError(
    /// `/`-joined location in the generated schema.
    pub String,
);

/// The EXECUTABLE node vocabulary, READ AT RUN TIME out of
/// [`definition_json_schema`] rather than written down: the `kind` const of every
/// arm of `Node`'s `oneOf`.
///
/// A variant added to [`Node`] enters this set by construction, so a caller can
/// assert the vocabulary is exactly the declared kinds and have that assertion
/// survive a rename or a macro — which a source-text scan cannot.
///
/// # Errors
/// [`SchemaShapeError`] if `$defs/Node/oneOf` or an arm's `kind` const is absent.
pub fn executable_node_kinds() -> Result<BTreeSet<String>, SchemaShapeError> {
    let schema = to_value(&definition_json_schema());
    let arms = schema["$defs"]["Node"]["oneOf"]
        .as_array()
        .ok_or_else(|| SchemaShapeError("$defs/Node/oneOf".into()))?;
    arms.iter()
        .enumerate()
        .map(|(i, arm)| {
            arm["properties"]["kind"]["const"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| {
                    SchemaShapeError(format!("$defs/Node/oneOf/{i}/properties/kind/const"))
                })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Composites: the declaration layer above the executable node kinds.
// ---------------------------------------------------------------------------

/// Wire `kind` a DECLARATION node uses to reference a [`CompositeDef`]. A
/// declaration-layer word only — [`CompositeLibrary::resolve`] lowers it away, so
/// it never reaches [`Node`] and the executable vocabulary stays the [`Node`] kinds.
pub const COMPOSITE_KIND: &str = "composite";

/// A named, user-editable composition — the definition asset `judge`/`fusion`
/// ship as instead of compiled `Node` variants.
///
/// `body` is typed [`Graph`], so a composite is expressed in the [`Node`] kinds
/// BY CONSTRUCTION: there is no variant for it to smuggle another kind through.
/// A body selector naming a body-local node id is intra-body wiring; every OTHER
/// body selector names a PARAMETER the reference site must bind, and an unbound
/// one is a typed refusal rather than a lexical reach into the caller's scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompositeDef {
    /// The name declarations reference via `{"kind":"composite","composite":…}`.
    pub name: String,
    /// Definition-format version; must equal [`DEFINITION_SCHEMA_VERSION`].
    pub schema_version: i64,
    /// The composition body.
    pub body: Graph,
}

/// Fail-loud resolution failures. Typed per class so callers branch on the
/// variant, never a message substring.
#[derive(Debug, thiserror::Error)]
pub enum CompositeError {
    /// The declaration references a composite no library entry declares. Carries
    /// the declared names so the refusal names what WAS available.
    #[error(
        "Step {reference:?} uses composite {composite:?}, which does not exist. Existing: {}.",
        name_list(.declared)
    )]
    UnknownComposite {
        /// The referencing node's id.
        reference: String,
        /// The requested composite name.
        composite: String,
        /// Every name the library declares.
        declared: Vec<String>,
    },
    /// A composite body selector names a parameter the reference site did not
    /// bind. Never defaulted — an unbound input would silently resolve against
    /// whatever the caller's scope happens to expose.
    #[error(
        "Step {reference:?} does not set input {param:?}, which composite {composite:?} needs."
    )]
    UnboundParameter {
        /// The referencing node's id.
        reference: String,
        /// The composite name.
        composite: String,
        /// The unbound parameter.
        param: String,
    },
    /// The composite reference node, or a composite body, is structurally wrong
    /// (missing/misnamed field, a parameter selector narrowing a field).
    #[error("Composite step at {} is malformed: {detail}.", pointer_label(.path))]
    Malformed {
        /// `/`-joined location within the declaration or composite.
        path: String,
        /// What was wrong.
        detail: String,
    },
    /// A composite asset's `schema_version` ≠ [`DEFINITION_SCHEMA_VERSION`].
    #[error("Composite {name:?} is format v{stored}; this build reads v{expected}.")]
    SchemaVersionMismatch {
        /// The composite's name.
        name: String,
        /// The version the asset declares.
        stored: i64,
        /// The only accepted version.
        expected: i64,
    },
    /// The composite asset, or the lowered declaration, failed typed serde.
    #[error("Composite JSON does not decode: {0}")]
    Json(#[from] serde_json::Error),
    /// A stored row's key disagrees with the `name` inside its body. Neither
    /// side is trusted: resolving by one would run a body its author filed
    /// under the other.
    #[error("Row {row:?} holds a composite named {declared:?}.")]
    NameMismatch {
        /// The row's primary key.
        row: String,
        /// The `name` inside the stored body.
        declared: String,
    },
    /// One stored row failed to admit. The headline says what is wrong, where,
    /// and what the user can do today; the decoder's own text stays on
    /// `source`, one level down.
    #[error("{}", stored_row_text(.name, .path, .source))]
    StoredRow {
        /// The row's primary key.
        name: String,
        /// JSON pointer into the row's body; empty when no narrower location exists.
        path: String,
        /// Why it was refused.
        #[source]
        source: Box<CompositeError>,
    },
    /// `settings.db` could not be read.
    #[error("Could not read composites from settings.db: {0}")]
    Settings(#[from] SettingsError),
}

/// Where a composite is fixed today. No write surface exists yet, so the only
/// honest instruction is the table itself.
const COMPOSITE_TABLE: &str = "settings.db, table workflow_composites";

fn name_list(names: &[String]) -> String {
    if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    }
}

/// The [`CompositeError::StoredRow`] headline: what is wrong, where, and what
/// to do, in that order.
fn stored_row_text(name: &str, path: &str, source: &CompositeError) -> String {
    match source {
        CompositeError::SchemaVersionMismatch {
            stored, expected, ..
        } if stored < expected => format!(
            "Composite {name:?} is from an older format (v{stored}; this build reads \
             v{expected}). Update it to v{expected} by hand in {COMPOSITE_TABLE}."
        ),
        CompositeError::SchemaVersionMismatch {
            stored, expected, ..
        } => format!(
            "Composite {name:?} is from a newer Hylla (v{stored}; this build reads \
             v{expected}). Use that Hylla, or edit it by hand in {COMPOSITE_TABLE}."
        ),
        CompositeError::NameMismatch { declared, .. } => format!(
            "Composite row {name:?} says its name is {declared:?}. Make them match in \
             {COMPOSITE_TABLE}."
        ),
        _ => format!(
            "Composite {name:?} is broken at {}. Fix it in {COMPOSITE_TABLE}.",
            pointer_label(path)
        ),
    }
}

/// The composite vocabulary a declaration resolves against. Empty by default —
/// nothing is compiled in. A run resolves against [`Self::from_settings_for`], the
/// rows in `settings.db` it references; [`Self::shipped`] is only the seed those rows start
/// from, so a user's edit, addition or deletion is what runs.
#[derive(Debug, Clone, Default)]
pub struct CompositeLibrary {
    defs: BTreeMap<String, CompositeDef>,
    /// Stored names left undecoded because the declaration never referenced
    /// them. Still reported by [`Self::declared`], so an unknown-composite
    /// refusal names every composite that exists.
    unloaded: BTreeSet<String>,
}

/// Renders a JSON pointer for a refusal; the empty pointer is the whole body.
pub(crate) fn pointer_label(path: &str) -> &str {
    if path.is_empty() {
        "the body root"
    } else {
        path
    }
}

/// Our default compositions: SEED data copied into `settings.db` as ordinary
/// editable rows, never consulted by a run.
const SHIPPED_COMPOSITES: [&str; 3] = [
    include_str!("../definitions/composites/judge.json"),
    include_str!("../definitions/composites/fusion.json"),
    include_str!("../definitions/composites/bage-fusion.json"),
];

impl CompositeLibrary {
    /// An empty library — a declaration referencing any composite refuses.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses and admits one composite asset, keyed by its own `name`.
    ///
    /// # Errors
    /// [`CompositeError::Json`] on a malformed asset, [`CompositeError::SchemaVersionMismatch`]
    /// on a stale one.
    pub fn insert_json(&mut self, source: &str) -> Result<(), CompositeError> {
        self.admit(serde_json::from_str(source)?)
    }

    fn admit(&mut self, def: CompositeDef) -> Result<(), CompositeError> {
        if def.schema_version != DEFINITION_SCHEMA_VERSION {
            return Err(CompositeError::SchemaVersionMismatch {
                name: def.name,
                stored: def.schema_version,
                expected: DEFINITION_SCHEMA_VERSION,
            });
        }
        self.defs.insert(def.name.clone(), def);
        Ok(())
    }

    /// The shipped `judge`, `fusion` and `bage-fusion` assets — the seed for
    /// `settings.db`.
    ///
    /// # Errors
    /// [`CompositeError`] if a shipped asset stops parsing/validating.
    pub fn shipped() -> Result<Self, CompositeError> {
        let mut lib = Self::new();
        for src in SHIPPED_COMPOSITES {
            lib.insert_json(src)?;
        }
        Ok(lib)
    }

    /// Every composite stored in `settings.db`, and nothing else.
    ///
    /// No shipped fallback: a deleted row is a composite the user removed, so a
    /// declaration naming it refuses rather than silently running our default.
    /// One bad row refuses the whole library, naming the row, because resolving
    /// around it would make which composites exist depend on which ones parse.
    ///
    /// # Errors
    /// [`CompositeError::Settings`] on a read failure;
    /// [`CompositeError::StoredRow`] naming a row whose body is malformed, at
    /// another format version, or filed under a name its body does not declare.
    pub async fn from_settings(db: &SettingsDb) -> Result<Self, CompositeError> {
        let mut lib = Self::new();
        for row in db.composite_list(None).await?.items {
            lib.admit_row(row.name, row.body)?;
        }
        Ok(lib)
    }

    /// The stored composites `declaration` references, and nothing else.
    ///
    /// A run reads only what it uses: a bad row fails the declarations that name
    /// it, never one that names none. An unreferenced row contributes its NAME
    /// only — no body, no timestamp is read — so no field of it can fail this
    /// read. Its name still reaches [`Self::declared`].
    ///
    /// # Errors
    /// As [`Self::from_settings`], limited to the referenced rows.
    pub async fn from_settings_for(
        db: &SettingsDb,
        declaration: &Value,
    ) -> Result<Self, CompositeError> {
        let mut wanted = BTreeSet::new();
        referenced_composites(declaration, &mut wanted);
        let mut lib = Self::new();
        for name in db.composite_names().await? {
            if !wanted.contains(&name) {
                lib.unloaded.insert(name);
                continue;
            }
            if let Some(row) = db.composite_get(&name).await? {
                lib.admit_row(row.name, row.body)?;
            }
        }
        Ok(lib)
    }

    /// Admits one stored row, or refuses it naming the row and where in its
    /// body the decode failed.
    fn admit_row(&mut self, name: String, body: Value) -> Result<(), CompositeError> {
        let refuse = |path: String, source: CompositeError| CompositeError::StoredRow {
            name: name.clone(),
            path,
            source: Box::new(source),
        };
        let def = match CompositeDef::deserialize(&body) {
            Ok(def) => def,
            Err(e) => return Err(refuse(locate_def(&body), e.into())),
        };
        if def.name != name {
            let source = CompositeError::NameMismatch {
                row: name.clone(),
                declared: def.name,
            };
            return Err(refuse("/name".into(), source));
        }
        self.admit(def)
            .map_err(|source| refuse("/schema_version".into(), source))
    }

    /// The composite declared under `name`, if any.
    pub fn get(&self, name: &str) -> Option<&CompositeDef> {
        self.defs.get(name)
    }

    /// Every declared composite, sorted by name.
    pub fn defs(&self) -> impl Iterator<Item = &CompositeDef> {
        self.defs.values()
    }

    /// Every declared composite name, sorted — including stored rows this
    /// library left undecoded.
    pub fn declared(&self) -> Vec<&str> {
        let all: BTreeSet<&str> = self
            .defs
            .keys()
            .chain(&self.unloaded)
            .map(String::as_str)
            .collect();
        all.into_iter().collect()
    }

    /// Lowers every `{"kind":"composite",…}` node in a raw DECLARATION into the
    /// executable kinds, then parses the result as an executable definition.
    ///
    /// A reference becomes a [`Node::Parallel`] scope wrapping the composite's
    /// body: readiness over the body's OWN declared edges, so lowering imposes no
    /// order the composite did not declare. Substitution is single-pass — a
    /// composite body is typed [`Graph`] and therefore cannot itself contain a
    /// composite reference, so there is no expansion depth to bound.
    ///
    /// # Errors
    /// [`CompositeError`] on an unknown composite, an unbound parameter, a
    /// malformed reference, or a lowered declaration that is not a valid
    /// [`WorkflowDefinition`].
    pub fn resolve(&self, declaration: &Value) -> Result<WorkflowDefinition, CompositeError> {
        Ok(serde_json::from_value(
            self.lower_declaration(declaration)?,
        )?)
    }

    /// [`Self::resolve`] without the final decode, for a caller that owns the
    /// row and can name it when the decode fails. A lowered reference keeps
    /// its position, so a pointer into the result is a pointer into the
    /// declaration.
    pub(crate) fn lower_declaration(&self, declaration: &Value) -> Result<Value, CompositeError> {
        let mut lowered = declaration.clone();
        self.lower(&mut lowered, "")?;
        Ok(lowered)
    }

    /// Depth-first substitution over the raw declaration. Only a `Node` object
    /// carries `kind`, so keying on it cannot collide with a selector or an arm.
    fn lower(&self, v: &mut Value, path: &str) -> Result<(), CompositeError> {
        match v {
            Value::Array(items) => {
                for (i, item) in items.iter_mut().enumerate() {
                    self.lower(item, &format!("{path}/{i}"))?;
                }
            }
            Value::Object(map) => {
                if map.get("kind").and_then(Value::as_str) == Some(COMPOSITE_KIND) {
                    *v = self.lower_reference(map, path)?;
                    return Ok(());
                }
                for (k, child) in map.iter_mut() {
                    self.lower(child, &format!("{path}/{k}"))?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Substitutes ONE composite reference for its parameter-bound body.
    fn lower_reference(
        &self,
        map: &serde_json::Map<String, Value>,
        path: &str,
    ) -> Result<Value, CompositeError> {
        for k in map.keys() {
            if !matches!(k.as_str(), "kind" | "id" | "composite" | "inputs") {
                return Err(CompositeError::Malformed {
                    path: path.to_string(),
                    detail: format!("unknown field {k:?} on a composite reference"),
                });
            }
        }
        let reference = str_field(map, "id", path)?;
        let composite = str_field(map, "composite", path)?;
        let bound: Inputs = match map.get("inputs") {
            None => Inputs::new(),
            Some(v) => serde_json::from_value(v.clone())?,
        };
        let def = self
            .defs
            .get(&composite)
            .ok_or_else(|| CompositeError::UnknownComposite {
                reference: reference.clone(),
                composite: composite.clone(),
                declared: self.declared().into_iter().map(str::to_string).collect(),
            })?;

        let mut body = def.body.clone();
        let mut locals = BTreeSet::new();
        collect_ids(&body, &mut locals);
        for n in &mut body.nodes {
            bind_node(n, &locals, &bound, &reference, &composite)?;
        }
        Ok(to_value(&Node::Parallel {
            id: reference,
            body,
        }))
    }
}

/// Every composite name a raw declaration references, at any depth. Keyed on the
/// same `kind` test [`CompositeLibrary::resolve`] lowers on, so the two cannot
/// disagree about what counts as a reference.
fn referenced_composites(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Array(items) => items.iter().for_each(|i| referenced_composites(i, out)),
        Value::Object(map) => {
            if map.get("kind").and_then(Value::as_str) == Some(COMPOSITE_KIND) {
                if let Some(name) = map.get("composite").and_then(Value::as_str) {
                    out.insert(name.to_string());
                }
                return;
            }
            map.values().for_each(|c| referenced_composites(c, out));
        }
        _ => {}
    }
}

// A `Value` decode reports no position, so the locators below re-decode each
// layer on its own to find the part that refuses. They narrow through object
// keys, graphs, nodes, arms and edges; where a field cannot be isolated further
// (a leaf node's own fields, a subscription, a hook kind) they stop at the
// enclosing element. Every pointer is RFC 6901, so a key holding `/` or `~`
// cannot be misread as a path step.

/// One RFC 6901 reference token.
fn pointer_token(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

fn child(path: &str, key: &str) -> String {
    format!("{path}/{}", pointer_token(key))
}

/// The first key of `map` outside `allowed`, as a pointer.
fn unknown_key(
    map: &serde_json::Map<String, Value>,
    allowed: &[&str],
    path: &str,
) -> Option<String> {
    map.keys()
        .find(|k| !allowed.contains(&k.as_str()))
        .map(|k| child(path, k))
}

/// Where a stored composite body stops decoding as a [`CompositeDef`].
fn locate_def(body: &Value) -> String {
    let Value::Object(map) = body else {
        return String::new();
    };
    if let Some(p) = unknown_key(map, &["name", "schema_version", "body"], "") {
        return p;
    }
    if !map.get("name").is_some_and(Value::is_string) {
        return "/name".into();
    }
    if !map.get("schema_version").is_some_and(Value::is_i64) {
        return "/schema_version".into();
    }
    match map.get("body") {
        None => "/body".into(),
        Some(g) => locate_graph(g, "/body").unwrap_or_default(),
    }
}

/// Where a lowered workflow declaration stops decoding as a
/// [`WorkflowDefinition`].
pub(crate) fn locate_workflow(def: &Value) -> String {
    let Value::Object(map) = def else {
        return String::new();
    };
    let allowed = [
        "id",
        "name",
        "schema_version",
        "graph",
        "subscriptions",
        "hook_kinds",
        "board",
    ];
    if let Some(p) = unknown_key(map, &allowed, "") {
        return p;
    }
    for field in ["id", "name"] {
        if !map.get(field).is_some_and(Value::is_string) {
            return child("", field);
        }
    }
    if !map.get("schema_version").is_some_and(Value::is_i64) {
        return "/schema_version".into();
    }
    let graph = match map.get("graph") {
        None => return "/graph".into(),
        Some(g) => locate_graph(g, "/graph"),
    };
    graph
        .or_else(|| first_bad::<Subscription>(map.get("subscriptions"), "/subscriptions"))
        .or_else(|| first_bad::<HookKindDecl>(map.get("hook_kinds"), "/hook_kinds"))
        .or_else(|| {
            map.get("board").and_then(|board| {
                serde_json::from_value::<Option<crate::board_decl::BoardDeclaration>>(board.clone())
                    .err()
                    .map(|_| "/board".to_owned())
            })
        })
        .unwrap_or_default()
}

/// The first element of an optional array field that does not decode as `T`.
fn first_bad<T: for<'de> Deserialize<'de>>(v: Option<&Value>, path: &str) -> Option<String> {
    match v {
        None => None,
        Some(Value::Array(items)) => items
            .iter()
            .position(|i| T::deserialize(i).is_err())
            .map(|i| format!("{path}/{i}")),
        Some(_) => Some(path.to_string()),
    }
}

/// `None` when `v` decodes as a [`Graph`]; otherwise the failing pointer.
fn locate_graph(v: &Value, path: &str) -> Option<String> {
    if Graph::deserialize(v).is_ok() {
        return None;
    }
    let Value::Object(map) = v else {
        return Some(path.to_string());
    };
    if let Some(p) = unknown_key(map, &["nodes", "edges"], path) {
        return Some(p);
    }
    let Some(Value::Array(nodes)) = map.get("nodes") else {
        return Some(format!("{path}/nodes"));
    };
    for (i, n) in nodes.iter().enumerate() {
        if Node::deserialize(n).is_err() {
            return Some(locate_node(n, &format!("{path}/nodes/{i}")));
        }
    }
    first_bad::<Edge>(map.get("edges"), &format!("{path}/edges")).or(Some(path.to_string()))
}

/// The failing pointer inside one node that does not decode: into a nested
/// graph or arm when the fault is there, `/kind` when the tag is missing or
/// unknown, otherwise the node itself.
fn locate_node(n: &Value, path: &str) -> String {
    let Value::Object(map) = n else {
        return path.to_string();
    };
    let nested = match map.get("kind").and_then(Value::as_str) {
        Some("parallel" | "pipeline" | "loop") => map
            .get("body")
            .and_then(|b| locate_graph(b, &format!("{path}/body"))),
        Some("conditional") => locate_arms(map.get("arms"), path),
        Some("agent" | "agent_of_type") => None,
        _ => return format!("{path}/kind"),
    };
    nested.unwrap_or_else(|| path.to_string())
}

/// The failing pointer among a conditional's arms: inside an arm's body when
/// the fault is there, else the arm.
fn locate_arms(arms: Option<&Value>, path: &str) -> Option<String> {
    let Some(Value::Array(arms)) = arms else {
        return Some(format!("{path}/arms"));
    };
    arms.iter().enumerate().find_map(|(j, arm)| {
        if Arm::deserialize(arm).is_ok() {
            return None;
        }
        let at = format!("{path}/arms/{j}");
        arm.get("body")
            .and_then(|b| locate_graph(b, &format!("{at}/body")))
            .or(Some(at))
    })
}

/// Reads a required string field off a composite reference object.
fn str_field(
    map: &serde_json::Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<String, CompositeError> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| CompositeError::Malformed {
            path: path.to_string(),
            detail: format!("composite reference is missing string field {key:?}"),
        })
}

/// Every node id anywhere inside `g` (all nesting levels) — the body-local set a
/// selector must miss to count as a parameter. Collected recursively so a
/// selector into a nested sibling is wiring, never a spurious parameter.
fn collect_ids(g: &Graph, out: &mut BTreeSet<String>) {
    for n in &g.nodes {
        out.insert(n.id().to_string());
        match n {
            Node::Parallel { body, .. } | Node::Pipeline { body, .. } | Node::Loop { body, .. } => {
                collect_ids(body, out)
            }
            Node::Conditional { arms, .. } => {
                for a in arms {
                    collect_ids(&a.body, out);
                }
            }
            Node::Agent { .. } | Node::AgentOfType { .. } => {}
        }
    }
}

/// Rewrites one lowered node's parameter selectors to the reference site's
/// bindings. Substitution is WHOLE-selector: a parameter selector may not also
/// narrow a field, because merging the two sides would be exactly the silent
/// precedence the fail-loud rule forbids — narrow at the reference site instead.
fn bind_node(
    n: &mut Node,
    locals: &BTreeSet<String>,
    bound: &Inputs,
    reference: &str,
    composite: &str,
) -> Result<(), CompositeError> {
    if let Some(inputs) = n.inputs_mut() {
        for sel in inputs.values_mut() {
            if locals.contains(&sel.step) {
                continue;
            }
            if sel.field.is_some() {
                return Err(CompositeError::Malformed {
                    path: format!("{composite}/{}", sel.step),
                    detail: "a parameter selector must not narrow a field".into(),
                });
            }
            *sel = bound
                .get(&sel.step)
                .ok_or_else(|| CompositeError::UnboundParameter {
                    reference: reference.to_string(),
                    composite: composite.to_string(),
                    param: sel.step.clone(),
                })?
                .clone();
        }
    }
    match n {
        Node::Parallel { body, .. } | Node::Pipeline { body, .. } | Node::Loop { body, .. } => {
            for c in &mut body.nodes {
                bind_node(c, locals, bound, reference, composite)?;
            }
        }
        Node::Conditional { arms, .. } => {
            for a in arms {
                for c in &mut a.body.nodes {
                    bind_node(c, locals, bound, reference, composite)?;
                }
            }
        }
        Node::Agent { .. } | Node::AgentOfType { .. } => {}
    }
    Ok(())
}

/// xxHash64 over the canonical-JSON encoding of `v` (seed 0).
fn hash_canonical(v: &Value) -> u64 {
    xxh64(canonical_json(v).as_bytes(), 0)
}

/// Infallible `to_value` for this crate's own serializable types (a struct/enum
/// of strings, ints, maps, and vecs cannot fail to serialize).
fn to_value<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).expect("workflow types serialize infallibly")
}

/// Canonical JSON per the object-key-sort + minimal-whitespace core of RFC 8785
/// (JCS): object keys sorted lexicographically, arrays order-preserving, no
/// insignificant whitespace. Scalars reuse serde_json's shortest round-trip
/// encoding — sufficient for our string/small-int inputs (full JCS number
/// canonicalization is out of scope and documented as such).
pub fn canonical_json(v: &Value) -> String {
    let mut out = String::new();
    write_canonical(v, &mut out);
    out
}

/// Recursive canonical writer backing [`canonical_json`].
fn write_canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&scalar_json(&Value::String((*k).clone())));
                out.push(':');
                write_canonical(&map[k.as_str()], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar_json(scalar)),
    }
}

/// Encodes a JSON scalar (string/number/bool/null) — serde_json cannot fail on
/// these, so the `expect` is unreachable.
fn scalar_json(v: &Value) -> String {
    serde_json::to_string(v).expect("scalar JSON serialization is infallible")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn key(node_type: &str) -> PromptKey {
        PromptKey {
            group: "g".into(),
            node_type: node_type.into(),
            action: "act".into(),
        }
    }

    /// A minimal valid golden def used across serde/hash tests.
    fn golden() -> WorkflowDefinition {
        WorkflowDefinition {
            id: "wf".into(),
            name: "Golden".into(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            subscriptions: Vec::new(),
            hook_kinds: Vec::new(),
            board: None,
            graph: Graph {
                nodes: vec![
                    Node::Agent {
                        id: "a".into(),
                        agent_type: "enrichment".into(),
                        prompt: key("enrichment"),
                        inputs: Inputs::new(),
                        gate: None,
                        for_each: None,
                    },
                    Node::Loop {
                        id: "l".into(),
                        body: Graph {
                            nodes: vec![Node::Agent {
                                id: "j".into(),
                                agent_type: "judge".into(),
                                prompt: key("judge"),
                                inputs: BTreeMap::from([(
                                    "src".into(),
                                    Selector {
                                        step: "a".into(),
                                        field: Some("summary".into()),
                                    },
                                )]),
                                gate: None,
                                for_each: None,
                            }],
                            edges: vec![],
                        },
                        max_iterations: Some(3),
                    },
                ],
                edges: vec![Edge {
                    from: "a".into(),
                    to: "l".into(),
                }],
            },
        }
    }

    /// AC1: serde round-trip is byte-stable — re-serializing a parsed value
    /// reproduces the exact bytes.
    #[test]
    fn serde_roundtrip_byte_stable() {
        let def = golden();
        let bytes = serde_json::to_string(&def).expect("ser");
        let back: WorkflowDefinition = serde_json::from_str(&bytes).expect("de");
        let bytes2 = serde_json::to_string(&back).expect("ser2");
        assert_eq!(bytes, bytes2, "round-trip must be byte-identical");
        assert_eq!(def, back);
    }

    /// A declared-no-subscriptions def serializes the key away, so its
    /// content hash is unchanged; declaring one round-trips and MOVES the hash,
    /// because a subscription is part of what the run does.
    #[test]
    fn subscriptions_round_trip_and_move_the_hash() {
        let base = golden();
        assert!(
            !serde_json::to_string(&base)
                .expect("ser")
                .contains("subscriptions"),
            "an empty list must not reach the wire"
        );

        let mut with = base.clone();
        with.subscriptions = vec![Subscription {
            id: "s".into(),
            on: vec!["run_started".into()],
            activate: "h".into(),
        }];
        assert_ne!(base.content_hash(), with.content_hash());
        let back: WorkflowDefinition =
            serde_json::from_str(&serde_json::to_string(&with).expect("ser")).expect("de");
        assert_eq!(with, back);
        assert_eq!(with.content_hash(), back.content_hash());
    }

    /// AC5: canonical hashing is invariant to object-key order.
    #[test]
    fn input_hash_key_reorder_invariant() {
        let a = json!({ "x": 1, "y": 2 });
        let b = json!({ "y": 2, "x": 1 });
        let sdh = 42;
        assert_eq!(input_hash(&a, sdh), input_hash(&b, sdh));
    }

    /// AC5: a single changed field flips the hash.
    #[test]
    fn input_hash_single_field_change_differs() {
        let base = json!({ "x": 1, "y": 2 });
        let changed = json!({ "x": 1, "y": 3 });
        let sdh = 42;
        assert_ne!(input_hash(&base, sdh), input_hash(&changed, sdh));
        // step_def_hash also participates: same inputs, different def ⇒ new hash.
        assert_ne!(input_hash(&base, sdh), input_hash(&base, sdh + 1));
    }

    /// Content hash is stable across a serde round-trip and sensitive to edits.
    #[test]
    fn content_hash_stable_and_sensitive() {
        let def = golden();
        let h1 = def.content_hash();
        let back: WorkflowDefinition =
            serde_json::from_str(&serde_json::to_string(&def).unwrap()).unwrap();
        assert_eq!(h1, back.content_hash());
        let mut edited = def.clone();
        edited.name = "Edited".into();
        assert_ne!(h1, edited.content_hash());
    }

    /// A typo'd field on a wire struct is a LOUD deserialize error, never a
    /// silent default. Concretely: a mis-keyed `Arm.predicate` (→ `predicat`)
    /// must NOT deserialize as the default (`None` = else-arm silently taken).
    #[test]
    fn deny_unknown_fields_rejects_typoed_arm_field() {
        let bad = r#"{"predicat":"p","body":{"nodes":[],"edges":[]}}"#;
        let err = serde_json::from_str::<Arm>(bad).unwrap_err();
        assert!(
            err.to_string().contains("unknown field"),
            "typo'd field must be an unknown-field error, got: {err}"
        );
    }

    /// Unknown fields are rejected on the top-level def and on an internally
    /// tagged `Node` variant too (deny_unknown_fields spans the whole wire).
    #[test]
    fn deny_unknown_fields_rejects_extra_keys() {
        let bad_def = r#"{"id":"w","name":"n","schema_version":1,
            "graph":{"nodes":[],"edges":[]},"junk":1}"#;
        assert!(
            serde_json::from_str::<WorkflowDefinition>(bad_def)
                .unwrap_err()
                .to_string()
                .contains("unknown field")
        );
        let bad_node = r#"{"kind":"agent","id":"a","agent_type":"t",
            "prompt":{"group":"g","node_type":"t","action":"a"},"junk":1}"#;
        assert!(
            serde_json::from_str::<Node>(bad_node)
                .unwrap_err()
                .to_string()
                .contains("unknown field")
        );
    }

    /// An agent step that declares no prompt is a LOUD deserialize error, never a
    /// step spawned with no task; and the published schema requires it too, so an
    /// editor contracting against the schema refuses the same shape serde does.
    #[test]
    fn an_agent_without_a_prompt_key_is_refused_by_serde_and_by_the_schema() {
        let keyless = r#"{"kind":"agent","id":"a","agent_type":"t","inputs":{}}"#;
        let err = serde_json::from_str::<Node>(keyless).unwrap_err();
        assert!(
            err.to_string().contains("missing field `prompt`"),
            "got: {err}"
        );

        let schema = serde_json::to_value(definition_json_schema()).expect("schema→value");
        let agent = schema["$defs"]["Node"]["oneOf"]
            .as_array()
            .expect("Node oneOf")
            .iter()
            .find(|arm| arm["properties"]["kind"]["const"] == "agent")
            .expect("agent arm");
        let required: Vec<&str> = agent["required"]
            .as_array()
            .expect("agent required")
            .iter()
            .map(|v| v.as_str().expect("string"))
            .collect();
        assert!(required.contains(&"prompt"), "{required:?}");
    }

    /// deny_unknown_fields must NOT break round-trip of VALID defs (defaulted
    /// fields absent from the wire still parse).
    #[test]
    fn valid_def_still_roundtrips_under_deny() {
        let def = golden();
        let bytes = serde_json::to_string(&def).expect("ser");
        let back: WorkflowDefinition = serde_json::from_str(&bytes).expect("de");
        assert_eq!(def, back);
    }

    /// W9-D AC6: the hook seed is part of a conditional's cache identity — a seed
    /// change flips [`conditional_input_hash`] (else a re-seeded run would reuse a
    /// stale branch), while identical (inputs, def, seed) is stable.
    #[test]
    fn conditional_input_hash_folds_seed() {
        let inp = json!({ "x": 1 });
        let sdh = 99;
        let base = conditional_input_hash(&inp, sdh, 7);
        assert_eq!(
            base,
            conditional_input_hash(&inp, sdh, 7),
            "same seed stable"
        );
        assert_ne!(
            base,
            conditional_input_hash(&inp, sdh, 8),
            "seed change ⇒ miss"
        );
        // Distinct from the seed-free leaf hash (a conditional and a leaf with the
        // same inputs/def never alias).
        assert_ne!(base, input_hash(&inp, sdh));
    }

    /// A conditional definition with explicit `inputs` + inline-JS-predicate arms
    /// round-trips byte-stably (the v2 shape).
    #[test]
    fn conditional_v2_shape_roundtrips() {
        let def = WorkflowDefinition {
            id: "wf".into(),
            name: "c".into(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            subscriptions: Vec::new(),
            hook_kinds: Vec::new(),
            board: None,
            graph: Graph {
                nodes: vec![Node::Conditional {
                    id: "c".into(),
                    inputs: BTreeMap::from([(
                        "flag".into(),
                        Selector {
                            step: "up".into(),
                            field: Some("ok".into()),
                        },
                    )]),
                    arms: vec![
                        Arm {
                            predicate: Some("hylla.input.flag === true".into()),
                            hook_kind: None,
                            body: Graph {
                                nodes: vec![],
                                edges: vec![],
                            },
                        },
                        Arm {
                            predicate: None,
                            hook_kind: None,
                            body: Graph {
                                nodes: vec![],
                                edges: vec![],
                            },
                        },
                    ],
                }],
                edges: vec![],
            },
        };
        let bytes = serde_json::to_string(&def).expect("ser");
        let back: WorkflowDefinition = serde_json::from_str(&bytes).expect("de");
        assert_eq!(def, back);
        assert_eq!(bytes, serde_json::to_string(&back).unwrap());
    }

    /// A gate reads from its declared wire shape, and an ungated step emits no
    /// `gate` key, so its bytes and content hash are what they were before gates.
    #[test]
    fn gate_wire_shape_and_ungated_bytes() {
        let wire = r#"{"kind":"agent","id":"ask","agent_type":"t",
            "prompt":{"group":"g","node_type":"t","action":"a"},
            "gate":{"recipient":"dev","timeout_ms":5,"on_expiry":{"step":"fb"}}}"#;
        let node: Node = serde_json::from_str(wire).expect("gated node");
        assert_eq!(
            node.gate(),
            Some(&Gate {
                recipient: Some("dev".into()),
                timeout_ms: Some(5),
                on_expiry: Some(GateExpiry::Step("fb".into())),
            })
        );
        let fail: GateExpiry = serde_json::from_str(r#""fail""#).expect("fail");
        assert_eq!(fail, GateExpiry::Fail);

        let ungated = serde_json::to_string(&golden()).expect("ser");
        assert!(!ungated.contains("gate"), "{ungated}");
    }

    /// Canonical JSON sorts nested object keys and drops whitespace.
    #[test]
    fn canonical_json_sorts_and_minifies() {
        let v = json!({ "b": 1, "a": { "d": 2, "c": 3 } });
        assert_eq!(canonical_json(&v), r#"{"a":{"c":3,"d":2},"b":1}"#);
    }

    /// W1b-2 AC1: `#[serde(deny_unknown_fields)]` on the top-level def surfaces as
    /// `"additionalProperties": false` in the generated schema — the schema is a
    /// faithful mirror of the strict wire, so a doc-tool client rejects extra keys
    /// exactly as serde load does.
    #[test]
    fn schema_top_level_denies_additional_properties() {
        let schema = serde_json::to_value(definition_json_schema()).expect("schema→value");
        assert_eq!(
            schema["additionalProperties"],
            json!(false),
            "deny_unknown_fields must generate additionalProperties:false"
        );
    }

    /// W1b-2 AC2: the internally-tagged `Node` (`tag = "kind"`, snake_case) expands
    /// to a `oneOf` whose `kind` const on each subschema enumerates EXACTLY the
    /// six kinds — no drift from the serde variant set.
    #[test]
    fn schema_node_kind_enumerates_six_kinds() {
        let kinds = executable_node_kinds().expect("schema shape");
        let expected: BTreeSet<String> = [
            "agent",
            "agent_of_type",
            "parallel",
            "pipeline",
            "conditional",
            "loop",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        assert_eq!(kinds, expected, "Node kind consts must be exactly the six");
    }

    /// An `agent_of_type` step decodes from its wire shape, with `inputs` defaulted when
    /// absent, and re-serializes to the same bytes.
    #[test]
    fn an_agent_of_type_step_decodes_and_round_trips() {
        let wire = r#"{"kind":"agent_of_type","id":"build","agent_type":"builder",
            "task":{"group":"g","node_type":"builder","action":"build"}}"#;
        let node: Node = serde_json::from_str(wire).expect("agent_of_type node");
        assert_eq!(
            node,
            Node::AgentOfType {
                id: "build".into(),
                agent_type: "builder".into(),
                name: None,
                project: None,
                space: None,
                start_folder: None,
                task: PromptKey::new("g", "builder", "build"),
                inputs: Inputs::new(),
            }
        );
        assert_eq!(node.gate(), None);
        let bytes = serde_json::to_string(&node).expect("ser");
        let back: Node = serde_json::from_str(&bytes).expect("de");
        assert_eq!(back, node);
        assert_eq!(serde_json::to_string(&back).expect("ser2"), bytes);
    }

    #[test]
    fn typed_step_cache_identity_preserves_unnamed_keys_and_distinguishes_names() {
        let mut wire = serde_json::json!({
            "kind": "agent_of_type", "id": "build", "agent_type": "researcher",
            "task": {"group": "g", "node_type": "researcher", "action": "build"},
            "inputs": {}
        });
        let key = |wire: &Value| {
            serde_json::from_value::<Node>(wire.clone())
                .expect("typed step")
                .step_def_hash()
        };
        let unnamed = key(&wire);
        assert_eq!(unnamed, hash_canonical(&wire));
        wire["name"] = serde_json::json!("atlas");
        let atlas = key(&wire);
        wire["name"] = serde_json::json!("nova");
        assert_ne!(unnamed, atlas);
        assert_ne!(atlas, key(&wire));
    }

    /// An `agent_of_type` step has no gate and no fan-out: either key, or any other key
    /// it does not declare, is an unknown-field error, never a silently dropped field.
    #[test]
    fn an_agent_of_type_step_refuses_a_gate_a_fan_out_and_unknown_fields() {
        let base = r#""kind":"agent_of_type","id":"b","agent_type":"builder",
            "task":{"group":"g","node_type":"builder","action":"build"}"#;
        for extra in [
            r#""gate":{"recipient":"dev","timeout_ms":5,"on_expiry":"fail"}"#,
            r#""for_each":{"feed_tool":"f","context_tool":"c","bind":"node_id"}"#,
            r#""prompt":{"group":"g","node_type":"builder","action":"build"}"#,
            r#""junk":1"#,
        ] {
            let wire = format!("{{{base},{extra}}}");
            let err = serde_json::from_str::<Node>(&wire).unwrap_err();
            assert!(err.to_string().contains("unknown field"), "{extra}: {err}");
        }
    }

    /// Control: an existing `agent` step's wire shape still decodes to the same value,
    /// so adding the new kind changed no stored shape.
    #[test]
    fn an_existing_agent_step_decodes_unchanged() {
        let wire = r#"{"kind":"agent","id":"a","agent_type":"enrichment",
            "prompt":{"group":"g","node_type":"enrichment","action":"act"},"inputs":{}}"#;
        let node: Node = serde_json::from_str(wire).expect("agent node");
        assert_eq!(
            node,
            Node::Agent {
                id: "a".into(),
                agent_type: "enrichment".into(),
                prompt: key("enrichment"),
                inputs: Inputs::new(),
                gate: None,
                for_each: None,
            }
        );
    }

    /// A reader that does not know a kind refuses it LOUDLY, naming the unknown tag,
    /// rather than skipping the step or reading it as another kind.
    #[test]
    fn an_unknown_kind_is_refused_naming_the_variant() {
        let wire = r#"{"kind":"agent_of_some_later_kind","id":"x","agent_type":"builder"}"#;
        let err = serde_json::from_str::<Node>(wire).unwrap_err();
        assert!(
            err.to_string()
                .contains("unknown variant `agent_of_some_later_kind`"),
            "{err}"
        );
    }

    /// W1b-2 AC3: the top-level definition object requires `id/name/schema_version/
    /// graph` — the four always-emitted fields (none `#[serde(default)]`).
    #[test]
    fn schema_top_level_required_fields() {
        let schema = serde_json::to_value(definition_json_schema()).expect("schema→value");
        let required: Vec<&str> = schema["required"]
            .as_array()
            .expect("required array")
            .iter()
            .map(|v| v.as_str().expect("required entry string"))
            .collect();
        for f in ["id", "name", "schema_version", "graph"] {
            assert!(
                required.contains(&f),
                "top-level must require {f}: {required:?}"
            );
        }
    }

    /// W1b-2 AC4: the golden def's serde JSON is structurally consistent with the
    /// schema's required top-level props (presence check — no external validator
    /// dep pulled). Locks that the generated schema describes the SAME wire the
    /// serde types emit.
    #[test]
    fn golden_json_carries_schema_required_props() {
        let schema = serde_json::to_value(definition_json_schema()).expect("schema→value");
        let body = serde_json::to_value(golden()).expect("golden→value");
        let obj = body.as_object().expect("def is a JSON object");
        for f in schema["required"].as_array().expect("required array") {
            let key = f.as_str().expect("required entry string");
            assert!(
                obj.contains_key(key),
                "golden def missing required prop {key}"
            );
        }
    }
}
