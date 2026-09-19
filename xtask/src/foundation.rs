//! Gate: the foundation suite may only ratchet toward green (DL-348 item 10).
//!
//! `crates/hylla-foundation/KNOWN_RED.txt` names every foundation test that is
//! red because the founding behaviour is absent. The check fails when the run
//! and the list disagree in EITHER direction: a listed test that passes means
//! the list was not shrunk in the change that made it pass, and an unlisted
//! test that fails is a regression. A listed test the run never reports, an
//! ignored test, or a run with no test events at all is also a failure — each
//! would otherwise let the list drift from the suite silently.
//!
//! Outcomes come from nextest's libtest-json stream: one JSON object per line,
//! `{"type":"test","event":"ok"|"failed"|"ignored","name":"<pkg>::<binary>$<test>"}`,
//! with a `#<n>` suffix on retried attempts. Nextest gates it behind
//! `NEXTEST_EXPERIMENTAL_LIBTEST_JSON=1`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

pub(crate) const PACKAGE: &str = "hylla-foundation";

/// `cargo xtask foundation [nextest args…]`: run the suite, then hold it to
/// the known-red list. Extra args pass through to `cargo nextest run`.
pub fn check(workspace_root: &Path, extra_args: &[String]) -> Result<()> {
    let list_path = workspace_root
        .join("crates")
        .join(PACKAGE)
        .join("KNOWN_RED.txt");
    let list = std::fs::read_to_string(&list_path)
        .with_context(|| format!("read {}", list_path.display()))?;
    let known_red = parse_known_red(&list)?;

    // The suite exits non-zero whenever a known-red test fails, so the exit
    // status carries no verdict here; the event stream does. Stderr stays on
    // the terminal so a build failure is visible rather than summarised.
    let output = Command::new("cargo")
        .args([
            "nextest",
            "run",
            "-p",
            PACKAGE,
            "--all-features",
            "--no-fail-fast",
            // The workspace default-filter drops this package from plain runs.
            "--ignore-default-filter",
            "--message-format",
            "libtest-json",
        ])
        .args(extra_args)
        .env("NEXTEST_EXPERIMENTAL_LIBTEST_JSON", "1")
        .current_dir(workspace_root)
        .stderr(Stdio::inherit())
        .output()
        .context("spawn `cargo nextest run` (install cargo-nextest; this gate has no fallback)")?;
    let stream = String::from_utf8(output.stdout).context("nextest stdout is not UTF-8")?;
    let outcomes = parse_outcomes(&stream)?;

    let problems = problems(&known_red, &outcomes);
    let red = outcomes.values().filter(|o| **o == Outcome::Failed).count();
    if problems.is_empty() {
        println!(
            "foundation: {} test(s), {red} known red, {} green — matches KNOWN_RED.txt",
            outcomes.len(),
            outcomes.len() - red
        );
        return Ok(());
    }
    eprintln!(
        "\x1b[31mfoundation: run disagrees with KNOWN_RED.txt ({} problem(s)):\x1b[0m",
        problems.len()
    );
    for p in &problems {
        eprintln!("  {p}");
    }
    bail!(
        "foundation suite and KNOWN_RED.txt disagree (nextest exit: {})",
        output.status
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Passed,
    Failed,
    Ignored,
}

/// Entries are `<target>::<test> | <unit> | <why>`; `#` lines are comments.
fn parse_known_red(text: &str) -> Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let key = line.split('|').next().unwrap_or_default().trim();
        if key.is_empty() || !key.contains("::") {
            bail!("KNOWN_RED.txt line {}: no `<target>::<test>` key", n + 1);
        }
        if !out.insert(key.to_owned()) {
            bail!("KNOWN_RED.txt line {}: `{key}` listed twice", n + 1);
        }
    }
    Ok(out)
}

/// Final outcome per `<binary>::<test>`; a retried test's last attempt wins.
fn parse_outcomes(stream: &str) -> Result<BTreeMap<String, Outcome>> {
    let mut out = BTreeMap::new();
    for (n, line) in stream.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let fields = parse_flat_object(line)
            .with_context(|| format!("nextest stdout line {}: not a libtest-json event", n + 1))?;
        if fields.get("type").map(String::as_str) != Some("test") {
            continue;
        }
        let outcome = match fields.get("event").map(String::as_str) {
            Some("ok") => Outcome::Passed,
            Some("failed") => Outcome::Failed,
            Some("ignored") => Outcome::Ignored,
            Some("started") => continue,
            other => bail!(
                "nextest stdout line {}: unknown test event {other:?}",
                n + 1
            ),
        };
        let name = fields
            .get("name")
            .with_context(|| format!("nextest stdout line {}: test event without name", n + 1))?;
        out.insert(test_key(name)?, outcome);
    }
    if out.is_empty() {
        bail!("nextest reported no test outcomes; the suite did not run");
    }
    Ok(out)
}

/// `<pkg>::<binary>$<test>[#<retry>]` → `<binary>::<test>`, the list's key.
fn test_key(name: &str) -> Result<String> {
    let (suite, test) = name
        .split_once('$')
        .with_context(|| format!("test name `{name}` has no `$` separator"))?;
    let binary = suite
        .strip_prefix(PACKAGE)
        .and_then(|s| s.strip_prefix("::"))
        .with_context(|| format!("test `{name}` is not from {PACKAGE}"))?;
    let test = test.split_once('#').map_or(test, |(t, _)| t);
    Ok(format!("{binary}::{test}"))
}

fn problems(known_red: &BTreeSet<String>, outcomes: &BTreeMap<String, Outcome>) -> Vec<String> {
    let mut out = Vec::new();
    for key in known_red {
        match outcomes.get(key) {
            Some(Outcome::Passed) => out.push(format!(
                "{key}: listed in KNOWN_RED.txt but PASSES — remove it from the list"
            )),
            None => out.push(format!(
                "{key}: listed in KNOWN_RED.txt but not reported by the run — stale entry"
            )),
            Some(Outcome::Failed | Outcome::Ignored) => {}
        }
    }
    for (key, outcome) in outcomes {
        match outcome {
            Outcome::Ignored => out.push(format!(
                "{key}: IGNORED — foundation tests are never skipped"
            )),
            Outcome::Failed if !known_red.contains(key) => out.push(format!(
                "{key}: FAILS and is not in KNOWN_RED.txt — regression"
            )),
            Outcome::Failed | Outcome::Passed => {}
        }
    }
    out
}

/// Parses one flat JSON object into key → value text. Nested values are
/// refused rather than skipped: libtest-json events are flat, so a nested one
/// means the format changed under this parser.
fn parse_flat_object(line: &str) -> Result<BTreeMap<String, String>> {
    let mut chars = line.chars().peekable();
    let mut out = BTreeMap::new();
    skip_ws(&mut chars);
    if chars.next() != Some('{') {
        bail!("expected `{{`");
    }
    loop {
        skip_ws(&mut chars);
        match chars.peek() {
            Some('}') => {
                chars.next();
                break;
            }
            Some('"') => {}
            other => bail!("expected a key, found {other:?}"),
        }
        let key = parse_string(&mut chars)?;
        skip_ws(&mut chars);
        if chars.next() != Some(':') {
            bail!("expected `:` after key `{key}`");
        }
        skip_ws(&mut chars);
        let value = match chars.peek() {
            Some('"') => parse_string(&mut chars)?,
            Some('{' | '[') => bail!("nested value under `{key}`"),
            Some(_) => {
                let mut scalar = String::new();
                while let Some(&c) = chars.peek() {
                    if c == ',' || c == '}' || c.is_whitespace() {
                        break;
                    }
                    scalar.push(c);
                    chars.next();
                }
                scalar
            }
            None => bail!("truncated after key `{key}`"),
        };
        out.insert(key, value);
        skip_ws(&mut chars);
        match chars.next() {
            Some(',') => {}
            Some('}') => break,
            other => bail!("expected `,` or `}}`, found {other:?}"),
        }
    }
    skip_ws(&mut chars);
    if chars.next().is_some() {
        bail!("trailing bytes after object");
    }
    Ok(out)
}

fn skip_ws(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while chars.peek().is_some_and(|c| c.is_whitespace()) {
        chars.next();
    }
}

fn parse_string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Result<String> {
    if chars.next() != Some('"') {
        bail!("expected `\"`");
    }
    let mut s = String::new();
    loop {
        match chars.next() {
            Some('"') => return Ok(s),
            Some('\\') => match chars.next() {
                Some('"') => s.push('"'),
                Some('\\') => s.push('\\'),
                Some('/') => s.push('/'),
                Some('b') => s.push('\u{8}'),
                Some('f') => s.push('\u{c}'),
                Some('n') => s.push('\n'),
                Some('r') => s.push('\r'),
                Some('t') => s.push('\t'),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let code = u32::from_str_radix(&hex, 16)
                        .with_context(|| format!("bad \\u escape `{hex}`"))?;
                    // Surrogate halves carry no scalar of their own; only
                    // test names are read, and those are Rust identifiers.
                    s.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                }
                other => bail!("bad escape {other:?}"),
            },
            Some(c) => s.push(c),
            None => bail!("unterminated string"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "# comment\n\
        lsp::calls_edge_cross_file_rust | U8 | no calls edges\n\
        levels::caller_level_exceeds_callee_level | U11 | levels are depth\n";

    fn event(event: &str, binary: &str, test: &str) -> String {
        format!(
            r#"{{"type":"test","event":"{event}","name":"hylla-foundation::{binary}${test}","exec_time":0.01}}"#
        )
    }

    fn stream(events: &[String]) -> String {
        let mut s = String::from(r#"{"type":"suite","event":"started","test_count":3}"#);
        s.push('\n');
        for e in events {
            s.push_str(e);
            s.push('\n');
        }
        s.push_str(
            r#"{"type":"suite","event":"failed","passed":1,"failed":2,"ignored":0,"measured":0,"filtered_out":0,"exec_time":0.1}"#,
        );
        s
    }

    fn run(list: &str, stream: &str) -> Vec<String> {
        problems(
            &parse_known_red(list).expect("list"),
            &parse_outcomes(stream).expect("stream"),
        )
    }

    #[test]
    fn listed_test_passing_fails_the_check() {
        let s = stream(&[
            event("ok", "lsp", "calls_edge_cross_file_rust"),
            event("failed", "levels", "caller_level_exceeds_callee_level"),
            event("ok", "search", "exact_vector_search_default"),
        ]);
        let p = run(LIST, &s);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].starts_with("lsp::calls_edge_cross_file_rust:"),
            "{p:?}"
        );
        assert!(p[0].contains("PASSES"), "{p:?}");
    }

    #[test]
    fn unlisted_failing_test_fails_the_check() {
        let s = stream(&[
            event("failed", "lsp", "calls_edge_cross_file_rust"),
            event("failed", "levels", "caller_level_exceeds_callee_level"),
            event("failed", "search", "exact_vector_search_default"),
        ]);
        let p = run(LIST, &s);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].starts_with("search::exact_vector_search_default:"),
            "{p:?}"
        );
        assert!(p[0].contains("regression"), "{p:?}");
    }

    #[test]
    fn exactly_matching_run_passes_the_check() {
        let s = stream(&[
            event("started", "lsp", "calls_edge_cross_file_rust"),
            event("failed", "lsp", "calls_edge_cross_file_rust"),
            event("failed", "levels", "caller_level_exceeds_callee_level"),
            event("ok", "search", "exact_vector_search_default"),
        ]);
        assert_eq!(run(LIST, &s), Vec::<String>::new());
    }

    #[test]
    fn listed_test_absent_from_the_run_fails_the_check() {
        let s = stream(&[event("failed", "lsp", "calls_edge_cross_file_rust")]);
        let p = run(LIST, &s);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].contains("stale entry"), "{p:?}");
    }

    #[test]
    fn ignored_test_fails_the_check() {
        let s = stream(&[
            event("failed", "lsp", "calls_edge_cross_file_rust"),
            event("failed", "levels", "caller_level_exceeds_callee_level"),
            event("ignored", "search", "exact_vector_search_default"),
        ]);
        let p = run(LIST, &s);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].contains("IGNORED"), "{p:?}");
    }

    #[test]
    fn retried_test_final_attempt_decides() {
        let s = stream(&[
            event("failed", "lsp", "calls_edge_cross_file_rust#1"),
            event("ok", "lsp", "calls_edge_cross_file_rust#2"),
            event("failed", "levels", "caller_level_exceeds_callee_level"),
        ]);
        let p = run(LIST, &s);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].contains("PASSES"), "{p:?}");
    }

    #[test]
    fn run_with_no_test_events_is_refused() {
        let s = r#"{"type":"suite","event":"started","test_count":0}"#;
        assert!(parse_outcomes(s).is_err());
    }

    #[test]
    fn duplicate_list_entry_is_refused() {
        let list = "a::b | U1 | x\na::b | U2 | y\n";
        assert!(parse_known_red(list).is_err());
    }

    #[test]
    fn escaped_stdout_field_does_not_confuse_the_name() {
        let line = r#"{"type":"test","event":"failed","name":"hylla-foundation::lsp$calls_edge_cross_file_rust","stdout":"panicked: \"name\":\"x\" é\n"}"#;
        let out = parse_outcomes(line).expect("parse");
        assert_eq!(
            out.get("lsp::calls_edge_cross_file_rust"),
            Some(&Outcome::Failed)
        );
    }

    #[test]
    fn real_list_parses() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("root");
        let text = std::fs::read_to_string(root.join("crates/hylla-foundation/KNOWN_RED.txt"))
            .expect("read KNOWN_RED.txt");
        assert!(!parse_known_red(&text).expect("parse").is_empty());
    }
}
