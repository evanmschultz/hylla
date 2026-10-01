//! `re-exports` edges from each language server's go-to-definition at the
//! names a re-exporting statement forwards (DL-398 item 1).
//!
//! Which statements re-export, and which names inside them are asked about, is
//! the language's DECLARED rule ([`hylla_model::ReExportRule`]), read off the
//! parse ([`crate::parser::ReExportSite`]). Where each name is defined is the
//! server's answer. The edge runs from the innermost declaration holding the
//! statement — usually the file — to that definition, and it is a DEPENDENCY
//! edge: a barrel or `__init__` is summarised only once what it exposes carries
//! a summary, and that summary is part of its grounding.
//!
//! Only the names a statement EXPOSES are asked about — a path's last segment,
//! an alias, a list's items — never a module the path passes through, which
//! would make a module depend on its own parent. The rule decides which names
//! those are, so every answer is kept.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;

use bage::lsp::{Client, LspError, SymbolLocation, byte_offset, position_at};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, RE_EXPORTS_VERB, Scope, Snapshot,
    SnapshotWindow,
};
use thiserror::Error;

use crate::embedding::EmbeddingUnits;
use crate::lsp::session::LspSessions;
use crate::lsp::symbols::{self, ContainmentDepth, Symbol, SymbolError};
use crate::parser::FileFacts;
use crate::report::{ReExportGap, ReExportGapReason};
use crate::source::SourceTree;

/// Provenance of every edge this pass builds: the server's go-to-definition.
pub const LSP_RE_EXPORTS_PROVENANCE: &str = "lsp.definition@0.1.0";

/// The re-export pass could not build its edges.
#[derive(Debug, Error)]
pub enum ReExportError {
    /// The declarations answers resolve onto could not be gathered.
    #[error(transparent)]
    Symbols(#[from] SymbolError),
    /// A server never loaded the project: it reported a failed load, or never
    /// became ready.
    #[error(transparent)]
    NotLoaded(Box<crate::lsp::ready::ServerNotLoaded>),
    /// A loaded server refused or failed a definition query.
    #[error("`{language}` server `{command}`: {cause}")]
    Query {
        /// Parser language name.
        language: String,
        /// Executable as declared.
        command: String,
        /// bage's refusal, verbatim.
        cause: String,
    },
    /// A position is outside the bytes the tree holds for its file.
    #[error("`{language}` position {path}:{line}:{character} is outside the file: {cause}")]
    Position {
        /// Parser language name.
        language: String,
        /// Root-relative path.
        path: Utf8PathBuf,
        /// Zero-based line.
        line: u32,
        /// Zero-based UTF-16 character.
        character: u32,
        /// bage's refusal, verbatim.
        cause: String,
    },
}

/// The pass's result.
#[derive(Debug, Default)]
pub struct ReExportEdges {
    /// One `re-exports` edge per distinct (re-exporter, exposed) pair.
    pub edges: Vec<Edge>,
    /// Every exposed name, and every statement with none, left with no edge,
    /// and why.
    pub gaps: Vec<ReExportGap>,
    /// Root-relative paths of definitions the server placed outside the
    /// ingested tree, with how many answers reached each.
    pub external: BTreeMap<String, usize>,
}

/// One re-exporting statement, resolved to its holder, with each declared
/// name inside it.
#[derive(Debug, Clone)]
struct Site {
    from: NodeId,
    path: Utf8PathBuf,
    span: (u64, u64),
    names: Vec<Name>,
}

/// One exposed name: where to ask, and what a gap calls it.
#[derive(Debug, Clone)]
struct Name {
    line: u32,
    character: u32,
    text: String,
}

/// One language's work.
#[derive(Debug, Default)]
struct Plan {
    probe: Option<(Utf8PathBuf, u32, u32)>,
    sites: Vec<Site>,
}

/// Asks each session where every name its language's re-exporting statements
/// forward is defined, and links each statement's holder to what it exposes.
///
/// `root` is the absolute directory the servers were opened at, holding the
/// same bytes `source` reads.
///
/// # Errors
/// [`ReExportError`] naming the file or server that failed.
#[allow(clippy::too_many_arguments)]
pub async fn build(
    sessions: &mut LspSessions,
    root: &Utf8Path,
    parallelism: NonZeroUsize,
    units: &EmbeddingUnits,
    source: &SourceTree,
    facts: &[FileFacts],
    import_uses: &BTreeMap<Utf8PathBuf, usize>,
    artifact: &ArtifactRef,
    version: Snapshot,
    nodes: &[Node],
    depth: &ContainmentDepth,
) -> Result<ReExportEdges, ReExportError> {
    let served: HashSet<String> = sessions.languages().map(str::to_owned).collect();
    let mut declared = symbols::collect(
        &served,
        units,
        source,
        nodes,
        depth,
        EmbeddingUnits::is_named_declaration as symbols::Select,
        EmbeddingUnits::is_named_declaration as symbols::Select,
    )?;
    for symbols in declared.values_mut() {
        for (_, file_symbols) in symbols.files.values_mut() {
            file_symbols.sort_by_key(|s| (s.start, std::cmp::Reverse(s.end)));
        }
    }
    let files: HashSet<&str> = nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == hylla_model::node::SOURCE_FILE_KIND)
        .map(|n| n.core.name.as_str())
        .collect();

    let mut texts: BTreeMap<Utf8PathBuf, String> = BTreeMap::new();
    let mut plans: BTreeMap<String, Plan> = BTreeMap::new();
    let mut gaps = Vec::new();
    for file in facts.iter().filter(|f| !f.re_exports.is_empty()) {
        let path = &file.linkage.file_path;
        let language = file.linkage.lang.name();
        if !served.contains(language) || !files.contains(path.as_str()) {
            continue;
        }
        let text = text_of(&mut texts, source, path)?;
        let file_id = crate::builder::code::file_node_id(artifact, path.as_str());
        let held = declared
            .get(language)
            .and_then(|d| d.files.get(path))
            .map_or(&[][..], |(_, s)| s.as_slice());
        let plan = plans.entry(language.to_owned()).or_default();
        for site in &file.re_exports {
            let from = symbols::innermost(held, site.start_byte as u64)
                .map_or_else(|| file_id.clone(), |s| s.id.clone());
            if site.names.is_empty() {
                let (line, _) = position(language, path, text, site.start_byte)?;
                gaps.push(gap(
                    &from,
                    path,
                    line,
                    None,
                    ReExportGapReason::NoNameToPlace,
                ));
                continue;
            }
            let names = site
                .names
                .iter()
                .map(|span| {
                    let (line, character) = position(language, path, text, span.start)?;
                    Ok(Name {
                        line,
                        character,
                        text: text.get(span.clone()).unwrap_or_default().to_owned(),
                    })
                })
                .collect::<Result<Vec<_>, ReExportError>>()?;
            plan.sites.push(Site {
                from,
                path: path.clone(),
                span: (site.start_byte as u64, site.end_byte as u64),
                names,
            });
        }
    }
    // The probe must resolve once the project is loaded, so it is never a
    // re-exported name, which may be defined nowhere: a use of an imported
    // name first, then a declaration's own name, as the other passes gate.
    for (language, plan) in &mut plans {
        let first_use = plan.sites.iter().find_map(|site| {
            let byte = *import_uses.get(&site.path)?;
            let (line, character) = position_at(texts[&site.path].as_bytes(), byte).ok()?;
            Some((site.path.clone(), line, character))
        });
        let own_name = || {
            declared
                .get(language)?
                .files
                .iter()
                .find_map(|(path, (text, held))| {
                    held.iter().find_map(|symbol| {
                        let byte = symbols::name_offset(text, symbol)?;
                        let (line, character) = position_at(text.as_bytes(), byte).ok()?;
                        Some((path.clone(), line, character))
                    })
                })
        };
        plan.probe = first_use.or_else(own_name).or_else(|| {
            let site = plan.sites.first()?;
            let name = site.names.first()?;
            Some((site.path.clone(), name.line, name.character))
        });
    }
    let probes: Vec<Utf8PathBuf> = plans
        .values()
        .filter_map(|plan| plan.probe.as_ref().map(|(path, _, _)| path.clone()))
        .collect();
    for path in probes {
        text_of(&mut texts, source, &path)?;
    }

    let plans = Arc::new(plans);
    let shared_texts = Arc::new(texts.clone());
    let absolute = root.to_owned();
    let answers = {
        let plans = Arc::clone(&plans);
        let texts = Arc::clone(&shared_texts);
        sessions
            .run_each(parallelism, move |language, client| {
                let Some(plan) = plans.get(language) else {
                    return Ok(Vec::new());
                };
                definitions(client, &absolute, language, plan, &texts)
            })
            .await
    };

    let mut pairs: BTreeSet<(NodeId, NodeId)> = BTreeSet::new();
    let mut external: BTreeMap<String, usize> = BTreeMap::new();
    for answer in answers {
        if let Err(failed) = &answer.output
            && let Some(not_loaded) =
                crate::lsp::ready::not_loaded(artifact, root, &answer.asked(), failed)
        {
            return Err(ReExportError::NotLoaded(not_loaded));
        }
        let answered = answer.output.map_err(|e| ReExportError::Query {
            language: answer.language.clone(),
            command: answer.command.clone(),
            cause: e.to_string(),
        })?;
        let Some(plan) = plans.get(&answer.language) else {
            continue;
        };
        let held = declared.get(&answer.language);
        for (site, per_name) in plan.sites.iter().zip(&answered) {
            for (name, locations) in site.names.iter().zip(per_name) {
                let (mut placed, mut itself) = (false, false);
                for at in locations {
                    let Some(path) = Utf8Path::new(&at.path)
                        .strip_prefix(root)
                        .ok()
                        .filter(|rel| files.contains(rel.as_str()))
                        .map(Utf8Path::to_owned)
                    else {
                        *external.entry(at.path.clone()).or_default() += 1;
                        placed = true;
                        continue;
                    };
                    let text = text_of(&mut texts, source, &path)?;
                    let start =
                        offset(&answer.language, &path, text, at.start_line, at.start_char)?;
                    let end = offset(&answer.language, &path, text, at.end_line, at.end_char)?;
                    // The statement itself is where a server puts a name it
                    // cannot follow; the same file elsewhere is a real target.
                    if path == site.path && site.span.0 <= start && end <= site.span.1 {
                        continue;
                    }
                    let file_symbols = held
                        .and_then(|d| d.files.get(&path))
                        .map_or(&[][..], |(_, s)| s.as_slice());
                    let to = resolve(artifact, &path, text, file_symbols, start, end);
                    if to == site.from {
                        itself = true;
                        continue;
                    }
                    placed = true;
                    pairs.insert((site.from.clone(), to));
                }
                if !placed {
                    let reason = if itself {
                        ReExportGapReason::ReExportsItself
                    } else {
                        ReExportGapReason::ServerPlacedNowhere
                    };
                    gaps.push(gap(
                        &site.from,
                        &site.path,
                        name.line,
                        Some(&name.text),
                        reason,
                    ));
                }
            }
        }
    }

    gaps.sort_by(|a, b| {
        (&a.path, a.line, &a.node_id, &a.name).cmp(&(&b.path, b.line, &b.node_id, &b.name))
    });
    let scope = Scope::Artifact(artifact.clone());
    Ok(ReExportEdges {
        edges: pairs
            .into_iter()
            .map(|(from, to)| re_exports_edge(from, to, &scope, version))
            .collect(),
        gaps,
        external,
    })
}

/// Runs on the blocking pool: gate, then one definition query per name; per
/// site, one answer list per name, in plan order.
fn definitions(
    client: &mut Client,
    root: &Utf8Path,
    language: &str,
    plan: &Plan,
    texts: &BTreeMap<Utf8PathBuf, String>,
) -> Result<Vec<Vec<Vec<SymbolLocation>>>, LspError> {
    let text = |path: &Utf8Path| {
        texts
            .get(path)
            .map(String::as_str)
            .expect("every site's file text is held")
    };
    let Some((probe_path, probe_line, probe_char)) = plan.probe.clone() else {
        return Ok(Vec::new());
    };
    client.await_ready(
        root.join(&probe_path).as_str(),
        text(&probe_path),
        probe_line,
        probe_char,
    )?;
    let mut per_site = Vec::with_capacity(plan.sites.len());
    let mut progress = symbols::QueryProgress::new("re-exports", language, plan.sites.len());
    for site in &plan.sites {
        progress.tick();
        let absolute = root.join(&site.path);
        let mut per_name = Vec::with_capacity(site.names.len());
        for name in &site.names {
            per_name.push(client.definition(
                absolute.as_str(),
                text(&site.path),
                name.line,
                name.character,
            )?);
        }
        per_site.push(per_name);
    }
    Ok(per_site)
}

/// The node an answer names: the file when the range covers the file or is
/// empty at its start — how servers answer a module specifier — else the
/// innermost declaration holding the range's start.
fn resolve(
    artifact: &ArtifactRef,
    path: &Utf8Path,
    text: &str,
    file_symbols: &[Symbol],
    start: u64,
    end: u64,
) -> NodeId {
    let whole = || crate::builder::code::file_node_id(artifact, path.as_str());
    let names_the_file = start == 0 && (end == 0 || end >= text.trim_end().len() as u64);
    if names_the_file {
        return whole();
    }
    symbols::innermost(file_symbols, start).map_or_else(whole, |s| s.id.clone())
}

fn text_of<'a>(
    texts: &'a mut BTreeMap<Utf8PathBuf, String>,
    source: &SourceTree,
    path: &Utf8Path,
) -> Result<&'a str, ReExportError> {
    if !texts.contains_key(path) {
        texts.insert(path.to_owned(), symbols::read_text(source, path)?);
    }
    Ok(texts[path].as_str())
}

fn position(
    language: &str,
    path: &Utf8Path,
    text: &str,
    byte: usize,
) -> Result<(u32, u32), ReExportError> {
    position_at(text.as_bytes(), byte).map_err(|e| ReExportError::Position {
        language: language.to_owned(),
        path: path.to_owned(),
        line: 0,
        character: 0,
        cause: format!("byte {byte}: {e}"),
    })
}

fn offset(
    language: &str,
    path: &Utf8Path,
    text: &str,
    line: u32,
    character: u32,
) -> Result<u64, ReExportError> {
    byte_offset(text.as_bytes(), line, character)
        .map(|b| b as u64)
        .map_err(|e| ReExportError::Position {
            language: language.to_owned(),
            path: path.to_owned(),
            line,
            character,
            cause: e.to_string(),
        })
}

fn gap(
    from: &NodeId,
    path: &Utf8Path,
    line: u32,
    name: Option<&str>,
    reason: ReExportGapReason,
) -> ReExportGap {
    ReExportGap {
        node_id: from.to_string(),
        path: path.to_string(),
        line: line + 1,
        name: name.map(str::to_owned),
        reason,
    }
}

fn re_exports_edge(from: NodeId, to: NodeId, scope: &Scope, version: Snapshot) -> Edge {
    Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(RE_EXPORTS_VERB.into()),
        scope: scope.clone(),
        algo_provenance: LSP_RE_EXPORTS_PROVENANCE.into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(version),
        // A span places a piece inside the bytes it tiles; forwarding a name
        // is not containment.
        span: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("example/re-exports", "main").expect("artifact")
    }

    fn id(segment: &str) -> NodeId {
        hylla_model::NodeIdBuilder::new(&artifact())
            .segment(segment)
            .build()
    }

    /// A module specifier's answer — the whole file, or an empty range at its
    /// start — names the file, never the first declaration in it.
    #[test]
    fn a_module_answer_names_the_file_not_its_first_declaration() {
        let text = "def first():\n    pass\n";
        let first = Symbol {
            id: id("first"),
            name: "first".into(),
            start: 0,
            end: text.trim_end().len() as u64,
            depth: 1,
            queryable: true,
        };
        let path = Utf8Path::new("pkg/m.py");
        let file = crate::builder::code::file_node_id(&artifact(), path.as_str());
        let symbols = [first.clone()];
        assert_eq!(resolve(&artifact(), path, text, &symbols, 0, 0), file);
        assert_eq!(
            resolve(&artifact(), path, text, &symbols, 0, text.len() as u64),
            file
        );
        assert_eq!(
            resolve(&artifact(), path, text, &symbols, 4, 9),
            first.id,
            "a range on the name is the declaration"
        );
    }

    #[test]
    fn a_gap_reports_a_one_based_line() {
        let g = gap(
            &id("src/lib.rs"),
            Utf8Path::new("src/lib.rs"),
            0,
            None,
            ReExportGapReason::NoNameToPlace,
        );
        assert_eq!(g.line, 1);
        assert_eq!(g.path, "src/lib.rs");
    }

    #[test]
    fn the_edge_is_a_dependency_the_frontier_waits_on() {
        let edge = re_exports_edge(
            id("src/lib.rs"),
            id("B"),
            &Scope::Artifact(artifact()),
            Snapshot::committed(1).expect("committed"),
        );
        assert!(edge.is_dependency_ordering(), "{edge:?}");
        assert_eq!(edge.relation_kind.as_deref(), Some("re-exports"));
    }
}
