//! When a language server has loaded its project, so its answers mean what
//! they say.
//!
//! A server answers a name in the file it is asked about long before it has
//! loaded the rest of the project, and while loading it answers every other
//! name empty — which a pass would read as "calls nothing". So a server is
//! ready only on an answer that reaches ANOTHER file, at one of several uses
//! of imported names ([`Client::await_ready_by`]). Uses of names another file
//! of the project declares are asked first, unless an import from a runtime's
//! scheme module (`node:fs`) binds the name: a loaded server always follows
//! one, while a name from a package the server cannot find never leaves the
//! file however long it waits.
//!
//! A language whose files import only names no project file declares, or no
//! name at all, is ready on the server's own declared signal plus one
//! non-empty answer at a declaration's own name: it is
//! never refused for lacking a candidate, nor because its server cannot find
//! the packages those names come from. Each import the server cannot follow
//! out of its file is reported per file by the imports pass instead.
//!
//! The gates are planned once per ingest; the first wait on each server is its
//! warm-up, and every later pass passes the same gate at once.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use bage::facts::{Occurrence, Resolution};
use bage::lsp::{Client, LspError, ReadyProbe};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{Node, NodeId};

use crate::embedding::EmbeddingUnits;
use crate::lsp::calls::ServerNotReady;
use crate::lsp::documents::{Document, Documents};
use crate::lsp::session::SessionScope;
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
    /// Uses, in up to [`READY_CANDIDATES`] files, of imported names: those
    /// another project file declares first.
    Imported(Vec<Probe>),
    /// No file of the language uses a name another project file declares: a
    /// declaration's own name.
    OwnName(Probe),
}

/// The readiness gate of every session, keyed by its [`SessionScope::label`]:
/// each server is asked only about files it answers for, so a project still
/// loading never holds another's gate shut.
#[derive(Debug, Default)]
pub struct ReadyGates {
    by_language: BTreeMap<String, Gate>,
}

/// The label of the first of `scopes` that answers for a `language` file at
/// `path`.
fn serving<'s>(scopes: &'s [SessionScope], language: &str, path: &Utf8Path) -> Option<&'s str> {
    scopes
        .iter()
        .find(|s| s.language() == language && s.serves(path))
        .map(SessionScope::label)
}

/// A gate that never opened: the server refused, failed, or ran out a
/// declared bound, asked about `path`.
#[derive(Debug)]
pub(crate) struct NotReady {
    pub(crate) path: Utf8PathBuf,
    pub(crate) source: Box<LspError>,
}

impl NotReady {
    fn server(path: &Utf8Path) -> impl FnOnce(LspError) -> Self + '_ {
        move |source| Self {
            path: path.to_owned(),
            source: Box::new(source),
        }
    }
}

/// What a pass that passes the gate and then queries its server fails with:
/// the server refused, failed, or ran out a declared bound.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PassFailure {
    /// See the type.
    #[error(transparent)]
    Server(#[from] LspError),
    /// A server that said it was ready refused a query with an error LSP does
    /// not mark worth asking again. Its own variant so the message names the
    /// file and position: bage's refusal carries neither, and a user cannot
    /// act on "refused" alone.
    #[error(
        "the {pass} pass asked `{method}` at {path}:{line}:{character} and the server, which \
         had said it was ready, refused: {message}{code}. A ready server's refusal is its final \
         answer, so it was asked once and not again. The {pass} pass has no gap to report it \
         under, so the ingest stops here and nothing was published.",
        line = line + 1,
        character = character + 1,
        code = code.map(|c| format!(" (JSON-RPC code {c})")).unwrap_or_default()
    )]
    Refused {
        /// The pass that asked.
        pass: &'static str,
        /// Root-relative file asked about.
        path: Utf8PathBuf,
        /// Zero-based line asked at.
        line: u32,
        /// Zero-based UTF-16 character asked at.
        character: u32,
        /// The request method.
        method: String,
        /// The server's `error.code`, when it sent a number.
        code: Option<i64>,
        /// The server's `error.message`.
        message: String,
    },
}

impl PassFailure {
    pub(crate) fn missing_executable(
        &self,
        language: &str,
        command: &str,
        install_hint: Option<&str>,
    ) -> Option<Box<crate::lsp::session::MissingServerExecutable>> {
        match self {
            Self::Server(source) => crate::lsp::session::MissingServerExecutable::of(
                language,
                command,
                install_hint,
                source,
            ),
            Self::Refused { .. } => None,
        }
    }

    /// The typed refusal this is when the server of `language`, opened at
    /// `root`, found no ready moment for a query within the declared query
    /// bound; `None` for any other failure, a refusal included: the server was
    /// ready, and time does not change its answer.
    pub(crate) fn not_ready(
        &self,
        language: &str,
        command: &str,
        root: &Utf8Path,
        own_bound: bool,
    ) -> Option<Box<ServerNotReady>> {
        match self {
            Self::Server(source) => {
                ServerNotReady::of_pass(language, command, root, source, own_bound)
            }
            Self::Refused { .. } => None,
        }
    }

    /// Binds a query's failure to where `pass` asked it, so a ready server's
    /// refusal names the file and position; every other failure is unchanged.
    pub(crate) fn asked_at<'p>(
        pass: &'static str,
        path: &'p Utf8Path,
        line: u32,
        character: u32,
    ) -> impl FnOnce(LspError) -> Self + 'p {
        move |source| match source {
            LspError::Refused {
                method,
                code,
                message,
            } => Self::Refused {
                pass,
                path: path.to_owned(),
                line,
                character,
                method,
                code,
                message,
            },
            other => Self::Server(other),
        }
    }
}

impl From<NotReady> for PassFailure {
    fn from(not_ready: NotReady) -> Self {
        // A readiness probe never yields `Refused` (bage reads a probe's
        // refusal as "not ready yet"), so the gate's failure stays as it is.
        Self::Server(*not_ready.source)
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

/// Whether an import `specifier` names its module by a URL scheme
/// (`node:fs`, `bun:test`): a module the runtime provides, never a file of
/// the project. A path separator `::` (`std::mem`) is no scheme, nor is a
/// Windows drive (`C:\x`), so a scheme has two letters at least; `file:`
/// names a file, so it is not counted.
fn names_a_scheme(specifier: &str) -> bool {
    let Some((scheme, rest)) = specifier.split_once(':') else {
        return false;
    };
    !rest.starts_with(':')
        && scheme.len() >= 2
        && !scheme.eq_ignore_ascii_case("file")
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Whether `use_site`, in `file`, names something another project file
/// declares, under the name it is used by or the one it is imported as.
///
/// A name an import from a scheme module binds ([`names_a_scheme`]) is the
/// runtime's, even where a project file declares the same name: a server
/// follows it out of its file only when it has the runtime's type
/// definitions (`tsc` without `node` in its `types` never does), so it
/// proves nothing about the project.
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
    let binds_it = |item: &&bage::facts::ImportedItem| {
        item.alias.as_deref().unwrap_or(&item.name) == use_site.name
    };
    let from_a_scheme = file
        .linkage
        .imports
        .iter()
        .filter(|import| names_a_scheme(&import.source_specifier))
        .flat_map(|import| &import.items)
        .any(|item| binds_it(&item));
    !from_a_scheme
        && (elsewhere(&use_site.name)
            || file
                .linkage
                .imports
                .iter()
                .flat_map(|import| &import.items)
                .filter(binds_it)
                .any(|item| elsewhere(&item.name)))
}

impl ReadyGates {
    /// Plans the gate of every `served` language from its files in path
    /// order: per file, the first use of an imported name another project
    /// file declares and no scheme module (`node:fs`) binds, and the first
    /// use of any other imported name, the former asked first; else the name
    /// (`name_starts`) of the first node among `nodes` its language declares
    /// a `unit`, or failing one, a `container`.
    ///
    /// Only a declaration: an import statement carries a name too, and
    /// rust-analyzer answers nothing at a `use` of a crate it cannot find
    /// however loaded it is, so a file whose first named node is such an
    /// import would never pass. A loaded server resolves a declaration's own
    /// name at least to itself, a container's included, so a scope declaring
    /// only containers is gated too. A unit is asked first because some
    /// containers name another file (`mod helpers;`), which a unit's own name
    /// never needs. The declared classes decide, so no kind is named here.
    ///
    /// # Errors
    /// [`SymbolError::Read`] when a probed file cannot be read as text, and
    /// [`SymbolError::Units`] when a node of a served language cannot be
    /// classified.
    pub(crate) fn plan(
        scopes: &[SessionScope],
        facts: &[FileFacts],
        nodes: &[Node],
        name_starts: &HashMap<NodeId, u64>,
        documents: &Documents,
        units: &EmbeddingUnits,
    ) -> Result<Self, SymbolError> {
        let declared = declared_names(nodes);
        let mut by_language = Self::plan_imports(scopes, facts, &declared, documents)?;
        let served: HashSet<&str> = scopes.iter().map(SessionScope::language).collect();
        // The first container's name per session, used only where the session
        // declares no unit.
        let mut containers: BTreeMap<String, Probe> = BTreeMap::new();
        for node in nodes {
            if by_language.len() >= scopes.len() {
                break;
            }
            let Some(language) = crate::router::node_language(&node.core) else {
                continue;
            };
            if !served.contains(language) {
                continue;
            }
            let (Some(locator), Some(&at)) = (&node.core.locator, name_starts.get(&node.core.id))
            else {
                continue;
            };
            // Only a name the node spells inside its own bytes: a server may
            // place no item at a binding's name before them (an object key,
            // `const o = { k: () => … }`), and the calls pass asks there only
            // where its server does.
            if !(locator.start_byte..locator.end_byte).contains(&at) {
                continue;
            }
            let Some(label) = serving(scopes, language, &locator.file_path) else {
                continue;
            };
            if by_language.contains_key(label) {
                continue;
            }
            let classify = |e| SymbolError::Units(Box::new(e));
            let unit = units.is_unit(&node.core).map_err(classify)?;
            if !unit
                && (containers.contains_key(label)
                    || !units.is_named_declaration(&node.core).map_err(classify)?)
            {
                continue;
            }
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
            if unit {
                by_language.insert(label.to_owned(), Gate::OwnName(probe));
            } else {
                containers.insert(label.to_owned(), probe);
            }
        }
        for (label, probe) in containers {
            by_language
                .entry(label)
                .or_insert_with(|| Gate::OwnName(probe));
        }
        Ok(Self { by_language })
    }

    /// The import-use gates alone, per session, `declared` saying which names
    /// a project file declares.
    fn plan_imports(
        scopes: &[SessionScope],
        facts: &[FileFacts],
        declared: &HashMap<&str, HashSet<&Utf8Path>>,
        documents: &Documents,
    ) -> Result<BTreeMap<String, Gate>, SymbolError> {
        /// One session's uses: from inside the project, then the rest.
        #[derive(Default)]
        struct Uses {
            inside: Vec<Probe>,
            outside: Vec<Probe>,
        }
        let mut by_language: BTreeMap<String, Uses> = BTreeMap::new();
        for file in facts {
            let Some(label) = serving(scopes, file.linkage.lang.name(), &file.linkage.file_path)
            else {
                continue;
            };
            let held = by_language.entry(label.to_owned()).or_default();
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
                into.push(Probe {
                    path: file.linkage.file_path.clone(),
                    document,
                    line,
                    character,
                });
            }
        }
        // Only a name another project file declares proves a loaded project:
        // a package name stays in its file when the package is not installed,
        // however long the server has had.
        Ok(by_language
            .into_iter()
            .filter(|(_, uses)| !uses.inside.is_empty())
            .map(|(language, uses)| {
                let mut probes = uses.inside;
                probes.extend(uses.outside);
                probes.truncate(READY_CANDIDATES);
                (language, Gate::Imported(probes))
            })
            .collect())
    }

    /// Blocks until the server of `scope` is ready, or its declared readiness
    /// bound runs out. A session with no planned gate is asked at `fallback`
    /// under the own-name rule, so a caller passes only a declaration's own
    /// name, never an import; with no fallback either, nothing is asked of
    /// it, so nothing waits on it.
    ///
    /// # Errors
    /// [`NotReady`] carrying bage's refusal, which names every candidate and
    /// the server's last answer to it.
    pub(crate) fn wait(
        &self,
        scope: &SessionScope,
        client: &mut Client,
        root: &Utf8Path,
        fallback: Option<&Probe>,
    ) -> Result<(), NotReady> {
        match self.by_language.get(scope.label()) {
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
                    .map_err(NotReady::server(&probes[0].path))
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

/// Whether a location's `path` is the file `asked`: equal as written, or once
/// the filesystem resolves both (a symlinked root).
pub(crate) fn same_file(path: &str, asked: &Utf8Path) -> bool {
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

    #[test]
    fn missing_tool_pass_failure_keeps_the_candidate_remedy() {
        let source = LspError::MissingExecutable {
            method: "textDocument/definition".into(),
            executable: "compiler-tool".into(),
            message: "needed [compiler-tool] missing".into(),
            locations: vec![],
            stderr: Box::new(bage::lsp::StderrTail::default()),
        };
        let failure = PassFailure::Server(source);
        let missing = failure
            .missing_executable("rust", "custom-server", Some("install-toolchain"))
            .expect("typed missing executable");
        assert_eq!(missing.executable, "compiler-tool");
        assert_eq!(missing.command, "custom-server");
        assert_eq!(missing.install_hint.as_deref(), Some("install-toolchain"));
        assert_eq!(
            missing.remedy,
            "the server's declared install hint is `install-toolchain`"
        );
        let plain = PassFailure::Server(LspError::Closed {
            method: "definition".into(),
        });
        assert!(
            plain
                .missing_executable("rust", "custom-server", None)
                .is_none()
        );
    }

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

    /// The use candidates of `language`'s import gate.
    fn candidates<'g>(gates: &'g ReadyGates, language: &str) -> Vec<&'g Probe> {
        match gates.by_language.get(language) {
            Some(Gate::Imported(probes)) => probes.iter().collect(),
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
            by_language: ReadyGates::plan_imports(
                &[SessionScope::language_wide(language)],
                facts,
                &by_name,
                documents,
            )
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
        let asked: Vec<&str> = probes.iter().map(|probe| at(probe, COUNTER)).collect();
        assert!(asked[0].starts_with("twice(n)"), "{asked:?}");
        assert!(asked[1].starts_with("useState(1)"), "{asked:?}");
        assert_eq!(asked.len(), 2, "{asked:?}");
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

    /// When no imported name is declared by another project file, no import
    /// gate is planned: a server that cannot find the packages would keep
    /// every such answer in its file however long it ran, so the
    /// language falls to the own-name gate. A name declared only in the file
    /// using it is not from another file.
    #[test]
    fn imports_of_packages_alone_plan_no_import_gate() {
        let (_dir, documents, facts) = world(&[("counter.ts", COUNTER)]);
        let gates = plan_imports(
            "typescript",
            &facts,
            &documents,
            &[("Counter", "counter.ts"), ("useState", "counter.ts")],
        );
        assert!(
            gates.by_language.is_empty(),
            "a package-only language got an import gate: {:?}",
            gates.by_language
        );
    }

    /// The positive control for the case above: the same file, with `twice`
    /// declared by another file, does get one.
    #[test]
    fn the_same_file_with_a_project_import_plans_an_import_gate() {
        let (_dir, documents, facts) = world(&[("counter.ts", COUNTER)]);
        let gates = plan_imports(
            "typescript",
            &facts,
            &documents,
            &[("Counter", "counter.ts"), ("twice", "helpers.ts")],
        );
        assert!(
            matches!(gates.by_language.get("typescript"), Some(Gate::Imported(_))),
            "{:?}",
            gates.by_language
        );
    }

    /// A name bound by an import from a module named by a URL scheme
    /// (`node:child_process`) is the runtime's, never a project file's, though
    /// another file of the project, in any language, declares the same name:
    /// a server follows it out of its file only when it has the runtime's type
    /// definitions, so it is never asked first. The same file importing from a
    /// project path is the positive control.
    #[test]
    fn a_name_from_a_scheme_module_is_not_from_another_project_file() {
        let declared = [("spawn", "src/lib.rs"), ("path", "src/path.ts")];
        let cases = [
            (
                "a named import from node:",
                "import { spawn } from \"node:child_process\";\n\nexport function run() {\n  return spawn(\"ls\");\n}\n",
                false,
            ),
            (
                "a renamed import from node:",
                "import { spawn as s } from \"node:child_process\";\n\nexport function run() {\n  return s(\"ls\");\n}\n",
                false,
            ),
            (
                "a default import from node:",
                "import path from \"node:path\";\n\nexport function base() {\n  return path.basename(\"a\");\n}\n",
                false,
            ),
            (
                "a named import from a project path",
                "import { spawn } from \"./spawner.mjs\";\n\nexport function run() {\n  return spawn(\"ls\");\n}\n",
                true,
            ),
        ];
        for (name, src, gated) in cases {
            let (_dir, documents, facts) = world(&[("run.mjs", src)]);
            let gates = plan_imports("javascript", &facts, &documents, &declared);
            assert_eq!(
                matches!(gates.by_language.get("javascript"), Some(Gate::Imported(_))),
                gated,
                "{name}: {:?}",
                gates.by_language
            );
        }
    }

    /// Only a specifier that opens with a URL scheme is one: a path, a
    /// package, an alias and Rust's `::` are not.
    #[test]
    fn a_scheme_is_told_from_a_path_a_package_and_a_rust_path() {
        let cases = [
            ("node:fs", true),
            ("node:child_process", true),
            ("bun:test", true),
            ("npm:react@19", true),
            ("./helpers", false),
            ("../../page-server.mjs", false),
            ("@/lib/graph", false),
            ("@playwright/test", false),
            ("react", false),
            ("crate::lsp::ready", false),
            ("std::mem", false),
            ("github.com/me/mod", false),
            (":fs", false),
            ("C:\\x", false),
            ("C:/x", false),
            ("file:///srv/a.mjs", false),
            ("FILE:./a.mjs", false),
            ("", false),
        ];
        for (specifier, scheme) in cases {
            assert_eq!(names_a_scheme(specifier), scheme, "{specifier:?}");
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
            "use crate::c::take;\n\npub fn g(v: &mut Vec<u32>) -> Vec<u32> {\n    take(v)\n}\n";
        let (_dir, documents, facts) = world(&[
            (
                "a.rs",
                "mod helpers;\n\npub fn f() -> u32 {\n    helpers::assist(1)\n}\n",
            ),
            ("b.rs", imported),
        ]);
        let gates = plan_imports("rust", &facts, &documents, &[("take", "c.rs")]);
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
        let src = "import _ from './lodash';\nimport { join } from './path';\n\nexport function f() {\n  return _.map([join('a', 'b')]);\n}\n";
        let (_dir, documents, facts) = world(&[("m.ts", src)]);
        let gates = plan_imports(
            "typescript",
            &facts,
            &documents,
            &[("_", "lodash.ts"), ("join", "path.ts")],
        );
        let probes = candidates(&gates, "typescript");
        let at = probes[0]
            .document
            .byte_offset(probes[0].line, probes[0].character)
            .expect("offset");
        assert!(src[at..].starts_with("join("), "{}", &src[at..]);
    }

    /// A ready server's refusal names the pass, the file, the one-based
    /// position and the server's own words, and is never read as a server
    /// that was not ready; any other failure passes through unchanged.
    #[test]
    fn a_refusal_names_where_it_was_asked_and_is_not_a_readiness_failure() {
        let refused = PassFailure::asked_at("declared bodies", Utf8Path::new("src/lib.rs"), 4, 7)(
            LspError::Refused {
                method: "textDocument/definition".to_owned(),
                code: Some(0),
                message: "no identifier found".to_owned(),
            },
        );
        let text = refused.to_string();
        for part in [
            "the declared bodies pass",
            "`textDocument/definition`",
            "src/lib.rs:5:8",
            "refused: no identifier found (JSON-RPC code 0)",
            "asked once",
            "nothing was published",
        ] {
            assert!(text.contains(part), "missing {part:?} in {text}");
        }
        assert!(
            refused
                .not_ready("rust", "rust-analyzer", Utf8Path::new("/root"), false)
                .is_none()
        );

        let closed =
            PassFailure::asked_at("imports", Utf8Path::new("a.go"), 0, 0)(LspError::Closed {
                method: "textDocument/definition".to_owned(),
            });
        assert!(
            matches!(closed, PassFailure::Server(LspError::Closed { .. })),
            "{closed:?}"
        );

        // A server that never answered while ready IS the not-ready refusal,
        // root-relative, naming where its bound is declared.
        let stayed = PassFailure::Server(LspError::NotReadyDeadline {
            method: "textDocument/definition".to_owned(),
            path: "/root/src/lib.rs".to_owned(),
            after: std::time::Duration::from_secs(300),
            signal: None,
            latest: None,
            withdrawals: 1,
        });
        let not_ready = stayed
            .not_ready("rust", "rust-analyzer", Utf8Path::new("/root"), true)
            .expect("a not-ready deadline is the not-ready refusal");
        assert_eq!(
            (not_ready.path.as_str(), not_ready.own_bound),
            ("src/lib.rs", true)
        );
    }

    /// Plans every gate of one Rust file under the shipped unit rules, with
    /// the kinds in `containers` declared `container` instead, from nodes the
    /// real builder makes.
    async fn plan_rust(src: &str, containers: &[&str]) -> (ReadyGates, Probe) {
        plan_one("lib.rs", "rust", src, containers).await
    }

    /// Plans every gate of the one file `path` of `language` under the shipped
    /// unit rules, with the kinds in `containers` declared `container`
    /// instead, from nodes the real builder makes.
    async fn plan_one(
        path: &str,
        language: &str,
        src: &str,
        containers: &[&str],
    ) -> (ReadyGates, Probe) {
        use hylla_model::{ArtifactRef, Scope, Snapshot, UnitClass, UnitRules};
        let (_dir, documents, facts) = world(&[(path, src)]);
        let parsed = FileParser::new()
            .parse_bytes(Utf8Path::new(path), src.as_bytes())
            .expect("parse");
        let artifact = ArtifactRef::new("github.com/me/ready", "main").expect("artifact");
        let store = crate::pipeline::StorageNodeLookup::holding(
            &Scope::Artifact(artifact.clone()),
            Vec::new(),
        )
        .await;
        let built = crate::builder::CodeBuilder::new(&store)
            .build_file(
                &artifact,
                Snapshot::committed(1).expect("snapshot"),
                &parsed,
            )
            .await
            .expect("build");
        let rules: Vec<UnitRules> = hylla_settings::shipped_unit_rules()
            .expect("shipped seed parses")
            .into_iter()
            .map(|rule| {
                if rule.language() != language {
                    return rule;
                }
                let classes: Vec<(String, UnitClass)> = rule
                    .iter()
                    .map(|(kind, class)| {
                        let class = if containers.contains(&kind) {
                            UnitClass::Container
                        } else {
                            class
                        };
                        (kind.to_owned(), class)
                    })
                    .collect();
                UnitRules::new(language, classes).expect("one class per kind")
            })
            .collect();
        let units = EmbeddingUnits::new(rules).expect("units");
        let name_starts: HashMap<NodeId, u64> = built.name_starts.iter().cloned().collect();
        let gates = ReadyGates::plan(
            &[SessionScope::language_wide(language)],
            &facts,
            &built.nodes,
            &name_starts,
            &documents,
            &units,
        )
        .expect("plan");
        let probe = match gates.by_language.get(language) {
            Some(Gate::OwnName(probe)) => probe.clone(),
            other => panic!("expected an own-name gate, got {other:?}"),
        };
        (gates, probe)
    }

    /// A function bound to a name before its own bytes is never the gate: the
    /// server may place no item at that name (an object key), so a unit that
    /// spells its own name is asked instead.
    #[tokio::test]
    async fn a_name_before_a_units_own_bytes_is_not_its_gate() {
        let src = "const o = { k: () => 1 };

export function g(): number {
  return 1;
}
";
        let (_gates, probe) = plan_one("a.ts", "typescript", src, &[]).await;
        assert!(at(&probe, src).starts_with("g()"), "{}", at(&probe, src));
    }

    /// A scope whose declarations are all declared `container`, beside a
    /// `use` of a crate no manifest provides, still gets an own-name gate: a
    /// container's name resolves to itself, and the import never leaves its
    /// file however loaded the server is. Before containers counted,
    /// this scope had no gate, and the imports pass fell back to the import.
    #[tokio::test]
    async fn a_scope_of_containers_alone_is_gated_at_a_containers_own_name() {
        let src = "use missing_crate::Thing;\n\npub struct Holder {\n    pub t: u32,\n}\n\npub struct Marker;\n";
        let (_gates, probe) = plan_rust(src, &["struct_item"]).await;
        assert!(
            at(&probe, src).starts_with("Holder {"),
            "{}",
            at(&probe, src)
        );
    }

    /// Where a scope has both, a unit is asked before a container: a
    /// container such as `mod helpers;` points at another file, which a
    /// unit's own name never needs.
    #[tokio::test]
    async fn a_unit_is_preferred_over_an_earlier_container() {
        let src = "pub struct Holder;\n\npub fn run() -> u32 {\n    1\n}\n";
        let (_gates, probe) = plan_rust(src, &["struct_item"]).await;
        assert!(at(&probe, src).starts_with("run()"), "{}", at(&probe, src));
    }

    /// Candidates come from several files, never more than the bound, so one
    /// file's use a server cannot follow does not hold the gate shut.
    #[test]
    fn candidates_span_files_up_to_the_bound() {
        let files: Vec<(String, String)> = (0..READY_CANDIDATES + 3)
            .map(|i| {
                (
                    format!("f{i:02}.rs"),
                    "use crate::lib::take;\n\npub fn g(v: &mut Vec<u32>) -> Vec<u32> {\n    take(v)\n}\n"
                        .to_owned(),
                )
            })
            .collect();
        let borrowed: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, s)| (p.as_str(), s.as_str()))
            .collect();
        let (_dir, documents, facts) = world(&borrowed);
        let gates = plan_imports("rust", &facts, &documents, &[("take", "lib.rs")]);
        let probes = candidates(&gates, "rust");
        assert_eq!(probes.len(), READY_CANDIDATES);
        let distinct: HashSet<&Utf8PathBuf> = probes.iter().map(|p| &p.path).collect();
        assert_eq!(distinct.len(), READY_CANDIDATES);
    }
}
