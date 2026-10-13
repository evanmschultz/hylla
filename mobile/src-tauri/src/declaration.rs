//! Shipped default declarations in the phone store. A declaration is seeded only into a store
//! holding none of its keys: from then on the store's copy is the user's, and a partial one is
//! left to fail loud where it is read rather than completed behind the user's back.

use serde_json::{Map, Value};

/// A shipped default built into the binary that cannot be seeded. Seeding nothing instead would
/// leave a fresh phone with no declaration and no word of why.
#[derive(Debug)]
pub enum ShippedDeclarationError {
    NotJson(serde_json::Error),
    NotAnObject,
    MissingKey { key: &'static str },
}

impl std::fmt::Display for ShippedDeclarationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotJson(err) => write!(f, "a shipped default setting is not valid JSON: {err}"),
            Self::NotAnObject => write!(f, "a shipped default setting is not a JSON object"),
            Self::MissingKey { key } => {
                write!(f, "the shipped default settings have no value for {key}")
            }
        }
    }
}

impl std::error::Error for ShippedDeclarationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::NotJson(err) => Some(err),
            Self::NotAnObject | Self::MissingKey { .. } => None,
        }
    }
}

/// `shipped` as an object holding every one of `keys`.
pub fn shipped_object(
    keys: &[&'static str],
    shipped: &str,
) -> Result<Map<String, Value>, ShippedDeclarationError> {
    let Value::Object(object) =
        serde_json::from_str::<Value>(shipped).map_err(ShippedDeclarationError::NotJson)?
    else {
        return Err(ShippedDeclarationError::NotAnObject);
    };
    if let Some(key) = keys.iter().find(|key| !object.contains_key(**key)) {
        return Err(ShippedDeclarationError::MissingKey { key });
    }
    Ok(object)
}

/// Entries to write so an empty store carries `shipped`'s values for `keys`.
pub fn seed(
    keys: &[&'static str],
    shipped: &str,
    get: impl Fn(&str) -> Option<Value>,
) -> Result<Vec<(&'static str, Value)>, ShippedDeclarationError> {
    let shipped = shipped_object(keys, shipped)?;
    if keys.iter().any(|key| get(key).is_some()) {
        return Ok(Vec::new());
    }
    Ok(keys
        .iter()
        .map(|key| (*key, shipped[*key].clone()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEYS: [&str; 2] = ["a", "b"];

    #[test]
    fn a_shipped_default_that_cannot_be_seeded_is_an_error_not_an_empty_seed() {
        let empty = |_: &str| None;
        assert!(matches!(
            seed(&KEYS, "{ not json", empty),
            Err(ShippedDeclarationError::NotJson(_))
        ));
        assert!(matches!(
            seed(&KEYS, "[1, 2]", empty),
            Err(ShippedDeclarationError::NotAnObject)
        ));
        assert!(matches!(
            seed(&KEYS, r#"{"a": 1}"#, empty),
            Err(ShippedDeclarationError::MissingKey { key: "b" })
        ));
        // A store that already holds a key still learns the build is broken.
        assert!(seed(&KEYS, "{ not json", |_| Some(Value::Null)).is_err());

        let seeded = seed(&KEYS, r#"{"a": 1, "b": 2}"#, empty).expect("a whole default seeds");
        assert_eq!(seeded, vec![("a", Value::from(1)), ("b", Value::from(2))]);
    }
}
