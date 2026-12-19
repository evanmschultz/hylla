// Shared by the scripted test binary and the in-memory test peer.
use super::{start_load, wait_for_load};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

/// What one run of the server is told on its command line.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Script {
    /// How long the load takes once it starts.
    pub(super) load: Duration,
    /// The request method never answered; empty mutes nothing.
    pub(super) mute: String,
    /// How long the one reload takes: rust-analyzer reloading its workspace
    /// mid-pass. Zero: the server never reloads, and answers
    /// `prepareCallHierarchy` whether or not its load has ended.
    pub(super) reload: Duration,
    /// The request that starts the reload: its method, and text its asked
    /// line must hold (empty: any line), so one pass's question starts it and
    /// no earlier pass's does.
    pub(super) reload_on: String,
    pub(super) reload_at: String,
    /// The message whose first arrival starts the load, so a test can order
    /// the load after something the client does.
    pub(super) load_on: String,
    /// Notifications, each `{"method", "params"}`, sent in order once the load
    /// ends, as gopls says more after its own load message.
    pub(super) after_load: Vec<Value>,
    /// The request answered with an error instead: its method (empty: none)
    /// and the text its asked line must hold (empty: any line).
    pub(super) refuse_on: String,
    pub(super) refuse_at: String,
    /// The error message of that refusal.
    pub(super) refuse_with: String,
    /// The declared name-keyed answers; `None` keeps the server to the opened
    /// text and its one `caller`.
    pub(super) names: Option<Names>,
    /// The file each message read is logged to; empty logs nothing.
    pub(super) log: String,
    /// The replies written a declared group at a time; `None` holds none.
    pub(super) hold: Option<Hold>,
    /// The one reply held while a macro call expands; `None` holds none.
    pub(super) expand: Option<Expand>,
}

/// Which reply stands for an ask into a big macro call, and how many
/// further requests, read with no document message among them, end its
/// expansion.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Expand {
    /// The method of the request whose reply is held.
    pub(super) method: String,
    /// Text the asked line must hold; empty: any line.
    pub(super) at: String,
    /// How many further requests end the expansion; above zero.
    pub(super) after: usize,
}

/// Which replies are held back, and how many are written together.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Hold {
    /// The method of the requests whose replies are held.
    pub(super) method: String,
    /// Text the asked line must hold; empty: any line.
    pub(super) at: String,
    /// The size of each group, in order. A reply past the last group is
    /// written at once, so the requests a test does not count never wait.
    pub(super) groups: Vec<usize>,
}

/// What a loaded server would answer, declared by name.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Names {
    /// Each caller's callees, in the order the server names them.
    pub(super) calls: BTreeMap<String, Vec<String>>,
    /// Each interface's or trait's implementors.
    pub(super) implementations: BTreeMap<String, Vec<String>>,
    /// A use the server resolves to a declaration other than the first of
    /// its name: text the asked line holds, and that declaration.
    pub(super) resolve: BTreeMap<String, String>,
    /// Additional definition targets for a use on a matching line.
    pub(super) extra_definitions: BTreeMap<String, Vec<String>>,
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
pub(super) fn notes(value: &str) -> Result<Vec<Value>, String> {
    let notes: Vec<Value> =
        serde_json::from_str(value).map_err(|e| format!("{value:?} is no JSON array: {e}"))?;
    match notes.iter().find(|n| !n["method"].is_string()) {
        Some(bad) => Err(format!("the note {bad} names no method")),
        None => Ok(notes),
    }
}

pub(super) fn parse(args: &[String]) -> Result<Script, String> {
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

pub(super) struct Server {
    script: Script,
    state: Mutex<State>,
    out: Mutex<Box<dyn Write + Send>>,
    log: Option<Mutex<File>>,
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Appends `line` to `log` in one write, so two servers that share one log
/// file interleave whole lines, never parts of one.
pub(super) fn log_line(log: &mut impl Write, line: &Value) -> io::Result<()> {
    log.write_all(format!("{line}\n").as_bytes())
}

impl Server {
    pub(super) fn new(script: Script, out: Box<dyn Write + Send>) -> io::Result<Arc<Self>> {
        let log = if script.log.is_empty() {
            None
        } else {
            let file = File::options()
                .create(true)
                .append(true)
                .open(&script.log)?;
            Some(Mutex::new(file))
        };
        Ok(Arc::new(Server {
            script,
            state: Mutex::default(),
            out: Mutex::new(out),
            log,
        }))
    }

    /// Handles one message; false once the client said `exit`.
    pub(super) fn handle(self: &Arc<Self>, msg: &Value) -> io::Result<bool> {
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
            start_load(Arc::clone(self));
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
    pub(super) fn load(self: Arc<Self>) {
        self.status(false);
        wait_for_load(self.script.load);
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

pub(super) fn span(
    line: impl Into<Value>,
    start: impl Into<Value>,
    end: impl Into<Value>,
) -> Value {
    let line = line.into();
    json!({"start": {"line": line.clone(), "character": start.into()},
           "end": {"line": line, "character": end.into()}})
}

/// The character column of byte `at` in `line`, as the opened text counts.
fn column(line: &str, at: usize) -> usize {
    line[..at].chars().count()
}

/// The call-hierarchy item of `fn NAME(` in `text`, if it declares one.
pub(super) fn declaration(text: &str, uri: &str, name: &str) -> Option<Value> {
    let needle = format!("fn {name}(");
    text.split('\n').enumerate().find_map(|(number, line)| {
        let at = column(line, line.find(&needle)?) + 3;
        let here = span(number, at, at + name.chars().count());
        Some(json!({"name": name, "kind": 12, "uri": uri, "range": here, "selectionRange": here}))
    })
}

/// The word touching `character` on `line` of `text`.
pub(super) fn name_at(text: &str, line: u64, character: u64) -> Option<String> {
    let line = text.split('\n').nth(usize::try_from(line).ok()?)?;
    word_at(line, usize::try_from(character).ok()?).map(|(_, word)| word)
}

/// `caller`'s one outgoing call: the first `callee()` outside a declaration.
pub(super) fn outgoing(text: &str, uri: &str) -> Value {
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
pub(super) struct Decl {
    pub(super) uri: String,
    pub(super) line: usize,
    pub(super) start: usize,
    pub(super) name: String,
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
pub(super) struct Project {
    pub(super) root: Option<PathBuf>,
    pub(super) files: BTreeMap<String, String>,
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
    pub(super) fn locate(&self, spec: &str, near: &str) -> Option<Decl> {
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

    pub(super) fn item(&self, decl: &Decl) -> Value {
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
    pub(super) fn outgoing(&self, names: &Names, item: &Value) -> Result<Value, String> {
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
pub(super) fn words(line: &str) -> impl Iterator<Item = (usize, String)> + '_ {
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
pub(super) fn is_declaration(line: &str, start: usize) -> bool {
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
pub(super) fn extent(text: &str, decl: &Decl) -> (usize, usize) {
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
pub(super) fn call_sites<'l>(line: &'l str, name: &'l str) -> impl Iterator<Item = usize> + 'l {
    words(line).filter_map(move |(start, word)| {
        let after: String = line.chars().skip(start + word.chars().count()).collect();
        (word == name && after.trim_start().starts_with('(') && !is_declaration(line, start))
            .then_some(start)
    })
}

/// A path as a `file://` URI, escaped as the client escapes it.
pub(super) fn file_uri(path: &str) -> String {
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
pub(super) fn uri_path(uri: &str) -> String {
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
pub(super) fn frame(body: &[u8]) -> Vec<u8> {
    let mut framed = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    framed.extend_from_slice(body);
    framed
}
