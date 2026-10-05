//! When a language server has loaded its project, so its answers mean what
//! they say.
//!
//! A server answers a name in the file it is asked about long before it has
//! loaded the rest of the project, and while loading it answers every other
//! name empty — which a pass would read as "calls nothing". So a server is
//! ready only on an answer that reaches ANOTHER file, at one of several uses
//! of names other files define ([`Client::await_ready_by`]). A language whose
//! files use no such name is ready on the server's own declared signal plus
//! one non-empty answer at a declaration's own name (DL-528 item 1): it is
//! never refused for lacking a candidate.
//!
//! The gates are planned once per ingest; the first wait on each server is its
//! warm-up, and every later pass passes the same gate at once.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use bage::facts::Resolution;
use bage::lsp::{Client, LspError, ReadyProbe};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{Node, NodeId};

use crate::lsp::documents::{Document, Documents};
use crate::lsp::symbols::SymbolError;
use crate::parser::FileFacts;

/// How many uses of imported names one language is probed at: enough that a
/// use its server cannot follow does not hold the gate shut, few enough that
/// each probe round stays short.
const READY_CANDIDATES: usize = 8;

/// One position a gate asks at.
#[derive(Debug, Clone)]
pub(crate) struct Probe {
    pub(crate) path: Utf8PathBuf,
    pub(crate) document: Arc<Document>,
    pub(crate) line: u32,
    pub(crate) character: u32,
}

#[derive(Debug)]
enum Gate {
    /// Uses, in up to [`READY_CANDIDATES`] files, of names another file
    /// defines.
    Imported(Vec<Probe>),
    /// No file of the language uses such a name: a declaration's own name.
    OwnName(Probe),
}

/// The readiness gate of every served language.
#[derive(Debug, Default)]
pub struct ReadyGates {
    by_language: BTreeMap<String, Gate>,
}

/// A gate that never opened, and the file it was asking about.
#[derive(Debug)]
pub(crate) struct NotReady {
    pub(crate) path: Utf8PathBuf,
    pub(crate) source: Box<LspError>,
}

impl ReadyGates {
    /// Plans the gate of every `served` language: the first use of an imported
    /// name in each of its files, in path order, else the first declaration
    /// name (`name_starts`) among `nodes`.
    ///
    /// # Errors
    /// [`SymbolError::Read`] when a probed file cannot be read as text.
    pub(crate) fn plan(
        served: &HashSet<String>,
        facts: &[FileFacts],
        nodes: &[Node],
        name_starts: &HashMap<NodeId, u64>,
        documents: &Documents,
    ) -> Result<Self, SymbolError> {
        let mut imported: BTreeMap<String, Vec<Probe>> = BTreeMap::new();
        for file in facts {
            let language = file.linkage.lang.name();
            if !served.contains(language) {
                continue;
            }
            let held = imported.entry(language.to_owned()).or_default();
            if held.len() >= READY_CANDIDATES {
                continue;
            }
            // `_` names nothing a server resolves; bage refuses a probe on it.
            let Some(use_site) = file.scopes.as_ref().and_then(|scopes| {
                scopes
                    .occurrences
                    .iter()
                    .find(|o| o.resolution == Resolution::ImportedName && o.name != "_")
            }) else {
                continue;
            };
            let document = documents.get(&file.linkage.file_path)?;
            let Ok((line, character)) = document.position_at(use_site.start_byte) else {
                continue;
            };
            held.push(Probe {
                path: file.linkage.file_path.clone(),
                document,
                line,
                character,
            });
        }
        let mut by_language: BTreeMap<String, Gate> = imported
            .into_iter()
            .filter(|(_, probes)| !probes.is_empty())
            .map(|(language, probes)| (language, Gate::Imported(probes)))
            .collect();
        for node in nodes {
            let Some(language) = crate::router::node_language(&node.core) else {
                continue;
            };
            if !served.contains(language) || by_language.contains_key(language) {
                continue;
            }
            let (Some(locator), Some(&at)) = (&node.core.locator, name_starts.get(&node.core.id))
            else {
                continue;
            };
            let document = documents.get(&locator.file_path)?;
            let Ok((line, character)) = document.position_at(at as usize) else {
                continue;
            };
            by_language.insert(
                language.to_owned(),
                Gate::OwnName(Probe {
                    path: locator.file_path.clone(),
                    document,
                    line,
                    character,
                }),
            );
        }
        Ok(Self { by_language })
    }

    /// Blocks until `language`'s server is ready, or its declared readiness
    /// bound runs out. A language with no planned gate is asked at `fallback`
    /// under the own-name rule; with no fallback either, nothing is asked of
    /// it, so nothing waits on it.
    ///
    /// # Errors
    /// [`NotReady`] carrying bage's refusal, which names every candidate and
    /// the server's last answer to it.
    pub(crate) fn wait(
        &self,
        language: &str,
        client: &mut Client,
        root: &Utf8Path,
        fallback: Option<&Probe>,
    ) -> Result<(), NotReady> {
        match self.by_language.get(language) {
            Some(Gate::Imported(probes)) => {
                let paths: Vec<String> = probes
                    .iter()
                    .map(|probe| root.join(&probe.path).into_string())
                    .collect();
                let asked: Vec<ReadyProbe<'_>> = probes
                    .iter()
                    .zip(&paths)
                    .map(|(probe, path)| ReadyProbe {
                        path,
                        content: probe.document.text(),
                        line: probe.line,
                        character: probe.character,
                    })
                    .collect();
                client
                    .await_ready_by(&asked)
                    .map(|_| ())
                    .map_err(|source| NotReady {
                        path: probes[0].path.clone(),
                        source: Box::new(source),
                    })
            }
            Some(Gate::OwnName(probe)) => own_name(client, root, probe),
            None => fallback.map_or(Ok(()), |probe| own_name(client, root, probe)),
        }
    }
}

/// The server's own declared signal, then one non-empty answer at `probe`.
fn own_name(client: &mut Client, root: &Utf8Path, probe: &Probe) -> Result<(), NotReady> {
    client
        .await_ready(
            root.join(&probe.path).as_str(),
            probe.document.text(),
            probe.line,
            probe.character,
        )
        .map_err(|source| NotReady {
            path: probe.path.clone(),
            source: Box::new(source),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::FileParser;
    use crate::source::SourceTree;

    /// A tree holding `files`, and the documents read from it.
    fn world(files: &[(&str, &str)]) -> (tempfile::TempDir, Documents, Vec<FileFacts>) {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let root = Utf8Path::from_path(dir.path()).expect("utf8").to_owned();
        let parser = FileParser::new();
        let mut facts = Vec::new();
        for (path, src) in files {
            std::fs::write(root.join(path), src).expect("write");
            let (_, file) = parser
                .parse_with_facts(Utf8Path::new(path), src.as_bytes(), |_| None)
                .expect("parse");
            facts.extend(file);
        }
        let documents = Documents::new(Arc::new(SourceTree::dir(root)));
        (dir, documents, facts)
    }

    fn served(languages: &[&str]) -> HashSet<String> {
        languages.iter().map(|l| (*l).to_owned()).collect()
    }

    fn candidates<'g>(gates: &'g ReadyGates, language: &str) -> &'g [Probe] {
        match gates.by_language.get(language) {
            Some(Gate::Imported(probes)) => probes,
            other => panic!("{language}: expected imported-name candidates, got {other:?}"),
        }
    }

    /// A file reaching another ONLY through a path-qualified call carries no
    /// use of an imported name, so it offers no candidate: a declaration of
    /// its own resolves while the project is still loading. The `use`
    /// STATEMENT is not a candidate either: the position is the later USE of
    /// the imported name.
    #[test]
    fn only_a_use_of_an_imported_name_is_a_readiness_candidate() {
        let imported =
            "use std::mem::take;\n\npub fn g(v: &mut Vec<u32>) -> Vec<u32> {\n    take(v)\n}\n";
        let (_dir, documents, facts) = world(&[
            (
                "a.rs",
                "mod helpers;\n\npub fn f() -> u32 {\n    helpers::assist(1)\n}\n",
            ),
            ("b.rs", imported),
        ]);
        let gates = ReadyGates::plan(&served(&["rust"]), &facts, &[], &HashMap::new(), &documents)
            .expect("plan");
        let probes = candidates(&gates, "rust");
        assert_eq!(probes.len(), 1, "{probes:?}");
        assert_eq!(probes[0].path, "b.rs");
        assert_eq!(
            (probes[0].line, probes[0].character),
            (3, 4),
            "`take` in `take(v)`"
        );
    }

    /// `_` names nothing a server resolves, in any language: a lodash `_` is
    /// skipped for the next imported name the file uses.
    #[test]
    fn a_blank_name_is_never_a_readiness_candidate() {
        let src = "import _ from 'lodash';\nimport { join } from 'path';\n\nexport function f() {\n  return _.map([join('a', 'b')]);\n}\n";
        let (_dir, documents, facts) = world(&[("m.ts", src)]);
        let gates = ReadyGates::plan(
            &served(&["typescript"]),
            &facts,
            &[],
            &HashMap::new(),
            &documents,
        )
        .expect("plan");
        let probes = candidates(&gates, "typescript");
        let at = probes[0]
            .document
            .byte_offset(probes[0].line, probes[0].character)
            .expect("offset");
        assert!(src[at..].starts_with("join("), "{}", &src[at..]);
    }

    /// Candidates come from several files, never more than the bound, so one
    /// file's use a server cannot follow does not hold the gate shut.
    #[test]
    fn candidates_span_files_up_to_the_bound() {
        let files: Vec<(String, String)> = (0..READY_CANDIDATES + 3)
            .map(|i| {
                (
                    format!("f{i:02}.rs"),
                    "use std::mem::take;\n\npub fn g(v: &mut Vec<u32>) -> Vec<u32> {\n    take(v)\n}\n"
                        .to_owned(),
                )
            })
            .collect();
        let borrowed: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, s)| (p.as_str(), s.as_str()))
            .collect();
        let (_dir, documents, facts) = world(&borrowed);
        let gates = ReadyGates::plan(&served(&["rust"]), &facts, &[], &HashMap::new(), &documents)
            .expect("plan");
        let probes = candidates(&gates, "rust");
        assert_eq!(probes.len(), READY_CANDIDATES);
        let distinct: HashSet<&Utf8PathBuf> = probes.iter().map(|p| &p.path).collect();
        assert_eq!(distinct.len(), READY_CANDIDATES);
    }
}
