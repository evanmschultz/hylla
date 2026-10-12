//! What the phone keeps for when it has no link to the desktop. The desktop is the only truth
//! and nothing heavy ever lives here: graph databases, code, artifacts and file bytes have no key
//! at all, so they cannot be declared. The webview reads and enforces these
//! (`app/src/mobile/boardCache.ts`); this side only seeds the shipped declaration into a store
//! that holds none of it, so what is kept is the user's to change, never compiled in.

use serde_json::Value;

use crate::declaration::ShippedDeclarationError;

/// Keep the last board list read from the desktop, shown labelled as possibly stale.
pub const KEY_BOARD_LIST: &str = "offline.board_list";
/// Keep the threads of cards the person opened.
pub const KEY_OPENED_THREADS: &str = "offline.opened_threads";
/// Applets the person marked to work without the desktop.
pub const KEY_APPLETS: &str = "offline.applets";

pub const KEYS: [&str; 3] = [KEY_BOARD_LIST, KEY_OPENED_THREADS, KEY_APPLETS];

pub const SHIPPED_DEFAULT: &str = include_str!("../defaults/phone-offline.json");

pub fn seed(
    get: impl Fn(&str) -> Option<Value>,
) -> Result<Vec<(&'static str, Value)>, ShippedDeclarationError> {
    crate::declaration::seed(&KEYS, SHIPPED_DEFAULT, get)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde_json::json;

    use super::*;

    /// The shipped declaration keeps the board list and nothing else, and every key it ships
    /// is one this side seeds: a key the webview reads but nothing seeds would be undeclared
    /// on every phone.
    #[test]
    fn the_shipped_declaration_keeps_the_board_list_alone_and_seeds_every_key() {
        let shipped: HashMap<String, Value> =
            serde_json::from_str(SHIPPED_DEFAULT).expect("shipped default is a JSON object");
        assert_eq!(
            (
                shipped.get(KEY_BOARD_LIST),
                shipped.get(KEY_OPENED_THREADS),
                shipped.get(KEY_APPLETS),
                shipped.len(),
            ),
            (
                Some(&json!(true)),
                Some(&json!("none")),
                Some(&json!([])),
                3
            )
        );
        let empty = HashMap::<String, Value>::new();
        let seeded: HashMap<String, Value> = seed(|k| empty.get(k).cloned())
            .expect("the shipped default seeds")
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        assert_eq!(seeded, shipped);
        let edited = HashMap::from([(KEY_BOARD_LIST.to_owned(), json!(false))]);
        assert!(seed(|k| edited.get(k).cloned()).expect("seeds").is_empty());
    }
}
