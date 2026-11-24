//! The launch line run through each shell the core can type it into: POSIX `sh`, `bash`,
//! `zsh`, `zsh` with `RC_QUOTES` on, and `fish`. Each must read the line as the same words.
//!
//! The line starts `/usr/bin/printf`, by its absolute path, with `%s\n` as its first word. That
//! program reuses its format for each word after it, so it writes each of them back on a line of
//! its own and nothing else. A shell that splits, joins, expands or drops a word shows here as
//! other output; one that runs a part of a word shows as a file in the folder it ran in.
//!
//! Each shell is a child of this test. It reads no startup file (`sh` and `bash` with a plain
//! `-c` and no `ENV` or `BASH_ENV`, `zsh` with `-f`, `fish` with `--no-config`), gets only
//! the environment this test sets, has its input closed, and is waited for within a bound. A
//! missing `sh`, `bash` or `zsh` fails the test by name. `fish` runs only where it is installed:
//! where it is not, each test that wants it says so in one line and proves nothing about
//! `fish`. No test sleeps to pass time. `zsh -f` still reads `/etc/zshenv` where one exists; a
//! stock macOS has none.

#![cfg(unix)]

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use hylla_core::launch_line;

/// The failure bound of each shell's run. A passing run never waits this long.
const BOUND: Duration = Duration::from_secs(10);
/// The program every line starts.
const PRINTF: &str = "/usr/bin/printf";
/// The first word of every line: each word after it comes back on a line of its own.
const FORMAT: &str = r"%s\n";
/// The places `fish` is looked for, in order. None is in the home folder.
const FISH_PLACES: [&str; 4] = [
    "/opt/homebrew/bin/fish",
    "/usr/local/bin/fish",
    "/usr/bin/fish",
    "/bin/fish",
];

/// Words a shell could read as syntax, each one a word list of its own.
const HOSTILE: [&str; 22] = [
    "'",
    "''",
    r"\",
    r"\'",
    r"x\",
    ";touch p;#",
    "!!",
    "$(touch q)",
    "`touch r`",
    ";",
    "*",
    "~",
    "-n",
    " ",
    r"a'\'b\\",
    "   ",
    "'a'",
    r#""$HOME""#,
    "%d",
    "a b",
    "#",
    "&& touch s",
];

/// One shell and the flags that make it run the next argument as one command, reading no
/// startup file.
struct Shell {
    name: &'static str,
    program: PathBuf,
    flags: &'static [&'static str],
}

/// `path`, which must hold the shell `name`.
fn found(name: &str, path: &str) -> PathBuf {
    assert!(
        Path::new(path).is_file(),
        "the shell {name} is missing: no file at {path}"
    );
    PathBuf::from(path)
}

/// `fish`, where it is installed. Where it is not, one line on stderr says so and the caller
/// proves nothing about `fish`: a machine that builds Hylla need not have it.
fn fish() -> Option<Shell> {
    let Some(place) = FISH_PLACES
        .into_iter()
        .find(|place| Path::new(place).is_file())
    else {
        eprintln!("FISH NOT INSTALLED, NOT PROVEN: the launch line was not run through fish");
        return None;
    };
    Some(Shell {
        name: "fish",
        program: PathBuf::from(place),
        flags: &["--no-config", "-c"],
    })
}

/// Every shell the line must hold in. It fails, by name, when `sh`, `bash` or `zsh` is
/// missing. `fish` is among them only where it is installed.
fn shells() -> Vec<Shell> {
    let mut all = vec![
        Shell {
            name: "sh",
            program: found("sh", "/bin/sh"),
            flags: &["-c"],
        },
        Shell {
            name: "bash",
            program: found("bash", "/bin/bash"),
            flags: &["-c"],
        },
        Shell {
            name: "zsh",
            program: found("zsh", "/bin/zsh"),
            flags: &["-f", "-c"],
        },
        Shell {
            name: "zsh with RC_QUOTES",
            program: found("zsh", "/bin/zsh"),
            flags: &["-f", "-o", "rcquotes", "-c"],
        },
    ];
    all.extend(fish());
    all
}

/// A shell this test started. It is killed and reaped if the test leaves before it ended.
struct Running(Option<Child>);

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(child) = self.0.as_mut() {
            // Already gone is fine; a kill that fails otherwise leaves nothing to do.
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Reads `pipe` to its end on a thread of its own, so a shell never waits on a full pipe.
fn drained(mut pipe: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        // A read that fails ends the bytes there; the check then sees what came.
        let _ = pipe.read_to_end(&mut bytes);
        // The receiver is gone only when the test already failed on time.
        let _ = tx.send(bytes);
    });
    rx
}

/// What `shell` writes to its output when it runs `line` as one command in `work`, with its
/// home and its own folders in `home`. It fails when the shell does not end within the bound,
/// ends badly, or writes to its errors. A shell that outlives the bound is killed.
fn run(shell: &Shell, line: &[u8], home: &Path, work: &Path) -> Vec<u8> {
    let name = shell.name;
    let line = std::str::from_utf8(line).expect("a launch line is ASCII");
    let mut command = Command::new(&shell.program);
    command
        .args(shell.flags)
        .arg(line)
        .current_dir(work)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("TERM", "dumb")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut running = Running(Some(
        command
            .spawn()
            .unwrap_or_else(|e| panic!("start the shell {name}: {e}")),
    ));
    let child = running.0.as_mut().expect("the shell just started");
    let out = drained(child.stdout.take().expect("piped stdout"));
    let err = drained(child.stderr.take().expect("piped stderr"));
    let deadline = Instant::now() + BOUND;
    let left = || deadline.saturating_duration_since(Instant::now());
    let out = out
        .recv_timeout(left())
        .unwrap_or_else(|e| panic!("waited {BOUND:?} for {name} to close its output ({e})"));
    let err = err
        .recv_timeout(left())
        .unwrap_or_else(|e| panic!("waited {BOUND:?} for {name} to close its errors ({e})"));
    // A shell closes its outputs as it ends, so this wait is for its exit.
    let mut child = running.0.take().expect("the shell's handle");
    let pid = libc::pid_t::try_from(child.id()).expect("a pid");
    let (tx, ended) = mpsc::channel();
    thread::spawn(move || {
        // The receiver is gone only when the test already failed on time.
        let _ = tx.send(child.wait());
    });
    let status = match ended.recv_timeout(left()) {
        Ok(waited) => waited.unwrap_or_else(|e| panic!("wait for {name}: {e}")),
        Err(e) => {
            // SAFETY: kill(2) on this test's own child, whose wait had not ended at the bound,
            // so its pid is not yet free for another process.
            unsafe { libc::kill(pid, libc::SIGKILL) };
            panic!("waited {BOUND:?} for {name} to end ({e}); it was killed");
        }
    };
    assert!(
        status.success(),
        "{name} ended with {status}; it wrote {:?} and {:?}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    assert!(
        err.is_empty(),
        "{name} wrote to its errors: {:?}",
        String::from_utf8_lossy(&err)
    );
    out
}

/// It fails when `work` holds anything: a part of a word ran as a command.
fn nothing_made(work: &Path, name: &str, case: &str) {
    let made: Vec<_> = fs::read_dir(work)
        .expect("read the work folder")
        .map(|entry| entry.expect("an entry of the work folder").file_name())
        .collect();
    assert!(
        made.is_empty(),
        "{name} ran a part of {case}: it made {made:?}"
    );
}

/// The word lists every shell must read back: each hostile word alone, the pair that broke out
/// of the plainer quoting in `fish`, every plain character in one word, long words, and many
/// words.
fn word_lists() -> Vec<(String, Vec<String>)> {
    let mut lists: Vec<(String, Vec<String>)> = HOSTILE
        .iter()
        .map(|word| (format!("the word {word:?}"), vec![(*word).to_owned()]))
        .collect();
    lists.push((
        "the pair x\\ and ;touch p;#".to_owned(),
        vec![r"x\".to_owned(), ";touch p;#".to_owned()],
    ));
    let every: String = (0x20_u8..=0x7e).map(char::from).collect();
    lists.push(("every plain character".to_owned(), vec![every]));
    lists.push((
        "a long word of quotes and backslashes".to_owned(),
        vec![r"'\a;".repeat(500)],
    ));
    let long: String = (0..4000_u32)
        .map(|at| char::from(0x20 + (at % 95) as u8))
        .collect();
    lists.push(("a word of 4000 plain characters".to_owned(), vec![long]));
    let many = HOSTILE
        .iter()
        .cycle()
        .take(40)
        .map(|word| (*word).to_owned())
        .collect();
    lists.push(("40 words".to_owned(), many));
    lists
}

/// It fails when any shell reads a launch line as other words than the ones it was built from,
/// or runs a part of any word.
#[test]
fn every_shell_reads_the_line_as_the_words_it_was_built_from() {
    let home = tempfile::tempdir().expect("a home folder");
    let work = tempfile::tempdir().expect("a work folder");
    for shell in shells() {
        for (case, words) in word_lists() {
            let mut all = vec![FORMAT.to_owned()];
            all.extend(words.iter().cloned());
            let line = launch_line(Path::new(PRINTF), &all)
                .unwrap_or_else(|e| panic!("build the line for {case}: {e}"));
            let out = run(&shell, &line, home.path(), work.path());
            let want: String = words.iter().map(|word| format!("{word}\n")).collect();
            assert!(
                out == want.as_bytes(),
                "{} read {case} as other words: {:?}",
                shell.name,
                String::from_utf8_lossy(&out)
            );
            nothing_made(work.path(), shell.name, &case);
        }
    }
}

/// It fails when the `zsh` that should read with `RC_QUOTES` on does not, so its row would
/// prove nothing that plain `zsh` does not. With the option on, two quotes inside a quoted
/// string are one quote.
#[test]
fn rc_quotes_is_on_only_in_the_zsh_that_should_have_it() {
    let home = tempfile::tempdir().expect("a home folder");
    let work = tempfile::tempdir().expect("a work folder");
    let line = br"printf '%s\n' 'a''b'";
    for shell in shells()
        .iter()
        .filter(|shell| shell.name.starts_with("zsh"))
    {
        let want = if shell.flags.contains(&"rcquotes") {
            "a'b\n"
        } else {
            "ab\n"
        };
        let out = run(shell, line, home.path(), work.path());
        assert_eq!(String::from_utf8_lossy(&out), want, "{}", shell.name);
    }
}

/// It fails when the plainer quoting, which closes the quote, writes `\'` and opens it again,
/// does not break out in `fish` here: then this proof could not see the break it guards
/// against. The pair `x\` and `;touch p;#` makes `fish` run `touch p`. Where `fish` is not
/// installed it proves nothing and says so.
#[test]
fn the_plainer_quoting_breaks_out_in_fish_so_this_proof_can_see_a_break() {
    let home = tempfile::tempdir().expect("a home folder");
    let work = tempfile::tempdir().expect("a work folder");
    let Some(fish) = fish() else {
        return;
    };
    let line = br"'/usr/bin/printf' '%s\n' 'x\' ';touch p;#'";
    run(&fish, line, home.path(), work.path());
    assert!(
        work.path().join("p").exists(),
        "fish read the plainer quoting safely, so the proof cannot tell it from the rule's"
    );
}
