//! Static, per-delta validator for a [`WorkflowDefinition`] (SPEC §14.2,
//! tillsyn §2.1).
//!
//! [`validate`] returns *all* violations as typed `{code, path, message}`
//! records (never a string-matched blob) so a FE/MCP editor can pin each error
//! to its location. Enforced classes: id-uniqueness, edge-endpoint resolution,
//! acyclicity *outside loop bodies*, selector resolution, mandatory
//! `max_iterations` on loops, and nesting depth ≤ [`MAX_NESTING`].

use std::collections::HashSet;

use serde::Serialize;

use crate::def::{Graph, Node, WorkflowDefinition};
use crate::selector::resolves;

/// Maximum graph-nesting depth (root = 1). Deeper bodies are rejected — keeps
/// step-key paths and the FE render bounded.
pub const MAX_NESTING: usize = 3;

/// The typed validation-failure classes. `snake_case` on the wire for FE/MCP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationCode {
    /// A node id is empty or contains a [`StepKey`](crate::selector::StepKey)
    /// meta-char (`/` `[` `]` `#`) — such ids collide with the `/`-joined,
    /// `[i]`, `#n` step-key encoding, so run-cache keys would alias. Rejected
    /// loudly rather than silently corrupting instance paths.
    InvalidId,
    /// Two nodes share an id (ids are unique across the whole definition).
    DuplicateId,
    /// An edge endpoint names no node in its own graph scope.
    EdgeEndpointUnresolved,
    /// A cycle exists outside a loop body (loop bodies are the only sanctioned
    /// place for back-edges; the loop construct supplies the iteration).
    Cycle,
    /// A selector references a step id not visible in lexical scope.
    SelectorUnresolved,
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
}

/// True iff `id` is unusable as a node id: empty, or containing a
/// [`StepKey`](crate::selector::StepKey) meta-char. Kept in one place so the
/// reject predicate and its rationale stay co-located with the codes.
fn invalid_id(id: &str) -> bool {
    id.is_empty() || id.contains(['/', '[', ']', '#'])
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

/// Validates `def`, collecting every violation. `Ok(())` = a def safe to run.
///
/// # Errors
/// `Err(Vec<ValidationError>)` — one per detected violation, each typed.
pub fn validate(def: &WorkflowDefinition) -> Result<(), Vec<ValidationError>> {
    let mut errs = Vec::new();
    let mut ids = HashSet::new();
    let mut scope: Vec<&Graph> = Vec::new();
    walk(
        &def.graph, 1, false, "graph", &mut scope, &mut ids, &mut errs,
    );
    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

/// Recursively validates one graph scope. `in_loop_body` suppresses the cycle
/// check (loop bodies may back-edge); `scope` is the lexical chain for selector
/// resolution; `ids` accumulates global id-uniqueness across the whole def.
fn walk<'a>(
    g: &'a Graph,
    depth: usize,
    in_loop_body: bool,
    path: &str,
    scope: &mut Vec<&'a Graph>,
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

    // Id validity + global id-uniqueness.
    for n in &g.nodes {
        if invalid_id(n.id()) {
            errs.push(ValidationError {
                code: ValidationCode::InvalidId,
                path: format!("{path}/nodes/{}", n.id()),
                message: format!(
                    "node id {:?} is empty or contains a step-key meta-char (/ [ ] #)",
                    n.id()
                ),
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

    // Acyclicity — everywhere except a loop body.
    if !in_loop_body && has_cycle(g) {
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
                }
            }
        }
        match n {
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
                    &format!("{npath}/body"),
                    scope,
                    ids,
                    errs,
                );
            }
            Node::Parallel { body, .. } | Node::Pipeline { body, .. } => {
                walk(
                    body,
                    depth + 1,
                    false,
                    &format!("{npath}/body"),
                    scope,
                    ids,
                    errs,
                );
            }
            Node::Conditional { arms, .. } => {
                for (i, arm) in arms.iter().enumerate() {
                    walk(
                        &arm.body,
                        depth + 1,
                        false,
                        &format!("{npath}/arms/{i}/body"),
                        scope,
                        ids,
                        errs,
                    );
                }
            }
            _ => {}
        }
    }

    scope.pop();
}

/// DFS cycle detection over a graph's own edges (three-color marking).
fn has_cycle(g: &Graph) -> bool {
    let ids: Vec<&str> = g.nodes.iter().map(Node::id).collect();
    let idx = |id: &str| ids.iter().position(|x| *x == id);
    // adjacency by node index (edges to unknown endpoints are ignored here —
    // those are separately reported as EdgeEndpointUnresolved).
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); ids.len()];
    for e in &g.edges {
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
    use crate::def::{Arm, DEFINITION_SCHEMA_VERSION, Edge, Inputs};
    use crate::selector::Selector;
    use std::collections::BTreeMap;

    fn agent(id: &str) -> Node {
        Node::Agent {
            id: id.into(),
            agent_type: "t".into(),
            inputs: Inputs::new(),
        }
    }

    fn def(graph: Graph) -> WorkflowDefinition {
        WorkflowDefinition {
            id: "wf".into(),
            name: "n".into(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            graph,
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

    /// The SAME cyclic edges are legal INSIDE a loop body.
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
            nodes: vec![Node::Judge {
                id: "j".into(),
                inputs: BTreeMap::from([(
                    "src".into(),
                    Selector {
                        step: "missing".into(),
                        field: None,
                    },
                )]),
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
            nodes: vec![Node::Judge {
                id: "j".into(),
                inputs: BTreeMap::from([(
                    "src".into(),
                    Selector {
                        step: "j".into(),
                        field: None,
                    },
                )]),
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

    /// Nesting exactly at the limit (depth 3) is accepted.
    #[test]
    fn nesting_at_limit_ok() {
        let d = def(Graph {
            nodes: vec![Node::Conditional {
                id: "c".into(),
                arms: vec![Arm {
                    predicate: None,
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
}
