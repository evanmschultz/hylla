//! Integration test: the real `hylla` binary's CONCEPT tool surface over stdio.
//!
//! The wire shape a client reads is the subject — `hylla_submit_concepts`'s
//! per-concept outcome, `hylla_concept_group`'s membership projection, and the
//! typed refusals a sense lookup raises. Every assertion is made against the
//! JSON the binary wrote to stdout, never against an in-process call: a tool
//! router parity unit test cannot see a serde rename, a missing
//! `structuredContent`, or an error tag that never reaches `error.data`.
//!
//! Three ruled properties ride along, because a tool surface is where they get
//! broken: a zero/one/many sense lookup never guesses; a read carrying no
//! temporal information returns only OPEN windows; and a concept read is
//! DRAINED, never silently capped.

use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use hylla_model::{
    ArtifactRef, AxisWindows, ChangeSet, ConfidenceTier, Edge, EdgeFamily, IngestCount,
    IngestPosition, Node, NodeCore, NodeIdBuilder, ReleaseAxisScheme, ReleasePosition, Scope,
    Snapshot, SnapshotWindow,
};
use serde_json::{Value, json};

mod settings_rows;

const ARTIFACT: &str = "github.com/hylla-io/concept-tools-fixture";
const BRANCH: &str = "main";
const CLIENT_NAME: &str = "concept-tools-test";

/// The structural kind of a physical concept node — the literal
/// `hylla-concept`'s submission handler mints under.
const CONCEPT_NODE_KIND: &str = "concept.Concept";
const EXPRESSES_EDGE_KIND: &str = "expresses";

fn artifact() -> ArtifactRef {
    ArtifactRef::new(ARTIFACT, BRANCH).expect("valid artifact ref")
}

fn artifact_scope() -> Scope {
    Scope::Artifact(artifact())
}

fn artifact_position(band: i64) -> IngestPosition {
    IngestPosition {
        release: ReleasePosition {
            scheme: ReleaseAxisScheme::SemverBitpack,
            value: 0,
            draft: true,
        },
        git: None,
        snapshot: IngestCount::try_from(band).expect("artifact ingest count"),
    }
}

fn corpus_position() -> IngestPosition {
    IngestPosition {
        release: ReleasePosition::release_draft(0, 1).expect("corpus draft"),
        git: None,
        snapshot: IngestCount::try_from(7).expect("corpus ingest count"),
    }
}

fn corpus_position_wire() -> Value {
    let position = corpus_position();
    json!({
        "release_value": position.release.value,
        "release_scheme": position.release.scheme,
        "draft": position.release.draft,
        "git_ordinal": position.git,
        "ingest_count": position.snapshot.value(),
    })
}

/// Publish real gitless ingest provenance before the wire tools use artifact positions.
async fn publish_members(
    storage: &hylla_storage_sqlite::SqliteStorage,
    band: i64,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
) {
    use hylla_storage::{
        INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply, IngestDigest, IngestFinalize,
        IngestGit, IngestPositionRequest,
    };

    let position_request = IngestPositionRequest {
        scheme: ReleaseAxisScheme::SemverBitpack,
        release: None,
        git: IngestGit::Gitless,
    };
    let resolved = storage
        .ingest_producer_state(&artifact())
        .await
        .expect("read published producer state")
        .resolve(&position_request)
        .expect("resolve next ingest position");
    assert_eq!(resolved.position, artifact_position(band));
    let request_digest = IngestDigest::new(format!("{band:064x}")).expect("request digest");
    let candidate = committed(band);
    let expected_mutation_epoch = storage
        .artifact_mutation_epoch(&artifact())
        .await
        .expect("read artifact mutation epoch");
    storage
        .apply_ingest_candidate(IngestCandidateApply {
            position_request,
            artifact: artifact(),
            expected_base: (band > 1).then(|| committed(band - 1)),
            expected_mutation_epoch,
            candidate,
            publication_mapping: None,
            request_digest: request_digest.clone(),
            write_digest: IngestDigest::new("b".repeat(64)).expect("write digest"),
            changes: ChangeSet {
                scope: artifact_scope(),
                position: resolved.position,
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            },
            retained_summary_invalidations: Vec::new(),
            embeddings: Vec::new(),
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1],
        })
        .await
        .expect("apply artifact ingest candidate");
    storage
        .finalize_ingest_candidate(IngestFinalize {
            artifact: artifact(),
            candidate,
            publication_mapping: None,
            request_digest,
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            result_receipt: vec![2],
            split_label: None,
            structural_only: true,
        })
        .await
        .expect("publish artifact ingest");
}

/// A code node inside the fixture artifact, live from `band`.
fn member_node(segment: &str, window: SnapshotWindow) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&artifact()).segment(segment).build(),
            scope: artifact_scope(),
            kind: "code.Function".into(),
            name: segment.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: window,
        axes: AxisWindows::open(artifact_position(window.version_start.band()))
            .expect("member axes"),
        enrichment: None,
    }
}

/// A corpus concept node under the same namespace the submission handler uses,
/// so a hand-seeded fixture can never drift from production's id shape.
fn concept_node(slug: &str) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&hylla_concept::handlers::corpus_concept_namespace())
                .segment(slug)
                .build(),
            scope: Scope::Corpus,
            kind: CONCEPT_NODE_KIND.into(),
            name: slug.into(),
            locator: None,
            // Mint always writes a grounded summary here; a seeded concept carries one too.
            content: Some(format!("what the nodes expressing {slug} share")),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::committed(1).expect("band 1")),
        axes: AxisWindows::open(corpus_position()).expect("concept axes"),
        enrichment: None,
    }
}

fn expresses_edge(from: &Node, to: &Node) -> Edge {
    Edge {
        from: from.core.id.clone(),
        to: to.core.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(EXPRESSES_EDGE_KIND.into()),
        scope: artifact_scope(),
        algo_provenance: "human-curated".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::committed(1).expect("band 1")),
        axes: AxisWindows::open(artifact_position(1)).expect("expresses axes"),
    }
}

fn committed(band: i64) -> Snapshot {
    Snapshot::committed(band).expect("committed band")
}

fn open_at(band: i64) -> SnapshotWindow {
    SnapshotWindow::open(committed(band))
}

/// Declares an on-disk corpus under a sandbox data root and returns the root.
/// The sandbox root is load-bearing: without it the spawned binary opens the
/// REAL user settings.db. Nothing here embeds; the route only lets `serve`
/// start.
fn write_config(dir: &Path, db_path: &Path) -> std::path::PathBuf {
    let data_dir = dir.join("state");
    settings_rows::declare_serve(
        &data_dir,
        db_path.to_str().expect("utf8 tmp path"),
        settings_rows::UNREACHABLE_EMBED_BASE_URL,
    );
    data_dir
}

/// Opens the on-disk corpus, runs `seed`, and drops the handle before the
/// binary is spawned — the binary must read what a real writer committed.
fn seed_corpus<F>(db_path: &Path, seed: F)
where
    F: for<'a> FnOnce(
        &'a hylla_storage_sqlite::SqliteStorage,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'a>>,
{
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    runtime.block_on(async {
        let storage = hylla_storage_sqlite::SqliteStorage::open_local(
            db_path,
            hylla_model::GraphRole::Corpus,
            None,
        )
        .await
        .expect("open corpus");
        storage.ensure_schema().await.expect("ensure_schema");
        seed(&storage).await;
    });
}

/// A live `hylla serve` driven in LOCK-STEP: each call is written and its
/// response read back before the next is sent.
///
/// Measured, and the reason this is not a batch writer: the server answers
/// concurrently, so a batch of five calls came back in the order 5, 6, 4 — a
/// submit that depends on an earlier submit's mint is decided by scheduling.
struct Session {
    child: std::process::Child,
    /// `Option` so [`Drop`] can CLOSE stdin before waiting: the server exits on
    /// stdin EOF, so waiting first would deadlock.
    stdin: Option<std::process::ChildStdin>,
    stdout: std::io::BufReader<std::process::ChildStdout>,
    next_id: i64,
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

impl Session {
    fn start(data_dir: &Path) -> Self {
        let mut child = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"))
            .env("HYLLA_DATA_DIR", data_dir)
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");
        let stdin = child.stdin.take().expect("child stdin");
        let stdout = std::io::BufReader::new(child.stdout.take().expect("child stdout"));
        let mut session = Self {
            child,
            stdin: Some(stdin),
            stdout,
            next_id: 1,
        };
        let id = session.take_id();
        session.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": CLIENT_NAME, "version": "0.1.0"},
            },
        }));
        session.read_response(id);
        session.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        session
    }

    fn take_id(&mut self) -> i64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn send(&mut self, message: Value) {
        let stdin = self.stdin.as_mut().expect("serve stdin is open");
        writeln!(stdin, "{message}").expect("write to serve stdin");
        stdin.flush().expect("flush serve stdin");
    }

    fn read_response(&mut self, id: i64) -> Value {
        use std::io::BufRead;
        let mut line = String::new();
        loop {
            line.clear();
            let read = self.stdout.read_line(&mut line).expect("read serve stdout");
            assert!(read > 0, "serve closed stdout before answering id={id}");
            let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            if value.get("id") == Some(&json!(id)) {
                return value;
            }
        }
    }

    /// One tool call, answered before this returns.
    fn call(&mut self, name: &str, arguments: Value) -> Value {
        let id = self.take_id();
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        }));
        self.read_response(id)
    }
}

/// The `structuredContent` of a call that MUST have succeeded.
fn ok(response: &Value) -> Value {
    assert!(
        response.get("error").is_none(),
        "call must succeed: {response}"
    );
    response["result"]["structuredContent"].clone()
}

/// The `error` object of a call that MUST have been refused.
fn refused(response: &Value) -> Value {
    response
        .get("error")
        .unwrap_or_else(|| panic!("call must be refused, got: {response}"))
        .clone()
}

fn group_with<'a>(groups: &'a Value, slug: &str) -> &'a Value {
    groups
        .as_array()
        .expect("concept_groups is an array")
        .iter()
        .find(|group| group["slug"] == json!(slug))
        .unwrap_or_else(|| panic!("no concept group for slug {slug:?} in {groups}"))
}

fn members_of(group: &Value) -> Vec<String> {
    let mut members: Vec<String> = group["members"]
        .as_array()
        .expect("members is an array")
        .iter()
        .map(|m| m.as_str().expect("member id is a string").to_owned())
        .collect();
    members.sort();
    members
}

fn node_id(segment: &str) -> String {
    NodeIdBuilder::new(&artifact())
        .segment(segment)
        .build()
        .to_string()
}

/// A concept SUBMIT and the concept-group LISTING that reads it back, both
/// through the real binary: the outcome shape a client keys on (`slug`,
/// `sense_id`, `created`, `expresses_written`) and the projection shape
/// (`concept_id`, `slug`, `summary`, `members`).
#[test]
fn submit_and_list_return_the_result_shape_a_client_reads() {
    let workdir = tempfile::tempdir().expect("tempdir");
    let db_path = workdir.path().join("hylla.sqlite3");
    let config_path = write_config(workdir.path(), &db_path);

    seed_corpus(&db_path, |storage| {
        Box::pin(async move {
            publish_members(
                storage,
                1,
                vec![
                    member_node("a.rs", open_at(1)),
                    member_node("b.rs", open_at(1)),
                ],
                Vec::new(),
            )
            .await;
        })
    });

    let mut session = Session::start(&config_path);
    let submit = session.call(
        "hylla_submit_concepts",
        json!({
            "artifact_id": ARTIFACT,
            "branch": BRANCH,
            "edge_version": 1,
            "corpus_position": corpus_position_wire(),
            "concepts": [{
                "name": "Binary Search",
                "summary": "halves a sorted range each step until the key is found",
                "domain": "rust-source",
                "node_ids": [node_id("a.rs"), node_id("b.rs")],
            }],
        }),
    );
    let list = session.call(
        "hylla_concept_group",
        json!({
            "artifact_id": ARTIFACT,
            "branch": BRANCH,
            "version_pin": "@LATEST",
        }),
    );

    let submitted = ok(&submit);
    let outcomes = submitted["outcomes"]
        .as_array()
        .expect("outcomes is an array");
    assert_eq!(
        outcomes.len(),
        1,
        "one concept in, one outcome out: {submitted}"
    );
    let outcome = &outcomes[0];
    assert_eq!(outcome["slug"], json!("binary-search"), "{outcome}");
    let sense_id = outcome["sense_id"]
        .as_str()
        .unwrap_or_else(|| panic!("no sense_id on the outcome: {outcome}"));
    assert!(
        sense_id.starts_with("__corpus__@concepts/"),
        "the canonical sense id must live in the corpus concept namespace: {outcome}"
    );
    assert_eq!(outcome["created"], json!(true), "{outcome}");
    assert_eq!(
        outcome["expresses_written"],
        json!(2),
        "one expresses edge per submitted node id: {outcome}"
    );

    let listed = ok(&list);
    let group = group_with(&listed["concept_groups"], "binary-search");
    assert_eq!(
        group["concept_id"],
        json!(sense_id),
        "the listing must key on the id submit returned: {group}"
    );
    // The group's summary is the grounded summary the submit minted, read back from the
    // concept node, and never the slug beside it.
    assert_eq!(
        group["summary"],
        json!("halves a sorted range each step until the key is found"),
        "{group}"
    );
    assert_eq!(
        members_of(group),
        vec![node_id("a.rs"), node_id("b.rs")],
        "membership is exactly the submitted node ids: {group}"
    );
}

/// ZERO / ONE / MANY, all three distinguishable by the caller and none of them
/// a silent pick.
///
/// MANY: two caller-keyed senses share one slug, so an `auto` lookup is
/// AMBIGUOUS and returns BOTH candidates rather than choosing.
/// ONE: an `exact` selection naming one of them resolves to exactly it.
/// ZERO: an `exact` selection naming a well-formed but unminted sense id is
/// refused as not live — never minted behind the caller's back.
#[test]
fn a_sense_lookup_never_guesses_across_zero_one_and_many() {
    let workdir = tempfile::tempdir().expect("tempdir");
    let db_path = workdir.path().join("hylla.sqlite3");
    let config_path = write_config(workdir.path(), &db_path);

    seed_corpus(&db_path, |storage| {
        Box::pin(async move {
            publish_members(
                storage,
                1,
                vec![member_node("s.rs", open_at(1))],
                Vec::new(),
            )
            .await;
        })
    });

    // Two caller-stable UUIDv4 mint keys: different keys, different senses, one
    // shared slug. Literal rather than generated so the derived ids below are
    // readable at the assertion.
    const KEY_ONE: &str = "6f1a2b3c-4d5e-4f60-8a91-2b3c4d5e6f70";
    const KEY_TWO: &str = "7a2b3c4d-5e6f-4071-9b02-3c4d5e6f7081";
    const SENSE_ONE: &str = "__corpus__@concepts/sense/6f1a2b3c4d5e4f608a912b3c4d5e6f70";
    const SENSE_TWO: &str = "__corpus__@concepts/sense/7a2b3c4d5e6f40719b023c4d5e6f7081";
    // Never minted by any call in this test.
    const SENSE_ABSENT: &str = "__corpus__@concepts/sense/8b3c4d5e6f70418290133c4d5e6f7092";

    let concept = |selection: Value| {
        json!({
            "name": "Ambiguity Probe",
            "summary": "a concept deliberately minted under two distinct senses",
            "domain": "rust-source",
            "node_ids": [node_id("s.rs")],
            "selection": selection,
        })
    };
    let params = |body: Value| {
        json!({
            "artifact_id": ARTIFACT,
            "branch": BRANCH,
            "edge_version": 1,
            "corpus_position": corpus_position_wire(),
            "concepts": [body],
        })
    };

    let mut session = Session::start(&config_path);
    let mut submit =
        |selection: Value| session.call("hylla_submit_concepts", params(concept(selection)));

    let minted_one = submit(json!({"mode": "new", "mint_key": KEY_ONE}));
    let minted_two = submit(json!({"mode": "new", "mint_key": KEY_TWO}));
    let ambiguous = submit(json!({"mode": "auto"}));
    let exact = submit(json!({"mode": "exact", "sense_id": SENSE_TWO}));
    let absent = submit(json!({"mode": "exact", "sense_id": SENSE_ABSENT}));

    assert_eq!(ok(&minted_one)["outcomes"][0]["sense_id"], json!(SENSE_ONE));
    assert_eq!(ok(&minted_two)["outcomes"][0]["sense_id"], json!(SENSE_TWO));

    let many = refused(&ambiguous);
    assert_eq!(
        many["data"]["hylla_error"],
        json!("concept-sense-ambiguous"),
        "two live senses under one slug must be AMBIGUOUS, never a pick: {many}"
    );
    assert_eq!(many["data"]["slug"], json!("ambiguity-probe"), "{many}");
    let mut candidates: Vec<String> = many["data"]["candidates"]
        .as_array()
        .unwrap_or_else(|| panic!("an ambiguous refusal must list its candidates: {many}"))
        .iter()
        .map(|c| {
            c["sense_id"]
                .as_str()
                .unwrap_or_else(|| c.as_str().unwrap_or_default())
                .to_owned()
        })
        .collect();
    candidates.sort();
    let mut expected = vec![SENSE_ONE.to_owned(), SENSE_TWO.to_owned()];
    expected.sort();
    assert_eq!(
        candidates, expected,
        "the caller must receive BOTH senses to choose between: {many}"
    );

    let one = ok(&exact);
    assert_eq!(
        one["outcomes"][0]["sense_id"],
        json!(SENSE_TWO),
        "an exact selection resolves to exactly the sense it named: {one}"
    );
    assert_eq!(
        one["outcomes"][0]["created"],
        json!(false),
        "converging on an existing sense mints no new concept node: {one}"
    );

    let zero = refused(&absent);
    assert_eq!(
        zero["data"]["hylla_error"],
        json!("concept-sense-not-live"),
        "an unminted exact sense is refused, never silently created: {zero}"
    );
    assert!(
        zero["message"]
            .as_str()
            .is_some_and(|m| m.contains(SENSE_ABSENT)),
        "the refusal must name the sense that missed: {zero}"
    );
}

/// A read carrying no temporal information returns ONLY open windows.
///
/// `@LATEST` is that read's canonical spelling on this surface. A member whose
/// node window CLOSED before head is absent from it, and naming the snapshot it
/// was live at brings it back — so the omission is temporal, not a filter the
/// caller can never undo.
#[test]
fn a_concept_group_read_with_no_temporal_pin_returns_only_open_windows() {
    let workdir = tempfile::tempdir().expect("tempdir");
    let db_path = workdir.path().join("hylla.sqlite3");
    let config_path = write_config(workdir.path(), &db_path);

    seed_corpus(&db_path, |storage| {
        Box::pin(async move {
            let concept = concept_node("temporal-probe");
            let retired = member_node("retired.rs", open_at(1));
            let live = member_node("live.rs", open_at(1));

            storage
                .apply(ChangeSet {
                    scope: Scope::Corpus,
                    position: corpus_position(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![concept.clone()],
                    edges: Vec::new(),
                })
                .await
                .expect("seed concept");
            publish_members(
                storage,
                1,
                vec![retired.clone(), live.clone()],
                vec![
                    expresses_edge(&retired, &concept),
                    expresses_edge(&live, &concept),
                ],
            )
            .await;
            publish_members(storage, 2, Vec::new(), Vec::new()).await;
            publish_members(
                storage,
                3,
                vec![member_node("head.rs", open_at(3))],
                Vec::new(),
            )
            .await;

            // Node-only retirement: a pre-closed window with NO eviction, so the
            // expresses edge stays open and the exclusion can only come from the
            // temporal read.
            let mut closed = retired;
            closed.version = open_at(1).close(committed(3)).expect("close window");
            closed.axes = closed
                .axes
                .close(artifact_position(3), false)
                .expect("close member axes");
            storage
                .apply(ChangeSet {
                    scope: artifact_scope(),
                    position: artifact_position(3),
                    evict_file_paths: Vec::new(),
                    nodes: vec![closed],
                    edges: Vec::new(),
                })
                .await
                .expect("close the retired member");
        })
    });

    let mut session = Session::start(&config_path);
    let mut read = |pin: &str| {
        session.call(
            "hylla_concept_group",
            json!({
                "artifact_id": ARTIFACT,
                "branch": BRANCH,
                "version_pin": pin,
            }),
        )
    };
    let at_latest = read("@LATEST");
    let at_band_one = read(&format!("snapshot:{}", committed(1).value()));

    let latest = ok(&at_latest);
    assert_eq!(
        members_of(group_with(&latest["concept_groups"], "temporal-probe")),
        vec![node_id("live.rs")],
        "no temporal information means OPEN windows only: {latest}"
    );

    let pinned = ok(&at_band_one);
    assert_eq!(
        members_of(group_with(&pinned["concept_groups"], "temporal-probe")),
        vec![node_id("live.rs"), node_id("retired.rs")],
        "the closed member is reachable by naming the snapshot it was live at: {pinned}"
    );
}

/// The concept-group read is DRAINED, not capped.
///
/// `hylla_concept_group` advertises no `limit` param, so there is no truncation
/// for it to report — which makes a silent cap the only way this surface can
/// under-return. Every seeded concept, and every member of the widest one, must
/// come back.
#[test]
fn a_concept_group_read_drains_every_concept_and_every_member() {
    const CONCEPTS: usize = 55;
    const WIDE_MEMBERS: usize = 120;

    let workdir = tempfile::tempdir().expect("tempdir");
    let db_path = workdir.path().join("hylla.sqlite3");
    let config_path = write_config(workdir.path(), &db_path);

    seed_corpus(&db_path, |storage| {
        Box::pin(async move {
            let concepts: Vec<Node> = (0..CONCEPTS)
                .map(|i| concept_node(&format!("drain-probe-{i:03}")))
                .collect();
            storage
                .apply(ChangeSet {
                    scope: Scope::Corpus,
                    position: corpus_position(),
                    evict_file_paths: Vec::new(),
                    nodes: concepts.clone(),
                    edges: Vec::new(),
                })
                .await
                .expect("seed concepts");

            // One concept carries a membership wider than any plausible page.
            let members: Vec<Node> = (0..WIDE_MEMBERS)
                .map(|i| member_node(&format!("wide-{i:03}.rs"), open_at(1)))
                .collect();
            let edges: Vec<Edge> = members
                .iter()
                .map(|member| expresses_edge(member, &concepts[0]))
                .collect();
            publish_members(storage, 1, members, edges).await;
        })
    });

    let mut session = Session::start(&config_path);
    let response = session.call(
        "hylla_concept_group",
        json!({
            "artifact_id": ARTIFACT,
            "branch": BRANCH,
            "version_pin": "@LATEST",
        }),
    );

    let listed = ok(&response);
    let groups = listed["concept_groups"]
        .as_array()
        .expect("concept_groups is an array");
    assert_eq!(
        groups.len(),
        CONCEPTS,
        "every seeded concept must be listed — a short list is a silent cap"
    );
    assert_eq!(
        members_of(group_with(&listed["concept_groups"], "drain-probe-000")).len(),
        WIDE_MEMBERS,
        "every member of the widest group must be drained"
    );
}
