//! An MCP server stand-in whose board refuses a card read.
//!
//! It speaks newline-delimited JSON-RPC over stdio. It answers `initialize`, skips every
//! notification, and answers the one call it expects, `hylla_card_get` of card `selection`
//! without threads, with a tool error saying the board denied access. Any other request is a
//! fault of the caller: it exits with a message and no answer, so the caller fails.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

fn main() {
    let mut output = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("read a line");
        let request: Value = serde_json::from_str(&line).expect("a JSON line");
        let Some(id) = request.get("id") else {
            continue;
        };
        let result = if request["method"] == "initialize" {
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "serverInfo": {"name": "fixture", "version": "1"},
            })
        } else {
            let expected = json!({
                "name": "hylla_card_get",
                "arguments": {"card_id": "selection", "include_threads": false},
            });
            if request["method"] != "tools/call" || request["params"] != expected {
                eprintln!("refusing_board_mcp: unexpected request {request}");
                std::process::exit(1);
            }
            json!({"isError": true, "content": [{"type": "text", "text": "board access denied"}]})
        };
        let answer = json!({"jsonrpc": "2.0", "id": id, "result": result});
        writeln!(output, "{answer}").expect("write an answer");
        output.flush().expect("flush an answer");
    }
}
