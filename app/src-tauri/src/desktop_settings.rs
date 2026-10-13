//! The retired desktop settings file, and the error text shared by every
//! launch refusal.
//!
//! Every setting is a `settings.db` row, so nothing reads the file. One that
//! still declares a value refuses the launch: running on with the value
//! ignored would quietly undo what the operator set. The refusal names each key
//! and the exact command that moves it, because no Settings panel holds most
//! of these rows. A file holding only comments declares nothing and is left
//! where it is.

use camino::{Utf8Path, Utf8PathBuf};
use hylla_config::{place_retired_declarations, ConfigError, RetiredDeclarations};
use hylla_settings::sh_quote;

/// The file's name inside the data directory.
pub const RETIRED_FILE: &str = "desktop-settings.toml";

/// What the launch found where the retired file goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Retired {
    /// No file.
    Absent,
    /// A file with only blank lines and `#` comments, at this path.
    CommentsOnly(Utf8PathBuf),
}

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
/// A line declares when it is neither blank nor a `#` comment. A file that
/// does not parse still held the operator's intent, so it refuses too, with the
/// parse error in place of the keys.
///
/// `refusal_file` is where the launch writes this text, named in it because a
/// native dialog's text cannot be copied.
///
/// # Errors
/// The refusal text; or, when the file exists but cannot be read, that text
/// naming the read error.
pub fn refuse_a_declaring_file(
    data_root: &Utf8Path,
    refusal_file: &str,
) -> Result<Retired, String> {
    let path = data_root.join(RETIRED_FILE);
    let copy = data_root.join(refusal_file);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Retired::Absent),
        Err(e) => {
            let why = match e.kind() {
                std::io::ErrorKind::InvalidData => "it is not text".to_owned(),
                std::io::ErrorKind::PermissionDenied => "no permission to read it".to_owned(),
                _ => e.to_string(),
            };
            return Err(format!(
                "{HEAD}\n\nThis old settings file is in the way:\n{path}\n\n\
                 Hylla cannot read it ({why}).\n\n\
                 To fix it:\n\
                 1. Delete the file.\n\
                 2. Open Hylla again."
            ));
        }
    };
    let declares = text
        .lines()
        .map(str::trim)
        .any(|line| !line.is_empty() && !line.starts_with('#'));
    if !declares {
        return Ok(Retired::CommentsOnly(path));
    }
    let root = sh_quote(data_root.as_str());
    let body = match place_retired_declarations(&path, &text) {
        Ok(found) => moves(&found, &root),
        Err(e) => format!(
            "It is not valid TOML, so Hylla cannot tell which setting each line is:\n\
             {}\n\n\
             To fix it:\n\
             1. See every setting:\n   HYLLA_DATA_DIR={root} hylla settings list\n\
             2. Set each value again:\n   HYLLA_DATA_DIR={root} hylla settings set <row> '<json>'\n\
             3. Delete the file, or keep only # comments in it.\n\
             4. Open Hylla again.",
            // The parser's own text, without its copy of the path named above.
            match &e {
                ConfigError::ParseToml { source, .. } => source.to_string(),
                other => chain(other),
            }
            .trim_end()
        ),
    };
    Err(format!(
        "{HEAD}\n\nThis old settings file still holds settings:\n{path}\n\n\
         Hylla no longer reads it. Settings now live in settings.db.\n\n\
         {body}\n\n\
         To copy the commands, open:\n{copy}"
    ))
}

const HEAD: &str = "Hylla did not start.";

/// Each row's keys, then the one command that stores them; then every key no
/// row holds, together.
fn moves(found: &RetiredDeclarations, root: &str) -> String {
    let mut text = String::from(if found.moves.is_empty() {
        "To fix it:\n\
         1. Delete the file, or keep only # comments in it.\n\
         2. Open Hylla again."
    } else {
        "To fix it:\n\
         1. Run each command below in Terminal.\n\
         2. Delete the file, or keep only # comments in it.\n\
         3. Open Hylla again."
    });
    for row in &found.moves {
        text.push_str("\n\n");
        text.push_str(&row.keys.join("\n"));
        text.push_str(&format!(
            "\n  HYLLA_DATA_DIR={root} hylla settings set {} {}",
            row.row,
            sh_quote(&row.value.to_string())
        ));
    }
    if !found.unplaced.is_empty() {
        text.push_str("\n\nNo setting holds these now. Delete their lines:\n");
        text.push_str(&found.unplaced.join("\n"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const COPY: &str = "refusal.txt";

    fn root_with(text: Option<&[u8]>) -> (tempfile::TempDir, Utf8PathBuf) {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf-8");
        if let Some(text) = text {
            std::fs::write(root.join(RETIRED_FILE), text).expect("the file");
        }
        (dir, root)
    }

    /// The shipped file was comments only, so an install that never edited it
    /// launches, and so do an empty file and no file.
    #[test]
    fn no_file_an_empty_file_and_a_comments_only_file_launch() {
        let (_d, absent) = root_with(None);
        assert_eq!(refuse_a_declaring_file(&absent, COPY), Ok(Retired::Absent));
        for text in [
            &b"# Hylla desktop settings\n\n   # indented\n"[..],
            b"",
            b"\n \t\n",
        ] {
            let (_d, root) = root_with(Some(text));
            assert_eq!(
                refuse_a_declaring_file(&root, COPY),
                Ok(Retired::CommentsOnly(root.join(RETIRED_FILE))),
                "{text:?}"
            );
        }
    }

    /// Each key is named with the exact command that stores its row, runnable
    /// as written: the data directory and the JSON are each one shell word.
    #[test]
    fn a_declaring_file_names_each_key_and_its_exact_command() {
        let (_d, root) = root_with(Some(
            b"# kept\nlog = \"debug\"\n[explorer]\nprotected_paths = [\"~/It's\"]\n\
              protected_bundle_suffixes = [\".x\"]\n[storage]\ndb_path = \"/c.db\"\n",
        ));
        let refusal = refuse_a_declaring_file(&root, COPY).expect_err("declares");
        let dir = format!("HYLLA_DATA_DIR='{root}' hylla settings set");
        for want in [
            root.join(RETIRED_FILE).to_string(),
            root.join(COPY).to_string(),
            "explorer.protected_bundle_suffixes\nexplorer.protected_paths\n".to_owned(),
            format!(
                "  {dir} explorer '{{\"protected_bundle_suffixes\":[\".x\"],\
                 \"protected_paths\":[\"~/It'\\''s\"]}}'"
            ),
            format!("storage.db_path\n  {dir} storage '{{\"db_path\":\"/c.db\"}}'"),
            "No setting holds these now. Delete their lines:\nlog".to_owned(),
        ] {
            assert!(refusal.contains(&want), "missing {want:?} in:\n{refusal}");
        }
        assert!(!refusal.contains("Settings panel"), "{refusal}");
    }

    /// A float JSON cannot hold reaches the command as its text, so running it
    /// stores nothing silently: the row refuses the value by name.
    #[test]
    fn a_float_json_cannot_hold_is_in_the_command_as_its_text() {
        let (_d, root) = root_with(Some(b"[models.embed_content]\nx = nan\ny = inf\n"));
        let refusal = refuse_a_declaring_file(&root, COPY).expect_err("declares");
        let want = format!(
            "models.embed_content.x\nmodels.embed_content.y\n  \
             HYLLA_DATA_DIR='{root}' hylla settings set models.embed_content \
             '{{\"x\":\"NaN\",\"y\":\"inf\"}}'"
        );
        assert!(refusal.contains(&want), "missing {want:?} in:\n{refusal}");
    }

    /// With nothing to move, there is no command to run, so no step says to.
    #[test]
    fn a_file_with_only_dead_keys_asks_only_for_the_delete() {
        let (_d, root) = root_with(Some(b"log = \"debug\"\n[editor]\nfont = \"x\"\n"));
        let refusal = refuse_a_declaring_file(&root, COPY).expect_err("declares");
        assert!(
            refusal.contains("Delete their lines:\neditor.font\nlog")
                && !refusal.contains("Run each command")
                && !refusal.contains("hylla settings set"),
            "{refusal}"
        );
    }

    /// Text that does not parse held something the operator meant: it refuses,
    /// naming the file, the parse error and how to find each row.
    #[test]
    fn a_file_that_does_not_parse_refuses_with_the_parse_error() {
        let (_d, root) = root_with(Some(b"[editor\nfont = "));
        let refusal = refuse_a_declaring_file(&root, COPY).expect_err("not toml");
        for want in [
            root.join(RETIRED_FILE).as_str(),
            "not valid TOML",
            "hylla settings list",
            "hylla settings set <row> '<json>'",
        ] {
            assert!(refusal.contains(want), "missing {want:?} in:\n{refusal}");
        }
        // Named once, above: the parser's own copy of the path is dropped.
        assert_eq!(
            refusal.matches(root.join(RETIRED_FILE).as_str()).count(),
            1,
            "{refusal}"
        );
    }

    #[test]
    fn an_unreadable_file_refuses_naming_it_and_why() {
        let (_d, dir_in_place) = root_with(None);
        std::fs::create_dir(dir_in_place.join(RETIRED_FILE)).expect("a directory");
        let (_d, binary) = root_with(Some(&[0xff, 0xfe, 0x00, 0x9f]));
        #[allow(unused_mut)]
        let mut cases = vec![
            (dir_in_place, "Hylla cannot read it ("),
            (binary, "(it is not text)"),
        ];
        #[cfg(unix)]
        let _locked_dir = {
            use std::os::unix::fs::PermissionsExt;
            let (dir, locked) = root_with(Some(b"log = 1\n"));
            let file = locked.join(RETIRED_FILE);
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000))
                .expect("mode 000");
            // A user who reads a mode-000 file anyway (root) cannot see this
            // refusal, so the case reports SKIP rather than passing vacuously.
            if std::fs::read(&file).is_ok() {
                eprintln!("SKIP the permission case: this user reads a mode-000 file");
            } else {
                cases.push((locked, "(no permission to read it)"));
            }
            dir
        };
        for (root, why) in cases {
            let refusal = refuse_a_declaring_file(&root, COPY).expect_err("unreadable");
            assert!(
                refusal.contains(root.join(RETIRED_FILE).as_str()) && refusal.contains(why),
                "{refusal}"
            );
        }
    }
}
