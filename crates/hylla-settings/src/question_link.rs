//! Which phone app a question push opens, as one `settings` row
//! ([`QUESTION_LINK_KEY`]): the URL scheme the phone build paired with this
//! data root registers.
//!
//! Seeded from the ROOT's flavor, never the running binary's, so the installed
//! app's root sends stable links whichever `hylla` wrote the question, and the
//! dev app's root sends dev links. The row is the user's once seeded: a later
//! open never rewrites it.

use hylla_config::DataFlavor;
use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding the question link.
pub const QUESTION_LINK_KEY: &str = "question_link";

/// The scheme the stable phone build registers (`mobile/src-tauri/ios-template/Info.identity.plist`).
const STABLE_SCHEME: &str = "hylla";
/// The scheme the dev phone build registers (`mobile/src-tauri/ios-template/Info.dev.plist`).
const DEV_SCHEME: &str = "hylla-dev";

/// The declared link: the scheme alone. The rest of the URL is the phone's
/// parsing contract, not a setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuestionLink {
    scheme: String,
}

impl QuestionLink {
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a scheme RFC 3986 §3.1 would refuse:
    /// a letter, then letters, digits, `+`, `-` or `.`.
    pub fn new(scheme: impl Into<String>) -> Result<Self, SettingsError> {
        let scheme = scheme.into();
        let mut chars = scheme.chars();
        let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if !valid {
            return Err(SettingsError::CorruptRow(format!(
                "settings `{QUESTION_LINK_KEY}`: {scheme:?} is not a URL scheme"
            )));
        }
        Ok(Self { scheme })
    }

    /// The scheme a push link opens.
    #[must_use]
    pub fn scheme(&self) -> &str {
        &self.scheme
    }
}

/// The shipped link for a root of `flavor`.
#[must_use]
pub fn shipped_question_link(flavor: DataFlavor) -> QuestionLink {
    QuestionLink {
        scheme: match flavor {
            DataFlavor::Stable => STABLE_SCHEME,
            DataFlavor::Dev => DEV_SCHEME,
        }
        .to_owned(),
    }
}

impl SettingsDb {
    /// Writes the link shipped for a root of `flavor` unless one was seeded
    /// before, so an edit or a removal survives every later open — and a root
    /// seeded by one build is never re-seeded by the other. Returns the count
    /// inserted.
    ///
    /// # Errors
    /// Timestamp or driver failures.
    pub async fn seed_question_link(&self, flavor: DataFlavor) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_question_link(flavor))?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: QUESTION_LINK_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(QUESTION_LINK_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared link; `None` when the row is absent, so a push carries no
    /// tap target rather than a guessed one.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a [`QuestionLink`];
    /// driver failures otherwise.
    pub async fn question_link(&self) -> Result<Option<QuestionLink>, SettingsError> {
        let Some(entry) = self.setting_get(QUESTION_LINK_KEY).await? else {
            return Ok(None);
        };
        let row: QuestionLink = serde_json::from_value(entry.value).map_err(|e| {
            SettingsError::CorruptRow(format!("settings `{QUESTION_LINK_KEY}`: {e}"))
        })?;
        QuestionLink::new(row.scheme).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    async fn db() -> SettingsDb {
        SettingsDb::open_in_memory().await.expect("settings")
    }

    #[tokio::test]
    async fn each_flavor_seeds_its_own_scheme() {
        for (flavor, want) in [
            (DataFlavor::Stable, "hylla"),
            (DataFlavor::Dev, "hylla-dev"),
        ] {
            let s = db().await;
            assert_eq!(
                s.question_link().await.unwrap(),
                None,
                "reading seeds nothing"
            );
            assert_eq!(s.seed_question_link(flavor).await.unwrap(), 1);
            assert_eq!(s.question_link().await.unwrap().unwrap().scheme(), want);
        }
    }

    /// A root seeded by one build keeps its scheme when the other build opens
    /// it: stable and dev never cross through a second seed.
    #[tokio::test]
    async fn a_seeded_root_is_never_reseeded_by_the_other_flavor() {
        for (first, second, want) in [
            (DataFlavor::Stable, DataFlavor::Dev, "hylla"),
            (DataFlavor::Dev, DataFlavor::Stable, "hylla-dev"),
        ] {
            let s = db().await;
            s.seed_question_link(first).await.unwrap();
            assert_eq!(s.seed_question_link(second).await.unwrap(), 0);
            assert_eq!(s.question_link().await.unwrap().unwrap().scheme(), want);
        }
    }

    #[tokio::test]
    async fn a_user_edit_and_a_removal_both_survive_the_next_open() {
        let s = db().await;
        s.seed_question_link(DataFlavor::Stable).await.unwrap();
        s.setting_set(QUESTION_LINK_KEY, &json!({"scheme": "my-hylla"}))
            .await
            .unwrap();
        s.seed_question_link(DataFlavor::Stable).await.unwrap();
        assert_eq!(
            s.question_link().await.unwrap().unwrap().scheme(),
            "my-hylla"
        );

        s.setting_delete(QUESTION_LINK_KEY).await.unwrap();
        s.seed_question_link(DataFlavor::Stable).await.unwrap();
        assert_eq!(s.question_link().await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_row_that_is_not_a_scheme_is_refused() {
        for bad in [
            json!({"scheme": ""}),
            json!({"scheme": "1hylla"}),
            json!({"scheme": "hylla://"}),
            json!({"scheme": "hy lla"}),
            json!({"scheme": "hylla", "host": "x"}),
            json!("hylla"),
        ] {
            let s = db().await;
            s.setting_set(QUESTION_LINK_KEY, &bad).await.unwrap();
            let err = s.question_link().await.unwrap_err();
            assert!(matches!(err, SettingsError::CorruptRow(_)), "{bad}: {err}");
        }
    }
}
