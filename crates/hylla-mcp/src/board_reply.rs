use std::io::{self, Write};

use rmcp::{ErrorData, model::CallToolResult};
use serde::Serialize;
use serde_json::json;

const READS: &[&str] = &[
    "hylla_card_get", "hylla_card_children", "hylla_card_history", "hylla_card_outline",
    "hylla_board_entry_get", "hylla_board_get", "hylla_board_search", "hylla_board_pending",
    "hylla_board_columns", "hylla_board_next", "hylla_board_available", "hylla_board_holes",
    "hylla_board_queue", "hylla_board_embed_failed",
];

pub(super) fn read_name(name: &str) -> Option<&'static str> {
    READS.iter().copied().find(|&read| read == name)
}

#[derive(Default)]
struct Count(usize);

impl Write for Count {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encoded(value: &impl Serialize) -> Result<usize, ErrorData> {
    let mut count = Count::default();
    serde_json::to_writer(&mut count, value)
        .map_err(|_| ErrorData::internal_error("cannot encode board reply", None))?;
    Ok(count.0)
}

#[derive(Serialize)]
struct Frame<'a, I> {
    jsonrpc: &'static str,
    id: &'a I,
    result: &'a CallToolResult,
}

pub(super) fn check(
    name: &str,
    id: &impl Serialize,
    result: &CallToolResult,
    limit: usize,
) -> Result<(), ErrorData> {
    let bytes = encoded(&Frame { jsonrpc: "2.0", id, result })?.saturating_add(1);
    if bytes <= limit {
        return Ok(());
    }

    // The structured body string alone must exceed the budget. This conservative
    // lower bound cannot mistake a large thread, card title or collection for a body.
    if name == "hylla_card_get"
        && let Some(card) = &result.structured_content
        && let Some(body) = card.get("body").and_then(|v| v.as_str())
        && let Some(card_id) = card.get("card_id").and_then(|v| v.as_str())
        && encoded(&body)? > limit
    {
        let error = ErrorData::invalid_params(
            "Card body exceeds the reply budget. Request the card outline instead.",
            Some(json!({ "hylla_error": "board-reply-item-too-large", "card_id": card_id,
                "field": "body", "max_wire_bytes": limit, "wire_bytes": bytes,
                "body_bytes": body.len() })),
        );
        // Do not reflect a large card key if it would defeat the refusal.
        let envelope = b"{\"jsonrpc\":\"2.0\",\"id\":,\"error\":}\n".len();
        if envelope.saturating_add(encoded(id)?).saturating_add(encoded(&error)?) <= limit {
            return Err(error);
        }
    }
    Err(ErrorData::invalid_params(
        "Board read exceeds its reply budget. Request less detail where available.",
        Some(json!({ "hylla_error": "board-reply-too-large", "max_wire_bytes": limit,
            "wire_bytes": bytes })),
    ))
}
