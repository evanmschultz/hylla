//! Shipped default declarations in the phone store. A declaration is seeded only into a store
//! holding none of its keys: from then on the store's copy is the user's, and a partial one is
//! left to fail loud where it is read rather than completed behind the user's back.

use serde_json::Value;

/// Entries to write so an empty store carries `shipped`'s values for `keys`.
pub fn seed(
    keys: &[&'static str],
    shipped: &str,
    get: impl Fn(&str) -> Option<Value>,
) -> Vec<(&'static str, Value)> {
    if keys.iter().any(|key| get(key).is_some()) {
        return Vec::new();
    }
    let Ok(Value::Object(shipped)) = serde_json::from_str::<Value>(shipped) else {
        return Vec::new();
    };
    keys.iter()
        .filter_map(|key| shipped.get(*key).map(|v| (*key, v.clone())))
        .collect()
}
