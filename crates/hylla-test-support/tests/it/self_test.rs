//! Source scans over the storage adapter's tree, with the positive controls
//! that make each scan fire.
//!
//! The storage contract suite itself runs against the real adapter in
//! `hylla-storage-sqlite/tests/contract.rs`; this file holds no `Storage` of its
//! own.

use hylla_storage::{REMEDY_MARKER, error::WindowBound};

/// Contents of each Rust string literal in `src`, with comments skipped.
///
/// Hand-rolled because the property needs only the bytes between quotes, and a
/// `///` line naming a port item must not read as rendered text. Raw strings,
/// char literals and block comments are consumed whole so an unpaired quote
/// inside one does not swallow the literal that follows it.
fn string_literals(src: &str) -> Vec<String> {
    let c: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '/' if c.get(i + 1) == Some(&'/') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '/' if c.get(i + 1) == Some(&'*') => {
                let mut depth = 1usize;
                i += 2;
                while i < c.len() && depth > 0 {
                    if c[i] == '/' && c.get(i + 1) == Some(&'*') {
                        depth += 1;
                        i += 2;
                    } else if c[i] == '*' && c.get(i + 1) == Some(&'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            'r' => {
                let mut h = i + 1;
                while c.get(h) == Some(&'#') {
                    h += 1;
                }
                if c.get(h) == Some(&'"') {
                    let hashes = h - i - 1;
                    let mut j = h + 1;
                    let mut lit = String::new();
                    while j < c.len() {
                        if c[j] == '"' && c[j + 1..].iter().take(hashes).all(|h| *h == '#') {
                            j += 1 + hashes;
                            break;
                        }
                        lit.push(c[j]);
                        j += 1;
                    }
                    out.push(lit);
                    i = j;
                } else {
                    i += 1;
                }
            }
            '\'' => {
                // A char literal owns its closing quote; a LIFETIME has none, so
                // consuming one that is not there would swallow the next string.
                if c.get(i + 1) == Some(&'\\') {
                    i += 3;
                    while i < c.len() && c[i] != '\'' {
                        i += 1;
                    }
                    i += 1;
                } else if c.get(i + 2) == Some(&'\'') {
                    i += 3;
                } else {
                    i += 1;
                }
            }
            '"' => {
                let mut j = i + 1;
                let mut lit = String::new();
                while j < c.len() && c[j] != '"' {
                    if c[j] == '\\' {
                        j += 2;
                        continue;
                    }
                    lit.push(c[j]);
                    j += 1;
                }
                out.push(lit);
                i = j + 1;
            }
            _ => i += 1,
        }
    }
    out
}

/// The string literals in `src` that render a clobber refusal's detail,
/// recognised by the PORT's remedy marker — interpolated by name, or written as
/// the marker's own bytes. Recognising renderers by a port-owned anchor is what
/// makes this a range rather than a list of the sites that exist today.
///
/// Two shapes are dropped so the scan does not count references to the marker as
/// renderings of a detail: the interpolation name is taken with `stringify!`
/// rather than typed, so this filter line does not match when the scan walks its
/// own file; and a literal that is the anchor by itself is what an assertion
/// checking for the tail spells, so it carries no detail to inspect.
fn clobber_detail_literals(src: &str) -> Vec<String> {
    let name = stringify!(REMEDY_MARKER);
    string_literals(src)
        .into_iter()
        .filter(|lit| {
            let anchored = lit.contains(name) || lit.contains(REMEDY_MARKER);
            let bare = lit.trim() == name || lit.trim() == REMEDY_MARKER;
            anchored && !bare
        })
        .collect()
}

/// The first window-bound label `lit` spells out by hand, if it spells one.
fn hand_written_bound(lit: &str) -> Option<WindowBound> {
    WindowBound::ALL
        .into_iter()
        .find(|bound| lit.contains(&bound.to_string()))
}

fn rust_sources(root: &std::path::Path, into: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(root).expect("readable source directory") {
        let path = entry.expect("readable directory entry").path();
        if path.is_dir() {
            rust_sources(&path, into);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            into.push(path);
        }
    }
}

/// A clobber detail's bound label reaches the adapter's text through
/// [`WindowBound`], so the port holds the one spelling rather than each renderer
/// agreeing with it by hand.
///
/// This is a fact about the SOURCE TREE, which is why it is read from source. The
/// shared contract case cannot supply it: that case builds its needle from
/// [`WindowBound`] too, so an adapter hand-writing the identical bytes renders a
/// byte-identical detail and PASSES there — it catches a hand-DIFFERING spelling
/// only.
///
/// WHAT IT SEES: string literals under the adapter's `src` that carry the port's
/// remedy marker, in files reached by walking that directory — so a clobber
/// renderer added to a NEW file under it is covered.
///
/// WHAT IT DOES NOT SEE: the floor below closes only the case where EVERY
/// renderer goes unrecognised. ONE renderer going unrecognised while a sibling
/// keeps the count above zero leaves the floor satisfied and that renderer
/// unexamined. Beyond that: other crates; refusals of a DIFFERENT family, which
/// carry no remedy marker — the surviving hand-written bound labels on the
/// working-band apply refusal and the concurrent-write refusals sit outside this
/// range and are owed their own work; and four label shapes that evade
/// recognition — a label assembled from pieces or reached through a second
/// constant, a label split across a line continuation (which reconstructs here
/// with the indentation the compiler strips, and both adapter renderers are
/// already shaped like that), an escape-encoded label, and a label handed to
/// `format!` as a SEPARATE POSITIONAL ARGUMENT, which carries no marker and is
/// filtered out before the bound check — the most reachable of the four, since
/// `reject_working_frontier` already writes its bound that way. It is also
/// OVER-red by design: a format argument NAMED for a bound column reddens it,
/// which costs a false failure rather than a false pass.
///
/// RESIDUAL: the marker is a convention a renderer adopts, so a future clobber
/// renderer that omits it stays outside this range.
#[test]
fn clobber_details_take_their_bound_label_from_the_port() {
    let crate_root = std::path::Path::new(hylla_config::source_root::test_package_dir_str());
    let adapter = crate_root
        .parent()
        .expect("the crates directory")
        .join("hylla-storage-sqlite")
        .join("src");

    let mut sources = Vec::new();
    rust_sources(&adapter, &mut sources);
    let mut details = 0usize;
    for path in &sources {
        let src = std::fs::read_to_string(path).expect("readable source");
        for lit in clobber_detail_literals(&src) {
            details += 1;
            assert!(
                hand_written_bound(&lit).is_none(),
                "{} renders a clobber detail spelling a bound column by hand; \
                 render it through the port's WindowBound instead: {lit}",
                path.display()
            );
        }
    }
    assert!(
        details > 0,
        "the adapter scan read {} files and matched {details} clobber details — \
         a zero here means its renderers went unrecognised, so the assertion \
         above said nothing about the adapter",
        sources.len()
    );
}

/// One fixture line rendering a clobber detail: the marker reaches the fixture
/// at RUNTIME, so the scan above does not read this control as evidence that it
/// recognised a renderer.
fn fixture_detail_line(name: &str, body: &str) -> String {
    format!("let s = \"x {{{name}}} {body}\";\n")
}

/// The positive control on the scan above: the real tree is clean, so that test
/// passes identically if the recogniser stops recognising. This one makes it
/// FIRE, and separates a rendered label from one QUOTED inside a comment, which
/// is the live hazard — a doc comment showing an example detail.
#[test]
fn the_clobber_detail_scan_fires_on_a_rendered_label_and_not_on_a_comment() {
    let label = WindowBound::Start.to_string();
    let name = stringify!(REMEDY_MARKER);

    let quoted_in_comment = format!(
        "// {}{}",
        fixture_detail_line(name, &format!("({label} 7)")),
        fixture_detail_line(name, "y")
    );
    let seen = clobber_detail_literals(&quoted_in_comment);
    assert_eq!(
        seen.len(),
        1,
        "a detail quoted inside a comment must not read as a rendered one"
    );
    assert_eq!(hand_written_bound(&seen[0]), None);

    let rendered = fixture_detail_line(name, &format!("({label} 7)"));
    let seen = clobber_detail_literals(&rendered);
    assert_eq!(seen.len(), 1);
    assert_eq!(hand_written_bound(&seen[0]), Some(WindowBound::Start));

    // The marker's own bytes are the filter's second arm; the name arm above is
    // the shape the real renderers use.
    let marker = REMEDY_MARKER;
    let by_bytes = format!("let s = \"x {marker} ({label} 7)\";\n");
    assert_eq!(
        hand_written_bound(&clobber_detail_literals(&by_bytes)[0]),
        Some(WindowBound::Start)
    );
}

/// A block comment holding a quoted detail is skipped. Deleting the lexer's
/// block-comment arm hands that detail to the scan as rendered text.
#[test]
fn the_clobber_detail_scan_skips_a_detail_quoted_in_a_block_comment() {
    let label = WindowBound::Start.to_string();
    let name = stringify!(REMEDY_MARKER);

    let src = format!(
        "/* {} */\n{}",
        fixture_detail_line(name, &format!("({label} 7)")),
        fixture_detail_line(name, "y")
    );
    let seen = clobber_detail_literals(&src);
    assert_eq!(
        seen.len(),
        1,
        "a detail quoted inside a block comment must not read as a rendered one"
    );
    assert_eq!(hand_written_bound(&seen[0]), None);
}

/// A raw string carrying an unpaired quote is consumed whole. Deleting the
/// lexer's raw-string arm desynchronises it on that quote, and the detail on the
/// following line goes unread.
#[test]
fn the_clobber_detail_scan_consumes_a_raw_string_before_the_next_detail() {
    let label = WindowBound::Start.to_string();
    let name = stringify!(REMEDY_MARKER);

    let src = format!(
        "let r = r#\"quote \" inside\"#;\n{}",
        fixture_detail_line(name, &format!("({label} 7)"))
    );
    let seen = clobber_detail_literals(&src);
    assert_eq!(
        seen.len(),
        1,
        "the raw string must be consumed whole so the detail after it is read"
    );
    assert_eq!(hand_written_bound(&seen[0]), Some(WindowBound::Start));
}

/// A char literal holding a quote is consumed whole. Deleting the lexer's char
/// arm desynchronises it on that quote, and the detail on the following line
/// goes unread.
#[test]
fn the_clobber_detail_scan_consumes_a_quote_char_literal_before_the_next_detail() {
    let label = WindowBound::Start.to_string();
    let name = stringify!(REMEDY_MARKER);

    let src = format!(
        "let c = '\"';\n{}",
        fixture_detail_line(name, &format!("({label} 7)"))
    );
    let seen = clobber_detail_literals(&src);
    assert_eq!(
        seen.len(),
        1,
        "the char literal must be consumed whole so the detail after it is read"
    );
    assert_eq!(hand_written_bound(&seen[0]), Some(WindowBound::Start));
}

/// An escaped quote inside a string ends no literal. Losing the string arm's
/// escape branch closes the literal on that quote and reopens on its real
/// terminator, so every quote after it pairs off by one and the next detail is
/// swallowed as ordinary text rather than read.
#[test]
fn the_clobber_detail_scan_reads_past_an_escaped_quote_to_the_next_detail() {
    let label = WindowBound::Start.to_string();
    let name = stringify!(REMEDY_MARKER);

    let src = format!(
        "{}{}",
        fixture_detail_line(name, "quote \\\" here"),
        fixture_detail_line(name, &format!("({label} 7)"))
    );
    let seen = clobber_detail_literals(&src);
    assert_eq!(
        seen.len(),
        2,
        "the escaped quote must not terminate its literal, so BOTH details are read"
    );
    assert_eq!(hand_written_bound(&seen[0]), None);
    assert_eq!(hand_written_bound(&seen[1]), Some(WindowBound::Start));
}

/// A char literal spelling an ESCAPED double quote is consumed whole. That shape
/// never reaches the string arm, so only the char arm's own escape branch spares
/// it: without that branch the three-character test misses, the scan steps onto
/// the double quote and opens a string there, and the detail after it goes
/// unread.
#[test]
fn the_clobber_detail_scan_consumes_an_escaped_quote_char_literal_before_the_next_detail() {
    let label = WindowBound::Start.to_string();
    let name = stringify!(REMEDY_MARKER);

    let src = format!(
        "let c = '\\\"';\n{}",
        fixture_detail_line(name, &format!("({label} 7)"))
    );
    let seen = clobber_detail_literals(&src);
    assert_eq!(
        seen.len(),
        1,
        "the escaped-quote char literal must be consumed whole so the detail after it is read"
    );
    assert_eq!(hand_written_bound(&seen[0]), Some(WindowBound::Start));
}
