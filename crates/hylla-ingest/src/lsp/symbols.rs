//! What a language server is asked about, and what its answers resolve back to.
//!
//! One selection of declared nodes, grouped by language and file, plus the
//! positions that name them: every server pass shares it so two passes can
//! never disagree about which nodes are in the graph or where their names are.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use bage::lsp::{Client, LspError, PositionQuery, SymbolLocation};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{Edge, EdgeFamily, Node, NodeCore, NodeId};
use thiserror::Error;

use crate::embedding::{EmbeddingPlanError, EmbeddingUnits};
use crate::lsp::documents::{Document, Documents};
use crate::lsp::ready::{PassFailure, Probe};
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
    pub(crate) start: u64,
    pub(crate) end: u64,
    /// Where the grammar read its name, inside its span, or before it for a
    /// function expression bound to a name ([`admit_bound_names`]): the
    /// position it is asked about. `None` leaves it unasked.
    pub(crate) name_at: Option<u64>,
    /// Containers standing above it, from [`ContainmentDepth`]: what
    /// [`innermost`] resolves by.
    pub(crate) depth: u32,
    /// Whether this pass ASKS about the symbol. A pass can need a symbol only
    /// to resolve an answer back onto it — an implementing struct is never
    /// itself asked what implements it.
    pub(crate) queryable: bool,
}

/// One declaration's name position: what a pass asks its server about.
#[derive(Debug, Clone)]
pub(crate) struct Query {
    pub(crate) node: NodeId,
    pub(crate) path: Utf8PathBuf,
    /// The file the query is about, as the server is sent it.
    pub(crate) document: Arc<Document>,
    pub(crate) line: u32,
    pub(crate) character: u32,
    /// The declaration's own span. A pass that can read where the server
    /// thinks the answered symbol lives tests it against this, so a reply
    /// about some other symbol is never taken for this one.
    pub(crate) start: u64,
    pub(crate) end: u64,
}

impl Query {
    /// The query's own position, as the readiness gate of a language that has
    /// no planned gate asks it.
    pub(crate) fn probe(&self) -> Probe {
        Probe {
            path: self.path.clone(),
            document: Arc::clone(&self.document),
            line: self.line,
            character: self.character,
        }
    }

    /// The query's own position, as a batched pass sends it.
    pub(crate) fn ask(&self) -> Ask<'_> {
        Ask {
            path: &self.path,
            text: self.document.text(),
            line: self.line,
            character: self.character,
        }
    }
}

/// One language's work: every query, in file and span order.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub(crate) queries: Vec<Query>,
}

impl Plan {
    /// The queries about files `scope` answers for, in the same order.
    pub(crate) fn within(&self, scope: &crate::lsp::session::SessionScope) -> Self {
        Self {
            queries: self
                .queries
                .iter()
                .filter(|q| scope.serves(&q.path))
                .cloned()
                .collect(),
        }
    }
}

/// Declarations of one language, grouped by root-relative file with its text.
#[derive(Default)]
pub(crate) struct LanguageSymbols {
    pub(crate) files: BTreeMap<Utf8PathBuf, (Arc<Document>, Vec<Symbol>)>,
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
        // Each chain is walked once: a node's depth is one more than its
        // parent's, so the walk stops at the first ancestor already known,
        // and a graph of a million nodes costs a million steps, not a million
        // walks to the root.
        let bound = u32::try_from(parent.len()).unwrap_or(u32::MAX);
        let mut depth: HashMap<&NodeId, u32> = HashMap::with_capacity(parent.len());
        let mut chain: Vec<&NodeId> = Vec::new();
        for child in parent.keys() {
            chain.clear();
            let mut at = *child;
            let base = loop {
                if let Some(&known) = depth.get(at) {
                    break Some(known);
                }
                let Some(above) = parent.get(at) else {
                    break Some(0);
                };
                chain.push(at);
                // Bounded by the relation's own size: a containment cycle no
                // builder should emit would otherwise spin here forever. Every
                // node on it reads as deep as the relation is long.
                if chain.len() > parent.len() {
                    break None;
                }
                at = above;
            };
            match base {
                Some(base) => {
                    for (steps, node) in chain.iter().rev().enumerate() {
                        let steps = u32::try_from(steps).unwrap_or(u32::MAX);
                        depth.insert(
                            node,
                            base.saturating_add(steps).saturating_add(1).min(bound),
                        );
                    }
                }
                None => {
                    for node in &chain {
                        depth.insert(node, bound);
                    }
                }
            }
        }
        Self(
            depth
                .into_iter()
                .map(|(node, d)| (node.clone(), d))
                .collect(),
        )
    }

    /// A node no `contains` edge reaches is a root, at depth 0.
    pub(crate) fn of_node(&self, id: &NodeId) -> u32 {
        self.0.get(id).copied().unwrap_or(0)
    }
}

/// Gathers the nodes `select` admits, of every language in `served`, into
/// per-language files carrying their text; `queryable` marks the subset the
/// pass asks its server about, the rest being there to resolve answers onto.
/// `names` holds where the grammar read each declaration's name.
///
/// # Errors
/// [`SymbolError`] naming the node or file that failed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect(
    served: &HashSet<String>,
    units: &EmbeddingUnits,
    documents: &Documents,
    names: &HashMap<NodeId, u64>,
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
                let document = documents.get(&locator.file_path)?;
                files
                    .entry(locator.file_path.clone())
                    .or_insert((document, Vec::new()))
            }
        };
        let (start, end) = (locator.start_byte, locator.end_byte);
        file.1.push(Symbol {
            id: node.core.id.clone(),
            start,
            end,
            name_at: names
                .get(&node.core.id)
                .copied()
                .filter(|at| (start..end).contains(at)),
            depth: depth.of_node(&node.core.id),
            queryable: queryable(units, &node.core).map_err(|e| SymbolError::Units(Box::new(e)))?,
        });
    }
    Ok(by_language)
}

/// One plan per language: every QUERYABLE declaration's name position. Sorts
/// each file's symbols outermost-first, which is what [`innermost`] resolves
/// against. Returns the queryable declarations with no name position, so no
/// position names them to a server.
pub(crate) fn plan(by_language: &mut ByLanguage) -> (BTreeMap<String, Plan>, Vec<NodeId>) {
    let mut unnamed = Vec::new();
    let mut plans: BTreeMap<String, Plan> = BTreeMap::new();
    for (language, symbols) in by_language.iter_mut() {
        let plan = plans.entry(language.clone()).or_default();
        for (path, (document, file_symbols)) in &mut symbols.files {
            file_symbols.sort_by_key(|s| (s.start, std::cmp::Reverse(s.end)));
            for symbol in file_symbols.iter().filter(|s| s.queryable) {
                let position = symbol
                    .name_at
                    .and_then(|at| document.position_at(at as usize).ok());
                match position {
                    Some((line, character)) => plan.queries.push(Query {
                        node: symbol.id.clone(),
                        path: path.clone(),
                        document: Arc::clone(document),
                        line,
                        character,
                        start: symbol.start,
                        end: symbol.end,
                    }),
                    None => unnamed.push(symbol.id.clone()),
                }
            }
        }
    }
    (plans, unnamed)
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

/// How many progress lines one server pass emits across its queries.
const PROGRESS_REPORTS: usize = 20;

/// How many queries a pipelined pass sends before it reports progress: one
/// milestone's worth, and never fewer than the requests it keeps in flight, so
/// a chunk boundary never starves the server.
pub(crate) fn chunk_len(total: usize, in_flight: std::num::NonZeroUsize) -> usize {
    total.div_ceil(PROGRESS_REPORTS).max(in_flight.get())
}

/// A server pass asks one question per declaration, so on a large tree it runs
/// for a long time; this reports how far it has got at each twentieth of its
/// queries, which is what separates slow from stuck.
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

/// One position a pass asks its server about, root-relative.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ask<'a> {
    pub(crate) path: &'a Utf8Path,
    /// The file's text, as the server is sent it.
    pub(crate) text: &'a str,
    pub(crate) line: u32,
    pub(crate) character: u32,
}

/// What a ready server's refusal of one ask means to its pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnRefusal {
    /// The position must resolve, so a refusal is a wrong position or a broken
    /// server: it fails the pass, naming where it was asked.
    Fail,
    /// The server's own word that it cannot follow the name (gopls refuses a
    /// package it cannot find): an empty answer, so the use is reported
    /// unresolved.
    Empty,
}

/// One answer per ask, in the order asked, or the failure that stopped the
/// pass.
pub(crate) type Answers<T> = Result<Vec<Vec<T>>, PassFailure>;

/// Sends `asks` a chunk at a time through `send`, which keeps up to its own
/// in-flight count outstanding on the server, and returns one answer per ask
/// in the order asked.
///
/// Each chunk is checked before the next is sent: the first failure in ask
/// order within it stops the pass, named by [`PassFailure::asked_at`], and no
/// ask of a later chunk goes out. The rest of the failing chunk may already
/// have been sent, since a batch does not stop at a failed answer. A refusal
/// is read per answer, as `on_refusal` says. A chunk answered with more or
/// fewer answers than asks also stops the pass: pairing them up would hand
/// later asks the wrong answers.
pub(crate) fn ask_in_chunks<T>(
    pass: &'static str,
    asks: &[Ask<'_>],
    in_flight: std::num::NonZeroUsize,
    on_refusal: OnRefusal,
    progress: &mut QueryProgress<'_>,
    mut send: impl FnMut(&[Ask<'_>]) -> Vec<Result<Vec<T>, LspError>>,
) -> Answers<T> {
    let mut answers = Vec::with_capacity(asks.len());
    for chunk in asks.chunks(chunk_len(asks.len(), in_flight)) {
        let sent = send(chunk);
        if sent.len() != chunk.len() {
            return Err(PassFailure::Server(LspError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "the {pass} pass sent a batch of {asked} asks from {path} and was \
                     answered {answered} of {asked}",
                    asked = chunk.len(),
                    answered = sent.len(),
                    path = chunk[0].path,
                ),
            ))));
        }
        for (ask, answer) in chunk.iter().zip(sent) {
            answers.push(read_answer(pass, ask, on_refusal, answer)?);
        }
        chunk.iter().for_each(|_| progress.tick());
    }
    Ok(answers)
}

/// One chunk of go-to-definition asks, each file opened at `root`, up to
/// `in_flight` outstanding at once: the `send` of [`ask_in_chunks`] for a
/// definition pass.
pub(crate) fn definition_many(
    client: &mut Client,
    root: &Utf8Path,
    chunk: &[Ask<'_>],
    in_flight: std::num::NonZeroUsize,
) -> Vec<Result<Vec<SymbolLocation>, LspError>> {
    let paths: Vec<Utf8PathBuf> = chunk.iter().map(|ask| root.join(ask.path)).collect();
    let queries: Vec<PositionQuery<'_>> = chunk
        .iter()
        .zip(&paths)
        .map(|(ask, path)| PositionQuery {
            path: path.as_str(),
            content: ask.text,
            line: ask.line,
            character: ask.character,
        })
        .collect();
    client.definition_many(&queries, in_flight)
}

fn read_answer<T>(
    pass: &'static str,
    ask: &Ask<'_>,
    on_refusal: OnRefusal,
    answer: Result<Vec<T>, LspError>,
) -> Result<Vec<T>, PassFailure> {
    match answer {
        Err(LspError::Refused { message, .. }) if on_refusal == OnRefusal::Empty => {
            tracing::debug!(
                pass,
                path = %ask.path,
                line = ask.line,
                character = ask.character,
                %message,
                "a ready server refused a query; the use is reported unresolved"
            );
            Ok(Vec::new())
        }
        answer => answer.map_err(PassFailure::asked_at(
            pass,
            ask.path,
            ask.line,
            ask.character,
        )),
    }
}

/// Gives each declaration with no name inside its own bytes the name its
/// grammar read before them, from `names`: a function expression bound to a
/// name (`const f = () => …`), whose binding stands before the function. A
/// server places such a function at that name, so the calls pass asks about it
/// there and binds a callee found there to it ([`bound_at`]).
pub(crate) fn admit_bound_names(by_language: &mut ByLanguage, names: &HashMap<NodeId, u64>) {
    for language in by_language.values_mut() {
        for (_, file_symbols) in language.files.values_mut() {
            for symbol in file_symbols.iter_mut().filter(|s| s.name_at.is_none()) {
                symbol.name_at = names
                    .get(&symbol.id)
                    .copied()
                    .filter(|at| *at < symbol.start);
            }
        }
    }
}

/// The declaration whose name was read at `byte`, before its own bytes: a
/// function expression bound to a name, given that name by
/// [`admit_bound_names`]. A name inside a declaration's bytes is found by
/// [`innermost`].
pub(crate) fn bound_at(symbols: &[Symbol], byte: u64) -> Option<&Symbol> {
    symbols
        .iter()
        .find(|s| byte < s.start && s.name_at == Some(byte))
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
            start,
            end,
            name_at: None,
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

    fn refused() -> LspError {
        LspError::Refused {
            method: "textDocument/definition".to_owned(),
            code: Some(0),
            message: "no identifier found".to_owned(),
        }
    }

    fn closed() -> LspError {
        LspError::Closed {
            method: "textDocument/definition".to_owned(),
        }
    }

    /// A declaration with no name inside its own bytes takes the name its
    /// grammar read before them (a function expression's binding); a name
    /// inside them stays, and a declaration with no name read stays unnamed.
    #[test]
    fn a_function_bound_to_a_name_takes_that_name() {
        let bound = nested("bound", 20, 40, 1);
        let mut own = nested("own", 50, 90, 1);
        own.name_at = Some(59);
        let unnamed = nested("unnamed", 100, 120, 1);
        let names = HashMap::from([(bound.id.clone(), 6), (own.id.clone(), 59)]);
        let mut language = LanguageSymbols::default();
        language.files.insert(
            Utf8PathBuf::from("a.ts"),
            (
                Arc::new(Document::new(String::new())),
                vec![bound, own, unnamed],
            ),
        );
        let mut by_language = ByLanguage::from([("typescript".to_owned(), language)]);
        admit_bound_names(&mut by_language, &names);
        let named: Vec<Option<u64>> = by_language["typescript"].files[Utf8Path::new("a.ts")]
            .1
            .iter()
            .map(|s| s.name_at)
            .collect();
        assert_eq!(named, vec![Some(6), Some(59), None]);
    }

    /// Ten asks, one per line of one file; with four in flight they go in
    /// chunks of four, four and two.
    fn ten_asks(text: &str) -> Vec<Ask<'_>> {
        (0..10)
            .map(|line| Ask {
                path: Utf8Path::new("src/lib.rs"),
                text,
                line,
                character: 4,
            })
            .collect()
    }

    /// A failure planted at the ask on a given line.
    type Planted = (u32, fn() -> LspError);

    /// Answers each ask with its own line, except the planted outcomes; and
    /// records every ask sent.
    fn answering<'s>(
        sent: &'s mut Vec<u32>,
        planted: &'s [Planted],
    ) -> impl FnMut(&[Ask<'_>]) -> Vec<Result<Vec<u32>, LspError>> + 's {
        move |chunk| {
            chunk
                .iter()
                .map(|ask| {
                    sent.push(ask.line);
                    planted
                        .iter()
                        .find(|(at, _)| *at == ask.line)
                        .map_or(Ok(vec![ask.line]), |(_, error)| Err(error()))
                })
                .collect()
        }
    }

    const FOUR: std::num::NonZeroUsize = std::num::NonZeroUsize::new(4).unwrap();

    #[test]
    fn every_answer_comes_back_in_the_order_asked() {
        let asks = ten_asks("x");
        let mut sent = Vec::new();
        let mut progress = QueryProgress::new("test", "rust", asks.len());
        let answers = ask_in_chunks(
            "test",
            &asks,
            FOUR,
            OnRefusal::Fail,
            &mut progress,
            answering(&mut sent, &[]),
        )
        .expect("no failure");
        assert_eq!(answers, (0..10).map(|n| vec![n]).collect::<Vec<_>>());
        assert_eq!(sent, (0..10).collect::<Vec<_>>());
    }

    /// The stop rule: a refusal planted at ask 5 is the failure named, ahead
    /// of a later failure in the same chunk, and no ask of the next chunk is
    /// sent.
    #[test]
    fn a_refusal_stops_the_pass_before_the_next_chunk() {
        let asks = ten_asks("x");
        let mut sent = Vec::new();
        let mut progress = QueryProgress::new("test", "rust", asks.len());
        let planted: [Planted; 2] = [(5, refused), (6, closed)];
        let failure = ask_in_chunks(
            "declared bodies",
            &asks,
            FOUR,
            OnRefusal::Fail,
            &mut progress,
            answering(&mut sent, &planted),
        )
        .expect_err("the refusal fails the pass");
        match &failure {
            PassFailure::Refused {
                pass, path, line, ..
            } => {
                assert_eq!(*pass, "declared bodies");
                assert_eq!(path, Utf8Path::new("src/lib.rs"));
                assert_eq!(*line, 5);
            }
            other => panic!("expected the refusal at ask 5, got {other:?}"),
        }
        assert_eq!(
            sent,
            (0..8).collect::<Vec<_>>(),
            "chunk three is never sent"
        );
    }

    /// Where a refusal is the server's own "none", it is an empty answer and
    /// the pass goes on; any other failure still stops it.
    #[test]
    fn a_refusal_read_as_none_is_an_empty_answer() {
        let asks = ten_asks("x");
        let mut sent = Vec::new();
        let mut progress = QueryProgress::new("test", "rust", asks.len());
        let planted: [Planted; 1] = [(5, refused)];
        let answers = ask_in_chunks(
            "imports",
            &asks,
            FOUR,
            OnRefusal::Empty,
            &mut progress,
            answering(&mut sent, &planted),
        )
        .expect("a refusal is none");
        assert!(answers[5].is_empty());
        assert_eq!(answers[6], vec![6]);
        assert_eq!(sent.len(), 10);

        let mut sent = Vec::new();
        let planted: [Planted; 1] = [(1, closed)];
        let failure = ask_in_chunks(
            "imports",
            &asks,
            FOUR,
            OnRefusal::Empty,
            &mut progress,
            answering(&mut sent, &planted),
        )
        .expect_err("a closed server fails the pass");
        assert!(
            matches!(failure, PassFailure::Server(LspError::Closed { .. })),
            "{failure:?}"
        );
        assert_eq!(sent, (0..4).collect::<Vec<_>>());
    }

    /// A batch that comes back with fewer answers than asks fails the pass,
    /// naming the shortfall, and no ask of the next chunk is sent: zipping
    /// would give later asks the wrong answers or none.
    #[test]
    fn a_batch_answering_fewer_than_asked_fails_the_pass() {
        let asks = ten_asks("x");
        let mut sent = Vec::new();
        let mut progress = QueryProgress::new("test", "rust", asks.len());
        let mut answer = answering(&mut sent, &[]);
        let failure = ask_in_chunks(
            "imports",
            &asks,
            FOUR,
            OnRefusal::Fail,
            &mut progress,
            |chunk| {
                let mut answers = answer(chunk);
                if chunk[0].line == 4 {
                    answers.pop();
                }
                answers
            },
        )
        .expect_err("a short batch fails the pass");
        assert!(
            matches!(failure, PassFailure::Server(LspError::Io(_))),
            "{failure:?}"
        );
        assert!(failure.to_string().contains("answered 3 of 4"), "{failure}");
        drop(answer);
        assert_eq!(
            sent,
            (0..8).collect::<Vec<_>>(),
            "chunk three is never sent"
        );
    }

    /// A query is asked where the grammar read the name, and a declaration
    /// with no such position inside its span is reported unnamed, never asked
    /// at a guess.
    #[test]
    fn a_query_is_asked_at_the_name_the_grammar_read() {
        let text = "pub fn area_sum() {}\npub fn area() {}\n";
        let mut named = symbol("area", 21, 37);
        named.name_at = Some(28);
        let unnamed = symbol("area_sum", 0, 20);
        let mut by_language = ByLanguage::new();
        by_language
            .entry("rust".to_owned())
            .or_default()
            .files
            .insert(
                Utf8PathBuf::from("lib.rs"),
                (
                    Arc::new(Document::new(text.to_owned())),
                    vec![unnamed.clone(), named.clone()],
                ),
            );
        let (plans, unasked) = plan(&mut by_language);
        let queries = &plans["rust"].queries;
        assert_eq!(queries.len(), 1);
        assert_eq!((queries[0].line, queries[0].character), (1, 7));
        assert_eq!(queries[0].node, named.id);
        assert_eq!(unasked, vec![unnamed.id]);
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
    /// both nodes and re-summarising the wrong one.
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

    /// A cycle no builder should emit must not hang the pass.
    #[test]
    fn a_containment_cycle_terminates() {
        let depth = ContainmentDepth::of(&[contains("a", "b"), contains("b", "a")]);
        assert_eq!(depth.of_node(&node_id("a")), 2);
        let into =
            ContainmentDepth::of(&[contains("a", "b"), contains("b", "a"), contains("a", "x")]);
        assert_eq!(
            into.of_node(&node_id("x")),
            3,
            "a node below a cycle reads as deep as the relation"
        );
    }

    /// Every node of a deep, branching tree gets its own depth, whichever
    /// order its chains are walked in: a depth read off an ancestor already
    /// known is the same as one walked to the root.
    #[test]
    fn containment_depth_of_every_node_of_a_deep_branching_tree() {
        let mut edges = Vec::new();
        for level in 0..60 {
            edges.push(contains(&format!("n{level}"), &format!("n{}", level + 1)));
            edges.push(contains(&format!("n{level}"), &format!("leaf{level}")));
        }
        edges.reverse();
        let depth = ContainmentDepth::of(&edges);
        for level in 0..60u32 {
            assert_eq!(
                depth.of_node(&node_id(&format!("n{}", level + 1))),
                level + 1
            );
            assert_eq!(depth.of_node(&node_id(&format!("leaf{level}"))), level + 1);
        }
        assert_eq!(depth.of_node(&node_id("n0")), 0);
    }
}
