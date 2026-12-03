//! A language server stand-in that records the `initialize` params it is sent.
//!
//! Run as `recording_lsp_server <dump>`. It speaks LSP over stdio: it appends each
//! `initialize` request's params to `<dump>`, one JSON value per line, answers it with empty
//! capabilities, answers `shutdown`, and leaves on `exit` or when its input ends. Every other
//! message gets no answer. A test that asks whether a declaration reaches the wire reads the
//! dump; a real server would answer that no better while making the test depend on one being
//! installed.

use std::io::{BufRead, BufReader, Write};

use serde_json::{Value, json};

fn main() {
    let dump = std::env::args_os()
        .nth(1)
        .expect("usage: recording_lsp_server <dump>");
    let mut input = BufReader::new(std::io::stdin().lock());
    let mut output = std::io::stdout().lock();
    while let Some(message) = read(&mut input) {
        let id = message.get("id").cloned();
        match message.get("method").and_then(Value::as_str) {
            Some("initialize") => {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                let mut file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&dump)
                    .expect("open the dump");
                writeln!(file, "{params}").expect("record the params");
                write(
                    &mut output,
                    &json!({"jsonrpc": "2.0", "id": id, "result": {"capabilities": {}}}),
                );
            }
            Some("shutdown") => {
                write(
                    &mut output,
                    &json!({"jsonrpc": "2.0", "id": id, "result": null}),
                );
            }
            Some("exit") => break,
            _ => {}
        }
    }
}

/// The next framed message, or `None` when the input has ended.
fn read(input: &mut impl BufRead) -> Option<Value> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).expect("read a header") == 0 {
            return None;
        }
        let line = line.trim();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().expect("a numeric Content-Length");
        }
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body).expect("read the body");
    Some(serde_json::from_slice(&body).expect("a JSON body"))
}

fn write(output: &mut impl Write, message: &Value) {
    let body = message.to_string();
    write!(output, "Content-Length: {}\r\n\r\n{body}", body.len()).expect("write a message");
    output.flush().expect("flush a message");
}
