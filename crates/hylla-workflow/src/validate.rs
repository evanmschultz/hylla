//! Static, per-delta validator for a [`WorkflowDefinition`] (INV-212's
//! definition-shape carve-out, tillsyn §2.1).
//!
//! [`validate`] returns *all* violations as typed `{code, path, message}`
//! records (never a string-matched blob) so a FE/MCP editor can pin each error
//! to its location. Enforced classes: id-uniqueness, edge-endpoint resolution,
//! acyclicity *outside loop bodies*, selector resolution, mandatory
//! `max_iterations` on loops, nesting depth ≤ [`MAX_NESTING`], no blank
//! half in an agent step's prompt key, a bounded command step, and a selector on
//! a command step naming only a result field.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use crate::def::{COMMAND_RESULT_FIELDS, Edge, Gate, GateExpiry, Graph, Node, WorkflowDefinition};
use crate::engine::effective_edges;
use crate::selector::resolves;

/// Maximum graph-nesting depth (root = 1). Deeper bodies are rejected — keeps
/// step-key paths and the FE render bounded.
pub const MAX_NESTING: usize = 3;

/// The typed validation-failure classes. `snake_case` on the wire for FE/MCP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationCode {
    /// A node id is empty, contains a [`StepKey`](crate::selector::StepKey)
    /// meta-char (`/` `[` `]` `#`), or is padded with whitespace. Meta-chars
    /// collide with the `/`-joined, `[i]`, `#n` step-key encoding, so run-cache
    /// keys would alias; padding survives into a composed work-card key, which
    /// refuses mid-run naming a key the user never wrote. Rejected loudly here,
    /// where the editor can pin it to the step as spelled.
    InvalidId,
    /// Two nodes share an id (ids are unique across the whole definition).
    DuplicateId,
    /// An edge endpoint names no node in its own graph scope.
    EdgeEndpointUnresolved,
    /// A cycle exists outside a loop body (loop bodies are the only sanctioned
    /// place for back-edges; the loop construct supplies the iteration).
    /// Detected over the scope's EFFECTIVE edges ([`crate::engine`]'s
    /// `effective_edges`): inside a `pipeline` body the synthesized
    /// declaration-order chain is unioned in, so a declared back-edge that is
    /// acyclic on its own (e.g. `c->a` for `[a,b,c]`) but closes a cycle against
    /// the chain (`a->b->c->a`) is rejected statically instead of surfacing as a
    /// runtime `UnexecutableResidue`.
    Cycle,
    /// A selector references a step id not visible in lexical scope.
    SelectorUnresolved,
    /// A selector resolves lexically but no dependency PATH orders the
    /// referencing step after its source. Ordering = reachability over the
    /// scope's EFFECTIVE edges (declared UNION a `pipeline` body's synthesized
    /// declaration chain — [`crate::engine`]'s `effective_edges`), so:
    /// (a) a `pipeline` step reading ANY earlier sibling's output (immediate or
    /// transitive) is accepted — the chain already totally orders it; and
    /// (b) a transitively-ordered selector (`a->c->p`, `p` reading `a`) is
    /// accepted — a path, not only a direct edge, suffices. With no such path the
    /// steps run concurrently, so the input is a run-time timing race that
    /// surfaces (nondeterministically) as an infra `SelectorUnresolved` inside
    /// [`crate::engine::Engine::run`]. Rejected statically instead (HYLLA.md §3
    /// fail-loud): a validator-accepted def carries no selector-ordering race
    /// (see [`validate`] for the two staged classes that still fail LOUD at run
    /// time, both typed — never silent).
    SelectorMissingEdge,
    /// A selector references its OWN node id — a data-dependency self-cycle the
    /// edge-only [`has_cycle`] cannot see (the node resolves in its own scope).
    SelfReferentialSelector,
    /// A `loop` node omitted the mandatory `max_iterations`.
    LoopMissingMaxIterations,
    /// A `loop` set `max_iterations = 0` — a loop must run ≥1 iteration; 0 is a
    /// dead body, rejected rather than silently never-executing.
    LoopMaxIterationsZero,
    /// Graph nesting exceeded [`MAX_NESTING`].
    NestingTooDeep,
    /// A `conditional` node has no arms — nothing to select, so the node can
    /// never complete (W9-D AC2). Rejected rather than silently no-op.
    ConditionalNoArms,
    /// A `conditional` node's default arm (predicate == `null`) rule is violated:
    /// there must be EXACTLY ONE default arm and it MUST be the LAST arm (W9-D
    /// AC2). A missing default = a run with no matching arm dead-ends; a non-last
    /// or duplicate default = silently-unreachable arms after it. Fail-loud.
    ConditionalDefaultArm,
    /// An `agent` step's prompt key has a blank half. No registry row can carry
    /// a blank coordinate, so the step could only ever fail at render time;
    /// refused here where the editor can pin it to the step.
    PromptKeyBlank,
    /// An `agent` step's `for_each` leaves a tool or the bound argument blank:
    /// the fan-out would call, or pin, nothing.
    ForEachBlank,
    /// An `agent` step's `for_each.retry` declares more retries than an attempt
    /// count can hold: the first attempt plus `max_retries` overflows, so the
    /// declaration could only panic or silently wrap to zero attempts. No lower
    /// ceiling is compiled in; how many retries is the definition's to say.
    ForEachRetryOverflow,
    /// A `command` step names a blank saved command.
    CommandBlank,
    /// A `command` step declares no `timeout_ms`: a hung program would hold
    /// its run open with no bound.
    CommandTimeoutMissing,
    /// A `command` step declares `timeout_ms = 0`: it would time out before
    /// it started.
    CommandTimeoutZero,
    /// A `command` step's `retry` declares more retries than an attempt count
    /// can hold.
    CommandRetryOverflow,
    /// A selector on a `command` step narrows to a field its result does not
    /// carry, so it would read `null` at run time instead of the value meant.
    SelectorFieldNotCommandResult,
    /// A gate declares no (or a blank) `recipient` — nobody could answer it.
    GateRecipientMissing,
    /// A gate declares no `timeout_ms` — an unanswered gate would hold its run
    /// open with no bound.
    GateTimeoutMissing,
    /// A gate declares `timeout_ms = 0` — it would expire before anyone could
    /// be asked.
    GateTimeoutZero,
    /// A gate declares no `on_expiry` — what the timeout does is undeclared.
    GateOnExpiryMissing,
    /// `on_expiry` names a step that is not an agent step declared in the gated
    /// step's own scope.
    GateExpiryTargetUndeclared,
    /// `on_expiry` names a step that cannot be a dormant handler: the gated
    /// step itself, a gated step, a step with inputs, or a step an edge touches.
    GateExpiryTargetInvalid,
    /// A subscription declares a blank id, no event names, a blank event name,
    /// or repeats an id another subscription already uses.
    SubscriptionInvalid,
    /// A subscription's `activate` names a step that cannot be a dormant
    /// handler: not a root-graph agent step, or one that gates, declares inputs,
    /// or is touched by an edge.
    SubscriptionTargetInvalid,
    /// A declared board axis is absent or has no identities.
    BoardAxisInvalid,
    /// A board identity is blank, padded or repeated in its collection.
    BoardIdentityInvalid,
    /// A transition coordinate is absent or outside its declared axis.
    BoardEndpointInvalid,
    /// A board predicate lacks an expression or a boolean-only declared kind.
    BoardPredicateInvalid,
}

/// Why `id` is unusable as a node id, or `None`. Kept in one place so the reject
/// reasons stay co-located with the code they raise. Padding is refused here
/// because a step id is composed into a work-card key: refused downstream it
/// names a key the user never wrote, mid-run.
fn id_refusal(id: &str) -> Option<&'static str> {
    if id.is_empty() {
        Some("is empty")
    } else if id.contains(['/', '[', ']', '#']) {
        Some("contains a step-key meta-char (/ [ ] #)")
    } else if id.trim() != id {
        Some("has leading or trailing whitespace")
    } else {
        None
    }
}

/// One validation violation, addressable by `path`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ValidationError {
    /// The typed failure class.
    pub code: ValidationCode,
    /// A `/`-joined location within the definition (e.g. `graph/nodes/l/body`).
    pub path: String,
    /// Human-facing detail (never the sole discriminant — branch on `code`).
    pub message: String,
}

/// Validates `def`, collecting every violation. `Ok(())` = the def passes every
/// static class above (id/edge-endpoint/cycle/selector/loop-bound/nesting).
///
/// NOT an absolute "safe to run": ONE validator-accepted class still fails LOUD
/// (typed, never a silent skip) at run time — a `loop` body whose EFFECTIVE-edge
/// graph has a readiness-unseedable back-edge cycle → typed
/// [`UnexecutableResidue`](crate::engine::EngineError::UnexecutableResidue).
/// Back-edges are sanctioned INSIDE loop bodies (a cross-iteration affordance),
/// but the readiness scheduler has no cross-iteration semantics: a body with no
/// in-degree-0 seed deadlocks iteration 1, so the engine fails loud instead of
/// returning an empty scope as success (locked by
/// `engine::tests::loop_body_cycle_is_unexecutable_residue`).
///
/// A [`Conditional`](crate::def::Node::Conditional) node is now fully wired
/// (W9-D): its `inputs` get the same edge-backed selector validation as leaf
/// inputs, its arms are checked non-empty with exactly one final default, and the
/// engine evaluates the inline-JS predicates under the sandboxed hook runtime.
///
/// Every OTHER validator-accepted def is readiness-executable AND race-free.
///
/// # Errors
/// `Err(Vec<ValidationError>)` — one per detected violation, each typed.
pub fn validate(def: &WorkflowDefinition) -> Result<(), Vec<ValidationError>> {
    let mut errs = Vec::new();
    let mut ids = HashSet::new();
    let mut scope: Vec<&Graph> = Vec::new();
    // `owners[k]` = the container node id (in `scope[k-1]`) whose body is
    // `scope[k]`; `None` for the root. Kept in lockstep with `scope` so the
    // edge-backed-selector check can find the representative of a nested
    // referencing node at the scope where its source lives.
    let mut owners: Vec<Option<&str>> = Vec::new();
    // `seqs[k]` = whether `scope[k]` is a `pipeline` body (a total order). Kept
    // in lockstep with `scope` so cycle/selector checks consult the SAME
    // effective edges the engine schedules by (declared UNION the pipeline
    // chain), never declared-only.
    let mut seqs: Vec<bool> = Vec::new();
    walk(
        &def.graph,
        1,
        false,
        false,
        "graph",
        None,
        &mut scope,
        &mut owners,
        &mut seqs,
        &mut ids,
        &mut errs,
    );
    check_subscriptions(def, &mut errs);
    crate::board_decl::validate_board(def, &mut errs);
    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

/// Refuses a subscription whose identity/event list is unusable, or whose
/// `activate` target cannot serve as a dormant handler. The dormancy rule is the
/// gate-expiry one: a handler the scheduler must never reach on its own, so the
/// only thing that can start it is a matched event.
///
/// Event NAMES are not checked here — the declared vocabulary lives in
/// `settings.db`, not in the definition, so the engine resolves them against it
/// at run start and refuses an undeclared one there.
fn check_subscriptions(def: &WorkflowDefinition, errs: &mut Vec<ValidationError>) {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut targets: HashMap<&str, &str> = HashMap::new();
    for (i, sub) in def.subscriptions.iter().enumerate() {
        let path = format!("subscriptions/{i}");
        let mut refuse = |code, message: String| {
            errs.push(ValidationError {
                code,
                path: path.clone(),
                message,
            })
        };
        if sub.id.trim().is_empty() {
            refuse(
                ValidationCode::SubscriptionInvalid,
                "subscription declares a blank id".to_string(),
            );
        } else if !seen.insert(sub.id.as_str()) {
            refuse(
                ValidationCode::SubscriptionInvalid,
                format!("subscription id {:?} is declared twice", sub.id),
            );
        }
        // A handler is one step instance per run, so a second subscription on it
        // could never run it again: the declaration would promise an activation
        // the engine cannot deliver. One subscription lists every event instead.
        if let Some(first) = targets.insert(sub.activate.as_str(), sub.id.as_str()) {
            refuse(
                ValidationCode::SubscriptionTargetInvalid,
                format!(
                    "subscriptions {first:?} and {:?} both activate {:?}; declare one \
                     subscription listing every event",
                    sub.id, sub.activate
                ),
            );
        }
        if sub.on.is_empty() {
            refuse(
                ValidationCode::SubscriptionInvalid,
                format!("subscription {:?} names no event", sub.id),
            );
        }
        if sub.on.iter().any(|n| n.trim().is_empty()) {
            refuse(
                ValidationCode::SubscriptionInvalid,
                format!("subscription {:?} names a blank event", sub.id),
            );
        }
        let Some(node) = def.graph.nodes.iter().find(|n| n.id() == sub.activate) else {
            refuse(
                ValidationCode::SubscriptionTargetInvalid,
                format!(
                    "subscription {:?} activates {:?}, which is not declared in the root graph",
                    sub.id, sub.activate
                ),
            );
            continue;
        };
        let Node::Agent { gate, inputs, .. } = node else {
            refuse(
                ValidationCode::SubscriptionTargetInvalid,
                format!(
                    "subscription {:?} activates {:?}, which is not an agent step",
                    sub.id, sub.activate
                ),
            );
            continue;
        };
        let reason = if gate.is_some() {
            Some("it declares a gate")
        } else if !inputs.is_empty() {
            Some("it declares inputs")
        } else if def
            .graph
            .edges
            .iter()
            .any(|e| e.from == sub.activate || e.to == sub.activate)
        {
            Some("an edge touches it")
        } else {
            None
        };
        if let Some(reason) = reason {
            refuse(
                ValidationCode::SubscriptionTargetInvalid,
                format!(
                    "subscription {:?} activates {:?}, which cannot be a dormant handler: {reason}",
                    sub.id, sub.activate
                ),
            );
        }
    }
}

/// Recursively validates one graph scope. `in_loop_body` suppresses the cycle
/// check (loop bodies may back-edge); `sequential` marks a `pipeline` body (its
/// effective edges include the synthesized declaration chain); `scope` is the
/// lexical chain for selector resolution; `owners` is the parallel container-id
/// chain and `seqs` the parallel pipeline-body chain, both consulted by the
/// edge-backed selector check; `ids` accumulates global id-uniqueness.
// The recursion threads the lock-stepped accumulators + the scope/owner/seq
// chains; bundling them into a struct would only obscure the plain fold, so the
// arg count is deliberate.
#[allow(clippy::too_many_arguments)]
fn walk<'a>(
    g: &'a Graph,
    depth: usize,
    in_loop_body: bool,
    sequential: bool,
    path: &str,
    owner: Option<&'a str>,
    scope: &mut Vec<&'a Graph>,
    owners: &mut Vec<Option<&'a str>>,
    seqs: &mut Vec<bool>,
    ids: &mut HashSet<String>,
    errs: &mut Vec<ValidationError>,
) {
    if depth > MAX_NESTING {
        errs.push(ValidationError {
            code: ValidationCode::NestingTooDeep,
            path: path.to_string(),
            message: format!("nesting depth {depth} exceeds max {MAX_NESTING}"),
        });
        return;
    }
    scope.push(g);
    owners.push(owner);
    seqs.push(sequential);

    // Id validity + global id-uniqueness.
    for n in &g.nodes {
        if let Some(reason) = id_refusal(n.id()) {
            errs.push(ValidationError {
                code: ValidationCode::InvalidId,
                path: format!("{path}/nodes/{}", n.id()),
                message: format!("node id {:?} {reason}", n.id()),
            });
        }
        if !ids.insert(n.id().to_string()) {
            errs.push(ValidationError {
                code: ValidationCode::DuplicateId,
                path: format!("{path}/nodes/{}", n.id()),
                message: format!("duplicate node id {:?}", n.id()),
            });
        }
    }

    // Edge endpoints must name nodes in THIS scope (edges never cross scopes).
    let local: HashSet<&str> = g.nodes.iter().map(Node::id).collect();
    for e in &g.edges {
        for (end, which) in [(&e.from, "from"), (&e.to, "to")] {
            if !local.contains(end.as_str()) {
                errs.push(ValidationError {
                    code: ValidationCode::EdgeEndpointUnresolved,
                    path: format!("{path}/edges"),
                    message: format!("edge {which} {end:?} names no node in scope"),
                });
            }
        }
    }

    // Acyclicity over EFFECTIVE edges — everywhere except a loop body. A
    // pipeline body's synthesized chain participates, so a back-edge that only
    // closes a cycle against the chain is caught here, not at run time.
    let eff = effective_edges(g, sequential);
    if !in_loop_body && has_cycle(&g.nodes, &eff) {
        errs.push(ValidationError {
            code: ValidationCode::Cycle,
            path: format!("{path}/edges"),
            message: "cycle detected outside a loop body".to_string(),
        });
    }

    // Per-node: selectors, loop bound, recurse bodies.
    for n in &g.nodes {
        let npath = format!("{path}/nodes/{}", n.id());
        if let Some(inputs) = n.inputs() {
            for (name, sel) in inputs {
                // Self-reference resolves in scope (node sees itself) but is a
                // data-dependency self-cycle the edge-only check misses.
                if sel.step == n.id() {
                    errs.push(ValidationError {
                        code: ValidationCode::SelfReferentialSelector,
                        path: format!("{npath}/inputs/{name}"),
                        message: format!("selector step {:?} references its own node", sel.step),
                    });
                } else if !resolves(&sel.step, scope) {
                    errs.push(ValidationError {
                        code: ValidationCode::SelectorUnresolved,
                        path: format!("{npath}/inputs/{name}"),
                        message: format!("selector step {:?} does not resolve in scope", sel.step),
                    });
                } else if let Some(rep) =
                    missing_selector_edge(&sel.step, n.id(), scope, owners, seqs)
                {
                    errs.push(ValidationError {
                        code: ValidationCode::SelectorMissingEdge,
                        path: format!("{npath}/inputs/{name}"),
                        message: format!(
                            "selector step {:?} is not ordered before {:?} by any dependency \
                             path; the steps would run concurrently (a run-time timing race)",
                            sel.step, rep
                        ),
                    });
                } else if let Some(Node::Command { .. }) = find_in_scope(&sel.step, scope)
                    && let Some(field) = sel.field.as_deref()
                    && !COMMAND_RESULT_FIELDS.contains(&field)
                {
                    errs.push(ValidationError {
                        code: ValidationCode::SelectorFieldNotCommandResult,
                        path: format!("{npath}/inputs/{name}"),
                        message: format!(
                            "selector reads field {field:?} of command step {:?}, whose result \
                             carries only {}",
                            sel.step,
                            COMMAND_RESULT_FIELDS.join(", ")
                        ),
                    });
                }
            }
        }
        match n {
            Node::Command {
                command,
                timeout_ms,
                retry,
                ..
            } => {
                let mut refuse = |code, field: &str, message: String| {
                    errs.push(ValidationError {
                        code,
                        path: format!("{npath}/{field}"),
                        message,
                    })
                };
                if command.trim().is_empty() {
                    refuse(
                        ValidationCode::CommandBlank,
                        "command",
                        format!("command step {:?} names a blank saved command", n.id()),
                    );
                }
                match timeout_ms {
                    None => refuse(
                        ValidationCode::CommandTimeoutMissing,
                        "timeout_ms",
                        format!("command step {:?} declares no timeout_ms", n.id()),
                    ),
                    Some(0) => refuse(
                        ValidationCode::CommandTimeoutZero,
                        "timeout_ms",
                        format!(
                            "command step {:?} declares timeout_ms = 0; it must be ≥1",
                            n.id()
                        ),
                    ),
                    Some(_) => {}
                }
                if let Some(retry) = retry.filter(|r| r.max_attempts().is_none()) {
                    refuse(
                        ValidationCode::CommandRetryOverflow,
                        "retry/max_retries",
                        format!(
                            "command step {:?} declares max_retries {}; one attempt plus that \
                             many retries does not fit the attempt count (at most {})",
                            n.id(),
                            retry.max_retries,
                            u32::MAX - 1
                        ),
                    );
                }
            }
            Node::Agent {
                prompt,
                gate,
                for_each,
                ..
            } => {
                if let Some(gate) = gate {
                    check_gate(n.id(), gate, g, &npath, errs);
                }
                if let Some(field) = for_each.as_ref().and_then(|f| f.blank_field()) {
                    errs.push(ValidationError {
                        code: ValidationCode::ForEachBlank,
                        path: format!("{npath}/for_each/{field}"),
                        message: format!(
                            "agent step {:?} declares a blank for_each {field}",
                            n.id()
                        ),
                    });
                }
                if let Some(retry) = for_each
                    .as_ref()
                    .and_then(|f| f.retry)
                    .filter(|r| r.max_attempts().is_none())
                {
                    errs.push(ValidationError {
                        code: ValidationCode::ForEachRetryOverflow,
                        path: format!("{npath}/for_each/retry/max_retries"),
                        message: format!(
                            "agent step {:?} declares max_retries {}; one attempt plus that many \
                             retries does not fit the attempt count (at most {})",
                            n.id(),
                            retry.max_retries,
                            u32::MAX - 1
                        ),
                    });
                }
                for (half, value) in [
                    ("group", &prompt.group),
                    ("node_type", &prompt.node_type),
                    ("action", &prompt.action),
                ] {
                    if value.trim().is_empty() {
                        errs.push(ValidationError {
                            code: ValidationCode::PromptKeyBlank,
                            path: format!("{npath}/prompt/{half}"),
                            message: format!(
                                "agent step {:?} declares a blank prompt {half}",
                                n.id()
                            ),
                        });
                    }
                }
            }
            Node::Loop {
                body,
                max_iterations,
                ..
            } => {
                match max_iterations {
                    None => errs.push(ValidationError {
                        code: ValidationCode::LoopMissingMaxIterations,
                        path: npath.clone(),
                        message: "loop node missing mandatory max_iterations".to_string(),
                    }),
                    Some(0) => errs.push(ValidationError {
                        code: ValidationCode::LoopMaxIterationsZero,
                        path: npath.clone(),
                        message: "loop max_iterations must be ≥1, got 0".to_string(),
                    }),
                    Some(_) => {}
                }
                walk(
                    body,
                    depth + 1,
                    true,
                    false,
                    &format!("{npath}/body"),
                    Some(n.id()),
                    scope,
                    owners,
                    seqs,
                    ids,
                    errs,
                );
            }
            // A `pipeline` body is a total order (`sequential = true`); a
            // `parallel` body is not. Split the arms so each threads its own flag.
            Node::Parallel { body, .. } => {
                walk(
                    body,
                    depth + 1,
                    false,
                    false,
                    &format!("{npath}/body"),
                    Some(n.id()),
                    scope,
                    owners,
                    seqs,
                    ids,
                    errs,
                );
            }
            Node::Pipeline { body, .. } => {
                walk(
                    body,
                    depth + 1,
                    false,
                    true,
                    &format!("{npath}/body"),
                    Some(n.id()),
                    scope,
                    owners,
                    seqs,
                    ids,
                    errs,
                );
            }
            Node::Conditional { arms, .. } => {
                // AC2: non-empty arms.
                if arms.is_empty() {
                    errs.push(ValidationError {
                        code: ValidationCode::ConditionalNoArms,
                        path: npath.clone(),
                        message: "conditional node has no arms".to_string(),
                    });
                } else {
                    // AC2: EXACTLY ONE final default arm — the default (predicate
                    // == None) must be the LAST arm and unique. Any other layout
                    // (missing / non-last / duplicate) is rejected loud.
                    let defaults: Vec<usize> = arms
                        .iter()
                        .enumerate()
                        .filter(|(_, a)| a.predicate.is_none())
                        .map(|(i, _)| i)
                        .collect();
                    if defaults != vec![arms.len() - 1] {
                        errs.push(ValidationError {
                            code: ValidationCode::ConditionalDefaultArm,
                            path: npath.clone(),
                            message: format!(
                                "conditional must have exactly one default (predicate=null) arm \
                                 and it must be last; default arms at {defaults:?} of {} arms",
                                arms.len()
                            ),
                        });
                    }
                }
                for (i, arm) in arms.iter().enumerate() {
                    walk(
                        &arm.body,
                        depth + 1,
                        false,
                        false,
                        &format!("{npath}/arms/{i}/body"),
                        Some(n.id()),
                        scope,
                        owners,
                        seqs,
                        ids,
                        errs,
                    );
                }
            }
        }
    }

    scope.pop();
    owners.pop();
    seqs.pop();
}

/// Refuses a gate on step `gated` (declared in scope `g`) whose recipient,
/// timeout or expiry action is absent, or whose expiry target cannot serve as a
/// dormant handler. Each refusal names the step and the field.
fn check_gate(gated: &str, gate: &Gate, g: &Graph, npath: &str, errs: &mut Vec<ValidationError>) {
    let mut refuse = |code, field: &str, message: String| {
        errs.push(ValidationError {
            code,
            path: format!("{npath}/gate/{field}"),
            message,
        })
    };
    if gate
        .recipient
        .as_deref()
        .is_none_or(|r| r.trim().is_empty())
    {
        refuse(
            ValidationCode::GateRecipientMissing,
            "recipient",
            format!("gate on step {gated:?} declares no recipient"),
        );
    }
    match gate.timeout_ms {
        None => refuse(
            ValidationCode::GateTimeoutMissing,
            "timeout_ms",
            format!("gate on step {gated:?} declares no timeout_ms"),
        ),
        Some(0) => refuse(
            ValidationCode::GateTimeoutZero,
            "timeout_ms",
            format!("gate on step {gated:?} declares timeout_ms = 0; it must be ≥1"),
        ),
        Some(_) => {}
    }
    let target = match &gate.on_expiry {
        None => {
            refuse(
                ValidationCode::GateOnExpiryMissing,
                "on_expiry",
                format!("gate on step {gated:?} declares no on_expiry"),
            );
            return;
        }
        Some(GateExpiry::Fail) => return,
        Some(GateExpiry::Step(target)) => target,
    };
    let Some(node) = g.nodes.iter().find(|n| n.id() == target) else {
        refuse(
            ValidationCode::GateExpiryTargetUndeclared,
            "on_expiry",
            format!(
                "gate on step {gated:?} names on_expiry step {target:?}, which is not declared \
                 in its scope"
            ),
        );
        return;
    };
    let Node::Agent {
        gate: target_gate,
        inputs,
        ..
    } = node
    else {
        refuse(
            ValidationCode::GateExpiryTargetUndeclared,
            "on_expiry",
            format!(
                "gate on step {gated:?} names on_expiry step {target:?}, which is not an agent step"
            ),
        );
        return;
    };
    let reason = if target == gated {
        Some("it is the gated step itself")
    } else if target_gate.is_some() {
        Some("it declares a gate of its own")
    } else if !inputs.is_empty() {
        Some("it declares inputs")
    } else if g.edges.iter().any(|e| e.from == *target || e.to == *target) {
        Some("an edge touches it")
    } else {
        None
    };
    if let Some(reason) = reason {
        refuse(
            ValidationCode::GateExpiryTargetInvalid,
            "on_expiry",
            format!(
                "gate on step {gated:?} names on_expiry step {target:?}, which cannot be a \
                 dormant expiry handler: {reason}"
            ),
        );
    }
}

/// The node `step` names in lexical scope, innermost first — the same binding
/// selector resolution uses.
fn find_in_scope<'a>(step: &str, scope: &[&'a Graph]) -> Option<&'a Node> {
    scope
        .iter()
        .rev()
        .find_map(|g| g.nodes.iter().find(|n| n.id() == step))
}

/// Edge-backed-selector check. `step` (already known to resolve lexically) is
/// referenced by node `referencing_id` in the innermost scope. Returns
/// `Some(rep)` — the representative node id that must be ORDERED after `step` —
/// when NO dependency path orders the referencing step after its source at the
/// scope where `step` lives, i.e. the two could run concurrently.
///
/// The representative is `referencing_id` itself when `step` is a sibling in the
/// same scope; when `step` lives in an enclosing scope, it is the ancestor
/// CONTAINER (in that scope) whose body transitively holds the referencing node
/// (`owners[k+1]`) — ordering that container after `step` orders every nested
/// step after it too.
///
/// "Ordered" = reachability (a directed PATH, not only a direct edge) over
/// `scope[k]`'s EFFECTIVE edges (`seqs[k]` selects the pipeline chain). Path, not
/// edge: a pipeline totally orders every earlier→later pair via its chain, and a
/// transitively-ordered def (`a->c->p`) is genuinely race-free — both must be
/// accepted to match the engine's readiness scheduling.
fn missing_selector_edge<'a>(
    step: &str,
    referencing_id: &'a str,
    scope: &[&'a Graph],
    owners: &[Option<&'a str>],
    seqs: &[bool],
) -> Option<&'a str> {
    // Innermost scope holding `step` as a direct node (matches lexical binding).
    let k = scope
        .iter()
        .rposition(|g| g.nodes.iter().any(|n| n.id() == step))?;
    let last = scope.len() - 1;
    let rep: &'a str = if k == last {
        referencing_id
    } else {
        // `owners[k+1]` = the container in `scope[k]` on the path to the node.
        owners[k + 1]?
    };
    let eff = effective_edges(scope[k], seqs[k]);
    if reachable(&eff, step, rep) {
        None
    } else {
        Some(rep)
    }
}

/// True iff `to` is reachable from `from` over directed `edges` (BFS). A
/// dependency path guarantees `to`'s subtree is scheduled only after `from`
/// completes (in-degree readiness), so no race. `from == to` is never asked
/// here (self-reference is a separate typed reject).
fn reachable(edges: &[Edge], from: &str, to: &str) -> bool {
    let mut frontier = vec![from];
    let mut seen: HashSet<&str> = HashSet::from([from]);
    while let Some(cur) = frontier.pop() {
        for e in edges {
            if e.from == cur && seen.insert(e.to.as_str()) {
                if e.to == to {
                    return true;
                }
                frontier.push(e.to.as_str());
            }
        }
    }
    false
}

/// DFS cycle detection over `edges` restricted to `nodes` (three-color marking).
/// Callers pass EFFECTIVE edges so a pipeline body's synthesized chain is
/// included.
fn has_cycle(nodes: &[Node], edges: &[Edge]) -> bool {
    let ids: Vec<&str> = nodes.iter().map(Node::id).collect();
    let idx = |id: &str| ids.iter().position(|x| *x == id);
    // adjacency by node index (edges to unknown endpoints are ignored here —
    // those are separately reported as EdgeEndpointUnresolved).
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); ids.len()];
    for e in edges {
        if let (Some(f), Some(t)) = (idx(&e.from), idx(&e.to)) {
            adj[f].push(t);
        }
    }
    // 0 = white, 1 = grey (on stack), 2 = black (done).
    let mut color = vec![0u8; ids.len()];
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for start in 0..ids.len() {
        if color[start] != 0 {
            continue;
        }
        stack.push((start, 0));
        color[start] = 1;
        while let Some(&(node, edge_i)) = stack.last() {
            if edge_i < adj[node].len() {
                stack.last_mut().unwrap().1 += 1;
                let next = adj[node][edge_i];
                match color[next] {
                    1 => return true, // back-edge to a grey node = cycle
                    0 => {
                        color[next] = 1;
                        stack.push((next, 0));
                    }
                    _ => {}
                }
            } else {
                color[node] = 2;
                stack.pop();
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::def::{Arm, DEFINITION_SCHEMA_VERSION, Edge, Gate, GateExpiry, Inputs, PromptKey};
    use crate::selector::Selector;
    use std::collections::BTreeMap;

    fn agent(id: &str) -> Node {
        Node::Agent {
            id: id.into(),
            agent_type: "t".into(),
            prompt: PromptKey::new("g", "t", "act"),
            inputs: Inputs::new(),
            gate: None,
            for_each: None,
        }
    }

    fn gated(gate: Gate) -> Node {
        Node::Agent {
            id: "ask".into(),
            agent_type: "t".into(),
            prompt: PromptKey::new("g", "t", "act"),
            inputs: Inputs::new(),
            gate: Some(gate),
            for_each: None,
        }
    }

    fn full_gate(on_expiry: GateExpiry) -> Gate {
        Gate {
            recipient: Some("developer".into()),
            timeout_ms: Some(1000),
            on_expiry: Some(on_expiry),
        }
    }

    /// THE ORACLE (c): a gate missing its recipient, timeout or expiry action,
    /// or naming an expiry step that cannot run, is refused BY NAME — the code,
    /// the gated step and the field — and a fully declared gate is the control
    /// that passes.
    #[test]
    fn gate_refusals_name_the_step_and_the_missing_field() {
        let control = def(Graph {
            nodes: vec![
                gated(full_gate(GateExpiry::Step("fallback".into()))),
                agent("fallback"),
            ],
            edges: vec![],
        });
        assert_eq!(validate(&control), Ok(()));

        let cases = [
            (
                Gate {
                    recipient: None,
                    ..full_gate(GateExpiry::Fail)
                },
                vec![],
                ValidationCode::GateRecipientMissing,
                "recipient",
            ),
            (
                Gate {
                    recipient: Some("  ".into()),
                    ..full_gate(GateExpiry::Fail)
                },
                vec![],
                ValidationCode::GateRecipientMissing,
                "recipient",
            ),
            (
                Gate {
                    timeout_ms: None,
                    ..full_gate(GateExpiry::Fail)
                },
                vec![],
                ValidationCode::GateTimeoutMissing,
                "timeout_ms",
            ),
            (
                Gate {
                    timeout_ms: Some(0),
                    ..full_gate(GateExpiry::Fail)
                },
                vec![],
                ValidationCode::GateTimeoutZero,
                "timeout_ms",
            ),
            (
                Gate {
                    on_expiry: None,
                    ..full_gate(GateExpiry::Fail)
                },
                vec![],
                ValidationCode::GateOnExpiryMissing,
                "on_expiry",
            ),
            (
                full_gate(GateExpiry::Step("ghost".into())),
                vec![],
                ValidationCode::GateExpiryTargetUndeclared,
                "on_expiry",
            ),
            (
                full_gate(GateExpiry::Step("ask".into())),
                vec![],
                ValidationCode::GateExpiryTargetInvalid,
                "on_expiry",
            ),
            (
                full_gate(GateExpiry::Step("fallback".into())),
                vec![Edge {
                    from: "ask".into(),
                    to: "fallback".into(),
                }],
                ValidationCode::GateExpiryTargetInvalid,
                "on_expiry",
            ),
        ];
        for (gate, edges, code, field) in cases {
            let d = def(Graph {
                nodes: vec![gated(gate), agent("fallback")],
                edges,
            });
            let errs = validate(&d).unwrap_err();
            assert_eq!(codes(&errs), vec![code], "{field}: {errs:?}");
            assert_eq!(errs[0].path, format!("graph/nodes/ask/gate/{field}"));
            assert!(errs[0].message.contains("\"ask\""), "{}", errs[0].message);
        }
    }

    /// A dormant expiry handler inside a pipeline is not chained: the step
    /// declared after it still orders after the step before it.
    #[test]
    fn a_pipeline_does_not_chain_through_a_dormant_handler() {
        let body = Graph {
            nodes: vec![
                gated(full_gate(GateExpiry::Step("fallback".into()))),
                agent("fallback"),
                agent("after"),
            ],
            edges: vec![],
        };
        let eff = effective_edges(&body, true);
        assert!(eff.iter().any(|e| e.from == "ask" && e.to == "after"));
        assert!(
            eff.iter()
                .all(|e| e.from != "fallback" && e.to != "fallback")
        );
        let d = def(Graph {
            nodes: vec![Node::Pipeline {
                id: "p".into(),
                body,
            }],
            edges: vec![],
        });
        assert_eq!(validate(&d), Ok(()));
    }

    /// A blank prompt-key half is refused at the step, per half — and the same
    /// def with every half present is the control that passes.
    #[test]
    fn rejects_a_blank_prompt_key_half_naming_the_step() {
        let control = def(Graph {
            nodes: vec![agent("a")],
            edges: vec![],
        });
        assert!(validate(&control).is_ok());

        for (half, key) in [
            ("group", PromptKey::new(" ", "t", "act")),
            ("node_type", PromptKey::new("g", "", "act")),
            ("action", PromptKey::new("g", "t", "")),
        ] {
            let d = def(Graph {
                nodes: vec![Node::Agent {
                    id: "a".into(),
                    agent_type: "t".into(),
                    prompt: key,
                    inputs: Inputs::new(),
                    gate: None,
                    for_each: None,
                }],
                edges: vec![],
            });
            let errs = validate(&d).unwrap_err();
            assert_eq!(codes(&errs), vec![ValidationCode::PromptKeyBlank], "{half}");
            assert_eq!(errs[0].path, format!("graph/nodes/a/prompt/{half}"));
            assert!(errs[0].message.contains("\"a\""), "{}", errs[0].message);
        }
    }

    /// A blank `for_each` field is refused at the step, per field; the full
    /// declaration is the control that passes.
    #[test]
    fn rejects_a_blank_for_each_field_naming_the_step() {
        let full = crate::ForEach {
            feed_tool: "feed".into(),
            context_tool: "ctx".into(),
            bind: "item".into(),
            retry: None,
        };
        let with = |for_each: crate::ForEach| {
            def(Graph {
                nodes: vec![Node::Agent {
                    id: "a".into(),
                    agent_type: "t".into(),
                    prompt: PromptKey::new("g", "t", "act"),
                    inputs: Inputs::new(),
                    gate: None,
                    for_each: Some(Box::new(for_each)),
                }],
                edges: vec![],
            })
        };
        assert_eq!(validate(&with(full.clone())), Ok(()));

        for field in ["feed_tool", "context_tool", "bind"] {
            let mut blank = full.clone();
            match field {
                "feed_tool" => blank.feed_tool = " ".into(),
                "context_tool" => blank.context_tool = String::new(),
                _ => blank.bind = "\t".into(),
            }
            let errs = validate(&with(blank)).unwrap_err();
            assert_eq!(codes(&errs), vec![ValidationCode::ForEachBlank], "{field}");
            assert_eq!(errs[0].path, format!("graph/nodes/a/for_each/{field}"));
        }
    }

    /// A retry count whose attempt total overflows is refused at the step; the
    /// largest count that fits is the control that passes.
    #[test]
    fn rejects_a_retry_count_the_attempt_counter_cannot_hold() {
        let with = |max_retries: u32| {
            def(Graph {
                nodes: vec![Node::Agent {
                    id: "a".into(),
                    agent_type: "t".into(),
                    prompt: PromptKey::new("g", "t", "act"),
                    inputs: Inputs::new(),
                    gate: None,
                    for_each: Some(Box::new(crate::ForEach {
                        feed_tool: "feed".into(),
                        context_tool: "ctx".into(),
                        bind: "item".into(),
                        retry: Some(crate::ItemRetry {
                            max_retries,
                            on_exhausted: crate::ItemExhausted::FailStep,
                        }),
                    })),
                }],
                edges: vec![],
            })
        };
        assert_eq!(validate(&with(u32::MAX - 1)), Ok(()));

        let errs = validate(&with(u32::MAX)).unwrap_err();
        assert_eq!(codes(&errs), vec![ValidationCode::ForEachRetryOverflow]);
        assert_eq!(errs[0].path, "graph/nodes/a/for_each/retry/max_retries");
        assert!(errs[0].message.contains("\"a\""), "{}", errs[0].message);
    }

    fn command(id: &str, timeout_ms: Option<u64>, retry: Option<crate::ItemRetry>) -> Node {
        Node::Command {
            id: id.into(),
            command: "saved-check".into(),
            inputs: Inputs::new(),
            timeout_ms,
            retry,
        }
    }

    /// A conditional reading `field` off command step `cmd`, ordered after it.
    fn reads_command(field: &str) -> WorkflowDefinition {
        def(Graph {
            nodes: vec![
                command("cmd", Some(1000), None),
                Node::Conditional {
                    id: "branch".into(),
                    inputs: BTreeMap::from([(
                        "p".into(),
                        Selector {
                            step: "cmd".into(),
                            field: Some(field.into()),
                        },
                    )]),
                    arms: vec![Arm {
                        predicate: None,
                        hook_kind: None,
                        body: Graph {
                            nodes: vec![],
                            edges: vec![],
                        },
                    }],
                },
            ],
            edges: vec![Edge {
                from: "cmd".into(),
                to: "branch".into(),
            }],
        })
    }

    /// A selector on a command step naming a field the result does not carry is
    /// refused when the definition is checked, naming the step and the field;
    /// every result field is the control that passes.
    #[test]
    fn a_selector_typo_on_a_command_step_is_refused_by_name() {
        for field in crate::COMMAND_RESULT_FIELDS {
            assert_eq!(validate(&reads_command(field)), Ok(()), "{field}");
        }
        let errs = validate(&reads_command("pased")).unwrap_err();
        assert_eq!(
            codes(&errs),
            vec![ValidationCode::SelectorFieldNotCommandResult]
        );
        assert_eq!(errs[0].path, "graph/nodes/branch/inputs/p");
        assert!(errs[0].message.contains("\"cmd\""), "{}", errs[0].message);
        assert!(errs[0].message.contains("\"pased\""), "{}", errs[0].message);
    }

    /// A command step's timeout is mandatory and positive, its retry count must
    /// fit the attempt counter, and its saved-command id is not blank.
    #[test]
    fn command_step_fields_are_refused_by_name() {
        assert_eq!(
            validate(&def(Graph {
                nodes: vec![command("c", Some(1), None)],
                edges: vec![],
            })),
            Ok(())
        );
        let cases = [
            (
                command("c", None, None),
                ValidationCode::CommandTimeoutMissing,
                "timeout_ms",
            ),
            (
                command("c", Some(0), None),
                ValidationCode::CommandTimeoutZero,
                "timeout_ms",
            ),
            (
                command(
                    "c",
                    Some(1),
                    Some(crate::ItemRetry {
                        max_retries: u32::MAX,
                        on_exhausted: crate::ItemExhausted::Release,
                    }),
                ),
                ValidationCode::CommandRetryOverflow,
                "retry/max_retries",
            ),
            (
                Node::Command {
                    id: "c".into(),
                    command: "  ".into(),
                    inputs: Inputs::new(),
                    timeout_ms: Some(1),
                    retry: None,
                },
                ValidationCode::CommandBlank,
                "command",
            ),
        ];
        for (node, code, field) in cases {
            let errs = validate(&def(Graph {
                nodes: vec![node],
                edges: vec![],
            }))
            .unwrap_err();
            assert_eq!(codes(&errs), vec![code], "{field}");
            assert_eq!(errs[0].path, format!("graph/nodes/c/{field}"));
            assert!(errs[0].message.contains("\"c\""), "{}", errs[0].message);
        }
    }

    fn def(graph: Graph) -> WorkflowDefinition {
        WorkflowDefinition {
            id: "wf".into(),
            name: "n".into(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            graph,
            subscriptions: Vec::new(),
            hook_kinds: Vec::new(),
            board: None,
        }
    }

    fn codes(errs: &[ValidationError]) -> Vec<ValidationCode> {
        errs.iter().map(|e| e.code).collect()
    }

    #[test]
    fn valid_def_passes() {
        let d = def(Graph {
            nodes: vec![agent("a"), agent("b")],
            edges: vec![Edge {
                from: "a".into(),
                to: "b".into(),
            }],
        });
        assert!(validate(&d).is_ok());
    }

    #[test]
    fn rejects_duplicate_id() {
        let d = def(Graph {
            nodes: vec![agent("a"), agent("a")],
            edges: vec![],
        });
        let errs = validate(&d).unwrap_err();
        assert!(codes(&errs).contains(&ValidationCode::DuplicateId));
    }

    #[test]
    fn rejects_unresolved_edge_endpoint() {
        let d = def(Graph {
            nodes: vec![agent("a")],
            edges: vec![Edge {
                from: "a".into(),
                to: "ghost".into(),
            }],
        });
        let errs = validate(&d).unwrap_err();
        let e = errs
            .iter()
            .find(|e| e.code == ValidationCode::EdgeEndpointUnresolved)
            .expect("endpoint error");
        assert!(e.message.contains("ghost"));
    }

    #[test]
    fn rejects_cycle_outside_loop() {
        let d = def(Graph {
            nodes: vec![agent("a"), agent("b")],
            edges: vec![
                Edge {
                    from: "a".into(),
                    to: "b".into(),
                },
                Edge {
                    from: "b".into(),
                    to: "a".into(),
                },
            ],
        });
        let errs = validate(&d).unwrap_err();
        assert!(codes(&errs).contains(&ValidationCode::Cycle));
    }

    /// The SAME cyclic edges pass STATIC validation inside a loop body (back-edges
    /// are a sanctioned cross-iteration affordance — carve-out class 1 in
    /// [`validate`]'s docstring). This asserts static acceptance ONLY, NOT
    /// run-safety: a readiness-unseedable body fails LOUD as `UnexecutableResidue`
    /// at run time, locked by `engine::tests::loop_body_cycle_is_unexecutable_residue`.
    #[test]
    fn allows_cycle_inside_loop_body() {
        let d = def(Graph {
            nodes: vec![Node::Loop {
                id: "l".into(),
                body: Graph {
                    nodes: vec![agent("a"), agent("b")],
                    edges: vec![
                        Edge {
                            from: "a".into(),
                            to: "b".into(),
                        },
                        Edge {
                            from: "b".into(),
                            to: "a".into(),
                        },
                    ],
                },
                max_iterations: Some(5),
            }],
            edges: vec![],
        });
        assert!(validate(&d).is_ok(), "loop bodies may contain cycles");
    }

    #[test]
    fn rejects_unresolved_selector() {
        let d = def(Graph {
            nodes: vec![Node::Agent {
                id: "j".into(),
                agent_type: "judge".into(),
                prompt: PromptKey::new("g", "judge", "score"),
                inputs: BTreeMap::from([(
                    "src".into(),
                    Selector {
                        step: "missing".into(),
                        field: None,
                    },
                )]),
                gate: None,
                for_each: None,
            }],
            edges: vec![],
        });
        let errs = validate(&d).unwrap_err();
        assert!(codes(&errs).contains(&ValidationCode::SelectorUnresolved));
    }

    #[test]
    fn rejects_loop_without_max_iterations() {
        let d = def(Graph {
            nodes: vec![Node::Loop {
                id: "l".into(),
                body: Graph {
                    nodes: vec![agent("a")],
                    edges: vec![],
                },
                max_iterations: None,
            }],
            edges: vec![],
        });
        let errs = validate(&d).unwrap_err();
        assert!(codes(&errs).contains(&ValidationCode::LoopMissingMaxIterations));
    }

    #[test]
    fn rejects_nesting_beyond_limit() {
        // depth 4: root(1) > pipeline(2) > pipeline(3) > pipeline(4)
        let deepest = Graph {
            nodes: vec![agent("d")],
            edges: vec![],
        };
        let l3 = Graph {
            nodes: vec![Node::Pipeline {
                id: "p3".into(),
                body: deepest,
            }],
            edges: vec![],
        };
        let l2 = Graph {
            nodes: vec![Node::Pipeline {
                id: "p2".into(),
                body: l3,
            }],
            edges: vec![],
        };
        let d = def(Graph {
            nodes: vec![Node::Pipeline {
                id: "p1".into(),
                body: l2,
            }],
            edges: vec![],
        });
        let errs = validate(&d).unwrap_err();
        assert!(codes(&errs).contains(&ValidationCode::NestingTooDeep));
    }

    /// Each step-key meta-char (`/ [ ] #`) and an empty id are rejected as
    /// `InvalidId` — they would collide with the `/`-joined `[i]`/`#n` encoding.
    #[test]
    fn rejects_invalid_ids() {
        for bad in ["a/b", "a[0]", "a]b", "a#1", ""] {
            let d = def(Graph {
                nodes: vec![agent(bad)],
                edges: vec![],
            });
            let errs = validate(&d).unwrap_err();
            assert!(
                codes(&errs).contains(&ValidationCode::InvalidId),
                "id {bad:?} should be InvalidId"
            );
        }
    }

    /// A padded id is rejected where the user wrote it, and the message carries
    /// the step as spelled — the composed work-card key that refuses downstream
    /// names something the user never typed.
    #[test]
    fn rejects_padded_ids() {
        for bad in [" build ", "build ", " build", "build\t", "\nbuild"] {
            let d = def(Graph {
                nodes: vec![agent(bad)],
                edges: vec![],
            });
            let errs = validate(&d).unwrap_err();
            let spelled = format!("{bad:?}");
            assert!(
                errs.iter()
                    .any(|e| e.code == ValidationCode::InvalidId && e.message.contains(&spelled)),
                "id {bad:?} should be InvalidId naming the step: {errs:?}"
            );
        }
    }

    /// A plain alphanumeric/underscore id is NOT flagged invalid.
    #[test]
    fn accepts_plain_id() {
        let d = def(Graph {
            nodes: vec![agent("step_1")],
            edges: vec![],
        });
        assert!(validate(&d).is_ok());
    }

    /// A selector naming its own node = a data self-cycle → typed reject
    /// (invisible to the edge-only cycle check, which sees no edge).
    #[test]
    fn rejects_self_referential_selector() {
        let d = def(Graph {
            nodes: vec![Node::Agent {
                id: "j".into(),
                agent_type: "judge".into(),
                prompt: PromptKey::new("g", "judge", "score"),
                inputs: BTreeMap::from([(
                    "src".into(),
                    Selector {
                        step: "j".into(),
                        field: None,
                    },
                )]),
                gate: None,
                for_each: None,
            }],
            edges: vec![],
        });
        let errs = validate(&d).unwrap_err();
        assert!(codes(&errs).contains(&ValidationCode::SelfReferentialSelector));
        // and it is NOT mis-classified as unresolved (it resolves in scope)
        assert!(!codes(&errs).contains(&ValidationCode::SelectorUnresolved));
    }

    /// `max_iterations = 0` is rejected — a loop must run ≥1 iteration.
    #[test]
    fn rejects_zero_max_iterations() {
        let d = def(Graph {
            nodes: vec![Node::Loop {
                id: "l".into(),
                body: Graph {
                    nodes: vec![agent("a")],
                    edges: vec![],
                },
                max_iterations: Some(0),
            }],
            edges: vec![],
        });
        let errs = validate(&d).unwrap_err();
        assert!(codes(&errs).contains(&ValidationCode::LoopMaxIterationsZero));
        assert!(!codes(&errs).contains(&ValidationCode::LoopMissingMaxIterations));
    }

    /// `max_iterations = 1` (the minimum) passes.
    #[test]
    fn accepts_one_max_iteration() {
        let d = def(Graph {
            nodes: vec![Node::Loop {
                id: "l".into(),
                body: Graph {
                    nodes: vec![agent("a")],
                    edges: vec![],
                },
                max_iterations: Some(1),
            }],
            edges: vec![],
        });
        assert!(validate(&d).is_ok());
    }

    /// A selector that resolves lexically but is NOT backed by a dependency edge
    /// ordering the source before the referencing step is rejected statically:
    /// `a` (root) is read by `b` inside a sibling `parallel` with NO `a->p` edge,
    /// so at run time `p` runs concurrent with `a` and `b`'s input is a race.
    /// Must be `SelectorMissingEdge`, NOT `SelectorUnresolved` (it DOES resolve).
    #[test]
    fn rejects_edge_backed_selector_without_edge() {
        let d = def(Graph {
            nodes: vec![
                agent("a"),
                Node::Parallel {
                    id: "p".into(),
                    body: Graph {
                        nodes: vec![Node::Agent {
                            id: "b".into(),
                            agent_type: "judge".into(),
                            prompt: PromptKey::new("g", "judge", "score"),
                            inputs: BTreeMap::from([(
                                "src".into(),
                                Selector {
                                    step: "a".into(),
                                    field: Some("v".into()),
                                },
                            )]),
                            gate: None,
                            for_each: None,
                        }],
                        edges: vec![],
                    },
                },
            ],
            edges: vec![],
        });
        let errs = validate(&d).unwrap_err();
        assert!(
            codes(&errs).contains(&ValidationCode::SelectorMissingEdge),
            "unbacked cross-scope selector must be SelectorMissingEdge, got {:?}",
            codes(&errs)
        );
        assert!(
            !codes(&errs).contains(&ValidationCode::SelectorUnresolved),
            "it resolves lexically — never mis-classified as unresolved"
        );
    }

    /// The SAME def with the ordering edge `a->p` at the source's scope validates
    /// Ok: the container `p` (holding `b`) is ordered after `a`, so `b`'s input is
    /// race-free at run time.
    #[test]
    fn accepts_edge_backed_selector_with_edge() {
        let d = def(Graph {
            nodes: vec![
                agent("a"),
                Node::Parallel {
                    id: "p".into(),
                    body: Graph {
                        nodes: vec![Node::Agent {
                            id: "b".into(),
                            agent_type: "judge".into(),
                            prompt: PromptKey::new("g", "judge", "score"),
                            inputs: BTreeMap::from([(
                                "src".into(),
                                Selector {
                                    step: "a".into(),
                                    field: Some("v".into()),
                                },
                            )]),
                            gate: None,
                            for_each: None,
                        }],
                        edges: vec![],
                    },
                },
            ],
            edges: vec![Edge {
                from: "a".into(),
                to: "p".into(),
            }],
        });
        assert!(
            validate(&d).is_ok(),
            "edge-backed cross-scope selector is safe to run: {:?}",
            validate(&d)
        );
    }

    /// A same-scope selector must ALSO carry the backing edge: `[a, b reads a]`
    /// with no `a->b` edge races (both ready at once) → `SelectorMissingEdge`.
    #[test]
    fn rejects_same_scope_selector_without_edge() {
        let d = def(Graph {
            nodes: vec![
                agent("a"),
                Node::Agent {
                    id: "b".into(),
                    agent_type: "judge".into(),
                    prompt: PromptKey::new("g", "judge", "score"),
                    inputs: BTreeMap::from([(
                        "src".into(),
                        Selector {
                            step: "a".into(),
                            field: None,
                        },
                    )]),
                    gate: None,
                    for_each: None,
                },
            ],
            edges: vec![],
        });
        assert!(codes(&validate(&d).unwrap_err()).contains(&ValidationCode::SelectorMissingEdge));
    }

    /// Agent `id` reading `src <- from.field`. Small helper for pipeline tests.
    fn reads(id: &str, from: &str) -> Node {
        Node::Agent {
            id: id.into(),
            agent_type: "judge".into(),
            prompt: PromptKey::new("g", "judge", "score"),
            inputs: BTreeMap::from([(
                "src".into(),
                Selector {
                    step: from.into(),
                    field: Some("v".into()),
                },
            )]),
            gate: None,
            for_each: None,
        }
    }

    /// REGRESSION (falsifier P1): a `pipeline` step reading its IMMEDIATE
    /// predecessor's output with NO declared edge validates Ok — the engine's
    /// synthesized chain (`a->b`) orders it, so the def is race-free to run. A
    /// declared-edges-only validator wrongly reported `SelectorMissingEdge`.
    #[test]
    fn accepts_pipeline_immediate_predecessor_selector() {
        let d = def(Graph {
            nodes: vec![Node::Pipeline {
                id: "p".into(),
                body: Graph {
                    nodes: vec![agent("a"), reads("b", "a")],
                    edges: vec![],
                },
            }],
            edges: vec![],
        });
        assert!(
            validate(&d).is_ok(),
            "pipeline immediate-predecessor read is chain-ordered: {:?}",
            validate(&d)
        );
    }

    /// REGRESSION (MUST-FIX core): a `pipeline` step reading a NON-immediate
    /// (transitive) predecessor validates Ok — the chain `a->x->b` totally orders
    /// `b` after `a`. Reachability (path), not a direct edge, is the rule.
    #[test]
    fn accepts_pipeline_transitive_predecessor_selector() {
        let d = def(Graph {
            nodes: vec![Node::Pipeline {
                id: "p".into(),
                body: Graph {
                    nodes: vec![agent("a"), agent("x"), reads("b", "a")],
                    edges: vec![],
                },
            }],
            edges: vec![],
        });
        assert!(
            validate(&d).is_ok(),
            "pipeline transitive-predecessor read is chain-ordered: {:?}",
            validate(&d)
        );
    }

    /// Soundness: reachability does NOT over-accept. A `pipeline` step reading a
    /// LATER sibling (`a` reads `b`, but the chain runs `a->b`) is a forward
    /// reference — `b` is not yet done when `a` runs → `SelectorMissingEdge`.
    #[test]
    fn rejects_pipeline_forward_reference_selector() {
        let d = def(Graph {
            nodes: vec![Node::Pipeline {
                id: "p".into(),
                body: Graph {
                    nodes: vec![reads("a", "b"), agent("b")],
                    edges: vec![],
                },
            }],
            edges: vec![],
        });
        assert!(
            codes(&validate(&d).unwrap_err()).contains(&ValidationCode::SelectorMissingEdge),
            "forward reference across the pipeline chain must be rejected"
        );
    }

    /// REGRESSION (falsifier P3): a declared back-edge acyclic ON ITS OWN
    /// (`c->a`) but closing a cycle against the pipeline chain (`a->b->c->a`) is
    /// rejected STATICALLY as `Cycle` — pre-fix it validated Ok yet the engine
    /// deterministically failed with `UnexecutableResidue` at run time.
    #[test]
    fn rejects_pipeline_effective_cycle() {
        let d = def(Graph {
            nodes: vec![Node::Pipeline {
                id: "p".into(),
                body: Graph {
                    nodes: vec![agent("a"), agent("b"), agent("c")],
                    edges: vec![Edge {
                        from: "c".into(),
                        to: "a".into(),
                    }],
                },
            }],
            edges: vec![],
        });
        assert!(
            codes(&validate(&d).unwrap_err()).contains(&ValidationCode::Cycle),
            "pipeline chain + declared back-edge closes a cycle"
        );
    }

    /// REGRESSION (falsifier P4): a TRANSITIVELY-ordered cross-scope selector is
    /// accepted. `a->c->p` orders the container `p` (holding `b` reading `a`)
    /// strictly after `a`, so `b`'s input is race-free even with no direct `a->p`
    /// edge — reachability, not a direct edge.
    #[test]
    fn accepts_transitively_ordered_cross_scope_selector() {
        let d = def(Graph {
            nodes: vec![
                agent("a"),
                agent("c"),
                Node::Parallel {
                    id: "p".into(),
                    body: Graph {
                        nodes: vec![reads("b", "a")],
                        edges: vec![],
                    },
                },
            ],
            edges: vec![
                Edge {
                    from: "a".into(),
                    to: "c".into(),
                },
                Edge {
                    from: "c".into(),
                    to: "p".into(),
                },
            ],
        });
        assert!(
            validate(&d).is_ok(),
            "transitively-ordered cross-scope selector is race-free: {:?}",
            validate(&d)
        );
    }

    /// Nesting exactly at the limit (depth 3) is accepted.
    #[test]
    fn nesting_at_limit_ok() {
        let d = def(Graph {
            nodes: vec![Node::Conditional {
                id: "c".into(),
                inputs: Default::default(),
                arms: vec![Arm {
                    predicate: None,
                    hook_kind: None,
                    body: Graph {
                        nodes: vec![Node::Pipeline {
                            id: "p".into(),
                            body: Graph {
                                nodes: vec![agent("a")],
                                edges: vec![],
                            },
                        }],
                        edges: vec![],
                    },
                }],
            }],
            edges: vec![],
        });
        assert!(validate(&d).is_ok());
    }

    /// Helper: a conditional node with the given arms + inputs at the root.
    fn cond(inputs: crate::def::Inputs, arms: Vec<Arm>) -> WorkflowDefinition {
        def(Graph {
            nodes: vec![Node::Conditional {
                id: "c".into(),
                inputs,
                arms,
            }],
            edges: vec![],
        })
    }

    fn empty_body() -> Graph {
        Graph {
            nodes: vec![],
            edges: vec![],
        }
    }

    /// AC2: a conditional with zero arms is rejected [`ConditionalNoArms`].
    #[test]
    fn conditional_empty_arms_rejected() {
        let errs = validate(&cond(Default::default(), vec![])).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.code == ValidationCode::ConditionalNoArms)
        );
    }

    /// AC2: a conditional with NO default arm (all predicated) is rejected.
    #[test]
    fn conditional_missing_default_rejected() {
        let arms = vec![Arm {
            predicate: Some("true".into()),
            hook_kind: None,
            body: empty_body(),
        }];
        let errs = validate(&cond(Default::default(), arms)).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.code == ValidationCode::ConditionalDefaultArm)
        );
    }

    /// AC2: a default arm that is NOT last (dead arms follow it) is rejected.
    #[test]
    fn conditional_default_not_last_rejected() {
        let arms = vec![
            Arm {
                predicate: None,
                hook_kind: None,
                body: empty_body(),
            },
            Arm {
                predicate: Some("true".into()),
                hook_kind: None,
                body: empty_body(),
            },
        ];
        let errs = validate(&cond(Default::default(), arms)).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.code == ValidationCode::ConditionalDefaultArm)
        );
    }

    /// AC2: two default arms are rejected (exactly one required).
    #[test]
    fn conditional_two_defaults_rejected() {
        let arms = vec![
            Arm {
                predicate: None,
                hook_kind: None,
                body: empty_body(),
            },
            Arm {
                predicate: None,
                hook_kind: None,
                body: empty_body(),
            },
        ];
        let errs = validate(&cond(Default::default(), arms)).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.code == ValidationCode::ConditionalDefaultArm)
        );
    }

    /// AC2: a predicated arm followed by the final default is accepted.
    #[test]
    fn conditional_predicate_then_default_ok() {
        let arms = vec![
            Arm {
                predicate: Some("hylla.input.x === 1".into()),
                hook_kind: None,
                body: empty_body(),
            },
            Arm {
                predicate: None,
                hook_kind: None,
                body: empty_body(),
            },
        ];
        assert!(validate(&cond(Default::default(), arms)).is_ok());
    }

    /// AC2: a conditional selector referencing a step with NO ordering edge is
    /// rejected exactly like a leaf input (edge-backed selector validation is
    /// single-sourced through [`Node::inputs`]).
    #[test]
    fn conditional_selector_unordered_rejected() {
        // Two root siblings `up` and the conditional `c`, NO edge up→c → race.
        let d = def(Graph {
            nodes: vec![
                agent("up"),
                Node::Conditional {
                    id: "c".into(),
                    inputs: crate::def::Inputs::from([(
                        "flag".to_string(),
                        crate::selector::Selector {
                            step: "up".into(),
                            field: None,
                        },
                    )]),
                    arms: vec![Arm {
                        predicate: None,
                        hook_kind: None,
                        body: empty_body(),
                    }],
                },
            ],
            edges: vec![],
        });
        let errs = validate(&d).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.code == ValidationCode::SelectorMissingEdge),
            "conditional inputs must be edge-backed like leaf inputs: {errs:?}"
        );
    }

    /// AC2: with the ordering edge present, the same conditional selector passes.
    #[test]
    fn conditional_selector_ordered_ok() {
        let d = def(Graph {
            nodes: vec![
                agent("up"),
                Node::Conditional {
                    id: "c".into(),
                    inputs: crate::def::Inputs::from([(
                        "flag".to_string(),
                        crate::selector::Selector {
                            step: "up".into(),
                            field: None,
                        },
                    )]),
                    arms: vec![Arm {
                        predicate: None,
                        hook_kind: None,
                        body: empty_body(),
                    }],
                },
            ],
            edges: vec![Edge {
                from: "up".into(),
                to: "c".into(),
            }],
        });
        assert!(validate(&d).is_ok(), "{:?}", validate(&d));
    }

    /// A subscription whose handler the scheduler can already reach is refused:
    /// an edge-touched target would run on its own, so the activation could not
    /// be attributed to a matched event.
    #[test]
    fn rejects_a_subscription_target_the_scheduler_reaches() {
        let mut d = def(Graph {
            nodes: vec![agent("a"), agent("h")],
            edges: vec![Edge {
                from: "a".into(),
                to: "h".into(),
            }],
        });
        d.subscriptions = vec![crate::def::Subscription {
            id: "s".into(),
            on: vec!["run_started".into()],
            activate: "h".into(),
        }];
        let errs = validate(&d).expect_err("must refuse");
        assert_eq!(
            codes(&errs),
            vec![ValidationCode::SubscriptionTargetInvalid]
        );
    }

    /// An undeclared target, a blank id, a repeated id and an empty event list
    /// are each refused by their own code.
    #[test]
    fn rejects_unusable_subscriptions() {
        let mut d = def(Graph {
            nodes: vec![agent("a"), agent("h"), agent("h2")],
            edges: vec![],
        });
        d.subscriptions = vec![
            crate::def::Subscription {
                id: "dup".into(),
                on: vec!["run_started".into()],
                activate: "ghost".into(),
            },
            crate::def::Subscription {
                id: "dup".into(),
                on: vec![],
                activate: "h".into(),
            },
            crate::def::Subscription {
                id: " ".into(),
                on: vec!["run_started".into()],
                activate: "h2".into(),
            },
        ];
        let errs = validate(&d).expect_err("must refuse");
        assert_eq!(
            codes(&errs),
            vec![
                ValidationCode::SubscriptionTargetInvalid,
                ValidationCode::SubscriptionInvalid,
                ValidationCode::SubscriptionInvalid,
                ValidationCode::SubscriptionInvalid,
            ]
        );
    }

    /// Two subscriptions activating ONE handler are refused, naming both: the
    /// handler is one step instance per run and could not run for each.
    #[test]
    fn rejects_two_subscriptions_activating_one_handler() {
        let mut d = def(Graph {
            nodes: vec![agent("a"), agent("h")],
            edges: vec![],
        });
        let sub = |id: &str, on: &str| crate::def::Subscription {
            id: id.into(),
            on: vec![on.into()],
            activate: "h".into(),
        };
        d.subscriptions = vec![
            sub("on-start", "run_started"),
            sub("on-answer", "human_gate_resumed"),
        ];
        let errs = validate(&d).expect_err("must refuse");
        assert_eq!(
            codes(&errs),
            vec![ValidationCode::SubscriptionTargetInvalid]
        );
        let msg = &errs[0].message;
        assert!(
            msg.contains("on-start") && msg.contains("on-answer") && msg.contains("\"h\""),
            "{msg}"
        );
        assert_eq!(errs[0].path, "subscriptions/1");
    }

    /// A dormant, edge-free, input-free agent target passes.
    #[test]
    fn accepts_a_dormant_subscription_target() {
        let mut d = def(Graph {
            nodes: vec![agent("a"), agent("h")],
            edges: vec![],
        });
        d.subscriptions = vec![crate::def::Subscription {
            id: "s".into(),
            on: vec!["run_started".into()],
            activate: "h".into(),
        }];
        assert!(validate(&d).is_ok(), "{:?}", validate(&d));
    }
}
