//! One JSON line per `lane` call, appended to the main checkout's
//! `.hylla/logs/lane/<UTC date>.jsonl`, so faults in the tool can be found and fixed.
//!
//! The log never changes a command's result: a line that cannot be written is one warning on
//! stderr. Each line is one `write` call on a file opened in append mode, so two calls at once
//! never tear a line. `.gitignore` ignores `/.hylla/*`, so the log is never committed.

use std::fs::OpenOptions;
use std::io::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::git::Git;
use crate::lanes::{Here, main_checkout};
use crate::{Done, Error, TOOL};

/// The log folder, relative to the main checkout.
pub const LOG_DIR: &str = ".hylla/logs/lane";

/// The longest error text a line keeps, in characters; a failed command's stderr can be long.
const ERROR_CAP: usize = 400;

/// One call's line.
#[derive(Debug, Serialize)]
pub struct Entry {
    pub schema: u32,
    /// The call's start, as `YYYY-MM-DDTHH:MM:SSZ`.
    pub at: String,
    /// The `--as` name, when the command takes one.
    #[serde(rename = "as")]
    pub name: Option<String>,
    pub command: &'static str,
    /// The worktree the call ran in, and its branch.
    pub lane: Option<Utf8PathBuf>,
    pub branch: Option<String>,
    /// What the command acts on besides the lane it runs in, when anything.
    pub target: Option<String>,
    /// `done`, `partial`, `refused` or `failed`.
    pub result: &'static str,
    pub refusal: Option<RefusalLine>,
    /// A failure's first line, capped.
    pub error: Option<String>,
    /// The commit `commit` made or found, or the merge commit `land` made or found.
    pub commit: Option<String>,
    /// The pull request `land` merged or found.
    pub pr: Option<u64>,
    pub ms: u64,
}

/// A refusal's variant name and its sentence.
#[derive(Debug, Serialize)]
pub struct RefusalLine {
    pub kind: &'static str,
    pub sentence: String,
}

/// What a command is and what it acts on, read from its arguments before it runs.
#[derive(Debug, Clone)]
pub struct Call {
    pub name: Option<String>,
    pub command: &'static str,
    pub target: Option<String>,
}

impl Entry {
    /// The line for `call`, started at `at` in `cwd`, that ended with `result` after `ms`.
    pub fn new(
        call: Call,
        at: SystemTime,
        cwd: Option<&Utf8Path>,
        result: &crate::Result<Done>,
        commit: Option<String>,
        ms: u64,
    ) -> Self {
        let (word, refusal, error) = match result {
            Ok(Done::All) => ("done", None, None),
            Ok(Done::Partial) => ("partial", None, None),
            Err(Error::Refused(r)) => (
                "refused",
                Some(RefusalLine {
                    kind: r.kind(),
                    sentence: first_line(&r.to_string()),
                }),
                None,
            ),
            Err(e) => ("failed", None, Some(first_line(&e.to_string()))),
        };
        let here = cwd.and_then(|c| Here::find(c).ok());
        let branch = here.as_ref().and_then(|h| h.git.branch().ok().flatten());
        Self {
            schema: 1,
            at: rfc3339(secs_of(at)),
            name: call.name.as_deref().map(first_line),
            command: call.command,
            lane: here.map(|h| h.top),
            branch,
            target: call.target.as_deref().map(first_line),
            result: word,
            refusal,
            error,
            commit,
            pr: None,
            ms,
        }
    }
}

/// Appends `entry` to the log of the repository that holds `cwd`. A failure is one warning.
pub fn record(cwd: Option<&Utf8Path>, entry: &Entry) {
    if let Err(why) = try_record(cwd, entry) {
        eprintln!("{TOOL}: log not written: {why}");
    }
}

fn try_record(cwd: Option<&Utf8Path>, entry: &Entry) -> Result<(), String> {
    let cwd = cwd.ok_or("the current folder is unknown")?;
    let main = main_checkout(&Git::at(cwd)).map_err(|e| first_line(&e.to_string()))?;
    let mut line = serde_json::to_vec(entry).map_err(|e| e.to_string())?;
    line.push(b'\n');
    let file = day_file(secs_of(SystemTime::now()));
    append_line(&main.join(LOG_DIR), &file, &line)
}

/// Writes `line` to `dir/file` with one `write` call in append mode. A short write is an error.
pub fn append_line(dir: &Utf8Path, file: &str, line: &[u8]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("make {dir}: {e}"))?;
    let path = dir.join(file);
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("open {path}: {e}"))?;
    let n = f.write(line).map_err(|e| format!("write {path}: {e}"))?;
    if n != line.len() {
        return Err(format!(
            "short write to {path}: {n} of {} bytes",
            line.len()
        ));
    }
    Ok(())
}

/// The first line of `text`, cut to [`ERROR_CAP`] characters.
pub fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or("");
    line.chars().take(ERROR_CAP).collect()
}

fn secs_of(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The day file for `secs` since the Unix epoch: `YYYY-MM-DD.jsonl`, by UTC date.
pub fn day_file(secs: u64) -> String {
    let (y, m, d) = civil(secs / 86_400);
    format!("{y:04}-{m:02}-{d:02}.jsonl")
}

/// `secs` since the Unix epoch as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn rfc3339(secs: u64) -> String {
    let (y, m, d) = civil(secs / 86_400);
    let rem = secs % 86_400;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// The calendar date of day `days` since 1970-01-01. lane cannot depend on xtask, so xtask's
/// `gate_stamp::civil` holds the same rule; a change updates both.
fn civil(days: u64) -> (i64, u32, u32) {
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (
        y,
        u32::try_from(m).unwrap_or(0),
        u32::try_from(d).unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_day_file_is_the_utc_date() {
        assert_eq!(day_file(0), "1970-01-01.jsonl");
        assert_eq!(day_file(86_399), "1970-01-01.jsonl");
        assert_eq!(day_file(86_400), "1970-01-02.jsonl");
        // 2024-02-29, a leap day, and the day after it.
        assert_eq!(day_file(1_709_164_800), "2024-02-29.jsonl");
        assert_eq!(day_file(1_709_251_199), "2024-02-29.jsonl");
        assert_eq!(day_file(1_709_251_200), "2024-03-01.jsonl");
        assert_eq!(rfc3339(1_709_251_199), "2024-02-29T23:59:59Z");
    }

    #[test]
    fn a_long_error_keeps_its_first_line_capped() {
        assert_eq!(first_line("a\nb"), "a");
        assert_eq!(first_line(""), "");
        assert_eq!(first_line(&"x".repeat(1000)).chars().count(), ERROR_CAP);
    }

    #[test]
    fn a_line_is_appended_whole() {
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = Utf8PathBuf::from_path_buf(tmp.path().join("logs/lane")).expect("utf8");
        append_line(&dir, "d.jsonl", b"{\"a\":1}\n").expect("one");
        append_line(&dir, "d.jsonl", b"{\"a\":2}\n").expect("two");
        let text = std::fs::read_to_string(dir.join("d.jsonl")).expect("read");
        assert_eq!(text, "{\"a\":1}\n{\"a\":2}\n");
        std::fs::write(tmp.path().join("plain"), "x").expect("file");
        let blocked = Utf8PathBuf::from_path_buf(tmp.path().join("plain/sub")).expect("utf8");
        assert!(append_line(&blocked, "d.jsonl", b"x\n").is_err());
    }
}
