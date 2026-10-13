//! The repair a stored row that does not read asks for, worded once so every
//! host that refuses over it gives the operator the same steps.
//!
//! No Settings panel holds most rows, so the refusal carries the exact
//! commands, runnable as written against the data directory that holds the row.

use camino::{Utf8Path, Utf8PathBuf};

use crate::SettingsError;

/// A stored row that does not read as its declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenRow {
    /// The data directory whose `settings.db` holds the row.
    pub data_root: Utf8PathBuf,
    /// The row key.
    pub row: String,
    /// Why it does not read, in the declaration's own words.
    pub detail: String,
}

impl BrokenRow {
    /// `error` as a broken row when it is one stored row that does not read.
    #[must_use]
    pub fn from_error(data_root: &Utf8Path, error: &SettingsError) -> Option<Self> {
        let SettingsError::UnreadableDeclaration { source } = error else {
            return None;
        };
        let hylla_config::ConfigError::InvalidSettingsRow { key, detail } = source.as_ref() else {
            return None;
        };
        Some(Self {
            data_root: data_root.to_owned(),
            row: key.clone(),
            detail: detail.clone(),
        })
    }

    /// The row and its reason, each once, then the steps that clear it.
    /// `then` is the last step: what to do once it is cleared differs by host.
    #[must_use]
    pub fn refusal(&self, then: &str) -> String {
        let root = sh_quote(self.data_root.as_str());
        let Self { row, detail, .. } = self;
        format!(
            "A setting in settings.db is broken:\n{row}: {detail}\n\n\
             To fix it:\n\
             1. Put it back to what Hylla ships:\n   HYLLA_DATA_DIR={root} hylla settings reset {row}\n\
             2. Set it again if you need to:\n   HYLLA_DATA_DIR={root} hylla settings set {row} '<json>'\n\
             3. {then}"
        )
    }
}

/// The command that moves every value the retired settings `file` holds into
/// the `settings.db` under `data_root`, runnable as written.
#[must_use]
pub fn import_toml_command(data_root: &Utf8Path, file: &Utf8Path) -> String {
    format!(
        "HYLLA_DATA_DIR={} hylla settings import-toml {}",
        sh_quote(data_root.as_str()),
        sh_quote(file.as_str())
    )
}

/// `text` as one POSIX shell word.
#[must_use]
pub fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unreadable(key: &str) -> SettingsError {
        SettingsError::UnreadableDeclaration {
            source: Box::new(hylla_config::ConfigError::InvalidSettingsRow {
                key: key.into(),
                detail: "invalid type: string \"~/x\", expected a sequence".into(),
            }),
        }
    }

    /// The row is named with its reason once, and each command is one the
    /// operator can paste: the data directory is one shell word.
    #[test]
    fn the_refusal_names_the_row_once_and_both_commands() {
        let broken = BrokenRow::from_error(Utf8Path::new("/d/it's"), &unreadable("explorer"))
            .expect("one unreadable row");
        let text = broken.refusal("Open Hylla again.");
        let root = r"HYLLA_DATA_DIR='/d/it'\''s'";
        for want in [
            "A setting in settings.db is broken:\nexplorer: invalid type".to_owned(),
            format!("{root} hylla settings reset explorer\n"),
            format!("{root} hylla settings set explorer '<json>'\n"),
            "\n3. Open Hylla again.".to_owned(),
        ] {
            assert!(text.contains(&want), "missing {want:?} in:\n{text}");
        }
        assert_eq!(text.matches("expected a sequence").count(), 1, "{text}");
    }

    #[test]
    fn any_other_error_is_not_a_broken_row() {
        let other = SettingsError::UnreadableDeclaration {
            source: Box::new(hylla_config::ConfigError::MissingKey("explorer".into())),
        };
        assert_eq!(BrokenRow::from_error(Utf8Path::new("/d"), &other), None);
        assert_eq!(
            BrokenRow::from_error(Utf8Path::new("/d"), &SettingsError::CorruptRow("x".into())),
            None
        );
    }
}
