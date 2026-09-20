//! The containers ABOVE the file, built as each language declares them, and
//! the artifact node above those (DL-348 item 2).
//!
//! A file is where bytes sit; a package is what the language groups them into,
//! so a container's members are the file's language units rather than its
//! files. The grouping is a DECLARATION the user edits (`unit_language_rules`,
//! seeded from `hylla-settings`), never a rule compiled here: a language that
//! declares none forms no container and its units hang from the artifact, which
//! is an honest gap rather than another language's rule borrowed.
//!
//! Kinds carry the [`CONTAINER_KIND_PREFIX`] rather than `code.`: the class of a
//! node Hylla's own builder mints is fixed beside the builder, while the
//! declaration supplies only its LABEL — the language's own word for the
//! grouping. A `code.` prefix would send it to a per-language parser-kind
//! lookup no parser declaration can answer.

use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ContainerScope, Edge, LanguageContainer, Node, NodeCore, NodeId, NodeIdBuilder,
    Scope, Snapshot, SnapshotWindow,
};

use crate::builder::code::{BuildOutput, contains_edge};
use crate::router::{self, Route};

/// Kind prefix of every node this module mints. Distinct from `code.` so the
/// eligibility and embedding paths classify it by the builder that minted it,
/// never by a parser declaration that cannot speak for it.
pub const CONTAINER_KIND_PREFIX: &str = "container.";

/// The artifact's own node: the top of every containment chain, and the highest
/// dependency level by construction.
pub const ARTIFACT_KIND: &str = "container.artifact";

/// Per-language declarations of the container above the file, keyed by the
/// parser language ingest routed a file to. A language absent here declares
/// none.
pub type LanguageContainers = BTreeMap<String, LanguageContainer>;

/// What one file contributes to the containers above it: the language it was
/// parsed as and the members a container would hold.
struct FileMembers<'a> {
    language: &'a str,
    directory: Utf8PathBuf,
    file_id: &'a NodeId,
    members: Vec<&'a NodeId>,
}

/// Builds the declared container above each file plus the artifact node.
///
/// `members` are the file's own top-level pieces that carry a span — its
/// language declarations. Interstitial runs are excluded: they are bytes
/// between declarations, held by the file that reproduces from them, and a
/// package is not made of whitespace.
///
/// Returns the containers, the artifact node, their `contains` edges, and the
/// languages whose files were ingested under no declared container, so the run
/// report can name the gap rather than let it pass silently.
pub fn build_containers(
    artifact: &ArtifactRef,
    version: Snapshot,
    nodes: &[Node],
    edges: &[Edge],
    declared: &LanguageContainers,
) -> (BuildOutput, Vec<String>) {
    let scope = Scope::Artifact(artifact.clone());
    let mut out = BuildOutput::default();

    let artifact_id = NodeIdBuilder::new(artifact).build();
    out.nodes.push(container_node(
        &artifact_id,
        &scope,
        ARTIFACT_KIND,
        artifact.artifact_id.as_str(),
        version,
    ));

    let files = file_members(nodes, edges);

    // (directory, container kind) -> the members every file in it contributes.
    let mut grouped: BTreeMap<(Utf8PathBuf, &str), Vec<&NodeId>> = BTreeMap::new();
    let mut undeclared: BTreeMap<&str, ()> = BTreeMap::new();
    let mut ungrouped_files: Vec<&NodeId> = Vec::new();
    for file in &files {
        match declared.get(file.language) {
            Some(rule) => {
                let key = match rule.scope {
                    ContainerScope::Directory => (file.directory.clone(), rule.kind.as_str()),
                };
                grouped
                    .entry(key)
                    .or_default()
                    .extend(file.members.iter().copied());
            }
            None => {
                undeclared.insert(file.language, ());
                ungrouped_files.push(file.file_id);
            }
        }
    }

    for ((directory, kind), members) in grouped {
        let id = container_id(artifact, &directory, kind);
        out.nodes.push(container_node(
            &id,
            &scope,
            &format!("{CONTAINER_KIND_PREFIX}{kind}"),
            container_name(&directory, artifact),
            version,
        ));
        for member in members {
            out.edges
                .push(contains_edge(&id, member, &scope, version, None));
        }
        out.edges
            .push(contains_edge(&artifact_id, &id, &scope, version, None));
    }

    // A file whose language declares no container still hangs from the
    // artifact, so no node is stranded outside the containment tree.
    for file_id in ungrouped_files {
        out.edges
            .push(contains_edge(&artifact_id, file_id, &scope, version, None));
    }

    (out, undeclared.into_keys().map(str::to_owned).collect())
}

/// Every parsed file's language, directory and top-level spanned members.
fn file_members<'a>(nodes: &'a [Node], edges: &'a [Edge]) -> Vec<FileMembers<'a>> {
    let interstitial = crate::builder::code::INTERSTITIAL_KIND;
    let by_id: BTreeMap<&NodeId, &Node> = nodes.iter().map(|n| (&n.core.id, n)).collect();
    let mut out = Vec::new();
    for node in nodes {
        if node.core.kind.as_str() != hylla_model::node::CODE_FILE_KIND {
            continue;
        }
        let path = Utf8PathBuf::from(node.core.name.as_str());
        let Route::Bage(lang) = router::route(&path) else {
            continue;
        };
        let members = edges
            .iter()
            .filter(|e| {
                e.edge_family == hylla_model::EdgeFamily::Contains
                    && e.from == node.core.id
                    && e.span.is_some()
            })
            .map(|e| &e.to)
            .filter(|id| {
                by_id
                    .get(id)
                    .is_some_and(|n| n.core.kind.as_str() != interstitial)
            })
            .collect();
        out.push(FileMembers {
            language: lang.name(),
            directory: path.parent().unwrap_or(Utf8Path::new("")).to_owned(),
            file_id: &node.core.id,
            members,
        });
    }
    out
}

/// The container's id under its directory. The kind is part of the id so two
/// languages sharing a directory get two containers rather than one collision.
fn container_id(artifact: &ArtifactRef, directory: &Utf8Path, kind: &str) -> NodeId {
    let mut builder = NodeIdBuilder::new(artifact);
    if !directory.as_str().is_empty() {
        builder = builder.segment(directory.as_str().to_owned());
    }
    builder.segment(format!("#{kind}")).build()
}

/// The language's own name for the grouping: the directory's last component,
/// falling back to the artifact for a container at the repository root.
fn container_name<'a>(directory: &'a Utf8Path, artifact: &'a ArtifactRef) -> &'a str {
    directory
        .file_name()
        .unwrap_or_else(|| artifact.artifact_id.as_str())
}

fn container_node(id: &NodeId, scope: &Scope, kind: &str, name: &str, version: Snapshot) -> Node {
    Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: kind.into(),
            name: name.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
        },
        version: SnapshotWindow::open(version),
        enrichment: None,
    }
}
