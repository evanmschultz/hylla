//! What a language server is asked about, and what its answers resolve back to.
//!
//! One selection of declared nodes, grouped by language and file, plus the
//! positions that name them: every server pass shares it so two passes can
//! never disagree about which nodes are in the graph or where their names are.

use std::collections::{BTreeMap, HashMap, HashSet};

use bage::facts::Resolution;
use bage::lsp::position_at;
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{Edge, EdgeFamily, Node, NodeCore, NodeId};
use thiserror::Error;

use crate::embedding::{EmbeddingPlanError, EmbeddingUnits};
use crate::parser::FileFacts;
use crate::source::SourceTree;

/// The declared nodes of a language could not be gathered.
#[derive(Debug, Error)]
pub enum SymbolError {
    /// A node of a served language could not be classified, so whether it is
    /// a declaration to query is unknown.
    #[error("classify the declared nodes of a served language: {0}")]
    Units(#[source] Box<EmbeddingPlanError>),
    /// A file holding declarations could not be read as UTF-8 text for its
    /// server.
    #[error("read {path} for its language server: {cause}")]
    Read {
        /// Root-relative path.
        path: Utf8PathBuf,
        /// The cause, verbatim.
        cause: String,
    },
}

/// A declared node a server can be asked about, with the span it occupies.
#[derive(Debug, Clone)]
pub(crate) struct Symbol {
    pub(crate) id: NodeId,
    pub(crate) name: String,
    pub(crate) start: u64,
    pub(crate) end: u64,
    /// Containers standing above it, from [`containment_depth`]: what
    /// [`innermost`] resolves by.
    pub(crate) depth: u32,
    /// Whether this pass ASKS about the symbol. A pass can need a symbol only
    /// to resolve an answer back onto it — an implementing struct is never
    /// itself asked what implements it.
    pub(crate) queryable: bool,
}

/// A position in a file, as a server takes it.
#[derive(Debug, Clone)]
pub(crate) struct Position {
    pub(crate) path: Utf8PathBuf,
    pub(crate) line: u32,
    pub(crate) character: u32,
}

/// One declaration's name position: what a pass asks its server about.
#[derive(Debug, Clone)]
pub(crate) struct Query {
    pub(crate) node: NodeId,
    pub(crate) path: Utf8PathBuf,
    pub(crate) line: u32,
    pub(crate) character: u32,
    /// The declaration's own span. [`name_offset`] finds the name, never proof
    /// that the name is a DECLARATION, so a pass that can read where the
    /// server thinks the answered symbol lives tests it against this.
    pub(crate) start: u64,
    pub(crate) end: u64,
}

/// One language's work: where readiness is probed, then every query.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    /// A use of an imported name: it resolves only once the server has loaded
    /// the project, which a server answering file by file cannot fake. `None`
    /// when no selected file uses an import; the first query's own position
    /// probes then, which no cross-file answer depends on.
    pub(crate) probe: Option<Position>,
    pub(crate) queries: Vec<Query>,
}

/// Declarations of one language, grouped by root-relative file with its text.
#[derive(Default)]
pub(crate) struct LanguageSymbols {
    pub(crate) files: BTreeMap<Utf8PathBuf, (String, Vec<Symbol>)>,
}

/// Declarations of every served language.
pub(crate) type ByLanguage = BTreeMap<String, LanguageSymbols>;

/// Which declared nodes a pass asks about, as the language's own rules class
/// them: `select` is the classification, never a kind list compiled here.
pub(crate) type Select = fn(&EmbeddingUnits, &NodeCore) -> Result<bool, EmbeddingPlanError>;

/// How many containers stand above each node, read from the `contains` edges
/// of the graph the symbols come from.
///
/// [`innermost`] resolves by this rather than by span width because a split
/// cuts a unit and the unit nested inside it INDEPENDENTLY: a parent piece can
/// be narrower than a child it holds, and the narrowest holding span is then
/// the parent. Containment survives the cut — a piece keeps the children its
/// own bytes hold — so containment is what decides.
#[derive(Debug, Default)]
pub struct ContainmentDepth(HashMap<NodeId, u32>);

impl ContainmentDepth {
    /// Reads the relation out of the graph's own edges.
    #[must_use]
    pub fn of(edges: &[Edge]) -> Self {
        let parent: HashMap<&NodeId, &NodeId> = edges
            .iter()
            .filter(|edge| edge.edge_family == EdgeFamily::Contains)
            .map(|edge| (&edge.to, &edge.from))
            .collect();
        Self(
            parent
                .keys()
                .map(|child| {
                    let mut depth = 0;
                    let mut at = *child;
                    // Bounded by the relation's own size: a containment cycle
                    // no builder should emit would otherwise spin here forever.
                    for _ in 0..parent.len() {
                        let Some(above) = parent.get(at) else { break };
                        depth += 1;
                        at = above;
                    }
                    ((*child).clone(), depth)
                })
                .collect(),
        )
    }

    /// A node no `contains` edge reaches is a root, at depth 0.
    pub(crate) fn of_node(&self, id: &NodeId) -> u32 {
        self.0.get(id).copied().unwrap_or(0)
    }
}

/// The first use of an imported name in each file, from the parser's scope
/// facts: the readiness probe [`plan`] prefers.
pub fn first_import_uses<'a>(
    facts: impl IntoIterator<Item = &'a FileFacts>,
) -> BTreeMap<Utf8PathBuf, usize> {
    facts
        .into_iter()
        .filter_map(|file| {
            let byte = file
                .scopes
                .as_ref()?
                .occurrences
                .iter()
                .find(|o| o.resolution == Resolution::ImportedName)?
                .start_byte;
            Some((file.linkage.file_path.clone(), byte))
        })
        .collect()
}

/// Gathers the nodes `select` admits, of every language in `served`, into
/// per-language files carrying their text; `queryable` marks the subset the
/// pass asks its server about, the rest being there to resolve answers onto.
///
/// # Errors
/// [`SymbolError`] naming the node or file that failed.
pub(crate) fn collect(
    served: &HashSet<String>,
    units: &EmbeddingUnits,
    source: &SourceTree,
    nodes: &[Node],
    depth: &ContainmentDepth,
    select: Select,
    queryable: Select,
) -> Result<ByLanguage, SymbolError> {
    let mut by_language: ByLanguage = BTreeMap::new();
    for node in nodes {
        let Some(language) = crate::router::node_language(&node.core) else {
            continue;
        };
        if !served.contains(language) {
            continue;
        }
        let Some(locator) = &node.core.locator else {
            continue;
        };
        if !select(units, &node.core).map_err(|e| SymbolError::Units(Box::new(e)))? {
            continue;
        }
        let files = &mut by_language.entry(language.to_owned()).or_default().files;
        let file = match files.get_mut(&locator.file_path) {
            Some(file) => file,
            None => {
                let text = read_text(source, &locator.file_path)?;
                files
                    .entry(locator.file_path.clone())
                    .or_insert((text, Vec::new()))
            }
        };
        file.1.push(Symbol {
            id: node.core.id.clone(),
            name: node.core.name.to_string(),
            start: locator.start_byte,
            end: locator.end_byte,
            depth: depth.of_node(&node.core.id),
            queryable: queryable(units, &node.core).map_err(|e| SymbolError::Units(Box::new(e)))?,
        });
    }
    Ok(by_language)
}

/// One plan per language: the readiness probe and every QUERYABLE
/// declaration's name position. Sorts each file's symbols outermost-first,
/// which is what [`innermost`] resolves against. Returns the queryable
/// declarations whose name does not occur in their own span, so no position
/// names them to a server.
pub(crate) fn plan(
    by_language: &mut ByLanguage,
    import_uses: &BTreeMap<Utf8PathBuf, usize>,
) -> (BTreeMap<String, Plan>, Vec<NodeId>) {
    let mut unnamed = Vec::new();
    let mut plans: BTreeMap<String, Plan> = BTreeMap::new();
    for (language, symbols) in by_language.iter_mut() {
        let plan = plans.entry(language.clone()).or_default();
        plan.probe = symbols.files.iter().find_map(|(path, (text, _))| {
            let byte = *import_uses.get(path)?;
            let (line, character) = position_at(text.as_bytes(), byte).ok()?;
            Some(Position {
                path: path.clone(),
                line,
                character,
            })
        });
        for (path, (text, file_symbols)) in &mut symbols.files {
            file_symbols.sort_by_key(|s| (s.start, std::cmp::Reverse(s.end)));
            for symbol in file_symbols.iter().filter(|s| s.queryable) {
                match name_offset(text, symbol) {
                    Some(byte) => {
                        let (line, character) = position_at(text.as_bytes(), byte)
                            .expect("a name found in the text has a position in it");
                        plan.queries.push(Query {
                            node: symbol.id.clone(),
                            path: path.clone(),
                            line,
                            character,
                            start: symbol.start,
                            end: symbol.end,
                        });
                    }
                    None => unnamed.push(symbol.id.clone()),
                }
            }
        }
    }
    (plans, unnamed)
}

/// The position a pass gates its server at, or `None` when the language has
/// nothing to ask about. Prefers a use of an imported name; falls back to the
/// first query's own position, which no cross-file answer depends on.
pub(crate) fn readiness_probe(plan: &Plan) -> Option<Position> {
    let first = plan.queries.first()?;
    Some(plan.probe.clone().unwrap_or_else(|| Position {
        path: first.path.clone(),
        line: first.line,
        character: first.character,
    }))
}

/// Every selected file's text, keyed by `(language, root-relative path)`: what
/// a server pass sends as the authoritative content of a document.
pub(crate) fn texts(by_language: &ByLanguage) -> BTreeMap<(String, Utf8PathBuf), String> {
    by_language
        .iter()
        .flat_map(|(language, symbols)| {
            symbols
                .files
                .iter()
                .map(move |(path, (text, _))| ((language.clone(), path.clone()), text.clone()))
        })
        .collect()
}

pub(crate) fn read_text(source: &SourceTree, path: &Utf8Path) -> Result<String, SymbolError> {
    let bytes = source.read(path).map_err(|e| SymbolError::Read {
        path: path.to_owned(),
        cause: e.to_string(),
    })?;
    String::from_utf8(bytes).map_err(|e| SymbolError::Read {
        path: path.to_owned(),
        cause: e.to_string(),
    })
}

/// First whole-identifier occurrence of the declaration's name inside its span:
/// the declaration's own name, which is what a server query is prepared at.
/// Declaration syntax puts the name before any body, so the first occurrence
/// is the name rather than a use of it.
pub(crate) fn name_offset(text: &str, symbol: &Symbol) -> Option<usize> {
    let name = symbol.name.as_str();
    if name.is_empty() {
        return None;
    }
    let start = usize::try_from(symbol.start).ok()?;
    let end = usize::try_from(symbol.end).ok()?.min(text.len());
    let span = text.get(start..end)?;
    let ident = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    span.match_indices(name).find_map(|(at, _)| {
        let before = span[..at].chars().next_back();
        let after = span[at + name.len()..].chars().next();
        (!before.is_some_and(ident) && !after.is_some_and(ident)).then_some(start + at)
    })
}

/// How many progress lines one server pass emits across its queries.
const PROGRESS_REPORTS: usize = 20;

/// A server pass asks one question per declaration, serially per server, so
/// on a large tree it runs for hours; this reports how far it has got at each
/// twentieth of its queries, which is what separates slow from stuck.
pub(crate) struct QueryProgress<'a> {
    pass: &'static str,
    language: &'a str,
    total: usize,
    done: usize,
    started: std::time::Instant,
}

impl<'a> QueryProgress<'a> {
    pub(crate) fn new(pass: &'static str, language: &'a str, total: usize) -> Self {
        tracing::info!(pass, language, total, "language server pass started");
        Self {
            pass,
            language,
            total,
            done: 0,
            started: std::time::Instant::now(),
        }
    }

    /// Counts one answered query, reporting when it crosses a milestone.
    pub(crate) fn tick(&mut self) {
        self.done += 1;
        if milestone_crossed(self.done, self.total) {
            tracing::info!(
                pass = self.pass,
                language = self.language,
                done = self.done,
                total = self.total,
                elapsed_ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
                "language server pass progress"
            );
        }
    }
}

/// Whether answering query number `done` of `total` crosses one of the
/// [`PROGRESS_REPORTS`] evenly spaced milestones; the last query always does.
fn milestone_crossed(done: usize, total: usize) -> bool {
    if total == 0 || done == 0 || done > total {
        return false;
    }
    let bucket = |n: usize| n * PROGRESS_REPORTS / total;
    done == total || bucket(done) != bucket(done - 1)
}

/// The DEEPEST declaration whose span holds `byte`, by [`ContainmentDepth`].
///
/// Width is only the tie-break containment cannot make. It was the whole rule,
/// and it is a proxy for "innermost" ONLY while spans nest: a split cuts a unit
/// and the unit nested inside it independently, so a parent piece can be
/// narrower than a child it still holds, and every answer sited in that child
/// then lands on the parent.
pub(crate) fn innermost(symbols: &[Symbol], byte: u64) -> Option<&Symbol> {
    symbols
        .iter()
        .filter(|s| s.start <= byte && byte < s.end)
        .min_by_key(|s| (std::cmp::Reverse(s.depth), s.end - s.start))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_model::ArtifactRef;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("example/symbols", "main").expect("artifact")
    }

    fn node_id(segment: &str) -> NodeId {
        hylla_model::NodeIdBuilder::new(&artifact())
            .segment(segment)
            .build()
    }

    fn symbol(name: &str, start: u64, end: u64) -> Symbol {
        nested(name, start, end, 0)
    }

    fn nested(name: &str, start: u64, end: u64, depth: u32) -> Symbol {
        Symbol {
            id: node_id(&format!("{name}-{start}")),
            name: name.to_owned(),
            start,
            end,
            depth,
            queryable: true,
        }
    }

    fn contains(from: &str, to: &str) -> Edge {
        Edge {
            from: node_id(from),
            to: node_id(to),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: hylla_model::Scope::Artifact(artifact()),
            algo_provenance: "test".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            version: hylla_model::SnapshotWindow::open(
                hylla_model::Snapshot::committed(1).expect("committed"),
            ),
            span: None,
        }
    }

    #[test]
    fn name_offset_skips_longer_identifiers_holding_the_name() {
        let text = "pub fn area_sum() {}\npub fn area() {}\n";
        assert_eq!(name_offset(text, &symbol("area", 21, 37)), Some(28));
        assert_eq!(name_offset(text, &symbol("area", 0, 20)), None);
        assert_eq!(name_offset(text, &symbol("area_sum", 0, 20)), Some(7));
    }

    fn reports(total: usize) -> Vec<usize> {
        (1..=total)
            .filter(|&done| milestone_crossed(done, total))
            .collect()
    }

    /// A long pass reports at evenly spaced points and always at its end, so
    /// its log shows movement throughout rather than only on completion.
    #[test]
    fn progress_reports_twenty_evenly_spaced_milestones() {
        let at = reports(12_000);
        assert_eq!(at.len(), PROGRESS_REPORTS);
        assert_eq!(at.first(), Some(&600));
        assert_eq!(at.last(), Some(&12_000));
        assert!(at.windows(2).all(|w| w[1] - w[0] == 600), "{at:?}");
    }

    /// A pass with fewer queries than milestones reports every query, once.
    #[test]
    fn progress_on_a_short_pass_reports_each_query_once() {
        assert_eq!(reports(3), vec![1, 2, 3]);
        assert!(reports(0).is_empty());
        assert!(!milestone_crossed(4, 3));
    }

    #[test]
    fn innermost_prefers_the_deeper_holding_span() {
        let symbols = [
            symbol("a", 0, 100),
            nested("b", 10, 40, 1),
            nested("c", 50, 60, 1),
        ];
        assert_eq!(innermost(&symbols, 20).map(|s| s.start), Some(10));
        assert_eq!(innermost(&symbols, 45).map(|s| s.start), Some(0));
        assert_eq!(innermost(&symbols, 100).map(|s| s.start), None);
    }

    /// A split cuts a unit and the unit nested inside it INDEPENDENTLY, so a
    /// parent piece can be NARROWER than the child it holds. Width then reads
    /// the parent as innermost and the child's calls land on it, mis-levelling
    /// both nodes and re-summarising the wrong one (DL-348 items 2, 3).
    #[test]
    fn a_parent_piece_narrower_than_the_child_it_holds_is_not_the_innermost() {
        let symbols = [nested("outer_1", 100, 150, 1), nested("inner", 120, 400, 2)];
        assert_eq!(
            innermost(&symbols, 130).map(|s| s.start),
            Some(120),
            "byte 130 sits in `inner`, which the parent piece merely overlaps"
        );
    }

    /// Depth is read from the graph's own `contains` edges, through containers
    /// no pass selects: a statement-level node between a unit and its nested
    /// declaration must not flatten the two into one depth.
    #[test]
    fn containment_depth_counts_every_container_above_a_node() {
        let edges = [
            contains("file", "outer"),
            contains("outer", "block"),
            contains("block", "inner"),
        ];
        let depth = ContainmentDepth::of(&edges);
        assert_eq!(depth.of_node(&node_id("outer")), 1);
        assert_eq!(depth.of_node(&node_id("inner")), 3);
        assert_eq!(
            depth.of_node(&node_id("file")),
            0,
            "a root has no container"
        );
    }

    fn facts(path: &str, src: &str) -> FileFacts {
        crate::parser::FileParser::new()
            .extract_linkage_bytes(Utf8Path::new(path), src.as_bytes(), None)
            .expect("parse")
            .expect("a served language has linkage facts")
    }

    /// A file reaching another file ONLY through a path-qualified call carries
    /// no import use, so [`readiness_probe`] falls back to a declaration of the
    /// file's own — which resolves while the workspace is still loading, and
    /// the call hierarchy then answers EMPTY rather than waiting. A fixture
    /// written that way tests cross-file calls against a server that may not
    /// have loaded the project, and its greens are timing.
    ///
    /// The `use` STATEMENT is not the probe either: the position is the later
    /// USE of the imported name.
    #[test]
    fn only_a_use_of_an_imported_name_grounds_a_readiness_probe() {
        let qualified = facts(
            "a.rs",
            "mod helpers;\n\npub fn f() -> u32 {\n    helpers::assist(1)\n}\n",
        );
        assert!(
            first_import_uses([&qualified]).is_empty(),
            "a path-qualified call grounded a probe: {:?}",
            first_import_uses([&qualified])
        );

        let src =
            "use std::mem::take;\n\npub fn g(v: &mut Vec<u32>) -> Vec<u32> {\n    take(v)\n}\n";
        let imported = facts("b.rs", src);
        assert_eq!(
            first_import_uses([&imported])
                .into_iter()
                .collect::<Vec<_>>(),
            vec![(
                Utf8PathBuf::from("b.rs"),
                src.rfind("take(v)").expect("the fixture uses the import")
            )]
        );
    }

    /// A cycle no builder should emit must not hang the pass.
    #[test]
    fn a_containment_cycle_terminates() {
        let depth = ContainmentDepth::of(&[contains("a", "b"), contains("b", "a")]);
        assert_eq!(depth.of_node(&node_id("a")), 2);
    }
}
