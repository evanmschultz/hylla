//! In-memory JSON-RPC peer. Only the other end of bage's connection is fake.
use super::detect::{LanguageServers, ServerCandidate};
use crate::testing::{quiescent_signal, shipped_requirements};
use bage::lsp::Client;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Script {
    Ready,
    Loading,
    Calls(&'static [(&'static str, &'static str)]),
    Missing(&'static str, &'static str),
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

    pub(crate) fn client(self) -> Client {
        connect(self, None)
    }
}

pub(super) fn captured_shutdown(captured: mpsc::Receiver<()>) -> Client {
    connect(Script::Ready, Some(captured))
}

fn connect(script: Script, captured: Option<mpsc::Receiver<()>>) -> Client {
    let (frames, replies) = mpsc::channel();
    Client::from_conn(
        PeerReader {
            frames: replies,
            current: Cursor::new(Vec::new()),
        },
        PeerWriter {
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
struct PeerWriter {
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
            self.answer(&request);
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
