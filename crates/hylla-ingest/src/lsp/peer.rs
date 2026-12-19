//! In-memory JSON-RPC peer. Only the other end of bage's connection is fake.
use super::detect::{LanguageServers, ServerCandidate};
use crate::testing::{quiescent_signal, shipped_requirements};
use bage::lsp::Client;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::sync::mpsc;

#[path = "scripted_replies.rs"]
mod named;

// Named replies are ready immediately. No worker or sleep, even for zero.
fn start_load(server: std::sync::Arc<named::Server>) {
    server.load();
}

fn wait_for_load(delay: std::time::Duration) {
    assert!(delay.is_zero());
}

pub(crate) fn named_candidate(answers: &[&[String]]) -> ServerCandidate {
    let mut candidate = quiescent_signal(Script::Named.candidate());
    candidate.args.push("0".into());
    candidate
        .args
        .extend(answers.iter().flat_map(|a| a.iter().cloned()));
    candidate
}

pub(crate) fn named_server(language: &str, answers: &[&[String]]) -> LanguageServers {
    LanguageServers::new([(language.to_owned(), vec![named_candidate(answers)])])
        .with_language_requirements(shipped_requirements())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Script {
    Named,
    Ready,
    Warm,
    Imports(ImportAnswer),
    /// One document's zero-based positions. Unlisted sites have no definition.
    Definitions(&'static [DefinitionAt]),
    Loading,
    Calls(&'static [(&'static str, &'static str)]),
    Missing(&'static str, &'static str),
}

pub(crate) type DefinitionAt = ((u64, u64), (&'static str, u64, usize));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImportAnswer {
    Found,
    Silent,
    Refused,
}

// Deadlines come from the client, not a JSON-RPC response. Feed its typed
// reply to the import batch instead of leaving an unanswered request on a timer.
impl ImportAnswer {
    pub(super) fn definition(
        self,
        root: &camino::Utf8Path,
        ask: &super::symbols::Ask<'_>,
    ) -> Result<Vec<bage::lsp::SymbolLocation>, bage::lsp::LspError> {
        let source = ask.text.lines().nth(ask.line as usize).unwrap_or_default();
        let line = if source.contains("+ target()") {
            let method = "textDocument/definition".to_owned();
            match self {
                Self::Found => 1,
                Self::Silent => {
                    return Err(bage::lsp::LspError::QueryDeadline {
                        method,
                        path: root.join(ask.path).to_string(),
                        after: std::time::Duration::from_millis(300),
                        last: "no response".into(),
                    });
                }
                Self::Refused => {
                    return Err(bage::lsp::LspError::Refused {
                        method,
                        code: Some(-32603),
                        message: "no target".into(),
                    });
                }
            }
        } else if source.trim() == "anchor()" {
            0
        } else {
            return Ok(Vec::new());
        };
        Ok(vec![bage::lsp::SymbolLocation {
            path: root.join("b.rs").to_string(),
            start_line: line,
            end_line: line,
            start_char: 7,
            end_char: 13,
        }])
    }
}

impl Script {
    pub(crate) const COMMAND: &'static str = "in-memory-server";

    pub(crate) fn candidate(self) -> ServerCandidate {
        ServerCandidate {
            peer: Some(self),
            ..ServerCandidate::new(Self::COMMAND, vec![])
        }
    }

    pub(crate) fn servers(self, language: &str) -> LanguageServers {
        let candidate = if self == Self::Loading {
            self.candidate()
        } else {
            quiescent_signal(self.candidate())
        };
        LanguageServers::new([(language.into(), vec![candidate])])
            .with_language_requirements(shipped_requirements())
    }

    pub(crate) fn rust(self) -> LanguageServers {
        self.servers("rust")
    }

    pub(crate) fn client(self, args: &[String]) -> Client {
        connect(self, args, None)
    }
}

pub(super) fn captured_shutdown(captured: mpsc::Receiver<()>) -> Client {
    connect(Script::Ready, &[], Some(captured))
}

fn connect(script: Script, args: &[String], captured: Option<mpsc::Receiver<()>>) -> Client {
    let (frames, replies) = mpsc::channel();
    let named = (script == Script::Named).then(|| {
        let replies = named::parse(args).expect("valid scripted replies");
        assert!(replies.load.is_zero() && replies.reload.is_zero() && replies.names.is_some());
        named::Server::new(replies, Box::new(ReplyFrames(frames.clone()))).expect("open script log")
    });
    Client::from_conn(
        PeerReader {
            frames: replies,
            current: Cursor::new(Vec::new()),
        },
        PeerWriter {
            named,
            frames,
            pending: Vec::new(),
            captured,
            script,
            documents: BTreeMap::new(),
        },
    )
}

struct PeerReader {
    frames: mpsc::Receiver<Option<Vec<u8>>>,
    current: Cursor<Vec<u8>>,
}
impl Read for PeerReader {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        loop {
            let read = self.current.read(bytes)?;
            if read != 0 {
                return Ok(read);
            }
            match self.frames.recv() {
                Ok(Some(frame)) => self.current = Cursor::new(frame),
                Ok(None) | Err(_) => return Ok(0),
            }
        }
    }
}

struct ReplyFrames(mpsc::Sender<Option<Vec<u8>>>);

impl Write for ReplyFrames {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .send(Some(bytes.to_vec()))
            .map_err(|_| std::io::ErrorKind::BrokenPipe)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct PeerWriter {
    named: Option<std::sync::Arc<named::Server>>,
    frames: mpsc::Sender<Option<Vec<u8>>>,
    pending: Vec<u8>,
    captured: Option<mpsc::Receiver<()>>,
    script: Script,
    documents: BTreeMap<String, String>,
}
impl Write for PeerWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.pending.extend_from_slice(bytes);
        while let Some(header_end) = self.pending.windows(4).position(|w| w == b"\r\n\r\n") {
            let header = std::str::from_utf8(&self.pending[..header_end]).unwrap();
            let length: usize = header
                .strip_prefix("Content-Length: ")
                .expect("LSP frame length")
                .parse()
                .unwrap();
            let end = header_end + 4 + length;
            if self.pending.len() < end {
                break;
            }
            let request: serde_json::Value =
                serde_json::from_slice(&self.pending[header_end + 4..end]).unwrap();
            self.pending.drain(..end);
            if let Some(server) = &self.named {
                if !server.handle(&request)? {
                    self.frames.send(None).expect("reader EOF");
                }
            } else {
                self.answer(&request);
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl PeerWriter {
    fn send(&self, message: &Value) {
        let body = message.to_string();
        self.frames
            .send(Some(
                format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes(),
            ))
            .expect("live client reader");
    }

    fn answer(&mut self, request: &Value) {
        let method = request["method"].as_str().expect("client method");
        let params = &request["params"];
        let doc = &params["textDocument"];
        let uri = doc["uri"].as_str().unwrap_or_default();
        match method {
            "exit" => self.frames.send(None).expect("reader EOF"),
            "initialized" if self.script != Script::Loading => {
                self.send(&json!({
                    "jsonrpc":"2.0", "method":"experimental/serverStatus",
                    "params":{"quiescent":true}
                }));
            }
            "textDocument/didChange" => {
                self.documents.insert(
                    uri.into(),
                    params["contentChanges"][0]["text"].as_str().unwrap().into(),
                );
            }
            "textDocument/didOpen" => {
                self.documents
                    .insert(uri.into(), doc["text"].as_str().unwrap().into());
            }
            _ => {}
        }
        let Some(id) = request.get("id") else { return };
        let line = params["position"]["line"].as_u64().unwrap_or_default();
        let text = self.documents.get(uri).map_or("", String::as_str);
        let source = text
            .lines()
            .nth(usize::try_from(line).unwrap())
            .unwrap_or_default();
        if let Script::Missing(on, at) = self.script
            && method == on
            && source.contains(at)
        {
            self.send(&json!({"jsonrpc":"2.0", "id":id, "error":{
                "code":-32603, "message":"needed [compiler-tool] missing"
            }}));
            return;
        }
        let result = match method {
            "initialize" => {
                json!({"capabilities":{"definitionProvider":true,"callHierarchyProvider":true,"implementationProvider":true,"hoverProvider":true}})
            }
            "textDocument/definition" if let Script::Definitions(sites) = self.script => {
                let column = params["position"]["character"].as_u64().unwrap();
                Value::Array(sites.iter().filter(|(at, _)| *at == (line, column))
                    .map(|(_, (uri, row, col))| json!({"uri":uri, "range":span(*row, *col, *col)}))
                    .collect())
            }
            "textDocument/definition" => {
                json!([{"uri":uri, "range":{"start":params["position"], "end":params["position"]}}])
            }
            // LOADING_LIB declares caller and callee. A declaration outside the
            // script (notably `hidden`) deliberately has no hierarchy item.
            "textDocument/prepareCallHierarchy" => {
                let declarations = [
                    "caller", "callee", "target", "area", "f", "g", "h", "k", "lone", "sibling",
                ];
                let found = declarations.into_iter().find_map(|name| {
                    let column = source.find(&format!("fn {name}("))? + 3;
                    Some(item(uri, name, line, column))
                });
                Value::Array(found.into_iter().collect())
            }
            "callHierarchy/outgoingCalls" => self.outgoing(&params["item"]),
            _ => Value::Null,
        };
        self.send(&json!({"jsonrpc":"2.0", "id":id, "result":result}));
        if method == "shutdown"
            && let Some(captured) = &self.captured
        {
            // The deadline starts after write returns. Require actual reader capture first.
            captured
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("reader captured shutdown reply");
        }
    }

    fn outgoing(&self, caller: &Value) -> Value {
        let file = caller["uri"].as_str().expect("call item URI");
        let text = &self.documents[file];
        if self.script == Script::Warm && caller["name"] == "caller" {
            // Initially target is at the top of z.rs. Never read the disk:
            // the held version moves only when the client tells us new bytes.
            let target = format!("{}/z.rs", file.rsplit_once('/').unwrap().0);
            let line = self.documents.get(&target).map_or(0, |doc| {
                doc.lines()
                    .position(|s| s.contains("fn target("))
                    .expect("target declared") as u64
            });
            return json!([{"to":item(&target,"target",line,7), "fromRanges":[span(3,7,13)]}]);
        }
        if let Script::Calls(edges) = self.script {
            let (dir, _) = file.rsplit_once('/').unwrap();
            let mut calls = Vec::new();
            for &(from, target) in edges {
                if caller["name"] != from {
                    continue;
                }
                // These fixtures put each callee at line 0 in its own module,
                // and the call expression at line 1 in the caller's file.
                let module = if target == "lone" { "d" } else { "b" };
                let site = text
                    .lines()
                    .nth(1)
                    .unwrap()
                    .find(&format!("{target}("))
                    .unwrap();
                calls.push(json!({
                    "to": item(&format!("{dir}/{module}.rs"), target, 0, 7),
                    "fromRanges": [span(1, site, site + target.len())]
                }));
            }
            return Value::Array(calls);
        }
        if self.script != Script::Loading
            && caller["name"] == "caller"
            && text.starts_with(crate::testing::LOADING_LIB)
        {
            return json!([{"to":item(file,"callee",4,7), "fromRanges":[span(1,4,10)]}]);
        }
        json!([])
    }
}

fn span(line: u64, start: usize, end: usize) -> Value {
    json!({"start":{"line":line, "character":start}, "end":{"line":line, "character":end}})
}

fn item(uri: &str, name: &str, line: u64, column: usize) -> Value {
    let range = span(line, column, column + name.len());
    json!({"name":name,"kind":12,"uri":uri,"range":range,"selectionRange":range})
}
