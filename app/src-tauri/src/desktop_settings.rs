//! The retired desktop settings file, and the error text shared by every
//! launch refusal.
//!
//! Every setting is a `settings.db` row, so nothing reads the file. One that
//! still declares a value refuses the launch, naming the file: running on with
//! the value ignored would quietly undo what the operator set. A file holding
//! only comments declares nothing and is left where it is.

use camino::{Utf8Path, Utf8PathBuf};

/// The file's name inside the data directory.
pub const RETIRED_FILE: &str = "desktop-settings.toml";

/// The text `error` and each of its causes print, on one line: the operator
/// needs the fault and what it was about together.
pub(crate) fn chain(e: &dyn std::error::Error) -> String {
    let mut text = e.to_string();
    let mut next = e.source();
    while let Some(cause) = next {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        next = cause.source();
    }
    text
}

/// The environment spelling of a dotted key, as `Layer::from_env` reads it.
pub fn env_var(key: &str) -> String {
    format!(
        "{}{}",
        hylla_config::ENV_PREFIX,
        key.to_ascii_uppercase().replace('.', "__")
    )
}

/// Refuses a launch whose data directory still holds a retired file that
/// declares something.
///
/// A line declares when it is neither blank nor a `#` comment. No parser runs:
/// a file that does not parse still held the operator's intent, so it refuses
/// the same way.
///
/// # Errors
/// The refusal text, naming the file and where its values now live; or the
/// read error, naming the file, when it exists but cannot be read.
pub fn refuse_a_declaring_file(data_root: &Utf8Path) -> Result<(), String> {
    let path = data_root.join(RETIRED_FILE);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{path} cannot be read ({e}); {}", moved(&path))),
    };
    let declares = text
        .lines()
        .map(str::trim)
        .any(|line| !line.is_empty() && !line.starts_with('#'));
    if declares {
        return Err(format!(
            "{path} declares settings, which Hylla no longer reads. {}",
            moved(&path)
        ));
    }
    Ok(())
}

fn moved(path: &Utf8PathBuf) -> String {
    format!(
        "Every setting now lives in settings.db: set each value again in Settings, or with \
         `hylla settings set <row> '<json>'`, then delete {path} or leave only comments in it. \
         The data directory itself is named by HYLLA_DATA_DIR."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root_with(text: Option<&str>) -> (tempfile::TempDir, Utf8PathBuf) {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf-8");
        if let Some(text) = text {
            std::fs::write(root.join(RETIRED_FILE), text).expect("the file");
        }
        (dir, root)
    }

    /// The shipped file was comments only, so an install that never edited it
    /// launches, and so does one with no file.
    #[test]
    fn no_file_and_a_comments_only_file_launch() {
        let (_d, absent) = root_with(None);
        refuse_a_declaring_file(&absent).expect("no file");
        let (_d, comments) = root_with(Some("# Hylla desktop settings\n\n   # indented\n"));
        refuse_a_declaring_file(&comments).expect("comments only");
    }

    /// A value, a table header or text that does not parse each held something
    /// the operator meant, so each refuses naming the file and settings.db.
    #[test]
    fn a_file_that_declares_anything_refuses_naming_it() {
        for text in [
            "[explorer]\nprotected_paths = []\n",
            "# note\nlog = \"debug\"\n",
            "[editor\nfont = ",
        ] {
            let (_d, root) = root_with(Some(text));
            let refusal = refuse_a_declaring_file(&root).expect_err(text);
            assert!(
                refusal.contains(root.join(RETIRED_FILE).as_str())
                    && refusal.contains("settings.db"),
                "{text:?}: {refusal}"
            );
        }
    }

    #[test]
    fn an_unreadable_file_refuses_naming_it() {
        let (_d, root) = root_with(None);
        std::fs::create_dir(root.join(RETIRED_FILE)).expect("a directory where the file goes");
        let refusal = refuse_a_declaring_file(&root).expect_err("unreadable");
        assert!(
            refusal.contains(root.join(RETIRED_FILE).as_str()),
            "{refusal}"
        );
    }
}
