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

use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Write};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

#[path = "../lsp/scripted_replies.rs"]
mod replies;
use replies::{Script, Server, frame, notes, parse};

fn start_load(server: Arc<Server>) {
    thread::spawn(move || server.load());
}

fn wait_for_load(delay: Duration) {
    thread::sleep(delay);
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
    let server = Server::new(script, out)?;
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
    use super::replies::*;
    use super::*;
    use std::sync::Mutex;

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
