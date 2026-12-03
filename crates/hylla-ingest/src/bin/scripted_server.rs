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
//! `relay` runs PROGRAM, passes both streams through, and sends NOTES after
//! each message of PROGRAM's that holds TEXT, as gopls says more after its load.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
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
    /// The error message of that refusal, code -32603.
    refuse_with: String,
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
];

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
}

struct Server {
    script: Script,
    state: Mutex<State>,
    out: Mutex<Box<dyn Write + Send>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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
        if method == Some("exit") {
            return Ok(false);
        }
        if method == Some("initialize") {
            lock(&self.state).reports_status = params
                .pointer("/capabilities/experimental/serverStatusNotification")
                .is_some_and(truthy);
        }
        if method == Some(self.script.load_on.as_str()) && !lock(&self.state).loading {
            lock(&self.state).loading = true;
            let server = Arc::clone(self);
            thread::spawn(move || server.load());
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
            self.write(&json!({"jsonrpc": "2.0", "id": id, "error": error}))?;
        } else if method != Some(self.script.mute.as_str()) {
            let result = self.answer(method, &params);
            self.write(&json!({"jsonrpc": "2.0", "id": id, "result": result}))?;
        }
        Ok(true)
    }

    fn answer(self: &Arc<Self>, method: Option<&str>, params: &Value) -> Value {
        if method == Some("initialize") {
            return json!({"capabilities": {
                "definitionProvider": true,
                "callHierarchyProvider": true,
                "implementationProvider": true,
                "typeHierarchyProvider": true,
                "hoverProvider": true,
            }});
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
        match method {
            Some("textDocument/definition") => {
                json!([{"uri": uri, "range": span(line, character, character)}])
            }
            Some("textDocument/prepareCallHierarchy") => {
                if reloads && !state.loaded {
                    return json!([]);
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
        }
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
    let line: Vec<char> = text
        .split('\n')
        .nth(usize::try_from(line).ok()?)?
        .chars()
        .collect();
    let character = usize::try_from(character).ok()?;
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    let mut start = 0;
    while start < line.len() {
        let end = start + line[start..].iter().take_while(|c| word(c)).count();
        if end > start && start <= character && character <= end {
            return Some(line[start..end].iter().collect());
        }
        start = end.max(start + 1);
    }
    None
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
    let server = Arc::new(Server {
        script,
        state: Mutex::default(),
        out: Mutex::new(out),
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
        let out = Shared::default();
        serve(script, &input[..], Box::new(out.clone())).expect("serves");
        let written = lock(&out.0).clone();
        let mut replies = Vec::new();
        let mut reader = &written[..];
        while let Some(body) = read_body(&mut reader).expect("framed") {
            replies.push(serde_json::from_slice::<Value>(&body).expect("json"));
        }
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
