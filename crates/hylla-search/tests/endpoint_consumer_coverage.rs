//! Coverage guard: an analytics module that reads an edge ENDPOINT must also
//! call the endpoint helper.
//!
//! WHY a source scan and not a type-name grep: a consumer can mention only
//! `EdgeQuery`, return `edge.from`, and never name `NodeQuery` — invisible to
//! the command the root claim was graded by. This reads what a file SPELLS, over
//! every file under the root; it is a RECOGNISER over spellings, not over
//! consumers, and the spellings it admits are enumerated below.
//!
//! WHY the file set is a run-time RECURSIVE directory walk: an allowlist would
//! have to be edited to admit a new module, so a new module would arrive already
//! exempt. A subdirectory is descended into, never skipped, and an entry that is
//! neither a directory nor a `.rs` file fails the test rather than vanishing.
//!
//! NAMED RECOGNISER, per `docs/CASCADE_METHODOLOGY.md` §2.9b — this is a SYNTAX
//! matcher, not an oracle over every possible consumer. The aggregation unit is
//! the FILE, and the admitted spellings, all in [`Facts`], are exactly:
//! - PART 1, reaching the edge stream: the token `EdgeQuery` immediately
//!   followed by `{`, or a `.edges(` call. Those two, and nothing else.
//! - PART 2, reading an endpoint: `.from`/`.to` as a field read on a binding, or
//!   a struct-pattern shorthand binding of `from`/`to` inside braces.
//! - THE REQUIREMENT: a call to an identifier the file names through a literal
//!   `endpoint::` path, whether path-qualified or imported and called bare.
//!
//! THE ONE STRUCTURAL SKIP is `endpoint.rs`, matched on its path relative to the
//! analytics root, because it IS the helper: a helper that satisfied its own
//! requirement would be circular. Nothing else is exempt by name, and `mod.rs`
//! is scanned exactly like any other file.
//!
//! DECLARED EXCLUSIONS — each follows from the recogniser enumerated above, and
//! is admitted as out of scope rather than claimed away:
//! - a SECOND function in a file that ALREADY calls the helper (the aggregation
//!   unit is the file, so the file still contains its required call);
//! - a consumer that RECEIVES a drained edge collection as a parameter and
//!   constructs no query itself (part 1 never fires);
//! - an endpoint reached through a METHOD call (`edge.to()`, `edge.source()`),
//!   deliberately excluded so `.to_string()` and friends stay green;
//! - a MACRO INVOCATION, whose endpoint read exists only after expansion. Only
//!   the invocation site evades; the file holding the macro's DEFINITION is
//!   caught normally when it lives under this root;
//! - a consumer living OUTSIDE `crates/hylla-search/src/analytics/`;
//! - a named-field struct pattern (`Edge { from: src, .. }`), because the
//!   binding introduced is `src` and `from` appears in field position;
//! - `#[cfg(test)]` written with inner whitespace (`#[cfg( test )]`), which the
//!   literal attribute match does not see, and likewise `#[cfg(all(test, …))]`
//!   and `#[cfg(any(test, …))]`: such a module is NOT blanked, so a helper call
//!   inside it satisfies the requirement for a production consumer in the same
//!   file;
//! - a `#[cfg(test)]` item that is not a `mod`: only the literal token `mod`
//!   is blanked, so a helper call inside a `#[cfg(test)]` free `fn` excuses a
//!   production consumer in the same file;
//! - a consumer reaching the stream through `Storage::edges_page` rather than
//!   `Storage::edges`, AND ONLY WHERE THE QUERY ARRIVES AS A BINDING.
//!   `edges_page` tokenizes as one identifier, so `.edges(` never matches; a
//!   bound argument (`edges_page(q, ..)`) is not the token `EdgeQuery`, so part
//!   1 does not fire and such a paginated consumer returning `e.from` is GREEN.
//!   The literal argument spelling `edges_page(EdgeQuery { .. }, ..)` DOES fire
//!   part 1 and is RED. It is a SECOND production entry point to the same rows.
//!
//! A LOCALLY RENAMED `EdgeQuery` IMPORT IS **NOT** AN EXCLUSION: it was tried and
//! went RED, because the rename still reaches the stream through `.edges(`.
//!
//! OVER-RED SPELLINGS — a file the recogniser reddens although it is sound. Each
//! costs a false failure, never a false pass, so each is declared rather than
//! chased: the helper reached through a MODULE ALIAS (`use …endpoint as ep;` then
//! `ep::open_node_ids(…)`, tried, RED) or through a GLOB import (`use
//! …endpoint::*;`), because [`helper_idents`] needs the literal `endpoint::`; a
//! `fn` merely RETURNING `EdgeQuery` before a `{`; and a `use` group naming
//! `from` or `to`, which reads as a struct-pattern shorthand.
//!
//! WHAT DOES redden: an edge-only consumer spelling part 1 in one of the two
//! admitted ways, in any NON-SKIPPED file under the analytics root that holds no
//! helper call anywhere in it — a subdirectory and `mod.rs` included; an
//! existing consumer whose `endpoint::`
//! call is deleted; a file whose only `endpoint` token is a STRUCT FIELD named
//! `endpoint:`; and a production consumer in a file whose `#[cfg(test)]` module
//! carries a second attribute, carries a visibility qualifier, or is a bare
//! `mod tests;` declaration.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The ONE structural skip, matched on the path relative to the analytics root:
/// the helper module itself. NOT an exemption for a consumer.
const SKIP: [&str; 1] = ["endpoint.rs"];

fn analytics_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("analytics")
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn skip_ws(c: &[char], mut i: usize) -> usize {
    while i < c.len() && c[i].is_whitespace() {
        i += 1;
    }
    i
}

/// Index of the item token after any visibility qualifier at `i`, so
/// `pub(crate) mod tests` is reached exactly as a bare `mod tests` is.
///
/// `pub` must be the whole token, so an item named `pubs` is not consumed. An
/// unclosed `(` runs the skip to the end of input, which can only fail to blank
/// and never blank production code by mistake.
fn skip_visibility(c: &[char], i: usize) -> usize {
    if !c[i..].starts_with(&['p', 'u', 'b']) {
        return i;
    }
    let after = i + 3;
    if after < c.len() && is_ident_char(c[after]) {
        return i;
    }
    let mut k = skip_ws(c, after);
    if c.get(k) == Some(&'(') {
        let mut depth = 0usize;
        while k < c.len() {
            match c[k] {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        k += 1;
                        break;
                    }
                }
                _ => {}
            }
            k += 1;
        }
    }
    skip_ws(c, k)
}

/// Index of the `}` closing the `{` at `open`, or the last index if unbalanced.
fn matching_brace(c: &[char], open: usize) -> usize {
    let mut depth = 0usize;
    let mut k = open;
    while k < c.len() {
        match c[k] {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return k;
                }
            }
            _ => {}
        }
        k += 1;
    }
    c.len().saturating_sub(1)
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

/// Blanks every `#[cfg(test)] … mod NAME { … }` body, and the `#[cfg(test)] mod
/// NAME;` declaration form down to its semicolon.
///
/// WHY: test code constructs edge queries and reads endpoints on purpose. Left
/// in, a test-module call to the helper would satisfy the requirement for a
/// production consumer that makes none — the guard would grade the wrong bytes.
///
/// FURTHER ATTRIBUTES between `#[cfg(test)]` and `mod` are skipped, so a second
/// attribute cannot leave the module unblanked, and so is a VISIBILITY
/// QUALIFIER (`pub`, `pub(crate)`, `pub(super)`, `pub(in path)`): left
/// unblanked, such a module's test-side helper call would excuse a production
/// consumer in the same file. `mod` must be
/// the whole token, so `module` is not mistaken for it. A `mod NAME;`
/// DECLARATION owns no body, so blanking stops at the semicolon and the next
/// item is left intact — seizing its brace would blank production code. The
/// attribute is matched literally, so `#[cfg( test )]`, `#[cfg(all(test, …))]`
/// and `#[cfg(any(test, …))]` are declared exclusions.
fn blank_test_modules(src: &str) -> String {
    const ATTR: &str = "#[cfg(test)]";
    let chars: Vec<char> = src.chars().collect();
    let mut out = chars.clone();
    let attr: Vec<char> = ATTR.chars().collect();
    let mut starts: Vec<usize> = Vec::new();
    for i in 0..chars.len() {
        if chars[i..].starts_with(&attr[..]) {
            starts.push(i);
        }
    }

    for start in starts {
        let mut i = start + attr.len();
        // Any number of further attributes may sit between the cfg and the item.
        loop {
            i = skip_ws(&chars, i);
            let mut k = i;
            if k < chars.len() && chars[k] == '#' {
                k += 1;
                if k < chars.len() && chars[k] == '!' {
                    k += 1;
                }
                if k < chars.len() && chars[k] == '[' {
                    let mut depth = 0usize;
                    while k < chars.len() {
                        match chars[k] {
                            '[' => depth += 1,
                            ']' => {
                                depth -= 1;
                                if depth == 0 {
                                    k += 1;
                                    break;
                                }
                            }
                            _ => {}
                        }
                        k += 1;
                    }
                    i = k;
                    continue;
                }
            }
            break;
        }

        i = skip_visibility(&chars, i);

        // `mod` is the ONE admitted item shape. A `#[cfg(test)]` free `fn`,
        // `use`, `const` or `impl` is left alone and is a declared exclusion,
        // not a case this handles.
        if !chars[i..].starts_with(&['m', 'o', 'd']) {
            continue;
        }
        let after = i + 3;
        if after < chars.len() && is_ident_char(chars[after]) {
            continue;
        }
        let mut k = skip_ws(&chars, after);
        while k < chars.len() && is_ident_char(chars[k]) {
            k += 1;
        }
        k = skip_ws(&chars, k);
        let end = match chars.get(k) {
            Some(';') => k,
            Some('{') => matching_brace(&chars, k),
            _ => continue,
        };
        for slot in out.iter_mut().take(end + 1).skip(start) {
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

/// Every identifier the file names through a GENUINE `endpoint::` path.
///
/// WHY read the source bytes rather than one lookahead character: a struct field
/// spelled `endpoint:` is followed by a single colon, and a one-char lookahead
/// cannot tell it from a path. Both colons are required here, so
/// `Cfg { endpoint: normalize(scope) }` names no helper and cannot excuse a file.
///
/// Both the path form (`endpoint::open_node_ids`) and the import form
/// (`use …endpoint::{open_node_ids}`) yield the same identifier, so a bare call
/// of an imported name is recognised. Every identifier inside a `{…}` group is
/// taken, including a rename's `as` target and any nested sub-group.
fn helper_idents(src: &str) -> BTreeSet<String> {
    let c: Vec<char> = src.chars().collect();
    let n = c.len();
    let mut out = BTreeSet::new();
    let mut i = 0usize;

    let read_ident = |c: &[char], k: &mut usize| -> String {
        let s = *k;
        while *k < c.len() && is_ident_char(c[*k]) {
            *k += 1;
        }
        c[s..*k].iter().collect()
    };

    while i < n {
        if !is_ident_char(c[i]) || c[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        let word = read_ident(&c, &mut i);
        if word != "endpoint" || (start > 0 && is_ident_char(c[start - 1])) {
            continue;
        }
        let mut k = skip_ws(&c, i);
        if !(k + 1 < n && c[k] == ':' && c[k + 1] == ':') {
            continue;
        }
        k = skip_ws(&c, k + 2);
        if k < n && c[k] == '{' {
            let close = matching_brace(&c, k);
            k += 1;
            while k <= close && k < n {
                if is_ident_char(c[k]) && !c[k].is_ascii_digit() {
                    let name = read_ident(&c, &mut k);
                    out.insert(name);
                } else {
                    k += 1;
                }
            }
        } else if k < n && is_ident_char(c[k]) && !c[k].is_ascii_digit() {
            let name = read_ident(&c, &mut k);
            out.insert(name);
        }
    }
    out
}

/// The recogniser's verdict for one file. Every field names an ADMITTED
/// spelling; anything else is a declared exclusion, not a miss.
struct Facts {
    /// Part 1: `EdgeQuery` immediately followed by `{`, or a `.edges(` call.
    constructs_edge_query: bool,
    /// Part 2: a field read spelled `.from`/`.to` on a binding — `.to_string`
    /// and friends are excluded because the identifier tokenizes as `to_string`
    /// and never as `to`, and `.to(` is excluded as a method call — or a
    /// struct-pattern SHORTHAND binding of `from`/`to` directly inside braces. A
    /// named-field pattern (`Edge { from: src, .. }`) is a declared exclusion.
    reads_endpoint: bool,
    /// A call to an identifier the file names through a genuine `endpoint::`
    /// path, whether spelled path-qualified (`endpoint::open_node_ids(`) or
    /// imported and called bare. A `use` line alone is NOT a call, and a struct
    /// field spelled `endpoint:` names nothing — see [`helper_idents`].
    calls_helper: bool,
}

fn facts(stripped: &str) -> Facts {
    let toks = tokenize(stripped);
    let helper_idents = helper_idents(stripped);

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

/// Every `.rs` file under the analytics root, keyed by its path relative to that
/// root, RECURSIVELY. An entry that is neither a directory nor a `.rs` file is
/// collected into `unexpected` so the caller can fail on it: a silently dropped
/// entry is a hole the walk exists to prevent.
fn collect_sources(
    dir: &Path,
    prefix: &str,
    files: &mut Vec<(String, PathBuf)>,
    unexpected: &mut Vec<String>,
) {
    let read = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("readable analytics dir {}: {e}", dir.display()));
    let mut entries: Vec<PathBuf> = read.map(|e| e.expect("dir entry").path()).collect();
    entries.sort();

    for path in entries {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("utf-8 file name")
            .to_string();
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if path.is_dir() {
            collect_sources(&path, &rel, files, unexpected);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            files.push((rel, path));
        } else {
            unexpected.push(rel);
        }
    }
}

/// The production consumer every blanking case carries, so a blanker that
/// returned an empty string could not pass any of them.
const PROD: &str = "fn prod(e: &Edge) -> u64 { e.from }\n";

/// One `#[cfg(test)]` module whose body names the helper, under `vis`.
fn with_test_mod(vis: &str) -> String {
    format!("{PROD}#[cfg(test)] {vis}mod tests {{ endpoint::open_node_ids(x); }}\n")
}

/// Blanking replaces characters in place, so a shrunken output is a broken
/// blanker rather than a stricter one.
fn assert_blanked(src: &str, out: &str) {
    assert_eq!(
        out.chars().count(),
        src.chars().count(),
        "blanking must preserve positions, not delete text: {out:?}"
    );
    assert!(
        out.contains(PROD.trim_end()),
        "the production consumer must survive blanking: {out:?}"
    );
    assert!(
        !out.contains("endpoint"),
        "the test module's helper call must be gone: {out:?}"
    );
}

#[test]
fn cfg_test_module_with_pub_crate_visibility_is_blanked() {
    let src = with_test_mod("pub(crate) ");
    assert_blanked(&src, &blank_test_modules(&src));
}

#[test]
fn cfg_test_module_is_blanked_under_every_admitted_visibility_form() {
    for vis in ["", "pub ", "pub(super) ", "pub(in crate::a) "] {
        let src = with_test_mod(vis);
        assert_blanked(&src, &blank_test_modules(&src));
    }
}

#[test]
fn a_second_attribute_before_the_visibility_does_not_prevent_blanking() {
    let src = format!(
        "{PROD}#[cfg(test)] #[allow(dead_code)] mod tests {{ endpoint::open_node_ids(x); }}\n"
    );
    assert_blanked(&src, &blank_test_modules(&src));
}

#[test]
fn cfg_test_mod_declaration_blanks_only_to_its_semicolon() {
    let next = "fn later(e: &Edge) -> u64 { endpoint::open_node_ids(e.from) }\n";
    let src = format!("#[cfg(test)] pub(crate) mod tests;\n{next}");
    let out = blank_test_modules(&src);

    assert!(
        !out.contains("mod tests"),
        "the declaration itself must be blanked: {out:?}"
    );
    assert!(
        out.contains(next.trim_end()),
        "a declaration owns no body, so the next item must be left intact: {out:?}"
    );
}

#[test]
fn pubx_is_not_a_visibility_so_its_module_is_left_unblanked() {
    // Declared: the skip requires `pub` as a whole token, so `pubx` reaches the
    // item check as itself, `mod` is not found, and nothing is blanked.
    let src = with_test_mod("pubx ");
    let out = blank_test_modules(&src);
    assert!(
        out.contains("pubx mod tests") && out.contains("endpoint::open_node_ids"),
        "an item named `pubx` must not be consumed as a visibility: {out:?}"
    );
}

#[test]
fn cfg_all_test_module_is_a_declared_exclusion_and_is_not_blanked() {
    let src = format!(
        "{PROD}#[cfg(all(test, feature = \"x\"))] mod tests {{ endpoint::open_node_ids(x); }}\n"
    );
    let out = blank_test_modules(&src);
    assert!(
        out.contains("endpoint::open_node_ids"),
        "the attribute is matched literally, so this module is out of scope: {out:?}"
    );
}

/// A file that constructs an edge query AND reads an endpoint must call the
/// endpoint helper somewhere in it.
///
/// The claim is exactly this wide: what reddens is a FILE with no helper call
/// anywhere in it, anywhere under the analytics root including a subdirectory
/// and including `mod.rs`. A second function in a file that already calls the
/// helper is an ADMITTED, declared residual — per-function aggregation needs an
/// AST walk and a `syn` dependency no manifest in this workspace carries.
#[test]
fn every_analytics_file_reading_an_edge_endpoint_calls_the_endpoint_helper() {
    let dir = analytics_dir();
    let mut sources: Vec<(String, PathBuf)> = Vec::new();
    let mut unexpected: Vec<String> = Vec::new();
    collect_sources(&dir, "", &mut sources, &mut unexpected);

    assert!(
        unexpected.is_empty(),
        "the walk met entries it neither scanned nor descended into, so a consumer could hide in one: {unexpected:?}"
    );

    let mut scanned: Vec<String> = Vec::new();
    let mut violators: Vec<String> = Vec::new();
    for (rel, path) in sources {
        if SKIP.contains(&rel.as_str()) {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("readable source");
        let stripped = blank_test_modules(&blank_comments_and_literals(&src));
        let f = facts(&stripped);
        scanned.push(format!(
            "{rel}: edge_query={} endpoint_read={} helper_call={}",
            f.constructs_edge_query, f.reads_endpoint, f.calls_helper
        ));
        if f.constructs_edge_query && f.reads_endpoint && !f.calls_helper {
            violators.push(rel);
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
