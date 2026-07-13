//! Declarative typed-DAG workflow definition (SPEC §14.2).
//!
//! The definition is the FE-renderable, serde-JSON skeleton persisted in
//! `settings.db` and statically validated ([`crate::validate`]) before a run.
//! It is a *nested* graph: container nodes (`parallel`/`pipeline`/`conditional`/
//! `loop`) carry a sub-[`Graph`] body, so nesting depth + loop-scoped cycles are
//! structural properties the validator can enforce.
//!
//! Byte-stability contract: `serde_json` is compiled with `preserve_order`, node
//! `inputs` are a [`BTreeMap`] (sorted keys), and every field is always emitted —
//! so `serialize(deserialize(bytes)) == bytes` for any value this crate produced.
//! Downstream (run-cache keys, def snapshots) depends on that stability, hence
//! the canonical-JSON hashing below is separate from wire serialization.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use xxhash_rust::xxh64::xxh64;

use crate::selector::Selector;

/// Definition-format schema version stamped into `settings.db` alongside the
/// envelope. Bumped when the DAG serde shape changes (distinct from a workflow's
/// own id/name identity).
pub const DEFINITION_SCHEMA_VERSION: i64 = 1;

/// Map of named step inputs → the [`Selector`] each resolves from. `BTreeMap`
/// (not `HashMap`) so serialization key order is deterministic — load-bearing
/// for byte-stable round-trips and canonical hashing.
pub type Inputs = BTreeMap<String, Selector>;

/// A complete workflow definition: identity + the root [`Graph`]. Persisted via
/// [`crate::WorkflowDefinition::persist`]; its [`Self::content_hash`] is frozen
/// at run start so mid-run edits cannot perturb an in-flight run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
}

/// One DAG scope: its `nodes` plus intra-scope `edges`. Edges connect node ids
/// *within the same graph only* (validator-enforced); nesting is expressed by a
/// node owning a child `Graph`, never by an edge crossing scopes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    /// Upstream node id.
    pub from: String,
    /// Downstream node id (runs after `from`).
    pub to: String,
}

/// A conditional arm: an optional predicate hook (name; wired by W3) guarding a
/// sub-[`Graph`] body. `predicate == None` = the default/else arm.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Arm {
    /// Name of the JS predicate hook gating this arm; `None` = default arm.
    #[serde(default)]
    pub predicate: Option<String>,
    /// The sub-graph executed when this arm is taken.
    pub body: Graph,
}

/// The seven node kinds (SPEC §14.2), internally tagged by `kind`. Leaf kinds
/// (`agent`/`judge`/`fusion`) carry `inputs` [`Selector`]s; container kinds carry
/// a nested [`Graph`] (or [`Arm`]s). `loop.max_iterations` is `Option` at the
/// serde layer *only* so the validator can reject its absence as a typed error
/// rather than serde silently defaulting an unbounded loop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Node {
    /// A typed agent step (resolved to a hylla-harness spawn by W5).
    Agent {
        /// Node id (unique across the whole definition).
        id: String,
        /// Typed agent kind (e.g. `enrichment`, `concept_map`, a workflow role).
        agent_type: String,
        /// Named inputs resolved from upstream steps.
        #[serde(default)]
        inputs: Inputs,
    },
    /// A judge step (panel scoring; naive-fusion reducer, W7).
    Judge {
        /// Node id.
        id: String,
        /// Named inputs resolved from upstream steps.
        #[serde(default)]
        inputs: Inputs,
    },
    /// A fusion step (compose panel candidates; W7).
    Fusion {
        /// Node id.
        id: String,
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
        /// Candidate arms, evaluated in order.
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

impl Node {
    /// The node's id (present on every variant).
    pub fn id(&self) -> &str {
        match self {
            Node::Agent { id, .. }
            | Node::Judge { id, .. }
            | Node::Fusion { id, .. }
            | Node::Parallel { id, .. }
            | Node::Pipeline { id, .. }
            | Node::Conditional { id, .. }
            | Node::Loop { id, .. } => id,
        }
    }

    /// This node's `inputs` selector map, or `None` for container kinds.
    pub fn inputs(&self) -> Option<&Inputs> {
        match self {
            Node::Agent { inputs, .. }
            | Node::Judge { inputs, .. }
            | Node::Fusion { inputs, .. } => Some(inputs),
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

    /// A minimal valid golden def used across serde/hash tests.
    fn golden() -> WorkflowDefinition {
        WorkflowDefinition {
            id: "wf".into(),
            name: "Golden".into(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            graph: Graph {
                nodes: vec![
                    Node::Agent {
                        id: "a".into(),
                        agent_type: "enrichment".into(),
                        inputs: Inputs::new(),
                    },
                    Node::Loop {
                        id: "l".into(),
                        body: Graph {
                            nodes: vec![Node::Judge {
                                id: "j".into(),
                                inputs: BTreeMap::from([(
                                    "src".into(),
                                    Selector {
                                        step: "a".into(),
                                        field: Some("summary".into()),
                                    },
                                )]),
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
        let bad_node = r#"{"kind":"agent","id":"a","agent_type":"t","junk":1}"#;
        assert!(
            serde_json::from_str::<Node>(bad_node)
                .unwrap_err()
                .to_string()
                .contains("unknown field")
        );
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

    /// Canonical JSON sorts nested object keys and drops whitespace.
    #[test]
    fn canonical_json_sorts_and_minifies() {
        let v = json!({ "b": 1, "a": { "d": 2, "c": 3 } });
        assert_eq!(canonical_json(&v), r#"{"a":{"c":3,"d":2},"b":1}"#);
    }
}
