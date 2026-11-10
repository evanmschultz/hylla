//! Wire accounting includes the text copy emitted by the MCP structured-result adapter.

use rmcp::model::{CallToolResult, RequestId};

pub(crate) fn wire_bytes(
    result: &CallToolResult,
    id: &RequestId,
) -> Result<usize, serde_json::Error> {
    serde_json::to_vec(&serde_json::json!({
        "jsonrpc": "2.0", "id": id, "result": result,
    }))
    .map(|bytes| bytes.len() + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_counts_escaped_text_copy_and_actual_request_id() {
        let value = serde_json::json!({"body": "\"\\\nλ".repeat(1024)});
        let dto_bytes = serde_json::to_vec(&value).expect("DTO").len();
        let result = CallToolResult::structured(value);
        let id = RequestId::String("request-identity".repeat(100).into());
        let measured = wire_bytes(&result, &id).expect("measure");
        assert!(measured > dto_bytes * 2);
        let actual = serde_json::to_vec(&serde_json::json!({
            "jsonrpc":"2.0", "id":id, "result":result,
        }))
        .expect("wire");
        assert_eq!(measured, actual.len() + 1);
    }
}
