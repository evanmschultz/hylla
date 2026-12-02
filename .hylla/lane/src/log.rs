//! One JSON line per `lane` call, appended to the main checkout's
//! `.hylla/logs/lane/<UTC date>.jsonl`, so faults in the tool can be found and fixed.
//!
//! The call that makes a day's file removes this log's day files older than [`KEEP_DAYS`] days,
//! by the date in their names; a removal that fails is skipped without a word.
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

/// How many days of day files the log keeps: 30 days, ruled by the developer. A file dated more
/// than this many days before today goes when the day's first line makes today's file.
pub const KEEP_DAYS: i64 = 30;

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
    /// `done`, `partial`, `refused`, `pending` or `failed`.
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
            Err(e @ (Error::Pending { .. } | Error::WaitedOut { .. })) => {
                ("pending", None, Some(first_line(&e.to_string())))
            }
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
    write_day(&main.join(LOG_DIR), secs_of(SystemTime::now()), &line)
}

/// Appends `line` to the day file of `secs` in `dir`. When this call made that file, the day
/// files older than [`KEEP_DAYS`] go; a removal that fails is skipped.
pub fn write_day(dir: &Utf8Path, secs: u64, line: &[u8]) -> Result<(), String> {
    write_day_with(dir, secs, line, |path| std::fs::remove_file(path))
}

/// [`write_day`], removing an old file with `remove`.
fn write_day_with(
    dir: &Utf8Path,
    secs: u64,
    line: &[u8],
    remove: impl Fn(&Utf8Path) -> std::io::Result<()>,
) -> Result<(), String> {
    if append_line(dir, &day_file(secs), line)? {
        drop_old_days(dir, day_of(secs), remove);
    }
    Ok(())
}

/// Removes each regular file directly in `dir` named as a day file and dated more than
/// [`KEEP_DAYS`] days before day `today`. A symlink, a folder and any other name stay; a
/// failed read or removal is skipped.
fn drop_old_days(dir: &Utf8Path, today: i64, remove: impl Fn(&Utf8Path) -> std::io::Result<()>) {
    let Ok(read) = dir.read_dir_utf8() else {
        return;
    };
    for entry in read.flatten() {
        // `file_type` does not follow a symlink, so a link is never a regular file here.
        let regular = entry.file_type().is_ok_and(|t| t.is_file());
        let old = day_of_file(entry.file_name()).is_some_and(|day| today - day > KEEP_DAYS);
        if regular && old {
            let _ = remove(entry.path());
        }
    }
}

/// The day, as days since 1970-01-01, that the day file `name` holds; `None` for any name
/// [`day_file`] does not make. xtask holds the same rule (`job_log::day_of_file`); a change
/// updates both.
fn day_of_file(name: &str) -> Option<i64> {
    let date = name.strip_suffix(".jsonl")?;
    let shaped = date.len() == 10
        && date.bytes().enumerate().all(|(i, c)| match i {
            4 | 7 => c == b'-',
            _ => c.is_ascii_digit(),
        });
    if !shaped {
        return None;
    }
    let y: i64 = date[0..4].parse().ok()?;
    let m: u32 = date[5..7].parse().ok()?;
    let d: u32 = date[8..10].parse().ok()?;
    let day = days_from_civil(y, m, d);
    let secs = u64::try_from(day).ok()?.checked_mul(86_400)?;
    (day_file(secs) == name).then_some(day)
}

/// The day of `secs` since the Unix epoch, as days since 1970-01-01.
fn day_of(secs: u64) -> i64 {
    i64::try_from(secs / 86_400).unwrap_or(i64::MAX)
}

/// Writes `line` to `dir/file` with one `write` call in append mode, and says whether this call
/// made the file. A short write is an error.
pub fn append_line(dir: &Utf8Path, file: &str, line: &[u8]) -> Result<bool, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("make {dir}: {e}"))?;
    let path = dir.join(file);
    let open = |new: bool| OpenOptions::new().append(true).create_new(new).open(&path);
    let (mut f, made) = match open(true) {
        Ok(f) => (f, true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            (open(false).map_err(|e| format!("open {path}: {e}"))?, false)
        }
        Err(e) => return Err(format!("open {path}: {e}")),
    };
    let n = f.write(line).map_err(|e| format!("write {path}: {e}"))?;
    if n != line.len() {
        return Err(format!(
            "short write to {path}: {n} of {} bytes",
            line.len()
        ));
    }
    Ok(made)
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

/// The Unix seconds of `text` in the one form [`rfc3339`] writes, `YYYY-MM-DDTHH:MM:SSZ`;
/// `None` for any other text, a date or time that does not exist, and a time before 1970.
pub fn secs_of_rfc3339(text: &str) -> Option<u64> {
    let shaped = text.len() == 20
        && text.bytes().enumerate().all(|(i, c)| match i {
            4 | 7 => c == b'-',
            10 => c == b'T',
            13 | 16 => c == b':',
            19 => c == b'Z',
            _ => c.is_ascii_digit(),
        });
    if !shaped {
        return None;
    }
    let num = |at: std::ops::Range<usize>| text[at].parse::<u32>().ok();
    let day = days_from_civil(i64::from(num(0..4)?), num(5..7)?, num(8..10)?);
    let time = num(11..13)? * 3600 + num(14..16)? * 60 + num(17..19)?;
    let secs = u64::try_from(day)
        .ok()?
        .checked_mul(86_400)?
        .checked_add(u64::from(time))?;
    // A month 13 or an hour 24 still adds up to some time: only the text that time writes back
    // as is a real one.
    (rfc3339(secs) == text).then_some(secs)
}

/// Days since 1970-01-01 of the proleptic Gregorian date `y`-`m`-`d`; the inverse of [`civil`].
/// xtask holds the same rule (`nightly_timer::days_from_civil`); a change updates both.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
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
    fn a_utc_time_in_the_written_form_reads_back_as_its_seconds() {
        // Each case: the text, and the seconds it reads as.
        for (text, want) in [
            ("1970-01-01T00:00:00Z", Some(0)),
            ("2024-02-29T23:59:59Z", Some(1_709_251_199)),
            ("2026-12-02T20:31:05Z", Some(1_796_243_465)),
            ("2023-02-29T00:00:00Z", None),
            ("2026-13-01T00:00:00Z", None),
            ("2026-12-02T24:00:00Z", None),
            ("2026-12-02T20:60:00Z", None),
            ("0001-01-01T00:00:00Z", None),
            ("2026-12-02T20:31:05.5Z", None),
            ("2026-12-02T20:31:05+00:00", None),
            ("2026-12-02 20:31:05Z", None),
            ("", None),
        ] {
            assert_eq!(secs_of_rfc3339(text), want, "{text}");
            if let Some(secs) = want {
                assert_eq!(rfc3339(secs), text, "{text}");
            }
        }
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
        assert!(append_line(&dir, "d.jsonl", b"{\"a\":1}\n").expect("one"));
        assert!(!append_line(&dir, "d.jsonl", b"{\"a\":2}\n").expect("two"));
        let text = std::fs::read_to_string(dir.join("d.jsonl")).expect("read");
        assert_eq!(text, "{\"a\":1}\n{\"a\":2}\n");
        std::fs::write(tmp.path().join("plain"), "x").expect("file");
        let blocked = Utf8PathBuf::from_path_buf(tmp.path().join("plain/sub")).expect("utf8");
        assert!(append_line(&blocked, "d.jsonl", b"x\n").is_err());
    }

    /// Seconds at 01:00 UTC of day `day` since 1970-01-01.
    fn at(day: i64) -> u64 {
        u64::try_from(day).expect("a day after 1970") * 86_400 + 3600
    }

    /// The day file name of day `day`.
    fn name(day: i64) -> String {
        day_file(at(day))
    }

    /// A temp folder and its log folder inside it.
    fn log_dir() -> (tempfile::TempDir, Utf8PathBuf) {
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = Utf8PathBuf::from_path_buf(tmp.path().join("logs/lane")).expect("utf8");
        std::fs::create_dir_all(&dir).expect("dir");
        (tmp, dir)
    }

    const TODAY: i64 = 20_000;

    #[test]
    fn a_day_file_name_gives_its_day() {
        assert_eq!(day_of_file(&name(TODAY)), Some(TODAY));
        assert_eq!(day_of_file("1970-01-01.jsonl"), Some(0));
        assert_eq!(day_of_file("2024-02-29.jsonl"), Some(19_782));
        assert_eq!(day_of_file("2024-02-30.jsonl"), None);
        assert_eq!(day_of_file("2023-02-29.jsonl"), None);
        assert_eq!(day_of_file("2024-1-01.jsonl"), None);
        assert_eq!(day_of_file("2024-01-01.json"), None);
        assert_eq!(day_of_file("2024-01-01.jsonl.bak"), None);
        assert_eq!(day_of_file("x2024-01-01.jsonl"), None);
        assert_eq!(day_of_file("+024-01-01.jsonl"), None);
    }

    #[test]
    fn the_first_write_of_a_day_removes_only_old_day_files() {
        let (tmp, dir) = log_dir();
        let old = name(TODAY - KEEP_DAYS - 1);
        let edge = name(TODAY - KEEP_DAYS);
        let newer = name(TODAY - 1);
        for f in [&old, &edge, &newer, "notes.txt", "2000-01-01.jsonl.bak"] {
            std::fs::write(dir.join(f), "x\n").expect("seed");
        }
        // A folder with an old day file's name is not a regular file.
        let old_folder = name(TODAY - 50);
        std::fs::create_dir(dir.join(&old_folder)).expect("folder");
        // A symlink with an old day file's name is kept, and its target is never reached.
        let target = tmp.path().join("target.jsonl");
        std::fs::write(&target, "keep\n").expect("target");
        let link = name(TODAY - 40);
        std::os::unix::fs::symlink(&target, dir.join(&link)).expect("link");

        write_day(&dir, at(TODAY), b"a\n").expect("first");
        assert!(!dir.join(&old).exists(), "{old} stays");
        for kept in [
            &edge,
            &newer,
            "notes.txt",
            "2000-01-01.jsonl.bak",
            &old_folder,
        ] {
            assert!(dir.join(kept).exists(), "{kept} gone");
        }
        assert!(dir.join(&link).symlink_metadata().is_ok(), "the link went");
        assert_eq!(std::fs::read_to_string(&target).expect("target"), "keep\n");

        // A second write the same day makes no file, so it removes nothing.
        let later = name(TODAY - 35);
        std::fs::write(dir.join(&later), "x\n").expect("seed");
        write_day(&dir, at(TODAY) + 3600, b"b\n").expect("second");
        assert!(dir.join(&later).exists());
        let text = std::fs::read_to_string(dir.join(name(TODAY))).expect("today");
        assert_eq!(text, "a\nb\n");
    }

    #[test]
    fn a_failed_removal_never_fails_the_write() {
        let (_tmp, dir) = log_dir();
        let stuck = name(TODAY - 60);
        let gone = name(TODAY - 61);
        std::fs::write(dir.join(&stuck), "x\n").expect("seed");
        std::fs::write(dir.join(&gone), "x\n").expect("seed");
        let stuck_path = dir.join(&stuck);
        let written = write_day_with(&dir, at(TODAY), b"a\n", |path| {
            if path == stuck_path {
                Err(std::io::Error::other("refused"))
            } else {
                std::fs::remove_file(path)
            }
        });
        assert_eq!(written, Ok(()));
        assert!(dir.join(&stuck).exists());
        assert!(!dir.join(&gone).exists());
        let text = std::fs::read_to_string(dir.join(name(TODAY))).expect("today");
        assert_eq!(text, "a\n");
    }
}
