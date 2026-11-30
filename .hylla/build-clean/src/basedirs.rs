//! Keeps sccache's `basedirs` list in step with the lanes. Claim adds a lane's checkout, its build
//! folder and the folder's `-tauri` and `-mobile` siblings; release takes them out again. sccache
//! strips the longest matching entry from each path before it hashes a compile, so a crate cached
//! in one lane serves the others.
//!
//! This crate has no TOML parser, so the list is edited as text. Only a top-level
//! `basedirs = [ ... ]` list of plain strings is understood; anything else in the list leaves the file
//! untouched. Every byte outside the list is kept. The list is written back one entry per line,
//! each with a trailing comma, so a list already in that shape changes only in the lines added or
//! removed. The sccache server reads the file only when it starts.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;

/// Environment variable sccache reads for its settings file.
pub const CONFIG_ENV: &str = "SCCACHE_CONF";
/// Environment variable sccache may read a base folder list from instead of the file.
pub const BASEDIRS_ENV: &str = "SCCACHE_BASEDIRS";

/// What an edit of the list did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    Added(usize),
    Removed(usize),
    /// Every path was already in the list (add) or already out of it (remove); nothing written.
    Unchanged,
    NoFile,
    NoKey,
    /// The file was left as it was; the text says why.
    Skipped(String),
}

impl Note {
    /// The one line the binary prints for this result.
    pub fn line(&self, config: &Path) -> String {
        let file = config.display();
        let restart = "the sccache server reads this list only when it starts";
        match self {
            Self::Added(n) => format!("sccache: added {n} paths to basedirs in {file}; {restart}"),
            Self::Removed(n) => {
                format!("sccache: removed {n} paths from basedirs in {file}; {restart}")
            }
            Self::Unchanged => {
                format!("sccache: basedirs in {file} already right; nothing written")
            }
            Self::NoFile => format!("sccache: {file} does not exist; basedirs not changed"),
            Self::NoKey => {
                format!("sccache: {file} has no top-level basedirs list; basedirs not changed")
            }
            Self::Skipped(why) => format!("sccache: basedirs in {file} not changed: {why}"),
        }
    }
}

/// sccache's own default settings file on macOS, or `None` when HOME is not set.
pub fn default_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(PathBuf::from(home).join("Library/Application Support/Mozilla.sccache/config"))
}

/// Adds each path not yet in the list, after the entries already there.
pub fn add(config: &Path, paths: &[Utf8PathBuf]) -> Note {
    if let Some(bad) = paths.iter().find(|p| needs_escape(p.as_str())) {
        return Note::Skipped(format!("{bad} would need escaping in a TOML string"));
    }
    edit(config, Note::Added, |entries| {
        let before = entries.len();
        for path in paths {
            if !entries.iter().any(|e| e == path.as_str()) {
                entries.push(path.to_string());
            }
        }
        entries.len() - before
    })
}

/// Removes every entry equal to one of the paths.
pub fn remove(config: &Path, paths: &[Utf8PathBuf]) -> Note {
    edit(config, Note::Removed, |entries| {
        let before = entries.len();
        entries.retain(|e| !paths.iter().any(|p| p.as_str() == e));
        before - entries.len()
    })
}

fn needs_escape(s: &str) -> bool {
    s.chars().any(|c| c == '"' || c == '\\' || c.is_control())
}

fn edit(
    config: &Path,
    done: fn(usize) -> Note,
    change: impl FnOnce(&mut Vec<String>) -> usize,
) -> Note {
    let meta = match fs::symlink_metadata(config) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Note::NoFile,
        Err(e) => return Note::Skipped(format!("could not read it: {e}")),
    };
    if meta.file_type().is_symlink() {
        // Writing through a rename would replace the link with a plain file.
        return Note::Skipped("it is a symlink".to_owned());
    }
    if !meta.is_file() {
        return Note::Skipped("it is not a regular file".to_owned());
    }
    // The rename below replaces the file, so the lock is on its folder: two claims at once
    // must not both read the old list and each drop the other's entries.
    let folder = match config.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let lock = match lock_folder(folder) {
        Ok(f) => f,
        Err(why) => return Note::Skipped(format!("could not lock {}: {why}", folder.display())),
    };
    let text = match fs::read_to_string(config) {
        Ok(t) => t,
        Err(e) => return Note::Skipped(format!("could not read it: {e}")),
    };
    let list = match find_list(&text) {
        Ok(Some(list)) => list,
        Ok(None) => return Note::NoKey,
        Err(why) => return Note::Skipped(why),
    };
    let mut entries = list.entries.clone();
    let changed = change(&mut entries);
    if changed == 0 {
        return Note::Unchanged;
    }
    let mut out = String::with_capacity(text.len() + 64 * changed);
    out.push_str(&text[..list.open]);
    out.push('\n');
    for entry in &entries {
        out.push_str(&list.indent);
        out.push('"');
        out.push_str(entry);
        out.push_str("\",\n");
    }
    out.push_str(&text[list.close..]);
    let result = write_replacing(config, &out, meta.permissions());
    drop(lock);
    match result {
        Ok(()) => done(changed),
        Err(e) => Note::Skipped(format!("could not write it: {e}")),
    }
}

/// How long an edit waits for another claim or release to finish its edit.
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// Locks `folder`, waiting at most `LOCK_WAIT`: a stuck holder must not hang worktrunk's hook.
fn lock_folder(folder: &Path) -> Result<fs::File, String> {
    let f = fs::File::open(folder).map_err(|e| e.to_string())?;
    let start = Instant::now();
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(f),
            Err(fs::TryLockError::WouldBlock) if start.elapsed() < LOCK_WAIT => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(fs::TryLockError::WouldBlock) => {
                return Err(format!("another edit held it for {}s", LOCK_WAIT.as_secs()));
            }
            Err(fs::TryLockError::Error(e)) => return Err(e.to_string()),
        }
    }
}

/// Where the list sits in the text, and what it holds.
#[derive(Debug)]
struct List {
    /// Byte just after the opening `[`.
    open: usize,
    /// Byte of the closing `]`.
    close: usize,
    indent: String,
    entries: Vec<String>,
}

/// The top-level `basedirs` list, `None` when no line before the first table sets it, or why
/// the list cannot be edited safely.
fn find_list(text: &str) -> Result<Option<List>, String> {
    let mut offset = 0;
    let mut key_value = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("basedirs")
            && let Some(value) = rest.trim_start().strip_prefix('=')
        {
            key_value = Some(offset + line.len() - value.len());
            break;
        }
        offset += line.len();
    }
    let Some(value) = key_value else {
        return Ok(None);
    };
    let bytes = text.as_bytes();
    let skip_ws = |mut i: usize| {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        i
    };
    let mut i = skip_ws(value);
    if bytes.get(i) != Some(&b'[') {
        return Err("basedirs is not a list".to_owned());
    }
    let open = i + 1;
    i = open;
    let mut entries = Vec::new();
    let mut first_entry = None;
    let close = loop {
        i = skip_ws(i);
        match bytes.get(i) {
            Some(b']') => break i,
            Some(b'"') => {
                let start = i + 1;
                let len = text[start..]
                    .find('"')
                    .ok_or_else(|| "the list has an unclosed string".to_owned())?;
                let entry = &text[start..start + len];
                if needs_escape(entry) {
                    return Err("the list has an entry with an escape".to_owned());
                }
                first_entry.get_or_insert(i);
                entries.push(entry.to_owned());
                i = skip_ws(start + len + 1);
                match bytes.get(i) {
                    Some(b',') => i += 1,
                    Some(b']') => break i,
                    _ => return Err("the list holds something other than plain strings".to_owned()),
                }
            }
            None => return Err("the list is not closed".to_owned()),
            Some(_) => return Err("the list holds something other than plain strings".to_owned()),
        }
    };
    let line_end = text[close..].find('\n').map_or(text.len(), |n| close + n);
    if !text[close + 1..line_end].trim().is_empty() {
        return Err("text follows the list's closing bracket".to_owned());
    }
    let indent_before = |at: usize| -> Option<String> {
        let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
        let lead = &text[line_start..at];
        (line_start >= open && lead.chars().all(|c| c == ' ' || c == '\t')).then(|| lead.to_owned())
    };
    let indent = first_entry
        .and_then(indent_before)
        .unwrap_or_else(|| "  ".to_owned());
    // The closing line keeps its own indent only when the bracket starts that line.
    let close = close - indent_before(close).map_or(0, |lead| lead.len());
    Ok(Some(List {
        open,
        close,
        indent,
        entries,
    }))
}

/// Writes `text` to a temp file beside `config` and renames it over, so a reader never sees half a
/// file. The temp file is removed when any step fails.
fn write_replacing(config: &Path, text: &str, permissions: fs::Permissions) -> io::Result<()> {
    let name = config
        .file_name()
        .ok_or_else(|| io::Error::other("the path has no file name"))?;
    let tmp = config.with_file_name(format!(
        ".{}.hylla-tmp-{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let written = file
        .write_all(text.as_bytes())
        .and_then(|()| file.set_permissions(permissions))
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&tmp, config));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shape of this Mac's real settings file: header comments, a many-line list with a comma
    /// after every entry, then a table.
    const REAL: &str = "# sccache settings.\n# basedirs: every checkout root and every lane build folder.\nbasedirs = [\n  \"/c/main\",\n  \"/c/lanes/wt-a\",\n  \"/b/hylla-build-wt-a\",\n]\n\n[cache.disk]\ndir = \"/b/sccache\"\nsize = 16106127360\n";

    struct Config {
        _tmp: tempfile::TempDir,
        path: PathBuf,
    }

    fn config(text: &str) -> Config {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("config");
        fs::write(&path, text).expect("write config");
        Config { _tmp: tmp, path }
    }

    fn paths(list: &[&str]) -> Vec<Utf8PathBuf> {
        list.iter().map(Utf8PathBuf::from).collect()
    }

    fn read(c: &Config) -> String {
        fs::read_to_string(&c.path).expect("read config")
    }

    fn folder_holds_only_the_config(c: &Config) {
        let names: Vec<_> = fs::read_dir(c.path.parent().expect("parent"))
            .expect("read_dir")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(names, ["config"], "a temp file was left behind");
    }

    #[test]
    fn add_puts_new_entries_before_the_closing_line_and_keeps_every_other_byte() {
        let c = config(REAL);
        let note = add(&c.path, &paths(&["/c/lanes/wt-b", "/b/hylla-build-wt-b"]));
        assert_eq!(note, Note::Added(2));
        let want = REAL.replace(
            "]\n\n[cache",
            "  \"/c/lanes/wt-b\",\n  \"/b/hylla-build-wt-b\",\n]\n\n[cache",
        );
        assert_eq!(read(&c), want);
        folder_holds_only_the_config(&c);
    }

    #[test]
    fn remove_deletes_only_the_lines_it_removes() {
        let c = config(REAL);
        let note = remove(&c.path, &paths(&["/c/lanes/wt-a", "/b/hylla-build-wt-a"]));
        assert_eq!(note, Note::Removed(2));
        assert_eq!(
            read(&c),
            REAL.replace("  \"/c/lanes/wt-a\",\n  \"/b/hylla-build-wt-a\",\n", "")
        );
        folder_holds_only_the_config(&c);
    }

    #[test]
    fn a_last_entry_without_a_comma_gets_one() {
        let c = config("basedirs = [\n    \"/a\",\n    \"/b\"\n]\nx = 1\n");
        assert_eq!(add(&c.path, &paths(&["/c"])), Note::Added(1));
        assert_eq!(
            read(&c),
            "basedirs = [\n    \"/a\",\n    \"/b\",\n    \"/c\",\n]\nx = 1\n"
        );
    }

    #[test]
    fn a_one_line_list_is_written_one_entry_per_line() {
        let c = config("# top\nbasedirs = [\"/a\", \"/b\"]\n[cache.disk]\n");
        assert_eq!(add(&c.path, &paths(&["/c"])), Note::Added(1));
        assert_eq!(
            read(&c),
            "# top\nbasedirs = [\n  \"/a\",\n  \"/b\",\n  \"/c\",\n]\n[cache.disk]\n"
        );
        let empty = config("basedirs = []\n");
        assert_eq!(add(&empty.path, &paths(&["/a"])), Note::Added(1));
        assert_eq!(read(&empty), "basedirs = [\n  \"/a\",\n]\n");
    }

    #[test]
    fn a_path_already_listed_is_not_added_twice_and_nothing_is_written() {
        let c = config(REAL);
        let before = fs::metadata(&c.path)
            .expect("meta")
            .modified()
            .expect("mtime");
        assert_eq!(add(&c.path, &paths(&["/c/main"])), Note::Unchanged);
        assert_eq!(remove(&c.path, &paths(&["/not/there"])), Note::Unchanged);
        assert_eq!(read(&c), REAL);
        let after = fs::metadata(&c.path)
            .expect("meta")
            .modified()
            .expect("mtime");
        assert_eq!(before, after);
        assert_eq!(
            add(&c.path, &paths(&["/x", "/x"])),
            Note::Added(1),
            "a path named twice goes in once"
        );
    }

    #[test]
    fn no_file_and_no_key_change_nothing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let missing = tmp.path().join("config");
        assert_eq!(add(&missing, &paths(&["/a"])), Note::NoFile);
        assert!(!missing.exists());

        for text in [
            "[cache.disk]\ndir = \"/b\"\n",
            "[dist]\nbasedirs = [\"/a\"]\n",
            "",
        ] {
            let c = config(text);
            assert_eq!(add(&c.path, &paths(&["/c"])), Note::NoKey, "{text:?}");
            assert_eq!(read(&c), text);
        }
    }

    #[test]
    fn a_list_it_cannot_read_safely_is_left_untouched() {
        for text in [
            "basedirs = [\n  \"/a\", # a comment\n]\n",
            "basedirs = [\n  '/a',\n]\n",
            "basedirs = [\n  \"/a\\\\b\",\n]\n",
            "basedirs = [\"/a\"] # trailing\n",
            "basedirs = [\n  \"/a\",\n",
            "basedirs = \"/a\"\n",
        ] {
            let c = config(text);
            assert!(
                matches!(add(&c.path, &paths(&["/c"])), Note::Skipped(_)),
                "{text:?}"
            );
            assert_eq!(read(&c), text);
        }
        let c = config(REAL);
        assert!(matches!(
            add(&c.path, &paths(&["/has\"quote"])),
            Note::Skipped(_)
        ));
        assert_eq!(read(&c), REAL);
    }

    #[test]
    fn a_symlinked_config_is_never_replaced() {
        let c = config(REAL);
        let link = c.path.with_file_name("link");
        std::os::unix::fs::symlink(&c.path, &link).expect("symlink");
        assert!(matches!(add(&link, &paths(&["/c"])), Note::Skipped(_)));
        assert!(
            fs::symlink_metadata(&link)
                .expect("link")
                .file_type()
                .is_symlink()
        );
        assert_eq!(read(&c), REAL);
    }

    #[test]
    fn the_file_mode_is_kept() {
        use std::os::unix::fs::PermissionsExt as _;
        let c = config(REAL);
        fs::set_permissions(&c.path, fs::Permissions::from_mode(0o640)).expect("chmod");
        assert_eq!(add(&c.path, &paths(&["/c"])), Note::Added(1));
        let mode = fs::metadata(&c.path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
    }

    #[test]
    fn a_failed_write_leaves_the_file_and_no_temp_file() {
        use std::os::unix::fs::PermissionsExt as _;
        let c = config(REAL);
        let folder = c.path.parent().expect("parent").to_owned();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).expect("lock folder");
        let note = add(&c.path, &paths(&["/c"]));
        // Writable again before any assert, so the temp folder can be removed.
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).expect("unlock folder");
        assert!(matches!(note, Note::Skipped(_)), "{note:?}");
        assert_eq!(read(&c), REAL);
        folder_holds_only_the_config(&c);
    }
}
