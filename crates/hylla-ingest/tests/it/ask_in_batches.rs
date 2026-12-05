//! The batched passes (declared bodies, implements, imports, re-exports) send
//! several requests to one server session at once, and still write every edge
//! they write asking one question at a time.
//!
//! Our batching runs on the scripted server, whose replies to the pass's own
//! asks are held back and written a declared group at a time: each group's
//! asks were then outstanding together on every machine, and the server's log
//! shows which asks went out, in what order, and where each chunk ended. One
//! real rust-analyzer ingest proves that a real server answers every pass's
//! batches; it needs `rust-analyzer` and `cargo` on the path.

use crate::common;

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;

use camino::Utf8PathBuf;
use hylla_ingest::LanguageServers;
use hylla_ingest::lsp::bodies::{DECLARED_BODY_VERB, LSP_DECLARED_BODY_PROVENANCE};
use hylla_ingest::lsp::implements::LSP_IMPLEMENTS_PROVENANCE;
use hylla_ingest::lsp::imports::LSP_IMPORTS_PROVENANCE;
use hylla_ingest::lsp::re_exports::LSP_RE_EXPORTS_PROVENANCE;
use hylla_ingest::testing;
use hylla_model::RE_EXPORTS_VERB;
use tempfile::TempDir;

const NAMES: usize = 8;

type Files = Vec<(&'static str, String)>;
type Edges = BTreeSet<(String, String)>;

fn pairs(pairs: impl IntoIterator<Item = (String, String)>) -> Edges {
    pairs.into_iter().collect()
}

/// A crate root declaring eight modules by name alone, each in its own file.
fn bodies_fixture() -> Files {
    const PATHS: [&str; NAMES] = [
        "src/m0.rs",
        "src/m1.rs",
        "src/m2.rs",
        "src/m3.rs",
        "src/m4.rs",
        "src/m5.rs",
        "src/m6.rs",
        "src/m7.rs",
    ];
    let lib: String = (0..NAMES).map(|n| format!("pub mod m{n};\n")).collect();
    PATHS
        .iter()
        .enumerate()
        .map(|(n, path)| {
            (
                *path,
                format!("pub fn value_{n}() -> i32 {{\n    {n}\n}}\n"),
            )
        })
        .chain([("src/lib.rs", lib)])
        .collect()
}

/// A trait with eight implementing structs, and one type with three inherent
/// impls.
fn implements_fixture() -> Files {
    let mut lib = "pub trait Shape {}\n".to_owned();
    for n in 0..NAMES {
        lib.push_str(&format!("\npub struct S{n};\n\nimpl Shape for S{n} {{}}\n"));
    }
    lib.push_str("\npub struct Many;\n\nimpl Many {}\n\nimpl Many {}\n\nimpl Many {}\n");
    vec![("src/lib.rs", lib)]
}

/// [`implements_fixture`] with `Many` also deriving `Clone` and
/// implementing `Shape`: what rust-analyzer answers there is the real-server
/// test's, as the scripted server names no impl block's header.
fn mixed_implements_fixture() -> String {
    let lib = implements_fixture().remove(0).1;
    let lib = lib.replacen(
        "\npub struct Many;\n",
        "\n#[derive(Clone)]\npub struct Many;\n",
        1,
    );
    assert!(
        lib.contains("#[derive(Clone)]"),
        "the fixture declares Many"
    );
    format!("{lib}\nimpl Shape for Many {{}}\n")
}

/// Eight functions, all imported by one other module and called there, one
/// call a line.
fn imports_fixture() -> Files {
    let names: Vec<String> = (0..NAMES).map(|n| format!("t{n}")).collect();
    let user = format!(
        "use crate::a::{{{}}};\n\npub fn user() -> i32 {{\n    t0()\n{}}}\n",
        names.join(", "),
        names[1..]
            .iter()
            .map(|name| format!("        + {name}()\n"))
            .collect::<String>()
    );
    vec![
        ("src/lib.rs", "pub mod a;\npub mod b;\n".to_owned()),
        ("src/a.rs", functions()),
        ("src/b.rs", user),
    ]
}

/// A root re-exporting eight functions of one module: four through one list
/// and four through a statement each.
fn re_exports_fixture() -> Files {
    let mut lib = "mod a;\npub use a::{t0, t1, t2, t3};\n".to_owned();
    for n in 4..NAMES {
        lib.push_str(&format!("pub use a::t{n};\n"));
    }
    vec![("src/a.rs", functions()), ("src/lib.rs", lib)]
}

/// `pub fn t0` to `pub fn t7`.
fn functions() -> String {
    (0..NAMES)
        .map(|n| format!("pub fn t{n}() -> i32 {{\n    {n}\n}}\n"))
        .collect()
}

/// `(S0, Shape)` to `(S7, Shape)`. An inherent impl of `Many` is implemented
/// by nothing, so `Many` has no edge.
fn implements_edges() -> Edges {
    pairs((0..NAMES).map(|n| (format!("S{n}"), "Shape".to_owned())))
}

/// Every `implements` edge the pass wrote, as (from, to) node names, with how
/// many edges each pair names: nodes can share a name, so only a count tells
/// two edges from one.
async fn implements_counts(ingest: &common::Traced) -> BTreeMap<(String, String), usize> {
    let mut counts = BTreeMap::new();
    for edge in ingest.pass_edges(LSP_IMPLEMENTS_PROVENANCE).await {
        if edge.verb.as_deref() == Some("implements") {
            *counts.entry((edge.from, edge.to)).or_default() += 1;
        }
    }
    counts
}

/// [`implements_edges`], counted: one edge from each `S`.
fn implements_edge_counts() -> BTreeMap<(String, String), usize> {
    implements_edges()
        .into_iter()
        .map(|pair| (pair, 1))
        .collect()
}

/// The scripted server's implementation table for [`implements_fixture`].
/// The scripted server names an implementor at its declaration's name, never
/// at an impl block's header as rust-analyzer does, so it answers `Many`'s
/// inherent impls nothing; the real-server test holds what rust-analyzer
/// answers for them.
fn implementations() -> [String; 2] {
    let pairs: Vec<(String, String)> = (0..NAMES)
        .map(|n| ("Shape".to_owned(), format!("S{n}")))
        .collect();
    let pairs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    testing::implementations(&pairs)
}

/// One batched pass on the scripted server.
struct Case {
    name: &'static str,
    phase: &'static str,
    provenance: &'static str,
    verb: &'static str,
    files: Files,
    /// What the server answers beyond reading the project.
    answers: [String; 2],
    window: NonZeroUsize,
    /// The method of the pass's own asks, and text on each line they ask at.
    /// A gate's probe asked at such a line would fill a group early, so the
    /// probes of this fixture are asked elsewhere, or by another method.
    method: &'static str,
    at: &'static str,
    /// The asks, as `PATH:LINE:CHARACTER`, in the order sent, and the size of
    /// each chunk of them: the server holds each chunk's replies until the
    /// whole chunk is outstanding.
    asks: Vec<&'static str>,
    chunks: Vec<usize>,
    /// How many asks of the first chunk the hold cannot take: each goes out
    /// first and is answered at once, so it may be traced as answered before
    /// the rest of its chunk is traced as sent.
    unheld: usize,
    edges: Edges,
}

fn cases() -> Vec<Case> {
    let four = common::WINDOW;
    vec![
        Case {
            name: "bodies-in-flight",
            phase: "lsp.declared_bodies",
            provenance: LSP_DECLARED_BODY_PROVENANCE,
            verb: DECLARED_BODY_VERB,
            files: bodies_fixture(),
            // Read the project, as a loaded server does: `mod NAME;` names its file.
            answers: testing::resolves(&[]),
            window: four,
            method: "textDocument/definition",
            at: "pub mod m",
            asks: vec![
                "src/lib.rs:0:8",
                "src/lib.rs:1:8",
                "src/lib.rs:2:8",
                "src/lib.rs:3:8",
                "src/lib.rs:4:8",
                "src/lib.rs:5:8",
                "src/lib.rs:6:8",
                "src/lib.rs:7:8",
            ],
            chunks: vec![4, 4],
            unheld: 0,
            edges: pairs((0..NAMES).map(|n| (format!("m{n}"), format!("value_{n}")))),
        },
        Case {
            name: "implements-in-flight",
            phase: "lsp.implements",
            provenance: LSP_IMPLEMENTS_PROVENANCE,
            verb: "implements",
            files: implements_fixture(),
            answers: implementations(),
            // The fixture's four declarations make two chunks of two.
            window: NonZeroUsize::new(2).expect("nonzero"),
            method: "textDocument/implementation",
            at: "",
            asks: vec![
                "src/lib.rs:0:10",
                "src/lib.rs:36:5",
                "src/lib.rs:38:5",
                "src/lib.rs:40:5",
            ],
            chunks: vec![2, 2],
            unheld: 0,
            edges: implements_edges(),
        },
        Case {
            name: "imports-in-flight",
            phase: "lsp.imports",
            provenance: LSP_IMPORTS_PROVENANCE,
            verb: "imports",
            files: imports_fixture(),
            answers: testing::resolves(&[]),
            window: four,
            method: "textDocument/definition",
            // Every pass's gate probes at the first use, `t0()`, so only the
            // rest are held: three of the first chunk, then the second whole.
            at: "+ t",
            asks: vec![
                "src/b.rs:4:10",
                "src/b.rs:5:10",
                "src/b.rs:6:10",
                "src/b.rs:7:10",
                "src/b.rs:8:10",
                "src/b.rs:9:10",
                "src/b.rs:10:10",
            ],
            chunks: vec![3, 4],
            unheld: 1,
            edges: pairs(
                (0..NAMES)
                    .map(|n| ("user".to_owned(), format!("t{n}")))
                    .chain([("src/b.rs".to_owned(), "src/a.rs".to_owned())]),
            ),
        },
        Case {
            name: "re-exports-in-flight",
            phase: "lsp.re_exports",
            provenance: LSP_RE_EXPORTS_PROVENANCE,
            verb: RE_EXPORTS_VERB,
            files: re_exports_fixture(),
            answers: testing::resolves(&[]),
            window: four,
            method: "textDocument/definition",
            at: "pub use a::",
            asks: vec![
                "src/lib.rs:1:12",
                "src/lib.rs:1:16",
                "src/lib.rs:1:20",
                "src/lib.rs:1:24",
                "src/lib.rs:2:11",
                "src/lib.rs:3:11",
                "src/lib.rs:4:11",
                "src/lib.rs:5:11",
            ],
            chunks: vec![4, 4],
            unheld: 0,
            edges: pairs((0..NAMES).map(|n| ("src/lib.rs".to_owned(), format!("t{n}")))),
        },
    ]
}

/// The scripted server answering as `answers` and `extra` declare, logging
/// every message it reads to `log`.
fn scripted(answers: &[String], extra: &[String], log: &camino::Utf8Path) -> LanguageServers {
    testing::scripted_server_as("rust", &[answers, extra, &testing::request_log(log)])
}

fn log_path(dir: &TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().join("requests.jsonl")).expect("a UTF-8 temp dir")
}

/// The `method` requests the server read at a line of `files` holding `at`,
/// as `PATH:LINE:CHARACTER`, in the order read, and each release of held
/// replies as `released N`.
fn asked(log: &camino::Utf8Path, files: &[(&str, String)], method: &str, at: &str) -> Vec<String> {
    let log = std::fs::read_to_string(log).expect("the server's log");
    let mut asked = Vec::new();
    for line in log.lines() {
        let entry: serde_json::Value = serde_json::from_str(line).expect("one JSON line");
        if let Some(ids) = entry["released"].as_array() {
            asked.push(format!("released {}", ids.len()));
            continue;
        }
        if entry["method"] != method {
            continue;
        }
        // The fixture's files all sit under `src/`.
        let uri = entry["uri"].as_str().expect("a document");
        let path = format!("src/{}", uri.rsplit_once("/src/").expect("under src").1);
        let line = entry["position"]["line"].as_u64().expect("a line");
        let character = entry["position"]["character"]
            .as_u64()
            .expect("a character");
        let text = files
            .iter()
            .find(|(file, _)| *file == path)
            .and_then(|(_, text)| text.lines().nth(usize::try_from(line).ok()?))
            .unwrap_or_default();
        if text.contains(at) {
            asked.push(format!("{path}:{line}:{character}"));
        }
    }
    asked
}

/// What [`asked`] reads when `asks` go out a chunk of `chunks` at a time,
/// each chunk's replies held until it is whole.
fn in_chunks(asks: &[&str], chunks: &[usize]) -> Vec<String> {
    let mut want = Vec::new();
    let mut rest = asks;
    for &chunk in chunks {
        let (now, later) = rest.split_at(chunk);
        want.extend(now.iter().map(|ask| (*ask).to_owned()));
        want.push(format!("released {chunk}"));
        rest = later;
    }
    want.extend(rest.iter().map(|ask| (*ask).to_owned()));
    want
}

/// Each pass keeps exactly its window of asks outstanding, a chunk at a
/// time, in plan order, and writes exactly the edges it writes asking one at
/// a time.
#[tokio::test(flavor = "multi_thread")]
async fn each_batched_pass_keeps_its_window_in_flight_a_chunk_at_a_time() {
    for case in cases() {
        let Case { name, phase, .. } = case;
        let dir = TempDir::new().expect("log dir");
        let log = log_path(&dir);
        let held = scripted(
            &case.answers,
            &testing::hold(case.method, case.at, &case.chunks),
            &log,
        );
        let ingest = common::ingest_traced(name, &case.files, &held, case.window).await;

        assert_eq!(
            asked(&log, &case.files, case.method, case.at),
            in_chunks(&case.asks, &case.chunks),
            "{name}: the asks, in plan order, a chunk at a time"
        );
        let most = common::most_outstanding_by_session(&ingest.trace, phase);
        let full = case.window.get();
        assert!(
            matches!(most.values().copied().collect::<Vec<_>>()[..], [n] if (full - case.unheld..=full).contains(&n)),
            "{name}: one session, its window full but for {} unheld, and never more: {most:?}",
            case.unheld
        );
        assert_eq!(
            ingest.edges(case.provenance, case.verb).await,
            case.edges,
            "{name}: the edges"
        );
        let serial_dir = TempDir::new().expect("log dir");
        let serial = scripted(&case.answers, &[], &log_path(&serial_dir));
        ingest
            .assert_same_edges_as_one_at_a_time(name, &case.files, &serial, case.provenance, phase)
            .await;
    }
}

/// Three traits that one struct implements: the scripted server names the
/// struct as the site of each. `Gate`, the first struct, is where each
/// pass's readiness gate asks, so no gate asks at `Square`.
fn shared_site_fixture() -> Files {
    let traits = ["Shape", "Named", "Drawn"];
    let mut lib = "pub struct Gate;\n".to_owned();
    for t in traits {
        lib.push_str(&format!("pub trait {t} {{}}\n"));
    }
    lib.push_str("\npub struct Square;\n\n");
    for t in traits {
        lib.push_str(&format!("impl {t} for Square {{}}\n"));
    }
    vec![("src/lib.rs", lib)]
}

/// The implements pass follows a site that several of its queries name once,
/// across chunks: `Square`'s, named by each of the three traits it
/// implements, two in the first chunk and one in the second.
#[tokio::test(flavor = "multi_thread")]
async fn a_site_several_implements_queries_name_is_followed_once() {
    let files = shared_site_fixture();
    let dir = TempDir::new().expect("log dir");
    let log = log_path(&dir);
    let traits = ["Shape", "Named", "Drawn"];
    let table: Vec<(&str, &str)> = traits.iter().map(|t| (*t, "Square")).collect();
    let servers = scripted(&testing::implementations(&table), &[], &log);
    let ingest = common::ingest_traced(
        "implements-shared-site",
        &files,
        &servers,
        NonZeroUsize::new(2).expect("nonzero"),
    )
    .await;
    assert_eq!(
        implements_counts(&ingest).await,
        traits
            .iter()
            .map(|t| (("Square".to_owned(), (*t).to_owned()), 1))
            .collect::<BTreeMap<_, _>>()
    );
    let followed = asked(&log, &files, "textDocument/definition", "pub struct Square");
    assert_eq!(followed, ["src/lib.rs:5:11"], "Square's site, asked once");
}

/// What a refused ask does to its pass.
enum Refused {
    /// The pass must resolve every ask: the ingest fails naming the first
    /// refused ask in plan order (one-based `PATH:LINE:CHARACTER`), and
    /// publishes nothing.
    Fails(&'static str),
    /// A refusal is the server's word that the name leads nowhere: the pass
    /// writes every other edge, all but this one.
    Skips((&'static str, &'static str)),
}

/// A refused ask in the first chunk: a pass that must resolve every ask
/// stops there and sends no later chunk; the imports pass reads the refusal
/// as no answer and asks the rest.
#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_in_the_first_chunk_ends_the_pass_or_only_its_own_edge() {
    // The case, text on the lines whose asks are refused, how many of the
    // case's asks the server then reads, and what the refusal does.
    let refusals = [
        (
            "bodies-in-flight",
            "pub mod m1;",
            4,
            Refused::Fails("src/lib.rs:2:9"),
        ),
        (
            "implements-in-flight",
            "impl Many",
            2,
            Refused::Fails("src/lib.rs:37:6"),
        ),
        (
            "imports-in-flight",
            "+ t3()",
            7,
            Refused::Skips(("user", "t3")),
        ),
        (
            "re-exports-in-flight",
            "pub use a::{",
            4,
            Refused::Fails("src/lib.rs:2:13"),
        ),
    ];
    let mut cases = cases();
    for (name, refused, sent, outcome) in refusals {
        let at = cases
            .iter()
            .position(|case| case.name == name)
            .expect("a case");
        let case = cases.swap_remove(at);
        let dir = TempDir::new().expect("log dir");
        let log = log_path(&dir);
        let mut extra = testing::refuse(case.method, refused, "ordinary query failure").to_vec();
        // Only the first chunk is held: an ask of a later chunk is answered
        // at once, so one sent after the refusal would show in the log.
        extra.extend(testing::hold(case.method, case.at, &case.chunks[..1]));
        let servers = scripted(&case.answers, &extra, &log);
        let ingest = common::try_ingest_traced(name, &case.files, &servers, case.window).await;

        assert_eq!(
            asked(&log, &case.files, case.method, case.at),
            in_chunks(&case.asks[..sent], &case.chunks[..1]),
            "{name}: the asks the server read"
        );
        match (outcome, ingest) {
            (Refused::Fails(position), Err(error)) => {
                let named = format!(
                    "asked `{}` at {position} and the server, which had said it was ready, \
                     refused: ordinary query failure",
                    case.method
                );
                assert!(error.contains(&named), "{name}: {error}");
                assert!(error.contains("nothing was published"), "{name}: {error}");
            }
            (Refused::Skips((from, to)), Ok(ingest)) => {
                let mut want = case.edges.clone();
                assert!(want.remove(&(from.to_owned(), to.to_owned())), "{name}");
                assert_eq!(
                    ingest.edges(case.provenance, case.verb).await,
                    want,
                    "{name}"
                );
            }
            (Refused::Fails(_), Ok(_)) => panic!("{name}: the ingest went on past a refusal"),
            (Refused::Skips(_), Err(error)) => panic!("{name}: {error}"),
        }
    }
}

/// One rust-analyzer ingest of a crate holding every batched pass's fixture:
/// a real server answers each pass's requests, several at once on one
/// session, and each pass writes its edges.
#[tokio::test(flavor = "multi_thread")]
async fn a_real_rust_analyzer_answers_every_batched_pass_several_at_a_time() {
    let mut files: Files = Vec::new();
    let mut lib: String = (0..NAMES).map(|n| format!("pub mod m{n};\n")).collect();
    lib.push_str("pub use m0::{t0, t1, t2, t3};\n");
    for n in 4..NAMES {
        lib.push_str(&format!("pub use m0::t{n};\n"));
    }
    files.push(("src/lib.rs", lib));
    files.push(("src/m0.rs", functions()));
    let names: Vec<String> = (0..NAMES).map(|n| format!("t{n}")).collect();
    let calls: Vec<String> = names.iter().map(|n| format!("{n}()")).collect();
    files.push((
        "src/m1.rs",
        format!(
            "use crate::m0::{{{}}};\n\npub fn user() -> i32 {{\n    {}\n}}\n",
            names.join(", "),
            calls.join(" + ")
        ),
    ));
    files.push(("src/m2.rs", mixed_implements_fixture()));
    const VALUES: [&str; 5] = [
        "src/m3.rs",
        "src/m4.rs",
        "src/m5.rs",
        "src/m6.rs",
        "src/m7.rs",
    ];
    for (n, path) in (3..).zip(VALUES) {
        files.push((path, format!("pub fn value_{n}() -> i32 {{\n    {n}\n}}\n")));
    }
    let ingest = common::ingest_traced(
        "batched-passes-real",
        &files,
        &testing::rust_analyzer(),
        common::WINDOW,
    )
    .await;

    let bodies = ingest
        .edges(LSP_DECLARED_BODY_PROVENANCE, DECLARED_BODY_VERB)
        .await;
    assert_eq!(
        bodies
            .iter()
            .map(|(from, _)| from.clone())
            .collect::<BTreeSet<_>>(),
        (0..NAMES).map(|n| format!("m{n}")).collect::<BTreeSet<_>>(),
        "every `mod` is linked to its file: {bodies:?}"
    );
    assert_eq!(bodies.len(), NAMES, "one link a `mod`: {bodies:?}");
    let imports = ingest.edges(LSP_IMPORTS_PROVENANCE, "imports").await;
    assert!(
        imports.contains(&("src/m1.rs".to_owned(), "src/m0.rs".to_owned())),
        "the file using the names imports the file defining them: {imports:?}"
    );
    for name in &names {
        assert!(
            imports.contains(&("user".to_owned(), name.clone())),
            "`user` imports `{name}`: {imports:?}"
        );
    }
    assert_eq!(
        ingest
            .edges(LSP_RE_EXPORTS_PROVENANCE, RE_EXPORTS_VERB)
            .await,
        pairs(
            names
                .iter()
                .map(|name| ("src/lib.rs".to_owned(), name.clone()))
        ),
        "the root re-exports every name it exposes"
    );
    let counts = implements_counts(&ingest).await;
    let mut want = implements_edge_counts();
    want.insert(("Many".to_owned(), "Shape".to_owned()), 1);
    assert_eq!(
        counts, want,
        "every struct `S` and `Many` implement `Shape`, no inherent impl of `Many` is \
         implemented, and the derive of `Clone` names nothing in the project"
    );
    let from_many: BTreeMap<_, _> = counts
        .iter()
        .filter(|((from, _), _)| from == "Many")
        .collect();
    assert_eq!(
        from_many,
        BTreeMap::from([(&("Many".to_owned(), "Shape".to_owned()), &1)]),
        "`Many` implements `Shape` and nothing else: not itself, not `Clone`"
    );
    for phase in [
        "lsp.declared_bodies",
        "lsp.implements",
        "lsp.imports",
        "lsp.re_exports",
    ] {
        ingest.assert_overlap(phase);
        ingest.assert_within(phase, common::WINDOW);
    }
}

#[test]
fn the_overlap_count_is_per_session() {
    const PHASE: &str = "lsp.declared_bodies";
    let line = |session: &str, id: u64, hop: &str| {
        format!(r#"{{"phase":"{PHASE}","session":"{session}","request_id":{id},"hop":"{hop}"}}"#)
    };
    let most = |trace: &[String]| common::most_outstanding_by_session(&trace.join("\n"), PHASE);
    // Two sessions asking one at a time, interleaved: one each.
    let serial = [
        line("a", 1, "send"),
        line("b", 1, "send"),
        line("a", 1, "reply"),
        line("b", 1, "reply"),
    ];
    assert!(
        most(&serial).values().all(|&n| n == 1),
        "{:?}",
        most(&serial)
    );
    // One session with two sent and unanswered.
    let batched = [
        line("a", 1, "send"),
        line("a", 2, "send"),
        line("a", 2, "reply"),
        line("a", 1, "reply"),
    ];
    assert_eq!(most(&batched)["a"], 2);
    // An answer traced before its send never inflates the count.
    let early = [
        line("a", 1, "reply"),
        line("a", 1, "send"),
        line("a", 2, "send"),
        line("a", 2, "reply"),
    ];
    assert_eq!(most(&early)["a"], 1);
}
