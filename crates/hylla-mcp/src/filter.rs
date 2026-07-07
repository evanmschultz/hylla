//! Scope-gate result filtering + graph-nav tunneling — the read half of
//! SPEC §1.1.16.
//!
//! §1.1.16: "graph-nav tunnels through filtered intermediate nodes
//! (transparent pass-through, graceful termination at dead-ends,
//! `traversal-error: filtered-cycle-detected` on filtered cycles)." A naive
//! filter that just drops disallowed nodes from a multi-hop walk would
//! either surface a confusing "no path" for a real path that merely crosses
//! a filtered node, or (worse) loop forever if a filtered subgraph forms a
//! cycle. This module is the shared primitive future read tools (U4.5's
//! `hylla_graph_nav`) apply on top of whatever traversal `hylla-search`
//! produces; it does not itself walk a graph — it filters an already-ordered
//! sequence of hop candidates.

use crate::error::McpError;
use crate::scope::ScopeBinding;

/// Anything a [`ScopeBinding`] can gate: a node or edge result carrying a
/// `kind` and an optional `language`.
///
/// A trait (rather than requiring callers to filter `hylla_model::Node`
/// directly) keeps this crate decoupled from exactly which result shape
/// `hylla-search`/`hylla-storage` return — both a `Node` and a lighter
/// search-hit DTO can implement it.
pub trait ScopedItem {
    /// A stable identifier, used only for cycle detection during tunneling
    /// — never displayed as the reason a hop was skipped.
    fn id(&self) -> &str;
    /// The structural kind gated by `ScopeBinding::kinds_allow/deny`.
    fn kind(&self) -> &str;
    /// The language gated by `ScopeBinding::language_allow/deny`, if the
    /// item carries one (non-code nodes may not).
    fn language(&self) -> Option<&str>;
    /// The id of the node whose outgoing edge produced this hop, or `None`
    /// for the traversal's start. [`tunnel_visible`] needs this to build the
    /// actual filtered-only subgraph a cycle must be detected in — a flat,
    /// level-interleaved BFS walk (multiple branches merged into one
    /// sequence) can revisit the same filtered id from two UNRELATED
    /// branches with a visible hop in between, which is not a cycle at all;
    /// only real parent/child structure can tell the two cases apart.
    fn parent_id(&self) -> Option<&str>;
}

/// True if `item` passes both the kind gate and (when present) the language
/// gate of `scope`.
pub fn is_visible<T: ScopedItem>(scope: &ScopeBinding, item: &T) -> bool {
    scope.allows_kind(item.kind())
        && item
            .language()
            .is_none_or(|lang| scope.allows_language(lang))
}

/// Filters `items` down to the ones `scope` permits, preserving order.
pub fn filter_visible<'a, T: ScopedItem>(
    scope: &ScopeBinding,
    items: impl IntoIterator<Item = &'a T>,
) -> Vec<&'a T> {
    items
        .into_iter()
        .filter(|item| is_visible(scope, *item))
        .collect()
}

/// Walks an already-ordered hop sequence (as produced by an upstream
/// traversal that has not applied scope yet), transparently skipping
/// filtered intermediate nodes and collecting the visible ones in order.
///
/// Detects a genuine cycle among filtered nodes by building the filtered
/// -only subgraph from each item's [`ScopedItem::parent_id`] (an edge
/// `parent -> item` is only added when BOTH ends are filtered — a hop
/// reached through, or reaching, a visible node can never be part of an
/// all-filtered cycle) and running a standard DFS over it — SPEC §1.1.16
/// requires a real such cycle to fail loudly as
/// [`McpError::FilteredCycleDetected`] rather than spin forever or silently
/// return whatever was collected so far.
///
/// A flat linear scan (clearing "seen" state on every visible hop) is
/// deliberately NOT used here: a level-by-level BFS walk merges every
/// branch of the frontier into one sequence, so an unrelated branch's
/// visible hop can sit between the two visits of a genuine filtered cycle
/// and would wrongly reset a linear scan's state, missing the cycle
/// entirely (see this module's own regression test reproducing that case).
pub fn tunnel_visible<'a, T: ScopedItem>(
    scope: &ScopeBinding,
    walk: impl IntoIterator<Item = &'a T>,
) -> Result<Vec<&'a T>, McpError> {
    let items: Vec<&'a T> = walk.into_iter().collect();

    // Visibility is a pure function of an item's own kind/language, so it's
    // safe to key by id even though the same id may recur across branches.
    let visible_by_id: std::collections::HashMap<&str, bool> = items
        .iter()
        .map(|item| (item.id(), is_visible(scope, *item)))
        .collect();

    let mut filtered_children: std::collections::HashMap<&str, Vec<&str>> =
        std::collections::HashMap::new();
    for item in &items {
        if visible_by_id[item.id()] {
            continue;
        }
        if let Some(parent) = item.parent_id()
            && visible_by_id.get(parent) == Some(&false)
        {
            filtered_children.entry(parent).or_default().push(item.id());
        }
    }

    if let Some(cycle_node) = find_filtered_cycle(&filtered_children) {
        return Err(McpError::FilteredCycleDetected {
            node_id: cycle_node.to_string(),
        });
    }

    Ok(items
        .into_iter()
        .filter(|item| visible_by_id[item.id()])
        .collect())
}

/// Standard recursive DFS cycle detection (white/gray/black via two
/// `HashSet`s) over the filtered-only subgraph `tunnel_visible` builds;
/// returns the id of a node found on a back edge (an ancestor still on the
/// current DFS path), or `None` if the subgraph is acyclic. Recursion depth
/// is bounded by the traversal's own `max_hops` cap (SPEC §1.1.22 — every
/// caller of [`tunnel_visible`] already enforces a real, explicit bound), so
/// this can never stack-overflow on a caller-controlled input.
fn find_filtered_cycle<'a>(
    children: &std::collections::HashMap<&'a str, Vec<&'a str>>,
) -> Option<&'a str> {
    fn visit<'a>(
        node: &'a str,
        children: &std::collections::HashMap<&'a str, Vec<&'a str>>,
        on_stack: &mut std::collections::HashSet<&'a str>,
        visited: &mut std::collections::HashSet<&'a str>,
    ) -> Option<&'a str> {
        if on_stack.contains(node) {
            return Some(node);
        }
        if !visited.insert(node) {
            return None;
        }
        on_stack.insert(node);
        if let Some(kids) = children.get(node) {
            for &kid in kids {
                if let Some(cycle) = visit(kid, children, on_stack, visited) {
                    return Some(cycle);
                }
            }
        }
        on_stack.remove(node);
        None
    }

    let mut nodes: Vec<&str> = children.keys().copied().collect();
    for kids in children.values() {
        nodes.extend(kids.iter().copied());
    }
    let mut visited = std::collections::HashSet::new();
    let mut on_stack = std::collections::HashSet::new();
    for node in nodes {
        if !visited.contains(node)
            && let Some(cycle) = visit(node, children, &mut on_stack, &mut visited)
        {
            return Some(cycle);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use pretty_assertions::assert_eq;

    use super::*;

    #[derive(Debug)]
    struct Hop {
        id: &'static str,
        kind: &'static str,
        language: Option<&'static str>,
        parent_id: Option<&'static str>,
    }

    impl ScopedItem for Hop {
        fn id(&self) -> &str {
            self.id
        }
        fn kind(&self) -> &str {
            self.kind
        }
        fn language(&self) -> Option<&str> {
            self.language
        }
        fn parent_id(&self) -> Option<&str> {
            self.parent_id
        }
    }

    fn code_scope() -> ScopeBinding {
        let mut scope = ScopeBinding::unrestricted();
        scope.kinds_allow = Some(HashSet::from([String::from("code.Function")]));
        scope
    }

    #[test]
    fn is_visible_honors_kind_gate() {
        let scope = code_scope();
        let visible = Hop {
            id: "a",
            kind: "code.Function",
            language: None,
            parent_id: None,
        };
        let hidden = Hop {
            id: "b",
            kind: "code.Class",
            language: None,
            parent_id: None,
        };
        assert!(is_visible(&scope, &visible));
        assert!(!is_visible(&scope, &hidden));
    }

    #[test]
    fn item_without_a_language_is_not_gated_by_language() {
        let mut scope = ScopeBinding::unrestricted();
        scope.language_deny = HashSet::from([String::from("rust")]);
        let item = Hop {
            id: "a",
            kind: "doc.Section",
            language: None,
            parent_id: None,
        };
        assert!(is_visible(&scope, &item));
    }

    #[test]
    fn filter_visible_preserves_order_and_drops_hidden_items() {
        let scope = code_scope();
        let items = vec![
            Hop {
                id: "a",
                kind: "code.Function",
                language: None,
                parent_id: None,
            },
            Hop {
                id: "b",
                kind: "code.Class",
                language: None,
                parent_id: Some("a"),
            },
            Hop {
                id: "c",
                kind: "code.Function",
                language: None,
                parent_id: Some("b"),
            },
        ];
        let visible = filter_visible(&scope, &items);
        assert_eq!(visible.iter().map(|h| h.id).collect::<Vec<_>>(), ["a", "c"]);
    }

    #[test]
    fn tunnel_visible_passes_through_a_single_filtered_intermediate_node() {
        let scope = code_scope();
        let walk = vec![
            Hop {
                id: "start",
                kind: "code.Function",
                language: None,
                parent_id: None,
            },
            Hop {
                id: "mid",
                kind: "code.Class",
                language: None,
                parent_id: Some("start"),
            },
            Hop {
                id: "end",
                kind: "code.Function",
                language: None,
                parent_id: Some("mid"),
            },
        ];
        let visible = tunnel_visible(&scope, &walk).unwrap();
        assert_eq!(
            visible.iter().map(|h| h.id).collect::<Vec<_>>(),
            ["start", "end"]
        );
    }

    #[test]
    fn tunnel_visible_terminates_gracefully_at_an_all_filtered_dead_end() {
        let scope = code_scope();
        let walk = vec![
            Hop {
                id: "start",
                kind: "code.Function",
                language: None,
                parent_id: None,
            },
            Hop {
                id: "dead_end",
                kind: "code.Class",
                language: None,
                parent_id: Some("start"),
            },
        ];
        let visible = tunnel_visible(&scope, &walk).unwrap();
        assert_eq!(visible.iter().map(|h| h.id).collect::<Vec<_>>(), ["start"]);
    }

    #[test]
    fn tunnel_visible_raises_filtered_cycle_detected_on_a_repeated_filtered_id() {
        let scope = code_scope();
        let walk = vec![
            Hop {
                id: "start",
                kind: "code.Function",
                language: None,
                parent_id: None,
            },
            Hop {
                id: "loop_a",
                kind: "code.Class",
                language: None,
                parent_id: Some("start"),
            },
            Hop {
                id: "loop_b",
                kind: "code.Class",
                language: None,
                parent_id: Some("loop_a"),
            },
            Hop {
                id: "loop_a",
                kind: "code.Class",
                language: None,
                parent_id: Some("loop_b"),
            },
        ];
        let err = tunnel_visible(&scope, &walk).unwrap_err();
        assert!(
            matches!(
                &err,
                McpError::FilteredCycleDetected { node_id }
                    if node_id == "loop_a" || node_id == "loop_b"
            ),
            "expected a filtered-cycle-detected error naming one of the cycle's own nodes, got {err:?}"
        );
    }

    /// Regression test for the exact interleaved-branch scenario QA's
    /// falsification twin reproduced: a level-by-level BFS walk merges an
    /// UNRELATED branch's visible hops (`y`, `z`) in between the two visits
    /// of a genuine filtered cycle (`loop_a` -> `loop_b` -> `loop_a`). A
    /// linear "seen since last visible" scan would wrongly clear its state
    /// on `y`/`z` and miss the cycle entirely; the parent-graph-based DFS
    /// this test exercises must not be fooled by unrelated branches sharing
    /// the flat walk order.
    #[test]
    fn tunnel_visible_detects_a_cycle_across_an_unrelated_interleaved_branch() {
        let scope = code_scope();
        let walk = vec![
            Hop {
                id: "start",
                kind: "code.Function",
                language: None,
                parent_id: None,
            },
            Hop {
                id: "x",
                kind: "code.Class",
                language: None,
                parent_id: Some("start"),
            },
            Hop {
                id: "y",
                kind: "code.Function",
                language: None,
                parent_id: Some("start"),
            },
            Hop {
                id: "loop_a",
                kind: "code.Class",
                language: None,
                parent_id: Some("x"),
            },
            Hop {
                id: "z",
                kind: "code.Function",
                language: None,
                parent_id: Some("y"),
            },
            Hop {
                id: "loop_b",
                kind: "code.Class",
                language: None,
                parent_id: Some("loop_a"),
            },
            Hop {
                id: "loop_a",
                kind: "code.Class",
                language: None,
                parent_id: Some("loop_b"),
            },
        ];
        let err = tunnel_visible(&scope, &walk).expect_err(
            "an all-filtered cycle interleaved with unrelated visible hops must still fail loudly",
        );
        assert!(
            matches!(
                &err,
                McpError::FilteredCycleDetected { node_id }
                    if node_id == "loop_a" || node_id == "loop_b"
            ),
            "expected a filtered-cycle-detected error naming one of the cycle's own nodes, got {err:?}"
        );
    }
}
