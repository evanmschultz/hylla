//! How often the phone looks at which of its networks reaches the desktop. The webview reads and
//! enforces it (`reconnect.ts`): a change of network — Wi-Fi joined or left, Tailscale up or
//! down — redials at once, so the fastest network there now wins. This side only seeds the
//! shipped default into a store holding none of it. Seeded apart from the redial bounds, so a
//! phone that already holds those still gets this.

use serde_json::Value;

use crate::declaration::ShippedDeclarationError;

/// Milliseconds between looks at the phone's routes to the desktop. A look reads the routing
/// table only; nothing is sent.
pub const KEY_PATH_CHECK_MS: &str = "link.path_check_ms";

pub const KEYS: [&str; 1] = [KEY_PATH_CHECK_MS];

pub const SHIPPED_DEFAULT: &str = include_str!("../defaults/phone-route.json");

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

    #[test]
    fn the_shipped_look_is_every_second_and_an_edit_is_kept() {
        let empty = HashMap::<String, Value>::new();
        let seeded = seed(|k| empty.get(k).cloned()).expect("the shipped default seeds");
        let edited = HashMap::from([(KEY_PATH_CHECK_MS.to_owned(), json!(5000))]);
        assert_eq!(
            (
                seeded,
                seed(|k| edited.get(k).cloned()).expect("seeds").is_empty()
            ),
            (vec![(KEY_PATH_CHECK_MS, json!(1000))], true)
        );
    }
}
