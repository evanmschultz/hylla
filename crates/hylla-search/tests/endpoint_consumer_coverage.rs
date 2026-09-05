//! Coverage guard: an analytics module that reads an edge ENDPOINT must also
//! call the endpoint helper.
//!
//! WHY a source scan and not a type-name grep: a new consumer can mention only
//! `EdgeQuery`, return `edge.from`, and never name `NodeQuery` — invisible to
//! the command the root claim was graded by. This ranges over what a file DOES.
//!
//! WHY the file set is a run-time directory walk: an allowlist would have to be
//! edited to admit a new module, so a new module would arrive already exempt.
//!
//! NAMED RECOGNISER, per `docs/CASCADE_METHODOLOGY.md` §2.9b — this is a SYNTAX
//! matcher, not an oracle over every possible consumer. The admitted forms are
//! in [`Facts`]; the aggregation unit is the FILE, and a second function added
//! to a file that already contains a helper call evades by construction.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Modules exempt from the walk: the helper itself, and a re-export module that
/// carries no logic. NOT an exemption for a consumer — both are structural.
const SKIP: [&str; 2] = ["endpoint.rs", "mod.rs"];

fn analytics_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("analytics")
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Blanks comments and literal bodies, preserving byte positions' line breaks.
///
/// WHY: prose must neither satisfy nor defeat the recogniser. A doc comment
/// saying "reads `edge.to`" would otherwise redden a file that reads nothing,
/// and a `// endpoint::open_node_ids(...)` comment would otherwise excuse one.
/// String bodies go too, so `"{"` cannot desynchronise the brace matcher.
fn blank_comments_and_literals(src: &str) -> String {
    let c: Vec<char> = src.chars().collect();
    let n = c.len();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let blank = |out: &mut String, ch: char| out.push(if ch == '\n' { '\n' } else { ' ' });

    while i < n {
        let ch = c[i];

        if ch == '/' && i + 1 < n && c[i + 1] == '/' {
            while i < n && c[i] != '\n' {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        if ch == '/' && i + 1 < n && c[i + 1] == '*' {
            let mut depth = 0usize;
            while i < n {
                if c[i] == '/' && i + 1 < n && c[i + 1] == '*' {
                    depth += 1;
                    out.push(' ');
                    out.push(' ');
                    i += 2;
                    continue;
                }
                if c[i] == '*' && i + 1 < n && c[i + 1] == '/' {
                    depth -= 1;
                    out.push(' ');
                    out.push(' ');
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                    continue;
                }
                blank(&mut out, c[i]);
                i += 1;
            }
            continue;
        }

        // Raw string: r"..", r#".."#, and the br-prefixed forms.
        if ch == 'r' && (i == 0 || !is_ident_char(c[i - 1]) || c[i - 1] == 'b') {
            let mut j = i + 1;
            let mut hashes = 0usize;
            while j < n && c[j] == '#' {
                hashes += 1;
                j += 1;
            }
            if j < n && c[j] == '"' {
                while i <= j {
                    out.push(' ');
                    i += 1;
                }
                'raw: while i < n {
                    if c[i] == '"' {
                        let mut k = i + 1;
                        let mut seen = 0usize;
                        while k < n && c[k] == '#' && seen < hashes {
                            seen += 1;
                            k += 1;
                        }
                        if seen == hashes {
                            while i < k {
                                out.push(' ');
                                i += 1;
                            }
                            break 'raw;
                        }
                    }
                    blank(&mut out, c[i]);
                    i += 1;
                }
                continue;
            }
        }

        if ch == '"' {
            out.push(' ');
            i += 1;
            while i < n {
                if c[i] == '\\' {
                    out.push(' ');
                    out.push(' ');
                    i += 2;
                    continue;
                }
                if c[i] == '"' {
                    out.push(' ');
                    i += 1;
                    break;
                }
                blank(&mut out, c[i]);
                i += 1;
            }
            continue;
        }

        if ch == '\'' {
            // Char literal vs lifetime: `'\n'` or `'x'` is a literal, `'a` is not.
            if i + 1 < n && c[i + 1] == '\\' {
                out.push(' ');
                i += 1;
                while i < n {
                    if c[i] == '\\' {
                        out.push(' ');
                        out.push(' ');
                        i += 2;
                        continue;
                    }
                    if c[i] == '\'' {
                        out.push(' ');
                        i += 1;
                        break;
                    }
                    out.push(' ');
                    i += 1;
                }
                continue;
            }
            if i + 2 < n && c[i + 2] == '\'' {
                out.push_str("   ");
                i += 3;
                continue;
            }
            out.push(ch);
            i += 1;
            continue;
        }

        out.push(ch);
        i += 1;
    }
    out
}

/// Blanks every `#[cfg(test)] mod … { … }` body.
///
/// WHY: test code constructs edge queries and reads endpoints on purpose. Left
/// in, a test-module call to the helper would satisfy the requirement for a
/// production consumer that makes none — the guard would grade the wrong bytes.
fn blank_test_modules(src: &str) -> String {
    const ATTR: &str = "#[cfg(test)]";
    let mut out: Vec<char> = src.chars().collect();
    let chars: Vec<char> = out.clone();
    let attr: Vec<char> = ATTR.chars().collect();
    let mut starts: Vec<usize> = Vec::new();
    for i in 0..chars.len() {
        if chars[i..].starts_with(&attr[..]) {
            starts.push(i);
        }
    }

    for start in starts {
        let mut i = start + attr.len();
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        // Only a `mod` item is blanked; any other `#[cfg(test)]` item is left
        // alone, because brace-matching from it would swallow unrelated code.
        if !chars[i..].starts_with(&['m', 'o', 'd']) {
            continue;
        }
        let Some(open) = (i..chars.len()).find(|&k| chars[k] == '{') else {
            continue;
        };
        let mut depth = 0usize;
        let mut k = open;
        while k < chars.len() {
            match chars[k] {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            k += 1;
        }
        for slot in out.iter_mut().take(k.min(chars.len() - 1) + 1).skip(start) {
            if *slot != '\n' {
                *slot = ' ';
            }
        }
    }
    out.into_iter().collect()
}

/// One identifier occurrence with the context the recogniser judges it by.
struct Tok {
    text: String,
    prev: Option<char>,
    prev2: Option<char>,
    next: Option<char>,
    /// Innermost unclosed delimiter — distinguishes a struct pattern's
    /// `Edge { from, .. }` from a call's `f(a, from, b)`.
    enclosing: Option<char>,
}

fn tokenize(src: &str) -> Vec<Tok> {
    let c: Vec<char> = src.chars().collect();
    let n = c.len();
    let mut stack: Vec<char> = Vec::new();
    let mut toks = Vec::new();
    let mut i = 0usize;
    let prev_significant = |c: &[char], mut k: usize| -> (Option<char>, Option<char>) {
        let mut first = None;
        while k > 0 {
            k -= 1;
            if !c[k].is_whitespace() {
                first = Some(c[k]);
                break;
            }
        }
        let mut second = None;
        while k > 0 {
            k -= 1;
            if !c[k].is_whitespace() {
                second = Some(c[k]);
                break;
            }
        }
        (first, second)
    };

    while i < n {
        let ch = c[i];
        match ch {
            '(' | '[' | '{' => stack.push(ch),
            ')' | ']' | '}' => {
                stack.pop();
            }
            _ => {}
        }
        if is_ident_char(ch) && !ch.is_ascii_digit() {
            let start = i;
            while i < n && is_ident_char(c[i]) {
                i += 1;
            }
            let (prev, prev2) = prev_significant(&c, start);
            let next = c[i..].iter().copied().find(|x| !x.is_whitespace());
            toks.push(Tok {
                text: c[start..i].iter().collect(),
                prev,
                prev2,
                next,
                enclosing: stack.last().copied(),
            });
            continue;
        }
        i += 1;
    }
    toks
}

/// The recogniser's verdict for one file. Every field names an ADMITTED
/// spelling; anything else is a declared exclusion, not a miss.
struct Facts {
    /// Part 1: `EdgeQuery` immediately followed by `{`, or a `.edges(` call.
    constructs_edge_query: bool,
    /// Part 2: a field read spelled `.from`/`.to` on a binding — `.to_string`
    /// and friends are excluded because the identifier tokenizes as `to_string`
    /// and never as `to`, and `.to(` is excluded as a method call — or a
    /// struct-pattern shorthand binding of `from`/`to` directly inside braces.
    reads_endpoint: bool,
    /// A call to an identifier the file names through `endpoint::…`, whether
    /// spelled path-qualified (`endpoint::open_node_ids(`) or imported and
    /// called bare. A `use` line alone is NOT a call.
    calls_helper: bool,
}

fn facts(stripped: &str) -> Facts {
    let toks = tokenize(stripped);

    let mut helper_idents: BTreeSet<String> = BTreeSet::new();
    let mut expect_helper_name = false;
    for t in &toks {
        if expect_helper_name {
            helper_idents.insert(t.text.clone());
        }
        // `endpoint` immediately followed by `::` introduces helper names; a
        // `endpoint::{a, b}` group keeps the flag until the group closes.
        expect_helper_name = if t.text == "endpoint" && t.next == Some(':') {
            true
        } else {
            expect_helper_name && t.next == Some(',')
        };
    }

    let mut constructs = false;
    let mut reads = false;
    let mut calls = false;
    for t in &toks {
        if t.text == "EdgeQuery" && t.next == Some('{') {
            constructs = true;
        }
        if t.text == "edges" && t.prev == Some('.') && t.next == Some('(') {
            constructs = true;
        }
        if t.text == "from" || t.text == "to" {
            let field_read = t.prev == Some('.') && t.prev2 != Some('.') && t.next != Some('(');
            let shorthand = matches!(t.prev, Some('{') | Some(','))
                && matches!(t.next, Some(',') | Some('}'))
                && t.enclosing == Some('{');
            if field_read || shorthand {
                reads = true;
            }
        }
        if helper_idents.contains(&t.text) && t.next == Some('(') {
            calls = true;
        }
    }

    Facts {
        constructs_edge_query: constructs,
        reads_endpoint: reads,
        calls_helper: calls,
    }
}

/// A file that constructs an edge query AND reads an endpoint must call the
/// endpoint helper somewhere in it.
///
/// The claim is exactly this wide: what reddens is a FILE with no helper call
/// anywhere in it. A second function in a file that already calls the helper is
/// an ADMITTED, declared residual — per-function aggregation needs an AST walk
/// and a `syn` dependency no manifest in this workspace carries.
#[test]
fn every_analytics_file_reading_an_edge_endpoint_calls_the_endpoint_helper() {
    let dir = analytics_dir();
    let mut scanned: Vec<String> = Vec::new();
    let mut violators: Vec<String> = Vec::new();

    let entries = std::fs::read_dir(&dir).expect("analytics dir must exist");
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("utf-8 file name")
            .to_string();
        if SKIP.contains(&name.as_str()) {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("readable source");
        let stripped = blank_test_modules(&blank_comments_and_literals(&src));
        let f = facts(&stripped);
        scanned.push(format!(
            "{name}: edge_query={} endpoint_read={} helper_call={}",
            f.constructs_edge_query, f.reads_endpoint, f.calls_helper
        ));
        if f.constructs_edge_query && f.reads_endpoint && !f.calls_helper {
            violators.push(name);
        }
    }

    assert!(
        !scanned.is_empty(),
        "the walk found no analytics module — the guard would pass vacuously"
    );

    violators.sort();
    assert!(
        violators.is_empty(),
        "analytics files read an edge endpoint without calling the endpoint helper: {violators:?}\nscanned:\n  {}",
        scanned.join("\n  ")
    );
}
