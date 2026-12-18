//! Call coverage belongs to a graph snapshot, but its examples depend on the question.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use hylla_model::{ArtifactRef, Node, NodeId, Scope, Snapshot, SnapshotPredicate};
use hylla_storage::Storage;
use serde::{Deserialize, Serialize};

use crate::report::{CallHierarchyGap, ContentSplitReport, UnservedLanguage};
use crate::router::{Route, node_language, route};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct UnnamedCalls {
    language: String,
    kind: String,
    ids: Vec<NodeId>,
}

pub(super) fn unnamed(
    nodes: &[Node],
    ids: &[NodeId],
    splits: &ContentSplitReport,
) -> Vec<UnnamedCalls> {
    if ids.is_empty() {
        return Vec::new();
    }
    let mut missing: HashSet<_> = ids.iter().collect();
    for split in &splits.units {
        // A name on any piece covers the original declaration.
        let all_unnamed = split.pieces.iter().all(|id| missing.contains(id));
        for piece in split.pieces.iter().skip(usize::from(all_unnamed)) {
            missing.remove(piece);
        }
    }
    let mut groups = BTreeMap::new();
    for node in nodes.iter().filter(|n| missing.contains(&n.core.id)) {
        if let Some(language) = node_language(&node.core) {
            groups
                .entry((language, node.core.kind.as_str()))
                .or_insert_with(Vec::new)
                .push(node.core.id.clone());
        }
    }
    groups
        .into_iter()
        .map(|((language, kind), mut ids)| {
            ids.sort_unstable();
            UnnamedCalls {
                language: language.into(),
                kind: kind.into(),
                ids,
            }
        })
        .collect()
}

fn family(language: &str) -> &str {
    match language {
        "typescript" | "javascript" | "tsx" | "ts" | "js" | "mjs" => "script",
        other => other,
    }
}

/// A gap in the language of the requested declaration.
#[derive(Debug)]
pub enum CallsNotAnswered {
    /// No reliable counts exist for this question.
    Unknown(&'static str),
    /// Visible declarations without complete answers.
    Gaps {
        /// Named declarations, including those not shown.
        functions: usize,
        /// Unqueried declarations without names, excluding split tails.
        unnamed: usize,
        /// Node ids and reasons, with the queried declaration first.
        examples: Vec<(String, String)>,
    },
}

#[derive(Deserialize)]
pub(super) struct Coverage {
    call_hierarchy_gaps: Vec<CallHierarchyGap>,
    call_gap_kinds: BTreeMap<String, String>,
    unnamed_calls: Vec<UnnamedCalls>,
    unserved_languages: Vec<UnservedLanguage>,
}

impl Coverage {
    fn note(
        &self,
        language: &str,
        start: &NodeId,
        visible: impl Fn(&str, &str) -> bool,
    ) -> Option<CallsNotAnswered> {
        let wanted = family(language);
        if self
            .unserved_languages
            .iter()
            .any(|u| family(&u.language) == wanted)
        {
            return Some(CallsNotAnswered::Unknown(
                "No language server covered this language.",
            ));
        }
        let mut unnamed = 0;
        let mut examples = Vec::new();
        for group in &self.unnamed_calls {
            if family(&group.language) == wanted && visible(&group.kind, &group.language) {
                unnamed += group.ids.len();
                if group.ids.binary_search(start).is_ok() {
                    examples.push((start.to_string(), "No name to ask about.".into()));
                }
            }
        }
        let mut gaps = Vec::new();
        for gap in &self.call_hierarchy_gaps {
            let Some(Route::Bage(lang)) = gap.path.as_deref().and_then(|path| route(path.into()))
            else {
                return unknown();
            };
            let Some(kind) = self.call_gap_kinds.get(&gap.node_id) else {
                return unknown();
            };
            if family(lang.name()) == wanted && visible(kind, lang.name()) {
                gaps.push(gap);
            }
        }
        let functions = gaps.len();
        if functions == 0 && unnamed == 0 {
            return None;
        }
        gaps.sort_unstable_by_key(|gap| {
            (
                gap.node_id != start.as_str(),
                gap.reason.is_none(),
                gap.node_id.as_str(),
            )
        });
        examples.extend(
            gaps.into_iter()
                .take(10 - examples.len())
                .map(|gap| (gap.node_id.clone(), gap.location_and_reason().1.to_owned())),
        );
        Some(CallsNotAnswered::Gaps {
            functions,
            unnamed,
            examples,
        })
    }
}

fn unknown() -> Option<CallsNotAnswered> {
    Some(CallsNotAnswered::Unknown(
        "No usable call receipt for this snapshot.",
    ))
}

struct Entry {
    artifact: ArtifactRef,
    at: Snapshot,
    coverage: Arc<Coverage>,
}

/// Storage-local cache shared by all clones of a graph reader. Only finalized
/// committed snapshots are stable. Visibility is applied after every lookup.
pub struct CallCoverage {
    storage: Arc<dyn Storage>,
    entries: Mutex<VecDeque<Entry>>,
}

impl CallCoverage {
    /// Bind the cache to one storage so identical pins in different stores never alias.
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self {
            storage,
            entries: Mutex::default(),
        }
    }

    async fn load(&self, artifact: &ArtifactRef, at: Snapshot) -> Option<Arc<Coverage>> {
        if let Some(hit) = self
            .entries
            .lock()
            .ok()?
            .iter()
            .find(|e| e.artifact == *artifact && e.at == at)
        {
            return Some(hit.coverage.clone());
        }
        let checkpoint = self.storage.ingest_checkpoint(artifact).await.ok()??;
        let coverage = Arc::new(super::checkpoint_receipt::call_coverage(&checkpoint, at)?);
        // Large receipts remain readable without permanently growing the cache.
        if at.is_committed() && checkpoint.receipt_seed.len() <= 16 * 1024 * 1024 {
            let mut entries = self.entries.lock().ok()?;
            entries.retain(|e| e.artifact != *artifact || e.at != at);
            entries.truncate(3);
            entries.push_front(Entry {
                artifact: artifact.clone(),
                at,
                coverage: coverage.clone(),
            });
        }
        Some(coverage)
    }

    /// Return no note for a complete language. A missing receipt never costs the walk.
    pub async fn calls_not_answered(
        &self,
        artifact: &ArtifactRef,
        at: SnapshotPredicate,
        start: &NodeId,
        visible: impl Fn(&str, &str) -> bool,
    ) -> Option<CallsNotAnswered> {
        let SnapshotPredicate::At(at) = at else {
            return unknown();
        };
        let Some(coverage) = self.load(artifact, at).await else {
            return unknown();
        };
        let Ok(node) = self
            .storage
            .get_node_at(&Scope::Artifact(artifact.clone()), start, at)
            .await
        else {
            return unknown();
        };
        let language = node_language(&node.core)?;
        if !visible(node.core.kind.as_str(), language) {
            return None;
        }
        coverage.note(language, start, visible)
    }
}
