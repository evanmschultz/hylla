//! The phone's declared reconnect bounds. The webview reads and enforces them (`reconnect.ts`);
//! this side only seeds the shipped default into a store that holds none of them, so a phone
//! that lost its desktop redials within limits the user can edit, never ones compiled in.

use serde_json::Value;

use crate::declaration::ShippedDeclarationError;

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

pub fn seed(
    get: impl Fn(&str) -> Option<Value>,
) -> Result<Vec<(&'static str, Value)>, ShippedDeclarationError> {
    crate::declaration::seed(&KEYS, SHIPPED_DEFAULT, get)
}

/// Retry counts an earlier build seeded that a desktop restart outlasts. The phone has no screen
/// that sets the count, so a store holding one of these never chose it: it was seeded.
pub const RETIRED_RETRY_ATTEMPTS: [u64; 1] = [10];

/// Entries to write so a store still on a retired seeded count carries the shipped one, and a
/// paired phone keeps redialling through a desktop restart. Any other count is the user's and
/// gets nothing. Once lifted the stored count is no longer retired, so this writes once.
pub fn lift(
    get: impl Fn(&str) -> Option<Value>,
) -> Result<Vec<(&'static str, Value)>, ShippedDeclarationError> {
    lift_to(SHIPPED_DEFAULT, get)
}

fn lift_to(
    shipped: &str,
    get: impl Fn(&str) -> Option<Value>,
) -> Result<Vec<(&'static str, Value)>, ShippedDeclarationError> {
    let shipped = crate::declaration::shipped_object(&[KEY_RETRY_ATTEMPTS], shipped)?;
    let held = get(KEY_RETRY_ATTEMPTS).and_then(|v| v.as_u64());
    if !held.is_some_and(|n| RETIRED_RETRY_ATTEMPTS.contains(&n)) {
        return Ok(Vec::new());
    }
    let count = &shipped[KEY_RETRY_ATTEMPTS];
    Ok(if count.as_u64() == held {
        Vec::new()
    } else {
        vec![(KEY_RETRY_ATTEMPTS, count.clone())]
    })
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
            .expect("the shipped default seeds")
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
        assert!(
            seed(|k| partial.get(k).cloned())
                .expect("the shipped default seeds")
                .is_empty()
        );
    }

    #[test]
    fn a_retired_count_is_lifted_to_the_shipped_one_and_every_other_count_is_left() {
        let shipped: HashMap<String, Value> =
            serde_json::from_str(SHIPPED_DEFAULT).expect("shipped default is a JSON object");
        let count = |n: Value| HashMap::from([(KEY_RETRY_ATTEMPTS.to_owned(), n)]);

        for retired in RETIRED_RETRY_ATTEMPTS {
            let held = count(json!(retired));
            assert_eq!(
                lift(|k| held.get(k).cloned()).expect("the shipped default parses"),
                vec![(KEY_RETRY_ATTEMPTS, shipped[KEY_RETRY_ATTEMPTS].clone())],
                "a store on the retired count {retired} was not lifted"
            );
        }
        // A shipped count that is itself retired would be lifted to itself on every launch.
        let shipped_count = shipped[KEY_RETRY_ATTEMPTS].as_u64().expect("whole number");
        assert!(!RETIRED_RETRY_ATTEMPTS.contains(&shipped_count));

        for users in [
            json!(3),
            json!(20),
            json!(shipped_count),
            json!("10"),
            json!(-10),
        ] {
            let held = count(users.clone());
            assert!(
                lift(|k| held.get(k).cloned())
                    .expect("the shipped default parses")
                    .is_empty(),
                "the count {users} is the user's and was changed"
            );
        }
        let empty = HashMap::<String, Value>::new();
        assert!(
            lift(|k| empty.get(k).cloned())
                .expect("the shipped default parses")
                .is_empty()
        );
    }

    /// A broken shipped default is a broken build. Lifting nothing would leave a paired phone on
    /// the retired count with no word of why, so the boot must hear it, whatever the store holds.
    #[test]
    fn a_shipped_default_that_cannot_be_read_fails_the_lift() {
        for held in [json!(RETIRED_RETRY_ATTEMPTS[0]), json!(3)] {
            let store = HashMap::from([(KEY_RETRY_ATTEMPTS.to_owned(), held.clone())]);
            for broken in ["{ not json", "[64]", r#"{"link.retry_max_ms": 5000}"#] {
                assert!(
                    lift_to(broken, |k| store.get(k).cloned()).is_err(),
                    "the shipped default {broken:?} lifted {held} without an error"
                );
            }
        }
    }
}
