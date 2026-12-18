use std::io::{self, Write};

use rmcp::{
    ErrorData,
    model::{CallToolResult, ProtocolVersion, ResultType},
};
use serde::Serialize;
use serde_json::json;

// Every non-mutating Work tool of the registry, and the search, whose only write is
// the embedding cache it fills before it reads. A tool that writes the board is never
// listed: its write lands before the size is known, so a refusal would hide it.
// `reads_match_the_registry` ties this list to the registry.
const READS: &[&str] = &[
    "hylla_card_get",
    "hylla_card_children",
    "hylla_card_history",
    "hylla_card_outline",
    "hylla_board_entry_get",
    "hylla_board_get",
    "hylla_board_search",
    "hylla_board_pending",
    "hylla_board_columns",
    "hylla_board_next",
    "hylla_board_agents",
    "hylla_board_holes",
    "hylla_board_queue",
    "hylla_board_embed_failed",
];

/// The listed reads whose registry entry is mutating only through a cache fill.
#[cfg(test)]
const CACHE_FILLS: &[&str] = &["hylla_board_search"];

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

/// Gives `result` the shape the transport sends to a peer on `version`: a peer older
/// than 2026-07-28, or one with no negotiated version, gets no `"complete"` result type.
pub(super) fn wire_shape(result: &mut CallToolResult, version: Option<&ProtocolVersion>) {
    let current = version.is_some_and(|v| v.as_str() >= ProtocolVersion::V_2026_07_28.as_str());
    if !current && result.result_type.as_ref() == Some(&ResultType::COMPLETE) {
        result.result_type = None;
    }
}

/// The bytes of the error frame the transport sends for `error` under `id`.
fn error_frame(id: &impl Serialize, error: &ErrorData) -> Result<usize, ErrorData> {
    let envelope = b"{\"jsonrpc\":\"2.0\",\"id\":,\"error\":}\n".len();
    Ok(envelope
        .saturating_add(encoded(id)?)
        .saturating_add(encoded(error)?))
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
    let bytes = encoded(&Frame {
        jsonrpc: "2.0",
        id,
        result,
    })?
    .saturating_add(1);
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
            "Card body exceeds the reply budget, so its text cannot be read while this budget holds.",
            Some(
                json!({ "hylla_error": "board-reply-item-too-large", "card_id": card_id,
                "field": "body", "max_wire_bytes": limit, "wire_bytes": bytes,
                "body_bytes": body.len() }),
            ),
        );
        // Do not reflect a large card key if it would defeat the refusal.
        if error_frame(id, &error)? <= limit {
            return Err(error);
        }
    }
    let error = ErrorData::invalid_params(
        if name == "hylla_board_get" {
            "Board reply too large. Retry with a smaller limit or name only the cards you need in card_ids."
        } else {
            "Board read exceeds its reply budget. Request less detail where available."
        },
        Some(
            json!({ "hylla_error": "board-reply-too-large", "max_wire_bytes": limit,
            "wire_bytes": bytes }),
        ),
    );
    if error_frame(id, &error)? <= limit {
        return Err(error);
    }
    // The id is the client's to choose and must be echoed; everything else shrinks
    // to the code alone.
    Err(ErrorData::invalid_params(
        "Board read exceeds its reply budget.",
        Some(json!({ "hylla_error": "board-reply-too-large" })),
    ))
}

#[cfg(test)]
mod tests {
    use rmcp::model::ContentBlock;

    use super::*;
    use crate::registry::{REGISTRY, ToolCategory};

    #[test]
    fn reads_match_the_registry() {
        for read in READS {
            let spec = crate::registry::find(read).unwrap_or_else(|| panic!("{read} unregistered"));
            assert!(!spec.planned, "{read} is not wired");
            assert_eq!(
                spec.mutating,
                CACHE_FILLS.contains(read),
                "{read} writes the board"
            );
        }
        for spec in REGISTRY {
            if spec.category == ToolCategory::Work && !spec.mutating && !spec.planned {
                assert!(
                    READS.contains(&spec.wire_name),
                    "{} is unbounded",
                    spec.wire_name
                );
            }
        }
        assert!(read_name("hylla_board_available").is_none());
    }

    #[test]
    fn a_legacy_peer_is_measured_without_the_complete_result_type() {
        let legacy = ProtocolVersion::KNOWN_VERSIONS
            .iter()
            .find(|v| v.as_str() < ProtocolVersion::V_2026_07_28.as_str())
            .expect("a legacy version");
        let current = ProtocolVersion::V_2026_07_28;
        for (version, kept) in [(None, false), (Some(legacy), false), (Some(&current), true)] {
            let mut result = CallToolResult::success(vec![ContentBlock::text("x")]);
            assert_eq!(result.result_type, Some(ResultType::COMPLETE));
            wire_shape(&mut result, version);
            assert_eq!(result.result_type.is_some(), kept, "{version:?}");
        }
    }

    #[test]
    fn a_counted_frame_matches_its_bytes_and_a_refusal_fits_the_budget() {
        let result = CallToolResult::success(vec![ContentBlock::text("\"é".repeat(300))]);
        let id = json!("reply");
        let wire = serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
            .expect("frame")
            .len()
            + 1;
        assert!(check("hylla_board_get", &id, &result, wire).is_ok());
        let budget = wire - 1;
        let refused = check("hylla_board_get", &id, &result, budget).expect_err("one byte over");
        let data = refused.data.as_ref().expect("data");
        assert_eq!(data["wire_bytes"], wire);
        assert!(error_frame(&id, &refused).expect("size") <= budget);

        // As the client's id grows, the refusal shrinks to the bare code, and goes over
        // the budget only once the bare code cannot fit either.
        let bare = json!({ "hylla_error": "board-reply-too-large" });
        let mut shrank = false;
        // From the length of `id` up, the result frame is at least `wire` bytes.
        for length in "reply".len()..wire {
            let long_id = json!("i".repeat(length));
            let refused = check("hylla_board_get", &long_id, &result, budget).expect_err("over");
            let is_bare = refused.data.as_ref() == Some(&bare);
            let fits = error_frame(&long_id, &refused).expect("size") <= budget;
            assert!(
                fits || is_bare,
                "id of {length} bytes: a fuller refusal went over"
            );
            shrank |= is_bare && fits;
        }
        assert!(shrank, "no id length reached the bare refusal");
    }
}
