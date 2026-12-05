//! Measures an ingest repeated with its language servers kept. Seven ingests
//! of a scratch clone of a real repository share one session pool: a cold
//! one, then one after each kind of commit the pool must either follow or
//! restart for. Each prints its phases, its servers, their resident memory and a
//! digest of the edges it left, so a run with kept servers can be set against
//! a cold one, and a change to the pool can be checked against the same graph.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};
use futures::TryStreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_model::{ArtifactRef, EdgeQuery, Scope, Snapshot};
use hylla_storage_sqlite::SqliteStorage;
use sha2::{Digest, Sha256};

use super::{
    IngestPipeline, IngestRunOptions, LeftOut, TimingSummary, Timings, default_concurrency,
};
use crate::cancel::CancelToken;
use crate::lsp::pool::warn_close_failures;
use crate::lsp::trace::RunTrace;
use crate::report::IngestReport;
use crate::settings_translation::{server_candidate, session_bounds};
use crate::{CallIgnore, LanguageServers, LspSessionPool, SessionPoolPolicy};

const BRANCH: &str = "kept-servers-measure";
const SOURCE_VAR: &str = "HYLLA_MEASURE_SOURCE_REPO";
const REF_VAR: &str = "HYLLA_MEASURE_SOURCE_REF";
const EDIT_FILE_VAR: &str = "HYLLA_MEASURE_EDIT_FILE";
const CACHE_PRIMING_VAR: &str = "HYLLA_MEASURE_CACHE_PRIMING";
const SCRATCH_PARENT_VAR: &str = "HYLLA_MEASURE_SCRATCH_PARENT";
const KEEP_DB_VAR: &str = "HYLLA_MEASURE_KEEP_DB";
/// The only volume a kept copy of the measure's store may be written to.
const KEEP_DB_ROOT: &str = "/Volumes/HyllaBuild";
const DEFAULT_EDIT_FILE: &str = "crates/hylla-model/src/lib.rs";

/// The file whose function body the body-only case changes: it holds plain
/// functions, and nothing a server declares as reshaping its project.
const BODY_FILE: &str = "crates/hylla-model/src/edge.rs";
/// The file the added-file case adds and the renamed-file case renames.
const ADDED_FILE: &str = "crates/hylla-model/src/measure_added.rs";
const RENAMED_FILE: &str = "crates/hylla-model/src/measure_renamed.rs";
/// The manifest the restart case edits; rust-analyzer declares it in its
/// `restart_on`, so following that head must restart the server.
const MANIFEST_FILE: &str = "Cargo.toml";

/// Far longer than the measurement, so no server is closed for being idle.
const KEEP_FOR: Duration = Duration::from_secs(2 * 60 * 60);

/// How long a closed server and its children get to exit before whatever
/// still runs counts as a survivor.
const EXIT_LOOK: Duration = Duration::from_secs(10);

/// The ignore list the CLI asks for on this repository: file kinds Hylla has
/// no parser for, and the Go fixtures no installed server is required for.
const IGNORE: &[&str] = &[
    "docs/evidence",
    "*.csv",
    "*.db",
    "*.example",
    "*.fish",
    "*.icns",
    "*.key",
    "*.mod",
    "LICENSE",
    "NOTICE",
    "xcodebuild",
    "*.nsh",
    "*.pdf",
    "*.pem",
    "*.plist",
    "*.ps1",
    "*.snap",
    "*.svg",
    "*.swift",
    "*.txt",
    "*.zsh",
    "crates/hylla-ingest/tests/fixtures/unit_kinds/sample.go",
    "crates/hylla-settings/tests/fixtures/unit_rules/go/store.go",
];

type Pipeline = IngestPipeline<SqliteStorage, PdfiumDocLoader, FsBlobStore>;

/// What every ingest of the measure runs with besides its servers: the shipped
/// unit declaration, as a host reading a freshly seeded settings.db hands it
/// over, so the declared nodes of a served language are classified as the
/// `hylla` program classifies them; the ignore list; and the structural-only
/// label.
fn declared(pipeline: Pipeline) -> Pipeline {
    pipeline
        .with_embedding_units(crate::testing::shipped_embedding_units())
        .with_call_ignore(CallIgnore::new(IGNORE).expect("the ignore list compiles"))
        .with_structural_only()
}

/// Runs git in `dir` with hooks pointed at an empty directory, so no hook of
/// the user's global configuration runs inside the scratch clone.
fn git(dir: &Utf8Path, no_hooks: &Utf8Path, args: &[&str]) -> Result<(), String> {
    let hooks = format!("core.hooksPath={no_hooks}");
    let out = Command::new("git")
        .arg("-c")
        .arg(&hooks)
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("run git {args:?}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?} in {dir}: {}",
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

fn read(path: &Utf8Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))
}

fn write(path: &Utf8Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("write {path}: {e}"))
}

/// Appends `lines` to `path`, creating it when absent.
fn append_lines(path: &Utf8Path, lines: &[String]) -> Result<(), String> {
    let mut text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("read {path}: {e}")),
    };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    write(path, &text)
}

/// Adds one statement inside the first function body of `text`, so the
/// change touches a body and no signature.
fn change_one_body(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len() + 64);
    let mut changed = false;
    for line in text.lines() {
        out.push_str(line);
        out.push('\n');
        let trimmed = line.trim_start();
        let opens_fn = (trimmed.starts_with("pub fn ") || trimmed.starts_with("fn "))
            && trimmed.ends_with('{');
        if !changed && opens_fn {
            let indent = &line[..line.len() - trimmed.len()];
            out.push_str(indent);
            out.push_str("    let _ = \"measure body\";\n");
            changed = true;
        }
    }
    changed.then_some(out)
}

fn commit(
    repo: &Utf8Path,
    no_hooks: &Utf8Path,
    paths: &[&str],
    message: &str,
) -> Result<(), String> {
    let mut add = vec!["add", "--all", "--"];
    add.extend_from_slice(paths);
    git(repo, no_hooks, &add)?;
    git(
        repo,
        no_hooks,
        &["commit", "--quiet", "--no-verify", "-m", message],
    )
}

/// Why `path` may not take a kept copy of the store, or `None` when it may:
/// it must be a new absolute path inside the build volume.
fn keep_db_refusal(path: &Utf8Path, exists: bool) -> Option<String> {
    let inside = path.is_absolute()
        && path.starts_with(KEEP_DB_ROOT)
        && !path.components().any(|c| c == Utf8Component::ParentDir);
    if !inside {
        Some(format!("{KEEP_DB_VAR}={path} lies outside {KEEP_DB_ROOT}"))
    } else if exists {
        Some(format!("{KEEP_DB_VAR}={path} exists already"))
    } else {
        None
    }
}

/// Copies the closed store `db` to `keep`. A closed store has folded its
/// write-ahead log into the file; a log left with content means the copy would
/// miss writes, so it refuses rather than keep a partial store.
fn keep_db(db: &Utf8Path, keep: &Utf8Path) {
    if let Some(refusal) = keep_db_refusal(keep, keep.as_std_path().symlink_metadata().is_ok()) {
        panic!("{refusal}");
    }
    let wal = Utf8PathBuf::from(format!("{db}-wal"));
    if let Ok(meta) = std::fs::metadata(&wal)
        && meta.len() > 0
    {
        panic!(
            "{wal} still holds {} bytes after the store closed; a copy of {db} would miss them",
            meta.len()
        );
    }
    let bytes = std::fs::copy(db, keep).unwrap_or_else(|e| panic!("copy {db} to {keep}: {e}"));
    println!("MEASURE kept {keep} {bytes}");
}

/// Every process, as `ps` lists it: pid to (parent pid, program).
/// Read-only: it sends no signal.
fn process_table() -> HashMap<u32, (u32, String)> {
    let Ok(out) = Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,comm="])
        .output()
    else {
        return HashMap::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            let ppid = parts.next()?.parse().ok()?;
            let program = parts.collect::<Vec<_>>().join(" ");
            Some((pid, (ppid, program)))
        })
        .collect()
}

/// Every process below `roots` in `table`, not the roots themselves.
fn descendants(table: &HashMap<u32, (u32, String)>, roots: &[u32]) -> BTreeSet<(u32, String)> {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&pid, (ppid, _)) in table {
        children.entry(*ppid).or_default().push(pid);
    }
    let mut found = BTreeSet::new();
    let mut stack: Vec<u32> = roots.to_vec();
    while let Some(parent) = stack.pop() {
        for &child in children.get(&parent).into_iter().flatten() {
            if let Some((_, program)) = table.get(&child)
                && found.insert((child, program.clone()))
            {
                stack.push(child);
            }
        }
    }
    found
}

/// The resident memory `pid` holds now, in KiB; `None` when it is gone.
/// Read-only: it runs `ps` and signals nothing.
fn rss_kib(pid: u32) -> Option<u64> {
    let out = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// Sets `cachePriming.enable` in every rust-analyzer candidate's
/// initialization options, keeping every other member as declared.
fn set_cache_priming(candidate: &mut hylla_settings::LspCandidate, enable: bool) {
    if candidate.command != "rust-analyzer" {
        return;
    }
    let options = candidate
        .initialization_options
        .get_or_insert_with(|| serde_json::json!({}));
    if !options.is_object() {
        *options = serde_json::json!({});
    }
    let priming = options
        .as_object_mut()
        .expect("made an object above")
        .entry("cachePriming")
        .or_insert_with(|| serde_json::json!({}));
    if !priming.is_object() {
        *priming = serde_json::json!({});
    }
    priming
        .as_object_mut()
        .expect("made an object above")
        .insert("enable".to_owned(), serde_json::Value::Bool(enable));
}

/// The edges `artifact` holds at head: the count per kind, the total, and a
/// SHA-256 over the sorted list of (from, kind, to), one per line.
async fn edge_digest(
    storage: &SqliteStorage,
    artifact: &ArtifactRef,
) -> Result<(BTreeMap<String, u64>, usize, String), String> {
    let mut rows = storage.edges(EdgeQuery {
        scope: Some(Scope::Artifact(artifact.clone())),
        ..Default::default()
    });
    let mut kinds: BTreeMap<String, u64> = BTreeMap::new();
    let mut lines = Vec::new();
    while let Some(edge) = rows.try_next().await.map_err(|e| e.to_string())? {
        *kinds.entry(edge.label().to_owned()).or_default() += 1;
        lines.push(format!("{}\t{}\t{}", edge.from, edge.label(), edge.to));
    }
    lines.sort_unstable();
    let mut hash = Sha256::new();
    for line in &lines {
        hash.update(line.as_bytes());
        hash.update(b"\n");
    }
    let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((kinds, lines.len(), hex))
}

/// What the pool is expected to do with the servers for one ingest.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    /// The first ingest: the pool starts every server.
    Cold,
    /// The servers of the ingest before are kept and told the new head.
    Kept,
    /// The new head holds a change no server can be told, so they restart.
    Restart,
}

/// One ingest as measured: its outcome, its phases, its wall time, and the
/// servers its lease held.
struct Measured {
    outcome: Result<IngestReport, String>,
    summary: TimingSummary,
    total_ms: u128,
    reused: Option<bool>,
    pids: Vec<u32>,
}

impl Measured {
    fn print(&self, n: u32, label: &str) {
        let s = &self.summary;
        let phases: Vec<String> = s
            .phases
            .iter()
            .map(|(phase, ms)| format!("{phase}={ms}"))
            .collect();
        let head = format!(
            "MEASURE ingest={n} label={label} wall_ms={} lsp_start_ms={} lsp_warmup_ms={} \
             lsp_queries_ms={} structural_ms={} embedding_ms={} reused={:?} pids={:?} \
             phases_ms=[{}]",
            self.total_ms,
            s.lsp_start_ms,
            s.lsp_warmup_ms,
            s.lsp_queries_ms,
            s.structural_ms,
            s.embedding_ms,
            self.reused,
            self.pids,
            phases.join(","),
        );
        match &self.outcome {
            Ok(r) => println!(
                "{head} files_walked={} files_ingested={} nodes_written={} edges_written={} \
                 unchanged_files={} unchanged_nodes={} unchanged_edges={}",
                r.files_walked,
                r.files_ingested,
                r.nodes_written,
                r.edges_written,
                r.unchanged.files,
                r.unchanged.nodes,
                r.unchanged.edges,
            ),
            Err(e) => println!("{head} failed: {e}"),
        }
    }
}

/// One ingest exactly as `ingest_inner` runs it, with the phase timings kept
/// for the caller and the servers it held. A successful ingest gives its lease
/// back to the pool itself, so its servers are read from the pool's warm entry
/// for `artifact`, and it reused them when the pool started none; a failed one
/// leaves the lease here, and its identity is read before it goes back.
async fn ingest_once(
    pipeline: &Pipeline,
    pool: &LspSessionPool,
    repo: &Utf8Path,
    artifact: &ArtifactRef,
    snapshot: i64,
) -> Measured {
    let spawned_before = pool.spawned().len();
    let timings = Timings::default();
    let cancel = CancelToken::new();
    let mut lease = None;
    let mut left_out = LeftOut::default();
    let started = Instant::now();
    let outcome = match RunTrace::open(None) {
        Err(e) => Err(format!("open the disabled trace: {e}")),
        Ok(mut trace) => {
            let outcome = pipeline
                .ingest_in_sessions(
                    repo,
                    artifact.clone(),
                    Snapshot::committed(snapshot).expect("committed snapshot"),
                    IngestRunOptions {
                        cancel: &cancel,
                        concurrency: default_concurrency(),
                        allow_dirty: false,
                        publication_mapping: None,
                        operation_identity: None,
                        request_trace: None,
                    },
                    &mut lease,
                    &mut left_out,
                    &timings,
                    &mut trace,
                )
                .await;
            let finished = trace.finish().await;
            match (outcome, finished) {
                (Ok(report), Ok(())) => Ok(report),
                (Err(e), _) => Err(e.to_string()),
                (Ok(_), Err(e)) => Err(e.to_string()),
            }
        }
    };
    let total_ms = started.elapsed().as_millis();
    let (reused, pids) = match lease {
        Some(lease) => {
            let reused = lease.reused();
            let pids = lease.server_pids();
            warn_close_failures(lease.release().await);
            (Some(reused), pids)
        }
        None if outcome.is_ok() => {
            let pids = pool
                .warm()
                .into_iter()
                .filter(|warm| warm.key.artifact == *artifact)
                .flat_map(|warm| warm.pids)
                .collect();
            (Some(pool.spawned().len() == spawned_before), pids)
        }
        None => (None, Vec::new()),
    };
    Measured {
        outcome,
        summary: timings.summary(),
        total_ms,
        reused,
        pids,
    }
}

/// What the run saw of the servers, kept for the look after the pool closes.
#[derive(Default)]
struct Seen {
    /// Every server any ingest held, with its program.
    servers: Vec<(u32, String)>,
    /// Every process found below a server while it ran.
    descendants: BTreeSet<(u32, String)>,
}

/// Prints, after every ingest, the servers `measured` held, the resident
/// memory of each and their sum, and their descendants, and records each for
/// the look after close. The sum leaves out a server whose memory `ps` could
/// not read and every descendant.
fn look_at_servers(n: u32, measured: &Measured, seen: &mut Seen) {
    let table = process_table();
    let mut total_rss_kib: u64 = 0;
    for &pid in &measured.pids {
        let program = table
            .get(&pid)
            .map(|(_, program)| program.clone())
            .unwrap_or_default();
        let rss = match rss_kib(pid) {
            Some(kib) => {
                total_rss_kib += kib;
                format!("rss_kib={kib}")
            }
            None => "rss_kib=unknown".to_owned(),
        };
        println!("MEASURE server ingest={n} pid={pid} program={program} {rss}");
        if !program.is_empty() && !seen.servers.iter().any(|(p, _)| *p == pid) {
            seen.servers.push((pid, program));
        }
    }
    println!("MEASURE total_rss_kib ingest={n} {total_rss_kib}");
    let below = descendants(&table, &measured.pids);
    println!(
        "MEASURE descendants ingest={n} running={} {:?}",
        below.len(),
        below
    );
    seen.descendants.extend(below);
}

/// Checks the pool did with the servers what `expect` says, against the
/// servers the ingest before held and the count the pool had started by then.
fn check(
    n: u32,
    label: &str,
    expect: Expect,
    measured: &Measured,
    before: &[u32],
    pool: &LspSessionPool,
    spawned_before: usize,
) -> Result<(), String> {
    let spawned = pool.spawned().len();
    let mut why = Vec::new();
    match expect {
        Expect::Cold => {
            if measured.pids.is_empty() {
                why.push("the cold ingest held no language server".to_owned());
            }
        }
        Expect::Kept => {
            if measured.reused != Some(true) {
                why.push(format!("lease reused={:?}", measured.reused));
            }
            if measured.pids != before {
                why.push(format!("pids {before:?} before, {:?} after", measured.pids));
            }
            if spawned != spawned_before {
                why.push(format!(
                    "the pool started {} server(s)",
                    spawned.saturating_sub(spawned_before)
                ));
            }
        }
        Expect::Restart => {
            if measured.reused != Some(false) {
                why.push(format!(
                    "lease reused={:?}: the servers followed a head they must restart for",
                    measured.reused
                ));
            }
        }
    }
    if why.is_empty() {
        println!("MEASURE ok ingest={n} label={label}");
        Ok(())
    } else {
        let line = format!("MEASURE FAIL ingest={n} label={label}: {}", why.join("; "));
        println!("{line}");
        Err(line)
    }
}

/// One commit made between ingests, and what the pool must then do.
struct Case {
    label: &'static str,
    expect: Expect,
}

/// Makes the commit of case `label` in the clone.
fn make_change(
    label: &str,
    repo: &Utf8Path,
    no_hooks: &Utf8Path,
    edit_file: &str,
) -> Result<(), String> {
    match label {
        "kept-readme" => {
            let note = if repo.join("README.md").is_file() {
                "README.md"
            } else {
                "MEASURE_NOTE.md"
            };
            append_lines(&repo.join(note), &["measure note".to_owned()])?;
            commit(repo, no_hooks, &[note], "measure: note")
        }
        "kept-five-lines" => {
            let lines: Vec<String> = (1..=5).map(|i| format!("// measure line {i}")).collect();
            append_lines(&repo.join(edit_file), &lines)?;
            commit(repo, no_hooks, &[edit_file], "measure: five lines")
        }
        "kept-body-only" => {
            let path = repo.join(BODY_FILE);
            let changed = change_one_body(&read(&path)?)
                .ok_or_else(|| format!("{BODY_FILE} holds no function body to change"))?;
            write(&path, &changed)?;
            commit(repo, no_hooks, &[BODY_FILE], "measure: one body")
        }
        "kept-file-added" => {
            write(
                &repo.join(ADDED_FILE),
                "pub fn measure_added() -> u32 {\n    1\n}\n",
            )?;
            commit(repo, no_hooks, &[ADDED_FILE], "measure: add a file")
        }
        "restart-file-renamed" => {
            // `git mv` stages the removal of the old path, and a pathspec of
            // that gone path matches nothing in `git add`.
            git(repo, no_hooks, &["mv", ADDED_FILE, RENAMED_FILE])?;
            commit(repo, no_hooks, &[RENAMED_FILE], "measure: rename a file")
        }
        "restart-cargo-toml" => {
            append_lines(&repo.join(MANIFEST_FILE), &["# measure".to_owned()])?;
            commit(repo, no_hooks, &[MANIFEST_FILE], "measure: manifest")
        }
        other => Err(format!("no change is defined for case {other}")),
    }
}

/// The ingests after the cold one, in order. A rename removes a file, which
/// no server can be told, so it restarts them; the manifest case is the check
/// that following a head never skips a restart its declaration asks for.
const CASES: &[Case] = &[
    Case {
        label: "kept-readme",
        expect: Expect::Kept,
    },
    Case {
        label: "kept-five-lines",
        expect: Expect::Kept,
    },
    Case {
        label: "kept-body-only",
        expect: Expect::Kept,
    },
    Case {
        label: "kept-file-added",
        expect: Expect::Kept,
    },
    Case {
        label: "restart-file-renamed",
        expect: Expect::Restart,
    },
    Case {
        label: "restart-cargo-toml",
        expect: Expect::Restart,
    },
];

/// Every ingest, each followed by its edge digest and a look at its servers.
/// A failed ingest ends the run; an expectation not met is collected, so
/// every case still prints its numbers.
async fn measure(
    pipeline: &Pipeline,
    pool: &Arc<LspSessionPool>,
    repo: &Utf8Path,
    no_hooks: &Utf8Path,
    artifact: &ArtifactRef,
    edit_file: &str,
    seen: &mut Seen,
) -> Result<Vec<String>, String> {
    let mut failed = Vec::new();
    let mut before: Vec<u32> = Vec::new();
    let cases = std::iter::once(("cold", Expect::Cold))
        .chain(CASES.iter().map(|case| (case.label, case.expect)));
    for (n, (label, expect)) in (1_u32..).zip(cases) {
        if expect != Expect::Cold {
            make_change(label, repo, no_hooks, edit_file)?;
        }
        let spawned_before = pool.spawned().len();
        let measured = ingest_once(pipeline, pool, repo, artifact, i64::from(n)).await;
        measured.print(n, label);
        look_at_servers(n, &measured, seen);
        if let Err(e) = &measured.outcome {
            return Err(format!("ingest {n} ({label}) failed: {e}"));
        }
        let (kinds, total, sha) = edge_digest(&pipeline.storage, artifact).await?;
        let kinds: Vec<String> = kinds.iter().map(|(k, c)| format!("{k}={c}")).collect();
        println!(
            "EDGES ingest={n} label={label} total={total} sha256={sha} kinds=[{}]",
            kinds.join(",")
        );
        if let Err(e) = check(n, label, expect, &measured, &before, pool, spawned_before) {
            failed.push(e);
        }
        if n == 1 {
            let labels: Vec<String> = pool
                .warm()
                .into_iter()
                .flat_map(|warm| warm.servers)
                .collect();
            println!("MEASURE pool servers={labels:?}");
        }
        before = measured.pids;
    }
    Ok(failed)
}

/// Every case's change commits on a real repository that holds the files the
/// cases touch, so a measure run never stops on a git call between ingests.
#[test]
fn every_case_commits_its_change_on_a_real_repository() {
    let dir = tempfile::tempdir().expect("temp dir");
    let base = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 temp dir");
    let no_hooks = base.join("no-hooks");
    let repo = base.join("repo");
    std::fs::create_dir_all(&no_hooks).expect("no-hooks dir");
    std::fs::create_dir_all(repo.join("crates/hylla-model/src")).expect("source dir");
    git(&repo, &no_hooks, &["init", "--quiet"]).expect("git init");
    for (key, value) in [
        ("user.name", "hylla-measure"),
        ("user.email", "measure@hylla.invalid"),
        ("commit.gpgsign", "false"),
    ] {
        git(&repo, &no_hooks, &["config", key, value]).expect("local git config");
    }
    for (path, text) in [
        ("README.md", "# repo\n"),
        (MANIFEST_FILE, "[workspace]\n"),
        (DEFAULT_EDIT_FILE, "pub mod edge;\n"),
        (BODY_FILE, "pub fn edge() -> u32 {\n    1\n}\n"),
    ] {
        write(&repo.join(path), text).expect("seed file");
    }
    commit(&repo, &no_hooks, &["."], "seed").expect("seed commit");

    for case in CASES {
        make_change(case.label, &repo, &no_hooks, DEFAULT_EDIT_FILE)
            .unwrap_or_else(|e| panic!("case {}: {e}", case.label));
    }

    let out = Command::new("git")
        .args(["ls-files", "--", ADDED_FILE, RENAMED_FILE])
        .current_dir(&repo)
        .output()
        .expect("git ls-files");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), RENAMED_FILE);
    let out = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&repo)
        .output()
        .expect("git status");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "",
        "every change is committed"
    );
    let out = Command::new("git")
        .args(["rev-list", "--count", "HEAD"])
        .current_dir(&repo)
        .output()
        .expect("git rev-list");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        (CASES.len() + 1).to_string(),
        "one commit per case after the seed"
    );
}

/// A kept copy goes only to a new absolute path on the build volume.
#[test]
fn a_kept_store_copy_goes_only_to_a_new_path_on_the_build_volume() {
    let cases = [
        (
            "new path on the volume",
            "/Volumes/HyllaBuild/b/p0.db",
            false,
            None,
        ),
        (
            "taken path",
            "/Volumes/HyllaBuild/b/p0.db",
            true,
            Some("exists already"),
        ),
        ("other folder", "/tmp/p0.db", false, Some("outside")),
        (
            "relative path",
            "Volumes/HyllaBuild/p0.db",
            false,
            Some("outside"),
        ),
        (
            "climbs out",
            "/Volumes/HyllaBuild/../tmp/p0.db",
            false,
            Some("outside"),
        ),
        (
            "look-alike volume",
            "/Volumes/HyllaBuildX/p0.db",
            false,
            Some("outside"),
        ),
    ];
    for (name, path, exists, want) in cases {
        let got = keep_db_refusal(Utf8Path::new(path), exists);
        match want {
            None => assert_eq!(got, None, "{name}"),
            Some(words) => assert!(
                got.as_deref().is_some_and(|r| r.contains(words)),
                "{name}: {got:?}"
            ),
        }
    }
}

/// The measure classifies with the shipped unit declaration: with none, the
/// first declared node of a served language fails the ingest as undeclared.
#[tokio::test]
async fn the_measure_classifies_with_the_shipped_unit_declaration() {
    let storage = SqliteStorage::open_in_memory()
        .await
        .expect("in-memory store");
    let blob_dir = tempfile::tempdir().expect("blob dir");
    let blobs = FsBlobStore::new(
        Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8 blob dir"),
    );
    let pipeline = declared(Pipeline::new(storage, None, blobs));
    assert!(!pipeline.embedding_units.is_empty());
    assert_eq!(
        pipeline.embedding_units,
        crate::testing::shipped_embedding_units()
    );
}

/// Run: HYLLA_MEASURE_SOURCE_REPO=<repo> [HYLLA_MEASURE_SOURCE_REF=<ref>]
/// [HYLLA_MEASURE_CACHE_PRIMING=on|off] [HYLLA_MEASURE_SCRATCH_PARENT=<dir>]
/// [HYLLA_MEASURE_KEEP_DB=<new path under /Volumes/HyllaBuild>]
/// cargo test -p hylla-ingest --lib kept_servers_measure -- --ignored --nocapture
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measures a real repository with real language servers; run by hand"]
async fn measure_ingest_again_with_the_language_servers_kept() {
    let Ok(source) = std::env::var(SOURCE_VAR) else {
        println!("MEASURE skipped: {SOURCE_VAR} is not set");
        return;
    };
    let source_ref = std::env::var(REF_VAR).unwrap_or_else(|_| "HEAD".to_owned());
    let edit_file = std::env::var(EDIT_FILE_VAR).unwrap_or_else(|_| DEFAULT_EDIT_FILE.to_owned());
    let cache_priming = match std::env::var(CACHE_PRIMING_VAR).as_deref() {
        Err(_) => None,
        Ok("on") => Some(true),
        Ok("off") => Some(false),
        Ok(other) => panic!("{CACHE_PRIMING_VAR}={other}: say on or off"),
    };
    // Checked before the run, so a refused path costs no measure.
    let keep = std::env::var(KEEP_DB_VAR).ok().map(Utf8PathBuf::from);
    if let Some(keep) = &keep
        && let Some(refusal) = keep_db_refusal(keep, keep.as_std_path().symlink_metadata().is_ok())
    {
        panic!("{refusal}");
    }
    // The language servers build into the scratch folder, so a caller can put
    // it on a build volume rather than the system temp folder.
    let scratch = match std::env::var(SCRATCH_PARENT_VAR) {
        Ok(parent) => tempfile::tempdir_in(parent),
        Err(_) => tempfile::tempdir(),
    }
    .expect("scratch dir");
    let base = Utf8PathBuf::from_path_buf(scratch.path().to_path_buf()).expect("utf8 scratch dir");
    println!(
        "MEASURE config source={source} ref={source_ref} cache_priming={cache_priming:?} \
         scratch={base}"
    );
    let no_hooks = base.join("no-hooks");
    let repo = base.join("repo");
    let workspaces = base.join("lsp-workspaces");
    let blobs_root = base.join("blobs");
    for dir in [&no_hooks, &workspaces, &blobs_root] {
        std::fs::create_dir_all(dir).expect("scratch subdir");
    }
    git(
        &base,
        &no_hooks,
        &[
            "clone",
            "--no-hardlinks",
            "--quiet",
            source.as_str(),
            repo.as_str(),
        ],
    )
    .expect("clone the source repository");
    git(
        &repo,
        &no_hooks,
        &["switch", "--quiet", "-c", BRANCH, source_ref.as_str()],
    )
    .expect("switch the clone to the measure branch");
    for (key, value) in [
        ("user.name", "hylla-measure"),
        ("user.email", "measure@hylla.invalid"),
        ("commit.gpgsign", "false"),
    ] {
        git(&repo, &no_hooks, &["config", key, value]).expect("local git config");
    }
    assert!(
        repo.join(&edit_file).is_file(),
        "{EDIT_FILE_VAR}={edit_file} is no file in the clone of {source}"
    );

    let storage = SqliteStorage::open_local(base.join("measure.db"))
        .await
        .expect("open the scratch store");
    storage.ensure_schema().await.expect("ensure_schema");

    // The shipped declarations, translated the way every host translates them;
    // only rust-analyzer's cache priming is set when the caller names it.
    let declarations = hylla_settings::shipped_lsp_declarations().expect("shipped lsp seed");
    let root_markers: Vec<(String, Vec<String>)> = declarations
        .iter()
        .filter_map(|d| Some((d.language().to_owned(), d.root_markers()?.to_vec())))
        .collect();
    let shipped_pool = hylla_settings::shipped_lsp_session_pool().expect("shipped pool seed");
    let policy = SessionPoolPolicy {
        idle_timeout: KEEP_FOR,
        max_idle: shipped_pool.max_idle_sessions as usize,
        query_parallelism: shipped_pool.query_parallelism,
        query_in_flight: shipped_pool.query_in_flight,
    };
    let servers = LanguageServers::new(declarations.iter().map(|d| {
        let candidates = d
            .candidates()
            .iter()
            .map(|declared| {
                let mut declared = declared.clone();
                if let Some(enable) = cache_priming {
                    set_cache_priming(&mut declared, enable);
                }
                if declared.command == "rust-analyzer" {
                    println!(
                        "MEASURE rust-analyzer initialization_options={}",
                        declared
                            .initialization_options
                            .as_ref()
                            .map_or_else(|| "null".to_owned(), ToString::to_string)
                    );
                }
                server_candidate(&declared)
            })
            .collect();
        (d.language().to_owned(), candidates)
    }))
    .with_language_requirements(
        hylla_settings::shipped_language_requirements().expect("shipped language requirements"),
    )
    .with_root_markers(root_markers)
    .in_workspace_root(workspaces.clone())
    .with_session_bounds(session_bounds(
        &hylla_settings::shipped_lsp_session_bounds().expect("shipped bounds seed"),
    ))
    .with_session_pool_policy(policy);

    let pool = LspSessionPool::new();
    let pipeline = declared(
        Pipeline::new(storage, None, FsBlobStore::new(blobs_root.clone()))
            .with_language_servers(servers)
            .with_session_pool(pool.clone()),
    );
    let artifact = ArtifactRef::new("measure/kept-servers", BRANCH).expect("artifact");

    let mut seen = Seen::default();
    let outcome = measure(
        &pipeline, &pool, &repo, &no_hooks, &artifact, &edit_file, &mut seen,
    )
    .await;

    // The children seen so far are joined by any a server started since its
    // last ingest, read while the servers still run.
    let table = process_table();
    let server_pids: Vec<u32> = seen.servers.iter().map(|(pid, _)| *pid).collect();
    let late = descendants(&table, &server_pids);
    seen.descendants.extend(late);

    for warm in pool.warm() {
        warn_close_failures(pool.close_root(&warm.key.source_root).await);
    }
    drop(pipeline);
    drop(pool);
    // A closed server and its children get one fixed time to exit; whatever
    // still runs after it is a survivor.
    tokio::time::sleep(EXIT_LOOK).await;
    let table = process_table();
    let alive = |(pid, program): &(u32, String)| {
        table
            .get(pid)
            .is_some_and(|(_, running)| running == program)
    };
    let survivors: Vec<&(u32, String)> = seen.servers.iter().filter(|s| alive(s)).collect();
    let children_alive: Vec<&(u32, String)> =
        seen.descendants.iter().filter(|d| alive(d)).collect();
    println!(
        "MEASURE after_close look_s={} servers_seen={} servers_alive={} descendants_seen={} \
         descendants_alive={}",
        EXIT_LOOK.as_secs(),
        seen.servers.len(),
        survivors.len(),
        seen.descendants.len(),
        children_alive.len(),
    );
    for (pid, program) in &survivors {
        println!("MEASURE SURVIVOR server pid={pid} program={program}");
    }
    for (pid, program) in &children_alive {
        println!("MEASURE SURVIVOR descendant pid={pid} program={program}");
    }
    if let Some(keep) = &keep {
        keep_db(&base.join("measure.db"), keep);
    }
    drop(scratch);

    let failed = outcome.unwrap_or_else(|e| panic!("{e}"));
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert!(
        survivors.is_empty(),
        "language servers outlived the closed pool: {survivors:?}"
    );
}
