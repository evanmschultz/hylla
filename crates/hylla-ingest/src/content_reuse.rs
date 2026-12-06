//! A written node whose embedding input is the one its base row was embedded
//! from keeps that row's content vector: the provider is not asked again.
//!
//! A node gets a new row though its own text is the same when its file is
//! restated or a summary it holds is owed. Its content vector follows its own
//! bytes, so it is copied, not made again. The input is the node's span, or its
//! direct content, with no prefix; a row's span is known by its kind, name,
//! direct content and the span's `region_hash`. The base's vector is taken
//! only when its window starts with the base row's, so it was made for exactly
//! that row, and only at the declared width.

use std::collections::HashMap;

use hylla_llm::EmbedOutcome;
use hylla_model::{Node, NodeId};
use hylla_storage::OpenVector;

use crate::embedding::EmbeddingLowerError;

/// Whether `node`'s content embedding input is the one `prior`'s open row
/// was embedded from.
///
/// The span's key is bage's normalized region hash, the same key that decides
/// "changed by its own text", so a CR/LF or trailing-space-only edit keeps its vector.
pub(crate) fn same_content_input(prior: &Node, node: &Node) -> bool {
    prior.version.is_open()
        && prior.core.kind == node.core.kind
        && prior.core.name == node.core.name
        && prior.core.content == node.core.content
        && match (&prior.core.locator, &node.core.locator) {
            (None, None) => true,
            (Some(before), Some(now)) => before.region_hash == now.region_hash,
            _ => false,
        }
}

/// The ids of the inputs, `inputs`, whose node in `nodes` has the input of
/// its base row in `previous`: the only ids the store is asked about.
pub(crate) fn candidates<'a>(
    inputs: impl IntoIterator<Item = &'a NodeId>,
    nodes: &[Node],
    previous: &HashMap<NodeId, Node>,
) -> Vec<NodeId> {
    let by_id: HashMap<&NodeId, &Node> = nodes.iter().map(|n| (&n.core.id, n)).collect();
    inputs
        .into_iter()
        .filter(|id| {
            by_id
                .get(id)
                .zip(previous.get(*id))
                .is_some_and(|(node, prior)| same_content_input(prior, node))
        })
        .cloned()
        .collect()
}

/// The base vectors that still hold, by id: each made for the very base row
/// in `previous` (its window starts with that row's) and `dimension` wide.
/// A stored vector that cannot be read is not reused, so its node is
/// embedded fresh; a warning names it.
pub(crate) fn reusable(
    vectors: Vec<OpenVector>,
    previous: &HashMap<NodeId, Node>,
    dimension: usize,
) -> HashMap<NodeId, Vec<f32>> {
    vectors
        .into_iter()
        .filter_map(|vector| {
            let Some(embedding) = vector.embedding else {
                tracing::warn!(
                    node_id = %vector.node_id,
                    "the base content vector cannot be read; the node is embedded again"
                );
                return None;
            };
            (embedding.len() == dimension
                && previous
                    .get(&vector.node_id)
                    .is_some_and(|prior| prior.version.snapshot_start == vector.snapshot_start))
            .then_some((vector.node_id, embedding))
        })
        .collect()
}

/// One outcome per input id of `inputs`, in order: a reused vector where
/// `reused` holds one, otherwise the next of `fresh`, which answers exactly
/// the other inputs in order.
///
/// # Errors
/// [`EmbeddingLowerError::OutcomeCountMismatch`] when `fresh` does not
/// answer exactly the inputs `reused` leaves: `expected` counts those
/// inputs, `actual` the fresh outcomes.
pub(crate) fn merge<'a>(
    inputs: impl IntoIterator<Item = &'a NodeId>,
    mut reused: HashMap<NodeId, Vec<f32>>,
    fresh: Vec<EmbedOutcome>,
) -> Result<Vec<EmbedOutcome>, EmbeddingLowerError> {
    let actual = fresh.len();
    let mut fresh = fresh.into_iter();
    let mut expected = 0;
    let mut merged = Vec::new();
    for id in inputs {
        match reused.remove(id) {
            Some(vector) => merged.push(EmbedOutcome::Embedded(vector)),
            None => {
                expected += 1;
                if let Some(outcome) = fresh.next() {
                    merged.push(outcome);
                }
            }
        }
    }
    if expected != actual {
        return Err(EmbeddingLowerError::OutcomeCountMismatch { expected, actual });
    }
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_model::{
        ArtifactRef, HashHex, Locator, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
    };

    use super::*;

    fn id(name: &str) -> NodeId {
        let artifact = ArtifactRef::new("example/content-reuse", "main").expect("artifact");
        NodeIdBuilder::new(&artifact).segment(name).build()
    }

    fn at(n: i64) -> Snapshot {
        Snapshot::committed(n).expect("committed")
    }

    /// A span at `start` in a file whose hashes are `file`, holding `region`.
    fn span(start: u64, region: &str, file: &str) -> Locator {
        Locator {
            file_path: Utf8PathBuf::from("src/lib.rs"),
            start_byte: start,
            end_byte: start + 10,
            start_line: 1,
            start_col: 0,
            end_line: 2,
            end_col: 1,
            region_hash: HashHex::parse(region).expect("hex"),
            file_raw_hash: HashHex::parse(file).expect("hex"),
            file_norm_hash: HashHex::parse(file).expect("hex"),
        }
    }

    fn node(
        name: &str,
        kind: &str,
        content: Option<&str>,
        locator: Option<Locator>,
        start: i64,
    ) -> Node {
        let artifact = ArtifactRef::new("example/content-reuse", "main").expect("artifact");
        Node {
            core: NodeCore {
                id: id("f"),
                scope: Scope::Artifact(artifact),
                kind: kind.into(),
                name: name.into(),
                content: content.map(str::to_owned),
                locator,
                ..NodeCore::default()
            },
            version: SnapshotWindow::open(at(start)),
            enrichment: None,
            position: None,
        }
    }

    const REGION: &str = "ef46db3751d8e999";
    const OTHER_REGION: &str = "5215e13b207d6d8c";
    const FILE: &str = "ea797be75ac87c05";
    const OTHER_FILE: &str = "eff696b098387009";

    /// Only a node whose span, or direct text, is its base row's open one is
    /// asked about; its file's hashes and its offsets do not matter.
    #[test]
    fn only_a_node_with_its_base_rows_input_is_a_candidate() {
        let located = |region: &str, file: &str, start: u64| {
            node(
                "f",
                "code.Function",
                None,
                Some(span(start, region, file)),
                1,
            )
        };
        let base = located(REGION, FILE, 0);
        let closed = Node {
            version: SnapshotWindow::open(at(1)).close(at(2)).expect("close"),
            ..base.clone()
        };
        let direct = |text: &str| node("f", "doc.Section", Some(text), None, 1);
        let cases: [(&str, Option<Node>, Node, bool); 9] = [
            (
                "same span, file and offsets moved",
                Some(base.clone()),
                located(REGION, OTHER_FILE, 40),
                true,
            ),
            (
                "its text changed",
                Some(base.clone()),
                located(OTHER_REGION, OTHER_FILE, 0),
                false,
            ),
            ("a new node", None, located(REGION, FILE, 0), false),
            (
                "its base row is closed",
                Some(closed),
                located(REGION, FILE, 0),
                false,
            ),
            (
                "its kind changed",
                Some(base.clone()),
                node("f", "code.Method", None, Some(span(0, REGION, FILE)), 1),
                false,
            ),
            (
                "its name changed",
                Some(base.clone()),
                node("g", "code.Function", None, Some(span(0, REGION, FILE)), 1),
                false,
            ),
            (
                "same direct text",
                Some(direct("text")),
                direct("text"),
                true,
            ),
            (
                "direct text changed",
                Some(direct("text")),
                direct("other"),
                false,
            ),
            (
                "a span that became direct text",
                Some(base.clone()),
                node("f", "code.Function", None, None, 1),
                false,
            ),
        ];
        for (case, prior, now, want) in cases {
            let previous: HashMap<NodeId, Node> = prior
                .into_iter()
                .map(|prior| (prior.core.id.clone(), prior))
                .collect();
            let asked = candidates([&id("f")], std::slice::from_ref(&now), &previous);
            assert_eq!(asked == vec![id("f")], want, "{case}");
        }
    }

    /// A base vector is reused only when it was made for the very base row, is
    /// as wide as the declaration and can be read.
    #[test]
    fn a_base_vector_is_reused_only_for_its_own_row_at_the_declared_width() {
        let previous: HashMap<NodeId, Node> =
            [(id("f"), node("f", "code.Function", Some("x"), None, 3))]
                .into_iter()
                .collect();
        let cases: [(&str, NodeId, i64, Option<usize>, bool); 5] = [
            ("made for the base row", id("f"), 3, Some(4), true),
            ("made for an older row", id("f"), 1, Some(4), false),
            ("another width", id("f"), 3, Some(5), false),
            ("no base row", id("g"), 3, Some(4), false),
            ("its stored bytes cannot be read", id("f"), 3, None, false),
        ];
        for (case, node_id, start, width, want) in cases {
            let kept = reusable(
                vec![OpenVector {
                    node_id: node_id.clone(),
                    snapshot_start: at(start),
                    embedding: width.map(|width| vec![0.5; width]),
                }],
                &previous,
                4,
            );
            assert_eq!(kept.contains_key(&node_id), want, "{case}");
        }
    }

    /// Fresh outcomes that do not answer exactly the inputs not reused are a
    /// typed error, never a panic in the core.
    #[test]
    fn fresh_outcomes_that_do_not_line_up_are_an_error() {
        let ids = [id("a"), id("b")];
        let one = || EmbedOutcome::Embedded(vec![1.0]);
        let cases: [(&str, Vec<EmbedOutcome>, usize); 2] = [
            ("one too few", vec![one()], 1),
            ("one too many", vec![one(), one(), one()], 3),
        ];
        for (case, fresh, actual) in cases {
            assert_eq!(
                merge(&ids, HashMap::new(), fresh),
                Err(EmbeddingLowerError::OutcomeCountMismatch {
                    expected: 2,
                    actual
                }),
                "{case}"
            );
        }
    }

    /// Reused vectors take their own slots; the provider's outcomes fill the
    /// rest in order.
    #[test]
    fn reused_and_fresh_outcomes_keep_the_input_order() {
        let ids = [id("a"), id("b"), id("c")];
        let reused: HashMap<NodeId, Vec<f32>> = [(id("b"), vec![2.0])].into_iter().collect();
        let merged = merge(
            &ids,
            reused,
            vec![
                EmbedOutcome::Embedded(vec![1.0]),
                EmbedOutcome::Embedded(vec![3.0]),
            ],
        )
        .expect("the fresh outcomes line up");
        assert_eq!(
            merged,
            vec![
                EmbedOutcome::Embedded(vec![1.0]),
                EmbedOutcome::Embedded(vec![2.0]),
                EmbedOutcome::Embedded(vec![3.0]),
            ]
        );
    }
}
