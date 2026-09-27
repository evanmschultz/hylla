//! The shipped harness floor, pointed at a probe's stub binary.
//!
//! A probe that drives a workflow end to end substitutes a shell script for `claude`, and the
//! floor's `argv_allow` vouches `claude` and its launch flags (DL-375). Hand-writing a whole deny
//! set instead would exercise a policy nobody ships; vouching a program nothing executes would
//! leave every spawn refused at its own program name. So the shipped document is taken and exactly
//! one field moves: the stub joins the shipped list, and every shipped flag stays vouched, so a
//! stub profile carrying the shipped flags is judged by the shipped gate.

use serde_json::Value;

/// `shipped` — a deny-set document — with `program` added to the front of its `argv_allow`.
///
/// # Panics
/// If `shipped` carries no `argv_allow` array — a reshaped document must fail HERE rather than
/// silently leave the shipped list in place, which would refuse every spawn it is written for.
#[must_use]
pub fn vouching_the_stub(shipped: &Value, program: &str) -> Value {
    let mut doc = shipped.clone();
    let list = doc
        .get_mut("argv_allow")
        .and_then(Value::as_array_mut)
        .unwrap_or_else(|| panic!("the shipped floor carries no `argv_allow` array: {shipped}"));
    list.insert(0, Value::String(program.to_owned()));
    doc
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The stub joins the shipped list and every other field survives unchanged.
    #[test]
    fn the_stub_joins_the_shipped_list() {
        let shipped = json!({ "deny": ["Bash"], "argv_allow": ["claude", "--model"] });
        assert_eq!(
            vouching_the_stub(&shipped, "/tmp/stub.sh"),
            json!({ "deny": ["Bash"], "argv_allow": ["/tmp/stub.sh", "claude", "--model"] })
        );
    }
}
