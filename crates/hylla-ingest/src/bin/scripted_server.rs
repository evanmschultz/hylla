//! A scripted language server for this crate's tests. It speaks LSP over
//! stdio, loads for a declared time, and answers from the text the client
//! opened, so a test decides exactly what a server says and when.
//!
//! Built only with `test-doubles`, which this crate turns on for its own test
//! targets alone, so no shipped build compiles it.
//!
//! ```text
//! hylla-ingest-scripted-server LOAD_MS [MUTE [RELOAD_MS [RELOAD_ON [RELOAD_AT]]]] [OPTION VALUE]...
//! hylla-ingest-scripted-server relay [--when TEXT] [--say NOTES] -- PROGRAM [ARG]...
//! ```
//!
//! The server, like rust-analyzer, resolves a declaration to itself and
//! answers every outgoing-calls question empty until its load ends. It finds
//! a declaration by its NAME in the opened text (`fn NAME(`), so a space
//! before the paren hides one from it. It reports its load as
//! `experimental/serverStatus` only when the client's `initialize` asks for
//! that notification. It answers an unknown request with a null result and
//! ends at `exit` or when its input closes.
//!
//! Declared NAME-KEYED answers (`--calls`, `--implementations`,
//! `--resolve`) make the server read the project as a loaded server does:
//! the files the client opened, and every source file under the workspace root
//! it was given. A name then resolves to its declaration (a keyword such as
//! `fn`, `function`, `class`, `trait` or `const` before it, a Go method's
//! receiver, or a class method's place first on its line), in the asked file
//! first, then in the other files in path order; a name declared nowhere
//! resolves to itself, and `mod NAME;` to the module's file. A call made
//! inside a function or class declared within the caller is that
//! declaration's, not the caller's. A test states there what the real server
//! answers, beside the assertion that relies on it. Declared answers are a
//! loaded server's: until a declared load (`LOAD_MS` above zero) ends, a
//! declaration resolves to itself alone and no use elsewhere, call or
//! implementation is named, and a declared reload empties
//! `prepareCallHierarchy` again. A name in those tables is a bare `NAME` or `PATH#NAME`, PATH relative
//! to the workspace root.
//!
//! `--log PATH` appends one JSON line per message the server reads, in order:
//! its method, id, document and position.
//!
//! `--hold HOLD` holds back the replies to one method's requests, those asked
//! on a line holding a text, and writes each declared group of them together
//! once the group is full: a test then knows those requests were outstanding
//! at once, whatever the machine's timing. A group is written last-read
//! first, so a client that paired replies by arrival instead of by id would
//! pair them wrongly. The log gains one `{"released": [ID, ...]}` line per
//! group, its ids in the order written.
//!
//! `--expand EXPAND` holds back the reply to the first request of one method
//! asked on a line holding a text, as rust-analyzer holds an ask into a big
//! macro call while it expands the call. The reply is written once the server
//! has read a declared count of further requests with no document message
//! (`didOpen`, `didChange`, `didClose`) among them: each document message
//! starts the count over, as each change makes rust-analyzer start the
//! expansion over. The log gains one `{"restarted": ID}` line per start over
//! and one `{"released": [ID]}` line when the reply is written.
//!
//! `relay` runs PROGRAM, passes both streams through, and sends NOTES after
//! each message of PROGRAM's that holds TEXT, as gopls says more after its load.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

/// What one run of the server is told on its command line.
#[derive(Debug, Clone, PartialEq)]
struct Script {
    /// How long the load takes once it starts.
    load: Duration,
    /// The request method never answered; empty mutes nothing.
    mute: String,
    /// How long the one reload takes: rust-analyzer reloading its workspace
    /// mid-pass. Zero: the server never reloads, and answers
    /// `prepareCallHierarchy` whether or not its load has ended.
    reload: Duration,
    /// The request that starts the reload: its method, and text its asked
    /// line must hold (empty: any line), so one pass's question starts it and
    /// no earlier pass's does.
    reload_on: String,
    reload_at: String,
    /// The message whose first arrival starts the load, so a test can order
    /// the load after something the client does.
    load_on: String,
    /// Notifications, each `{"method", "params"}`, sent in order once the load
    /// ends, as gopls says more after its own load message.
    after_load: Vec<Value>,
    /// The request answered with an error instead: its method (empty: none)
    /// and the text its asked line must hold (empty: any line).
    refuse_on: String,
    refuse_at: String,
    /// The error message of that refusal.
    refuse_with: String,
    /// The declared name-keyed answers; `None` keeps the server to the opened
    /// text and its one `caller`.
    names: Option<Names>,
    /// The file each message read is logged to; empty logs nothing.
    log: String,
    /// The replies written a declared group at a time; `None` holds none.
    hold: Option<Hold>,
    /// The one reply held while a macro call expands; `None` holds none.
    expand: Option<Expand>,
}

/// Which reply stands for an ask into a big macro call, and how many
/// further requests, read with no document message among them, end its
/// expansion.
#[derive(Debug, Clone, PartialEq)]
struct Expand {
    /// The method of the request whose reply is held.
    method: String,
    /// Text the asked line must hold; empty: any line.
    at: String,
    /// How many further requests end the expansion; above zero.
    after: usize,
}

/// Which replies are held back, and how many are written together.
#[derive(Debug, Clone, PartialEq)]
struct Hold {
    /// The method of the requests whose replies are held.
    method: String,
    /// Text the asked line must hold; empty: any line.
    at: String,
    /// The size of each group, in order. A reply past the last group is
    /// written at once, so the requests a test does not count never wait.
    groups: Vec<usize>,
}

/// What a loaded server would answer, declared by name.
#[derive(Debug, Clone, Default, PartialEq)]
struct Names {
    /// Each caller's callees, in the order the server names them.
    calls: BTreeMap<String, Vec<String>>,
    /// Each interface's or trait's implementors.
    implementations: BTreeMap<String, Vec<String>>,
    /// A use the server resolves to a declaration other than the first of
    /// its name: text the asked line holds, and that declaration.
    resolve: BTreeMap<String, String>,
    /// Additional definition targets for a use on a matching line.
    extra_definitions: BTreeMap<String, Vec<String>>,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            load: Duration::ZERO,
            mute: String::new(),
            reload: Duration::ZERO,
            reload_on: "textDocument/prepareCallHierarchy".to_owned(),
            reload_at: String::new(),
            load_on: "initialized".to_owned(),
            after_load: Vec::new(),
            refuse_on: String::new(),
            refuse_at: String::new(),
            refuse_with: "needed [compiler-tool] missing".to_owned(),
            names: None,
            log: String::new(),
            hold: None,
            expand: None,
        }
    }
}

type Setter = fn(&mut Script, String) -> Result<(), String>;

/// The positional arguments, in order. Only the first is required.
const POSITIONALS: &[(&str, Setter)] = &[
    ("LOAD_MS", |s, v| millis(&v).map(|d| s.load = d)),
    ("MUTE", |s, v| {
        s.mute = v;
        Ok(())
    }),
    ("RELOAD_MS", |s, v| millis(&v).map(|d| s.reload = d)),
    ("RELOAD_ON", |s, v| {
        s.reload_on = v;
        Ok(())
    }),
    ("RELOAD_AT", |s, v| {
        s.reload_at = v;
        Ok(())
    }),
];

/// The options, each followed by its value, anywhere on the line.
const OPTIONS: &[(&str, Setter)] = &[
    ("--after-load", |s, v| notes(&v).map(|n| s.after_load = n)),
    ("--load-on", |s, v| {
        s.load_on = v;
        Ok(())
    }),
    ("--refuse-on", |s, v| {
        s.refuse_on = v;
        Ok(())
    }),
    ("--refuse-at", |s, v| {
        s.refuse_at = v;
        Ok(())
    }),
    ("--refuse-with", |s, v| {
        s.refuse_with = v;
        Ok(())
    }),
    ("--calls", |s, v| {
        table(&v).map(|t| s.names.get_or_insert_default().calls = t)
    }),
    ("--implementations", |s, v| {
        table(&v).map(|t| s.names.get_or_insert_default().implementations = t)
    }),
    ("--extra-definitions", |s, v| {
        table(&v).map(|t| s.names.get_or_insert_default().extra_definitions = t)
    }),
    ("--resolve", |s, v| {
        serde_json::from_str(&v)
            .map(|t| s.names.get_or_insert_default().resolve = t)
            .map_err(|e| format!("{v:?} is no JSON object of strings: {e}"))
    }),
    ("--log", |s, v| {
        s.log = v;
        Ok(())
    }),
    ("--hold", |s, v| hold(&v).map(|h| s.hold = Some(h))),
    ("--expand", |s, v| expand(&v).map(|e| s.expand = Some(e))),
];

/// A JSON object `{"method", "at", "groups"}`: `at` may be left out, and
/// `groups` lists one size or more, none of them zero.
fn hold(value: &str) -> Result<Hold, String> {
    let hold: Value =
        serde_json::from_str(value).map_err(|e| format!("{value:?} is no JSON object: {e}"))?;
    if let Some(key) = hold.as_object().and_then(|keys| {
        keys.keys()
            .find(|key| !["method", "at", "groups"].contains(&key.as_str()))
    }) {
        return Err(format!("the hold {value} has an unknown key {key:?}"));
    }
    let method = hold["method"]
        .as_str()
        .ok_or_else(|| format!("the hold {value} names no method"))?;
    let at = match &hold["at"] {
        Value::Null => "",
        Value::String(at) => at,
        _ => return Err(format!("the hold {value} has an `at` that is no string")),
    };
    let groups = hold["groups"]
        .as_array()
        .and_then(|groups| {
            groups
                .iter()
                .map(|n| {
                    n.as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .filter(|&n| n > 0)
                })
                .collect::<Option<Vec<usize>>>()
        })
        .filter(|groups| !groups.is_empty())
        .ok_or_else(|| format!("the hold {value} declares no list of group sizes above zero"))?;
    Ok(Hold {
        method: method.to_owned(),
        at: at.to_owned(),
        groups,
    })
}

/// A JSON object `{"method", "at", "after"}`: `at` may be left out, and
/// `after` is a count above zero.
fn expand(value: &str) -> Result<Expand, String> {
    let expand: Value =
        serde_json::from_str(value).map_err(|e| format!("{value:?} is no JSON object: {e}"))?;
    if let Some(key) = expand.as_object().and_then(|keys| {
        keys.keys()
            .find(|key| !["method", "at", "after"].contains(&key.as_str()))
    }) {
        return Err(format!("the expansion {value} has an unknown key {key:?}"));
    }
    let method = expand["method"]
        .as_str()
        .ok_or_else(|| format!("the expansion {value} names no method"))?;
    let at = match &expand["at"] {
        Value::Null => "",
        Value::String(at) => at,
        _ => {
            return Err(format!(
                "the expansion {value} has an `at` that is no string"
            ));
        }
    };
    let after = expand["after"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|&n| n > 0)
        .ok_or_else(|| format!("the expansion {value} declares no count above zero"))?;
    Ok(Expand {
        method: method.to_owned(),
        at: at.to_owned(),
        after,
    })
}

/// A JSON object naming each key's list of names.
fn table(value: &str) -> Result<BTreeMap<String, Vec<String>>, String> {
    serde_json::from_str(value)
        .map_err(|e| format!("{value:?} is no JSON object of name lists: {e}"))
}

fn millis(value: &str) -> Result<Duration, String> {
    value
        .parse()
        .map(Duration::from_millis)
        .map_err(|e| format!("{value:?} is no count of milliseconds: {e}"))
}

/// A JSON array of `{"method", "params"}` notifications.
fn notes(value: &str) -> Result<Vec<Value>, String> {
    let notes: Vec<Value> =
        serde_json::from_str(value).map_err(|e| format!("{value:?} is no JSON array: {e}"))?;
    match notes.iter().find(|n| !n["method"].is_string()) {
        Some(bad) => Err(format!("the note {bad} names no method")),
        None => Ok(notes),
    }
}

fn parse(args: &[String]) -> Result<Script, String> {
    let mut script = Script::default();
    let mut positionals = POSITIONALS.iter();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if let Some((name, set)) = OPTIONS.iter().find(|(name, _)| name == arg) {
            let value = args.next().ok_or_else(|| format!("{name} takes a value"))?;
            set(&mut script, value.clone())?;
        } else if arg.starts_with("--") {
            return Err(format!("unknown option {arg}"));
        } else {
            let (_, set) = positionals
                .next()
                .ok_or_else(|| format!("one argument too many: {arg:?}"))?;
            set(&mut script, arg.clone())?;
        }
    }
    if positionals.len() == POSITIONALS.len() {
        return Err("LOAD_MS is required".to_owned());
    }
    if let Some(hold) = &script.hold
        && !script.mute.is_empty()
        && hold.method == script.mute
    {
        return Err(format!(
            "the hold's method {} is muted, so its groups never fill",
            hold.method
        ));
    }
    Ok(script)
}

/// What the server has been told and done so far.
#[derive(Default)]
struct State {
    docs: HashMap<String, String>,
    loading: bool,
    loaded: bool,
    reloading: bool,
    reports_status: bool,
    /// The workspace root `initialize` named, as a path.
    root: Option<PathBuf>,
    /// The replies of the declared hold's current group, in the order read.
    held: Vec<Value>,
    /// How many of the hold's groups have been written.
    released: usize,
    /// The expanding reply, and how many requests the server has read since
    /// it was held or last started over.
    expanding: Option<(Value, usize)>,
    /// Whether the declared expansion's request has been read.
    expanded: bool,
}

struct Server {
    script: Script,
    state: Mutex<State>,
    out: Mutex<Box<dyn Write + Send>>,
    log: Option<Mutex<File>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Appends `line` to `log` in one write, so two servers that share one log
/// file interleave whole lines, never parts of one.
fn log_line(log: &mut impl Write, line: &Value) -> io::Result<()> {
    log.write_all(format!("{line}\n").as_bytes())
}

impl Server {
    /// Handles one message; false once the client said `exit`.
    fn handle(self: &Arc<Self>, msg: &Value) -> io::Result<bool> {
        let method = msg.get("method").and_then(Value::as_str);
        let params = msg
            .get("params")
            .filter(|p| truthy(p))
            .cloned()
            .unwrap_or_else(|| json!({}));
        if let Some(log) = &self.log {
            let line = json!({
                "method": method,
                "id": msg.get("id"),
                "uri": params.pointer("/textDocument/uri").or_else(|| params.pointer("/item/uri")),
                "position": params.get("position"),
            });
            log_line(&mut *lock(log), &line)?;
        }
        if method == Some("exit") {
            return Ok(false);
        }
        if method == Some("initialize") {
            let mut state = lock(&self.state);
            state.reports_status = params
                .pointer("/capabilities/experimental/serverStatusNotification")
                .is_some_and(truthy);
            state.root = params["rootUri"].as_str().map(|uri| uri_path(uri).into());
        }
        if method == Some(self.script.load_on.as_str()) && !lock(&self.state).loading {
            lock(&self.state).loading = true;
            let server = Arc::clone(self);
            thread::spawn(move || server.load());
        }
        let closed = matches!(
            method,
            Some("textDocument/didClose" | "textDocument/didChange")
        );
        if closed || method == Some("textDocument/didOpen") {
            self.start_expansion_over()?;
        }
        if closed && self.script.names.is_some() {
            // Read from the workspace again until it is opened anew: a test
            // writes each change to disk, and this server applies no edit.
            if let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) {
                lock(&self.state).docs.remove(uri);
            }
        }
        if method == Some("textDocument/didOpen") {
            let doc = &params["textDocument"];
            if let (Some(uri), Some(text)) = (doc["uri"].as_str(), doc["text"].as_str()) {
                lock(&self.state)
                    .docs
                    .insert(uri.to_owned(), text.to_owned());
            }
        }
        let Some(id) = msg.get("id") else {
            return Ok(true);
        };
        let refused = !self.script.refuse_on.is_empty()
            && asks_at(
                method,
                &params,
                &self.script.refuse_on,
                &self.script.refuse_at,
                &lock(&self.state).docs,
            );
        if refused {
            let error = json!({"code": -32603, "message": self.script.refuse_with});
            self.reply(
                method,
                &params,
                json!({"jsonrpc": "2.0", "id": id, "error": error}),
            )?;
        } else if method != Some(self.script.mute.as_str()) {
            let reply = match self.answer(method, &params) {
                Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                // A declared answer the project cannot hold: said loudly, so the
                // test that declared it fails naming it.
                Err(message) => json!({"jsonrpc": "2.0", "id": id,
                                       "error": {"code": -32603, "message": message}}),
            };
            self.reply(method, &params, reply)?;
        }
        Ok(true)
    }

    /// Writes `reply` to a `method` request, unless the declared expansion
    /// or the declared hold takes it: under the hold it waits until its group
    /// is full, and the whole group is written last-read first, after one
    /// `released` line in the log.
    fn reply(&self, method: Option<&str>, params: &Value, reply: Value) -> io::Result<()> {
        let Some(reply) = self.expanding(method, params, reply) else {
            return Ok(());
        };
        self.held_or_written(method, params, reply)?;
        self.count_toward_expansion()
    }

    /// `reply`, unless it is the declared expansion's: then it is held, and
    /// `None`.
    fn expanding(&self, method: Option<&str>, params: &Value, reply: Value) -> Option<Value> {
        let Some(expand) = &self.script.expand else {
            return Some(reply);
        };
        let mut state = lock(&self.state);
        if state.expanded || !asks_at(method, params, &expand.method, &expand.at, &state.docs) {
            return Some(reply);
        }
        state.expanded = true;
        state.expanding = Some((reply, 0));
        None
    }

    /// A document message arrived: the expansion under way starts over.
    fn start_expansion_over(&self) -> io::Result<()> {
        let restarted = {
            let mut state = lock(&self.state);
            let Some((reply, read)) = state.expanding.as_mut() else {
                return Ok(());
            };
            *read = 0;
            reply["id"].clone()
        };
        if let Some(log) = &self.log {
            log_line(&mut *lock(log), &json!({"restarted": restarted}))?;
        }
        Ok(())
    }

    /// One more request was read while the expansion runs: once it has read
    /// its declared count, the held reply is written.
    fn count_toward_expansion(&self) -> io::Result<()> {
        let done = {
            let mut state = lock(&self.state);
            let after = self.script.expand.as_ref().map_or(0, |expand| expand.after);
            let Some((_, read)) = state.expanding.as_mut() else {
                return Ok(());
            };
            *read += 1;
            if *read < after {
                return Ok(());
            }
            state.expanding.take()
        };
        let Some((reply, _)) = done else {
            return Ok(());
        };
        if let Some(log) = &self.log {
            log_line(&mut *lock(log), &json!({"released": [&reply["id"]]}))?;
        }
        self.write(&reply)
    }

    /// Writes `reply`, or holds it as the declared hold says.
    fn held_or_written(
        &self,
        method: Option<&str>,
        params: &Value,
        reply: Value,
    ) -> io::Result<()> {
        let group = {
            let mut state = lock(&self.state);
            let size = self.script.hold.as_ref().and_then(|hold| {
                let size = hold.groups.get(state.released).copied()?;
                asks_at(method, params, &hold.method, &hold.at, &state.docs).then_some(size)
            });
            let Some(size) = size else {
                drop(state);
                return self.write(&reply);
            };
            state.held.push(reply);
            if state.held.len() < size {
                return Ok(());
            }
            state.released += 1;
            let mut group = std::mem::take(&mut state.held);
            group.reverse();
            group
        };
        if let Some(log) = &self.log {
            let ids: Vec<&Value> = group.iter().map(|reply| &reply["id"]).collect();
            log_line(&mut *lock(log), &json!({"released": ids}))?;
        }
        group.iter().try_for_each(|reply| self.write(reply))
    }

    fn answer(self: &Arc<Self>, method: Option<&str>, params: &Value) -> Result<Value, String> {
        if method == Some("initialize") {
            return Ok(json!({"capabilities": {
                "definitionProvider": true,
                "callHierarchyProvider": true,
                "implementationProvider": true,
                "typeHierarchyProvider": true,
                "hoverProvider": true,
            }}));
        }
        let reloads = !self.script.reload.is_zero();
        let starts_reload = {
            let mut state = lock(&self.state);
            let starts = reloads
                && !state.reloading
                && asks_at(
                    method,
                    params,
                    &self.script.reload_on,
                    &self.script.reload_at,
                    &state.docs,
                );
            if starts {
                state.reloading = true;
                state.loaded = false;
            }
            starts
        };
        if starts_reload {
            self.status(false);
            let server = Arc::clone(self);
            thread::spawn(move || server.reload());
        }
        let state = lock(&self.state);
        let uri = params
            .pointer("/textDocument/uri")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let text = state.docs.get(uri).map_or("", String::as_str);
        let line = position(params, "line");
        let character = position(params, "character");
        if let Some(names) = &self.script.names {
            if method == Some("textDocument/prepareCallHierarchy") && reloads && !state.loaded {
                return Ok(json!([]));
            }
            let project = Project::read(&state);
            if !state.loaded && !self.script.load.is_zero() {
                return Ok(project.unloaded(method, params));
            }
            return project.answer(names, method, params);
        }
        Ok(match method {
            Some("textDocument/definition") => {
                json!([{"uri": uri, "range": span(line, character, character)}])
            }
            Some("textDocument/prepareCallHierarchy") => {
                if reloads && !state.loaded {
                    return Ok(json!([]));
                }
                let name = name_at(text, line, character).unwrap_or_default();
                json!(
                    declaration(text, uri, &name)
                        .into_iter()
                        .collect::<Vec<_>>()
                )
            }
            Some("callHierarchy/outgoingCalls") => {
                let item = &params["item"];
                let item_uri = item["uri"].as_str().unwrap_or_default();
                let item_text = state.docs.get(item_uri).map_or("", String::as_str);
                if state.loaded && item["name"] == "caller" {
                    outgoing(item_text, item_uri)
                } else {
                    json!([])
                }
            }
            _ => Value::Null,
        })
    }

    /// The declared load: said not quiescent, then quiescent once it ends,
    /// then the declared notes.
    fn load(self: Arc<Self>) {
        self.status(false);
        thread::sleep(self.script.load);
        lock(&self.state).loaded = true;
        self.status(true);
        for note in &self.script.after_load {
            let note =
                json!({"jsonrpc": "2.0", "method": note["method"], "params": note["params"]});
            if self.write(&note).is_err() {
                return;
            }
        }
    }

    fn reload(self: Arc<Self>) {
        thread::sleep(self.script.reload);
        lock(&self.state).loaded = true;
        self.status(true);
    }

    fn status(&self, quiescent: bool) {
        if lock(&self.state).reports_status {
            // A write that fails here fails the main loop's next write too,
            // which ends the server.
            let _ = self.write(&json!({
                "jsonrpc": "2.0",
                "method": "experimental/serverStatus",
                "params": {"health": "ok", "quiescent": quiescent},
            }));
        }
    }

    fn write(&self, msg: &Value) -> io::Result<()> {
        let frame = frame(&serde_json::to_vec(msg)?);
        let mut out = lock(&self.out);
        out.write_all(&frame)?;
        out.flush()
    }
}

/// Python's truth: null, false, zero and empty values are false.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn position(params: &Value, field: &str) -> u64 {
    params["position"][field].as_u64().unwrap_or_default()
}

/// Whether a `method` request asks about a line holding `at` (any line when
/// `at` is empty).
fn asks_at(
    method: Option<&str>,
    params: &Value,
    on: &str,
    at: &str,
    docs: &HashMap<String, String>,
) -> bool {
    if method != Some(on) {
        return false;
    }
    if at.is_empty() {
        return true;
    }
    let uri = params
        .pointer("/textDocument/uri")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let text = docs.get(uri).map_or("", String::as_str);
    params["position"]["line"]
        .as_u64()
        .and_then(|line| text.split('\n').nth(usize::try_from(line).ok()?))
        .is_some_and(|line| line.contains(at))
}

fn span(line: impl Into<Value>, start: impl Into<Value>, end: impl Into<Value>) -> Value {
    let line = line.into();
    json!({"start": {"line": line.clone(), "character": start.into()},
           "end": {"line": line, "character": end.into()}})
}

/// The character column of byte `at` in `line`, as the opened text counts.
fn column(line: &str, at: usize) -> usize {
    line[..at].chars().count()
}

/// The call-hierarchy item of `fn NAME(` in `text`, if it declares one.
fn declaration(text: &str, uri: &str, name: &str) -> Option<Value> {
    let needle = format!("fn {name}(");
    text.split('\n').enumerate().find_map(|(number, line)| {
        let at = column(line, line.find(&needle)?) + 3;
        let here = span(number, at, at + name.chars().count());
        Some(json!({"name": name, "kind": 12, "uri": uri, "range": here, "selectionRange": here}))
    })
}

/// The word touching `character` on `line` of `text`.
fn name_at(text: &str, line: u64, character: u64) -> Option<String> {
    let line = text.split('\n').nth(usize::try_from(line).ok()?)?;
    word_at(line, usize::try_from(character).ok()?).map(|(_, word)| word)
}

/// `caller`'s one outgoing call: the first `callee()` outside a declaration.
fn outgoing(text: &str, uri: &str) -> Value {
    for (number, line) in text.split('\n').enumerate() {
        if let Some(at) = line.find("callee()").filter(|_| !line.contains("fn ")) {
            let at = column(line, at);
            return json!([{"to": declaration(text, uri, "callee"),
                           "fromRanges": [span(number, at, at + 6)]}]);
        }
    }
    json!([])
}

/// The words before a name that make it a declaration.
const KEYWORDS: &[&str] = &[
    "fn",
    "function",
    "func",
    "class",
    "interface",
    "trait",
    "struct",
    "enum",
    "type",
    "mod",
];

/// The keywords before a name that declare a function or a class: a body
/// whose calls a real server names as its own.
const BODIES: &[&str] = &["fn", "function", "func", "class"];

/// The words a class method's name may follow on its line.
const MODIFIERS: &[&str] = &[
    "public",
    "private",
    "protected",
    "static",
    "async",
    "readonly",
    "override",
    "abstract",
    "get",
    "set",
];

/// The words that open a block as a method opens its body, and declare
/// nothing.
const CONTROL: &[&str] = &["if", "for", "while", "switch", "catch", "with", "function"];

/// The source files a project walk reads, by extension.
const SOURCE: &[&str] = &["rs", "ts", "tsx", "js", "go"];

/// One declaration's name, where it stands.
#[derive(Debug, Clone, PartialEq)]
struct Decl {
    uri: String,
    line: usize,
    start: usize,
    name: String,
}

impl Decl {
    fn name_span(&self) -> Value {
        span(
            self.line,
            self.start,
            self.start + self.name.chars().count(),
        )
    }
}

/// The project as a loaded server reads it: every source file under the
/// workspace root and every document the client opened, the opened text
/// winning, by URI.
struct Project {
    root: Option<PathBuf>,
    files: BTreeMap<String, String>,
}

impl Project {
    fn read(state: &State) -> Self {
        let mut files = BTreeMap::new();
        if let Some(root) = &state.root {
            walk(root, &mut files);
        }
        for (uri, text) in &state.docs {
            files.insert(uri.clone(), text.clone());
        }
        Self {
            root: state.root.clone(),
            files,
        }
    }

    fn text(&self, uri: &str) -> &str {
        self.files.get(uri).map_or("", String::as_str)
    }

    /// `uri`'s path relative to the workspace root.
    fn relative(&self, uri: &str) -> String {
        let path = PathBuf::from(uri_path(uri));
        self.root
            .as_ref()
            .and_then(|root| path.strip_prefix(root).ok())
            .unwrap_or(&path)
            .to_string_lossy()
            .into_owned()
    }

    /// The first declaration of `name` in `uri`.
    fn declared_in(&self, uri: &str, name: &str) -> Option<Decl> {
        self.text(uri)
            .split('\n')
            .enumerate()
            .find_map(|(line, text)| {
                words(text)
                    .find(|(start, word)| word == name && is_declaration(text, *start))
                    .map(|(start, _)| Decl {
                        uri: uri.to_owned(),
                        line,
                        start,
                        name: name.to_owned(),
                    })
            })
    }

    /// The declaration `spec` names: `PATH#NAME` in that file, or a bare
    /// `NAME` in `near` first, then in the other files in path order.
    fn locate(&self, spec: &str, near: &str) -> Option<Decl> {
        if let Some((path, name)) = spec.split_once('#') {
            let uri = self.files.keys().find(|uri| self.relative(uri) == path)?;
            return self.declared_in(uri, name);
        }
        self.declared_in(near, spec).or_else(|| {
            self.files
                .keys()
                .filter(|uri| *uri != near)
                .find_map(|uri| self.declared_in(uri, spec))
        })
    }

    /// What the name at `line`:`character` of `uri` resolves to: a declared
    /// use first, then a declaration standing there, then the first
    /// declaration of the name, else the name itself.
    fn resolve(&self, names: &Names, uri: &str, line: u64, character: u64) -> Option<Decl> {
        let line = usize::try_from(line).ok()?;
        let text = self.text(uri).split('\n').nth(line)?;
        let (start, word) = word_at(text, usize::try_from(character).ok()?)?;
        let declared_use = names
            .resolve
            .iter()
            .filter(|(at, spec)| text.contains(at.as_str()) && spec_name(spec) == word)
            .find_map(|(_, spec)| self.locate(spec, uri));
        let here = Decl {
            uri: uri.to_owned(),
            line,
            start,
            name: word.clone(),
        };
        if let Some(found) = declared_use {
            return Some(found);
        }
        if is_declaration(text, start) {
            return Some(here);
        }
        Some(self.locate(&word, uri).unwrap_or(here))
    }

    /// The file `mod NAME;` at `line`:`character` of `uri` declares, as Rust
    /// finds it: beside a crate root or `mod.rs`, else in the folder named
    /// after the declaring file.
    fn module_file(&self, uri: &str, line: u64, character: u64) -> Option<String> {
        let text = self
            .text(uri)
            .split('\n')
            .nth(usize::try_from(line).ok()?)?;
        let (start, word) = word_at(text, usize::try_from(character).ok()?)?;
        let before: String = text.chars().take(start).collect();
        let after: String = text.chars().skip(start + word.chars().count()).collect();
        if !before.trim_end().ends_with("mod") || !after.trim_start().starts_with(';') {
            return None;
        }
        let path = PathBuf::from(uri_path(uri));
        let dir = path.parent()?;
        let stem = path.file_stem()?.to_str()?;
        let base = if matches!(stem, "lib" | "main" | "mod") {
            dir.to_owned()
        } else {
            dir.join(stem)
        };
        [
            base.join(format!("{word}.rs")),
            base.join(&word).join("mod.rs"),
        ]
        .into_iter()
        .map(|path| file_uri(&path.to_string_lossy()))
        .find(|uri| self.files.contains_key(uri))
    }

    /// The declared table's entry for the declaration `decl`: by
    /// `PATH#NAME` first, then by its bare name.
    fn entry<'t>(&self, table: &'t BTreeMap<String, Vec<String>>, decl: &Decl) -> &'t [String] {
        table
            .get(&format!("{}#{}", self.relative(&decl.uri), decl.name))
            .or_else(|| table.get(&decl.name))
            .map_or(&[], Vec::as_slice)
    }

    fn item(&self, decl: &Decl) -> Value {
        let (end_line, end) = extent(self.text(&decl.uri), decl);
        json!({
            "name": decl.name,
            "kind": 12,
            "uri": decl.uri,
            "range": {"start": {"line": decl.line, "character": decl.start},
                      "end": {"line": end_line, "character": end}},
            "selectionRange": decl.name_span(),
        })
    }

    /// The declaration whose name stands at `line`:`character` of `uri`.
    fn declaration_at(&self, uri: &str, line: u64, character: u64) -> Option<Decl> {
        let line = usize::try_from(line).ok()?;
        let text = self.text(uri).split('\n').nth(line)?;
        let (start, name) = word_at(text, usize::try_from(character).ok()?)?;
        is_declaration(text, start).then(|| Decl {
            uri: uri.to_owned(),
            line,
            start,
            name,
        })
    }

    /// What a server still loading answers: a declaration standing at the
    /// asked position resolves to itself, and nothing else resolves, calls or
    /// implements.
    fn unloaded(&self, method: Option<&str>, params: &Value) -> Value {
        let uri = params
            .pointer("/textDocument/uri")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let here =
            self.declaration_at(uri, position(params, "line"), position(params, "character"));
        match method {
            Some("textDocument/definition") => json!(
                here.map(|d| json!({"uri": d.uri, "range": d.name_span()}))
                    .into_iter()
                    .collect::<Vec<_>>()
            ),
            Some("textDocument/prepareCallHierarchy") => {
                json!(here.map(|d| self.item(&d)).into_iter().collect::<Vec<_>>())
            }
            Some("callHierarchy/outgoingCalls" | "textDocument/implementation") => json!([]),
            _ => Value::Null,
        }
    }

    fn answer(&self, names: &Names, method: Option<&str>, params: &Value) -> Result<Value, String> {
        let uri = params
            .pointer("/textDocument/uri")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let (line, character) = (position(params, "line"), position(params, "character"));
        Ok(match method {
            Some("textDocument/definition") => {
                if let Some(module) = self.module_file(uri, line, character) {
                    json!([{"uri": module, "range": span(0, 0, 0)}])
                } else {
                    let found = self.resolve(names, uri, line, character);
                    let extra = names
                        .extra_definitions
                        .iter()
                        .filter(|(at, _)| {
                            self.text(uri)
                                .lines()
                                .nth(line as usize)
                                .is_some_and(|s| s.contains(at.as_str()))
                        })
                        .flat_map(|(_, targets)| targets)
                        .filter_map(|spec| self.locate(spec, uri));
                    json!(
                        found
                            .into_iter()
                            .chain(extra)
                            .map(|d| json!({"uri": d.uri, "range": d.name_span()}))
                            .collect::<Vec<_>>()
                    )
                }
            }
            Some("textDocument/prepareCallHierarchy") => json!(
                self.resolve(names, uri, line, character)
                    .map(|d| self.item(&d))
                    .into_iter()
                    .collect::<Vec<_>>()
            ),
            Some("callHierarchy/outgoingCalls") => self.outgoing(names, &params["item"])?,
            Some("textDocument/implementation") => {
                let Some(asked) = self.resolve(names, uri, line, character) else {
                    return Ok(json!([]));
                };
                let mut found = Vec::new();
                for spec in self.entry(&names.implementations, &asked) {
                    let at = self.locate(spec, &asked.uri).ok_or_else(|| {
                        format!(
                            "the declared implementor {spec} is declared nowhere in the project"
                        )
                    })?;
                    found.push(json!({"uri": at.uri, "range": at.name_span()}));
                }
                json!(found)
            }
            _ => Value::Null,
        })
    }

    /// The declared callees of the caller `item` names, each with every site
    /// in the caller's own span that calls it, outside the functions and
    /// classes declared inside that span.
    fn outgoing(&self, names: &Names, item: &Value) -> Result<Value, String> {
        let at = |pointer: &str| {
            item.pointer(pointer)
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or_default()
        };
        let caller = Decl {
            uri: item["uri"].as_str().unwrap_or_default().to_owned(),
            line: at("/selectionRange/start/line"),
            start: at("/selectionRange/start/character"),
            name: item["name"].as_str().unwrap_or_default().to_owned(),
        };
        let (first, last) = (at("/range/start/line"), at("/range/end/line"));
        let text = self.text(&caller.uri);
        let nested = nested_bodies(text, first, last, (caller.line, caller.start));
        let mut calls = Vec::new();
        for spec in self.entry(&names.calls, &caller) {
            let callee = self.locate(spec, &caller.uri).ok_or_else(|| {
                format!("the declared callee {spec} is declared nowhere in the project")
            })?;
            let (name, len) = (callee.name.as_str(), callee.name.chars().count());
            let sites: Vec<Value> = text
                .split('\n')
                .enumerate()
                .filter(|(line, _)| {
                    (first..=last).contains(line) && !nested.iter().any(|body| body.contains(line))
                })
                .flat_map(|(line, text)| {
                    call_sites(text, name).map(move |start| span(line, start, start + len))
                })
                .collect();
            if sites.is_empty() {
                return Err(format!(
                    "the declared callee {spec} is never called inside {}",
                    caller.name
                ));
            }
            calls.push(json!({"to": self.item(&callee), "fromRanges": sites}));
        }
        Ok(json!(calls))
    }
}

/// Every source file under `dir`, by URI; hidden folders and build output
/// are not the project's.
fn walk(dir: &Path, files: &mut BTreeMap<String, String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if !name.starts_with('.') && name != "target" && name != "node_modules" {
                walk(&path, files);
            }
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| SOURCE.contains(&e))
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            files.insert(file_uri(&path.to_string_lossy()), text);
        }
    }
}

/// The name a `PATH#NAME` or bare `NAME` spec names.
fn spec_name(spec: &str) -> &str {
    spec.rsplit_once('#').map_or(spec, |(_, name)| name)
}

/// Each word of `line` and the character column it starts at.
fn words(line: &str) -> impl Iterator<Item = (usize, String)> + '_ {
    let chars: Vec<char> = line.chars().collect();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < chars.len() && !word(chars[at]) {
            at += 1;
        }
        let start = at;
        while at < chars.len() && word(chars[at]) {
            at += 1;
        }
        (at > start).then(|| (start, chars[start..at].iter().collect()))
    })
}

/// The word touching `character` on `line`, and its start.
fn word_at(line: &str, character: usize) -> Option<(usize, String)> {
    words(line).find(|(start, word)| (*start..=start + word.chars().count()).contains(&character))
}

/// Whether the word starting at `start` on `line` declares its name: after
/// a declaring keyword, or as a function, method or class does.
/// `import type NAME` imports a name, and `const`, `let` and `var` declare
/// only a name that an `=` or a type follows.
fn is_declaration(line: &str, start: usize) -> bool {
    let Some(site) = Site::at(line, start) else {
        return false;
    };
    let prior = site.prior();
    let declared = match prior.last().map(String::as_str) {
        Some("type") => prior.len() < 2 || prior[prior.len() - 2] != "import",
        Some("const" | "let" | "var") => site.after.trim_start().starts_with(['=', ':']),
        Some(keyword) => KEYWORDS.contains(&keyword),
        None => false,
    };
    declared || site.declares_a_body()
}

/// The lines of each function, method or class declared inside lines
/// `first..=last` of `text`, the caller's own declaration at `own` (line and
/// column) aside: a real server names the calls made there as that
/// declaration's, not the caller's.
fn nested_bodies(
    text: &str,
    first: usize,
    last: usize,
    own: (usize, usize),
) -> Vec<std::ops::RangeInclusive<usize>> {
    text.split('\n')
        .enumerate()
        .filter(|(line, _)| (first..=last).contains(line))
        .flat_map(|(line, words_line)| {
            words(words_line)
                .filter(move |(start, _)| {
                    (line, *start) != own
                        && Site::at(words_line, *start).is_some_and(|site| site.declares_a_body())
                })
                .map(move |(start, name)| {
                    let decl = Decl {
                        uri: String::new(),
                        line,
                        start,
                        name,
                    };
                    line..=extent(text, &decl).0
                })
        })
        .collect()
}

/// A word on its line, with the text before and after it.
struct Site {
    before: String,
    name: String,
    after: String,
}

impl Site {
    /// The word starting at `start` on `line`.
    fn at(line: &str, start: usize) -> Option<Self> {
        let (_, name) = words(line).find(|(at, _)| *at == start)?;
        Some(Self {
            before: line.chars().take(start).collect(),
            after: line.chars().skip(start + name.chars().count()).collect(),
            name,
        })
    }

    /// The words before the name, when the last of them stands one space
    /// before it; else none.
    fn prior(&self) -> Vec<String> {
        let Some(spaced) = self.before.strip_suffix(' ') else {
            return Vec::new();
        };
        if !spaced.ends_with(|c: char| c.is_alphanumeric() || c == '_') {
            return Vec::new();
        }
        words(spaced).map(|(_, word)| word).collect()
    }

    /// Whether the name is a function's, a method's or a class's: after
    /// `fn`, `function`, `func` or `class`, after a Go method's receiver
    /// (`func (r *T) NAME(`), or as a class method.
    fn declares_a_body(&self) -> bool {
        self.prior()
            .last()
            .is_some_and(|keyword| BODIES.contains(&keyword.as_str()))
            || self.after_receiver()
            || self.is_method()
    }

    /// `func (r *T) NAME`: the receiver's parentheses close one space before
    /// the name.
    fn after_receiver(&self) -> bool {
        self.before
            .trim_start()
            .strip_prefix("func (")
            .and_then(|rest| rest.strip_suffix(") "))
            .is_some_and(|receiver| !receiver.contains(['(', ')']))
    }

    /// A class method: first on its line but for modifiers such as `static`,
    /// its parameters closing on that line and its body, after any return
    /// type, opening there, as `  area(): number {`. A control word such as
    /// `if` is none.
    fn is_method(&self) -> bool {
        if CONTROL.contains(&self.name.as_str())
            || !self
                .before
                .split_whitespace()
                .all(|word| MODIFIERS.contains(&word))
        {
            return false;
        }
        let Some(params) = self.after.strip_prefix('(') else {
            return false;
        };
        let mut depth = 1_u32;
        let rest = params.char_indices().find_map(|(at, c)| {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(&params[at + 1..]);
                    }
                }
                _ => {}
            }
            None
        });
        let Some(rest) = rest.map(str::trim) else {
            return false;
        };
        rest.ends_with('{') && (rest == "{" || rest.starts_with(':'))
    }
}

/// Where a declaration ends: after the brace that closes its body, or its
/// `;` when it has none. A `;` inside brackets, as in `[u8; 4]`, ends nothing.
fn extent(text: &str, decl: &Decl) -> (usize, usize) {
    let mut depth = 0_u32;
    let mut bracket = 0_u32;
    let after_name = decl.start + decl.name.chars().count();
    let (mut line, mut column) = (decl.line, after_name);
    let rest = text
        .split('\n')
        .enumerate()
        .skip(decl.line)
        .flat_map(|(number, text)| {
            let skip = if number == decl.line { after_name } else { 0 };
            text.chars()
                .enumerate()
                .skip(skip)
                .map(move |(at, c)| (number, at, c))
        });
    for (number, at, c) in rest {
        (line, column) = (number, at + 1);
        match c {
            ';' if depth == 0 && bracket == 0 => break,
            '(' | '[' => bracket += 1,
            ')' | ']' => bracket = bracket.saturating_sub(1),
            '{' => depth += 1,
            '}' if depth == 1 => break,
            '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    (line, column)
}

/// Where `line` calls `name`: each use of the word followed by `(`, its own
/// declaration aside.
fn call_sites<'l>(line: &'l str, name: &'l str) -> impl Iterator<Item = usize> + 'l {
    words(line).filter_map(move |(start, word)| {
        let after: String = line.chars().skip(start + word.chars().count()).collect();
        (word == name && after.trim_start().starts_with('(') && !is_declaration(line, start))
            .then_some(start)
    })
}

/// A path as a `file://` URI, escaped as the client escapes it.
fn file_uri(path: &str) -> String {
    let mut uri = String::from("file://");
    for &b in path.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/$&+,;=:@!'()*".contains(&b) {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// A `file://` URI's path, unescaped.
fn uri_path(uri: &str) -> String {
    let path = uri.strip_prefix("file://").unwrap_or(uri).as_bytes();
    let mut out = Vec::with_capacity(path.len());
    let mut at = 0;
    while at < path.len() {
        let escaped = (path[at] == b'%')
            .then(|| path.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        if let Some(byte) = escaped {
            out.push(byte);
            at += 3;
        } else {
            out.push(path[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `body` framed for the wire.
fn frame(body: &[u8]) -> Vec<u8> {
    let mut framed = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    framed.extend_from_slice(body);
    framed
}

/// The next message body, or None once the input closes between messages.
fn read_body(input: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut length = None;
    loop {
        let mut line = Vec::new();
        if input.read_until(b'\n', &mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_ascii();
        if line.is_empty() {
            break;
        }
        let line = String::from_utf8_lossy(line);
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = Some(value.trim().parse::<usize>().map_err(io::Error::other)?);
        }
    }
    let length = length.ok_or_else(|| io::Error::other("a message with no Content-Length"))?;
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    Ok(Some(body))
}

fn serve(script: Script, mut input: impl BufRead, out: Box<dyn Write + Send>) -> io::Result<()> {
    let log = if script.log.is_empty() {
        None
    } else {
        let file = File::options()
            .create(true)
            .append(true)
            .open(&script.log)?;
        Some(Mutex::new(file))
    };
    let server = Arc::new(Server {
        script,
        state: Mutex::default(),
        out: Mutex::new(out),
        log,
    });
    while let Some(body) = read_body(&mut input)? {
        let msg: Value = serde_json::from_slice(&body)?;
        if !server.handle(&msg)? {
            break;
        }
    }
    Ok(())
}

/// What `relay` is told.
#[derive(Debug, PartialEq)]
struct Relay {
    when: String,
    say: Vec<Value>,
    program: Vec<String>,
}

fn parse_relay(args: &[String]) -> Result<Relay, String> {
    let split = args
        .iter()
        .position(|a| a == "--")
        .ok_or("relay needs -- PROGRAM")?;
    let (options, program) = (&args[..split], &args[split + 1..]);
    if program.is_empty() {
        return Err("relay needs a PROGRAM after --".to_owned());
    }
    let mut relay = Relay {
        when: String::new(),
        say: Vec::new(),
        program: program.to_vec(),
    };
    for pair in options.chunks(2) {
        match pair {
            [name, value] if name == "--when" => relay.when.clone_from(value),
            [name, value] if name == "--say" => relay.say = notes(value)?,
            _ => return Err(format!("unknown relay option {pair:?}")),
        }
    }
    Ok(relay)
}

fn relay(relay: &Relay) -> io::Result<ExitCode> {
    let mut child = Command::new(&relay.program[0])
        .args(&relay.program[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut to_child = child.stdin.take().expect("piped stdin");
    // Copies until our input closes, then drops the pipe, which closes the
    // child's input as the client closing ours does.
    thread::spawn(move || io::copy(&mut io::stdin().lock(), &mut to_child));
    let mut from_child = BufReader::new(child.stdout.take().expect("piped stdout"));
    let mut out = io::stdout().lock();
    while let Some(body) = read_body(&mut from_child)? {
        out.write_all(&frame(&body))?;
        let says_when = !relay.when.is_empty()
            && body
                .windows(relay.when.len())
                .any(|w| w == relay.when.as_bytes());
        if says_when {
            for note in &relay.say {
                let note =
                    json!({"jsonrpc": "2.0", "method": note["method"], "params": note["params"]});
                out.write_all(&frame(&serde_json::to_vec(&note)?))?;
            }
        }
        out.flush()?;
    }
    let status = child.wait()?;
    Ok(ExitCode::from(
        status
            .code()
            .and_then(|c| u8::try_from(c).ok())
            .unwrap_or(1),
    ))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = match args.split_first() {
        Some((first, rest)) if first == "relay" => {
            parse_relay(rest).and_then(|r| relay(&r).map_err(|e| e.to_string()))
        }
        _ => parse(&args).and_then(|script| {
            serve(script, io::stdin().lock(), Box::new(io::stdout()))
                .map(|()| ExitCode::SUCCESS)
                .map_err(|e| e.to_string())
        }),
    };
    outcome.unwrap_or_else(|error| {
        eprintln!("hylla-ingest-scripted-server: {error}");
        ExitCode::from(2)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| (*a).to_owned()).collect()
    }

    /// Each command line the tests of this crate pass, and what it sets.
    #[test]
    fn the_command_line_sets_each_declared_field() {
        type Expect = fn(&mut Script);
        let cases: &[(&str, &[&str], Expect)] = &[
            ("load only", &["1500"], |s| {
                s.load = Duration::from_millis(1500)
            }),
            ("muted method", &["0", "initialize"], |s| {
                s.mute = "initialize".to_owned()
            }),
            ("reload of any line", &["0", "", "1500"], |s| {
                s.reload = Duration::from_millis(1500);
            }),
            (
                "reload at a line",
                &["0", "", "3600000", "textDocument/definition", "take(v)"],
                |s| {
                    s.reload = Duration::from_millis(3_600_000);
                    s.reload_on = "textDocument/definition".to_owned();
                    s.reload_at = "take(v)".to_owned();
                },
            ),
            (
                "load on",
                &["20", "", "--load-on", "textDocument/didOpen"],
                |s| {
                    s.load = Duration::from_millis(20);
                    s.load_on = "textDocument/didOpen".to_owned();
                },
            ),
            (
                "notes after load",
                &[
                    "0",
                    "--after-load",
                    r#"[{"method": "m", "params": {"a": 1}}]"#,
                    "",
                ],
                |s| s.after_load = vec![json!({"method": "m", "params": {"a": 1}})],
            ),
            (
                "refusal",
                &[
                    "0",
                    "--refuse-on",
                    "textDocument/implementation",
                    "--refuse-at",
                    "impl",
                    "--refuse-with",
                    "ordinary query failure",
                ],
                |s| {
                    s.refuse_on = "textDocument/implementation".to_owned();
                    s.refuse_at = "impl".to_owned();
                    s.refuse_with = "ordinary query failure".to_owned();
                },
            ),
            (
                "name-keyed answers",
                &[
                    "0",
                    "--calls",
                    r#"{"caller": ["callee", "src/b.rs#g"]}"#,
                    "--implementations",
                    r#"{"Shape": ["Square"]}"#,
                    "--resolve",
                    r#"{"b::g(": "src/b.rs#g"}"#,
                ],
                |s| {
                    s.names = Some(Names {
                        calls: [(
                            "caller".to_owned(),
                            vec!["callee".to_owned(), "src/b.rs#g".to_owned()],
                        )]
                        .into(),
                        implementations: [("Shape".to_owned(), vec!["Square".to_owned()])].into(),
                        resolve: [("b::g(".to_owned(), "src/b.rs#g".to_owned())].into(),
                        ..Default::default()
                    });
                },
            ),
            ("one table alone", &["0", "--calls", "{}"], |s| {
                s.names = Some(Names::default());
            }),
            ("request log", &["0", "--log", "/tmp/requests.jsonl"], |s| {
                s.log = "/tmp/requests.jsonl".to_owned();
            }),
            (
                "hold at a line",
                &[
                    "0",
                    "--hold",
                    r#"{"method": "textDocument/definition", "at": "pub mod", "groups": [4, 1]}"#,
                ],
                |s| {
                    s.hold = Some(Hold {
                        method: "textDocument/definition".to_owned(),
                        at: "pub mod".to_owned(),
                        groups: vec![4, 1],
                    });
                },
            ),
            (
                "hold of any line",
                &["0", "--hold", r#"{"method": "m", "groups": [2]}"#],
                |s| {
                    s.hold = Some(Hold {
                        method: "m".to_owned(),
                        at: String::new(),
                        groups: vec![2],
                    });
                },
            ),
            (
                "expansion at a line",
                &[
                    "0",
                    "--expand",
                    r#"{"method": "textDocument/definition", "at": "handler![", "after": 3}"#,
                ],
                |s| {
                    s.expand = Some(Expand {
                        method: "textDocument/definition".to_owned(),
                        at: "handler![".to_owned(),
                        after: 3,
                    });
                },
            ),
        ];
        for (name, args, expect) in cases {
            let mut want = Script::default();
            expect(&mut want);
            assert_eq!(parse(&strings(args)).as_ref(), Ok(&want), "{name}");
        }
    }

    #[test]
    fn a_wrong_command_line_is_refused_by_name() {
        let cases: &[(&[&str], &str)] = &[
            (&[], "LOAD_MS is required"),
            (&["soon"], "no count of milliseconds"),
            (&["0", "--load-on"], "--load-on takes a value"),
            (&["0", "--loud", "x"], "unknown option --loud"),
            (&["0", "", "0", "m", "at", "extra"], "one argument too many"),
            (&["0", "--after-load", "[{}]"], "names no method"),
            (
                &["0", "--calls", r#"{"a": "b"}"#],
                "no JSON object of name lists",
            ),
            (
                &["0", "--implementations", "[]"],
                "no JSON object of name lists",
            ),
            (
                &["0", "--resolve", r#"{"a": 1}"#],
                "no JSON object of strings",
            ),
            (&["0", "--hold", "[]"], "names no method"),
            (&["0", "--hold", "{"], "no JSON object"),
            (
                &["0", "--hold", r#"{"method": "m", "at": 1, "groups": [1]}"#],
                "no string",
            ),
            (
                &["0", "--hold", r#"{"method": "m"}"#],
                "no list of group sizes",
            ),
            (
                &["0", "--hold", r#"{"method": "m", "groups": []}"#],
                "no list of group sizes",
            ),
            (
                &["0", "--hold", r#"{"method": "m", "groups": [2, 0]}"#],
                "no list of group sizes",
            ),
            (
                &["0", "--hold", r#"{"method": "m", "group": [2]}"#],
                "unknown key \"group\"",
            ),
            (
                &["0", "m", "--hold", r#"{"method": "m", "groups": [2]}"#],
                "is muted",
            ),
            (&["0", "--expand", "[]"], "names no method"),
            (
                &["0", "--expand", r#"{"method": "m", "at": 1, "after": 1}"#],
                "no string",
            ),
            (
                &["0", "--expand", r#"{"method": "m", "after": 0}"#],
                "no count above zero",
            ),
            (
                &["0", "--expand", r#"{"method": "m", "count": 1}"#],
                "unknown key \"count\"",
            ),
        ];
        for (args, needle) in cases {
            let error = parse(&strings(args)).expect_err(needle);
            assert!(error.contains(needle), "{args:?}: {error}");
        }
    }

    #[test]
    fn relay_takes_its_options_and_program() {
        let relay = parse_relay(&strings(&[
            "--when",
            "Finished loading packages.",
            "--say",
            r#"[{"method": "window/showMessage", "params": {"type": 3}}]"#,
            "--",
            "gopls",
            "serve",
        ]))
        .expect("parses");
        assert_eq!(
            relay,
            Relay {
                when: "Finished loading packages.".to_owned(),
                say: vec![json!({"method": "window/showMessage", "params": {"type": 3}})],
                program: strings(&["gopls", "serve"]),
            }
        );
        assert!(parse_relay(&strings(&["--when", "x"])).is_err());
        assert!(parse_relay(&strings(&["--"])).is_err());
    }

    /// A writer the test reads back after the server is done with it.
    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Vec<u8>>>);

    impl Write for Shared {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            lock(&self.0).extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn framed(messages: &[Value]) -> Vec<u8> {
        messages
            .iter()
            .flat_map(|m| frame(&serde_json::to_vec(m).expect("json")))
            .collect()
    }

    /// Every message the server writes while it reads `input`, in order.
    fn replies(script: Script, input: &[u8]) -> Vec<Value> {
        let out = Shared::default();
        serve(script, input, Box::new(out.clone())).expect("serves");
        let written = lock(&out.0).clone();
        let mut replies = Vec::new();
        let mut reader = &written[..];
        while let Some(body) = read_body(&mut reader).expect("framed") {
            replies.push(serde_json::from_slice::<Value>(&body).expect("json"));
        }
        replies
    }

    /// A Rust and a TypeScript file the client never opens, beside the one it
    /// does: declared answers read them from the workspace root.
    const SHAPES_RS: &str = "pub trait Shape {\n    fn area(&self) -> f64;\n}\npub struct Square;\n\
        impl Shape for Square {\n    fn area(&self) -> f64 {\n        1.0\n    }\n}\n\
        pub fn area_sum(sides: &[f64]) -> f64 {\n    sides.iter().sum()\n}\n\
        pub fn wide(v: f64) -> f64 {\n    v\n}\n";
    const SHAPES_TS: &str = "export interface Shape {\n  area(): number;\n}\n\
        export class Tile implements Shape {\n  area(): number {\n    return 1;\n  }\n}\n";
    const LIB_RS: &str = "mod shapes;\nuse shapes::{Shape, area_sum};\npub fn caller() -> f64 {\n    \
        area_sum(&[1.0]) + helper() + area_sum(&[2.0])\n}\nfn helper() -> f64 {\n    \
        shapes::wide(1.0)\n}\npub fn wide() -> f64 {\n    0.0\n}\n";

    /// One framed session under declared name-keyed answers, over a project
    /// of an opened Rust file and two files read from the workspace root: each
    /// request is answered from the declaration its name resolves to, a
    /// declared answer the project cannot hold is refused naming it, and the
    /// log holds every message read, in order.
    #[test]
    fn declared_name_keyed_answers_resolve_across_the_project() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let root = dir.path().to_str().expect("a UTF-8 temp dir").to_owned();
        std::fs::create_dir(dir.path().join("web")).expect("web dir");
        std::fs::write(dir.path().join("shapes.rs"), SHAPES_RS).expect("shapes.rs");
        std::fs::write(dir.path().join("web/shapes.ts"), SHAPES_TS).expect("shapes.ts");
        let uri = |path: &str| file_uri(&format!("{root}/{path}"));
        let (lib, shapes, web) = (uri("lib.rs"), uri("shapes.rs"), uri("web/shapes.ts"));
        let log = dir.path().join("requests.jsonl");
        let script = parse(&strings(&[
            "0",
            "--calls",
            r#"{"caller": ["area_sum", "helper"], "helper": ["nowhere"]}"#,
            "--implementations",
            r#"{"Shape": ["Square"], "web/shapes.ts#Shape": ["Tile"]}"#,
            "--resolve",
            r#"{"shapes::wide(": "shapes.rs#wide"}"#,
            "--log",
            log.to_str().expect("UTF-8"),
        ]))
        .expect("parses");
        let at = |uri: &str, line: u32, character: u32| json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}});
        let item = |uri: &str,
                    name: &str,
                    (line, start): (u32, u32),
                    (end_line, end): (u32, u32)| {
            json!({"name": name, "kind": 12, "uri": uri,
                   "range": {"start": {"line": line, "character": start},
                             "end": {"line": end_line, "character": end}},
                   "selectionRange": span(line, start, start + u32::try_from(name.len()).expect("short"))})
        };
        let caller = item(&lib, "caller", (2, 7), (4, 1));
        let helper = item(&lib, "helper", (5, 3), (7, 1));
        let request = |id: u32, method: &str, params: Value| json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let input = framed(&[
            request(
                1,
                "initialize",
                json!({"rootUri": file_uri(&root), "capabilities": {}}),
            ),
            json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
            json!({"jsonrpc": "2.0", "method": "textDocument/didOpen",
                   "params": {"textDocument": {"uri": lib, "text": LIB_RS}}}),
            request(2, "textDocument/definition", at(&lib, 1, 15)),
            request(3, "textDocument/definition", at(&lib, 0, 5)),
            request(4, "textDocument/prepareCallHierarchy", at(&lib, 2, 8)),
            request(5, "callHierarchy/outgoingCalls", json!({"item": caller})),
            request(6, "textDocument/prepareCallHierarchy", at(&lib, 6, 13)),
            request(7, "textDocument/prepareCallHierarchy", at(&lib, 8, 8)),
            request(8, "textDocument/implementation", at(&shapes, 0, 11)),
            request(9, "textDocument/implementation", at(&web, 0, 18)),
            request(10, "textDocument/definition", at(&lib, 3, 5)),
            request(11, "callHierarchy/outgoingCalls", json!({"item": helper})),
            request(12, "shutdown", json!(null)),
            json!({"jsonrpc": "2.0", "method": "exit"}),
        ]);
        let replies: Vec<Value> = replies(script, &input)
            .into_iter()
            .filter(|reply| reply.get("id").is_some())
            .collect();
        let area_sum = item(&shapes, "area_sum", (9, 7), (11, 1));
        let result = |id: u32, result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
        let cases: &[(&str, Value)] = &[
            (
                "a use resolves into an unopened file",
                result(2, json!([{"uri": shapes, "range": span(0, 10, 15)}])),
            ),
            (
                "mod NAME; names the module's file",
                result(3, json!([{"uri": shapes, "range": span(0, 0, 0)}])),
            ),
            (
                "a declaration prepares to itself, with its body's span",
                result(4, json!([caller])),
            ),
            (
                "each callee with every site in the caller",
                result(
                    5,
                    json!([
                        {"to": area_sum, "fromRanges": [span(3, 4, 12), span(3, 34, 42)]},
                        {"to": helper, "fromRanges": [span(3, 23, 29)]},
                    ]),
                ),
            ),
            (
                "a declared use resolves where it says",
                result(6, json!([item(&shapes, "wide", (12, 7), (14, 1))])),
            ),
            (
                "a homonym in the asked file is its own declaration",
                result(7, json!([item(&lib, "wide", (8, 7), (10, 1))])),
            ),
            (
                "a bare implementor name, Rust",
                result(8, json!([{"uri": shapes, "range": span(3, 11, 17)}])),
            ),
            (
                "a path-keyed interface, TypeScript",
                result(9, json!([{"uri": web, "range": span(3, 13, 17)}])),
            ),
            (
                "a call resolves to its declaration",
                result(10, json!([{"uri": shapes, "range": span(9, 7, 15)}])),
            ),
            (
                "a callee declared nowhere is refused by name",
                json!({"jsonrpc": "2.0", "id": 11, "error": {
                "code": -32603, "message": "the declared callee nowhere is declared nowhere in the project"}}),
            ),
        ];
        let by_id = |id: u64| replies.iter().find(|reply| reply["id"] == id).cloned();
        for (case, want) in cases {
            assert_eq!(
                by_id(want["id"].as_u64().expect("id")).as_ref(),
                Some(want),
                "{case}"
            );
        }
        let logged: Vec<(Value, Value)> = std::fs::read_to_string(&log)
            .expect("the log")
            .lines()
            .map(|line| {
                let entry: Value = serde_json::from_str(line).expect("one JSON line");
                (entry["method"].clone(), entry["id"].clone())
            })
            .collect();
        let mut want = vec![
            (json!("initialize"), json!(1)),
            (json!("initialized"), Value::Null),
            (json!("textDocument/didOpen"), Value::Null),
        ];
        want.extend((2..=12).map(|id| (input_method(&input, id), json!(id))));
        want.push((json!("exit"), Value::Null));
        assert_eq!(logged, want);
        let first: Value = serde_json::from_str(
            std::fs::read_to_string(&log)
                .expect("the log")
                .lines()
                .nth(3)
                .expect("a line"),
        )
        .expect("json");
        assert_eq!(
            first,
            json!({"method": "textDocument/definition", "id": 2, "uri": lib,
                   "position": {"line": 1, "character": 15}}),
            "a request's line names its document and position"
        );
    }

    /// The method of request `id` in framed `input`.
    fn input_method(input: &[u8], id: u64) -> Value {
        let mut reader = input;
        while let Some(body) = read_body(&mut reader).expect("framed") {
            let message: Value = serde_json::from_slice(&body).expect("json");
            if message["id"] == id {
                return message["method"].clone();
            }
        }
        panic!("no request {id}")
    }

    /// Declarations in Rust, TypeScript and Go are found by the keyword before
    /// their name; a use, a field or a word after another word is not one.
    #[test]
    fn a_declaration_is_a_name_after_its_keyword() {
        let cases: &[(&str, &str, bool)] = &[
            ("pub fn area_sum(sides: &[f64])", "area_sum", true),
            ("pub(crate) struct Square;", "Square", true),
            ("export function wide(seed: number)", "wide", true),
            ("  class Tile0 implements Shape {", "Tile0", true),
            ("  class Tile0 implements Shape {", "Shape", false),
            ("export interface Shape {", "Shape", true),
            ("func Total(sides []int) int {", "Total", true),
            ("mod shapes;", "shapes", true),
            ("    total += area_sum(&[1.0]);", "area_sum", false),
            ("fn  spaced()", "spaced", false),
            ("use shapes::area_sum;", "area_sum", false),
            ("func (r *Rect) Area() int {", "Area", true),
            ("func (m *Map[K, V]) Get(key K) V {", "Get", true),
            ("  area(): number {", "area", true),
            (
                "  static async load(path: string): Promise<void> {",
                "load",
                true,
            ),
            ("  if(ready) {", "if", false),
            ("    callee();", "callee", false),
            ("    spawn(move || {", "spawn", false),
            ("export const wide = (seed: number) => seed;", "wide", true),
            ("let total: number = 0;", "total", true),
            ("var f = function () {", "f", true),
            ("const x = call(1);", "call", false),
            ("const x = call(1);", "x", true),
            ("import type Shape from './shape';", "Shape", false),
            ("import { type Shape } from './shape';", "Shape", false),
            ("export type Shape = { area: number };", "Shape", true),
        ];
        for (line, name, want) in cases {
            let start = words(line)
                .find(|(_, word)| word == name)
                .map(|(start, _)| start)
                .expect("the name is on the line");
            assert_eq!(is_declaration(line, start), *want, "{line:?} {name}");
        }
        assert_eq!(
            call_sites(
                "let a = area_sum(&[x]) + area_sum (&[y]) + area_summed();",
                "area_sum"
            )
            .collect::<Vec<_>>(),
            [8, 25]
        );
        assert_eq!(uri_path(&file_uri("/tmp/a b/ü.rs")), "/tmp/a b/ü.rs");
    }

    /// A writer that counts the writes it is given.
    #[derive(Default)]
    struct Counted {
        writes: usize,
        bytes: Vec<u8>,
    }

    impl Write for Counted {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.writes += 1;
            self.bytes.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Each log line reaches its file in one write: two servers appending to
    /// one log file then interleave whole lines, never parts of one.
    #[test]
    fn a_log_line_is_one_write() {
        let line = json!({"method": "textDocument/definition", "id": 2,
                          "uri": "file:///w/lib.rs", "position": {"line": 1, "character": 6}});
        let mut log = Counted::default();
        log_line(&mut log, &line).expect("written");
        assert_eq!(
            (log.writes, String::from_utf8(log.bytes).expect("UTF-8")),
            (1, format!("{line}\n"))
        );
    }

    /// A caller's call sites stop at the functions declared inside it, whose
    /// calls a real server names as theirs; a closure's calls stay the
    /// caller's.
    #[test]
    fn a_nested_declarations_calls_are_its_own() {
        let uri = "file:///w/lib.rs";
        let text = "fn caller() {\n    callee();\n    fn inner() {\n        callee();\n    }\n    \
            let f = || callee();\n}\nfn callee() {}\n";
        let project = Project {
            root: None,
            files: [(uri.to_owned(), text.to_owned())].into(),
        };
        let names = Names {
            calls: [
                ("caller".to_owned(), vec!["callee".to_owned()]),
                ("inner".to_owned(), vec!["callee".to_owned()]),
            ]
            .into(),
            ..Names::default()
        };
        let callee = project.item(&project.locate("callee", uri).expect("declared"));
        let cases = [
            (
                "the caller",
                "caller",
                (0, 3),
                vec![span(1, 4, 10), span(5, 15, 21)],
            ),
            ("the nested function", "inner", (2, 7), vec![span(3, 8, 14)]),
        ];
        for (case, name, (line, start), sites) in cases {
            let decl = Decl {
                uri: uri.to_owned(),
                line,
                start,
                name: name.to_owned(),
            };
            assert_eq!(
                project.outgoing(&names, &project.item(&decl)),
                Ok(json!([{"to": callee, "fromRanges": sites}])),
                "{case}"
            );
        }
    }

    /// Until a declared load ends, declared answers wait as rust-analyzer's
    /// do: a declaration resolves to itself alone, and no use elsewhere, call
    /// or implementation is named.
    #[test]
    fn declared_answers_wait_for_the_declared_load() {
        let uri = "file:///w/lib.rs";
        let text =
            "pub fn caller() -> i32 {\n    callee()\n}\n\npub fn callee() -> i32 {\n    1\n}\n";
        let at = |line: u32, character: u32| json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}});
        let request = |id: u32, method: &str, params: Value| json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let caller = json!({"name": "caller", "kind": 12, "uri": uri,
                            "range": {"start": {"line": 0, "character": 7},
                                      "end": {"line": 2, "character": 1}},
                            "selectionRange": span(0, 7, 13)});
        let input = framed(&[
            request(1, "initialize", json!({"capabilities": {}})),
            json!({"jsonrpc": "2.0", "method": "textDocument/didOpen",
                   "params": {"textDocument": {"uri": uri, "text": text}}}),
            request(2, "textDocument/prepareCallHierarchy", at(0, 8)),
            request(3, "textDocument/definition", at(1, 6)),
            request(4, "callHierarchy/outgoingCalls", json!({"item": caller})),
            request(5, "textDocument/implementation", at(0, 8)),
            json!({"jsonrpc": "2.0", "method": "exit"}),
        ]);
        // The load is declared and never starts, so every answer is asked
        // before it ends.
        let script = parse(&strings(&[
            "1000",
            "--load-on",
            "never/sent",
            "--calls",
            r#"{"caller": ["callee"]}"#,
            "--implementations",
            r#"{"caller": ["callee"]}"#,
        ]))
        .expect("parses");
        let result = |id: u32, result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
        assert_eq!(
            replies(script, &input)[1..],
            [
                result(2, json!([caller])),
                result(3, json!([])),
                result(4, json!([])),
                result(5, json!([])),
            ]
        );
    }

    /// One framed session: every request is answered in order from the
    /// opened text, the muted one never, the refused one with its error, a
    /// notification never, and nothing after `exit`. No load is asked for, so
    /// no answer waits on a clock.
    #[test]
    fn a_framed_session_answers_from_the_opened_text() {
        let uri = "file:///w/lib.rs";
        let text =
            "pub fn caller() -> i32 {\n    callee()\n}\n\npub fn callee() -> i32 {\n    1\n}\n";
        let at = |line: u32, character: u32| json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}});
        let input = framed(&[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}}),
            json!({"jsonrpc": "2.0", "method": "textDocument/didOpen",
                   "params": {"textDocument": {"uri": uri, "text": text}}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "textDocument/prepareCallHierarchy", "params": at(1, 6)}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "textDocument/hover", "params": at(0, 8)}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "textDocument/definition", "params": at(1, 4)}),
            json!({"jsonrpc": "2.0", "id": 5, "method": "textDocument/implementation", "params": at(0, 8)}),
            json!({"jsonrpc": "2.0", "id": 6, "method": "callHierarchy/outgoingCalls",
                   "params": {"item": {"name": "caller", "uri": uri}}}),
            json!({"jsonrpc": "2.0", "id": 7, "method": "shutdown"}),
            json!({"jsonrpc": "2.0", "method": "exit"}),
            json!({"jsonrpc": "2.0", "id": 8, "method": "shutdown"}),
        ]);
        let script = parse(&strings(&[
            "0",
            "textDocument/hover",
            "--load-on",
            "never/sent",
            "--refuse-on",
            "textDocument/definition",
            "--refuse-at",
            "callee()",
        ]))
        .expect("parses");
        let replies = replies(script, &input);
        let callee = span(4, 7, 13);
        assert_eq!(
            replies,
            [
                json!({"jsonrpc": "2.0", "id": 1, "result": {"capabilities": {
                    "definitionProvider": true, "callHierarchyProvider": true,
                    "implementationProvider": true, "typeHierarchyProvider": true,
                    "hoverProvider": true}}}),
                json!({"jsonrpc": "2.0", "id": 2, "result": [{"name": "callee", "kind": 12,
                    "uri": uri, "range": callee, "selectionRange": callee}]}),
                json!({"jsonrpc": "2.0", "id": 4, "error": {"code": -32603,
                    "message": "needed [compiler-tool] missing"}}),
                json!({"jsonrpc": "2.0", "id": 5, "result": null}),
                json!({"jsonrpc": "2.0", "id": 6, "result": []}),
                json!({"jsonrpc": "2.0", "id": 7, "result": null}),
            ]
        );
    }

    /// Under a declared hold, the replies it takes wait until their group is
    /// full and are written together last-read first, a refusal among them;
    /// a reply it does not take, and one past its last group, is written at
    /// once. The log names each group released, after the request that filled it.
    #[test]
    fn held_replies_are_written_together_once_their_group_is_full() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let log = dir.path().join("requests.jsonl");
        let uri = "file:///w/lib.rs";
        let text =
            "pub fn caller() -> i32 {\n    callee()\n}\n\npub fn callee() -> i32 {\n    1\n}\n";
        let at = |line: u32, character: u32| json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}});
        let definition = |id: u32, line: u32, character: u32| json!({"jsonrpc": "2.0", "id": id, "method": "textDocument/definition", "params": at(line, character)});
        let input = framed(&[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}}),
            json!({"jsonrpc": "2.0", "method": "textDocument/didOpen",
                   "params": {"textDocument": {"uri": uri, "text": text}}}),
            definition(2, 1, 6),
            definition(3, 0, 8),
            definition(4, 4, 8),
            definition(5, 1, 6),
            json!({"jsonrpc": "2.0", "id": 6, "method": "shutdown"}),
            json!({"jsonrpc": "2.0", "method": "exit"}),
        ]);
        let script = parse(&strings(&[
            "0",
            "--refuse-on",
            "textDocument/definition",
            "--refuse-at",
            "pub fn callee",
            "--hold",
            r#"{"method": "textDocument/definition", "at": "callee()", "groups": [2]}"#,
            "--log",
            log.to_str().expect("UTF-8"),
        ]))
        .expect("parses");
        let found = |id: u32, line: u32, character: u32| json!({"jsonrpc": "2.0", "id": id, "result": [{"uri": uri, "range": span(line, character, character)}]});
        assert_eq!(
            replies(script, &input),
            [
                json!({"jsonrpc": "2.0", "id": 1, "result": {"capabilities": {
                    "definitionProvider": true, "callHierarchyProvider": true,
                    "implementationProvider": true, "typeHierarchyProvider": true,
                    "hoverProvider": true}}}),
                found(3, 0, 8),
                json!({"jsonrpc": "2.0", "id": 4, "error": {"code": -32603,
                    "message": "needed [compiler-tool] missing"}}),
                found(2, 1, 6),
                found(5, 1, 6),
                json!({"jsonrpc": "2.0", "id": 6, "result": null}),
            ]
        );
        let logged: Vec<Value> = std::fs::read_to_string(&log)
            .expect("the log")
            .lines()
            .map(|line| {
                let entry: Value = serde_json::from_str(line).expect("one JSON line");
                entry
                    .get("released")
                    .cloned()
                    .unwrap_or_else(|| entry["id"].clone())
            })
            .collect();
        assert_eq!(
            logged,
            [
                json!(1),
                Value::Null,
                json!(2),
                json!(3),
                json!(4),
                json!([4, 2]),
                json!(5),
                json!(6),
                Value::Null,
            ]
        );
    }

    /// Under a declared expansion, the first reply it takes waits until the
    /// server has read its count of further requests with no document
    /// message among them, and a document message starts the count over.
    /// Every other reply, a later ask at the same line too, is written at once.
    #[test]
    fn an_expanding_reply_waits_out_its_count_and_starts_over_on_a_document_message() {
        let uri = "file:///w/lib.rs";
        let text =
            "pub fn caller() -> i32 {\n    callee()\n}\n\npub fn callee() -> i32 {\n    1\n}\n";
        let open = |uri: &str| {
            json!({"jsonrpc": "2.0", "method": "textDocument/didOpen",
                   "params": {"textDocument": {"uri": uri, "text": text}}})
        };
        let definition = |id: u32, line: u32| {
            json!({"jsonrpc": "2.0", "id": id, "method": "textDocument/definition",
                   "params": {"textDocument": {"uri": uri},
                              "position": {"line": line, "character": 6}}})
        };
        // The messages after the expanding ask (id 2, at `callee()`), the ids
        // of the replies written after `initialize`'s, and the log's lines
        // on the expansion.
        let cases = [
            (
                "nothing between",
                vec![definition(3, 4), definition(4, 4)],
                vec![3, 4, 2],
                vec![json!({"released": [2]})],
            ),
            (
                "an open between",
                vec![
                    definition(3, 4),
                    open("file:///w/other.rs"),
                    definition(4, 4),
                    definition(5, 1),
                ],
                vec![3, 4, 5, 2],
                vec![json!({"restarted": 2}), json!({"released": [2]})],
            ),
        ];
        for (name, between, written, expansion) in cases {
            let dir = tempfile::TempDir::new().expect("tempdir");
            let log = dir.path().join("requests.jsonl");
            let mut messages = vec![
                json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"capabilities": {}}}),
                open(uri),
                definition(2, 1),
            ];
            messages.extend(between);
            messages.push(json!({"jsonrpc": "2.0", "method": "exit"}));
            let script = parse(&strings(&[
                "0",
                "--expand",
                r#"{"method": "textDocument/definition", "at": "callee()", "after": 2}"#,
                "--log",
                log.to_str().expect("UTF-8"),
            ]))
            .expect("parses");
            let ids: Vec<Value> = replies(script, &framed(&messages))
                .iter()
                .map(|reply| reply["id"].clone())
                .collect();
            let want: Vec<Value> = std::iter::once(1).chain(written).map(Value::from).collect();
            assert_eq!(ids, want, "{name}: the replies, in the order written");
            let logged: Vec<Value> = std::fs::read_to_string(&log)
                .expect("the log")
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).expect("one JSON line"))
                .filter(|entry| entry.get("restarted").is_some() || entry.get("released").is_some())
                .collect();
            assert_eq!(logged, expansion, "{name}: the expansion's log lines");
        }
    }

    /// Where each declaration ends, each case named: the brace closing its
    /// body, or its own `;`, never a `;` inside its signature's brackets.
    #[test]
    fn a_declaration_ends_at_its_body_or_its_own_semicolon() {
        let cases: &[(&str, &str, &str, (usize, usize))] = &[
            ("a body", "fn f() {\n    1\n}\n", "f", (2, 1)),
            ("a nested body", "fn f() {\n    {}\n}\n", "f", (2, 1)),
            ("no body", "mod shapes;\n", "shapes", (0, 11)),
            (
                "an array type",
                "fn f(a: [u8; 4]) {\n    a[0]\n}\n",
                "f",
                (2, 1),
            ),
            (
                "a call in brackets",
                "fn f() {\n    g((1, [2; 3]));\n}\n",
                "f",
                (2, 1),
            ),
        ];
        for (case, text, name, want) in cases {
            let (line, start) = text
                .split('\n')
                .enumerate()
                .find_map(|(line, l)| {
                    words(l)
                        .find(|(_, word)| word == name)
                        .map(|(start, _)| (line, start))
                })
                .expect("the name is in the text");
            let decl = Decl {
                uri: "u".to_owned(),
                line,
                start,
                name: (*name).to_owned(),
            };
            assert_eq!(extent(text, &decl), *want, "{case}");
        }
    }

    /// The text lookups, each case named.
    #[test]
    fn names_and_declarations_are_found_in_the_text() {
        let text =
            "pub fn caller() -> i32 {\n    callee()\n}\npub fn hidden () {}\nfn callee() {}\n";
        let names: &[(&str, u64, u64, Option<&str>)] = &[
            ("inside a word", 1, 6, Some("callee")),
            ("at a word's end", 1, 10, Some("callee")),
            ("on a space", 1, 2, None),
            ("past the last line", 9, 0, None),
        ];
        for (case, line, character, want) in names {
            assert_eq!(name_at(text, *line, *character).as_deref(), *want, "{case}");
        }
        assert_eq!(
            declaration(text, "u", "hidden"),
            None,
            "a space before the paren hides it"
        );
        assert_eq!(
            declaration(text, "u", "callee").expect("declared")["range"],
            span(4, 3, 9)
        );
        assert_eq!(
            outgoing(text, "u"),
            json!([{"to": declaration(text, "u", "callee"), "fromRanges": [span(1, 4, 10)]}])
        );
    }
}
