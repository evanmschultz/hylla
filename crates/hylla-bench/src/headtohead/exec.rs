//! Drives both systems over the key and writes the run directory.
//!
//! The tree both systems see is pinned by the graphify graph's own `built_at_commit`: the
//! graph cannot be rebuilt at another commit by this harness, so Hylla ingests a `git
//! archive` of that exact commit rather than whatever the working tree holds.

use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use hylla_config::DATA_DIR_VAR;
use serde::Serialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::{
    ArmOutcome, Key, Page, Projected, fill_keyword, fill_vector, graphify_hits, hylla_hit_file,
    project,
};
use crate::{BenchError, GitRecord, Hardware, InputRecord, provenance, sha256_hex};

pub const MANIFEST_FILE: &str = "manifest.json";
pub const RESULTS_FILE: &str = "results.json";
pub const TABLE_FILE: &str = "table.md";

const HYLLA_BRANCH: &str = "main";
/// Arms in table order; the two Hylla arms share one ingest.
const GRAPHIFY: &str = "graphify";
const HYLLA_KEYWORD: &str = "hylla-keyword";
const HYLLA_VECTOR: &str = "hylla-vector";

#[derive(Debug, thiserror::Error)]
pub enum H2hError {
    #[error(transparent)]
    Bench(#[from] BenchError),
    #[error("graph {path}: {reason}")]
    Graph { path: PathBuf, reason: String },
    #[error("{what}: {reason}")]
    Command { what: String, reason: String },
    #[error("{0} already exists; a run never reuses or overwrites a directory")]
    Exists(PathBuf),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> H2hError + '_ {
    move |source| H2hError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Everything a run consumes. No field has a default: a benchmark whose knobs were
/// chosen by the harness measures the harness's choice, not the user's.
#[derive(Debug, Clone, Serialize)]
pub struct H2hConfig {
    pub name: String,
    pub queries: PathBuf,
    pub qrels: PathBuf,
    /// Git repository holding the graph's commit.
    pub repo: PathBuf,
    pub graph: PathBuf,
    pub graphify_bin: PathBuf,
    /// graphify's token budget; it truncates the node list it prints past this.
    pub graphify_budget: u32,
    pub depth: usize,
    pub metrics: Vec<String>,
    pub run_dir: PathBuf,
    /// Fresh directory for the extracted tree and Hylla's data dir.
    pub work_dir: PathBuf,
    pub step_timeout: Duration,
    pub ingest_timeout: Duration,
    pub hylla_bin: Option<PathBuf>,
    /// JSON object of settings rows, key to row, declaring `models.embed_content` and its
    /// provider. The only route source: the harness never picks a provider, model or
    /// dimension.
    pub hylla_embed_rows: Option<PathBuf>,
    pub artifact_id: String,
    /// Artifact type the Hylla ingest declares.
    pub hylla_type: String,
    /// Prompt set the Hylla ingest declares.
    pub hylla_prompt_profile: String,
    /// Patterns the Hylla ingest leaves out.
    pub hylla_ignore: Vec<String>,
}

#[derive(Debug, Serialize)]
struct Manifest {
    started_at: String,
    config: H2hConfig,
    tree_commit: String,
    tree_files: usize,
    graph: InputRecord,
    graphify_version: String,
    hylla: Option<HyllaRecord>,
    queries: InputRecord,
    qrels: InputRecord,
    hardware: Hardware,
    /// The harness's own code.
    harness_git: GitRecord,
}

#[derive(Debug, Serialize)]
struct HyllaRecord {
    bin: InputRecord,
    version: String,
    embed_rows: Option<InputRecord>,
}

pub struct H2hOutcome {
    pub run_dir: PathBuf,
    pub table: String,
    /// Arms that could not run, with the real error.
    pub blocked: Vec<(String, String)>,
}

fn read(path: &Path) -> Result<Vec<u8>, H2hError> {
    std::fs::read(path).map_err(io_err(path))
}

fn record(path: &Path) -> Result<InputRecord, H2hError> {
    let path = std::fs::canonicalize(path).map_err(io_err(path))?;
    Ok(InputRecord {
        sha256: sha256_hex(&read(&path)?),
        path,
    })
}

fn write(path: &Path, body: impl AsRef<[u8]>) -> Result<(), H2hError> {
    std::fs::write(path, body).map_err(io_err(path))
}

fn create_fresh(dir: &Path) -> Result<(), H2hError> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    std::fs::create_dir(dir).map_err(|source| {
        if source.kind() == std::io::ErrorKind::AlreadyExists {
            H2hError::Exists(dir.to_path_buf())
        } else {
            H2hError::Io {
                path: dir.to_path_buf(),
                source,
            }
        }
    })
}

fn utf8(p: &Path) -> Result<&str, H2hError> {
    p.to_str().ok_or_else(|| H2hError::Command {
        what: "path".into(),
        reason: format!("{} is not UTF-8", p.display()),
    })
}

struct Captured {
    status: Option<ExitStatus>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl Captured {
    fn ok(&self) -> bool {
        self.status.is_some_and(|s| s.success())
    }

    /// The real error for a failed step: exit status (or the timeout) plus stderr.
    fn failure(&self, what: &str, timeout: Duration) -> String {
        let status = match self.status {
            Some(s) => format!("exited {s}"),
            None => format!("killed after the declared {}s timeout", timeout.as_secs()),
        };
        format!(
            "{what} {status}; stderr: {}",
            String::from_utf8_lossy(&self.stderr).trim()
        )
    }
}

fn drain(mut r: impl Read + Send + 'static) -> JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        // A read error ends the capture early; what was read is still the evidence.
        let _ = r.read_to_end(&mut buf);
        buf
    })
}

/// A hung child is a silent failure, so every subprocess runs under a declared bound and
/// is killed past it.
fn run_bounded(cmd: &mut Command, timeout: Duration, what: &str) -> Result<Captured, H2hError> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| H2hError::Command {
            what: what.into(),
            reason: format!("spawn: {e}"),
        })?;
    let out = drain(child.stdout.take().expect("stdout piped"));
    let err = drain(child.stderr.take().expect("stderr piped"));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if Instant::now() >= deadline => {
                // Kill can race a natural exit; wait() below reaps either way.
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                return Err(H2hError::Command {
                    what: what.into(),
                    reason: format!("wait: {e}"),
                });
            }
        }
    };
    Ok(Captured {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

fn checked(cmd: &mut Command, timeout: Duration, what: &str) -> Result<Vec<u8>, H2hError> {
    let c = run_bounded(cmd, timeout, what)?;
    if !c.ok() {
        return Err(H2hError::Command {
            what: what.into(),
            reason: c.failure(what, timeout),
        });
    }
    Ok(c.stdout)
}

fn graph_commit(graph: &Path) -> Result<String, H2hError> {
    let bad = |reason: String| H2hError::Graph {
        path: graph.to_path_buf(),
        reason,
    };
    let v: Value =
        serde_json::from_slice(&read(graph)?).map_err(|e| bad(format!("not JSON: {e}")))?;
    let commit = v["built_at_commit"].as_str().ok_or_else(|| {
        bad("no top-level `built_at_commit`; the tree it indexed is unknown".into())
    })?;
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad(format!("built_at_commit {commit:?} is not a full sha")));
    }
    Ok(commit.to_string())
}

fn inventory(repo: &str, commit: &str, timeout: Duration) -> Result<HashSet<String>, H2hError> {
    let out = checked(
        Command::new("git").args(["-C", repo, "ls-tree", "-r", "-z", "--name-only", commit]),
        timeout,
        "git ls-tree",
    )?;
    Ok(out
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect())
}

fn first_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .to_string()
}

/// Runs the head-to-head. Every input is validated before the run directory is created;
/// an arm that cannot run is recorded as BLOCKED with its real error and the others still
/// score, so one missing declaration never hides the rest of the evidence.
pub fn run(config: &H2hConfig) -> Result<H2hOutcome, H2hError> {
    let t = config.step_timeout;
    let repo = utf8(&config.repo)?.to_string();
    let metric_specs = super::parse_metrics(&config.metrics, config.depth)?;
    let commit = graph_commit(&config.graph)?;
    checked(
        Command::new("git").args([
            "-C",
            &repo,
            "cat-file",
            "-e",
            &format!("{commit}^{{commit}}"),
        ]),
        t,
        "git cat-file (graph commit present in repo)",
    )?;
    let files = inventory(&repo, &commit, t)?;
    let is_file = |p: &str| files.contains(p);
    let queries_bytes = read(&config.queries)?;
    let qrels_bytes = read(&config.qrels)?;
    let text = |p: &Path, b: &[u8]| {
        String::from_utf8(b.to_vec()).map_err(|e| H2hError::Io {
            path: p.to_path_buf(),
            source: std::io::Error::new(std::io::ErrorKind::InvalidData, e),
        })
    };
    let key = Key::parse(
        &config.queries,
        &text(&config.queries, &queries_bytes)?,
        &config.qrels,
        &text(&config.qrels, &qrels_bytes)?,
        is_file,
    )?;
    let graphify_version = first_line(&checked(
        Command::new(&config.graphify_bin).arg("--version"),
        t,
        "graphify --version",
    )?);
    let hylla_record = match &config.hylla_bin {
        Some(bin) => Some(HyllaRecord {
            bin: record(bin)?,
            version: first_line(&checked(
                Command::new(bin).arg("--version"),
                t,
                "hylla --version",
            )?),
            embed_rows: config.hylla_embed_rows.as_deref().map(record).transpose()?,
        }),
        None => None,
    };
    let started_at = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|e| H2hError::Command {
            what: "clock".into(),
            reason: e.to_string(),
        })?;
    let manifest = Manifest {
        started_at,
        config: config.clone(),
        tree_commit: commit.clone(),
        tree_files: files.len(),
        graph: record(&config.graph)?,
        graphify_version,
        hylla: hylla_record,
        queries: record(&config.queries)?,
        qrels: record(&config.qrels)?,
        hardware: provenance::hardware()?,
        harness_git: provenance::git(&config.repo)?,
    };

    if config.work_dir.exists() {
        return Err(H2hError::Exists(config.work_dir.clone()));
    }
    create_fresh(&config.run_dir)?;
    let raw = config.run_dir.join("raw");
    write(&config.run_dir.join(MANIFEST_FILE), pretty(&manifest))?;

    let graphify = graphify_arm(config, &key, &raw, is_file);
    let (keyword, vector) = hylla_arms(config, &key, &raw, &commit, &files);
    let arms: Vec<(String, ArmOutcome)> = [
        (GRAPHIFY, graphify),
        (HYLLA_KEYWORD, keyword),
        (HYLLA_VECTOR, vector),
    ]
    .into_iter()
    .map(|(name, answers)| {
        let outcome = match answers {
            Ok(Answered { answers, notes }) => {
                match super::score_arm(&key, &answers, &metric_specs) {
                    Ok(scores) => ArmOutcome::Scored {
                        scores,
                        answers,
                        notes,
                    },
                    Err(reason) => ArmOutcome::Blocked { reason },
                }
            }
            Err(reason) => ArmOutcome::Blocked { reason },
        };
        (name.to_string(), outcome)
    })
    .collect();

    let table = super::render_table(&key, &metric_specs, &arms);
    write(&config.run_dir.join(RESULTS_FILE), pretty(&arms))?;
    write(&config.run_dir.join(TABLE_FILE), &table)?;
    let blocked = arms
        .iter()
        .filter_map(|(n, o)| match o {
            ArmOutcome::Blocked { reason } => Some((n.clone(), reason.clone())),
            ArmOutcome::Scored { .. } => None,
        })
        .collect();
    Ok(H2hOutcome {
        run_dir: config.run_dir.clone(),
        table,
        blocked,
    })
}

/// An arm's answers plus the per-query facts a score alone would hide.
#[derive(Default)]
struct Answered {
    answers: BTreeMap<String, Projected>,
    notes: Vec<String>,
}

type Answers = Result<Answered, String>;

fn graphify_arm(
    config: &H2hConfig,
    key: &Key,
    raw: &Path,
    is_file: impl Fn(&str) -> bool + Copy,
) -> Answers {
    let dir = raw.join(GRAPHIFY);
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let mut answered = Answered::default();
    for q in &key.queries {
        let c = run_bounded(
            Command::new(&config.graphify_bin)
                .arg("query")
                .arg(&q.text)
                .arg("--graph")
                .arg(&config.graph)
                .arg("--budget")
                .arg(config.graphify_budget.to_string()),
            config.step_timeout,
            "graphify query",
        )
        .map_err(|e| e.to_string())?;
        let path = dir.join(format!("{}.stdout", q.id));
        std::fs::write(&path, &c.stdout).map_err(|e| format!("write {}: {e}", path.display()))?;
        if !c.ok() {
            return Err(c.failure(&format!("graphify query {}", q.id), config.step_timeout));
        }
        let hits = graphify_hits(&String::from_utf8_lossy(&c.stdout), is_file);
        let projected = project(&hits);
        if projected.files.len() < config.depth {
            answered.notes.push(format!(
                "{}: printed {} distinct files under --budget {}, short of depth {}",
                q.id,
                projected.files.len(),
                config.graphify_budget,
                config.depth
            ));
        }
        answered.answers.insert(q.id.clone(), projected);
    }
    Ok(answered)
}

fn hylla_arms(
    config: &H2hConfig,
    key: &Key,
    raw: &Path,
    commit: &str,
    files: &HashSet<String>,
) -> (Answers, Answers) {
    match hylla_prepare(config, raw, commit) {
        Err(reason) => (Err(reason.clone()), Err(reason)),
        Ok(prepared) => hylla_search_all(config, key, raw, &prepared, files),
    }
}

struct Prepared {
    bin: PathBuf,
    /// The data root every Hylla process of this run is started on.
    data: PathBuf,
    tree_root: String,
}

/// Extracts the pinned tree and ingests it into a fresh data dir under `work_dir`.
fn hylla_prepare(config: &H2hConfig, raw: &Path, commit: &str) -> Result<Prepared, String> {
    let bin = config
        .hylla_bin
        .clone()
        .ok_or("no --hylla-bin given; the Hylla arms did not run")?;
    let embed = config.hylla_embed_rows.as_deref().ok_or(
        "no embedding route declared: pass --hylla-embed-rows <json> mapping \
         `models.embed_content` (model, embedding_dim, max_input_tokens, tokenizer, \
         fallback_policy) and its `providers.<name>` route to their rows; the harness never \
         chooses one",
    )?;
    let work = &config.work_dir;
    create_fresh(work).map_err(|e| e.to_string())?;
    let tree = work.join("tree");
    let tar = work.join("tree.tar");
    let s = |p: &Path| utf8(p).map(str::to_string).map_err(|e| e.to_string());
    let t = config.step_timeout;
    checked(
        Command::new("git").args([
            "-C",
            &s(&config.repo)?,
            "archive",
            "--format=tar",
            "-o",
            &s(&tar)?,
            commit,
        ]),
        t,
        "git archive",
    )
    .map_err(|e| e.to_string())?;
    std::fs::create_dir(&tree).map_err(|e| format!("create {}: {e}", tree.display()))?;
    checked(
        Command::new("tar").args(["-xf", &s(&tar)?, "-C", &s(&tree)?]),
        t,
        "tar -x",
    )
    .map_err(|e| e.to_string())?;
    let tree = std::fs::canonicalize(&tree).map_err(|e| format!("canonicalize tree: {e}"))?;

    // Each declared row is stored through `hylla settings set`, the operator's own path, so
    // a row the binary would refuse fails the run here, naming the row.
    let declared =
        std::fs::read_to_string(embed).map_err(|e| format!("read {}: {e}", embed.display()))?;
    let rows: serde_json::Map<String, Value> = serde_json::from_str(&declared)
        .map_err(|e| format!("{}: not a JSON object of rows: {e}", embed.display()))?;
    let data = work.join("data");
    for (key, row) in &rows {
        checked(
            Command::new(&bin).env(DATA_DIR_VAR, &data).args([
                "settings",
                "set",
                key,
                &row.to_string(),
            ]),
            t,
            "hylla settings set",
        )
        .map_err(|e| format!("{key}: {e}"))?;
    }

    let dir = raw.join("hylla");
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let mut ingest = Command::new(&bin);
    ingest
        .env(DATA_DIR_VAR, &data)
        .arg("--json")
        .args(["ingest", "repo"])
        .arg(&tree)
        .args(["--mode", "embeddings", "--artifact-id", &config.artifact_id])
        .args(["--branch", HYLLA_BRANCH])
        .args(["--type", &config.hylla_type])
        .args(["--prompt-profile", &config.hylla_prompt_profile]);
    for pattern in &config.hylla_ignore {
        ingest.args(["--ignore", pattern]);
    }
    let c = run_bounded(&mut ingest, config.ingest_timeout, "hylla ingest")
        .map_err(|e| e.to_string())?;
    for (name, bytes) in [("ingest.stdout", &c.stdout), ("ingest.stderr", &c.stderr)] {
        let p = dir.join(name);
        std::fs::write(&p, bytes).map_err(|e| format!("write {}: {e}", p.display()))?;
    }
    if !c.ok() {
        return Err(c.failure("hylla ingest", config.ingest_timeout));
    }
    Ok(Prepared {
        bin,
        data,
        tree_root: s(&tree)?,
    })
}

struct Serve {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    next_id: u64,
    timeout: Duration,
}

impl Serve {
    fn start(p: &Prepared, timeout: Duration) -> Result<Self, String> {
        let mut child = Command::new(&p.bin)
            .env(DATA_DIR_VAR, &p.data)
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn hylla serve: {e}"))?;
        let stdin = child.stdin.take().expect("stdin piped");
        let stdout = child.stdout.take().expect("stdout piped");
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut s = Self {
            child,
            stdin,
            lines,
            next_id: 1,
            timeout,
        };
        s.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "hylla-h2h", "version": env!("CARGO_PKG_VERSION")},
            }),
        )?;
        s.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;
        Ok(s)
    }

    fn send(&mut self, v: &Value) -> Result<(), String> {
        writeln!(self.stdin, "{v}")
            .and_then(|()| self.stdin.flush())
            .map_err(|e| format!("write to hylla serve: {e}"))
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let deadline = Instant::now() + self.timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = match self.lines.recv_timeout(left) {
                Ok(l) => l,
                Err(RecvTimeoutError::Timeout) => {
                    return Err(format!(
                        "hylla serve gave no response to {method} within the declared {}s",
                        self.timeout.as_secs()
                    ));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(format!(
                        "hylla serve closed stdout before answering {method}"
                    ));
                }
            };
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                return Err(format!("hylla serve printed non-JSON on stdout: {line}"));
            };
            if v["id"].as_u64() == Some(id) {
                if !v["error"].is_null() {
                    return Err(format!(
                        "{method} returned a JSON-RPC error: {}",
                        v["error"]
                    ));
                }
                return Ok(v["result"].clone());
            }
        }
    }

    /// Returns the tool's JSON output and its raw result.
    fn search(&mut self, args: Value) -> Result<(Value, Value), String> {
        let result = self.request(
            "tools/call",
            json!({"name": "hylla_search", "arguments": args}),
        )?;
        let text = result["content"]
            .as_array()
            .and_then(|c| c.iter().find_map(|b| b["text"].as_str()))
            .ok_or_else(|| format!("hylla_search result carried no text block: {result}"))?;
        if result["isError"] == Value::Bool(true) {
            return Err(format!("hylla_search reported an error: {text}"));
        }
        let out: Value = serde_json::from_str(text)
            .map_err(|e| format!("hylla_search output is not JSON ({e}): {text}"))?;
        Ok((out, result))
    }
}

impl Drop for Serve {
    fn drop(&mut self) {
        // Serve exits on stdin EOF; kill covers a server that does not.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn hylla_search_all(
    config: &H2hConfig,
    key: &Key,
    raw: &Path,
    p: &Prepared,
    files: &HashSet<String>,
) -> (Answers, Answers) {
    let mut serve = match Serve::start(p, config.step_timeout) {
        Ok(s) => s,
        Err(e) => return (Err(e.clone()), Err(e)),
    };
    let prefix = format!("{}@{HYLLA_BRANCH}/", config.artifact_id);
    let is_file = |f: &str| files.contains(f);
    let resolve = |id: &str| hylla_hit_file(id, &prefix, &p.tree_root, is_file);
    let mut run_arm = |arm: &str, vector: bool| -> Answers {
        let dir = raw.join(arm);
        std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let mut answered = Answered::default();
        for q in &key.queries {
            let mut pages = Vec::new();
            let mut call = |mode: Option<usize>, cursor: Option<&str>| {
                let mut args = json!({
                    "query": q.text,
                    "artifact_id": config.artifact_id,
                    "branch": HYLLA_BRANCH,
                    "version_pin": "@LATEST",
                    "reinforce": false,
                });
                if let Some(k) = mode {
                    args["mode"] = json!({ "k": k });
                }
                if let Some(c) = cursor {
                    args["cursor"] = json!(c);
                }
                let (out, result) = serve.search(args)?;
                pages.push(result);
                let items = out["items"]
                    .as_array()
                    .ok_or_else(|| format!("hylla_search output has no items array: {out}"))?;
                Ok::<_, String>(Page {
                    ids: items
                        .iter()
                        .filter_map(|i| i["id"].as_str().map(str::to_string))
                        .collect(),
                    next_cursor: out["next_cursor"].as_str().map(str::to_string),
                })
            };
            let fill = if vector {
                fill_vector(config.depth, resolve, |k| {
                    call(Some(k), None).map(|p| p.ids)
                })
            } else {
                fill_keyword(config.depth, resolve, |c| call(None, c))
            };
            let path = dir.join(format!("{}.json", q.id));
            let record = match &fill {
                Ok(f) => json!({"fill": f, "pages": pages}),
                Err(e) => json!({"error": e, "pages": pages}),
            };
            std::fs::write(&path, pretty(&record))
                .map_err(|e| format!("write {}: {e}", path.display()))?;
            let fill = fill.map_err(|e| format!("query {}: {e}", q.id))?;
            if fill.exhausted {
                answered.notes.push(format!(
                    "{}: results exhausted at {} distinct files, short of depth {}",
                    q.id,
                    fill.projected.files.len(),
                    config.depth
                ));
            }
            if let Some(k) = fill.k.filter(|&k| k > config.depth) {
                answered.notes.push(format!(
                    "{}: k grown to {k} to reach {} distinct files",
                    q.id,
                    fill.projected.files.len()
                ));
            }
            answered.answers.insert(q.id.clone(), fill.projected);
        }
        Ok(answered)
    };
    let keyword = run_arm(HYLLA_KEYWORD, false);
    let vector = run_arm(HYLLA_VECTOR, true);
    (keyword, vector)
}

/// These records hold only strings, numbers, maps and JSON values, for which serde_json
/// serialization has no failure path.
fn pretty<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).expect("plain-data record serializes")
}
