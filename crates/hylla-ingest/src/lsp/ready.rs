//! When a language server has loaded its project, so its answers mean what
//! they say.
//!
//! A server answers a name in the file it is asked about long before it has
//! loaded the rest of the project, and while loading it answers every other
//! name empty — which a pass would read as "calls nothing". So a server is
//! ready only on an answer that reaches ANOTHER file, at one of several uses
//! of imported names ([`Client::await_ready_by`]). Uses of names another file
//! of the project declares are asked first: a loaded server always follows
//! one, while a name from a package the server cannot find never leaves the
//! file however long it waits.
//!
//! A language whose files import only names no project file declares can
//! still be shown ready by an answer inside a package. It is asked once, as
//! soon as the server answers at a declaration's own name; when every answer
//! stays inside the asking file the ingest is refused at once, because no
//! wait would change it ([`NotReady::OutsideTheProject`]).
//!
//! A language whose files import no name at all is ready on the server's own
//! declared signal plus one non-empty answer at a declaration's own name
//! (DL-528 item 1): it is never refused for lacking a candidate.
//!
//! The gates are planned once per ingest; the first wait on each server is its
//! warm-up, and every later pass passes the same gate at once.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use bage::facts::{Occurrence, Resolution};
use bage::lsp::{Client, LspError, ReadyProbe};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{Node, NodeId};

use crate::lsp::calls::{OutsideTheProject, ProbeInOwnFile};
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

/// A probe at a use of an imported name, and the name, so a refusal can say
/// which names the server could not follow.
#[derive(Debug, Clone)]
struct NamedProbe {
    probe: Probe,
    name: String,
}

#[derive(Debug)]
enum Gate {
    /// Uses, in up to [`READY_CANDIDATES`] files, of imported names: those
    /// another project file declares first.
    Imported(Vec<NamedProbe>),
    /// Uses of imported names, none of which a project file declares. `own`
    /// is a declaration's own name, asked first so the uses are asked only of
    /// a server that answers.
    PackagesOnly {
        own: Option<Probe>,
        probes: Vec<NamedProbe>,
    },
    /// No file of the language uses an imported name: a declaration's own
    /// name.
    OwnName(Probe),
}

/// The readiness gate of every served language.
#[derive(Debug, Default)]
pub struct ReadyGates {
    by_language: BTreeMap<String, Gate>,
}

/// A gate that never opened.
#[derive(Debug)]
pub(crate) enum NotReady {
    /// The server refused, failed, or ran out a declared bound, asked about
    /// `path`.
    Server {
        path: Utf8PathBuf,
        source: Box<LspError>,
    },
    /// Every imported name was from outside the project, and the server
    /// placed each probed use inside the file that uses it.
    OutsideTheProject(Vec<ProbeInOwnFile>),
}

impl NotReady {
    fn server(path: &Utf8Path) -> impl FnOnce(LspError) -> Self + '_ {
        move |source| Self::Server {
            path: path.to_owned(),
            source: Box::new(source),
        }
    }
}

/// What a pass that passes the gate and then queries its server fails with.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PassFailure {
    /// The server refused, failed, or ran out a declared bound.
    #[error(transparent)]
    Server(#[from] LspError),
    /// See [`NotReady::OutsideTheProject`].
    #[error("{}", OutsideTheProject(.0))]
    OutsideTheProject(Vec<ProbeInOwnFile>),
}

impl From<NotReady> for PassFailure {
    fn from(not_ready: NotReady) -> Self {
        match not_ready {
            NotReady::Server { source, .. } => Self::Server(*source),
            NotReady::OutsideTheProject(probes) => Self::OutsideTheProject(probes),
        }
    }
}

/// Every file each declared name is declared in. A use of an imported name
/// in a file other than one of these can only have come from inside the
/// project; a name declared nowhere comes from a package.
fn declared_names(nodes: &[Node]) -> HashMap<&str, HashSet<&Utf8Path>> {
    let mut declared: HashMap<&str, HashSet<&Utf8Path>> = HashMap::new();
    for node in nodes {
        if let Some(locator) = &node.core.locator {
            declared
                .entry(node.core.name.as_str())
                .or_default()
                .insert(locator.file_path.as_path());
        }
    }
    declared
}

/// Whether `use_site`, in `file`, names something another project file
/// declares, under the name it is used by or the one it is imported as.
fn from_inside(
    use_site: &Occurrence,
    file: &FileFacts,
    declared: &HashMap<&str, HashSet<&Utf8Path>>,
) -> bool {
    let elsewhere = |name: &str| {
        declared
            .get(name)
            .is_some_and(|files| files.iter().any(|f| *f != file.linkage.file_path))
    };
    elsewhere(&use_site.name)
        || file
            .linkage
            .imports
            .iter()
            .flat_map(|import| &import.items)
            .filter(|item| item.alias.as_deref().unwrap_or(&item.name) == use_site.name)
            .any(|item| elsewhere(&item.name))
}

impl ReadyGates {
    /// Plans the gate of every `served` language from its files in path
    /// order: per file, the first use of an imported name another project
    /// file declares, and the first use of any other imported name, the
    /// former asked first; else the first declaration name (`name_starts`)
    /// among `nodes`.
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
        let declared = declared_names(nodes);
        let mut by_language = Self::plan_imports(served, facts, &declared, documents)?;
        for node in nodes {
            let Some(language) = crate::router::node_language(&node.core) else {
                continue;
            };
            if !served.contains(language) {
                continue;
            }
            let wants_own = match by_language.get(language) {
                None | Some(Gate::PackagesOnly { own: None, .. }) => true,
                Some(_) => false,
            };
            if !wants_own {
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
            let probe = Probe {
                path: locator.file_path.clone(),
                document,
                line,
                character,
            };
            match by_language.get_mut(language) {
                Some(Gate::PackagesOnly { own, .. }) => *own = Some(probe),
                _ => {
                    by_language.insert(language.to_owned(), Gate::OwnName(probe));
                }
            }
        }
        Ok(Self { by_language })
    }

    /// The import-use gates alone, `declared` saying which names a project
    /// file declares.
    fn plan_imports(
        served: &HashSet<String>,
        facts: &[FileFacts],
        declared: &HashMap<&str, HashSet<&Utf8Path>>,
        documents: &Documents,
    ) -> Result<BTreeMap<String, Gate>, SymbolError> {
        /// One language's uses: from inside the project, then the rest.
        #[derive(Default)]
        struct Uses {
            inside: Vec<NamedProbe>,
            outside: Vec<NamedProbe>,
        }
        let mut by_language: BTreeMap<String, Uses> = BTreeMap::new();
        for file in facts {
            let language = file.linkage.lang.name();
            if !served.contains(language) {
                continue;
            }
            let held = by_language.entry(language.to_owned()).or_default();
            if held.inside.len() >= READY_CANDIDATES && held.outside.len() >= READY_CANDIDATES {
                continue;
            }
            let Some(scopes) = file.scopes.as_ref() else {
                continue;
            };
            // `_` names nothing a server resolves; bage refuses a probe on it.
            let mut uses = scopes
                .occurrences
                .iter()
                .filter(|o| o.resolution == Resolution::ImportedName && o.name != "_");
            let inside = uses.clone().find(|o| from_inside(o, file, declared));
            let outside = uses.find(|o| !from_inside(o, file, declared));
            for (use_site, into) in [(inside, &mut held.inside), (outside, &mut held.outside)] {
                let Some(use_site) = use_site else {
                    continue;
                };
                if into.len() >= READY_CANDIDATES {
                    continue;
                }
                let document = documents.get(&file.linkage.file_path)?;
                let Ok((line, character)) = document.position_at(use_site.start_byte) else {
                    continue;
                };
                into.push(NamedProbe {
                    probe: Probe {
                        path: file.linkage.file_path.clone(),
                        document,
                        line,
                        character,
                    },
                    name: use_site.name.clone(),
                });
            }
        }
        Ok(by_language
            .into_iter()
            .filter_map(|(language, uses)| {
                let gate = if uses.inside.is_empty() {
                    if uses.outside.is_empty() {
                        return None;
                    }
                    Gate::PackagesOnly {
                        own: None,
                        probes: uses.outside,
                    }
                } else {
                    let mut probes = uses.inside;
                    probes.extend(uses.outside);
                    probes.truncate(READY_CANDIDATES);
                    Gate::Imported(probes)
                };
                Some((language, gate))
            })
            .collect())
    }

    /// Blocks until `language`'s server is ready, or its declared readiness
    /// bound runs out. A language with no planned gate is asked at `fallback`
    /// under the own-name rule; with no fallback either, nothing is asked of
    /// it, so nothing waits on it.
    ///
    /// # Errors
    /// [`NotReady::Server`] carrying bage's refusal, which names every
    /// candidate and the server's last answer to it;
    /// [`NotReady::OutsideTheProject`] when a packages-only gate's every
    /// answer stayed in its own file.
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
                    .map(|named| root.join(&named.probe.path).into_string())
                    .collect();
                let asked: Vec<ReadyProbe<'_>> = probes
                    .iter()
                    .zip(&paths)
                    .map(|(named, path)| ReadyProbe {
                        path,
                        content: named.probe.document.text(),
                        line: named.probe.line,
                        character: named.probe.character,
                    })
                    .collect();
                client
                    .await_ready_by(&asked)
                    .map(|_| ())
                    .map_err(NotReady::server(&probes[0].probe.path))
            }
            Some(Gate::PackagesOnly { own, probes }) => {
                let first = own.as_ref().or(fallback).unwrap_or(&probes[0].probe);
                own_name(client, root, first)?;
                beyond_own_file(client, root, probes)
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
        .map_err(NotReady::server(&probe.path))
}

/// Asks each probe once, of a server that already answers: ready on the
/// first answer that leaves the asking file, or — from a server that declared
/// its ready signals, which then all hold — on any answer, as
/// [`Client::await_ready_by`] judges one.
fn beyond_own_file(
    client: &mut Client,
    root: &Utf8Path,
    probes: &[NamedProbe],
) -> Result<(), NotReady> {
    let signalled = !client.config().ready_signals.is_empty();
    let mut stayed = Vec::with_capacity(probes.len());
    for NamedProbe { probe, name } in probes {
        let asked = root.join(&probe.path);
        let found = client
            .definition(
                asked.as_str(),
                probe.document.text(),
                probe.line,
                probe.character,
            )
            .map_err(NotReady::server(&probe.path))?;
        if found.iter().any(|at| !same_file(&at.path, &asked)) || (signalled && !found.is_empty()) {
            return Ok(());
        }
        stayed.push(ProbeInOwnFile {
            path: probe.path.clone(),
            line: probe.line + 1,
            name: name.clone(),
            locations: found.len(),
        });
    }
    Err(NotReady::OutsideTheProject(stayed))
}

/// Whether a location's `path` is the file `asked`: equal as written, or once
/// the filesystem resolves both (a symlinked root).
fn same_file(path: &str, asked: &Utf8Path) -> bool {
    path == asked.as_str()
        || matches!(
            (std::fs::canonicalize(path), std::fs::canonicalize(asked)),
            (Ok(a), Ok(b)) if a == b
        )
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

    /// The use candidates of `language`, whichever kind of import gate holds
    /// them.
    fn candidates<'g>(gates: &'g ReadyGates, language: &str) -> Vec<&'g Probe> {
        match gates.by_language.get(language) {
            Some(Gate::Imported(probes) | Gate::PackagesOnly { probes, .. }) => {
                probes.iter().map(|named| &named.probe).collect()
            }
            other => panic!("{language}: expected imported-name candidates, got {other:?}"),
        }
    }

    /// The text at a probe's position.
    fn at<'s>(probe: &Probe, src: &'s str) -> &'s str {
        let at = probe
            .document
            .byte_offset(probe.line, probe.character)
            .expect("offset");
        &src[at..]
    }

    /// Plans the import gates with `declared` as the names project files
    /// declare, each beside its file.
    fn plan_imports(
        language: &str,
        facts: &[FileFacts],
        documents: &Documents,
        declared: &[(&str, &str)],
    ) -> ReadyGates {
        let declared: Vec<(&str, Utf8PathBuf)> = declared
            .iter()
            .map(|(name, path)| (*name, Utf8PathBuf::from(*path)))
            .collect();
        let mut by_name: HashMap<&str, HashSet<&Utf8Path>> = HashMap::new();
        for (name, path) in &declared {
            by_name.entry(name).or_default().insert(path.as_path());
        }
        ReadyGates {
            by_language: ReadyGates::plan_imports(&served(&[language]), facts, &by_name, documents)
                .expect("plan"),
        }
    }

    const COUNTER: &str = "import { useState } from \"react\";\nimport { twice } from \"./helpers\";\n\nexport function Counter() {\n  const [n] = useState(1);\n  return twice(n);\n}\n";

    /// A loaded server always follows a name another project file declares,
    /// and never one from a package it cannot find, so the former is asked
    /// first even where the package name is used earlier in the file.
    #[test]
    fn a_name_another_project_file_declares_is_asked_before_a_package_name() {
        let (_dir, documents, facts) = world(&[
            ("counter.ts", COUNTER),
            (
                "helpers.ts",
                "export function twice(n: number): number {\n  return n * 2;\n}\n",
            ),
        ]);
        let gates = plan_imports(
            "typescript",
            &facts,
            &documents,
            &[("twice", "helpers.ts"), ("Counter", "counter.ts")],
        );
        let Some(Gate::Imported(probes)) = gates.by_language.get("typescript") else {
            panic!("expected an import gate, got {:?}", gates.by_language);
        };
        let asked: Vec<(&str, &str)> = probes
            .iter()
            .map(|named| (named.probe.path.as_str(), named.name.as_str()))
            .collect();
        assert_eq!(asked, [("counter.ts", "twice"), ("counter.ts", "useState")]);
        assert!(at(&probes[0].probe, COUNTER).starts_with("twice(n)"));
    }

    /// A name imported under another name is matched by the name it is
    /// imported as.
    #[test]
    fn a_renamed_import_is_matched_by_the_name_the_project_declares() {
        let src =
            "import { twice as double } from \"./helpers\";\n\nexport const four = double(2);\n";
        let (_dir, documents, facts) = world(&[("a.ts", src)]);
        let gates = plan_imports("typescript", &facts, &documents, &[("twice", "helpers.ts")]);
        assert!(
            matches!(gates.by_language.get("typescript"), Some(Gate::Imported(_))),
            "{:?}",
            gates.by_language
        );
    }

    /// When no imported name is declared by a project file, the gate is the
    /// packages-only one, so a server that follows none of them is refused at
    /// once instead of waited on. A name declared only in the file using it
    /// is not from another file.
    #[test]
    fn imports_of_packages_alone_make_a_packages_only_gate() {
        let (_dir, documents, facts) = world(&[("counter.ts", COUNTER)]);
        let gates = plan_imports(
            "typescript",
            &facts,
            &documents,
            &[("Counter", "counter.ts"), ("useState", "counter.ts")],
        );
        let Some(Gate::PackagesOnly { own: None, probes }) = gates.by_language.get("typescript")
        else {
            panic!("expected a packages-only gate, got {:?}", gates.by_language);
        };
        let names: Vec<&str> = probes.iter().map(|named| named.name.as_str()).collect();
        assert_eq!(names, ["useState"]);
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
