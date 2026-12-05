//! When a language server has loaded its project, so its answers mean what
//! they say.
//!
//! A server answers a name in the file it is asked about long before it has
//! loaded the rest of the project, and while loading it answers every other
//! name empty — which a pass would read as "calls nothing". So a server is
//! ready only on an answer that reaches ANOTHER file, at one of several uses
//! of imported names ([`Client::await_ready_by`]), asked in three tiers
//! ([`Origin`]). First, uses whose import reaches, by its module name, a
//! file of the same language family that declares the name: a loaded server
//! always follows such a name. Next, uses of a name such a file declares
//! where the import cannot be traced to it (a path alias, a bare package
//! name, a Rust path from another crate). Last, every other use: a name from
//! a package or a runtime module the server cannot find never leaves the
//! file however long it waits, so such uses never choose the gate.
//!
//! A language whose files import no name a file of its family declares, or
//! no name at all, is ready on the server's own declared signal plus one
//! non-empty answer at a declaration's own name: it is never refused for
//! lacking a candidate, nor because its server cannot find the packages those
//! names come from. Each import the server cannot follow out of its file is
//! reported per file by the imports pass instead.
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
    /// Uses, in up to [`READY_CANDIDATES`] files, of imported names, by
    /// [`Origin`].
    Imported(Vec<Probe>),
    /// No file of the language uses a name a project file of its family
    /// declares: a declaration's own name.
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
    /// Where the readiness gate asked, when its probe ran out the bound.
    pub(crate) asked: GateAsked,
}

impl NotReady {
    /// Binds a failure to the gate that asked at `probes`: a probe that ran
    /// out its bound keeps where it asked, as `asked` names it, so the
    /// refusal can say where it looked.
    fn gate(
        probes: &[Probe],
        asked: fn(&[Probe]) -> GateAsked,
    ) -> impl FnOnce(LspError) -> Self + '_ {
        move |source| {
            let asked = match source {
                LspError::ReadyProbeDeadline { .. } | LspError::ReadyProbesDeadline { .. } => {
                    asked(probes)
                }
                _ => GateAsked::Nowhere,
            };
            Self {
                path: probes[0].path.clone(),
                source: Box::new(source),
                asked,
            }
        }
    }
}

/// The opening of the request a readiness refusal names when the gate asked
/// at a declaration's own name.
pub(crate) const AT_OWN_NAME: &str = "the readiness probe at the declaration's own name";

/// The opening of the request a readiness refusal names when the gate asked
/// at uses of imported names.
pub(crate) const AT_USES: &str = "the readiness probe at the uses of imported names";

/// Which readiness gate asked a request that ran out its bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskedAt {
    /// No gate that names its places: a query, or a readiness wait whose
    /// places are not known.
    Unnamed,
    /// The gate at a declaration's own name.
    OwnName,
    /// The gate at uses of imported names.
    Uses,
}

/// Where a readiness gate asked, when no answer there showed the project
/// loaded within the bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GateAsked {
    /// The failure was not a readiness probe running out its bound.
    Nowhere,
    /// At a declaration's own name, which a server that has loaded a project
    /// holding the file answers at least with the declaration itself.
    OwnName(Probed),
    /// At uses of imported names, of which only an answer in another file
    /// opens the gate.
    Uses(Vec<Probed>),
}

impl GateAsked {
    fn own_name(probes: &[Probe]) -> Self {
        Self::OwnName(Probed::of(&probes[0]))
    }

    fn uses(probes: &[Probe]) -> Self {
        Self::Uses(probes.iter().map(Probed::of).collect())
    }

    /// Which gate asked, as the refusal's message reads it.
    pub(crate) fn kind(&self) -> AskedAt {
        match self {
            Self::Nowhere => AskedAt::Unnamed,
            Self::OwnName(_) => AskedAt::OwnName,
            Self::Uses(_) => AskedAt::Uses,
        }
    }

    /// What a refusal says was asked: the readiness probe, and where it
    /// asked when that is known.
    pub(crate) fn request(&self) -> String {
        match self {
            Self::Nowhere => "the readiness probe".to_owned(),
            Self::OwnName(place) => format!("{AT_OWN_NAME} {place}"),
            Self::Uses(places) => format!(
                "{AT_USES} {}",
                places
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

/// A place a readiness gate asked at, with the name written there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Probed {
    /// Root-relative file.
    pub(crate) path: Utf8PathBuf,
    /// Zero-based line.
    pub(crate) line: u32,
    /// Zero-based UTF-16 character.
    pub(crate) character: u32,
    /// The identifier that starts there, a raw one (`r#type`) whole; empty
    /// when none does.
    pub(crate) name: String,
}

impl Probed {
    fn of(probe: &Probe) -> Self {
        let text = probe.document.text();
        let name = probe
            .document
            .byte_offset(probe.line, probe.character)
            .ok()
            .and_then(|at| text.get(at..))
            .map(|rest| {
                let (raw, rest) = rest
                    .strip_prefix("r#")
                    .map_or(("", rest), |ident| ("r#", ident));
                let ident: String = rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
                    .collect();
                if ident.is_empty() {
                    String::new()
                } else {
                    format!("{raw}{ident}")
                }
            })
            .unwrap_or_default();
        Self {
            path: probe.path.clone(),
            line: probe.line,
            character: probe.character,
            name,
        }
    }
}

/// Positions one-based, as an editor shows them.
impl std::fmt::Display for Probed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if !self.name.is_empty() {
            write!(f, "`{}` at ", self.name)?;
        }
        write!(f, "{}:{}:{}", self.path, self.line + 1, self.character + 1)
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

/// Every file each declared name is declared in. A name declared nowhere
/// comes from a package.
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

/// The modules Node provides under a bare name, which a project file never
/// is.
const NODE_BUILTINS: &[&str] = &[
    "assert",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "stream",
    "string_decoder",
    "sys",
    "timers",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];

/// The subpaths Node itself provides under a built-in's name. Any other
/// subpath (`util/format`) is a package's, never a built-in.
const NODE_SUBPATHS: &[&str] = &[
    "assert/strict",
    "dns/promises",
    "fs/promises",
    "path/posix",
    "path/win32",
    "readline/promises",
    "stream/consumers",
    "stream/promises",
    "stream/web",
    "timers/promises",
    "util/types",
];

/// Whether an import `specifier` names a Node built-in module: exactly by
/// its bare name (`path`) or by one of Node's own subpaths (`fs/promises`).
fn names_a_node_builtin(specifier: &str) -> bool {
    NODE_BUILTINS.contains(&specifier) || NODE_SUBPATHS.contains(&specifier)
}

/// The family of languages whose files import one another's names: a
/// JavaScript file imports a TypeScript file's names, never a Rust file's.
fn family(language: &str) -> &str {
    match language {
        "javascript" | "typescript" | "tsx" | "svelte" | "vue" | "astro" => "script",
        other => other,
    }
}

/// The family of the code file at `path`, by the route its extension takes.
fn family_at(path: &Utf8Path) -> Option<&'static str> {
    match crate::router::route(path)? {
        crate::router::Route::Bage(lang) => Some(family(lang.name())),
        _ => None,
    }
}

/// The extensions a script module name may carry: `./helpers.js` names
/// `helpers.ts` as well.
const SCRIPT_EXTENSIONS: &[&str] = &[
    "js", "mjs", "cjs", "jsx", "ts", "mts", "cts", "tsx", "svelte", "vue", "astro",
];

/// Where an import's module name leads, as far as its text and the
/// project's file list tell.
#[derive(Debug, PartialEq, Eq)]
enum Reach {
    /// A root-relative path: the declaring file is that file, under any
    /// extension, or sits in that folder.
    Path(Utf8PathBuf),
    /// Trailing module names: the declaring file's path, its extension
    /// dropped, ends with them, or its folder's does.
    Tail(Vec<String>),
    /// Not to be told: a scheme module, a package, a path alias, a path
    /// outside the root, a Rust path from another crate, or a language whose
    /// module names are not read here.
    Unknown,
}

impl Reach {
    /// Where `specifier`, imported by the `family` file at `file`, leads;
    /// `module` gives the folder of a Rust module the file declares by name
    /// (`mod shapes;`), when the file list shows its file.
    ///
    /// No manifest or config is read: a bare package name (`fs`, `react`,
    /// a workspace package) and a path alias (`@/…`) cannot be told from
    /// a package that is not installed, so they are [`Reach::Unknown`], as a
    /// scheme module (`node:fs`) is.
    fn of(
        family: &str,
        file: &Utf8Path,
        specifier: &str,
        module: impl Fn(&str) -> Option<Utf8PathBuf>,
    ) -> Self {
        if names_a_scheme(specifier) {
            return Self::Unknown;
        }
        match family {
            "script"
                if specifier == "."
                    || specifier == ".."
                    || specifier.starts_with("./")
                    || specifier.starts_with("../") =>
            {
                Self::beside(file, 0, specifier.split('/'))
            }
            "rust" => {
                let keyword = |part: &str| matches!(part, "crate" | "self" | "super");
                let parts: Vec<&str> = specifier.split("::").collect();
                let tail: Vec<String> = parts
                    .iter()
                    .skip_while(|part| keyword(part))
                    .map(|part| (*part).to_owned())
                    .collect();
                match parts.split_first() {
                    // A path from this crate's root or module is surely the
                    // project's.
                    Some((first, _)) if keyword(first) && !tail.is_empty() => Self::Tail(tail),
                    // A path from a module the file declares leads to that
                    // module's file; any other first name may be a crate.
                    Some((first, rest)) if !keyword(first) => module(first)
                        .map_or(Self::Unknown, |folder| {
                            Self::Path(rest.iter().fold(folder, |at, part| at.join(part)))
                        }),
                    _ => Self::Unknown,
                }
            }
            "python" => {
                let dots = specifier.len() - specifier.trim_start_matches('.').len();
                let rest = &specifier[dots..];
                if dots > 0 {
                    Self::beside(file, dots - 1, rest.split('.'))
                } else if rest.is_empty() {
                    Self::Unknown
                } else {
                    Self::Tail(rest.split('.').map(str::to_owned).collect())
                }
            }
            _ => Self::Unknown,
        }
    }

    /// The path `parts` lead to from the folder of `file`, `up` folders
    /// higher; [`Reach::Unknown`] once they climb above the root.
    fn beside<'p>(file: &Utf8Path, up: usize, parts: impl Iterator<Item = &'p str>) -> Self {
        let mut at: Vec<&str> = file
            .parent()
            .map(|folder| folder.iter().collect())
            .unwrap_or_default();
        for _ in 0..up {
            if at.pop().is_none() {
                return Self::Unknown;
            }
        }
        for part in parts {
            match part {
                "" | "." => {}
                ".." => {
                    if at.pop().is_none() {
                        return Self::Unknown;
                    }
                }
                name => at.push(name),
            }
        }
        Self::Path(at.into_iter().collect())
    }

    /// Whether the file at `declaring` is where this leads.
    fn reaches(&self, declaring: &Utf8Path) -> bool {
        let stem = declaring.with_extension("");
        match self {
            Self::Path(target) => {
                // A module name keeps every dot of a dotted file name
                // (`./user.service`), and drops a script extension it may
                // carry (`./helpers.js`) and the `.d` of a declaration file.
                let written = target
                    .extension()
                    .filter(|extension| SCRIPT_EXTENSIONS.contains(extension))
                    .map_or_else(|| target.clone(), |_| target.with_extension(""));
                let names = |stem: &Utf8Path| stem == target || stem == written;
                names(&stem)
                    || (stem.extension() == Some("d") && names(&stem.with_extension("")))
                    || declaring.parent() == Some(target.as_path())
            }
            Self::Tail(tail) => {
                let names: Vec<&str> = stem.iter().collect();
                let ends = |names: &[&str]| {
                    names.len() >= tail.len()
                        && names[names.len() - tail.len()..]
                            .iter()
                            .zip(tail)
                            .all(|(name, want)| *name == want.as_str())
                };
                ends(&names) || names.split_last().is_some_and(|(_, folder)| ends(folder))
            }
            Self::Unknown => false,
        }
    }
}

/// How surely a use of an imported name shows a loaded project, which
/// decides when a readiness gate asks at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// The import that binds the name reaches, by its module name, a file of
    /// the same language family that declares it ([`Reach`]): a loaded server
    /// always follows it out of its file. Asked first.
    Reached,
    /// A file of the same language family declares the name, but the import
    /// cannot be traced to it: a path alias, a bare package or module name, a
    /// Rust path from another crate, or a path to a file that may re-export
    /// it. Asked next. Either tier chooses the import gate, so a scope whose
    /// project imports cannot be traced is never left to the own-name gate,
    /// which a server with no ready signal passes while it still loads.
    Declared,
    /// Neither, or a runtime module binds the name (a scheme module such as
    /// `node:fs`, a Node built-in such as `fs`, or Rust's standard library):
    /// it leaves its file only when the server has that runtime or package,
    /// so it proves nothing about the project. Asked last, and never the
    /// reason a gate is planned.
    Outside,
}

/// One name an import binds.
struct Binding {
    /// The name it is used by: its alias, else its own.
    local: String,
    /// The name the module it comes from declares it under.
    name: String,
    /// Where that module's name leads.
    reach: Reach,
    /// Whether that module is the runtime's: a scheme module, a Node
    /// built-in module, or Rust's standard library.
    runtime: bool,
}

/// Every name `file`'s imports bind, `files` being the project's files.
///
/// The parser names a Rust item of a nested group by its path below the
/// group (`use crate::{lsp::calls::fold}` binds `fold` from
/// `crate::lsp::calls`), and a `self` item binds the module itself.
fn bindings(file: &FileFacts, files: &HashSet<&Utf8Path>) -> Vec<Binding> {
    let family = family(file.linkage.lang.name());
    let path = &file.linkage.file_path;
    let module = |name: &str| rust_module(file, name, files);
    let mut out = Vec::new();
    for import in &file.linkage.imports {
        for item in &import.items {
            let (below, leaf) = match item.name.rsplit_once("::") {
                Some((below, leaf)) if family == "rust" => (below, leaf),
                _ => ("", item.name.as_str()),
            };
            let source = import.source_specifier.as_str();
            let mut from = [source, below]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("::");
            let mut name = leaf.to_owned();
            if family == "rust" && leaf == "self" {
                let (parent, last) = from.rsplit_once("::").unwrap_or(("", from.as_str()));
                name = last.to_owned();
                from = parent.to_owned();
            }
            let runtime = names_a_scheme(&from)
                || (family == "script" && names_a_node_builtin(&from))
                || (family == "rust"
                    && matches!(from.split("::").next(), Some("std" | "core" | "alloc")));
            out.push(Binding {
                local: item.alias.clone().unwrap_or_else(|| name.clone()),
                reach: Reach::of(family, path, &from, module),
                name,
                runtime,
            });
        }
    }
    out
}

/// The folder a Rust module `name` that `file` declares (`mod name;`) is
/// read from, when the project's file list shows its file there: beside a
/// crate root or `mod.rs`, else in the folder named after the file.
///
/// A crate root is `lib.rs` or `main.rs`; a file directly under `src/bin`
/// unless `src/bin.rs` makes that folder a module; and `build.rs` or a file
/// directly under `tests`, `examples` or `benches` beside a crate's
/// `src/lib.rs` or `src/main.rs`, so a module folder of that name inside
/// `src` is not read as one.
fn rust_module(file: &FileFacts, name: &str, files: &HashSet<&Utf8Path>) -> Option<Utf8PathBuf> {
    let declares = file
        .scopes
        .as_ref()?
        .scopes
        .first()?
        .bindings
        .iter()
        .any(|binding| binding.name == name);
    if !declares {
        return None;
    }
    let path = &file.linkage.file_path;
    let folder = path.parent()?;
    let holds_a_crate = |at: &Utf8Path| {
        ["src/lib.rs", "src/main.rs"]
            .iter()
            .any(|root| files.contains(at.join(root).as_path()))
    };
    let root = match path.file_name()? {
        "lib.rs" | "main.rs" | "mod.rs" => true,
        "build.rs" => holds_a_crate(folder),
        _ => match (folder.file_name(), folder.parent()) {
            (Some("tests" | "examples" | "benches"), Some(up)) => holds_a_crate(up),
            (Some("bin"), Some(src)) => {
                src.file_name() == Some("src") && !files.contains(src.join("bin.rs").as_path())
            }
            _ => false,
        },
    };
    let base = if root {
        folder.to_owned()
    } else {
        folder.join(path.file_stem()?)
    };
    let at = base.join(name);
    (files.contains(at.with_extension("rs").as_path())
        || files.contains(at.join("mod.rs").as_path()))
    .then_some(at)
}

/// Every file of the project: each parsed file and each file a node is
/// declared in.
fn project_files<'a>(
    facts: &'a [FileFacts],
    declared: &HashMap<&str, HashSet<&'a Utf8Path>>,
) -> HashSet<&'a Utf8Path> {
    facts
        .iter()
        .map(|file| file.linkage.file_path.as_path())
        .chain(declared.values().flatten().copied())
        .collect()
}

/// The files each name is declared in, `declared` split by the language
/// family of each declaring file, so a plan works out each file's family
/// once.
fn by_family<'a>(
    declared: &HashMap<&'a str, HashSet<&'a Utf8Path>>,
) -> HashMap<&'static str, HashMap<&'a str, Vec<&'a Utf8Path>>> {
    let mut families: HashMap<&Utf8Path, Option<&'static str>> = HashMap::new();
    let mut out: HashMap<&'static str, HashMap<&str, Vec<&Utf8Path>>> = HashMap::new();
    for (name, files) in declared {
        for &file in files {
            if let Some(family) = *families.entry(file).or_insert_with(|| family_at(file)) {
                out.entry(family)
                    .or_default()
                    .entry(*name)
                    .or_default()
                    .push(file);
            }
        }
    }
    out
}

/// The [`Origin`] of `use_site`, in `file`, whose imports bind `bound`,
/// `declared` holding the files of `file`'s language family each name is
/// declared in.
fn origin(
    use_site: &Occurrence,
    file: &FileFacts,
    bound: &[Binding],
    declared: &HashMap<&str, Vec<&Utf8Path>>,
) -> Origin {
    let declares = |name: &str, at: &dyn Fn(&Utf8Path) -> bool| {
        declared
            .get(name)
            .is_some_and(|files| files.iter().any(|f| *f != file.linkage.file_path && at(f)))
    };
    let binding: Vec<&Binding> = bound
        .iter()
        .filter(|binding| binding.local == use_site.name)
        .collect();
    if binding.iter().any(|binding| binding.runtime) {
        return Origin::Outside;
    }
    let reached = binding.iter().any(|binding| {
        let at = |f: &Utf8Path| binding.reach.reaches(f);
        declares(&use_site.name, &at) || declares(&binding.name, &at)
    });
    if reached {
        return Origin::Reached;
    }
    let anywhere = |_: &Utf8Path| true;
    if declares(&use_site.name, &anywhere)
        || binding
            .iter()
            .any(|binding| declares(&binding.name, &anywhere))
    {
        Origin::Declared
    } else {
        Origin::Outside
    }
}

impl ReadyGates {
    /// Plans the gate of every `served` language from its files in path
    /// order: per file, the first use of an imported name of each [`Origin`],
    /// asked in that order, wherever a use of the first two origins exists;
    /// else the name (`name_starts`) of the first node among `nodes` its
    /// language declares a `unit`, or failing one, a `container`.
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
        /// One session's uses, by [`Origin`].
        #[derive(Default)]
        struct Uses {
            reached: Vec<Probe>,
            declared: Vec<Probe>,
            outside: Vec<Probe>,
        }
        let files = project_files(facts, declared);
        let families = by_family(declared);
        let none = HashMap::new();
        let mut by_language: BTreeMap<String, Uses> = BTreeMap::new();
        for file in facts {
            let Some(label) = serving(scopes, file.linkage.lang.name(), &file.linkage.file_path)
            else {
                continue;
            };
            let held = by_language.entry(label.to_owned()).or_default();
            // The gate asks the first tier first and keeps only the bound, so
            // once that tier is full no later file changes it.
            if held.reached.len() >= READY_CANDIDATES {
                continue;
            }
            let Some(scopes) = file.scopes.as_ref() else {
                continue;
            };
            // `_` names nothing a server resolves; bage refuses a probe on it.
            let mut uses = scopes
                .occurrences
                .iter()
                .filter(|o| o.resolution == Resolution::ImportedName && o.name != "_")
                .peekable();
            if uses.peek().is_none() {
                continue;
            }
            let bound = bindings(file, &files);
            let declared_here = families
                .get(family(file.linkage.lang.name()))
                .unwrap_or(&none);
            // Per file, the first use of each origin.
            let (mut reached, mut known, mut outside) = (None, None, None);
            for use_site in uses {
                let first = match origin(use_site, file, &bound, declared_here) {
                    Origin::Reached => &mut reached,
                    Origin::Declared => &mut known,
                    Origin::Outside => &mut outside,
                };
                first.get_or_insert(use_site);
                if reached.is_some() && known.is_some() && outside.is_some() {
                    break;
                }
            }
            for (use_site, into) in [
                (reached, &mut held.reached),
                (known, &mut held.declared),
                (outside, &mut held.outside),
            ] {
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
        // Only a name a project file of the same family declares proves a
        // loaded project: a package name stays in its file when the package is
        // not installed, however long the server has had.
        Ok(by_language
            .into_iter()
            .filter(|(_, uses)| !uses.reached.is_empty() || !uses.declared.is_empty())
            .map(|(language, uses)| {
                let mut probes = uses.reached;
                probes.extend(uses.declared);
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
                    .map_err(NotReady::gate(probes, GateAsked::uses))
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
        .map_err(NotReady::gate(
            std::slice::from_ref(probe),
            GateAsked::own_name,
        ))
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
            let at = root.join(path);
            if let Some(parent) = at.parent() {
                std::fs::create_dir_all(parent).expect("folders");
            }
            std::fs::write(at, src).expect("write");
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

    /// Which tier of the gate a use is asked in: first where the import that
    /// binds its name reaches, by its module name, a file of the same language
    /// family that declares it; next where such a file declares the name but
    /// the import cannot be traced to it (a path alias, a bare package or
    /// module name, a Rust path from a module or another crate, a path to a
    /// file that may re-export it); never as a project name where a scheme
    /// module or Rust's standard library binds it, or only a file of another
    /// language family declares it.
    #[test]
    fn a_use_is_asked_by_how_surely_its_import_reaches_a_declaring_file() {
        /// What the row checks, the language, the file and its text, the
        /// names project files declare beside their files, and the tier.
        type Row<'a> = (
            &'a str,
            &'a str,
            &'a str,
            &'a str,
            &'a [(&'a str, &'a str)],
            Origin,
        );
        let cases: &[Row] = &[
            (
                "a named import from node:",
                "javascript",
                "run.mjs",
                "import { spawn } from \"node:child_process\";\n\nexport function run() {\n  return spawn(\"ls\");\n}\n",
                &[("spawn", "src/lib.rs"), ("spawn", "spawner.mjs")],
                Origin::Outside,
            ),
            (
                "a renamed import from node:",
                "javascript",
                "run.mjs",
                "import { spawn as s } from \"node:child_process\";\n\nexport function run() {\n  return s(\"ls\");\n}\n",
                &[("spawn", "src/lib.rs"), ("spawn", "spawner.mjs")],
                Origin::Outside,
            ),
            (
                "a default import from node:",
                "javascript",
                "run.mjs",
                "import path from \"node:path\";\n\nexport function base() {\n  return path.basename(\"a\");\n}\n",
                &[("path", "src/path.ts")],
                Origin::Outside,
            ),
            (
                "a named import from the project file that declares it",
                "javascript",
                "run.mjs",
                "import { spawn } from \"./spawner.mjs\";\n\nexport function run() {\n  return spawn(\"ls\");\n}\n",
                &[("spawn", "src/lib.rs"), ("spawn", "spawner.mjs")],
                Origin::Reached,
            ),
            (
                "a Rust fn beside a JavaScript import of the same name",
                "javascript",
                "run.mjs",
                "import { spawn } from \"child_process\";\n\nexport function run() {\n  return spawn(\"ls\");\n}\n",
                &[("spawn", "src/lib.rs")],
                Origin::Outside,
            ),
            (
                "a bare runtime module beside a script file declaring the name",
                "javascript",
                "run.mjs",
                "import { spawn } from \"child_process\";\n\nexport function run() {\n  return spawn(\"ls\");\n}\n",
                &[("spawn", "src/lib.rs"), ("spawn", "spawner.mjs")],
                Origin::Outside,
            ),
            (
                "a bare path import beside a project join",
                "typescript",
                "run.ts",
                "import { join } from \"path\";\n\nexport const p = join(\"a\", \"b\");\n",
                &[("join", "src/join.ts")],
                Origin::Outside,
            ),
            (
                "a runtime module's subpath beside a project name",
                "typescript",
                "run.ts",
                "import { readFile } from \"fs/promises\";\n\nexport const t = readFile(\"a\");\n",
                &[("readFile", "src/files.ts")],
                Origin::Outside,
            ),
            (
                "a made-up subpath of a runtime module (util/format) beside a project name",
                "typescript",
                "run.ts",
                "import { f } from \"util/format\";\n\nexport const t = f(\"a\");\n",
                &[("f", "src/f.ts")],
                Origin::Declared,
            ),
            (
                "a made-up subpath of a runtime module (events/bus) beside a project name",
                "typescript",
                "run.ts",
                "import { f } from \"events/bus\";\n\nexport const t = f(\"a\");\n",
                &[("f", "src/f.ts")],
                Origin::Declared,
            ),
            (
                "a made-up subpath of a runtime module (crypto/hash) beside a project name",
                "typescript",
                "run.ts",
                "import { f } from \"crypto/hash\";\n\nexport const t = f(\"a\");\n",
                &[("f", "src/f.ts")],
                Origin::Declared,
            ),
            (
                "a real Node subpath (stream/web) beside a project name",
                "typescript",
                "run.ts",
                "import { ReadableStream } from \"stream/web\";\n\nexport const t = new ReadableStream();\n",
                &[("ReadableStream", "src/streams.ts")],
                Origin::Outside,
            ),
            (
                "a bare package that is no runtime module beside a project name",
                "typescript",
                "run.ts",
                "import { useState } from \"react\";\n\nexport const s = useState(1);\n",
                &[("useState", "src/hooks.ts")],
                Origin::Declared,
            ),
            (
                "a relative import up a folder to the file that declares it",
                "javascript",
                "web/run.mjs",
                "import { twice } from \"../lib/helpers\";\n\nexport const four = twice(2);\n",
                &[("twice", "lib/helpers.ts")],
                Origin::Reached,
            ),
            (
                "a relative import of a file that may re-export it",
                "javascript",
                "run.mjs",
                "import { twice } from \"./other\";\n\nexport const four = twice(2);\n",
                &[("twice", "lib/helpers.ts")],
                Origin::Declared,
            ),
            (
                "a .js specifier of the TypeScript file that declares it",
                "typescript",
                "run.ts",
                "import { twice } from \"./lib/helpers.js\";\n\nexport const four = twice(2);\n",
                &[("twice", "lib/helpers.ts")],
                Origin::Reached,
            ),
            (
                "a folder import of the index file that declares it",
                "typescript",
                "run.ts",
                "import { twice } from \"./lib\";\n\nexport const four = twice(2);\n",
                &[("twice", "lib/index.ts")],
                Origin::Reached,
            ),
            (
                "a dotted file name",
                "typescript",
                "run.ts",
                "import { find } from \"./user.service\";\n\nexport const u = find();\n",
                &[("find", "user.service.ts")],
                Origin::Reached,
            ),
            (
                "a dotted specifier is not a shorter file's name",
                "typescript",
                "run.ts",
                "import { find } from \"./user.service\";\n\nexport const u = find();\n",
                &[("find", "user.ts")],
                Origin::Declared,
            ),
            (
                "a declaration file",
                "typescript",
                "run.ts",
                "import { Shape } from \"./types\";\n\nexport const s = Shape();\n",
                &[("Shape", "types.d.ts")],
                Origin::Reached,
            ),
            (
                "a bare fs import beside a project file of the same name",
                "typescript",
                "run.ts",
                "import { readFileSync } from \"fs\";\n\nexport const text = readFileSync(\"a\");\n",
                &[("readFileSync", "src/fs.ts")],
                Origin::Outside,
            ),
            (
                "a bare package name no project file declares a name of",
                "typescript",
                "run.ts",
                "import { useState } from \"react\";\n\nexport const s = useState(1);\n",
                &[("Counter", "src/counter.ts")],
                Origin::Outside,
            ),
            (
                "a workspace package name",
                "typescript",
                "run.ts",
                "import { Button } from \"@me/ui\";\n\nexport const b = Button();\n",
                &[("Button", "packages/ui/src/button.ts")],
                Origin::Declared,
            ),
            (
                "a path alias",
                "typescript",
                "run.ts",
                "import { graph } from \"@/lib/graph\";\n\nexport const g = graph();\n",
                &[("graph", "src/lib/graph.ts")],
                Origin::Declared,
            ),
            (
                "a crate path to the module that declares it",
                "rust",
                "src/run.rs",
                "use crate::lsp::calls::fold;\n\npub fn f() {\n    fold();\n}\n",
                &[("fold", "src/lsp/calls.rs")],
                Origin::Reached,
            ),
            (
                "a grouped crate path to the module that declares it",
                "rust",
                "src/run.rs",
                "use crate::{lsp::calls::fold, other::thing};\n\npub fn f() {\n    fold();\n}\n",
                &[("fold", "src/lsp/calls.rs")],
                Origin::Reached,
            ),
            (
                "a renamed grouped crate path",
                "rust",
                "src/run.rs",
                "use crate::lsp::{calls::fold as f, ready};\n\npub fn g() {\n    f();\n}\n",
                &[("fold", "src/lsp/calls.rs")],
                Origin::Reached,
            ),
            (
                "a crate path to a module that may re-export it",
                "rust",
                "src/run.rs",
                "use crate::lsp::ready::fold;\n\npub fn f() {\n    fold();\n}\n",
                &[("fold", "src/lsp/calls.rs")],
                Origin::Declared,
            ),
            (
                "a group from a module the file declares",
                "rust",
                "src/lib.rs",
                "mod shapes;\n\nuse shapes::{Square, area_sum};\n\npub fn f() -> f64 {\n    area_sum(&[1.0])\n}\n",
                &[("area_sum", "src/shapes.rs")],
                Origin::Reached,
            ),
            (
                "a path from a module the file declares, in its own folder",
                "rust",
                "src/lib.rs",
                "mod shapes;\n\nuse shapes::area_sum;\n\npub fn f() -> f64 {\n    area_sum(&[1.0])\n}\n",
                &[("area_sum", "src/shapes/mod.rs")],
                Origin::Reached,
            ),
            (
                "a path from a module a non-root file declares",
                "rust",
                "src/geo.rs",
                "mod shapes;\n\nuse shapes::area_sum;\n\npub fn f() -> f64 {\n    area_sum(&[1.0])\n}\n",
                &[("area_sum", "src/geo/shapes.rs")],
                Origin::Reached,
            ),
            (
                "a module an integration test root declares",
                "rust",
                "tests/a.rs",
                "mod helpers;\n\nuse helpers::assist;\n\n#[test]\nfn t() {\n    assist();\n}\n",
                &[("assist", "tests/helpers.rs"), ("run", "src/lib.rs")],
                Origin::Reached,
            ),
            (
                "a module a binary root under src/bin declares",
                "rust",
                "src/bin/tool.rs",
                "mod cli;\n\nuse cli::run;\n\nfn main() {\n    run();\n}\n",
                &[("run", "src/bin/cli.rs")],
                Origin::Reached,
            ),
            (
                "a module an example root declares",
                "rust",
                "examples/demo.rs",
                "mod setup;\n\nuse setup::start;\n\nfn main() {\n    start();\n}\n",
                &[("start", "examples/setup.rs"), ("run", "src/main.rs")],
                Origin::Reached,
            ),
            (
                "a module a bench root declares",
                "rust",
                "benches/speed.rs",
                "mod setup;\n\nuse setup::start;\n\nfn main() {\n    start();\n}\n",
                &[("start", "benches/setup.rs"), ("run", "src/lib.rs")],
                Origin::Reached,
            ),
            (
                "a module a build script declares",
                "rust",
                "build.rs",
                "mod generate;\n\nuse generate::emit;\n\nfn main() {\n    emit();\n}\n",
                &[("emit", "generate.rs"), ("run", "src/lib.rs")],
                Origin::Reached,
            ),
            (
                "a tests module inside src is no crate root",
                "rust",
                "src/tests/a.rs",
                "mod helpers;\n\nuse helpers::assist;\n\npub fn t() {\n    assist();\n}\n",
                &[("assist", "src/tests/helpers.rs"), ("run", "src/lib.rs")],
                Origin::Declared,
            ),
            (
                "a build.rs module inside src is no crate root",
                "rust",
                "src/build.rs",
                "mod generate;\n\nuse generate::emit;\n\npub fn t() {\n    emit();\n}\n",
                &[("emit", "src/generate.rs"), ("run", "src/lib.rs")],
                Origin::Declared,
            ),
            (
                "the same path with no module declared: another crate",
                "rust",
                "src/lib.rs",
                "use shapes::area_sum;\n\npub fn f() -> f64 {\n    area_sum(&[1.0])\n}\n",
                &[("area_sum", "src/shapes.rs")],
                Origin::Declared,
            ),
            (
                "another workspace crate",
                "rust",
                "crates/a/src/lib.rs",
                "use hylla_model::Node;\n\npub fn f() -> Node {\n    Node()\n}\n",
                &[("Node", "crates/hylla-model/src/lib.rs")],
                Origin::Declared,
            ),
            (
                "a std import beside a project fn of the same name",
                "rust",
                "src/run.rs",
                "use std::mem::take;\n\npub fn g(v: &mut Vec<u32>) -> Vec<u32> {\n    take(v)\n}\n",
                &[("take", "src/lib.rs")],
                Origin::Outside,
            ),
            (
                "a Rust use beside a JavaScript declaration of the same name",
                "rust",
                "src/run.rs",
                "use crate::helpers::spawn;\n\npub fn f() {\n    spawn();\n}\n",
                &[("spawn", "src/helpers.mjs")],
                Origin::Outside,
            ),
            (
                "a relative Python import of the module that declares it",
                "python",
                "pkg/run.py",
                "from .helpers import twice\n\n\ndef run():\n    return twice(2)\n",
                &[("twice", "pkg/helpers.py")],
                Origin::Reached,
            ),
            (
                "a Python import of a module no project file is",
                "python",
                "pkg/run.py",
                "from os import path\n\n\ndef run():\n    return path.join(\"a\")\n",
                &[("path", "src/path.py")],
                Origin::Declared,
            ),
        ];
        let mut wrong = Vec::new();
        for (name, language, path, src, declared, want) in cases {
            let (_dir, documents, facts) = world(&[(*path, *src)]);
            let got = first_origin(&facts, declared);
            if got != *want {
                wrong.push(format!("{name}: {got:?}, want {want:?}"));
            }
            // Either of the first two tiers chooses the import gate.
            let gates = plan_imports(language, &facts, &documents, declared);
            let gated = matches!(gates.by_language.get(*language), Some(Gate::Imported(_)));
            if gated != (*want != Origin::Outside) {
                wrong.push(format!("{name}: import gate {gated}, want tier {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The tier of the first use of an imported name in the one file of
    /// `facts`, with `declared` as the names project files declare, each
    /// beside its file.
    fn first_origin(facts: &[FileFacts], declared: &[(&str, &str)]) -> Origin {
        let mut by_name: HashMap<&str, HashSet<&Utf8Path>> = HashMap::new();
        for (name, path) in declared {
            by_name.entry(name).or_default().insert(Utf8Path::new(path));
        }
        let file = &facts[0];
        let files = project_files(facts, &by_name);
        let families = by_family(&by_name);
        let none = HashMap::new();
        let declared_here = families
            .get(family(file.linkage.lang.name()))
            .unwrap_or(&none);
        let use_site = file
            .scopes
            .as_ref()
            .and_then(|scopes| {
                scopes
                    .occurrences
                    .iter()
                    .find(|o| o.resolution == Resolution::ImportedName)
            })
            .expect("a use of an imported name");
        origin(use_site, file, &bindings(file, &files), declared_here)
    }

    /// A scope whose imports cannot be traced to the files that declare their
    /// names (a path alias, a workspace package) is still gated at those uses,
    /// planned whole: the own-name gate opens on a server with no ready signal
    /// while the project still loads. A scope whose imported names no project
    /// file declares gets the own-name gate.
    #[tokio::test]
    async fn a_scope_of_untraceable_project_imports_gets_the_import_gate() {
        const GRAPH: &str = "export function graph(): number {\n  return 1;\n}\n";
        const BUTTON: &str = "export function Button(): number {\n  return 1;\n}\n";
        let alias = "import { graph } from \"@/lib/graph\";\n\nexport function App(): number {\n  return graph();\n}\n";
        let package = "import { Button } from \"@me/ui\";\n\nexport function App(): number {\n  return Button();\n}\n";
        let nothing = "import { useState } from \"react\";\n\nexport function App(): number {\n  const [n] = useState(1);\n  return n;\n}\n";
        /// What the row checks, its files, and the text the first probe asks
        /// at: `None` for the own-name gate.
        type Row<'a> = (&'a str, &'a [(&'a str, &'a str)], Option<&'a str>);
        let rows: [Row; 3] = [
            (
                "an alias-only scope",
                &[("src/app.tsx", alias), ("src/lib/graph.tsx", GRAPH)],
                Some("graph()"),
            ),
            (
                "a workspace-package-only scope",
                &[
                    ("apps/web/src/app.tsx", package),
                    ("packages/ui/src/button.tsx", BUTTON),
                ],
                Some("Button()"),
            ),
            (
                "a scope with nothing traced",
                &[("src/app.tsx", nothing)],
                None,
            ),
        ];
        let mut wrong = Vec::new();
        for (name, files, want) in rows {
            let gates = plan_files(files, "tsx", &[]).await;
            let text = |probe: &Probe| {
                let (_, src) = files
                    .iter()
                    .find(|(path, _)| probe.path == *path)
                    .expect("a probed file");
                at(probe, src).to_owned()
            };
            match (gates.by_language.get("tsx"), want) {
                (Some(Gate::Imported(probes)), Some(want))
                    if text(&probes[0]).starts_with(want) => {}
                (Some(Gate::OwnName(_)), None) => {}
                (got, _) => wrong.push(format!("{name}: {got:?}, want {want:?}")),
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A gate that never opened names each place it asked at with the name
    /// written there, a raw identifier whole, positions one-based as an editor
    /// shows them.
    #[test]
    fn a_probed_place_is_named_by_the_name_written_there() {
        let raw = "pub fn r#type() {}\n";
        let (_dir, documents, _facts) = world(&[("counter.ts", COUNTER), ("kw.rs", raw)]);
        let cases = [
            (
                "a use of an imported name",
                "counter.ts",
                5,
                9,
                "`twice` at counter.ts:6:10",
            ),
            (
                "a place where no name starts",
                "counter.ts",
                2,
                0,
                "counter.ts:3:1",
            ),
            ("a raw identifier", "kw.rs", 0, 7, "`r#type` at kw.rs:1:8"),
        ];
        for (name, path, line, character, want) in cases {
            let document = documents.get(Utf8Path::new(path)).expect("document");
            let probed = Probed::of(&Probe {
                path: Utf8PathBuf::from(path),
                document,
                line,
                character,
            });
            assert_eq!(probed.to_string(), want, "{name}");
        }
    }

    /// A specifier is a Node built-in only by a built-in's exact name or one
    /// of Node's own subpaths: a made-up subpath of a built-in is a package.
    #[test]
    fn a_node_builtin_is_an_exact_name_or_a_real_subpath() {
        let cases = [
            ("fs", true),
            ("path", true),
            ("fs/promises", true),
            ("path/posix", true),
            ("path/win32", true),
            ("stream/promises", true),
            ("stream/web", true),
            ("stream/consumers", true),
            ("timers/promises", true),
            ("util/types", true),
            ("dns/promises", true),
            ("readline/promises", true),
            ("assert/strict", true),
            ("util/format", false),
            ("events/bus", false),
            ("crypto/hash", false),
            ("fs/promises/x", false),
            ("react", false),
            ("", false),
        ];
        for (specifier, builtin) in cases {
            assert_eq!(names_a_node_builtin(specifier), builtin, "{specifier:?}");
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

    /// Plans every gate of `files`, all of `language`'s session, under the
    /// shipped unit rules, with the kinds in `containers` declared
    /// `container` instead, from nodes the real builder makes.
    async fn plan_files(files: &[(&str, &str)], language: &str, containers: &[&str]) -> ReadyGates {
        use hylla_model::{ArtifactRef, Scope, Snapshot, UnitClass, UnitRules};
        let (_dir, documents, facts) = world(files);
        let artifact = ArtifactRef::new("github.com/me/ready", "main").expect("artifact");
        let store = crate::pipeline::StorageNodeLookup::holding(
            &Scope::Artifact(artifact.clone()),
            Vec::new(),
        )
        .await;
        let mut nodes = Vec::new();
        let mut name_starts: HashMap<NodeId, u64> = HashMap::new();
        for (path, src) in files {
            let parsed = FileParser::new()
                .parse_bytes(Utf8Path::new(path), src.as_bytes())
                .expect("parse");
            let built = crate::builder::CodeBuilder::new(&store)
                .build_file(
                    &artifact,
                    Snapshot::committed(1).expect("snapshot"),
                    &parsed,
                )
                .await
                .expect("build");
            name_starts.extend(built.name_starts.iter().cloned());
            nodes.extend(built.nodes);
        }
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
        ReadyGates::plan(
            &[SessionScope::language_wide(language)],
            &facts,
            &nodes,
            &name_starts,
            &documents,
            &units,
        )
        .expect("plan")
    }

    /// Plans every gate of the one file `path` of `language` as
    /// [`plan_files`] does, expecting the own-name gate.
    async fn plan_one(
        path: &str,
        language: &str,
        src: &str,
        containers: &[&str],
    ) -> (ReadyGates, Probe) {
        let gates = plan_files(&[(path, src)], language, containers).await;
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

    /// Once the first tier holds the bound, later files change nothing, so
    /// the plan does not read them: here the last file is gone from disk, and
    /// reading it would fail the plan.
    #[test]
    fn planning_stops_once_the_first_tier_is_full() {
        let reaching =
            "use crate::lib::take;\n\npub fn g(v: &mut Vec<u32>) -> Vec<u32> {\n    take(v)\n}\n";
        let runtime =
            "use std::mem::swap;\n\npub fn g(a: &mut u32, b: &mut u32) {\n    swap(a, b)\n}\n";
        let mut files: Vec<(String, &str)> = (0..READY_CANDIDATES)
            .map(|i| (format!("f{i:02}.rs"), reaching))
            .collect();
        files.push(("z.rs".to_owned(), runtime));
        let borrowed: Vec<(&str, &str)> = files.iter().map(|(p, s)| (p.as_str(), *s)).collect();
        let (dir, documents, facts) = world(&borrowed);
        std::fs::remove_file(dir.path().join("z.rs")).expect("remove z.rs");
        let gates = plan_imports("rust", &facts, &documents, &[("take", "lib.rs")]);
        let probes = candidates(&gates, "rust");
        assert_eq!(probes.len(), READY_CANDIDATES);
        assert!(probes.iter().all(|p| p.path != "z.rs"), "{probes:?}");
    }
}
