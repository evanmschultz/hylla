//! Step selectors (lexical scoping) + `step_key` instance paths (tillsyn §2.1).
//!
//! A [`Selector`] names an upstream step (and optionally a field of its output)
//! that an input resolves from. Resolution is *lexical*: a node sees step ids in
//! its own scope and every enclosing scope, never in sibling/descendant bodies.
//!
//! A [`StepKey`] is the runtime instance path of a step: `/`-joined node ids,
//! with `[i]` appended for a parallel-map instance and `#n` for a loop iteration.
//! It keys the run-cache tuple `(run_id, step_key, input_hash)`.

use serde::{Deserialize, Serialize};

use crate::def::Graph;

/// A reference from a named input to an upstream step's output. `field == None`
/// means the whole step output; `Some(f)` narrows to one field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Selector {
    /// The referenced node id (must resolve in lexical scope).
    pub step: String,
    /// Optional output field of `step`.
    #[serde(default)]
    pub field: Option<String>,
}

/// True iff `step` names a node id visible in `scope`. `scope` is the lexical
/// chain outermost→innermost (each enclosing [`Graph`] plus the current one);
/// membership in any of them = resolvable, giving inner-sees-outer semantics.
pub fn resolves(step: &str, scope: &[&Graph]) -> bool {
    scope.iter().any(|g| g.nodes.iter().any(|n| n.id() == step))
}

/// One segment of a [`StepKey`]: a plain step, a parallel-map instance (`[i]`),
/// or a loop iteration (`#n`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepSeg {
    /// A plain node id → `id`.
    Step(String),
    /// A parallel-map instance → `id[i]`.
    MapInstance(String, usize),
    /// A loop iteration → `id#n`.
    LoopInstance(String, u32),
}

impl StepSeg {
    /// Renders this segment's token (id + optional `[i]`/`#n` suffix).
    fn token(&self) -> String {
        match self {
            StepSeg::Step(id) => id.clone(),
            StepSeg::MapInstance(id, i) => format!("{id}[{i}]"),
            StepSeg::LoopInstance(id, n) => format!("{id}#{n}"),
        }
    }
}

/// A `/`-joined instance path identifying one runtime step occurrence.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StepKey {
    segs: Vec<StepSeg>,
}

impl StepKey {
    /// An empty (root) key.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a segment, returning `self` for chaining.
    pub fn push(mut self, seg: StepSeg) -> Self {
        self.segs.push(seg);
        self
    }

    /// Renders the `/`-joined path (e.g. `outer/map[2]/inner`, `loop#1/body`).
    pub fn render(&self) -> String {
        self.segs
            .iter()
            .map(StepSeg::token)
            .collect::<Vec<_>>()
            .join("/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::def::{Edge, Node, PromptKey};

    fn graph(ids: &[&str]) -> Graph {
        Graph {
            nodes: ids
                .iter()
                .map(|id| Node::Agent {
                    id: (*id).into(),
                    agent_type: "enrichment".into(),
                    prompt: PromptKey::new("g", "enrichment", "summarize"),
                    inputs: Default::default(),
                    gate: None,
                    dispatch: crate::Dispatch::Once,
                })
                .collect(),
            edges: vec![Edge {
                from: "unused_from".into(),
                to: "unused_to".into(),
            }],
        }
    }

    #[test]
    fn step_key_renders_instance_path() {
        let key = StepKey::new()
            .push(StepSeg::LoopInstance("loop".into(), 1))
            .push(StepSeg::MapInstance("fanout".into(), 2))
            .push(StepSeg::Step("leaf".into()));
        assert_eq!(key.render(), "loop#1/fanout[2]/leaf");
    }

    #[test]
    fn selector_lexical_resolution() {
        let outer = graph(&["a", "b"]);
        let inner = graph(&["c"]);
        let scope = [&outer, &inner];
        // inner step sees its own + enclosing ids
        assert!(resolves("a", &scope));
        assert!(resolves("c", &scope));
        // an unknown id does not resolve
        assert!(!resolves("zzz", &scope));
        // outer-only scope cannot see inner ids (lexical, not global upward)
        assert!(!resolves("c", &[&outer]));
    }
}
