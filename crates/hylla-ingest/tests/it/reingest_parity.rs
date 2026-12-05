//! The parity test: an ingest again with the filter gives the graph an ingest
//! again without it gives, edge for edge.
//!
//! Two worlds ingest the same first commit, so both hold the same prior graph
//! and the same ids. Both then ingest the same later commits: world A as a
//! host would, world B with every language-server pass in full
//! ([`IngestPipeline::with_every_pass_in_full`]). After each one, every open
//! edge of the two graphs is compared by every stored field but its window,
//! the fields the unchanged-file check compares, and every node by its core.
//! An ingest again in a fresh world would not do: it mints a new id for a
//! renamed declaration, where an ingest again keeps the first one.
//!
//! The second commit holds one case per way a filter could miss an edge. The
//! project-file case changes `Cargo.toml` alone in a third commit: a changed
//! project file makes every pass ask about every file, which would hide what
//! the filter does to the other cases. Each case's files sit under a folder of
//! its own and are named in [`CASES`]; each case first shows its own edge in
//! world B, so a case that builds nothing fails by name and the comparison
//! never passes on two empty sets. A case whose edge is new also shows that
//! world B lacked it before its commit.
//!
//! The fixture is Rust on the real rust-analyzer: Rust has every pass. The
//! test needs `rust-analyzer` and `cargo` on the path. Both worlds lease the
//! server from one pool that keeps it warm, as a host does: world B asks the
//! server world A has just loaded at the same commit, so each commit starts at
//! most one server, and only when the pool would restart it for a host too.
//! The server loads no standard library ([`lean_rust_analyzer`]).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::LspSessionPool;
use hylla_ingest::ask_again::FilteredPass;
use hylla_ingest::lsp::implements::LSP_IMPLEMENTS_PROVENANCE;
use hylla_ingest::pipeline::IngestPipeline;
use hylla_ingest::testing;
use hylla_ingest::testing::git_repo::GitRepo;
use hylla_model::{
    ArtifactRef, ConfidenceTier, ContainsSpan, Edge, EdgeFamily, EdgeQuery, IMPLEMENTS_VERB, Node,
    NodeId, NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage_sqlite::SqliteStorage;
use tempfile::TempDir;

/// The comparator: a pure helper over two edge lists.
mod parity {
    use std::collections::BTreeMap;
    use std::fmt;

    use hylla_model::Edge;

    /// One edge by every stored field but its window.
    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
    pub struct EdgeFacts {
        from: String,
        to: String,
        family: &'static str,
        kind: String,
        scope: String,
        provenance: String,
        confidence: u32,
        tier: String,
        veracity: Option<u32>,
        span: Option<(u32, u64, u64)>,
    }

    impl EdgeFacts {
        pub fn of(edge: &Edge) -> Self {
            Self {
                from: edge.from.as_str().to_owned(),
                to: edge.to.as_str().to_owned(),
                family: edge.edge_family.as_str(),
                kind: edge.relation_kind.as_deref().unwrap_or("").to_owned(),
                scope: format!("{:?}", edge.scope),
                provenance: edge.algo_provenance.to_string(),
                // Bits, so two values compare exactly as the store keeps them.
                confidence: edge.confidence.to_bits(),
                tier: format!("{:?}", edge.confidence_tier),
                veracity: edge.veracity.map(f32::to_bits),
                span: edge.span.map(|s| (s.ordinal, s.start, s.end)),
            }
        }

        pub fn source_id(&self) -> &str {
            &self.from
        }

        pub fn to_id(&self) -> &str {
            &self.to
        }
    }

    impl fmt::Display for EdgeFacts {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(
                f,
                "{} -[{} {}]-> {} (provenance {}, confidence {}, tier {}, veracity {:?}, span {:?}, scope {})",
                self.from,
                self.family,
                self.kind,
                self.to,
                self.provenance,
                f32::from_bits(self.confidence),
                self.tier,
                self.veracity.map(f32::from_bits),
                self.span,
                self.scope,
            )
        }
    }

    /// The edges only one of two graphs holds. An edge held twice on one side
    /// and once on the other is named once.
    #[derive(Debug, Default, PartialEq, Eq)]
    pub struct EdgeDiff {
        pub only_in_a: Vec<EdgeFacts>,
        pub only_in_b: Vec<EdgeFacts>,
    }

    impl EdgeDiff {
        pub fn is_empty(&self) -> bool {
            self.only_in_a.is_empty() && self.only_in_b.is_empty()
        }
    }

    impl fmt::Display for EdgeDiff {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            writeln!(
                f,
                "{} edges only in world A (with the filter):",
                self.only_in_a.len()
            )?;
            for edge in &self.only_in_a {
                writeln!(f, "  {edge}")?;
            }
            writeln!(
                f,
                "{} edges only in world B (every pass in full):",
                self.only_in_b.len()
            )?;
            for edge in &self.only_in_b {
                writeln!(f, "  {edge}")?;
            }
            Ok(())
        }
    }

    /// Every edge `a` and `b` do not share, compared by every stored field but
    /// the window.
    pub fn diff_edges(a: &[Edge], b: &[Edge]) -> EdgeDiff {
        let mut counts: BTreeMap<EdgeFacts, (usize, usize)> = BTreeMap::new();
        for edge in a {
            counts.entry(EdgeFacts::of(edge)).or_default().0 += 1;
        }
        for edge in b {
            counts.entry(EdgeFacts::of(edge)).or_default().1 += 1;
        }
        let mut diff = EdgeDiff::default();
        for (facts, (in_a, in_b)) in counts {
            for _ in in_b..in_a {
                diff.only_in_a.push(facts.clone());
            }
            for _ in in_a..in_b {
                diff.only_in_b.push(facts.clone());
            }
        }
        diff
    }
}

use parity::{EdgeFacts, diff_edges};

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/me/parity", "main").expect("artifact")
}

fn id(name: &str) -> NodeId {
    NodeIdBuilder::new(&artifact()).segment(name).build()
}

fn edge(from: &str, to: &str, family: EdgeFamily, kind: Option<&str>) -> Edge {
    Edge {
        from: id(from),
        to: id(to),
        edge_family: family,
        relation_kind: kind.map(Into::into),
        scope: Scope::Artifact(artifact()),
        algo_provenance: "lsp.call_hierarchy@0.1.0".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(Snapshot::committed(1).expect("snapshot")),
        span: None,
    }
}

fn contains(from: &str, to: &str, start: u64) -> Edge {
    Edge {
        span: Some(ContainsSpan {
            ordinal: 0,
            start,
            end: start + 10,
        }),
        ..edge(from, to, EdgeFamily::Contains, None)
    }
}

#[test]
fn parity_comparator_names_a_dropped_edge() {
    let structure = contains("src/a.rs", "src/a.rs/f", 0);
    let call = edge(
        "src/a.rs/f",
        "src/b.rs/g",
        EdgeFamily::DependsOn,
        Some("calls"),
    );

    let diff = diff_edges(
        std::slice::from_ref(&structure),
        &[structure.clone(), call.clone()],
    );

    assert_eq!(diff.only_in_a, Vec::new());
    assert_eq!(diff.only_in_b, vec![EdgeFacts::of(&call)]);
    let named = &diff.only_in_b[0];
    assert_eq!(
        (named.source_id(), named.to_id()),
        (call.from.as_str(), call.to.as_str())
    );
    let report = diff.to_string();
    assert!(
        report.contains(call.from.as_str()) && report.contains(call.to.as_str()),
        "{report}"
    );
}

#[test]
fn parity_comparator_ignores_only_the_window() {
    let first = contains("src/a.rs", "src/a.rs/f", 0);
    let mut later = first.clone();
    later.version = SnapshotWindow {
        snapshot_start: Snapshot::committed(2).expect("snapshot"),
        snapshot_end: Some(Snapshot::committed(3).expect("snapshot")),
    };
    assert!(
        diff_edges(std::slice::from_ref(&first), &[later]).is_empty(),
        "another window alone is the same edge"
    );

    let moved = contains("src/a.rs", "src/a.rs/f", 4);
    let diff = diff_edges(std::slice::from_ref(&first), std::slice::from_ref(&moved));
    assert_eq!(
        (diff.only_in_a, diff.only_in_b),
        (vec![EdgeFacts::of(&first)], vec![EdgeFacts::of(&moved)]),
        "another span is another edge"
    );

    let mut doubted = first.clone();
    doubted.confidence = 0.5;
    let diff = diff_edges(std::slice::from_ref(&first), &[doubted.clone()]);
    assert_eq!(
        (diff.only_in_a, diff.only_in_b),
        (vec![EdgeFacts::of(&first)], vec![EdgeFacts::of(&doubted)]),
        "another confidence is another edge"
    );
}

/// The fixture's commits, in the order both worlds ingest them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Commit {
    First,
    Second,
    Third,
}

impl Commit {
    /// The snapshot band this commit is ingested at.
    fn band(self) -> i64 {
        match self {
            Self::First => 1,
            Self::Second => 2,
            Self::Third => 3,
        }
    }
}

/// One file of the fixture: its bytes before its case's commit and from that
/// commit on, `None` where the commit does not hold it.
struct FixtureFile {
    path: &'static str,
    before: Option<&'static str>,
    after: Option<&'static str>,
}

/// A file every commit holds unchanged.
const fn same(path: &'static str, text: &'static str) -> FixtureFile {
    FixtureFile {
        path,
        before: Some(text),
        after: Some(text),
    }
}

/// A file its case's commit changes, adds (`before: None`) or deletes
/// (`after: None`).
const fn changed(
    path: &'static str,
    before: Option<&'static str>,
    after: Option<&'static str>,
) -> FixtureFile {
    FixtureFile {
        path,
        before,
        after,
    }
}

/// The pass that writes a case's edge.
#[derive(Clone, Copy)]
enum Pass {
    Filtered(FilteredPass),
    Implements,
}

impl Pass {
    fn relation_kind(self) -> &'static str {
        match self {
            Self::Filtered(pass) => pass.relation_kind(),
            Self::Implements => IMPLEMENTS_VERB,
        }
    }

    fn provenance(self) -> &'static str {
        match self {
            Self::Filtered(pass) => pass.provenance(),
            Self::Implements => LSP_IMPLEMENTS_PROVENANCE,
        }
    }
}

/// The edge a case must build in world B: from a node in `from_file` to a
/// node in `to_file`, named `to_name` when given.
struct CaseEdge {
    pass: Pass,
    from_file: &'static str,
    to_file: &'static str,
    to_name: Option<&'static str>,
}

/// One way a filter could miss an edge.
struct Case {
    name: &'static str,
    /// The commit that changes this case's files.
    at: Commit,
    /// Whether the edge is new at `at`, so world B must lack it before. A
    /// rename or a move may keep the first id, so its edge can stay the same.
    absent_before: bool,
    files: &'static [FixtureFile],
    edge: CaseEdge,
}

const CALLS: Pass = Pass::Filtered(FilteredPass::Calls);
const IMPORTS: Pass = Pass::Filtered(FilteredPass::Imports);
const RE_EXPORTS: Pass = Pass::Filtered(FilteredPass::ReExports);
const DECLARED_BODIES: Pass = Pass::Filtered(FilteredPass::DeclaredBodies);

/// The crate root, which no case changes; the manifest belongs to the
/// `project_file` case.
const ROOT_FILES: &[FixtureFile] = &[same(
    "src/lib.rs",
    "pub mod call_gap;\npub mod call_override;\npub mod calls_rename;\npub mod declared_body;\n\
     pub mod default_method;\npub mod deleted_file;\npub mod import_gap;\npub mod imports_move;\n\
     pub mod new_impl;\npub mod project_file;\npub mod re_export_move;\n",
)];

const CASES: &[Case] = &[
    // A callee renamed in a changed file; its caller's file is unchanged and
    // still reaches it through the old name.
    Case {
        name: "calls_rename",
        at: Commit::Second,
        absent_before: false,
        files: &[
            same(
                "src/calls_rename/mod.rs",
                "pub mod callee;\npub mod caller;\n",
            ),
            changed(
                "src/calls_rename/callee.rs",
                Some("pub fn original() -> i32 {\n    1\n}\n"),
                Some("pub use self::renamed as original;\n\npub fn renamed() -> i32 {\n    1\n}\n"),
            ),
            same(
                "src/calls_rename/caller.rs",
                "pub fn call_original() -> i32 {\n    super::callee::original()\n}\n",
            ),
        ],
        edge: CaseEdge {
            pass: CALLS,
            from_file: "src/calls_rename/caller.rs",
            to_file: "src/calls_rename/callee.rs",
            to_name: Some("renamed"),
        },
    },
    // A function moves from one file to another; the file that imports it is
    // unchanged and reaches it through its folder's glob re-exports.
    Case {
        name: "imports_move",
        at: Commit::Second,
        absent_before: false,
        files: &[
            same(
                "src/imports_move/mod.rs",
                "mod first_home;\nmod second_home;\npub mod importer;\npub use first_home::*;\n\
                 pub use second_home::*;\n",
            ),
            changed(
                "src/imports_move/first_home.rs",
                Some("pub fn moved() -> i32 {\n    2\n}\n\npub fn stays() -> i32 {\n    3\n}\n"),
                Some("pub fn stays() -> i32 {\n    3\n}\n"),
            ),
            changed(
                "src/imports_move/second_home.rs",
                Some("pub fn settled() -> i32 {\n    4\n}\n"),
                Some("pub fn settled() -> i32 {\n    4\n}\n\npub fn moved() -> i32 {\n    2\n}\n"),
            ),
            same(
                "src/imports_move/importer.rs",
                "use super::moved;\n\npub fn use_moved() -> i32 {\n    moved()\n}\n",
            ),
        ],
        edge: CaseEdge {
            pass: IMPORTS,
            from_file: "src/imports_move/importer.rs",
            to_file: "src/imports_move/second_home.rs",
            to_name: Some("moved"),
        },
    },
    // A re-exported name whose definition moves to another file; the
    // re-exporting file is unchanged.
    Case {
        name: "re_export_move",
        at: Commit::Second,
        absent_before: false,
        files: &[
            same(
                "src/re_export_move/mod.rs",
                "mod origin;\nmod destination;\npub mod facade;\npub use origin::*;\n\
                 pub use destination::*;\n",
            ),
            changed(
                "src/re_export_move/origin.rs",
                Some("pub fn thing() -> i32 {\n    5\n}\n\npub fn anchor() -> i32 {\n    6\n}\n"),
                Some("pub fn anchor() -> i32 {\n    6\n}\n"),
            ),
            changed(
                "src/re_export_move/destination.rs",
                Some("pub fn other() -> i32 {\n    7\n}\n"),
                Some("pub fn other() -> i32 {\n    7\n}\n\npub fn thing() -> i32 {\n    5\n}\n"),
            ),
            same("src/re_export_move/facade.rs", "pub use super::thing;\n"),
        ],
        edge: CaseEdge {
            pass: RE_EXPORTS,
            from_file: "src/re_export_move/facade.rs",
            to_file: "src/re_export_move/destination.rs",
            to_name: Some("thing"),
        },
    },
    // A `mod x;` in an unchanged file whose body file changes.
    Case {
        name: "declared_body",
        at: Commit::Second,
        absent_before: false,
        files: &[
            same("src/declared_body/mod.rs", "pub mod body;\n"),
            changed(
                "src/declared_body/body.rs",
                Some("pub fn first() -> i32 {\n    8\n}\n"),
                Some("pub fn first() -> i32 {\n    8\n}\n\npub fn second() -> i32 {\n    9\n}\n"),
            ),
        ],
        edge: CaseEdge {
            pass: DECLARED_BODIES,
            from_file: "src/declared_body/mod.rs",
            to_file: "src/declared_body/body.rs",
            to_name: None,
        },
    },
    // A new `impl` in a changed file for a trait in an unchanged file.
    Case {
        name: "new_impl",
        at: Commit::Second,
        absent_before: true,
        files: &[
            same("src/new_impl/mod.rs", "pub mod shape;\npub mod square;\n"),
            same(
                "src/new_impl/shape.rs",
                "pub trait Shape {\n    fn area(&self) -> f64;\n}\n",
            ),
            changed(
                "src/new_impl/square.rs",
                Some("pub struct Square(pub f64);\n"),
                Some(
                    "pub struct Square(pub f64);\n\nimpl super::shape::Shape for Square {\n    \
                     fn area(&self) -> f64 {\n        self.0 * self.0\n    }\n}\n",
                ),
            ),
        ],
        edge: CaseEdge {
            pass: Pass::Implements,
            from_file: "src/new_impl/square.rs",
            to_file: "src/new_impl/shape.rs",
            to_name: Some("Shape"),
        },
    },
    // A file others called is deleted; the unchanged caller now reaches a
    // function of the same name in a new file.
    Case {
        name: "deleted_file",
        at: Commit::Second,
        absent_before: false,
        files: &[
            changed(
                "src/deleted_file/mod.rs",
                Some("mod gone;\npub mod caller;\npub use gone::*;\n"),
                Some("mod replacement;\npub mod caller;\npub use replacement::*;\n"),
            ),
            changed(
                "src/deleted_file/gone.rs",
                Some("pub fn helper() -> i32 {\n    10\n}\n"),
                None,
            ),
            changed(
                "src/deleted_file/replacement.rs",
                None,
                Some("pub fn helper() -> i32 {\n    20\n}\n"),
            ),
            same(
                "src/deleted_file/caller.rs",
                "pub fn call_helper() -> i32 {\n    super::helper()\n}\n",
            ),
        ],
        edge: CaseEdge {
            pass: CALLS,
            from_file: "src/deleted_file/caller.rs",
            to_file: "src/deleted_file/replacement.rs",
            to_name: Some("helper"),
        },
    },
    // An unchanged file imports a name no file defines yet; a changed file
    // now defines it.
    Case {
        name: "import_gap",
        at: Commit::Second,
        absent_before: true,
        files: &[
            same(
                "src/import_gap/mod.rs",
                "pub mod provider;\npub mod user;\n",
            ),
            changed(
                "src/import_gap/provider.rs",
                Some("pub fn present() -> i32 {\n    12\n}\n"),
                Some(
                    "pub fn present() -> i32 {\n    12\n}\n\npub fn later_item() -> i32 {\n    13\n}\n",
                ),
            ),
            same(
                "src/import_gap/user.rs",
                "use super::provider::later_item;\n\npub fn use_later() -> i32 {\n    later_item()\n}\n",
            ),
        ],
        edge: CaseEdge {
            pass: IMPORTS,
            from_file: "src/import_gap/user.rs",
            to_file: "src/import_gap/provider.rs",
            to_name: Some("later_item"),
        },
    },
    // An unchanged file calls a name that resolves only once a changed file
    // defines it.
    Case {
        name: "call_gap",
        at: Commit::Second,
        absent_before: true,
        files: &[
            same("src/call_gap/mod.rs", "pub mod provider;\npub mod user;\n"),
            changed(
                "src/call_gap/provider.rs",
                Some("pub fn present() -> i32 {\n    14\n}\n"),
                Some(
                    "pub fn present() -> i32 {\n    14\n}\n\npub fn later_fn() -> i32 {\n    15\n}\n",
                ),
            ),
            same(
                "src/call_gap/user.rs",
                "pub fn call_later() -> i32 {\n    super::provider::later_fn()\n}\n",
            ),
        ],
        edge: CaseEdge {
            pass: CALLS,
            from_file: "src/call_gap/user.rs",
            to_file: "src/call_gap/provider.rs",
            to_name: Some("later_fn"),
        },
    },
    // An unchanged file's method call resolves to the trait's default method;
    // a changed file adds an override, which the call now resolves to.
    Case {
        name: "call_override",
        at: Commit::Second,
        absent_before: true,
        files: &[
            same(
                "src/call_override/mod.rs",
                "pub mod caller;\npub mod cat;\npub mod speak;\n",
            ),
            same(
                "src/call_override/speak.rs",
                "pub trait Speak {\n    fn speak(&self) -> i32 {\n        0\n    }\n}\n",
            ),
            changed(
                "src/call_override/cat.rs",
                Some("pub struct Cat;\n\nimpl super::speak::Speak for Cat {}\n"),
                Some(
                    "pub struct Cat;\n\nimpl super::speak::Speak for Cat {\n    \
                     fn speak(&self) -> i32 {\n        9\n    }\n}\n",
                ),
            ),
            same(
                "src/call_override/caller.rs",
                "use super::speak::Speak;\n\npub fn ask_cat() -> i32 {\n    \
                 super::cat::Cat.speak()\n}\n",
            ),
        ],
        edge: CaseEdge {
            pass: CALLS,
            from_file: "src/call_override/caller.rs",
            to_file: "src/call_override/cat.rs",
            to_name: Some("speak"),
        },
    },
    // A new `impl` in a changed file that relies on the trait's default
    // method; an unchanged file calls that method on the type. No edge joins
    // the caller to the changed file before, and no gap is stored: only the
    // impl's `<Type as Trait>` name can pull the caller in.
    Case {
        name: "default_method",
        at: Commit::Second,
        absent_before: true,
        files: &[
            same(
                "src/default_method/mod.rs",
                "pub mod caller;\npub mod dog;\npub mod greet;\n",
            ),
            same(
                "src/default_method/greet.rs",
                "pub trait Greet {\n    fn hello(&self) -> i32 {\n        1\n    }\n}\n",
            ),
            changed(
                "src/default_method/dog.rs",
                Some("pub struct Dog;\n"),
                Some("pub struct Dog;\n\nimpl super::greet::Greet for Dog {}\n"),
            ),
            same(
                "src/default_method/caller.rs",
                "use super::greet::Greet;\n\npub fn greet_dog() -> i32 {\n    \
                 super::dog::Dog.hello()\n}\n",
            ),
        ],
        edge: CaseEdge {
            pass: CALLS,
            from_file: "src/default_method/caller.rs",
            to_file: "src/default_method/greet.rs",
            to_name: Some("hello"),
        },
    },
    // Only the project file changes, in a commit of its own: it adds a path
    // dependency, so a call in an unchanged file resolves into the
    // workspace's other crate.
    Case {
        name: "project_file",
        at: Commit::Third,
        absent_before: true,
        files: &[
            changed(
                "Cargo.toml",
                Some(
                    "[package]\nname = \"parity\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
                     [workspace]\nmembers = [\"helper\"]\n",
                ),
                Some(
                    "[package]\nname = \"parity\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
                     [workspace]\nmembers = [\"helper\"]\n\n[dependencies]\n\
                     helper = { path = \"helper\" }\n",
                ),
            ),
            same(
                "helper/Cargo.toml",
                "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            same("helper/src/lib.rs", "pub fn lent() -> i32 {\n    11\n}\n"),
            same(
                "src/project_file/mod.rs",
                "pub fn borrow_lent() -> i32 {\n    helper::lent()\n}\n",
            ),
        ],
        edge: CaseEdge {
            pass: CALLS,
            from_file: "src/project_file/mod.rs",
            to_file: "helper/src/lib.rs",
            to_name: Some("lent"),
        },
    },
];

/// Every file `commit` holds, with its bytes.
fn commit_files(commit: Commit) -> Vec<(&'static str, &'static [u8])> {
    let root = ROOT_FILES.iter().map(|file| (Commit::First, file));
    let cases = CASES
        .iter()
        .flat_map(|case| case.files.iter().map(move |file| (case.at, file)));
    root.chain(cases)
        .filter_map(|(at, file)| {
            let text = if commit >= at {
                file.after
            } else {
                file.before
            };
            text.map(|text| (file.path, text.as_bytes()))
        })
        .collect()
}

/// Commits `commit`'s files on `main` and checks them out clean: a file an
/// earlier commit held and this one does not leaves the work tree, as a
/// checkout would remove it, since ingest refuses a dirty tree.
fn commit_and_check_out(repo: &GitRepo, root: &camino::Utf8Path, commit: Commit) {
    let files = commit_files(commit);
    repo.commit("main", None, &files);
    for earlier in [Commit::First, Commit::Second, Commit::Third] {
        for (path, _) in commit_files(earlier) {
            let gone = !files.iter().any(|(kept, _)| *kept == path);
            if gone && root.join(path).exists() {
                std::fs::remove_file(root.join(path)).expect("remove a file the commit dropped");
            }
        }
    }
    repo.checkout("main", &files);
}

/// One store and one pipeline over it, kept across every commit.
struct World {
    name: &'static str,
    storage: SqliteStorage,
    pipeline: IngestPipeline<SqliteStorage, PdfiumDocLoader, FsBlobStore>,
    _blobs: TempDir,
}

impl World {
    async fn new(
        name: &'static str,
        every_pass_in_full: bool,
        servers: &Arc<LspSessionPool>,
        workspace: &TempDir,
    ) -> Self {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(testing::dimension())
            .expect("configure embedding dimension before schema");
        storage.ensure_schema().await.expect("ensure_schema");
        let blobs = TempDir::new().expect("blob tempdir");
        let language_servers = lean_rust_analyzer()
            .in_workspace_root(utf8(workspace))
            .with_session_bounds(hylla_ingest::SessionBounds {
                initialize_timeout: Duration::from_secs(60),
                call_timeout: Duration::from_secs(10),
                rename_deadline: Duration::from_secs(10),
                rename_retry: Duration::from_millis(50),
                query_deadline: Duration::from_secs(10),
                query_retry: Duration::from_millis(50),
                ready_deadline: Duration::from_secs(120),
                ready_retry: Duration::from_millis(50),
                shutdown_timeout: Duration::from_secs(2),
                exit_deadline: Duration::from_secs(2),
                exit_poll: Duration::from_millis(20),
                ..Default::default()
            })
            // Warm, as a host keeps them: one server between ingests.
            .with_session_pool_policy(hylla_ingest::SessionPoolPolicy {
                idle_timeout: Duration::from_secs(600),
                max_idle: 1,
                query_parallelism: std::num::NonZeroUsize::MIN,
                query_in_flight: std::num::NonZeroUsize::new(4).expect("nonzero"),
            });
        let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(
            storage.clone(),
            None,
            FsBlobStore::new(utf8(&blobs)),
        )
        .with_content_embedding(testing::content_embedding_runtime())
        .with_embedding_units(testing::shipped_embedding_units())
        .with_language_servers(language_servers)
        .with_session_pool(Arc::clone(servers));
        let pipeline = if every_pass_in_full {
            pipeline.with_every_pass_in_full()
        } else {
            pipeline
        };
        Self {
            name,
            storage,
            pipeline,
            _blobs: blobs,
        }
    }

    async fn ingest(&self, root: &camino::Utf8Path, commit: Commit) {
        self.pipeline
            .ingest(
                root,
                artifact(),
                Snapshot::committed(commit.band()).expect("snapshot"),
            )
            .await
            .unwrap_or_else(|e| panic!("world {}, ingest of {commit:?}: {e}", self.name));
    }

    /// Every open node and edge of the artifact.
    async fn graph(&self) -> Graph {
        let scope = Scope::Artifact(artifact());
        let nodes: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("open nodes");
        let edges: Vec<Edge> = self
            .storage
            .edges(EdgeQuery {
                scope: Some(scope),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("open edges");
        Graph {
            nodes: nodes
                .into_iter()
                .map(|node| (node.core.id.clone(), node))
                .collect(),
            edges,
        }
    }
}

/// The shipped rust-analyzer declaration, loading no standard library, build
/// scripts or proc macros: the fixture uses none of them, and loading them is
/// most of what a cold server costs. Every pass and the readiness signal stay
/// as shipped.
fn lean_rust_analyzer() -> hylla_ingest::LanguageServers {
    let shipped = testing::rust_analyzer();
    let mut candidates = shipped
        .candidates("rust")
        .expect("rust ships a server")
        .to_vec();
    for candidate in &mut candidates {
        let options = candidate
            .initialization_options
            .get_or_insert_with(|| serde_json::json!({}));
        options["cargo"]["sysroot"] = serde_json::Value::Null;
        options["cargo"]["buildScripts"]["enable"] = serde_json::Value::Bool(false);
        options["procMacro"]["enable"] = serde_json::Value::Bool(false);
    }
    hylla_ingest::LanguageServers::new([("rust".to_owned(), candidates)])
        .with_root_markers([("rust".to_owned(), shipped.root_markers("rust").to_vec())])
        .with_language_requirements(testing::serverless_requirements())
}

fn utf8(dir: &TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir")
}

struct Graph {
    nodes: HashMap<NodeId, Node>,
    edges: Vec<Edge>,
}

impl Graph {
    fn node_ids(&self) -> BTreeSet<&NodeId> {
        self.nodes.keys().collect()
    }

    /// Whether `id` is a node in the root-relative `file`: by its locator, or
    /// by its id when it has none.
    fn in_file(&self, id: &NodeId, file: &str) -> bool {
        match self
            .nodes
            .get(id)
            .and_then(|node| node.core.locator.as_ref())
        {
            Some(locator) => locator.file_path.as_str() == file,
            None => {
                let file_id = NodeIdBuilder::new(&artifact()).segment(file).build();
                id == &file_id || id.as_str().starts_with(&format!("{}/", file_id.as_str()))
            }
        }
    }

    fn named(&self, id: &NodeId, name: &str) -> bool {
        self.nodes
            .get(id)
            .is_some_and(|node| node.core.name.as_str() == name)
    }

    /// Every edge the pass of `case` wrote, by its family, kind and
    /// provenance.
    fn of_pass(&self, case: &Case) -> Vec<&Edge> {
        let pass = case.edge.pass;
        self.edges
            .iter()
            .filter(|e| {
                e.edge_family == EdgeFamily::DependsOn
                    && e.relation_kind.as_deref() == Some(pass.relation_kind())
                    && e.algo_provenance.as_str() == pass.provenance()
            })
            .collect()
    }

    /// Whether this graph holds the case's edge.
    fn holds(&self, case: &Case) -> bool {
        let want = &case.edge;
        self.of_pass(case).iter().any(|e| {
            self.in_file(&e.from, want.from_file)
                && self.in_file(&e.to, want.to_file)
                && want.to_name.is_none_or(|name| self.named(&e.to, name))
        })
    }

    /// The case's wanted edge and the pass's edges, for a failure message.
    fn describe(&self, case: &Case) -> String {
        let want = &case.edge;
        let kind = want.pass.relation_kind();
        let listed: Vec<String> = self
            .of_pass(case)
            .iter()
            .map(|e| format!("  {} -> {}", e.from, e.to))
            .collect();
        format!(
            "a `{kind}` edge from {} to {}{}; the graph's `{kind}` edges:\n{}",
            want.from_file,
            want.to_file,
            want.to_name
                .map(|name| format!(" `{name}`"))
                .unwrap_or_default(),
            listed.join("\n")
        )
    }

    /// Whether any edge joins a node in `x` and a node in `y`, either way.
    fn joins(&self, x: &str, y: &str) -> bool {
        self.edges.iter().any(|e| {
            (self.in_file(&e.from, x) && self.in_file(&e.to, y))
                || (self.in_file(&e.from, y) && self.in_file(&e.to, x))
        })
    }
}

/// The node ids only one world holds.
fn id_difference(a: &Graph, b: &Graph) -> String {
    let (a, b) = (a.node_ids(), b.node_ids());
    let only = |x: &BTreeSet<&NodeId>, y: &BTreeSet<&NodeId>| -> Vec<String> {
        x.difference(y).map(|id| id.to_string()).collect()
    };
    format!(
        "only in world A: {:#?}\nonly in world B: {:#?}",
        only(&a, &b),
        only(&b, &a)
    )
}

/// The nodes both worlds hold whose cores differ, with both cores. A core
/// holds what a pass writes onto a node, such as its external calls.
fn core_difference(a: &Graph, b: &Graph) -> Vec<String> {
    let mut differ: Vec<String> = a
        .nodes
        .iter()
        .filter_map(|(id, node)| {
            let other = b.nodes.get(id)?;
            (node.core != other.core).then(|| {
                format!(
                    "{id}\n  world A: {:#?}\n  world B: {:#?}",
                    node.core, other.core
                )
            })
        })
        .collect();
    differ.sort();
    differ
}

/// Fails unless world B lacks each new edge of the cases `next` changes, so
/// the edge is the change's work, not a leftover.
fn assert_new_edges_absent(b: &Graph, next: Commit) {
    for case in CASES.iter().filter(|c| c.at == next && c.absent_before) {
        assert!(
            !b.holds(case),
            "case {}: world B already holds, before {next:?}, {}",
            case.name,
            b.describe(case)
        );
    }
}

/// After an ingest again: both worlds hold the same nodes, world B holds
/// every case's edge up to `commit`, and the two edge sets are equal.
fn assert_parity(a: &Graph, b: &Graph, commit: Commit) {
    assert!(
        a.node_ids() == b.node_ids(),
        "after {commit:?}, the worlds hold different node ids\n{}",
        id_difference(a, b)
    );
    let cores = core_difference(a, b);
    assert!(
        cores.is_empty(),
        "after {commit:?}, {} nodes differ between the worlds:\n{}",
        cores.len(),
        cores.join("\n")
    );
    for case in CASES.iter().filter(|c| c.at <= commit) {
        assert!(
            b.holds(case),
            "case {}: after {commit:?}, world B lacks {}",
            case.name,
            b.describe(case)
        );
    }
    let diff = diff_edges(&a.edges, &b.edges);
    assert!(
        diff.is_empty(),
        "after {commit:?}, an ingest again with the filter differs from one with every pass \
         in full:\n{diff}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn reingest_with_the_filter_matches_one_without() {
    let repo_dir = TempDir::new().expect("repo tempdir");
    let repo = GitRepo::init(repo_dir.path());
    let root = utf8(&repo_dir);
    let workspace = TempDir::new().expect("workspace tempdir");
    let servers = LspSessionPool::new();
    let filtered = World::new("A", false, &servers, &workspace).await;
    let full = World::new("B", true, &servers, &workspace).await;
    assert!(
        !filtered.pipeline.runs_every_pass_in_full() && full.pipeline.runs_every_pass_in_full(),
        "world B alone runs every pass in full"
    );

    // The first ingest has no prior graph, so no filter runs: any difference
    // here breaks the test's premise.
    commit_and_check_out(&repo, &root, Commit::First);
    filtered.ingest(&root, Commit::First).await;
    full.ingest(&root, Commit::First).await;
    let (a, b) = (filtered.graph().await, full.graph().await);
    assert!(
        !b.nodes.is_empty(),
        "broken precondition: the first commit gave world B no nodes, so the later ingests \
         would have no prior graph"
    );
    assert!(
        a.node_ids() == b.node_ids(),
        "broken precondition, not a parity miss: the first commit gave the worlds different \
         node ids\n{}",
        id_difference(&a, &b)
    );
    let first = diff_edges(&a.edges, &b.edges);
    assert!(
        first.is_empty(),
        "broken precondition, not a parity miss: the first commit gave the worlds different \
         edges\n{first}"
    );
    assert_new_edges_absent(&b, Commit::Second);
    assert!(
        !b.joins("src/default_method/caller.rs", "src/default_method/dog.rs"),
        "case default_method: world B already joins caller.rs and dog.rs before the impl"
    );

    commit_and_check_out(&repo, &root, Commit::Second);
    filtered.ingest(&root, Commit::Second).await;
    full.ingest(&root, Commit::Second).await;
    let (a, b) = (filtered.graph().await, full.graph().await);
    assert_parity(&a, &b, Commit::Second);
    assert_new_edges_absent(&b, Commit::Third);

    commit_and_check_out(&repo, &root, Commit::Third);
    filtered.ingest(&root, Commit::Third).await;
    full.ingest(&root, Commit::Third).await;
    let (a, b) = (filtered.graph().await, full.graph().await);
    assert_parity(&a, &b, Commit::Third);
}
