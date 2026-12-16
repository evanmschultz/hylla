//! Which files an ingest asks the language servers about again, and which
//! prior edges stand in for a pass's answer on every other file.
//!
//! A language-server pass over files whose answer cannot have changed returns
//! the edges it returned last time. Four passes can therefore ask about fewer
//! files and take the rest from the prior graph: calls, imports (with the
//! same-file references it finds), re-exports and declared bodies
//! ([`FilteredPass`]). The implements pass has no such set:
//! it always runs over every file.
//!
//! The set errs wide. A file is left out only when no rule here says its
//! answer may differ, and an input this cannot judge asks about every file.
//!
//! A file that uses a name a changed file declares, removes or renames is
//! asked again, from the names the caller says each file uses. Today's parse
//! keeps no name for a method call or for a qualified path's last segment, so
//! a caller has no full record and passes none, which asks about every file.
//! Board card bt-i3-the-set-of-files-to-ask-again-and-the-edge-picker-2026-11-16
//! holds that gap.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{Edge, EdgeFamily, Node, NodeId, RE_EXPORTS_VERB};

use crate::lsp::bodies::{DECLARED_BODY_VERB, LSP_DECLARED_BODY_PROVENANCE};
use crate::lsp::calls::LSP_CALLS_PROVENANCE;
use crate::lsp::imports::{
    LSP_IMPORTS_PROVENANCE, LSP_SAME_FILE_REFERENCES_PROVENANCE, SAME_FILE_REFERENCES_VERB,
};
use crate::lsp::re_exports::LSP_RE_EXPORTS_PROVENANCE;
use crate::lsp::session::name_matches;

/// A language-server pass whose prior edges can stand in for its answer on a
/// file it does not ask about again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FilteredPass {
    /// `calls` edges from the call hierarchy.
    Calls,
    /// `imports` edges from go-to-definition at each import.
    Imports,
    /// `references` edges the imports pass finds when go-to-definition at an
    /// import's use lands on another unit of the same file. Not a pass of its
    /// own: the imports pass makes them, so a file it asks again replaces
    /// both kinds. An edge's source and target share one file, which the
    /// changed-file rule of [`files_to_ask`] asks whenever the target
    /// changes; its edge rule still asks that file when a changed re-export
    /// forwarded the target, since the use may then land elsewhere.
    SameFileReferences,
    /// `re-exports` edges from go-to-definition at each forwarded name.
    ReExports,
    /// `references` edges from a declaration to its body elsewhere.
    DeclaredBodies,
}

impl FilteredPass {
    /// Every filtered pass, in the order an ingest runs them; same-file
    /// references come with the imports pass.
    pub const ALL: [Self; 5] = [
        Self::Calls,
        Self::Imports,
        Self::SameFileReferences,
        Self::ReExports,
        Self::DeclaredBodies,
    ];

    /// The provenance this pass writes on every edge it builds.
    #[must_use]
    pub fn provenance(self) -> &'static str {
        match self {
            Self::Calls => LSP_CALLS_PROVENANCE,
            Self::Imports => LSP_IMPORTS_PROVENANCE,
            Self::SameFileReferences => LSP_SAME_FILE_REFERENCES_PROVENANCE,
            Self::ReExports => LSP_RE_EXPORTS_PROVENANCE,
            Self::DeclaredBodies => LSP_DECLARED_BODY_PROVENANCE,
        }
    }

    /// The relation kind this pass writes on every edge it builds.
    #[must_use]
    pub fn relation_kind(self) -> &'static str {
        match self {
            Self::Calls => "calls",
            Self::Imports => "imports",
            Self::SameFileReferences => SAME_FILE_REFERENCES_VERB,
            Self::ReExports => RE_EXPORTS_VERB,
            Self::DeclaredBodies => DECLARED_BODY_VERB,
        }
    }

    /// Whether this pass wrote `edge`. Provenance alone cannot tell imports,
    /// re-exports and declared bodies apart: all three come from
    /// go-to-definition, so the relation kind decides. Same-file references
    /// share the declared bodies' verb, so their own provenance decides.
    fn wrote(self, edge: &Edge) -> bool {
        edge.edge_family == EdgeFamily::DependsOn
            && edge.algo_provenance.as_str() == self.provenance()
            && edge.relation_kind.as_deref() == Some(self.relation_kind())
    }
}

/// The edges among `prior` that `pass` wrote, in their order.
pub fn prior_edges_of(pass: FilteredPass, prior: &[Edge]) -> impl Iterator<Item = &Edge> {
    prior.iter().filter(move |edge| pass.wrote(edge))
}

/// The graph at the ingest's base, as the ingest reads it before the parse.
#[derive(Debug, Clone, Copy)]
pub struct PriorGraph<'a> {
    /// Every node of the artifact at the base.
    pub nodes: &'a HashMap<NodeId, Node>,
    /// Every edge of the artifact at the base.
    pub edges: &'a [Edge],
}

/// What [`files_to_ask`] reads. The caller resolves each input; nothing here
/// reads settings, git or the store.
#[derive(Debug, Clone, Copy)]
pub struct AskAgainInputs<'a> {
    /// The graph at the base; `None` when there is none, or when the
    /// checkpoint started without a base.
    pub prior: Option<PriorGraph<'a>>,
    /// Every node of this ingest's whole parse, before any language-server
    /// pass. A file with no node here is left out of the result, so a caller
    /// that passes only the changed files' nodes drops their callers.
    pub nodes: &'a [Node],
    /// Root-relative files the last ingest stored a gap for, from any filtered
    /// pass: an unresolved import or re-export, a call-hierarchy gap, a
    /// declared body placed nowhere. `None` when the prior graph holds no gap
    /// record. A record that leaves out one pass's gaps misses the file that
    /// would resolve now.
    pub gaps: Option<&'a BTreeSet<Utf8PathBuf>>,
    /// Every name each root-relative file uses: called, imported, or named by
    /// a method call or a qualified path. `None` when the caller has no full
    /// record; a record that leaves out a kind of use misses its files.
    pub used_names: Option<&'a BTreeMap<Utf8PathBuf, BTreeSet<String>>>,
    /// Whether anything that shapes a filtered pass's answer differs from the
    /// base's: the declared servers or their rules, a server's version, or a
    /// filtered pass's provenance. A prior edge with an older provenance is
    /// not picked, so a file left out would lose it.
    pub declarations_differ: bool,
    /// Root-relative paths the caller knows changed since the base, such as a
    /// project file the walk turns into no node.
    pub changed_paths: &'a [Utf8PathBuf],
    /// File-name patterns the declared servers read as project files, each
    /// server's `restart_on`; `*` stands for any run of characters. A server
    /// that declares none reads any change as one, so the caller passes `*`.
    pub project_files: &'a [String],
}

/// The files an ingest asks the filtered passes about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilesToAsk {
    /// Every file, for the reason given.
    Every(WhyEveryFile),
    /// Only these root-relative files; every other file keeps its prior edges.
    Only(BTreeSet<Utf8PathBuf>),
}

/// Why an ingest asks about every file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhyEveryFile {
    /// There is no prior graph to take edges from.
    NoPriorGraph,
    /// The declared servers, their rules or versions, or a filtered pass's
    /// provenance differ from the base's, so a prior answer may not be the
    /// one they would give now.
    DeclarationsDiffer,
    /// The prior graph holds no gap record, so a file the servers failed on
    /// last time cannot be told from one they answered.
    NoGapRecord,
    /// The caller has no full record of the names each file uses, so a file
    /// whose name a changed file now declares cannot be found.
    NoUsedNameRecord,
    /// A project file a declared server reads changed, which can change any
    /// file's answer.
    ProjectFileChanged(Utf8PathBuf),
    /// A prior edge that must be asked about again starts at a node no file
    /// holds, so the file to ask about is unknown.
    UnplacedEdgeSource(NodeId),
}

/// The files whose filtered passes' answers may differ from the prior graph's.
///
/// A file is asked about again when:
/// - a node under it is new, gone, or has a different content fingerprint,
///   or the caller names it in `changed_paths`;
/// - a prior edge of a filtered pass runs from it to a node that is gone,
///   changed, or under a file of the first rule;
/// - a prior edge of a filtered pass runs from it to a node that a changed
///   re-export, barrel file or `__init__.py` forwarded, directly or through
///   further re-exports;
/// - it uses a name that a node of the first rule, new, gone or changed,
///   declares;
/// - it had a language-server gap on the last ingest.
///
/// Only files that hold a node of this ingest are returned: a file with none
/// has nothing to ask about.
#[must_use]
pub fn files_to_ask(inputs: &AskAgainInputs<'_>) -> FilesToAsk {
    let Some(prior) = inputs.prior.filter(|prior| !prior.nodes.is_empty()) else {
        return FilesToAsk::Every(WhyEveryFile::NoPriorGraph);
    };
    if inputs.declarations_differ {
        return FilesToAsk::Every(WhyEveryFile::DeclarationsDiffer);
    }
    let Some(gaps) = inputs.gaps else {
        return FilesToAsk::Every(WhyEveryFile::NoGapRecord);
    };
    let Some(used_names) = inputs.used_names else {
        return FilesToAsk::Every(WhyEveryFile::NoUsedNameRecord);
    };

    let current: HashMap<&NodeId, &Node> = inputs
        .nodes
        .iter()
        .map(|node| (&node.core.id, node))
        .collect();
    let mut changed_nodes: HashSet<&NodeId> = HashSet::new();
    let mut changed_files: BTreeSet<&Utf8Path> = inputs
        .changed_paths
        .iter()
        .map(Utf8PathBuf::as_path)
        .collect();
    for node in inputs.nodes {
        let old = prior.nodes.get(&node.core.id);
        if old.is_some_and(|old| same_content(old, node)) {
            continue;
        }
        changed_nodes.insert(&node.core.id);
        changed_files.extend(file_of(node));
        changed_files.extend(old.and_then(file_of));
    }
    for (id, old) in prior.nodes {
        if !current.contains_key(id) {
            changed_nodes.insert(id);
            changed_files.extend(file_of(old));
        }
    }

    for path in &changed_files {
        if is_project_file(path, inputs.project_files) {
            return FilesToAsk::Every(WhyEveryFile::ProjectFileChanged(path.to_path_buf()));
        }
    }

    let in_changed_file = |node: Option<&Node>| {
        node.and_then(file_of)
            .is_some_and(|file| changed_files.contains(file))
    };
    let changed = |id: &NodeId| {
        !current.contains_key(id)
            || changed_nodes.contains(id)
            || in_changed_file(prior.nodes.get(id))
            || in_changed_file(current.get(id).copied())
    };

    let forwarded = changed_re_export_targets(prior.edges, changed);

    let mut ask = changed_files.clone();
    ask.extend(gaps.iter().map(Utf8PathBuf::as_path));

    let declared: HashSet<&str> = inputs
        .nodes
        .iter()
        .chain(prior.nodes.values())
        .filter(|node| changed(&node.core.id))
        .map(|node| node.core.name.as_str())
        .collect();
    for (file, names) in used_names {
        if names.iter().any(|name| declared.contains(name.as_str())) {
            ask.insert(file.as_path());
        }
    }

    for pass in FilteredPass::ALL {
        for edge in prior_edges_of(pass, prior.edges) {
            if !changed(&edge.to) && !forwarded.contains(&edge.to) {
                continue;
            }
            let from = prior.nodes.get(&edge.from);
            let from = from.or_else(|| current.get(&edge.from).copied());
            let Some(source) = from.and_then(file_of) else {
                return FilesToAsk::Every(WhyEveryFile::UnplacedEdgeSource(edge.from.clone()));
            };
            ask.insert(source);
        }
    }

    let present: HashSet<&Utf8Path> = inputs.nodes.iter().filter_map(file_of).collect();
    FilesToAsk::Only(
        ask.into_iter()
            .filter(|file| present.contains(file))
            .map(Utf8Path::to_path_buf)
            .collect(),
    )
}

/// A server may place a name used through a re-export at the original
/// declaration, so a changed re-export leaves no prior edge into its file.
pub(crate) fn changed_re_export_targets(
    edges: &[Edge],
    changed: impl Fn(&NodeId) -> bool,
) -> HashSet<&NodeId> {
    let mut forwards: HashMap<&NodeId, Vec<&NodeId>> = HashMap::new();
    for edge in prior_edges_of(FilteredPass::ReExports, edges) {
        forwards.entry(&edge.from).or_default().push(&edge.to);
    }
    let mut next: Vec<&NodeId> = Vec::new();
    for (from, to) in &forwards {
        if changed(from) {
            next.extend(to.iter().copied());
        }
    }
    let mut forwarded: HashSet<&NodeId> = HashSet::new();
    while let Some(target) = next.pop() {
        if !forwarded.insert(target) {
            continue;
        }
        next.extend(forwards.get(target).into_iter().flatten().copied());
    }
    forwarded
}

/// Whether two rows of one node hold the same content: equal exactly when
/// their content fingerprints are. The fingerprint leaves out what the passes
/// add, such as a node's external calls, so a node read before the passes
/// compares true against its own prior row.
fn same_content(old: &Node, new: &Node) -> bool {
    old.core.content_fingerprint() == new.core.content_fingerprint()
}

/// The root-relative file `node` sits in; `None` for a node with no locator.
pub(crate) fn file_of(node: &Node) -> Option<&Utf8Path> {
    let locator = node.core.locator.as_ref()?;
    Some(locator.file_path.as_path())
}

fn is_project_file(path: &Utf8Path, patterns: &[String]) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    patterns.iter().any(|pattern| name_matches(pattern, name))
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ConfidenceTier, ExternalCall, HashHex, Locator, NodeCore, NodeIdBuilder,
        Scope, Snapshot, SnapshotWindow,
    };
    use pretty_assertions::assert_eq;

    use super::*;

    /// A full record in which no file uses any name.
    static NO_NAMES: BTreeMap<Utf8PathBuf, BTreeSet<String>> = BTreeMap::new();

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("example/ask-again", "main").expect("artifact")
    }

    fn id(path: &str, name: &str) -> NodeId {
        NodeIdBuilder::new(&artifact())
            .segment(path)
            .segment(name)
            .build()
    }

    fn locator(path: &str) -> Locator {
        let hash = HashHex::parse("ef46db3751d8e999").expect("hash");
        Locator {
            file_path: path.into(),
            start_byte: 0,
            end_byte: 1,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 1,
            region_hash: hash.clone(),
            file_raw_hash: hash.clone(),
            file_norm_hash: hash,
        }
    }

    fn node(path: &str, name: &str, body: &str) -> Node {
        Node {
            core: NodeCore {
                id: id(path, name),
                scope: Scope::Artifact(artifact()),
                kind: "code.Function".into(),
                name: name.into(),
                locator: Some(locator(path)),
                content: Some(body.to_owned()),
                ..NodeCore::default()
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    /// An edge as a pass writes it. The provenance and kind are spelled out
    /// at each call, not taken from the passes, so a pass that changes either
    /// fails a test here.
    fn edge(from: NodeId, to: NodeId, provenance: &str, kind: &str) -> Edge {
        Edge {
            from,
            to,
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(kind.into()),
            scope: Scope::Artifact(artifact()),
            algo_provenance: provenance.into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
            span: None,
        }
    }

    /// `a.rs` calls `g` in `b.rs`; `c.rs` stands alone; `S` in `d.rs`
    /// implements `Tr` in `e.rs`.
    fn tree() -> Vec<Node> {
        vec![
            node("a.rs", "f", "fn f() { g() }"),
            node("b.rs", "g", "fn g() {}"),
            node("c.rs", "h", "fn h() {}"),
            node("d.rs", "S", "struct S;"),
            node("e.rs", "Tr", "trait Tr {}"),
        ]
    }

    /// The prior graph of [`tree`], and an empty gap record.
    fn world() -> (HashMap<NodeId, Node>, Vec<Edge>, BTreeSet<Utf8PathBuf>) {
        let nodes = tree()
            .into_iter()
            .map(|node| (node.core.id.clone(), node))
            .collect();
        let edges = vec![
            edge(
                id("a.rs", "f"),
                id("b.rs", "g"),
                "lsp.call_hierarchy@0.1.0",
                "calls",
            ),
            edge(
                id("d.rs", "S"),
                id("e.rs", "Tr"),
                "lsp.implementation@0.1.0",
                "implements",
            ),
        ];
        (nodes, edges, BTreeSet::new())
    }

    /// Every input at its value that forces no whole run.
    fn inputs<'a>(
        nodes: &'a HashMap<NodeId, Node>,
        edges: &'a [Edge],
        current: &'a [Node],
        gaps: &'a BTreeSet<Utf8PathBuf>,
    ) -> AskAgainInputs<'a> {
        AskAgainInputs {
            prior: Some(PriorGraph { nodes, edges }),
            nodes: current,
            gaps: Some(gaps),
            used_names: Some(&NO_NAMES),
            declarations_differ: false,
            changed_paths: &[],
            project_files: &[],
        }
    }

    fn with_body(mut nodes: Vec<Node>, name: &str, body: &str) -> Vec<Node> {
        let node = nodes
            .iter_mut()
            .find(|node| node.core.name.as_str() == name)
            .expect("node in the tree");
        node.core.content = Some(body.to_owned());
        nodes
    }

    fn only(paths: &[&str]) -> FilesToAsk {
        FilesToAsk::Only(paths.iter().map(|path| Utf8PathBuf::from(*path)).collect())
    }

    #[test]
    fn no_prior_graph_asks_about_every_file() {
        let (_, edges, gaps) = world();
        let (empty, current) = (HashMap::new(), tree());
        let mut asked = inputs(&empty, &edges, &current, &gaps);
        assert_eq!(
            files_to_ask(&asked),
            FilesToAsk::Every(WhyEveryFile::NoPriorGraph)
        );
        asked.prior = None;
        assert_eq!(
            files_to_ask(&asked),
            FilesToAsk::Every(WhyEveryFile::NoPriorGraph)
        );
    }

    #[test]
    fn a_changed_project_file_asks_about_every_file() {
        let ((nodes, edges, gaps), current) = (world(), tree());
        let changed = [Utf8PathBuf::from("crates/x/Cargo.toml")];
        let declared = ["Cargo.toml".to_owned(), "requirements*.txt".to_owned()];
        let mut asked = inputs(&nodes, &edges, &current, &gaps);
        asked.changed_paths = &changed;
        asked.project_files = &declared;
        let why = WhyEveryFile::ProjectFileChanged("crates/x/Cargo.toml".into());
        assert_eq!(files_to_ask(&asked), FilesToAsk::Every(why));
    }

    #[test]
    fn a_changed_file_whose_name_no_server_declares_is_not_a_project_file() {
        let ((nodes, edges, gaps), current) = (world(), tree());
        let changed = [Utf8PathBuf::from("notes/Cargo.toml.bak")];
        let declared = ["Cargo.toml".to_owned()];
        let mut asked = inputs(&nodes, &edges, &current, &gaps);
        asked.changed_paths = &changed;
        asked.project_files = &declared;
        assert_eq!(files_to_ask(&asked), only(&[]));
    }

    #[test]
    fn a_changed_path_matching_only_through_the_wildcard_is_a_project_file() {
        let ((nodes, edges, gaps), current) = (world(), tree());
        let declared = ["requirements*.txt".to_owned()];
        let matching = [Utf8PathBuf::from("py/requirements-dev.txt")];
        let missing = [
            Utf8PathBuf::from("py/requirements.md"),
            Utf8PathBuf::from("py/notes.txt"),
        ];
        let mut asked = inputs(&nodes, &edges, &current, &gaps);
        asked.project_files = &declared;
        asked.changed_paths = &matching;
        let why = WhyEveryFile::ProjectFileChanged("py/requirements-dev.txt".into());
        assert_eq!(files_to_ask(&asked), FilesToAsk::Every(why));
        asked.changed_paths = &missing;
        assert_eq!(files_to_ask(&asked), only(&[]));
    }

    #[test]
    fn declarations_that_differ_from_the_base_ask_about_every_file() {
        let ((nodes, edges, gaps), current) = (world(), tree());
        let mut asked = inputs(&nodes, &edges, &current, &gaps);
        asked.declarations_differ = true;
        assert_eq!(
            files_to_ask(&asked),
            FilesToAsk::Every(WhyEveryFile::DeclarationsDiffer)
        );
    }

    #[test]
    fn no_gap_record_asks_about_every_file() {
        let ((nodes, edges, gaps), current) = (world(), tree());
        let mut asked = inputs(&nodes, &edges, &current, &gaps);
        asked.gaps = None;
        assert_eq!(
            files_to_ask(&asked),
            FilesToAsk::Every(WhyEveryFile::NoGapRecord)
        );
    }

    #[test]
    fn no_used_name_record_asks_about_every_file() {
        let ((nodes, edges, gaps), current) = (world(), tree());
        let mut asked = inputs(&nodes, &edges, &current, &gaps);
        asked.used_names = None;
        assert_eq!(
            files_to_ask(&asked),
            FilesToAsk::Every(WhyEveryFile::NoUsedNameRecord)
        );
    }

    /// A record from `(file, name it uses)` pairs.
    fn uses(pairs: &[(&str, &str)]) -> BTreeMap<Utf8PathBuf, BTreeSet<String>> {
        let mut record: BTreeMap<Utf8PathBuf, BTreeSet<String>> = BTreeMap::new();
        for (file, name) in pairs {
            record
                .entry(Utf8PathBuf::from(*file))
                .or_default()
                .insert((*name).to_owned());
        }
        record
    }

    /// Before this ingest `helper()` in `a.rs` resolved nowhere in the tree,
    /// so no prior edge or gap ties `a.rs` to the new `n.rs`.
    #[test]
    fn an_unchanged_file_using_a_name_the_changed_file_now_declares_is_asked() {
        let ((nodes, edges, gaps), mut current) = (world(), tree());
        current.push(node("n.rs", "helper", "fn helper() {}"));
        let used = uses(&[("a.rs", "helper"), ("c.rs", "other")]);
        let mut asked = inputs(&nodes, &edges, &current, &gaps);
        asked.used_names = Some(&used);
        assert_eq!(files_to_ask(&asked), only(&["a.rs", "n.rs"]));
    }

    #[test]
    fn an_unchanged_file_using_a_renamed_name_is_asked() {
        let ((nodes, edges, gaps), mut current) = (world(), tree());
        current.retain(|node| node.core.name.as_str() != "g");
        current.push(node("b.rs", "g2", "fn g2() {}"));
        let used = uses(&[("c.rs", "g2"), ("d.rs", "Tr")]);
        let mut asked = inputs(&nodes, &edges, &current, &gaps);
        asked.used_names = Some(&used);
        assert_eq!(files_to_ask(&asked), only(&["a.rs", "b.rs", "c.rs"]));
    }

    /// `o.rs` drops `old` and keeps `kept`. No prior edge or gap ties `c.rs`
    /// to `o.rs`; only the name `old`, which the prior graph alone declares.
    #[test]
    fn an_unchanged_file_using_a_name_the_changed_file_no_longer_declares_is_asked() {
        let ((mut nodes, edges, gaps), mut current) = (world(), tree());
        let kept = node("o.rs", "kept", "fn kept() {}");
        let old = node("o.rs", "old", "fn old() {}");
        nodes.insert(kept.core.id.clone(), kept.clone());
        nodes.insert(old.core.id.clone(), old);
        current.push(kept);
        let used = uses(&[("c.rs", "old")]);
        let mut asked = inputs(&nodes, &edges, &current, &gaps);
        asked.used_names = Some(&used);
        assert_eq!(files_to_ask(&asked), only(&["c.rs", "o.rs"]));
    }

    /// `g` itself keeps its content; only another node of its file changed.
    #[test]
    fn an_unchanged_caller_of_an_unchanged_node_in_a_changed_file_is_asked() {
        let ((mut nodes, edges, gaps), mut current) = (world(), tree());
        let k = node("b.rs", "k", "fn k() {}");
        nodes.insert(k.core.id.clone(), k);
        current.push(node("b.rs", "k", "fn k() { 1 }"));
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&["a.rs", "b.rs"])
        );
    }

    #[test]
    fn a_new_file_is_asked() {
        let ((nodes, edges, gaps), mut current) = (world(), tree());
        current.push(node("n.rs", "n", "fn n() {}"));
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&["n.rs"])
        );
    }

    /// The renamed file's node has a new id, so the old one is gone.
    #[test]
    fn a_renamed_file_and_its_callers_are_asked() {
        let ((nodes, edges, gaps), mut current) = (world(), tree());
        current.retain(|node| node.core.name.as_str() != "g");
        current.push(node("b2.rs", "g", "fn g() {}"));
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&["a.rs", "b2.rs"])
        );
    }

    /// The walk turns `build.rs` into nodes, so the caller need not name it.
    #[test]
    fn a_project_file_found_from_the_nodes_asks_about_every_file() {
        let ((nodes, edges, gaps), mut current) = (world(), tree());
        current.push(node("build.rs", "main", "fn main() {}"));
        let declared = ["build.rs".to_owned()];
        let mut asked = inputs(&nodes, &edges, &current, &gaps);
        asked.project_files = &declared;
        let why = WhyEveryFile::ProjectFileChanged("build.rs".into());
        assert_eq!(files_to_ask(&asked), FilesToAsk::Every(why));
    }

    #[test]
    fn a_stored_gap_for_a_file_with_no_node_asks_about_nothing() {
        let ((nodes, edges, _), current) = (world(), tree());
        let gaps = BTreeSet::from([Utf8PathBuf::from("gone.rs")]);
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&[])
        );
    }

    fn by_id(nodes: Vec<Node>) -> HashMap<NodeId, Node> {
        nodes
            .into_iter()
            .map(|node| (node.core.id.clone(), node))
            .collect()
    }

    const RE_EXPORTS: (&str, &str) = ("lsp.definition@0.1.0", "re-exports");

    /// `y.rs` changes `pub use crate::z::helper` to `pub use crate::w::helper`.
    /// The server placed `x.rs`'s use at `z::helper`, so no prior edge of
    /// `x.rs` points into `y.rs`.
    #[test]
    fn an_unchanged_user_of_a_changed_re_export_is_asked() {
        let before = vec![
            node("z.rs", "helper", "pub fn helper() {}"),
            node("y.rs", "use", "pub use crate::z::helper;"),
            node("x.rs", "f", "fn f() { helper() }"),
            node("x.rs", "import", "use crate::y::helper;"),
        ];
        let (re_from, re_kind) = RE_EXPORTS;
        let edges = vec![
            edge(id("y.rs", "use"), id("z.rs", "helper"), re_from, re_kind),
            edge(
                id("x.rs", "f"),
                id("z.rs", "helper"),
                "lsp.call_hierarchy@0.1.0",
                "calls",
            ),
            edge(
                id("x.rs", "import"),
                id("z.rs", "helper"),
                "lsp.definition@0.1.0",
                "imports",
            ),
        ];
        let nodes = by_id(before.clone());
        let mut current = with_body(before, "use", "pub use crate::w::helper;");
        current.push(node("w.rs", "helper", "pub fn helper() {}"));
        let gaps = BTreeSet::new();
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&["w.rs", "x.rs", "y.rs"])
        );
    }

    /// `y.rs` forwards through `m.rs`, which forwards `z::helper`.
    #[test]
    fn a_changed_re_export_reaches_users_through_further_re_exports() {
        let before = vec![
            node("z.rs", "helper", "pub fn helper() {}"),
            node("m.rs", "fwd", "pub use crate::z::helper;"),
            node("y.rs", "use", "pub use crate::m::helper;"),
            node("x.rs", "f", "fn f() { helper() }"),
        ];
        let (re_from, re_kind) = RE_EXPORTS;
        let edges = vec![
            edge(id("y.rs", "use"), id("m.rs", "fwd"), re_from, re_kind),
            edge(id("m.rs", "fwd"), id("z.rs", "helper"), re_from, re_kind),
            edge(
                id("x.rs", "f"),
                id("z.rs", "helper"),
                "lsp.call_hierarchy@0.1.0",
                "calls",
            ),
        ];
        let nodes = by_id(before.clone());
        let current = with_body(before, "use", "pub use crate::m::other;");
        let gaps = BTreeSet::new();
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&["m.rs", "x.rs", "y.rs"])
        );
    }

    #[test]
    fn an_unchanged_tree_asks_about_no_file() {
        let ((nodes, edges, gaps), current) = (world(), tree());
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&[])
        );
    }

    #[test]
    fn one_changed_file_is_the_only_file_asked() {
        let (nodes, edges, gaps) = world();
        let current = with_body(tree(), "h", "fn h() { 1 }");
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&["c.rs"])
        );
    }

    #[test]
    fn an_unchanged_caller_of_a_changed_file_is_asked_too() {
        let (nodes, edges, gaps) = world();
        let current = with_body(tree(), "g", "fn g() { 1 }");
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&["a.rs", "b.rs"])
        );
    }

    /// `b.rs` held only `g`, so it holds no node now and nothing in it can be
    /// asked about.
    #[test]
    fn a_deleted_node_asks_about_the_files_whose_edges_pointed_at_it() {
        let ((nodes, edges, gaps), mut current) = (world(), tree());
        current.retain(|node| node.core.name.as_str() != "g");
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&["a.rs"])
        );
    }

    #[test]
    fn an_unchanged_file_with_a_stored_gap_is_asked() {
        let ((nodes, edges, _), current) = (world(), tree());
        let gaps = BTreeSet::from([Utf8PathBuf::from("c.rs")]);
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&["c.rs"])
        );
    }

    #[test]
    fn a_prior_implements_edge_alone_does_not_pull_a_file_in() {
        let (nodes, edges, gaps) = world();
        let current = with_body(tree(), "Tr", "trait Tr { fn m(); }");
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&["e.rs"])
        );
    }

    /// The calls pass sets a node's external calls after this set is built,
    /// so a prior row that holds them still matches the parse's row.
    #[test]
    fn external_calls_alone_do_not_change_a_node() {
        let ((mut nodes, edges, gaps), current) = (world(), tree());
        let f = nodes.get_mut(&id("a.rs", "f")).expect("f");
        f.core.external_calls = vec![ExternalCall {
            name: "println".into(),
            detail: String::new(),
            path: "std/src/macros.rs".into(),
            line: 1,
            character: 0,
        }];
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&[])
        );
    }

    #[test]
    fn an_edge_to_ask_about_from_a_node_no_file_holds_asks_about_every_file() {
        let (mut nodes, mut edges, gaps) = world();
        let mut current = with_body(tree(), "g", "fn g() { 1 }");
        let mut container = node("a.rs", "m", "");
        container.core.locator = None;
        current.push(container.clone());
        nodes.insert(container.core.id.clone(), container);
        edges.push(edge(
            id("a.rs", "m"),
            id("b.rs", "g"),
            "lsp.definition@0.1.0",
            "imports",
        ));
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            FilesToAsk::Every(WhyEveryFile::UnplacedEdgeSource(id("a.rs", "m")))
        );
    }

    /// One edge from `f` to `g` with this provenance and kind.
    fn f_to_g(provenance: &str, kind: &str) -> Edge {
        edge(id("a.rs", "f"), id("b.rs", "g"), provenance, kind)
    }

    fn picked(pass: FilteredPass, edges: &[Edge]) -> Vec<(&str, &str)> {
        prior_edges_of(pass, edges)
            .map(|edge| (edge.algo_provenance.as_str(), edge.label()))
            .collect()
    }

    #[test]
    fn the_picker_takes_one_passs_edges_and_never_mixes_definition_kinds() {
        let mixed = vec![
            f_to_g("lsp.call_hierarchy@0.1.0", "calls"),
            f_to_g("lsp.definition@0.1.0", "imports"),
            f_to_g("lsp.definition@0.1.0", "re-exports"),
            f_to_g("lsp.definition@0.1.0", "references"),
            f_to_g("lsp.definition.same_file@0.1.0", "references"),
            f_to_g("lsp.definition.same_file@0.1.0", "imports"),
            f_to_g("lsp.implementation@0.1.0", "implements"),
            f_to_g("someone.else@1.0.0", "references"),
            f_to_g("lsp.definition@0.1.0", "calls"),
        ];
        assert_eq!(
            picked(FilteredPass::Calls, &mixed),
            [("lsp.call_hierarchy@0.1.0", "calls")]
        );
        assert_eq!(
            picked(FilteredPass::Imports, &mixed),
            [("lsp.definition@0.1.0", "imports")]
        );
        assert_eq!(
            picked(FilteredPass::ReExports, &mixed),
            [("lsp.definition@0.1.0", "re-exports")]
        );
        assert_eq!(
            picked(FilteredPass::DeclaredBodies, &mixed),
            [("lsp.definition@0.1.0", "references")]
        );
        assert_eq!(
            picked(FilteredPass::SameFileReferences, &mixed),
            [("lsp.definition.same_file@0.1.0", "references")]
        );
    }

    /// A same-file reference ties a file only to itself: an unchanged tree
    /// asks about nothing, a change in another file never asks about it, and
    /// a changed or gone target asks about that one file, whose imports pass
    /// then replaces the edge. The changed-file rule already asks that file,
    /// so this pins the files asked, not which rule asks them.
    #[test]
    fn a_same_file_reference_asks_about_its_own_file_alone() {
        let (mut nodes, mut edges, gaps) = world();
        let k = node("a.rs", "k", "const K: u32 = 1;");
        nodes.insert(k.core.id.clone(), k.clone());
        edges.push(edge(
            id("a.rs", "f"),
            id("a.rs", "k"),
            "lsp.definition.same_file@0.1.0",
            "references",
        ));
        let mut current = tree();
        current.push(k);
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&[])
        );
        let elsewhere = with_body(current.clone(), "h", "fn h() { 1 }");
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &elsewhere, &gaps)),
            only(&["c.rs"])
        );
        let gone: Vec<Node> = current
            .iter()
            .filter(|node| node.core.name.as_str() != "k")
            .cloned()
            .collect();
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &gone, &gaps)),
            only(&["a.rs"])
        );
        let changed = with_body(current, "k", "const K: u32 = 2;");
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &changed, &gaps)),
            only(&["a.rs"])
        );
    }

    /// `a.rs` uses `k` through `y.rs`'s `pub use crate::a::k`, and the
    /// server placed the use at `k` in `a.rs`: a same-file reference. When
    /// `y.rs` forwards another `k`, the use may land elsewhere, yet no node
    /// of `a.rs` changed. Only the same-file edge into the forwarded `k`
    /// asks `a.rs` again.
    #[test]
    fn a_same_file_reference_into_a_changed_re_exports_target_asks_its_file() {
        let before = vec![
            node("a.rs", "k", "pub fn k() {}"),
            node("a.rs", "f", "fn f() { k() }"),
            node("y.rs", "use", "pub use crate::a::k;"),
        ];
        let (re_from, re_kind) = RE_EXPORTS;
        let edges = vec![
            edge(id("y.rs", "use"), id("a.rs", "k"), re_from, re_kind),
            edge(
                id("a.rs", "f"),
                id("a.rs", "k"),
                "lsp.definition.same_file@0.1.0",
                "references",
            ),
        ];
        let nodes = by_id(before.clone());
        let mut current = with_body(before, "use", "pub use crate::w::k;");
        current.push(node("w.rs", "k", "pub fn k() {}"));
        let gaps = BTreeSet::new();
        assert_eq!(
            files_to_ask(&inputs(&nodes, &edges, &current, &gaps)),
            only(&["a.rs", "w.rs", "y.rs"])
        );
    }

    /// Both edges carry the calls pass's provenance and kind; only the
    /// family tells them apart.
    #[test]
    fn the_picker_leaves_out_an_edge_of_another_family() {
        let mut other_family = edge(
            id("a.rs", "f"),
            id("c.rs", "h"),
            "lsp.call_hierarchy@0.1.0",
            "calls",
        );
        other_family.edge_family = EdgeFamily::Contains;
        let edges = vec![other_family, f_to_g("lsp.call_hierarchy@0.1.0", "calls")];
        let targets: Vec<&NodeId> = prior_edges_of(FilteredPass::Calls, &edges)
            .map(|edge| &edge.to)
            .collect();
        let g = id("b.rs", "g");
        assert_eq!(targets, [&g]);
    }
}
