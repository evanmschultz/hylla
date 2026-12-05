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
    /// Where the grammar read its name, inside its span, or its
    /// [`Symbol::binding`] where a server places it there
    /// ([`admit_bound_names`]): the position it is asked about. `None` leaves
    /// it unasked.
    pub(crate) name_at: Option<u64>,
    /// Where the grammar read the name of a function expression's binding,
    /// before its own bytes (`const f = () => …`): where a server places it, as a
    /// callee or a definition ([`bound_at`]). `None` for a declaration that
    /// spells its own name.
    pub(crate) binding: Option<u64>,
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
            binding: binding_of(names, &node.core.id, start),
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
///
/// A server that goes silent stops bage's batch about one `query_deadline`
/// after its last answer, when the call timeout is at least the query
/// deadline: the ask that ran out ends as `QueryDeadline`, every other
/// unfinished ask as `BatchStopped`, or as the transport error when bage
/// cannot write its cancel. The pass then fails with that deadline, at the
/// ask that really ran out ([`ran_out`]), never with the stop of a retried
/// ask before it, and no later chunk is sent.
pub(crate) fn ask_in_chunks<T>(
    pass: &'static str,
    asks: &[Ask<'_>],
    in_flight: std::num::NonZeroUsize,
    on_refusal: OnRefusal,
    progress: &mut QueryProgress<'_>,
    mut send: impl FnMut(&[Ask<'_>]) -> Vec<Result<Vec<T>, LspError>>,
) -> Answers<T> {
    let len = chunk_len(asks.len(), in_flight);
    ask_in_batches(pass, asks, len, on_refusal, progress, &mut send)
}

/// Sends `asks` as [`ask_in_chunks`] does, under one more rule: of the asks
/// that share a group in `groups` (one per ask; an ask past its end is in no
/// group), only the first goes out until it has been answered.
///
/// A group is the asks inside one macro call. A server answers the first of
/// them only once it has expanded the call, which for a large macro takes
/// minutes, and every other ask of the call waits on that same expansion:
/// sent together they would fill every slot with one wait. So each chunk
/// leads with the first ask of up to half as many groups as there are slots,
/// and fills the rest with asks that wait on no expansion; the rest of a
/// group goes out in a later chunk, to a server that has expanded its call.
/// A slow first ask holds one slot and its chunk's end, and no chunk is longer
/// than [`chunk_len`], so a silent server fails the pass as soon as it does
/// with no groups, and progress is reported as often. Answers come back in the
/// order of `asks`; a failure stops the pass at the first failed ask in the
/// order sent. With no group of two asks or more, this is [`ask_in_chunks`].
pub(crate) fn ask_grouped<T>(
    pass: &'static str,
    asks: &[Ask<'_>],
    groups: &[Option<usize>],
    in_flight: std::num::NonZeroUsize,
    on_refusal: OnRefusal,
    progress: &mut QueryProgress<'_>,
    mut send: impl FnMut(&[Ask<'_>]) -> Vec<Result<Vec<T>, LspError>>,
) -> Answers<T> {
    let len = chunk_len(asks.len(), in_flight);
    let Some(chunks) = grouped_chunks(asks.len(), groups, len, in_flight) else {
        return ask_in_chunks(pass, asks, in_flight, on_refusal, progress, send);
    };
    let mut answers: Vec<Option<Vec<T>>> = asks.iter().map(|_| None).collect();
    for chunk in chunks {
        let picked: Vec<Ask<'_>> = chunk.iter().map(|&at| asks[at]).collect();
        let got = ask_in_batches(pass, &picked, picked.len(), on_refusal, progress, &mut send)?;
        for (at, answer) in chunk.into_iter().zip(got) {
            answers[at] = Some(answer);
        }
    }
    Ok(answers
        .into_iter()
        .map(|answer| answer.expect("every ask is in one chunk"))
        .collect())
}

/// The chunks [`ask_grouped`] sends, as indices into its `asks` asks: each
/// ask once, no chunk longer than `len`. `None` when no group holds two asks.
///
/// A chunk takes, in this order: the first ask of up to half of `in_flight`
/// groups not yet asked; the rest of each group whose first went out in an
/// earlier chunk; every ask of no group, or of a group of one; and last, when
/// nothing else is left to send, more first asks.
fn grouped_chunks(
    asks: usize,
    groups: &[Option<usize>],
    len: usize,
    in_flight: std::num::NonZeroUsize,
) -> Option<Vec<Vec<usize>>> {
    use std::collections::VecDeque;
    use std::collections::hash_map::Entry;

    let group = |at: usize| groups.get(at).copied().flatten();
    let mut size: HashMap<usize, usize> = HashMap::new();
    for at in 0..asks {
        if let Some(group) = group(at) {
            *size.entry(group).or_default() += 1;
        }
    }
    if size.values().all(|&n| n < 2) {
        return None;
    }
    let (mut leads, mut plain) = (VecDeque::new(), VecDeque::new());
    let mut held: HashMap<usize, Vec<usize>> = HashMap::new();
    for at in 0..asks {
        match group(at).filter(|group| size[group] > 1) {
            None => plain.push_back(at),
            Some(group) => match held.entry(group) {
                Entry::Vacant(entry) => {
                    entry.insert(Vec::new());
                    leads.push_back(at);
                }
                Entry::Occupied(mut entry) => entry.get_mut().push(at),
            },
        }
    }
    let len = len.max(1);
    let cold = (in_flight.get() / 2).clamp(1, len);
    let fill = |from: &mut VecDeque<usize>, chunk: &mut Vec<usize>, upto: usize| {
        while chunk.len() < upto {
            let Some(at) = from.pop_front() else { break };
            chunk.push(at);
        }
    };
    let mut ready = VecDeque::new();
    let mut chunks = Vec::new();
    while !(leads.is_empty() && ready.is_empty() && plain.is_empty()) {
        let mut chunk = Vec::with_capacity(len);
        fill(&mut leads, &mut chunk, cold);
        fill(&mut ready, &mut chunk, len);
        fill(&mut plain, &mut chunk, len);
        fill(&mut leads, &mut chunk, len);
        for &at in &chunk {
            if let Some(rest) = group(at).and_then(|group| held.remove(&group)) {
                ready.extend(rest);
            }
        }
        chunks.push(chunk);
    }
    Some(chunks)
}

/// Sends `asks` `len` at a time through `send`, as [`ask_in_chunks`] says.
fn ask_in_batches<T>(
    pass: &'static str,
    asks: &[Ask<'_>],
    len: usize,
    on_refusal: OnRefusal,
    progress: &mut QueryProgress<'_>,
    send: &mut impl FnMut(&[Ask<'_>]) -> Vec<Result<Vec<T>, LspError>>,
) -> Answers<T> {
    let mut answers = Vec::with_capacity(asks.len());
    for chunk in asks.chunks(len.max(1)) {
        let sent = send(chunk);
        if sent.len() != chunk.len() {
            return Err(PassFailure::Server(short_batch(
                pass,
                chunk[0].path,
                chunk.len(),
                sent.len(),
            )));
        }
        let mut sent = sent;
        for (index, ask) in chunk.iter().enumerate() {
            let answer = std::mem::replace(&mut sent[index], Ok(Vec::new()));
            match read_answer(pass, ask, on_refusal, answer) {
                Ok(found) => answers.push(found),
                Err(PassFailure::Server(error)) => {
                    let (at, error) = ran_out(error, &mut sent);
                    let ask = at.map_or(ask, |at| &chunk[at]);
                    return Err(PassFailure::asked_at(
                        pass,
                        ask.path,
                        ask.line,
                        ask.character,
                    )(error));
                }
                Err(failure) => return Err(failure),
            }
        }
        chunk.iter().for_each(|_| progress.tick());
    }
    Ok(answers)
}

/// The failure of a batch of `asked` asks, the first about `path`, that came
/// back with `answered` answers: pairing them up would hand an ask another
/// ask's answer, or none.
pub(crate) fn short_batch(
    pass: &str,
    path: impl std::fmt::Display,
    asked: usize,
    answered: usize,
) -> LspError {
    LspError::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!(
            "the {pass} pass sent a batch of {asked} asks from {path} and was answered \
             {answered} of {asked}"
        ),
    ))
}

/// Opens at `root` each distinct document of `documents` (root-relative
/// path and text) the server does not already hold with that text, before a
/// pass's first ask goes out.
///
/// rust-analyzer answers an ask inside a big macro call only once it has
/// expanded the call, and each document message it reads meanwhile makes it
/// start the expansion over: opened one ask at a time, the pass's own opens
/// could keep such an ask from ever ending. Opened first, no ask of the pass
/// sends one, since bage opens an ask's document only when the server does
/// not hold that text already.
pub(crate) fn open_first<'d>(
    client: &mut Client,
    root: &Utf8Path,
    documents: impl IntoIterator<Item = (&'d Utf8Path, &'d str)>,
) -> Result<(), LspError> {
    let mut opened: HashSet<&Utf8Path> = HashSet::new();
    for (path, text) in documents {
        if opened.insert(path) {
            client.ensure_open(root.join(path).as_str(), text)?;
        }
    }
    Ok(())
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

/// The ask a failed batch reports, when `error` failed one of `batch`, a
/// batch's answers in the order it was sent.
///
/// When a silent server lets one ask of a batch run out its deadline, bage
/// stops the batch: that ask ends as `QueryDeadline`, and every ask not
/// finished ends as `BatchStopped`, naming it by its index `at` in the
/// batch. An ask that was retried can end that way before the ask that ran
/// out, so the first failure in ask order may be a bystander. For a
/// `BatchStopped` this gives the ask that ran out: its index and its own
/// failure, when `batch` holds that very deadline at `at`; else no index and
/// bage's copy of the deadline, which names the method and file itself, for a
/// `batch` that is not bage's list. Any other failure comes back as it is.
pub(crate) fn ran_out<T>(
    error: LspError,
    batch: &mut [Result<Vec<T>, LspError>],
) -> (Option<usize>, LspError) {
    let LspError::BatchStopped { at, cause, .. } = error else {
        return (None, error);
    };
    let held = matches!(
        (batch.get(at), cause.as_ref()),
        (
            Some(Err(LspError::QueryDeadline { method, path, after, last })),
            LspError::QueryDeadline {
                method: cause_method,
                path: cause_path,
                after: cause_after,
                last: cause_last,
            },
        ) if method == cause_method
            && path == cause_path
            && after == cause_after
            && last == cause_last
    );
    match batch
        .get_mut(at)
        .filter(|_| held)
        .map(|answer| std::mem::replace(answer, Ok(Vec::new())))
    {
        Some(Err(own)) => (Some(at), own),
        _ => (None, *cause),
    }
}

/// A node whose name the grammar read inside its own bytes: its file, where
/// that name starts, and its span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NamedSpan<'n> {
    pub(crate) path: &'n Utf8Path,
    pub(crate) at: u64,
    pub(crate) start: u64,
    pub(crate) end: u64,
}

/// Each of `nodes` whose name (`names`) lies inside its own bytes. A name read
/// before a node's bytes is a binding's (`const f = () => …`): only the calls
/// pass asks a server about it, and only where [`admit_bound_names`] admits it.
pub(crate) fn named_inside<'n>(
    nodes: &'n [Node],
    names: &'n HashMap<NodeId, u64>,
) -> impl Iterator<Item = NamedSpan<'n>> + 'n {
    nodes.iter().filter_map(|node| {
        let locator = node.core.locator.as_ref()?;
        let at = *names.get(&node.core.id)?;
        (locator.start_byte..locator.end_byte)
            .contains(&at)
            .then_some(NamedSpan {
                path: &locator.file_path,
                at,
                start: locator.start_byte,
                end: locator.end_byte,
            })
    })
}

/// Asks about each function expression bound to a name (its
/// [`Symbol::binding`], `const f = () => …`) at that name, as its
/// [`Symbol::name_at`], only where its server places a call item there
/// ([`placed_at_binding`]). A function not asked stays unnamed; a callee a
/// server places at its binding is still that function ([`bound_at`]).
///
/// The declaration that binds it is one of `declared` whose bytes hold the
/// name and the function: a variable declaration or a class field named at the
/// binding, or a `const` list whose later declarator it is ([`Binders`]). An
/// object key or an assignment binds through no such declaration, so it is
/// never asked.
pub(crate) fn admit_bound_names<'d>(
    by_language: &mut ByLanguage,
    declared: impl IntoIterator<Item = NamedSpan<'d>>,
) {
    let mut binders: HashMap<Utf8PathBuf, Binders> = HashMap::new();
    for language in by_language.values() {
        for (path, (_, file_symbols)) in &language.files {
            if file_symbols.iter().any(|s| s.binding.is_some()) {
                binders.entry(path.clone()).or_default();
            }
        }
    }
    for named in declared {
        if let Some(file) = binders.get_mut(named.path) {
            file.add(named);
        }
    }
    for language in by_language.values_mut() {
        for (path, (document, file_symbols)) in &mut language.files {
            let Some(file) = binders.get(path) else {
                continue;
            };
            for (index, at) in file.admitted(document.text(), file_symbols) {
                file_symbols[index].name_at = Some(at);
            }
        }
    }
}

/// The name `names` holds for `id` when it stands before `start`, the
/// node's own bytes: the binding of a function expression (`const f = () => …`).
pub(crate) fn binding_of(names: &HashMap<NodeId, u64>, id: &NodeId, start: u64) -> Option<u64> {
    names.get(id).copied().filter(|at| *at < start)
}

/// A declaration named inside its own bytes: where its name starts, and its
/// span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Declared {
    named: u64,
    start: u64,
    end: u64,
}

impl Declared {
    fn holds(&self, start: u64, end: u64) -> bool {
        self.start <= start && end <= self.end
    }
}

/// The declarations of one file named inside their own bytes, indexed so each
/// bound function finds its binder at a cost that does not grow with the
/// file: a minified file binds thousands of functions in one object or one
/// `const` list.
#[derive(Debug, Default)]
struct Binders {
    /// Each declaration's span, by where its name starts.
    by_name: HashMap<u64, Vec<Declared>>,
    /// Every declaration; only a `const` one holds later declarators.
    spans: Vec<Declared>,
}

impl Binders {
    fn add(&mut self, named: NamedSpan<'_>) {
        let declared = Declared {
            named: named.at,
            start: named.start,
            end: named.end,
        };
        self.by_name.entry(named.at).or_default().push(declared);
        self.spans.push(declared);
    }

    /// Each of `symbols` asked about at its binding, by index, with that
    /// binding.
    ///
    /// A binding that does not read `name =` (an object key reads `name:`) is
    /// rejected before any lookup. The binder is then the narrowest
    /// declaration named at the binding that holds the function. With none, it
    /// is the narrowest `const` declaration holding both whose list the
    /// binding is a later declarator of (`const a = 1, f = () => …`): each list
    /// is scanned once, from its first name to its last bound name
    /// ([`DeclaratorList`]).
    fn admitted(&self, text: &str, symbols: &[Symbol]) -> Vec<(usize, u64)> {
        let unit_ends = unit_ends(symbols);
        let unit_end = |index: usize| unit_ends.get(&index).copied().unwrap_or(symbols[index].end);
        let mut admitted = Vec::new();
        let mut later = Vec::new();
        for (index, symbol) in symbols.iter().enumerate() {
            let Some(at) = symbol.binding else {
                continue;
            };
            if !reads_assigned(text, at, symbol.start) {
                continue;
            }
            let exact = self
                .by_name
                .get(&at)
                .into_iter()
                .flatten()
                .filter(|d| d.holds(at, symbol.end))
                .min_by_key(|d| d.end - d.start);
            match exact {
                Some(binder) => {
                    if placed_at_binding(text, binder.start, at, symbol.start, unit_end(index)) {
                        admitted.push((index, at));
                    }
                }
                None => later.push((at, index)),
            }
        }
        if later.is_empty() {
            return admitted;
        }
        later.sort_unstable();
        let mut consts: Vec<Declared> = self
            .spans
            .iter()
            .copied()
            .filter(|d| is_const_declaration(text, d.start))
            .collect();
        consts.sort_unstable_by_key(|d| (d.start, std::cmp::Reverse(d.end)));
        // Declarations nest, so those open at a byte form a stack, the
        // narrowest on top: one sweep in byte order finds every holder.
        let mut open: Vec<Declared> = Vec::new();
        let mut next = consts.iter().peekable();
        let mut held: Vec<(Declared, u64, usize)> = Vec::new();
        for &(at, index) in &later {
            while let Some(&declared) = next.next_if(|d| d.start <= at) {
                while open.last().is_some_and(|top| top.end <= declared.start) {
                    open.pop();
                }
                open.push(declared);
            }
            while open.last().is_some_and(|top| top.end <= at) {
                open.pop();
            }
            let end = symbols[index].end;
            if let Some(&binder) = open.iter().rev().find(|d| d.named < at && d.holds(at, end)) {
                held.push((binder, at, index));
            }
        }
        held.sort_by_key(|&(binder, at, _)| (binder.start, binder.end, at));
        for list in held.chunk_by(|(a, _, _), (b, _, _)| a == b) {
            let binder = list[0].0;
            let mut scan = DeclaratorList::from(binder.named);
            for &(_, at, index) in list {
                let symbol = &symbols[index];
                if scan.later_declarator(text, at)
                    && placed_at_binding(text, binder.start, at, symbol.start, unit_end(index))
                {
                    admitted.push((index, at));
                }
            }
        }
        admitted
    }
}

/// Where the whole unit ends of each bound symbol that heads a split unit,
/// by index: the end of the last piece of it ([`split_run`]). A head piece
/// ends where the next piece starts, so the text after its own end is that
/// piece's and says nothing about whether the function is wrapped. Each piece
/// is walked once, by its own head.
fn unit_ends(symbols: &[Symbol]) -> HashMap<usize, u64> {
    let heads: Vec<(usize, &str)> = symbols
        .iter()
        .enumerate()
        .filter(|(_, symbol)| symbol.binding.is_some())
        .filter_map(|(index, symbol)| Some((index, symbol.id.as_str().strip_suffix("_0")?)))
        .collect();
    if heads.is_empty() {
        return HashMap::new();
    }
    let by_id: HashMap<&str, PieceSpan<'_>> = symbols
        .iter()
        .map(|symbol| (symbol.id.as_str(), piece_span(symbol)))
        .collect();
    heads
        .into_iter()
        .map(|(index, unit)| {
            let end = split_run(&by_id, unit)
                .last()
                .map_or(symbols[index].end, |&(_, _, end, _)| end);
            (index, end)
        })
        .collect()
}

/// One unit as [`split_run`] reads it: its id, its span, and whether it
/// carries a name (a name inside its bytes, or a binding before them).
pub(crate) type PieceSpan<'u> = (&'u NodeId, u64, u64, bool);

/// A [`Symbol`] as [`split_run`] reads it.
pub(crate) fn piece_span(symbol: &Symbol) -> PieceSpan<'_> {
    (
        &symbol.id,
        symbol.start,
        symbol.end,
        symbol.name_at.is_some() || symbol.binding.is_some(),
    )
}

/// The pieces of the split unit `unit`, in byte order, from its `_0`; empty
/// when `by_id` holds no `_0`.
///
/// A split names its pieces `_0`, `_1`, … ([`NodeId::piece`]) and they tile
/// the unit's bytes, so a piece starts where the one before it ends. The name
/// of a split unit stands on one piece only, the one that holds it, so a
/// second named sibling is a real item spelled `x_1`, not a piece.
fn split_run<'u>(by_id: &HashMap<&str, PieceSpan<'u>>, unit: &str) -> Vec<PieceSpan<'u>> {
    let Some(&head) = by_id.get(format!("{unit}_0").as_str()) else {
        return Vec::new();
    };
    let mut run = vec![head];
    let (mut end, mut named) = (head.2, head.3);
    for ordinal in 1_u32.. {
        match by_id.get(format!("{unit}_{ordinal}").as_str()) {
            Some(&piece) if piece.1 == end && !(named && piece.3) => {
                end = piece.2;
                named |= piece.3;
                run.push(piece);
            }
            _ => break,
        }
    }
    run
}

/// Every piece of the split unit `bound` is a piece of, in byte order, or
/// `bound` alone when no split cut it ([`split_run`]).
///
/// A dependency on a split unit is a dependency on all of its bytes: each pass
/// that binds an edge's target to a unit makes one edge to each of these.
pub(crate) fn pieces_of<U>(
    units: &[U],
    bound: &NodeId,
    span: impl Fn(&U) -> PieceSpan<'_>,
) -> Vec<NodeId> {
    let whole = || vec![bound.clone()];
    let Some((unit, ordinal)) = bound.as_str().rsplit_once('_') else {
        return whole();
    };
    if ordinal.is_empty() || !ordinal.bytes().all(|b| b.is_ascii_digit()) {
        return whole();
    }
    let by_id: HashMap<&str, PieceSpan<'_>> = units
        .iter()
        .map(span)
        .filter(|(id, ..)| {
            id.as_str()
                .strip_prefix(unit)
                .is_some_and(|rest| rest.starts_with('_'))
        })
        .map(|piece| (piece.0.as_str(), piece))
        .collect();
    let run = split_run(&by_id, unit);
    if run.len() > 1 && run.iter().any(|(id, ..)| *id == bound) {
        run.into_iter().map(|(id, ..)| id.clone()).collect()
    } else {
        whole()
    }
}

/// `pieces` of one split unit less each one whose span holds `at`, a byte of
/// the edge's source in the same file. A unit nested in a piece is held by
/// that piece, and a dependency on its own container would make the
/// container wait on its member's summary. `None`, or a unit no split cut,
/// keeps every piece.
pub(crate) fn outside<U>(
    pieces: Vec<NodeId>,
    units: &[U],
    at: Option<u64>,
    span: impl Fn(&U) -> PieceSpan<'_>,
) -> Vec<NodeId> {
    let Some(at) = at.filter(|_| pieces.len() > 1) else {
        return pieces;
    };
    let holding: HashSet<&NodeId> = units
        .iter()
        .map(span)
        .filter(|&(id, start, end, _)| (start..end).contains(&at) && pieces.contains(id))
        .map(|(id, ..)| id)
        .collect();
    pieces
        .iter()
        .filter(|piece| !holding.contains(piece))
        .cloned()
        .collect()
}

/// Whether the declaration starting at `start` is a `const` one, behind
/// `export` or `declare`: the only list whose later declarators a server
/// places items at.
fn is_const_declaration(text: &str, start: u64) -> bool {
    let Some(mut rest) = usize::try_from(start)
        .ok()
        .and_then(|start| text.get(start..))
    else {
        return false;
    };
    for modifier in ["export", "declare"] {
        if let Some(after) = strip_word(rest, modifier) {
            rest = after.trim_start();
        }
    }
    strip_word(rest, "const").is_some()
}

/// `text` after `word` when it starts with that whole word.
fn strip_word<'t>(text: &'t str, word: &str) -> Option<&'t str> {
    text.strip_prefix(word)
        .filter(|rest| !rest.starts_with(is_name_char))
}

/// The length of the name `text` starts with.
fn name_len(text: &str) -> usize {
    text.find(|c: char| !is_name_char(c)).unwrap_or(text.len())
}

/// Whether the text from a binding name at `at` to its function at `start`
/// reads `name =`, past a type and comments. An object key reads `name:`.
fn reads_assigned(text: &str, at: u64, start: u64) -> bool {
    let named = usize::try_from(at)
        .ok()
        .zip(usize::try_from(start).ok())
        .and_then(|(at, start)| text.get(at..start));
    named.is_some_and(|named| {
        let name = name_len(named);
        name > 0 && ends_with_past_comments(&named[name..], '=')
    })
}

/// One forward scan of a `const` list, from its first declarator's name, that
/// says of each bound name, in byte order, whether it is a later declarator
/// of the list. Each call scans only from the name before, so a list of N
/// declarators costs O(N) in all.
///
/// A name is a later declarator when the text before it, from the first name,
/// opens no bracket it does not close (`const o = { k: … }` keeps one open)
/// and ends with a comma ([`ends_with_past_comments`]). This is a text scan,
/// not a parse: a bracket or `//` inside a string, a regular expression or a
/// comment is read as code. Then a later declarator is missed and not asked
/// (`const a = ")", f = …`), or a name that is no declarator reads as one and
/// is asked in vain (`const a = c ? ", //" : h = …`). Neither makes an edge:
/// an answer only names a unit when its item stands at the asked position or
/// inside the unit.
#[derive(Debug)]
struct DeclaratorList {
    from: u64,
    depth: u32,
    broken: bool,
}

impl DeclaratorList {
    fn from(named: u64) -> Self {
        Self {
            from: named,
            depth: 0,
            broken: false,
        }
    }

    fn later_declarator(&mut self, text: &str, at: u64) -> bool {
        if self.broken {
            return false;
        }
        let between = usize::try_from(self.from)
            .ok()
            .zip(usize::try_from(at).ok())
            .and_then(|(from, at)| text.get(from..at));
        let Some(between) = between else {
            return false;
        };
        for c in between.chars() {
            match c {
                '(' | '[' | '{' => self.depth += 1,
                ')' | ']' | '}' => {
                    let Some(less) = self.depth.checked_sub(1) else {
                        self.broken = true;
                        return false;
                    };
                    self.depth = less;
                }
                _ => {}
            }
        }
        self.from = at;
        self.depth == 0 && ends_with_past_comments(between, ',')
    }
}

/// Whether `text` ends with `last` once trailing whitespace and comments are
/// cut: a comment between a declaration's `=` and its value
/// (`const f = /* c */ () => …`) changes nothing a server reads.
///
/// This is a text scan, not a parse. It cuts from the last `//` of the last
/// line, even one inside a string, so a binding can read as `=` or `,` when
/// the code does not (`const f = (// =\n () => 1)` is asked though wrapped,
/// and finds no item: a gap that is not one). It never makes an edge.
fn ends_with_past_comments(mut text: &str, last: char) -> bool {
    loop {
        text = text.trim_end();
        if text.ends_with(last) {
            return true;
        }
        if let Some(open) = text.strip_suffix("*/").and_then(|rest| rest.rfind("/*")) {
            text = &text[..open];
            continue;
        }
        let line = text.rfind('\n').map_or(0, |at| at + 1);
        match text[line..].find("//") {
            Some(comment) => text = &text[..line + comment],
            None => return false,
        }
    }
}

/// Whether a TypeScript or JavaScript server places a call item at `at`, the
/// binding name of the function expression `start..end`, which the declaration
/// starting at `binder` binds. It places one for a `const` variable and a class
/// field whose value is the function itself, unwrapped, under a plain name,
/// and for a function that spells no name of its own. It places none for a
/// `let` or `var` variable, and none for a wrapped value (`(f)`, `f as T`): asked
/// there, it answers empty and the unit reads as a gap that is not one.
fn placed_at_binding(text: &str, binder: u64, at: u64, start: u64, end: u64) -> bool {
    let at_byte = |byte: u64| usize::try_from(byte).ok();
    let (Some(binder), Some(at), Some(start), Some(end)) =
        (at_byte(binder), at_byte(at), at_byte(start), at_byte(end))
    else {
        return false;
    };
    let (Some(keyword), Some(named), Some(own), Some(after)) = (
        text.get(binder..at),
        text.get(at..start),
        text.get(start..end),
        text.get(end..),
    ) else {
        return false;
    };
    let word = name_len;
    let starts_word = |s: &str, w: &str| strip_word(s, w).is_some();
    if ["let", "var", "using", "await"]
        .iter()
        .any(|w| starts_word(keyword, w))
    {
        return false;
    }
    let name = word(named);
    if name == 0 || named.starts_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    let assigned = ends_with_past_comments(&named[name..], '=');
    let own = own
        .strip_prefix("async")
        .filter(|rest| word(rest) == 0)
        .unwrap_or(own)
        .trim_start();
    let named_itself = own
        .strip_prefix("function")
        .filter(|rest| word(rest) == 0)
        .is_some_and(|rest| word(rest.trim_start().trim_start_matches('*').trim_start()) > 0);
    let after = after.trim_start();
    let wrapped = starts_word(after, "as")
        || starts_word(after, "satisfies")
        || (after.starts_with('!') && !after.starts_with("!="));
    assigned && !named_itself && !wrapped
}

/// A character of a JavaScript identifier.
fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// The declaration a server places at `byte` though its own bytes start
/// after it: a function expression bound to a name, whose
/// [`Symbol::binding`] was read there ([`binding_of`]). A name inside a
/// declaration's bytes is found by [`innermost`].
pub(crate) fn bound_at(symbols: &[Symbol], byte: u64) -> Option<&Symbol> {
    symbols.iter().find(|s| s.binding == Some(byte))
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

/// One file `path` holding `src`, as the parser a freshly seeded store
/// declares and the builder make it, with
/// the documents a pass reads it through; the folder lives as long as the
/// returned guard.
#[cfg(test)]
pub(crate) async fn built_one(
    path: &str,
    src: &str,
) -> (
    tempfile::TempDir,
    Documents,
    crate::builder::code::BuildOutput,
) {
    use hylla_model::{ArtifactRef, Scope, Snapshot};
    let dir = tempfile::TempDir::new().expect("tempdir");
    let root = Utf8Path::from_path(dir.path()).expect("utf8").to_owned();
    std::fs::write(root.join(path), src).expect("write");
    let parsed = crate::testing::shipped_parser()
        .parse_bytes(Utf8Path::new(path), src.as_bytes())
        .expect("parse");
    let artifact = ArtifactRef::new("example/symbols", "main").expect("artifact");
    let store =
        crate::pipeline::StorageNodeLookup::holding(&Scope::Artifact(artifact.clone()), Vec::new())
            .await;
    let built = crate::builder::CodeBuilder::new(&store)
        .build_file(
            &artifact,
            Snapshot::committed(1).expect("snapshot"),
            &parsed,
        )
        .await
        .expect("build");
    let documents = Documents::new(Arc::new(SourceTree::dir(root)));
    (dir, documents, built)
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
            binding: None,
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
    /// grammar read before them as its binding (a function expression's); a
    /// name inside them stays, a declaration with no name read stays unnamed,
    /// and a name read after its start is no binding. With no declaration
    /// that binds it, a binding is never asked about.
    #[test]
    fn a_function_bound_to_a_name_takes_that_name() {
        let bound = nested("bound", 20, 40, 1);
        let mut own = nested("own", 50, 90, 1);
        own.name_at = Some(59);
        let unnamed = nested("unnamed", 100, 120, 1);
        let late = nested("late", 130, 140, 1);
        let names = HashMap::from([
            (bound.id.clone(), 6),
            (own.id.clone(), 59),
            (late.id.clone(), 135),
        ]);
        let mut language = LanguageSymbols::default();
        language.files.insert(
            Utf8PathBuf::from("a.ts"),
            (
                Arc::new(Document::new(String::new())),
                [bound, own, unnamed, late]
                    .into_iter()
                    .map(|symbol| Symbol {
                        binding: binding_of(&names, &symbol.id, symbol.start),
                        ..symbol
                    })
                    .collect(),
            ),
        );
        let mut by_language = ByLanguage::from([("typescript".to_owned(), language)]);
        admit_bound_names(&mut by_language, std::iter::empty());
        let read: Vec<(Option<u64>, Option<u64>)> = by_language["typescript"].files
            [Utf8Path::new("a.ts")]
        .1
        .iter()
        .map(|s| (s.name_at, s.binding))
        .collect();
        assert_eq!(
            read,
            vec![
                (None, Some(6)),
                (Some(59), None),
                (None, None),
                (None, None)
            ]
        );
    }

    const BOUND_TS: &str = "const f = () => 1;
let g = () => 2;
const o = { k: () => 3 };
h = () => 4;
class K {
  m = () => 5;
}
";

    /// One function expression of [`BOUND_TS`]: its binding name and the
    /// first occurrence of its own text after that name.
    fn bound_symbol(name: &str, own: &str) -> (Symbol, u64) {
        let at = BOUND_TS
            .find(&format!("{name} "))
            .or_else(|| BOUND_TS.find(&format!("{name}:")));
        let at = at.expect("binding name") as u64;
        let start = at as usize + BOUND_TS[at as usize..].find(own).expect("function");
        (
            nested(name, start as u64, (start + own.len()) as u64, 2),
            at,
        )
    }

    /// The declaration spelling `text`, named at `name`, as the builder
    /// reads it.
    fn declaration(text: &str, name: &str) -> NamedSpan<'static> {
        let start = BOUND_TS.find(text).expect("declaration");
        NamedSpan {
            path: Utf8Path::new("bound.ts"),
            at: (start + text.find(name).expect("name")) as u64,
            start: start as u64,
            end: (start + text.len()) as u64,
        }
    }

    /// A function bound to a name is asked about at that name only where the
    /// server places a call item there: a `const` variable and a class field.
    /// A `let` variable has a declaration but no item; an object key and an
    /// assignment have no declaration of their own named there. Every one
    /// keeps its binding, so a callee found there still binds to it.
    #[test]
    fn a_binding_is_asked_only_where_the_server_places_an_item() {
        let rows = [
            ("const", "f", "() => 1", true),
            ("let", "g", "() => 2", false),
            ("object key", "k", "() => 3", false),
            ("assignment", "h", "() => 4", false),
            ("class field", "m", "() => 5", true),
        ];
        let symbols: Vec<(Symbol, u64)> = rows
            .iter()
            .map(|(_, name, own, _)| bound_symbol(name, own))
            .collect();
        let declared = [
            declaration("const f = () => 1;", "f"),
            declaration("let g = () => 2;", "g"),
            declaration("const o = { k: () => 3 };", "o"),
            declaration("m = () => 5;", "m"),
        ];
        let mut language = LanguageSymbols::default();
        language.files.insert(
            Utf8PathBuf::from("bound.ts"),
            (
                Arc::new(Document::new(BOUND_TS.to_owned())),
                symbols
                    .iter()
                    .map(|(symbol, at)| Symbol {
                        binding: Some(*at),
                        ..symbol.clone()
                    })
                    .collect(),
            ),
        );
        let mut by_language = ByLanguage::from([("typescript".to_owned(), language)]);
        admit_bound_names(&mut by_language, declared);
        let file = &by_language["typescript"].files[Utf8Path::new("bound.ts")].1;
        for ((case, _, _, asked), (_, at)) in rows.iter().zip(&symbols) {
            let symbol = file
                .iter()
                .find(|s| s.binding == Some(*at))
                .unwrap_or_else(|| panic!("{case}: its binding is kept"));
            assert_eq!(symbol.name_at.is_some(), *asked, "{case}");
            assert_eq!(
                bound_at(file, *at).map(|s| &s.id),
                Some(&symbol.id),
                "{case}: a callee at the binding is the function"
            );
        }
    }

    /// The text around a binding decides whether the server places an item
    /// there: the declaration's keyword, the name, the value being the
    /// function itself, and the function spelling no name of its own.
    #[test]
    fn the_server_places_an_item_at_a_plain_const_or_field_binding() {
        let rows = [
            (
                "const arrow",
                "const f = () => 1;",
                "const",
                "f",
                "() => 1",
                true,
            ),
            (
                "typed const",
                "const f: () => number = () => 1;",
                "const",
                "f",
                "() => 1",
                true,
            ),
            (
                "async arrow",
                "const f = async () => 1;",
                "const",
                "f",
                "async () => 1",
                true,
            ),
            (
                "function expression",
                "const f = function () { return 1; };",
                "const",
                "f",
                "function () { return 1; }",
                true,
            ),
            (
                "generator",
                "const f = function* () {};",
                "const",
                "f",
                "function* () {}",
                true,
            ),
            (
                "named function expression",
                "const f = function g() { return 1; };",
                "const",
                "f",
                "function g() { return 1; }",
                false,
            ),
            (
                "parenthesised",
                "const f = (() => 1);",
                "const",
                "f",
                "() => 1",
                false,
            ),
            (
                "cast",
                "const f = function () {} as F;",
                "const",
                "f",
                "function () {}",
                false,
            ),
            (
                "satisfies",
                "const f = function () {} satisfies F;",
                "const",
                "f",
                "function () {}",
                false,
            ),
            // Not proven against a real TypeScript server.
            (
                "block comment before the function",
                "const f = /* c */ () => 1;",
                "const",
                "f",
                "() => 1",
                true,
            ),
            // Not proven against a real TypeScript server.
            (
                "line comment before the function",
                "const f = // c\n  () => 1;",
                "const",
                "f",
                "() => 1",
                true,
            ),
            // Not proven against a real TypeScript server.
            (
                "typed, with a comment",
                "const f: () => number = /* c */ () => 1;",
                "const",
                "f",
                "() => 1",
                true,
            ),
            // A text scan cuts from a `//` that opens inside the value, so a
            // wrapped value reads as `=` and is asked in vain. It makes no edge.
            (
                "a line comment opened inside a wrapped value",
                "const f = (// =\n  () => 1);",
                "const",
                "f",
                "() => 1",
                true,
            ),
            ("let", "let f = () => 1;", "let", "f", "() => 1", false),
            (
                "typed let",
                "let f: () => void = () => {};",
                "let",
                "f",
                "() => {}",
                false,
            ),
            ("var", "var f = () => 1;", "var", "f", "() => 1", false),
            ("class field", "  f = () => 1;", "f", "f", "() => 1", true),
            (
                "field with modifiers and a type",
                "  private static f: () => number = () => 1;",
                "private",
                "f",
                "() => 1",
                true,
            ),
            (
                "private field",
                "  #f = () => 1;",
                "#f",
                "#f",
                "() => 1",
                false,
            ),
        ];
        for (case, text, binder, name, own, placed) in rows {
            let at = |needle: &str| text.find(needle).expect("in text") as u64;
            let start = text.rfind(own).expect("function") as u64;
            assert_eq!(
                placed_at_binding(text, at(binder), at(name), start, start + own.len() as u64),
                placed,
                "{case}"
            );
        }
    }

    /// A function split into pieces is judged with the whole unit's end: the
    /// text after its head piece is the next piece's, never a wrapper. A later
    /// piece that opens with `!` is no non-null assertion, and an `as` after
    /// the last piece still wraps the function. A function left whole reads as
    /// before.
    #[test]
    fn a_split_function_is_judged_by_its_whole_units_end() {
        let rows = [
            (
                "split arrow, a later piece opens with `!`",
                "export const Big = () => {\n  step();\n!done && step();\n};\n",
                "Big",
                "() => {\n  step();\n!done && step();\n}",
                &["!done"][..],
                true,
            ),
            (
                "split function expression cast with `as`",
                "const Big = function () {\n  step();\n  last();\n} as H;\n",
                "Big",
                "function () {\n  step();\n  last();\n}",
                &["  last();"][..],
                false,
            ),
            (
                "split later declarator, a later piece opens with `!`",
                "const a = 1, Big = () => {\n  step();\n!done && step();\n};\n",
                "Big",
                "() => {\n  step();\n!done && step();\n}",
                &["!done"][..],
                true,
            ),
            (
                "split arrow in three pieces",
                "export const Big = () => {\n  step();\n  more();\n  last();\n};\n",
                "Big",
                "() => {\n  step();\n  more();\n  last();\n}",
                &["  more();", "  last();"][..],
                true,
            ),
            (
                "whole arrow",
                "export const Big = () => {\n  step();\n};\n",
                "Big",
                "() => {\n  step();\n}",
                &[][..],
                true,
            ),
            (
                "whole function expression cast with `as`",
                "const Big = function () {\n  step();\n} as H;\n",
                "Big",
                "function () {\n  step();\n}",
                &[][..],
                false,
            ),
            (
                "whole function expression with a non-null assertion",
                "const Big = function () {\n  step();\n}!;\n",
                "Big",
                "function () {\n  step();\n}",
                &[][..],
                false,
            ),
        ];
        let mut got = Vec::new();
        let mut want = Vec::new();
        for (case, text, name, own, cuts, asked) in rows {
            let at = text.find(name).expect("name") as u64;
            let start = text.find(own).expect("function");
            let end = start + own.len();
            let mut bounds: Vec<usize> = cuts
                .iter()
                .map(|cut| start + own.find(cut).expect("cut inside the function"))
                .collect();
            bounds.insert(0, start);
            bounds.push(end);
            let unit = node_id("Big");
            let pieces: Vec<Symbol> = bounds
                .windows(2)
                .enumerate()
                .map(|(ordinal, span)| Symbol {
                    id: if cuts.is_empty() {
                        unit.clone()
                    } else {
                        unit.piece(u32::try_from(ordinal).expect("few pieces"))
                    },
                    binding: (ordinal == 0).then_some(at),
                    ..nested("piece", span[0] as u64, span[1] as u64, 1)
                })
                .collect();
            // The declaration starts the text and is named at its first
            // declarator.
            let declared = [NamedSpan {
                path: Utf8Path::new("big.ts"),
                at: (text.find("const ").expect("const") + "const ".len()) as u64,
                start: 0,
                end: (text.rfind(';').expect("statement end") + 1) as u64,
            }];
            let mut language = LanguageSymbols::default();
            language.files.insert(
                Utf8PathBuf::from("big.ts"),
                (Arc::new(Document::new(text.to_owned())), pieces),
            );
            let mut by_language = ByLanguage::from([("typescript".to_owned(), language)]);
            admit_bound_names(&mut by_language, declared);
            let file = &by_language["typescript"].files[Utf8Path::new("big.ts")].1;
            let named: Vec<Option<u64>> = file.iter().map(|s| s.name_at).collect();
            let mut expected = vec![None; file.len()];
            expected[0] = asked.then_some(at);
            got.push((case, named));
            want.push((case, expected));
        }
        assert_eq!(got, want);
    }

    /// The symbols of a TypeScript file `a.ts` holding `src`, as the calls
    /// pass collects them before it admits bound names, with the build they
    /// come from and its names; the folder lives as long as the guard.
    async fn collected(
        src: &str,
    ) -> (
        tempfile::TempDir,
        crate::builder::code::BuildOutput,
        HashMap<NodeId, u64>,
        ByLanguage,
    ) {
        let (dir, documents, built) = built_one("a.ts", src).await;
        let names: HashMap<NodeId, u64> = built.name_starts.iter().cloned().collect();
        let by_language = collect(
            &HashSet::from(["typescript".to_owned()]),
            &crate::testing::shipped_embedding_units(),
            &documents,
            &names,
            &built.nodes,
            &ContainmentDepth::of(&built.edges),
            EmbeddingUnits::is_unit as Select,
            EmbeddingUnits::asks_call_hierarchy as Select,
        )
        .expect("collect");
        (dir, built, names, by_language)
    }

    /// Admitting the bound functions of a file costs one pass over its text,
    /// never one per function: a minified file binds thousands of functions in
    /// one object (`var e = { 1: function () {…}, … }`) or in one `const`
    /// list, where a scan from the declaration's name per function is
    /// quadratic. Both shapes finish far inside the bound a quadratic
    /// admission (minutes) cannot meet.
    #[tokio::test]
    async fn a_minified_file_of_bound_functions_is_admitted_in_linear_time() {
        const COUNT: usize = 30_000;
        // Long values make the text a quadratic scan walks large while the
        // nodes the parser and builder make stay few.
        let value = format!("\"{}\"", "v".repeat(100));
        let keys: Vec<String> = (0..COUNT)
            .map(|n| format!("{n}: function () {{ return {value}; }}"))
            .collect();
        let declarators: Vec<String> = (0..COUNT)
            .map(|n| format!("f{n} = () => {value}"))
            .collect();
        let shapes = [
            (
                "object keys",
                format!("var e = {{ {} }};\n", keys.join(", ")),
                0,
            ),
            (
                "const declarators",
                format!("const {};\n", declarators.join(", ")),
                COUNT,
            ),
        ];
        for (case, src, asked) in shapes {
            let (_dir, built, names, mut by_language) = collected(&src).await;
            let started = std::time::Instant::now();
            admit_bound_names(&mut by_language, named_inside(&built.nodes, &names));
            let took = started.elapsed();
            let file = &by_language["typescript"].files[Utf8Path::new("a.ts")].1;
            let bound = file.iter().filter(|s| s.binding.is_some()).count();
            let admitted = file
                .iter()
                .filter(|s| s.name_at.is_some() && s.binding.is_some())
                .count();
            assert_eq!((bound, admitted), (COUNT, asked), "{case}");
            assert!(
                took < std::time::Duration::from_secs(30),
                "{case}: {COUNT} bound functions admitted in {took:?}"
            );
        }
    }

    /// Each function expression of a one-line TypeScript file, as the parser
    /// and builder make it: whether the calls pass asks about it at its
    /// binding, and the name its binding reads.
    async fn bound_functions(src: &str) -> Vec<(String, bool, Option<String>)> {
        let (_dir, built, names, mut by_language) = collected(src).await;
        admit_bound_names(&mut by_language, named_inside(&built.nodes, &names));
        let file = &by_language["typescript"].files[Utf8Path::new("a.ts")].1;
        built
            .nodes
            .iter()
            .filter(|n| {
                let kind = n.core.kind.as_str();
                kind.ends_with("arrow_function") || kind.ends_with("function_expression")
            })
            .map(|n| {
                let symbol = file
                    .iter()
                    .find(|s| s.id == n.core.id)
                    .expect("a function is a symbol");
                let word = |at: u64| {
                    let rest = &src[at as usize..];
                    rest[..rest.find(|c: char| !is_name_char(c)).unwrap_or(rest.len())].to_owned()
                };
                (
                    n.core.name.to_string(),
                    symbol.name_at.is_some(),
                    symbol.binding.map(word),
                )
            })
            .collect()
    }

    /// A function bound by a `const` declarator is asked about at its binding
    /// however the declarator reads: behind a comment, or after another
    /// declarator of the same list. A function the binding does not name
    /// (called at once, or bound with `.bind`) gets no binding, and one that
    /// spells its own name is not asked at the binding.
    #[tokio::test]
    async fn a_bound_function_is_asked_however_its_declarator_reads() {
        let rows: [(&str, &str, &str, bool, Option<&str>); 16] = [
            ("plain const", "const f = () => 1;\n", "f", true, Some("f")),
            // Not proven against a real TypeScript server.
            (
                "block comment before the function",
                "const f = /* c */ () => 1;\n",
                "f",
                true,
                Some("f"),
            ),
            // Not proven against a real TypeScript server.
            (
                "line comment before the function",
                "const f = // c\n  () => 1;\n",
                "f",
                true,
                Some("f"),
            ),
            // Not proven against a real TypeScript server.
            (
                "second declarator",
                "const a = 1, f = () => 2;\n",
                "f",
                true,
                Some("f"),
            ),
            // Not proven against a real TypeScript server.
            (
                "declarator after an object",
                "const o = { a: 1 }, f = () => 2;\n",
                "f",
                true,
                Some("f"),
            ),
            // Not proven against a real TypeScript server.
            (
                "exported list",
                "export const a = 1, f = () => 2;\n",
                "f",
                true,
                Some("f"),
            ),
            // A text scan reads brackets and `//` inside strings, regular
            // expressions and comments as code: a later declarator is missed,
            // or a name is asked in vain. Neither makes an edge.
            (
                "a bracket in a string before it",
                "const a = \")\", f = () => 1;\n",
                "f",
                false,
                Some("f"),
            ),
            (
                "a bracket in a regular expression before it",
                "const re = /[(]/, f = () => 1;\n",
                "f",
                false,
                Some("f"),
            ),
            (
                "a bracket in a comment before it",
                "const a = 1 /* ( */, f = () => 1;\n",
                "f",
                false,
                Some("f"),
            ),
            (
                "`//` in a string before an assignment",
                "const a = 1, b = c ? \", //\" : h = () => 1;\n",
                "h",
                true,
                Some("h"),
            ),
            (
                "second let declarator",
                "let a = 1, f = () => 2;\n",
                "f",
                false,
                Some("f"),
            ),
            (
                "object key after another",
                "const o = { a: 1, k: () => 2 };\n",
                "k",
                false,
                Some("k"),
            ),
            (
                "assignment in a function",
                "function g() { let h; h = () => 1; return h; }\n",
                "h",
                false,
                Some("h"),
            ),
            (
                "called at once",
                "const init = function () { return 1; }();\n",
                "anonymous",
                false,
                None,
            ),
            (
                "bound with bind",
                "const b = function () { return 1; }.bind(this);\n",
                "anonymous",
                false,
                None,
            ),
            (
                "named function expression",
                "const f = function g() { return 1; };\n",
                "f",
                false,
                Some("f"),
            ),
        ];
        for (case, src, name, asked, binding) in rows {
            assert_eq!(
                bound_functions(src).await,
                vec![(name.to_owned(), asked, binding.map(str::to_owned))],
                "{case}"
            );
        }
    }

    /// Each declarator of one `const` list is asked about, however many
    /// follow the first, and a list nested in a declarator's value is its own.
    #[tokio::test]
    async fn every_later_declarator_of_a_list_is_asked() {
        let src = "const a = 1, f = () => 2, o = { k: 1 }, g = () => { const b = 3, h = () => b; return h; }, i = function () {};\n";
        let asked: Vec<(Option<String>, bool)> = bound_functions(src)
            .await
            .into_iter()
            .map(|(_, asked, binding)| (binding, asked))
            .collect();
        let expected = ["f", "g", "h", "i"].map(|name| (Some(name.to_owned()), true));
        assert_eq!(asked, expected);
    }

    /// Only a name inside a node's own bytes is the node's: a function's
    /// binding name before its bytes (`const f = () => …`, `{ k: () => … }`) is
    /// left to the calls pass, so a pass reading names inside spans never
    /// takes it for the function's own.
    #[tokio::test]
    async fn only_a_name_inside_a_nodes_own_bytes_is_named_inside() {
        use hylla_model::{Scope, Snapshot};
        let src = "const f = () => 1;\nconst o = { k: () => 2 };\n";
        let parsed = crate::parser::FileParser::new()
            .parse_bytes(Utf8Path::new("a.ts"), src.as_bytes())
            .expect("parse");
        let store =
            crate::pipeline::StorageNodeLookup::holding(&Scope::Artifact(artifact()), Vec::new())
                .await;
        let built = crate::builder::CodeBuilder::new(&store)
            .build_file(
                &artifact(),
                Snapshot::committed(1).expect("snapshot"),
                &parsed,
            )
            .await
            .expect("build");
        let names: HashMap<NodeId, u64> = built.name_starts.iter().cloned().collect();
        let named: Vec<(&str, &str)> = named_inside(&built.nodes, &names)
            .map(|n| {
                let at = n.at as usize;
                let name = &src[at..at + 1];
                (name, &src[n.start as usize..n.end as usize])
            })
            .collect();
        assert_eq!(
            named,
            vec![
                ("f", "const f = () => 1;"),
                ("o", "const o = { k: () => 2 };")
            ]
        );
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

    /// The deadline of an ask about `path` that a silent server let run out.
    fn ran_out_at(path: &str) -> LspError {
        LspError::QueryDeadline {
            method: "textDocument/definition".to_owned(),
            path: path.to_owned(),
            after: std::time::Duration::from_secs(600),
            last: "no response after 600s".to_owned(),
        }
    }

    /// An ask a batch gave up when its ask at `at`, about `path`, ran out.
    fn stopped_by(at: usize, path: &str) -> LspError {
        LspError::BatchStopped {
            method: "textDocument/definition".to_owned(),
            path: "/root/src/bystander.rs".to_owned(),
            sent: true,
            at,
            cause: Box::new(ran_out_at(path)),
        }
    }

    const LATE: &str = "/root/src/late.rs";

    /// A stopped batch reports the ask that ran out: at its index when the
    /// batch holds that very deadline there, else bage's copy of it. Any other
    /// failure is unchanged.
    #[test]
    fn a_stopped_batch_reports_the_ask_that_ran_out() {
        struct Case {
            name: &'static str,
            error: LspError,
            batch: Vec<Result<Vec<u32>, LspError>>,
            at: Option<usize>,
            want: LspError,
        }
        let cases = [
            Case {
                name: "the batch holds the deadline at its index",
                error: stopped_by(2, LATE),
                batch: vec![
                    Ok(vec![0]),
                    Err(stopped_by(2, LATE)),
                    Err(ran_out_at(LATE)),
                    Err(stopped_by(2, LATE)),
                ],
                at: Some(2),
                want: ran_out_at(LATE),
            },
            Case {
                name: "the index is past the batch",
                error: stopped_by(9, LATE),
                batch: vec![Ok(vec![0]), Err(stopped_by(9, LATE))],
                at: None,
                want: ran_out_at(LATE),
            },
            Case {
                name: "another list: an answer at the index",
                error: stopped_by(0, LATE),
                batch: vec![Ok(vec![0]), Err(stopped_by(0, LATE))],
                at: None,
                want: ran_out_at(LATE),
            },
            Case {
                name: "another list: another deadline at the index",
                error: stopped_by(0, LATE),
                batch: vec![Err(ran_out_at("/root/src/early.rs"))],
                at: None,
                want: ran_out_at(LATE),
            },
            Case {
                name: "any other failure",
                error: closed(),
                batch: vec![Err(closed())],
                at: None,
                want: closed(),
            },
        ];
        for case in cases {
            let mut batch = case.batch;
            let (at, error) = ran_out(case.error, &mut batch);
            assert_eq!(
                (at, format!("{error:?}")),
                (case.at, format!("{:?}", case.want)),
                "{}",
                case.name
            );
        }
    }

    /// A batch a silent server stopped fails the pass with the deadline of
    /// the ask that ran out, never the stop of a retried ask before it, and no
    /// ask of the next chunk is sent.
    #[test]
    fn a_stopped_batch_fails_the_pass_at_the_ask_that_ran_out() {
        let asks = ten_asks("x");
        let mut sent = Vec::new();
        let mut progress = QueryProgress::new("test", "rust", asks.len());
        // The second chunk is lines 4 to 7, so line 6 is its ask at index 2.
        let failure = ask_in_chunks(
            "imports",
            &asks,
            FOUR,
            OnRefusal::Empty,
            &mut progress,
            |chunk| {
                chunk
                    .iter()
                    .map(|ask| {
                        sent.push(ask.line);
                        match ask.line {
                            5 | 7 => Err(stopped_by(2, LATE)),
                            6 => Err(ran_out_at(LATE)),
                            line => Ok(vec![line]),
                        }
                    })
                    .collect()
            },
        )
        .expect_err("the deadline fails the pass");
        assert!(
            matches!(
                &failure,
                PassFailure::Server(LspError::QueryDeadline { path, .. }) if path == LATE
            ),
            "{failure:?}"
        );
        assert_eq!(
            sent,
            (0..8).collect::<Vec<_>>(),
            "chunk three is never sent"
        );
    }

    /// Each case's chunks hold every ask once, none longer than its chunk; a
    /// group's later asks go out after the chunk of its first; and a chunk
    /// leads with at most half of four groups while other asks wait. A
    /// `groups` list shorter than the asks reads the asks past its end as in
    /// no group.
    #[test]
    fn grouped_chunks_lead_each_group_and_bound_every_chunk() {
        struct Case {
            name: &'static str,
            asks: usize,
            groups: Vec<Option<usize>>,
            len: usize,
            want: Option<Vec<Vec<usize>>>,
        }
        let cases = [
            Case {
                name: "no group",
                asks: 3,
                groups: vec![None; 3],
                len: 4,
                want: None,
            },
            Case {
                name: "groups of one",
                asks: 2,
                groups: vec![Some(1), Some(2)],
                len: 4,
                want: None,
            },
            Case {
                name: "one call, then plain asks",
                asks: 6,
                groups: vec![Some(1), Some(1), Some(1), None, None, None],
                len: 4,
                want: Some(vec![vec![0, 3, 4, 5], vec![1, 2]]),
            },
            Case {
                name: "three calls lead two at a time",
                asks: 6,
                groups: vec![Some(1), Some(1), Some(2), Some(2), Some(3), Some(3)],
                len: 4,
                want: Some(vec![vec![0, 2, 4], vec![1, 3, 5]]),
            },
            Case {
                name: "groups shorter than the asks",
                asks: 4,
                groups: vec![Some(1), Some(1)],
                len: 4,
                want: Some(vec![vec![0, 2, 3], vec![1]]),
            },
        ];
        for case in cases {
            assert_eq!(
                grouped_chunks(case.asks, &case.groups, case.len, FOUR),
                case.want,
                "{}",
                case.name
            );
        }
    }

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

    /// An item that took in the doc comment, attributes and `export` above it
    /// is still asked about at its name, never at its widened start.
    #[tokio::test]
    async fn a_widened_item_is_asked_at_its_name() {
        let mut got = Vec::new();
        for (path, language, src, name) in [
            (
                "lib.rs",
                "rust",
                "/// d\n#[inline]\npub fn area() {}\n",
                "area",
            ),
            (
                "a.ts",
                "typescript",
                "/** d */\nexport function area() {}\n",
                "area",
            ),
        ] {
            let (_dir, documents, built) = built_one(path, src).await;
            let names: HashMap<NodeId, u64> = built.name_starts.iter().cloned().collect();
            let mut by_language = collect(
                &HashSet::from([language.to_owned()]),
                &crate::testing::shipped_embedding_units(),
                &documents,
                &names,
                &built.nodes,
                &ContainmentDepth::of(&built.edges),
                EmbeddingUnits::is_unit as Select,
                EmbeddingUnits::asks_call_hierarchy as Select,
            )
            .expect("collect");
            let (plans, _) = plan(&mut by_language);
            let at = src.find(&format!("{name}()")).expect("name");
            let line = src[..at].matches('\n').count();
            let character = at - src[..at].rfind('\n').map_or(0, |i| i + 1);
            let start = plans[language]
                .queries
                .iter()
                .map(|q| q.start)
                .collect::<Vec<_>>();
            got.push((
                path,
                plans[language]
                    .queries
                    .iter()
                    .map(|q| (q.line as usize, q.character as usize))
                    .collect::<Vec<_>>(),
                start,
                (line, character),
            ));
        }
        for (path, queries, starts, name) in got {
            assert_eq!(queries, vec![name], "{path}");
            assert_eq!(
                starts,
                vec![0],
                "{path}: the unit starts at its doc comment"
            );
        }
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

    /// A unit bound to any piece of a split unit names every piece of it, in
    /// order; a unit no split cut, a lone `_0`, a sibling that does not tile
    /// on and a second named sibling name only themselves.
    #[test]
    fn every_piece_of_a_split_unit_is_found_from_any_of_its_pieces() {
        let unit = |name: &str, start, end| Symbol {
            id: node_id(name),
            ..symbol(name, start, end)
        };
        let named = |name: &str, start, end| Symbol {
            name_at: Some(start),
            ..unit(name, start, end)
        };
        let units = [
            unit("wide_0", 0, 10),
            unit("wide_1", 10, 20),
            unit("wide_2", 20, 30),
            unit("gap_0", 40, 50),
            unit("gap_1", 60, 70),
            unit("lone_0", 80, 90),
            unit("plain", 90, 99),
            named("real_0", 100, 110),
            named("real_1", 110, 120),
            unit("late_0", 130, 140),
            named("late_1", 140, 150),
        ];
        let ids = |names: &[&str]| names.iter().copied().map(node_id).collect::<Vec<_>>();
        for (case, bound, expected) in [
            ("the head", "wide_0", ids(&["wide_0", "wide_1", "wide_2"])),
            (
                "a later piece",
                "wide_2",
                ids(&["wide_0", "wide_1", "wide_2"]),
            ),
            ("a unit no split cut", "plain", ids(&["plain"])),
            ("a lone _0", "lone_0", ids(&["lone_0"])),
            ("a sibling that does not tile on", "gap_1", ids(&["gap_1"])),
            (
                "two real items whose spans touch",
                "real_0",
                ids(&["real_0"]),
            ),
            ("the second of those real items", "real_1", ids(&["real_1"])),
            (
                "a split whose name stands on a later piece",
                "late_0",
                ids(&["late_0", "late_1"]),
            ),
        ] {
            assert_eq!(
                pieces_of(&units, &node_id(bound), piece_span),
                expected,
                "{case}"
            );
        }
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
