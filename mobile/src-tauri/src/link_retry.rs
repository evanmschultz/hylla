//! The phone's declared reconnect bounds. The webview reads and enforces them (`reconnect.ts`);
//! this side only seeds the shipped default into a store that holds none of them, so a phone
//! that lost its desktop redials within limits the user can edit, never ones compiled in.

use serde_json::Value;

pub const KEY_RETRY_FIRST_MS: &str = "link.retry_first_ms";
pub const KEY_RETRY_MAX_MS: &str = "link.retry_max_ms";
pub const KEY_RETRY_ATTEMPTS: &str = "link.retry_attempts";
pub const KEY_ALIVE_CHECK_MS: &str = "link.alive_check_ms";

pub const KEYS: [&str; 4] = [
    KEY_RETRY_FIRST_MS,
    KEY_RETRY_MAX_MS,
    KEY_RETRY_ATTEMPTS,
    KEY_ALIVE_CHECK_MS,
];

pub const SHIPPED_DEFAULT: &str = include_str!("../defaults/phone-link.json");

pub fn seed(get: impl Fn(&str) -> Option<Value>) -> Vec<(&'static str, Value)> {
    crate::declaration::seed(&KEYS, SHIPPED_DEFAULT, get)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::json;

    use super::*;

    #[test]
    fn an_empty_store_gets_every_key_and_a_store_holding_any_gets_none() {
        let empty = HashMap::<String, Value>::new();
        let seeded: HashMap<_, _> = seed(|k| empty.get(k).cloned())
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        let shipped: HashMap<String, Value> =
            serde_json::from_str(SHIPPED_DEFAULT).expect("shipped default is a JSON object");
        for key in KEYS {
            assert!(
                shipped[key].as_u64().is_some_and(|n| n > 0),
                "{key} ships no positive whole number"
            );
        }
        // Both directions. Against KEYS alone a key dropped from KEYS is a key
        // the phone never seeds and no screen can set, and the loop above would
        // still pass over what was left.
        assert_eq!(seeded, shipped);

        let partial = HashMap::from([(KEY_RETRY_ATTEMPTS.to_owned(), json!(3))]);
        assert!(seed(|k| partial.get(k).cloned()).is_empty());
    }
}
