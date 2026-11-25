//! A start component's declaration as JSON: the shape `hylla settings get` prints and
//! `hylla settings set` takes for the key `start_components/<name>`. It is
//! `{"words": [[part, ...], ...]}`, each part exactly one of `{"text": ...}` or
//! `{"slot": ...}`, the same shape the store and the seed file write.

use serde::Deserialize;
use serde_json::Value as Json;

use super::{StartRowsError, StartWord};
use crate::key_shape::key_like;
use crate::{ProfileName, SettingsDb};

/// The start of the settings key that names one start component: `start_components/<name>`.
pub const START_COMPONENT_KEY_PREFIX: &str = "start_components/";

/// What a message shows for a start component's key whose name part is no component name.
const UNNAMED_COMPONENT_KEY: &str = "start_components/<name>";

/// The settings key `key` as a message may show it. The name part of a start component's
/// key is typed text: when it is no component name, a fixed label stands for the whole key,
/// so key-like text typed there is never shown. Every other key is shown as given.
#[must_use]
pub fn start_row_key_shown(key: &str) -> &str {
    match key.strip_prefix(START_COMPONENT_KEY_PREFIX) {
        Some(name) if component_name(name).is_err() => UNNAMED_COMPONENT_KEY,
        _ => key,
    }
}

/// The one shape a declaration takes. `deny_unknown_fields`, so a misspelled key is refused
/// rather than dropped.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    words: Vec<StartWord>,
}

/// What a declaration holds, said when one is refused.
const SHAPE: &str = "a start component is {\"words\": [[{\"text\": ...} or {\"slot\": ...}, ...], \
                     ...]} with no other field";

/// The component `raw` names. A key-like name is refused and not shown.
fn component_name(raw: &str) -> Result<ProfileName, StartRowsError> {
    if let Some(rule) = key_like(raw) {
        return Err(StartRowsError::KeyLikeName { rule });
    }
    ProfileName::parse(raw).map_err(|e| StartRowsError::Declaration {
        reason: e.to_string(),
    })
}

/// Why a text is no declaration: the parser's words `e` when they hold no key-like text,
/// else only where the parser stopped.
fn parse_refusal(e: &serde_json::Error) -> StartRowsError {
    let said = e.to_string();
    let reason = if key_like(&said).is_some() {
        format!("line {}, column {}: {SHAPE}", e.line(), e.column())
    } else {
        format!("{said}: {SHAPE}")
    };
    StartRowsError::Declaration { reason }
}

/// The declaration of `words`, in the shape it is read in.
fn declared(words: &[StartWord]) -> Json {
    serde_json::json!({ "words": words })
}

impl SettingsDb {
    /// The stored declaration of the start component `name`: the JSON
    /// [`Self::start_component_set_declaration`] takes.
    ///
    /// # Errors
    /// [`StartRowsError::KeyLikeName`] or [`StartRowsError::Declaration`] for a name that is no
    /// component name; [`StartRowsError::ComponentNotFound`]; reconstruction or driver failures.
    pub async fn start_component_declaration(&self, name: &str) -> Result<Json, StartRowsError> {
        let component = self.start_component_get(&component_name(name)?).await?;
        Ok(declared(&component.words))
    }

    /// Replaces the words of the start component `name` with the words `declaration` holds,
    /// JSON in the shape [`Self::start_component_declaration`] gives, and returns the
    /// declaration as stored. The write is [`Self::start_component_update`]'s: every profile
    /// that names the component is checked with the new words first, and a refusal writes
    /// nothing. In the program component a profile starts with, wrapper words stand before
    /// the program word, in the order they run.
    ///
    /// # Errors
    /// [`StartRowsError::KeyLikeName`] or [`StartRowsError::Declaration`] for a name that is no
    /// component name; [`StartRowsError::Declaration`] when `declaration` is not that JSON;
    /// every refusal of [`Self::start_component_update`], among them
    /// [`StartRowsError::BreaksProfile`] naming the first profile the words would break.
    pub async fn start_component_set_declaration(
        &self,
        name: &str,
        declaration: &str,
    ) -> Result<Json, StartRowsError> {
        let name = component_name(name)?;
        let Declaration { words } =
            serde_json::from_str(declaration).map_err(|e| parse_refusal(&e))?;
        let stored = self.start_component_update(&name, &words).await?;
        Ok(declared(&stored.words))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::ProfileFault;

    /// A store with the shipped start rows.
    async fn seeded() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_start_rows().await.expect("seed");
        db
    }

    /// A declaration set by its name is stored through the update's checks and read back
    /// whole, in the shape it was given: here a wrapper word before the program word.
    ///
    /// Red: in `SettingsDb::start_component_set_declaration`, change
    /// `let stored = self.start_component_update(&name, &words).await?;` to
    /// `let stored = self.start_component_get(&name).await?;`.
    #[tokio::test]
    async fn a_set_declaration_is_stored_and_read_back_whole() {
        let db = seeded().await;
        let wrapped = json!({ "words": [[{ "text": "ful" }], [{ "text": "claude" }]] });
        let stored = db
            .start_component_set_declaration("claude-program", &wrapped.to_string())
            .await
            .expect("the wrapped program component");
        assert_eq!(stored, wrapped);
        let read = db
            .start_component_declaration("claude-program")
            .await
            .expect("the declaration");
        assert_eq!(read, wrapped);
    }

    /// A declaration with an unknown field, or of another shape, is refused and writes
    /// nothing; so is one that would break a profile that names the component, and the
    /// refusal names that profile.
    ///
    /// Red: in `Declaration`, drop `#[serde(deny_unknown_fields)]`.
    #[tokio::test]
    async fn a_declaration_that_is_no_declaration_or_breaks_a_profile_is_refused() {
        let db = seeded().await;
        let before = db
            .start_component_declaration("claude-program")
            .await
            .expect("the shipped declaration");
        for bad in [
            json!({ "words": [[{ "text": "claude" }]], "wrapper": "ful" }).to_string(),
            json!({ "words": [[{ "text": "claude", "slot": "name" }]] }).to_string(),
            json!([[{ "text": "claude" }]]).to_string(),
            "not json".to_owned(),
        ] {
            let refused = db
                .start_component_set_declaration("claude-program", &bad)
                .await
                .expect_err(&bad);
            assert!(
                matches!(&refused, StartRowsError::Declaration { .. }),
                "{bad}: {refused:?}"
            );
        }
        let breaks = json!({ "words": [[{ "text": "-oops" }]] }).to_string();
        let refused = db
            .start_component_set_declaration("claude-program", &breaks)
            .await
            .expect_err("it breaks claude-code");
        assert!(
            matches!(
                &refused,
                StartRowsError::BreaksProfile {
                    profile,
                    fault: ProfileFault::Program { .. },
                    ..
                } if profile.as_str() == "claude-code"
            ),
            "{refused:?}"
        );
        assert!(refused.to_string().contains("\"claude-code\""), "{refused}");
        let after = db
            .start_component_declaration("claude-program")
            .await
            .expect("the declaration");
        assert_eq!(after, before, "a refusal wrote nothing");
    }

    /// A start component's key is shown as given only when its name part is a component name;
    /// any other name part gives the fixed label. A key of another row is shown as given.
    ///
    /// Red: in `start_row_key_shown`, change `component_name(name).is_err()` to `false`.
    #[test]
    fn a_key_whose_name_part_is_no_component_name_is_shown_as_a_fixed_label() {
        let secret = format!("sk-ant-{}", "FAKEfake0".repeat(3));
        for name in [secret.as_str(), ""] {
            let key = format!("{START_COMPONENT_KEY_PREFIX}{name}");
            assert_eq!(
                start_row_key_shown(&key),
                "start_components/<name>",
                "{name:?}"
            );
        }
        assert_eq!(
            start_row_key_shown("start_components/claude-program"),
            "start_components/claude-program"
        );
        assert_eq!(start_row_key_shown("board.aliases"), "board.aliases");
    }

    /// A refused declaration whose parser words would quote key-like text shows only where the
    /// parser stopped, never that text.
    ///
    /// Red: in `parse_refusal`, change `if key_like(&said).is_some()` to `if false`.
    #[tokio::test]
    async fn a_refusal_never_shows_key_like_text_from_the_declaration() {
        let db = seeded().await;
        let key = format!("sk-ant-{}", "FAKEfake0".repeat(3));
        let bad = json!({ "words": key }).to_string();
        let refused = db
            .start_component_set_declaration("claude-program", &bad)
            .await
            .expect_err("words is no list");
        assert!(
            matches!(&refused, StartRowsError::Declaration { .. }),
            "{refused:?}"
        );
        assert!(!refused.to_string().contains(&key), "{refused}");
        assert!(!format!("{refused:?}").contains(&key), "{refused:?}");
    }
}
