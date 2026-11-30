//! A start row's declaration as JSON: the shape `hylla settings get` prints and
//! `hylla settings set` takes for the keys `start_components/<name>` and
//! `start_profiles/<name>`. A component is `{"words": [[part, ...], ...]}`, each part exactly
//! one of `{"text": ...}` or `{"slot": ...}`. A profile is
//! `{"before_text": ..., "components": [{"component": ..., "optional": ...}, ...]}`, with
//! `"model": ...`, the profile's default model, when it names one. Both are the shapes the
//! store and the seed files write.

use serde::Deserialize;
use serde_json::Value as Json;

use super::{
    ProfileDeclaration, StartEntry, StartProfile, StartRowsError, StartWord, check_profile_model,
    stored_entries,
};
use crate::key_shape::key_like;
use crate::{ProfileName, SettingsDb};

/// The start of the settings key that names one start component: `start_components/<name>`.
pub const START_COMPONENT_KEY_PREFIX: &str = "start_components/";

/// The start of the settings key that names one start profile: `start_profiles/<name>`.
pub const START_PROFILE_KEY_PREFIX: &str = "start_profiles/";

/// What a component declaration holds, said when one is refused.
const COMPONENT_SHAPE: &str = "a start component is {\"words\": [[{\"text\": ...} or {\"slot\": \
                               ...}, ...], ...]} with no other field";

/// What a profile declaration holds, said when one is refused.
const PROFILE_SHAPE: &str = "a start profile is {\"before_text\": ..., \"components\": \
                             [{\"component\": ..., \"optional\": true or false}, ...]}, and \
                             \"model\": ... when it names a default model, with no other field";

/// The kind of start row a key or a declaration is for.
#[derive(Clone, Copy)]
pub(super) enum Row {
    Component,
    Profile,
}

impl Row {
    /// The start of the settings key that names a row of this kind.
    fn prefix(self) -> &'static str {
        match self {
            Self::Component => START_COMPONENT_KEY_PREFIX,
            Self::Profile => START_PROFILE_KEY_PREFIX,
        }
    }

    /// What a message shows for a key of this kind whose name part is no row name.
    fn unnamed_key(self) -> &'static str {
        match self {
            Self::Component => "start_components/<name>",
            Self::Profile => "start_profiles/<name>",
        }
    }

    /// What a declaration of this kind holds, said when one is refused.
    fn shape(self) -> &'static str {
        match self {
            Self::Component => COMPONENT_SHAPE,
            Self::Profile => PROFILE_SHAPE,
        }
    }

    /// The refusal of a declaration of this kind, or of its name, for `reason`.
    fn refused(self, reason: String) -> StartRowsError {
        let row = match self {
            Self::Component => "component",
            Self::Profile => "profile",
        };
        StartRowsError::Declaration { row, reason }
    }
}

/// What a message shows for a key that holds key-like text and names no start row.
const KEY_NOT_SHOWN: &str = "<key>";

/// The settings key `key` as a message may show it. A key is typed text, so key-like text in
/// it is never shown. The key of a start component or a start profile whose name part is no
/// row name is shown as a fixed label of its kind. Any other key that holds key-like text is
/// shown as `<key>`. Every other key is shown as given.
#[must_use]
pub fn settings_key_shown(key: &str) -> &str {
    for row in [Row::Component, Row::Profile] {
        if let Some(name) = key.strip_prefix(row.prefix()) {
            return if row_name(row, name).is_ok() {
                key
            } else {
                row.unnamed_key()
            };
        }
    }
    if key_like(key).is_some() {
        KEY_NOT_SHOWN
    } else {
        key
    }
}

/// What a set of a start row's declaration did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartRowSet {
    /// The declaration as stored.
    pub stored: Json,
    /// Whether the set made the row; `false` when it replaced one of that name.
    pub made: bool,
    /// The declaration the set replaced, read in the write's own transaction; `None` when
    /// the set made the row, or when the row it replaced did not read.
    pub previous: Option<Json>,
}

/// The one shape a component declaration takes. `deny_unknown_fields`, so a misspelled key is
/// refused rather than dropped.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    words: Vec<StartWord>,
}

/// The row name `raw` gives, for a row of kind `row`. A key-like name is refused and not
/// shown.
pub(super) fn row_name(row: Row, raw: &str) -> Result<ProfileName, StartRowsError> {
    if let Some(rule) = key_like(raw) {
        return Err(StartRowsError::KeyLikeName { rule });
    }
    ProfileName::parse(raw).map_err(|e| row.refused(e.to_string()))
}

/// The declaration `text` holds, for a row of kind `row`.
fn parse<T: serde::de::DeserializeOwned>(row: Row, text: &str) -> Result<T, StartRowsError> {
    serde_json::from_str(text).map_err(|e| not_parsed(row, &e))
}

/// Why `e` stopped a declaration of kind `row`: the parser's words when they hold no key-like
/// text, else only where the parser stopped.
fn not_parsed(row: Row, e: &serde_json::Error) -> StartRowsError {
    let said = e.to_string();
    let shape = row.shape();
    let reason = if key_like(&said).is_some() {
        format!("line {}, column {}: {shape}", e.line(), e.column())
    } else {
        format!("{said}: {shape}")
    };
    row.refused(reason)
}

/// The declaration of `words`, in the shape it is read in.
pub(super) fn declared(words: &[StartWord]) -> Json {
    serde_json::json!({ "words": words })
}

/// The declaration of `profile`, in the shape it is read in.
pub(super) fn declared_profile(profile: &StartProfile) -> Json {
    let components = stored_entries(&profile.components);
    let mut declared =
        serde_json::json!({ "before_text": profile.before, "components": components });
    if !profile.model.is_empty() {
        declared["model"] = Json::String(profile.model.clone());
    }
    declared
}

impl SettingsDb {
    /// The stored declaration of the start component `name`: the JSON
    /// [`Self::start_component_set_declaration`] takes.
    ///
    /// # Errors
    /// [`StartRowsError::KeyLikeName`] or [`StartRowsError::Declaration`] for a name that is no
    /// component name; [`StartRowsError::ComponentNotFound`]; reconstruction or driver failures.
    pub async fn start_component_declaration(&self, name: &str) -> Result<Json, StartRowsError> {
        let name = row_name(Row::Component, name)?;
        let component = self.start_component_get(&name).await?;
        Ok(declared(&component.words))
    }

    /// Stores the start component `name` with the words `declaration` holds, JSON in the
    /// shape [`Self::start_component_declaration`] gives, and says what it stored and whether
    /// it made the component. With a component of that name the write is
    /// [`Self::start_component_update`]'s: every profile that names the component is checked
    /// with the new words first. With none it is [`Self::start_component_create`]'s. A refusal
    /// writes nothing. In the program component a profile starts with, wrapper words stand
    /// before the program word, in the order they run.
    ///
    /// # Errors
    /// [`StartRowsError::KeyLikeName`] or [`StartRowsError::Declaration`] for a name that is no
    /// component name; [`StartRowsError::Declaration`] when `declaration` is not that JSON;
    /// every refusal of [`Self::start_component_update`], among them
    /// [`StartRowsError::BreaksProfile`] naming the first profile the words would break, and of
    /// [`Self::start_component_create`].
    pub async fn start_component_set_declaration(
        &self,
        name: &str,
        declaration: &str,
    ) -> Result<StartRowSet, StartRowsError> {
        let name = row_name(Row::Component, name)?;
        let Declaration { words } = parse(Row::Component, declaration)?;
        // A rival can create or delete the component between two calls, so each miss tries
        // the other call once.
        let mut made = false;
        let mut stored = self.start_component_replace(&name, &words).await;
        if matches!(stored, Err(StartRowsError::ComponentNotFound { .. })) {
            made = true;
            stored = self
                .start_component_create(&name, &words)
                .await
                .map(|row| (None, row));
        }
        if matches!(stored, Err(StartRowsError::ComponentExists { .. })) {
            made = false;
            stored = self.start_component_replace(&name, &words).await;
        }
        let (previous, stored) = stored?;
        Ok(StartRowSet {
            stored: declared(&stored.words),
            made,
            previous: previous.map(|row| declared(&row.words)),
        })
    }

    /// The stored declaration of the start profile `name`: the JSON
    /// [`Self::start_profile_set_declaration`] takes.
    ///
    /// # Errors
    /// [`StartRowsError::KeyLikeName`] or [`StartRowsError::Declaration`] for a name that is no
    /// profile name; [`StartRowsError::ProfileNotFound`]; reconstruction or driver failures.
    pub async fn start_profile_declaration(&self, name: &str) -> Result<Json, StartRowsError> {
        let name = row_name(Row::Profile, name)?;
        let profile = self.start_profile_get(&name).await?;
        Ok(declared_profile(&profile))
    }

    /// Stores the start profile `name` as `declaration` holds it, JSON in the shape
    /// [`Self::start_profile_declaration`] gives, and says what it stored and whether it made
    /// the profile. With
    /// no profile of that name the write is [`Self::start_profile_create`]'s, else
    /// [`Self::start_profile_update`]'s, so every check a written profile gets runs: each
    /// component it names exists, the whole line validates, and the before text is plain
    /// `NAME=value` words. A profile an agent type names may change; a change that leaves its
    /// line invalid is refused. A refusal writes nothing.
    ///
    /// # Errors
    /// [`StartRowsError::KeyLikeName`] or [`StartRowsError::Declaration`] for a name, the
    /// profile's or a component's, that is no row name; [`StartRowsError::Declaration`] when
    /// `declaration` is not that JSON; every refusal of [`Self::start_profile_create`] and
    /// [`Self::start_profile_update`], among them [`StartRowsError::UnknownComponents`] and
    /// [`StartRowsError::Profile`] naming the fault.
    pub async fn start_profile_set_declaration(
        &self,
        name: &str,
        declaration: &str,
    ) -> Result<StartRowSet, StartRowsError> {
        let name = row_name(Row::Profile, name)?;
        let typed: ProfileDeclaration = parse(Row::Profile, declaration)?;
        check_profile_model(&name, &typed.model)?;
        let before = typed.before_text;
        let places = typed
            .components
            .into_iter()
            .map(|e| {
                Ok(StartEntry {
                    component: row_name(Row::Profile, &e.component)?,
                    optional: e.optional,
                })
            })
            .collect::<Result<Vec<_>, StartRowsError>>()?;
        // The model is written in the same transaction as the places, so no reader sees the
        // new places with the old model. A rival can create or delete the profile between two
        // calls, so each miss tries the other call once.
        let model = Some(typed.model.as_str());
        let mut made = false;
        let mut stored = self
            .start_profile_update_with(&name, &before, &places, model)
            .await;
        if matches!(stored, Err(StartRowsError::ProfileNotFound { .. })) {
            made = true;
            stored = self
                .start_profile_create_with(&name, &before, &places, model)
                .await
                .map(|row| (None, row));
        }
        if matches!(stored, Err(StartRowsError::ProfileExists { .. })) {
            made = false;
            stored = self
                .start_profile_update_with(&name, &before, &places, model)
                .await;
        }
        let (previous, stored) = stored?;
        Ok(StartRowSet {
            stored: declared_profile(&stored),
            made,
            previous: previous.map(|row| declared_profile(&row)),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::launcher_arguments::Values;
    use crate::{AgentTypeKey, LineSource, ProfileFault};

    /// A store with the shipped start rows.
    async fn seeded() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_start_rows().await.expect("seed");
        db
    }

    /// A store with the shipped start rows and agent types.
    async fn seeded_with_types() -> SettingsDb {
        let db = seeded().await;
        db.seed_default_agent_types().await.expect("seed the types");
        db
    }

    /// The values a start line is filled with in the tests below.
    fn values() -> Values<'static> {
        Values {
            name: Some("b1"),
            settings_file: Some("/s/settings.json"),
            board_config: Some("/s/board.json"),
            ..Values::default()
        }
    }

    /// The words of the line the shipped builder fills.
    async fn builder_texts(db: &SettingsDb) -> Vec<String> {
        let line = db
            .agent_type_start_line(AgentTypeKey::Name("builder"), &values())
            .await
            .expect("the builder fills");
        line.words.into_iter().map(|w| w.text).collect()
    }

    /// The shipped `claude-code` profile's declaration with `before` as its before text.
    async fn claude_code_with_before(db: &SettingsDb, before: &str) -> Json {
        let mut declaration = db
            .start_profile_declaration("claude-code")
            .await
            .expect("the shipped profile");
        declaration["before_text"] = json!(before);
        declaration
    }

    /// A declaration set by its name is stored through the update's checks and read back
    /// whole, in the shape it was given: here a wrapper word before the program word.
    ///
    /// Red: in `SettingsDb::start_component_set_declaration`, change
    /// `stored: declared(&stored.words),` to
    /// `stored: previous.clone().map_or(Json::Null, |row| declared(&row.words)),`.
    #[tokio::test]
    async fn a_set_declaration_is_stored_and_read_back_whole() {
        let db = seeded().await;
        let shipped = db
            .start_component_declaration("claude-program")
            .await
            .expect("the shipped component");
        let wrapped = json!({ "words": [[{ "text": "ful" }], [{ "text": "claude" }]] });
        let stored = db
            .start_component_set_declaration("claude-program", &wrapped.to_string())
            .await
            .expect("the wrapped program component");
        assert_eq!(
            stored,
            StartRowSet {
                stored: wrapped.clone(),
                made: false,
                previous: Some(shipped),
            }
        );
        let read = db
            .start_component_declaration("claude-program")
            .await
            .expect("the declaration");
        assert_eq!(read, wrapped);
    }

    /// A set replaces a stored row that does not read and reports no row it replaced, for a
    /// component and for a profile.
    ///
    /// Red: in `replaced_row`, change
    /// `Err(StartRowsError::Storage(SettingsError::CorruptRow(_))) => Ok(None),` to
    /// `Err(e @ StartRowsError::Storage(SettingsError::CorruptRow(_))) => Err(e),`.
    #[tokio::test]
    async fn a_set_replaces_a_stored_row_that_does_not_read_and_reports_no_previous_row() {
        let db = seeded().await;
        let program = db
            .start_component_declaration("claude-program")
            .await
            .expect("the shipped component");
        let profile = db
            .start_profile_declaration("claude-code")
            .await
            .expect("the shipped profile");

        db.conn()
            .execute(
                r#"UPDATE start_components SET words = '[[{"text":"a","slot":"b"}]]'
                   WHERE name = 'claude-program'"#,
                (),
            )
            .await
            .expect("raw write");
        let set = db
            .start_component_set_declaration("claude-program", &program.to_string())
            .await
            .expect("a component row that does not read is replaced");
        assert_eq!(
            set,
            StartRowSet {
                stored: program,
                made: false,
                previous: None,
            }
        );

        db.conn()
            .execute(
                r#"UPDATE start_profiles
                      SET components = '[{"component":"claude-program","optional":false,"extra":1}]'
                    WHERE name = 'claude-code'"#,
                (),
            )
            .await
            .expect("raw write");
        let set = db
            .start_profile_set_declaration("claude-code", &profile.to_string())
            .await
            .expect("a profile row that does not read is replaced");
        assert_eq!(
            set,
            StartRowSet {
                stored: profile,
                made: false,
                previous: None,
            }
        );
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
            assert!(
                refused
                    .to_string()
                    .starts_with("start component declaration refused: "),
                "{refused}"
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
    /// Red: in `settings_key_shown`, change `if row_name(row, name).is_ok() {` to `if true {`.
    #[test]
    fn a_key_whose_name_part_is_no_component_name_is_shown_as_a_fixed_label() {
        let secret = format!("sk-ant-{}", "FAKEfake0".repeat(3));
        for name in [secret.as_str(), ""] {
            let key = format!("{START_COMPONENT_KEY_PREFIX}{name}");
            assert_eq!(
                settings_key_shown(&key),
                "start_components/<name>",
                "{name:?}"
            );
        }
        assert_eq!(
            settings_key_shown("start_components/claude-program"),
            "start_components/claude-program"
        );
        assert_eq!(settings_key_shown("board.aliases"), "board.aliases");
    }

    /// A key of no start row that holds key-like text, alone or after a row prefix, is shown
    /// as the fixed label `<key>`.
    ///
    /// Red: in `settings_key_shown`, change `if key_like(key).is_some() {` to `if false {`.
    #[test]
    fn a_key_of_no_start_row_that_holds_key_like_text_is_shown_as_a_fixed_label() {
        let secret = format!("sk-ant-{}", "FAKEfake0".repeat(3));
        assert_eq!(settings_key_shown(&secret), "<key>");
        assert_eq!(settings_key_shown(&format!("providers.{secret}")), "<key>");
        assert_eq!(settings_key_shown("notfy"), "notfy");
    }

    /// A refused declaration whose parser words would quote key-like text shows only where the
    /// parser stopped, never that text.
    ///
    /// Red: in `not_parsed`, change `if key_like(&said).is_some()` to `if false`.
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

    /// A key of a start profile is shown as given only when its name part is a profile name;
    /// any other name part gives the fixed label.
    ///
    /// Red: in `Row::unnamed_key`, change `Self::Profile => "start_profiles/<name>",` to
    /// `Self::Profile => "start_components/<name>",`.
    #[test]
    fn a_profile_key_whose_name_part_is_no_profile_name_is_shown_as_a_fixed_label() {
        let secret = format!("sk-ant-{}", "FAKEfake0".repeat(3));
        for name in [secret.as_str(), ""] {
            let key = format!("{START_PROFILE_KEY_PREFIX}{name}");
            assert_eq!(
                settings_key_shown(&key),
                "start_profiles/<name>",
                "{name:?}"
            );
        }
        assert_eq!(
            settings_key_shown("start_profiles/claude-code"),
            "start_profiles/claude-code"
        );
    }

    /// A set of a profile name no profile has creates the profile, and it is read back whole,
    /// in the shape it was given.
    ///
    /// Red: in `SettingsDb::start_profile_set_declaration`, change
    /// `.start_profile_create_with(&name, &before, &places, model)` to
    /// `.start_profile_get(&name)`.
    #[tokio::test]
    async fn a_set_creates_a_new_profile_that_is_read_back_whole() {
        let db = seeded().await;
        let before = "CLAUDE_CONFIG_DIR=$HOME/.claude-other";
        let declaration = claude_code_with_before(&db, before).await;
        let stored = db
            .start_profile_set_declaration("claude-other", &declaration.to_string())
            .await
            .expect("the new profile");
        assert_eq!(
            stored,
            StartRowSet {
                stored: declaration.clone(),
                made: true,
                previous: None,
            }
        );
        let read = db
            .start_profile_declaration("claude-other")
            .await
            .expect("the declaration");
        assert_eq!(read, declaration);
    }

    /// A set of a stored profile's name changes it; it is read back whole, and an agent type
    /// that names it then gives the new start line.
    ///
    /// Red: in `SettingsDb::start_profile_set_declaration`, change
    /// `(Some(set.0), set.1)` to `(Some(set.0.clone()), set.0)`.
    #[tokio::test]
    async fn a_set_changes_a_stored_profile_and_the_agent_type_that_names_it() {
        let db = seeded_with_types().await;
        let shipped = db
            .start_profile_declaration("claude-code")
            .await
            .expect("the shipped profile");
        let before = "CLAUDE_CONFIG_DIR=$HOME/.claude-other";
        let declaration = claude_code_with_before(&db, before).await;
        let stored = db
            .start_profile_set_declaration("claude-code", &declaration.to_string())
            .await
            .expect("the changed profile");
        assert_eq!(
            stored,
            StartRowSet {
                stored: declaration.clone(),
                made: false,
                previous: Some(shipped),
            }
        );
        let read = db
            .start_profile_declaration("claude-code")
            .await
            .expect("the declaration");
        assert_eq!(read, declaration);
        let line = db
            .agent_type_start_line(AgentTypeKey::Name("builder"), &values())
            .await
            .expect("the builder fills");
        assert_eq!(line.agent_type.declaration.profile, "claude-code");
        let first = line.words.first().expect("a line");
        assert_eq!(first.source, LineSource::Before);
        assert_eq!(first.text, before);
    }

    /// A declaration with an unknown field, here or in a place, or of another shape, is
    /// refused, says what is wrong, and writes nothing.
    ///
    /// Red: in `ProfileDeclaration`, drop `#[serde(deny_unknown_fields)]`.
    #[tokio::test]
    async fn a_profile_declaration_of_another_shape_is_refused() {
        let db = seeded().await;
        let shipped = claude_code_with_before(&db, "").await;
        let mut extra = shipped.clone();
        extra["wrapper"] = json!("ful");
        let mut extra_in_place = shipped;
        extra_in_place["components"][0]["wrapper"] = json!("ful");
        let before = db
            .start_profile_declaration("claude-code")
            .await
            .expect("the shipped declaration");
        for bad in [
            extra.to_string(),
            extra_in_place.to_string(),
            json!({ "words": [[{ "text": "claude" }]] }).to_string(),
            json!([]).to_string(),
            "not json".to_owned(),
        ] {
            for name in ["claude-code", "fresh-profile"] {
                let refused = db
                    .start_profile_set_declaration(name, &bad)
                    .await
                    .expect_err(&bad);
                assert!(
                    matches!(&refused, StartRowsError::Declaration { .. }),
                    "{bad}: {refused:?}"
                );
                assert!(
                    refused.to_string().contains("a start profile is"),
                    "{refused}"
                );
                assert!(
                    refused
                        .to_string()
                        .starts_with("start profile declaration refused: "),
                    "{refused}"
                );
            }
        }
        let refused = db
            .start_profile_set_declaration("claude-code", &extra.to_string())
            .await
            .expect_err("an unknown field");
        assert!(refused.to_string().contains("unknown field"), "{refused}");
        let after = db
            .start_profile_declaration("claude-code")
            .await
            .expect("the declaration");
        assert_eq!(after, before, "a refusal wrote nothing");
        let fresh = db.start_profile_declaration("fresh-profile").await;
        assert!(
            matches!(&fresh, Err(StartRowsError::ProfileNotFound { .. })),
            "{fresh:?}"
        );
    }

    /// A profile that names a component that does not exist, whose first place holds no
    /// program word, or whose before text is not `NAME=value` words is refused, says what is
    /// wrong, and writes nothing, whether the set would create or change it. The shipped
    /// builder names `claude-code`, and its line stays as it was.
    ///
    /// Red: in `SettingsDb::start_profile_set_declaration`, change the first
    /// `.start_profile_update_with(&name, &before, &places, model)` to
    /// `.start_profile_get(&name)`, and the `.map(replaced)` after it to
    /// `.map(|row| (None, row))`.
    #[tokio::test]
    async fn a_profile_that_cannot_start_is_refused_naming_the_fault() {
        let db = seeded_with_types().await;
        let shipped_line = builder_texts(&db).await;
        let shipped = claude_code_with_before(&db, "").await;
        let mut unknown = shipped.clone();
        unknown["components"][1]["component"] = json!("no-such-component");
        let mut optional_first = shipped;
        optional_first["components"][0]["optional"] = json!(true);
        let shell = claude_code_with_before(&db, "export A=1").await;
        let before = db
            .start_profile_declaration("claude-code")
            .await
            .expect("the shipped declaration");
        for name in ["claude-code", "fresh-profile"] {
            let refused = db
                .start_profile_set_declaration(name, &unknown.to_string())
                .await
                .expect_err("a missing component");
            assert!(
                matches!(
                    &refused,
                    StartRowsError::UnknownComponents { missing, .. }
                        if missing.len() == 1 && missing[0].as_str() == "no-such-component"
                ),
                "{refused:?}"
            );
            assert!(
                refused.to_string().contains("\"no-such-component\""),
                "{refused}"
            );

            let refused = db
                .start_profile_set_declaration(name, &optional_first.to_string())
                .await
                .expect_err("no program word");
            assert!(
                matches!(
                    &refused,
                    StartRowsError::Profile {
                        fault: ProfileFault::Program { .. },
                        ..
                    }
                ),
                "{refused:?}"
            );
            assert!(refused.to_string().contains("program word"), "{refused}");

            let refused = db
                .start_profile_set_declaration(name, &shell.to_string())
                .await
                .expect_err("shell text before the command");
            assert!(
                matches!(
                    &refused,
                    StartRowsError::Profile {
                        fault: ProfileFault::BeforeText,
                        ..
                    }
                ),
                "{refused:?}"
            );
            assert!(refused.to_string().contains("NAME=value"), "{refused}");
        }
        let after = db
            .start_profile_declaration("claude-code")
            .await
            .expect("the declaration");
        assert_eq!(after, before, "a refusal wrote nothing");
        assert_eq!(builder_texts(&db).await, shipped_line);
        let fresh = db.start_profile_declaration("fresh-profile").await;
        assert!(
            matches!(&fresh, Err(StartRowsError::ProfileNotFound { .. })),
            "{fresh:?}"
        );
    }

    /// A set of a component no component has the name of makes it, through the create's
    /// checks, and says so; a refused one makes nothing.
    ///
    /// Red: in `SettingsDb::start_component_set_declaration`, change
    /// `if matches!(stored, Err(StartRowsError::ComponentNotFound { .. })) {` to `if false {`.
    #[tokio::test]
    async fn a_set_makes_a_component_no_component_has_the_name_of() {
        let db = seeded().await;
        let words = json!({ "words": [[{ "text": "wrap" }], [{ "text": "claude" }]] });
        let set = db
            .start_component_set_declaration("my-program", &words.to_string())
            .await
            .expect("a new component");
        assert_eq!(
            set,
            StartRowSet {
                stored: words.clone(),
                made: true,
                previous: None,
            }
        );
        let read = db
            .start_component_declaration("my-program")
            .await
            .expect("the declaration");
        assert_eq!(read, words);

        let no_slot = json!({ "words": [[{ "slot": "no-such-slot" }]] }).to_string();
        let refused = db
            .start_component_set_declaration("other-program", &no_slot)
            .await
            .expect_err("a slot no launcher fills");
        assert!(
            matches!(&refused, StartRowsError::UnknownSlot { .. }),
            "{refused:?}"
        );
        let after = db.start_component_declaration("other-program").await;
        assert!(
            matches!(&after, Err(StartRowsError::ComponentNotFound { .. })),
            "{after:?}"
        );
    }

    /// A profile that only a person's own store holds works: a wrapped program component of
    /// his, then a profile with his before text and the shipped claude-code places with that
    /// component first. It is stored, and an agent type that names it fills a line that runs
    /// the wrapper, then the program, with one wrapper word, and `--model` with the type's own
    /// model once. With a first prompt the line still passes, the prompt stands last, and the
    /// caller's extra words go before `--append-system-prompt`. Test data only: no shipped row
    /// names this wrapper.
    ///
    /// Red: in `SettingsDb::start_profile_set_declaration`, change
    /// `if matches!(stored, Err(StartRowsError::ProfileNotFound { .. })) {` to `if false {`.
    /// Also red: in `Template::program_at`, change `let wrappers = self.leading_wrappers();` to
    /// `let wrappers = 0;`.
    #[tokio::test]
    async fn a_profile_of_a_persons_own_store_is_stored_and_fills_with_its_wrapper() {
        let db = seeded_with_types().await;
        let program = ProfileName::parse("ocx-claude-program").expect("name");
        let words = json!({ "words": [[{ "text": "ocx" }], [{ "text": "claude" }]] });
        let made = db
            .start_component_set_declaration(program.as_str(), &words.to_string())
            .await
            .expect("the wrapped program words");
        assert_eq!(
            made,
            StartRowSet {
                stored: words.clone(),
                made: true,
                previous: None,
            }
        );
        let before = "CLAUDE_CONFIG_DIR=$HOME/.claude-hylla \
                      ANTHROPIC_DEFAULT_OPUS_MODEL=gpt-6-astra \
                      ANTHROPIC_DEFAULT_SONNET_MODEL=gpt-6.1-sol \
                      ANTHROPIC_DEFAULT_HAIKU_MODEL=gpt-6-luna \
                      CLAUDE_CODE_MAX_CONTEXT_TOKENS=872000 CLAUDE_CODE_AUTO_COMPACT_WINDOW=733000";
        let mut declaration = claude_code_with_before(&db, before).await;
        declaration["components"][0]["component"] = json!(program.as_str());
        let stored = db
            .start_profile_set_declaration("ocx-claude", &declaration.to_string())
            .await
            .expect("the profile of his own store");
        assert_eq!(stored.stored, declaration);

        let builder = db
            .agent_type_get_by_name("builder")
            .await
            .expect("read the builder")
            .expect("the shipped builder");
        let mut own = builder.declaration;
        own.name = "ocx-builder".to_owned();
        own.profile = "ocx-claude".to_owned();
        own.model = "gpt-6-astra".to_owned();
        db.agent_type_upsert(None, &own.stated())
            .await
            .expect("a type that names the profile");
        let line = db
            .agent_type_start_line(AgentTypeKey::Name("ocx-builder"), &values())
            .await
            .expect("the line fills");
        let texts: Vec<&str> = line.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(
            texts.get(..3),
            Some(&[before, "ocx", "claude"][..]),
            "{texts:?}"
        );
        assert_eq!(line.wrappers, 1);
        let count = |word: &str| texts.iter().filter(|text| **text == word).count();
        let models = (count("--model"), count("gpt-6-astra"));
        assert_eq!(models, (1, 1), "{texts:?}");
        let at = texts.iter().position(|text| *text == "--model");
        let model = at.and_then(|at| texts.get(at + 1));
        assert_eq!(model, Some(&"gpt-6-astra"), "{texts:?}");

        let prompt = "Read your newest hand-off card.";
        let prompted = Values {
            prompt: Some(prompt),
            ..values()
        };
        let line = db
            .agent_type_start_line(AgentTypeKey::Name("ocx-builder"), &prompted)
            .await
            .expect("the line fills with a first prompt");
        let last = line.words.last().map(|word| word.text.as_str());
        assert_eq!(last, Some(prompt));
        let guard = line.extra_at.expect("a place for extra words");
        assert_eq!(line.words[guard].text, "--append-system-prompt");
    }
}
