//! GUARD over the embedding-retirement wiring: a committed node window that
//! closes without retiring its embedding leaves the vector answering at HEAD,
//! and the retirement runs only where it is CALLED. `src` holds 20 production
//! `tx.commit()` sites (25 counting the five inside `#[cfg(test)]` items) and
//! no committed-write funnel, so a writer added tomorrow can leak again. This
//! walks the crate's own `src` at run time — directory walk, no file list, no
//! allowlist — and, for every function that OWNS a transaction (opens one and
//! commits it), requires the shared sweep whenever an admitted committed close
//! is reachable from it.
//!
//! THIS IS A GUARD, NOT AN ORACLE OVER WRITERS. It admits exactly the forms
//! below; a spelling outside them is a declared exclusion, listed by name, and
//! is an enhancement request rather than a refutation. Chasing one produces a
//! strictly narrower evasion next time and the series does not converge.
//!
//! ADMITTED CLOSE FORMS — a SINGLE Rust string literal, normal or raw, matched
//! case-insensitively with whitespace collapsed. Exactly two: an `UPDATE nodes`
//! whose `SET` list assigns `snapshot_end` to anything but `NULL`, AT ANY
//! POSITION in that list — `SET kind = ?1, snapshot_end = ?2` closes the same
//! window as `SET snapshot_end = ?1` — and a `DELETE FROM nodes`
//! followed by a separator, so `nodes_fts` never matches. THE LIST ENDS AT THE
//! TOP-LEVEL SPACE-DELIMITED `WHERE`, outside parentheses and outside
//! SINGLE-QUOTED text, so a `WHERE` belonging to a subquery or to a
//! single-quoted literal does not truncate it and a `snapshot_end` comparison in
//! the predicate still assigns nothing. SQLite's three other quoting styles, and
//! the unspaced `WHERE(`, are excluded by name below.
//! `snapshot_end = NULL` is a reopen, not a close — the BARE token at a token
//! boundary, so `snapshot_end = NULLIF(?1, ?2)` and a column merely beginning
//! `null` still close. That boundary set is end-of-value, space, comma and `)`,
//! so a trailing `;` falls outside it and `snapshot_end = NULL;` scores as a
//! close — an obligation added, never one hidden. A `DELETE FROM nodes` whose
//! own predicate restricts to rows off a committed `SCALE` boundary
//! (`snapshot_start % ... != 0`) purges GDD working residue: that band IS in the
//! literal, so it is not a committed close. THAT CARVE-OUT READS ONLY THE `%`
//! SPELLING. A residue delete written instead as a snapshot INTERVAL between
//! two `SCALE` boundaries — promotion's own purge of leftover open working rows
//! — carries no `%`, so it scores as a committed close. That direction is
//! deliberate: it can only ADD a sweep obligation to an owner that had none, so
//! it reddens a clean tree at worst and never excuses a real leak.
//! The `UPDATE ... SET ... snapshot_end`
//! form carries no such predicate at any `SET` position — its band rides in a
//! bound parameter and the working and committed writers share one literal — so
//! band for that form is decided at the OWNER, never at the text. The residue
//! carve-out therefore reaches `DELETE` only, and no `UPDATE` close can be
//! excused by it.
//!
//! HOW THE WORKING-BAND OWNER IS TOLD APART, STRUCTURALLY. Not by name and not
//! by file: an owner is working-band when a literal reachable from it moves a
//! row's `snapshot_start` AND makes at least one FURTHER assignment in the same
//! `SET` list — `UPDATE nodes SET snapshot_start = ..., <another column> = ...`.
//! THE TEST IS THE SECOND ASSIGNMENT, WHATEVER COLUMN IT NAMES; it is not
//! restricted to payload columns, so a hypothetical `SET snapshot_start = ?1,
//! snapshot_end = ?2` — a pure WINDOW rewrite — would exempt its owner too. The
//! motivating case is payload: a working row holds no per-edit history, so an
//! edit overwrites the payload of the row it advances. `snapshot_start` MOVING
//! ALONE is NOT the property and must not be read as one — promotion re-stamps
//! open working rows forward to committed(N+1) with exactly that single-column
//! form, so a start-only test exempts a committed owner and voids its sweep
//! obligation.
//!
//! WHAT THE PROPERTY DOES NOT COVER: it is a property of the SQL SHAPE, not of
//! the band, and the band still rides in a bound parameter. A committed writer
//! that ever makes a second assignment beside `snapshot_start` in one statement
//! would be exempted wrongly; a working writer that split its edit into two
//! statements would be enforced wrongly. Neither shape exists here, and the
//! guard is deliberately not extended to decide the band itself — that is the
//! chokepoint below.
//!
//! A closer that writes `node_embeddings` window state in its OWN literal set
//! has already accounted for the rows the sweep would touch, and a second
//! authority over them would race. Scoped to the closer itself, never to the
//! owner's whole reach, so an accounting done elsewhere in the transaction
//! cannot excuse an unaccounted closer.
//!
//! REACHABILITY is by direct call NAME within this crate, bounded at
//! [`REACH_DEPTH`] hops from the owner. The bound is exact: a closer moved one
//! hop past it evades, one hop inside it is caught. NAME resolution is a
//! DECLARED WIDENING, and it is TWO-SIDED. Two functions sharing a name are one
//! reach edge, and a call is recorded as the identifier standing before `(` —
//! so `tx.execute(` would link EVERY transaction owner to any crate function
//! named `execute`. The widened reach feeds both arms: a homonym carrying the
//! sweep EXCUSES an owner that never calls it, and a homonym carrying an
//! admitted close makes an owner answer for a window it never moves, because
//! closers are computed over the same widened set. So it can make the guard
//! more permissive AND it can redden a clean tree; neither direction is ruled
//! out. No crate function is named `execute` today, so that particular edge is
//! latent rather than live.
//!
//! SWEPT IS REACH-BASED, ANOTHER DECLARED LIMIT. Order is checked only when the
//! sweep sits in the owner's OWN body (before the commit); reached through a
//! callee, a sweep on any branch, in any scope, satisfies the arm without
//! proving it runs on the path that reaches the close. Tightening it to the
//! shared call chain wants a real CFG, which this recogniser is not.
//!
//! A NAMED STRING CONST IS READ AS ITS LITERALS. A `const NAME: &str` defined
//! at module level in this crate's `src`, outside `#[cfg(test)]`, and named in
//! a function body counts as written in that body: its one literal, or each
//! string-literal piece of its `concat!` on its own, never joined. A
//! `const NAME: PerLayout` made by `per_layout!(|w| body)` counts the same way,
//! read as its `body`; a body names it as `NAME.get(layout)`. `module::NAME`
//! takes the const of the file `module.rs` (or `module/mod.rs`) only. A bare
//! `NAME` takes the const of its own file; when that file defines none it takes
//! the ONE const of that name in the crate. WHEN TWO OR MORE FILES DEFINE THE
//! NAME, THE BARE USE IS AMBIGUOUS: it takes none of them and the guard FAILS,
//! naming the function and the candidates, until the use is written
//! `module::NAME`. Taking every candidate would hand a closer the embedding
//! statement of another module and excuse it. THE NAME COUNTS WHEREVER IT STANDS IN THE
//! BODY, run or not, exactly as a literal written there does: a const named in
//! an unused expression still adds its text to that body.
//! Excluded by name: a `static`; a const
//! reached through a `use ... as` rename, or through `self::`, `super::` or
//! `crate::` standing directly before it; a const defined in another crate, in
//! an inline `mod` block or in an `impl`; a const whose text is built by a
//! function, by a non-`concat!` macro or from another const; and two files with
//! one stem in different directories, which are one module here.
//!
//! DECLARED EXCLUSIONS — the first seven were BUILT against this guard and
//! observed to pass it, not guessed. The same unswept committed closer evades
//! when its SQL comes from `format!`, from `String::push_str`, from `+`
//! concatenation, from a macro expansion (`concat!`), from a `&str` assembled
//! at run time, from `execute_batch` over a runtime string, or from a function
//! further than [`REACH_DEPTH`] hops from the commit.
//!
//! TWO MORE ARE LITERAL SPELLINGS, both zero-instance here. [`normalise`]
//! COLLAPSES runs of whitespace but cannot INSERT any, so spacing around `=` is
//! significant: `UPDATE nodes SET snapshot_end=?1` is not an admitted close, and
//! `SET snapshot_start=?1, kind=?2` is not the exempting shape. DECLARED, NOT
//! NORMALISED — padding `=` would have to leave `!=`, `>=` and `<=` intact, and
//! the residue carve-out reads `!= 0`, so the fix that buys this one spelling
//! risks the carve-outs the guard actually depends on. Second: a reopen written
//! with a BOUND parameter, `UPDATE node_embeddings SET snapshot_end = ?1` with
//! `NULL` bound, reads as accounting for embedding windows and excuses its
//! closer; only the literal `NULL` is visible to a text recogniser.
//!
//! FOUR MORE ARE SPELLINGS OUTSIDE THE PREFIXES, all zero-instance here. The
//! close prefix is exactly `UPDATE nodes SET`, so `UPDATE main.nodes SET`,
//! `UPDATE nodes AS n SET` and `UPDATE OR REPLACE nodes SET` are outside it and
//! their closes are invisible. And [`normalise`] collapses REAL whitespace
//! only: an escaped `\n` inside a NORMAL string literal is two source
//! characters, not a space, so a close written across one does not match. Named
//! rather than parsed — each widening buys one spelling, and an alias or
//! qualified-name parser is a SQL front end this recogniser is not.
//!
//! THREE MORE ARE THE QUOTING STYLES THE CUT DOES NOT TRACK, all zero-instance
//! here. [`set_list`] toggles on the SINGLE quote only, while SQLite also
//! accepts double-quoted, square-bracket and backtick identifiers, and reads a
//! double-quoted identifier as text when no column matches. A `where` inside any
//! of the three cuts the `SET` list early, so `SET "a where b" = ?1, snapshot_end
//! = ?2` reads as assigning one column and its close is invisible — the silent
//! direction. Named rather than tracked: a column name carrying the token
//! `where` is not a shape this crate writes, and three further quote states buy
//! exactly that one spelling.
//!
//! THREE MORE ARE `SET`-LIST SHAPES. A `where` at index 0 of the list is
//! UNREACHABLE rather than merely absent — [`normalise`] collapses the run to
//! ONE space and the prefix strip consumes exactly that one, so the LEADING
//! space the cut requires cannot survive at index 0 — and it is declared to
//! close the question, not to excuse a miss. Second, the cut's needle carries
//! BOTH spaces, so an unspaced `WHERE(` at depth 0 never cuts and the whole
//! predicate reads as `SET` list; elements are only ADDED there, never dropped,
//! so a close standing before it is still found and the miss can only redden.
//! And row-value assignment, `SET (kind, snapshot_end) = (?1, ?2)`, is valid
//! SQLite the comma split cannot read: no element begins `snapshot_end =`, so
//! that close is invisible too. Zero instances of any of the three here.
//!
//! THE REQUIRED-OWNER KEY BELOW IS (FILE BASENAME, FN NAME), AND THE PAIR IS
//! NOT UNIQUE IN GENERAL. It holds in this tree because `src` is flat and each
//! required owner's name occurs once in its file. A SECOND function of that
//! name in the SAME file — a nested helper, a second impl block — or a
//! same-basename file in a future subdirectory satisfies the key while the real
//! owner sits exempted and unguarded. Declared rather than re-keyed: keying on
//! the line makes the assertion brittle to any edit above the owner and still
//! cannot tell the real owner from a decoy.
//!
//! TWO MORE ARE FIRST-COLUMN ANCHORS KEPT DELIBERATELY. Only the close
//! recogniser reads the whole `SET` list; the working-band exemption
//! ([`working_inplace_advance`]) still requires `snapshot_start` as the FIRST
//! assignment, and the embedding-accounting excuse
//! ([`accounts_for_embedding_windows`]) still requires `snapshot_end` first.
//! Both are exits from enforcement, so a spelling they miss is enforced rather
//! than excused: the miss can only ADD a sweep obligation. The close
//! recogniser is an ENTRANCE, where a miss is instead a silent hole, so it
//! alone reads the whole `SET` list. Zero instances of either evading spelling
//! exist in this `src`. Two further imprecisions sit on those same exits and run
//! the same way: [`working_inplace_advance`] cuts at the FIRST ` where ` rather
//! than the top-level one, so a truncated list can only lose the second
//! assignment and fail the exemption; and [`accounts_for_embedding_windows`]
//! tests `null` with no token boundary, so `snapshot_end = NULLIF(?1, ?2)` reads
//! as a reopen and excuses nothing.
//!
//! THREE MORE ARE OWNER SPELLINGS THE PREDICATE CANNOT SEE. An owner is found
//! by the literal `transaction_with_behavior` or `begin_checked_write` (the
//! crate's format-checked opener, which wraps it) plus `.commit()` in one body,
//! so all three are invisible: a writer opening its transaction with the driver's
//! other constructor, `Connection::transaction()`; a writer issuing `BEGIN` and
//! `COMMIT` as raw SQL; and a SPLIT owner, one function taking the transaction
//! by value and committing it while another opened it. Each has zero instances
//! in this `src` today. Named, not chased — widening the recogniser to reach
//! them buys the next spelling, not closure.
//!
//! Writers outside this crate's `src` are outside the walk entirely.
//!
//! ESCALATED, NOT BUILT: the total form of this property is a committed-write
//! chokepoint — one crate-private funnel that sweeps then commits — which would
//! make an unswept committed writer unconstructible and retire this guard. That
//! is a 20-site refactor and is recorded for the orchestrator, not attempted
//! here.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

/// Call-graph reachability bound.
const REACH_DEPTH: usize = 4;

fn src_root() -> PathBuf {
    Path::new(hylla_test_support::test_package_dir_str()).join("src")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read src dir") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Source with comments and literal bodies blanked to spaces (offsets
/// preserved), plus the byte span of every string-literal body. Blanking is
/// what makes brace matching and identifier scanning safe against SQL text.
struct Masked {
    code: Vec<u8>,
    literals: Vec<(usize, usize)>,
}

fn mask(src: &str) -> Masked {
    let s = src.as_bytes();
    let n = s.len();
    let mut code = s.to_vec();
    let mut literals = Vec::new();
    let mut i = 0usize;
    let blank = |code: &mut Vec<u8>, from: usize, to: usize| {
        for b in &mut code[from..to] {
            *b = b' ';
        }
    };
    while i < n {
        let b = s[i];
        if b == b'/' && i + 1 < n && s[i + 1] == b'/' {
            let mut j = i;
            while j < n && s[j] != b'\n' {
                j += 1;
            }
            blank(&mut code, i, j);
            i = j;
        } else if b == b'/' && i + 1 < n && s[i + 1] == b'*' {
            let mut depth = 1usize;
            let mut j = i + 2;
            while j < n && depth > 0 {
                if j + 1 < n && s[j] == b'/' && s[j + 1] == b'*' {
                    depth += 1;
                    j += 2;
                } else if j + 1 < n && s[j] == b'*' && s[j + 1] == b'/' {
                    depth -= 1;
                    j += 2;
                } else {
                    j += 1;
                }
            }
            blank(&mut code, i, j);
            i = j;
        } else if (b == b'r' || b == b'b')
            && (i == 0 || !ident_byte(s[i - 1]))
            && raw_or_byte_string_start(s, i).is_some()
        {
            let (body_start, hashes) = raw_or_byte_string_start(s, i).expect("checked above");
            let (body_end, end) = raw_string_end(s, body_start, hashes);
            literals.push((body_start, body_end));
            blank(&mut code, i, end);
            i = end;
        } else if b == b'"' {
            let (body_end, end) = plain_string_end(s, i + 1);
            literals.push((i + 1, body_end));
            blank(&mut code, i, end);
            i = end;
        } else if b == b'\'' {
            // Lifetime vs char literal: only a char literal closes on a quote
            // within a couple of bytes, and only a char literal escapes.
            if i + 1 < n && s[i + 1] == b'\\' {
                let mut j = i + 2;
                while j < n && s[j] != b'\'' {
                    j += 1;
                }
                j = (j + 1).min(n);
                blank(&mut code, i, j);
                i = j;
            } else if i + 2 < n && s[i + 2] == b'\'' {
                blank(&mut code, i, i + 3);
                i += 3;
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    Masked { code, literals }
}

/// `Some((body_start, hash_count))` when `i` begins a raw or byte string.
fn raw_or_byte_string_start(s: &[u8], i: usize) -> Option<(usize, usize)> {
    let n = s.len();
    let mut j = i;
    if s[j] == b'b' {
        j += 1;
        if j < n && s[j] == b'"' {
            return Some((j + 1, usize::MAX));
        }
        if j >= n || s[j] != b'r' {
            return None;
        }
    }
    if s[j] != b'r' {
        return None;
    }
    j += 1;
    let mut hashes = 0usize;
    while j < n && s[j] == b'#' {
        hashes += 1;
        j += 1;
    }
    if j < n && s[j] == b'"' {
        Some((j + 1, hashes))
    } else {
        None
    }
}

/// `(body_end, after_literal)` for a raw string; `usize::MAX` hashes means the
/// caller matched a plain byte string and wants ordinary escape handling.
fn raw_string_end(s: &[u8], body_start: usize, hashes: usize) -> (usize, usize) {
    if hashes == usize::MAX {
        return plain_string_end(s, body_start);
    }
    let n = s.len();
    let mut j = body_start;
    while j < n {
        if s[j] == b'"'
            && s[j + 1..]
                .iter()
                .take(hashes)
                .filter(|c| **c == b'#')
                .count()
                == hashes
        {
            return (j, j + 1 + hashes);
        }
        j += 1;
    }
    (n, n)
}

/// `(body_end, after_literal)` for an escape-aware string starting at `from`.
fn plain_string_end(s: &[u8], from: usize) -> (usize, usize) {
    let n = s.len();
    let mut j = from;
    while j < n {
        match s[j] {
            b'\\' => j += 2,
            b'"' => return (j, j + 1),
            _ => j += 1,
        }
    }
    (n, n)
}

/// Blanks every `#[cfg(test)]` item so the walk sees production bytes only.
fn strip_cfg_test(code: &mut [u8]) {
    let needle = b"#[cfg(test)]";
    let mut i = 0usize;
    while i + needle.len() <= code.len() {
        if &code[i..i + needle.len()] != needle {
            i += 1;
            continue;
        }
        let mut j = i + needle.len();
        while j < code.len() && code[j] != b'{' && code[j] != b';' {
            j += 1;
        }
        let end = if j < code.len() && code[j] == b'{' {
            brace_end(code, j)
        } else {
            (j + 1).min(code.len())
        };
        for b in &mut code[i..end] {
            *b = b' ';
        }
        i = end;
    }
}

/// Index one past the `}` matching the `{` at `open`.
fn brace_end(code: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    let mut j = open;
    while j < code.len() {
        match code[j] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return j + 1;
                }
            }
            _ => {}
        }
        j += 1;
    }
    code.len()
}

struct Fun {
    file: String,
    /// The module its file defines ([`module_of`]).
    module: String,
    name: String,
    line: usize,
    /// The body's own literals; [`attribute_consts`] adds those of the string
    /// consts the body names.
    literals: Vec<String>,
    /// Every identifier in the body with the path segment standing before it,
    /// if any: the candidates for a use of a string const.
    names: BTreeSet<(Option<String>, String)>,
    calls: BTreeSet<String>,
    opens_tx: bool,
    commit_at: Option<usize>,
    sweep_at: Option<usize>,
}

fn line_of(src: &str, offset: usize) -> usize {
    src.as_bytes()[..offset]
        .iter()
        .filter(|b| **b == b'\n')
        .count()
        + 1
}

/// Whitespace-collapsed, lowercased literal body.
fn normalise(lit: &str) -> String {
    lit.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn find_at(code: &[u8], needle: &[u8], from: usize, to: usize) -> Option<usize> {
    if to < from || needle.len() > to - from {
        return None;
    }
    (from..=to - needle.len()).find(|&k| &code[k..k + needle.len()] == needle)
}

/// A module-level `const NAME: &str` with the literals of its initialiser, each
/// normalised as a function body's own literals are.
struct StrConst {
    module: String,
    name: String,
    literals: Vec<String>,
}

/// The module a file defines: its stem, or its directory's name for `mod.rs`.
fn module_of(path: &Path) -> String {
    let stem = path.file_stem().expect("file stem");
    let module = if stem == "mod" {
        path.parent().and_then(Path::file_name).unwrap_or(stem)
    } else {
        stem
    };
    module.to_string_lossy().into_owned()
}

/// The path segment standing before the `::` that leads to the identifier at
/// `at`; `None` for a bare identifier. A segment that is not an identifier
/// (`<T as Trait>::NAME`) reads as empty and names no module.
fn path_qualifier(code: &[u8], at: usize) -> Option<String> {
    let mut j = at;
    while j > 0 && code[j - 1].is_ascii_whitespace() {
        j -= 1;
    }
    if j < 2 || &code[j - 2..j] != b"::" {
        return None;
    }
    j -= 2;
    while j > 0 && code[j - 1].is_ascii_whitespace() {
        j -= 1;
    }
    let end = j;
    while j > 0 && ident_byte(code[j - 1]) {
        j -= 1;
    }
    Some(String::from_utf8_lossy(&code[j..end]).into_owned())
}

/// The string const whose `const` keyword starts at `at`, and the index one
/// past its `;`.
///
/// The type is `&str` or `&'static str`. The initialiser is one string literal
/// or a `concat!`, whose string-literal pieces are each taken on their own —
/// what a function body holding the same `concat!` yields. A `PerLayout` const
/// made by `per_layout!(|w| body)` is read as its `body`, under the same rule.
/// A const of another type, and one initialised by a call, another macro or
/// another const, is `None`. `static` is another keyword and never reaches here.
fn str_const_at(module: &str, src: &str, masked: &Masked, at: usize) -> Option<(StrConst, usize)> {
    let code = &masked.code;
    let n = code.len();
    let keyword = b"const";
    if !code[at..].starts_with(keyword) || (at > 0 && ident_byte(code[at - 1])) {
        return None;
    }
    let mut j = at + keyword.len();
    if j >= n || !code[j].is_ascii_whitespace() {
        return None;
    }
    while j < n && code[j].is_ascii_whitespace() {
        j += 1;
    }
    let name_start = j;
    while j < n && ident_byte(code[j]) {
        j += 1;
    }
    let name_end = j;
    while j < n && code[j].is_ascii_whitespace() {
        j += 1;
    }
    if name_start == name_end || j >= n || code[j] != b':' {
        return None;
    }
    let type_start = j + 1;
    while j < n && !matches!(code[j], b'=' | b';' | b'{' | b'}') {
        j += 1;
    }
    if j >= n || code[j] != b'=' {
        return None;
    }
    let ty: Vec<u8> = code[type_start..j]
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let per_layout = ty == b"PerLayout";
    if ty != b"&str" && ty != b"&'staticstr" && !per_layout {
        return None;
    }
    let init_start = j + 1;
    while j < n && code[j] != b';' {
        j += 1;
    }
    // Literals are blanked in `code`, so a lone literal leaves nothing behind.
    let init = code[init_start..j].trim_ascii();
    let init = if per_layout {
        per_layout_body(init)?
    } else {
        init
    };
    let literals: Vec<String> = masked
        .literals
        .iter()
        .filter(|(s, e)| *s >= init_start && *e <= j)
        .map(|(s, e)| normalise(&src[*s..*e]))
        .collect();
    let single = init.is_empty() && literals.len() == 1;
    let concat = init
        .strip_prefix(b"concat")
        .and_then(|rest| rest.trim_ascii_start().strip_prefix(b"!"))
        .is_some_and(|rest| rest.trim_ascii_start().starts_with(b"("));
    if !single && !concat {
        return None;
    }
    let found = StrConst {
        module: module.to_owned(),
        name: String::from_utf8_lossy(&code[name_start..name_end]).into_owned(),
        literals,
    };
    Some((found, (j + 1).min(n)))
}

/// The `body` of a `per_layout!(|w| body)` initialiser, its literals blanked,
/// or `None` for any other initialiser.
fn per_layout_body(init: &[u8]) -> Option<&[u8]> {
    let rest = init.strip_prefix(b"per_layout")?.trim_ascii_start();
    let rest = rest.strip_prefix(b"!")?.trim_ascii_start();
    let rest = rest.strip_prefix(b"(")?.trim_ascii_start();
    let rest = rest.strip_prefix(b"|")?;
    let bar = rest.iter().position(|&b| b == b'|')?;
    let name = rest[..bar].trim_ascii();
    if name.is_empty() || !name.iter().all(|&b| ident_byte(b)) {
        return None;
    }
    Some(
        rest[bar + 1..]
            .trim_ascii()
            .strip_suffix(b")")?
            .trim_ascii(),
    )
}

/// Every string const at brace depth 0 of one file. `masked.code` already has
/// its `#[cfg(test)]` items blanked, and a const inside a function body sits at
/// depth 1 or deeper: that body holds its literal already.
fn str_consts(module: &str, src: &str, masked: &Masked) -> Vec<StrConst> {
    let code = &masked.code;
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < code.len() {
        let found = if depth == 0 {
            str_const_at(module, src, masked, i)
        } else {
            None
        };
        if let Some((found, end)) = found {
            out.push(found);
            i = end;
            continue;
        }
        match code[i] {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    out
}

/// Adds to every function the literals of the string consts its body names, so
/// the predicates below read them as written in that body.
///
/// `module::NAME` takes the const of that module only. A bare `NAME` takes the
/// const of the function's own module, or the one const of that name when its
/// module defines none.
///
/// Returns the AMBIGUOUS uses, one line each: a bare name its own module does
/// not define and two or more other modules do. Such a use takes no literal,
/// so the caller must fail on a non-empty list.
fn attribute_consts(funs: &mut [Fun], consts: &[StrConst]) -> Vec<String> {
    let mut by_name: BTreeMap<&str, Vec<&StrConst>> = BTreeMap::new();
    for found in consts {
        by_name.entry(found.name.as_str()).or_default().push(found);
    }
    let mut ambiguous = Vec::new();
    for fun in funs {
        for (qualifier, name) in &fun.names {
            let Some(named) = by_name.get(name.as_str()) else {
                continue;
            };
            let home = qualifier.as_deref().unwrap_or(&fun.module);
            let at_home = named.iter().any(|c| c.module == home);
            let elsewhere = qualifier.is_none() && !at_home;
            if elsewhere && named.len() > 1 {
                let modules: Vec<&str> = named.iter().map(|c| c.module.as_str()).collect();
                ambiguous.push(format!(
                    "{} {}: bare `{name}` could be the const of {modules:?}",
                    fun.file, fun.name
                ));
                continue;
            }
            for found in named {
                if found.module == home || elsewhere {
                    fun.literals.extend(found.literals.iter().cloned());
                }
            }
        }
    }
    ambiguous
}

/// Every function of the given sources, each holding its own literals and those
/// of the string consts it names, and the ambiguous uses [`attribute_consts`]
/// found.
fn parse_sources<'a>(
    files: impl IntoIterator<Item = (&'a Path, &'a str)>,
) -> (Vec<Fun>, Vec<String>) {
    let mut funs = Vec::new();
    let mut consts = Vec::new();
    for (path, src) in files {
        let (file_funs, file_consts) = parse_source(path, src);
        funs.extend(file_funs);
        consts.extend(file_consts);
    }
    let ambiguous = attribute_consts(&mut funs, &consts);
    (funs, ambiguous)
}

fn parse_source(path: &Path, src: &str) -> (Vec<Fun>, Vec<StrConst>) {
    let mut masked = mask(src);
    strip_cfg_test(&mut masked.code);
    let code = &masked.code;
    let n = code.len();
    let file = path
        .file_name()
        .expect("file name")
        .to_string_lossy()
        .into_owned();
    let module = module_of(path);
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 2 < n {
        if !(code[i] == b'f'
            && code[i + 1] == b'n'
            && (i == 0 || !ident_byte(code[i - 1]))
            && !ident_byte(code[i + 2]))
        {
            i += 1;
            continue;
        }
        let mut j = i + 2;
        while j < n && code[j].is_ascii_whitespace() {
            j += 1;
        }
        let name_start = j;
        while j < n && ident_byte(code[j]) {
            j += 1;
        }
        if name_start == j {
            i += 2;
            continue;
        }
        let name = String::from_utf8_lossy(&code[name_start..j]).into_owned();
        // Body starts at the first brace after the signature; a `;` first means
        // a bodiless declaration.
        let mut k = j;
        while k < n && code[k] != b'{' && code[k] != b';' {
            k += 1;
        }
        if k >= n || code[k] == b';' {
            i = j;
            continue;
        }
        let end = brace_end(code, k);
        let literals: Vec<String> = masked
            .literals
            .iter()
            .filter(|(s, e)| *s >= k && *e <= end)
            .map(|(s, e)| normalise(&src[*s..*e]))
            .collect();
        let mut calls = BTreeSet::new();
        let mut names = BTreeSet::new();
        // Where the last `const` keyword ended. The identifier right after it
        // is a const DEFINED in this body, not a use of one.
        let mut const_end: Option<usize> = None;
        let mut p = k;
        while p < end {
            if ident_byte(code[p]) && (p == 0 || !ident_byte(code[p - 1])) {
                let mut q = p;
                while q < end && ident_byte(code[q]) {
                    q += 1;
                }
                let mut r = q;
                while r < end && code[r].is_ascii_whitespace() {
                    r += 1;
                }
                let word = String::from_utf8_lossy(&code[p..q]).into_owned();
                if r < end && code[r] == b'(' {
                    calls.insert(word.clone());
                }
                let defined_here =
                    const_end.is_some_and(|e| code[e..p].iter().all(u8::is_ascii_whitespace));
                const_end = (word == "const").then_some(q);
                if !defined_here {
                    names.insert((path_qualifier(code, p), word));
                }
                p = q;
            } else {
                p += 1;
            }
        }
        out.push(Fun {
            file: file.clone(),
            module: module.clone(),
            name,
            line: line_of(src, i),
            literals,
            names,
            calls,
            opens_tx: find_at(code, b"transaction_with_behavior", k, end).is_some()
                || find_at(code, b"begin_checked_write", k, end).is_some()
                || find_at(code, b"begin_lean_write", k, end).is_some(),
            commit_at: find_at(code, b".commit()", k, end),
            sweep_at: find_at(code, b"sweep_orphan_embedding_windows", k, end),
        });
        i = k;
    }
    let consts = str_consts(&module, src, &masked);
    (out, consts)
}

/// The `SET` list, cut at the TOP-LEVEL `WHERE` — depth 0 outside parentheses
/// and outside single-quoted text.
///
/// Cutting at the FIRST `where` in the whole statement truncates the list at a
/// `where` belonging to a subquery or to a string literal, dropping every
/// assignment after it. A closer spelled `SET kind = (SELECT k FROM t WHERE
/// id = ?1), snapshot_end = ?2` then reads as assigning `kind` only and never
/// enters the walk, which is the silent direction: the guard stays green over
/// an unswept close. Cutting too LATE only lets predicate text read as an
/// assignment, which adds an obligation and reddens.
fn set_list(rest: &str) -> &str {
    let bytes = rest.as_bytes();
    let mut depth = 0usize;
    let mut quoted = false;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' => quoted = !quoted,
            b'(' if !quoted => depth += 1,
            b')' if !quoted => depth = depth.saturating_sub(1),
            b' ' if !quoted && depth == 0 && rest[i..].starts_with(" where ") => return &rest[..i],
            _ => {}
        }
        i += 1;
    }
    rest
}

/// A `snapshot_end` value that REOPENS the window: the bare token `null`, ending
/// at a boundary. A prefix test with no boundary refuses `nullif(?1, ?2)` and a
/// column named `null_end_col` as reopens, and a refused close is a silent hole.
///
/// The COMMA arm alone is unreachable: [`admitted_close`] splits on every comma
/// before calling here, so no value carries one. The other two are not merely
/// defensive — what arrives here is a post-split FRAGMENT of the `SET` list, not
/// a whole statement. A BALANCED nested paren, `SET kind = coalesce(?1,
/// snapshot_end = null) WHERE ...`, hands this the fragment `null)` and the `)`
/// arm decides; `SET snapshot_end = NULL RETURNING id`, having no `WHERE` to cut
/// at, hands it `null returning id` and the SPACE arm decides. No control
/// distinguishes the three, and this `src` holds neither shape.
fn reopens_window(value: &str) -> bool {
    value
        .strip_prefix("null")
        .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', ',', ')']))
}

/// A single literal that closes or removes a `nodes` window.
///
/// The `snapshot_end` assignment is read ANYWHERE in the `SET` list, not only
/// first: a closer spelled `SET kind = ?1, snapshot_end = ?2` moves the same
/// window as `SET snapshot_end = ?1`, and anchoring on the first column drops it
/// out of the walk entirely — the guard then stays green over a real unswept
/// close. The list ends at the top-level `WHERE` ([`set_list`]), so a
/// `snapshot_end` comparison in the predicate is not read as an assignment.
///
/// `snapshot_end = NULL` is a REOPEN, not a close, and only the BARE token is
/// ([`reopens_window`]). `nodes_fts` is a different table and never matches,
/// because `nodes` must be followed by a separator. The column name must END
/// where the prefix ends, or `snapshot_end_backup` would read as a close.
fn admitted_close(lit: &str) -> bool {
    if let Some(rest) = lit.strip_prefix("update nodes set ") {
        return set_list(rest).split(',').any(|assignment| {
            assignment
                .trim()
                .strip_prefix("snapshot_end =")
                .is_some_and(|value| !reopens_window(value.trim_start()))
        });
    }
    lit == "delete from nodes" || lit.starts_with("delete from nodes ")
}

/// A `DELETE` restricted to rows off a committed `SCALE` boundary purges GDD
/// working residue only; the band IS in that literal. The `UPDATE ... SET
/// snapshot_end` form carries no such predicate — its band rides in a bound
/// parameter — so it is never excluded here.
fn working_residue_purge(lit: &str) -> bool {
    lit.starts_with("delete from nodes") && lit.contains("snapshot_start %") && lit.contains("!= 0")
}

/// A direct write of `node_embeddings` window state. A closer carrying one of
/// these in its OWN literal set has already accounted for the embedding windows
/// of the node windows it moves, so the shared sweep would be a second, racing
/// authority over the same rows. Scoped to the closer itself, never to the
/// owner's reach: an accounting done by some other function in the transaction
/// says nothing about THIS closer.
///
/// `snapshot_end = NULL` is a REOPEN and accounts for nothing, mirroring the
/// [`admitted_close`] carve-out: a reopened embedding window is exactly what
/// the sweep still has to retire. Only the LITERAL `NULL` is visible — a reopen
/// binding `NULL` to a parameter is a declared exclusion.
///
/// The column name must END where the prefix ends, or `snapshot_end_backup` and
/// every other column sharing that prefix would read as accounting.
fn accounts_for_embedding_windows(lit: &str) -> bool {
    if let Some(rest) = lit.strip_prefix("update node_embeddings set snapshot_end") {
        if !rest.starts_with(' ') && !rest.starts_with('=') {
            return false;
        }
        return !rest.trim_start_matches([' ', '=']).starts_with("null");
    }
    lit.starts_with("delete from node_embeddings")
}

/// The working band's in-place row rewrite: one statement moving `snapshot_start`
/// AND making at least one further assignment in the same `SET` list, whatever
/// column that names. A working row holds no per-edit history, so its edit
/// rewrites the payload it advances; committed history is append-and-close and
/// never rewrites a payload in place.
///
/// The multi-column requirement is load-bearing, not incidental: promotion
/// re-stamps open working rows forward with a SINGLE-column `SET snapshot_start`,
/// so a start-only test classifies that committed owner as working-band and
/// silently drops its sweep obligation.
fn working_inplace_advance(lit: &str) -> bool {
    let Some(rest) = lit.strip_prefix("update nodes set snapshot_start =") else {
        return false;
    };
    // The SET list ends at WHERE; a further comma-separated assignment inside it
    // is the payload overwrite that only a working edit performs.
    let set_list = rest.split(" where ").next().unwrap_or(rest);
    set_list.split(',').skip(1).any(|a| a.contains('='))
}

/// A function whose literal set holds an admitted committed close and no
/// accounting for the embedding windows of the rows it moves.
fn is_closer(fun: &Fun) -> bool {
    let lits = &fun.literals;
    lits.iter()
        .any(|l| admitted_close(l) && !working_residue_purge(l))
        && !lits.iter().any(|l| accounts_for_embedding_windows(l))
}

fn reachable(funs: &[Fun], by_name: &BTreeMap<String, Vec<usize>>, root: usize) -> BTreeSet<usize> {
    let mut seen = BTreeSet::from([root]);
    let mut queue = VecDeque::from([(root, 0usize)]);
    while let Some((idx, depth)) = queue.pop_front() {
        if depth == REACH_DEPTH {
            continue;
        }
        for call in &funs[idx].calls {
            for &next in by_name.get(call).map(Vec::as_slice).unwrap_or_default() {
                if seen.insert(next) {
                    queue.push_back((next, depth + 1));
                }
            }
        }
    }
    seen
}

/// Positive control on the recogniser predicates. Each says NO on one real
/// production shape and YES on another, so a predicate stubbed to a constant —
/// which the walk above would report as a clean tree — fails here instead.
#[test]
fn carve_out_predicates_separate_the_shapes_they_exist_to_separate() {
    let promote_restamp = normalise(
        "UPDATE nodes SET snapshot_start = ?1
         WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
           AND snapshot_start > ?5 AND snapshot_start < ?6
           AND snapshot_end IS NULL",
    );
    let working_edit = normalise(
        "UPDATE nodes
            SET snapshot_start = ?1, kind = ?2, name = ?3, file_path = ?4,
                locator_json = ?5, content = ?6
         WHERE scope_kind = ?7 AND snapshot_end IS NULL",
    );
    assert!(
        !working_inplace_advance(&promote_restamp),
        "a single-column start re-stamp is a committed promotion, not a working edit"
    );
    assert!(working_inplace_advance(&working_edit));

    let reopen = normalise("UPDATE node_embeddings SET snapshot_end = NULL WHERE node_id = ?1");
    let close = normalise("UPDATE node_embeddings SET snapshot_end = ?1 WHERE node_id = ?2");
    assert!(
        !accounts_for_embedding_windows(&reopen),
        "a reopen accounts for nothing the sweep would retire"
    );
    assert!(accounts_for_embedding_windows(&close));

    let prefixed = normalise("UPDATE node_embeddings SET snapshot_end_backup = ?1 WHERE id = ?2");
    assert!(
        !accounts_for_embedding_windows(&prefixed),
        "a column merely starting with snapshot_end moves no embedding window"
    );

    // A close read only when snapshot_end LEADS the SET list drops a real
    // committed closer out of the walk, and the walk cannot report a closer it
    // never saw.
    let trailing = normalise("UPDATE nodes SET kind = ?1, snapshot_end = ?2 WHERE node_id = ?3");
    assert!(admitted_close(&trailing));
    let trailing_reopen =
        normalise("UPDATE nodes SET kind = ?1, snapshot_end = NULL WHERE node_id = ?2");
    assert!(
        !admitted_close(&trailing_reopen),
        "a reopen stays a reopen wherever it sits in the SET list"
    );
    let predicate_only = normalise("UPDATE nodes SET kind = ?1 WHERE snapshot_end = ?2");
    assert!(
        !admitted_close(&predicate_only),
        "a snapshot_end comparison in the WHERE clause assigns nothing"
    );

    // Cutting the SET list at the FIRST `where` truncates it at a `where` owned
    // by a subquery or by a string literal, so every later assignment — the
    // snapshot_end that makes it a close — disappears.
    let subquery_where = normalise(
        "UPDATE nodes SET kind = (SELECT k FROM t WHERE id = ?1), snapshot_end = ?2
         WHERE node_id = ?3",
    );
    assert!(admitted_close(&subquery_where));
    let literal_where =
        normalise("UPDATE nodes SET kind = 'a where b', snapshot_end = ?1 WHERE node_id = ?2");
    assert!(admitted_close(&literal_where));

    // The cut's own falsifier: the predicate carries text that reads as an
    // assignment, so a recogniser that never cuts admits a statement assigning
    // nothing.
    let predicate_literal =
        normalise("UPDATE nodes SET kind = ?1 WHERE note = 'a, snapshot_end = ?9'");
    assert!(
        !admitted_close(&predicate_literal),
        "text inside the WHERE clause assigns no column"
    );

    // The reopen is the BARE token; a prefix test refuses these two closes and a
    // refused close is a hole the walk never reports.
    let nullif_close = normalise("UPDATE nodes SET snapshot_end = NULLIF(?1, ?2) WHERE id = ?3");
    assert!(admitted_close(&nullif_close));
    let null_prefixed_column =
        normalise("UPDATE nodes SET snapshot_end = null_end_col WHERE id = ?1");
    assert!(admitted_close(&null_prefixed_column));
}

fn fun_named<'a>(funs: &'a [Fun], name: &str) -> &'a Fun {
    funs.iter()
        .find(|f| f.name == name)
        .expect("function parsed")
}

/// Positive control on the const resolution. A body that only NAMES a string
/// const holds no literal of its own, so a resolver that stops collecting or
/// stops attributing reports a clean tree; it fails here instead.
#[test]
fn a_body_naming_a_string_const_holds_its_literals() {
    let rows = r#"
const CLOSE_SQL: &str = "UPDATE nodes SET snapshot_end = ?1 WHERE node_id = ?2";
pub(crate) const REOPEN_SQL: &'static str =
    "UPDATE nodes SET snapshot_end = NULL WHERE node_id = ?1";
pub const CLOSE_OPEN_SQL: &str = concat!(
    "UPDATE nodes SET snapshot_end = ?1
      WHERE node_id = ?2 AND ",
    null_open::open!(),
    r" RETURNING node_id"
);
pub(crate) const CLOSE_PER_LAYOUT_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE nodes SET snapshot_end = ?1
      WHERE node_id = ?2 AND ",
    w::open!(),
    " RETURNING 1"
));
const REOPEN_PER_LAYOUT_SQL: PerLayout =
    per_layout!(|w| "UPDATE nodes SET snapshot_end = NULL WHERE node_id = ?1");
const BUILT_PER_LAYOUT_SQL: PerLayout = PerLayout::new([
    "DELETE FROM nodes WHERE node_id = ?1",
    "DELETE FROM nodes WHERE node_id = ?1",
]);
static STATIC_SQL: &str = "DELETE FROM nodes WHERE node_id = ?1";
#[cfg(test)]
const TEST_ONLY_SQL: &str = "DELETE FROM nodes WHERE node_id = ?1";
const BUILT_SQL: &str = built("DELETE FROM nodes WHERE node_id = ?1");
const OTHER_MACRO_SQL: &str = other!("DELETE FROM nodes WHERE node_id = ?1");
const BYTES_SQL: &[u8] = b"DELETE FROM nodes WHERE node_id = ?1";

fn closes(tx: &Tx) {
    tx.execute(CLOSE_SQL, ());
}
fn reopens(tx: &Tx) {
    tx.execute(REOPEN_SQL, ());
}
fn closes_by_concat(tx: &Tx) {
    tx.execute(CLOSE_OPEN_SQL, ());
}
fn closes_per_layout(tx: &Tx, layout: Layout) {
    tx.execute(CLOSE_PER_LAYOUT_SQL.get(layout), ());
}
fn reopens_per_layout(tx: &Tx, layout: Layout) {
    tx.execute(REOPEN_PER_LAYOUT_SQL.get(layout), ());
}
fn only_mentions(tx: &Tx) {
    // CLOSE_SQL is what the caller runs.
    tx.execute("CLOSE_SQL", ());
}
fn defines_its_own() {
    const CLOSE_SQL: &str = "SELECT 1";
}
fn names_what_is_not_collected(tx: &Tx, layout: Layout) {
    tx.execute(STATIC_SQL, ());
    tx.execute(TEST_ONLY_SQL, ());
    tx.execute(BUILT_SQL, ());
    tx.execute(OTHER_MACRO_SQL, ());
    tx.execute(BYTES_SQL, ());
    tx.execute(BUILT_PER_LAYOUT_SQL.get(layout), ());
}
"#;
    let (funs, ambiguous) = parse_sources([(Path::new("rows.rs"), rows)]);
    assert!(
        ambiguous.is_empty(),
        "one file holds no homonym: {ambiguous:?}"
    );

    assert!(is_closer(fun_named(&funs, "closes")));
    let reopens = fun_named(&funs, "reopens");
    assert_eq!(
        reopens.literals,
        ["update nodes set snapshot_end = null where node_id = ?1"],
        "a `&'static str` const is collected like a `&str` one"
    );
    assert!(!is_closer(reopens), "a named reopen stays a reopen");

    // Piece by piece: the first piece is admitted although the `concat!` goes
    // on, and the pieces are never joined into one literal.
    let by_concat = fun_named(&funs, "closes_by_concat");
    let close_piece = "update nodes set snapshot_end = ?1 where node_id = ?2 and";
    assert_eq!(by_concat.literals, [close_piece, "returning node_id"]);
    assert!(is_closer(by_concat));

    // A statement in each layout is read as its body: the pieces of its
    // `concat!`, or its one literal.
    let per_layout = fun_named(&funs, "closes_per_layout");
    assert_eq!(per_layout.literals, [close_piece, "returning 1"]);
    assert!(is_closer(per_layout));
    let reopens_per_layout = fun_named(&funs, "reopens_per_layout");
    assert_eq!(
        reopens_per_layout.literals,
        ["update nodes set snapshot_end = null where node_id = ?1"],
        "a `per_layout!` of one literal is collected"
    );
    assert!(!is_closer(reopens_per_layout));

    assert_eq!(
        fun_named(&funs, "only_mentions").literals,
        ["close_sql"],
        "a const named in a comment or in a string is not used"
    );
    assert_eq!(
        fun_named(&funs, "defines_its_own").literals,
        ["select 1"],
        "a const defined in a body is that body's literal, not a use of a homonym"
    );
    assert!(
        fun_named(&funs, "names_what_is_not_collected")
            .literals
            .is_empty(),
        "a static, a `#[cfg(test)]` const, a const built by a call or by another macro, and a \
         const of another type are not collected"
    );
}

/// `node_rows` and `edge_rows` spell their statements under the same names, so
/// a qualified name that pulled in the homonym would hand an edge writer a
/// `nodes` close, or hide one behind an edge statement.
#[test]
fn a_qualified_const_takes_its_own_module_and_never_a_homonym() {
    let nodes = r#"
pub(crate) const X_SQL: &str = "UPDATE nodes SET snapshot_end = ?1 WHERE node_id = ?2";
"#;
    let edges = r#"
pub(crate) const X_SQL: &str = "UPDATE edges SET snapshot_end = ?1 WHERE from_id = ?2";
fn own(tx: &Tx) {
    tx.execute(X_SQL, ());
}
"#;
    let nested = r#"
pub(crate) const Y_SQL: &str = "DELETE FROM nodes WHERE node_id = ?1";
"#;
    let callers = r#"
fn takes_nodes(tx: &Tx) {
    tx.execute(a::X_SQL, ());
}
fn takes_edges(tx: &Tx) {
    tx.execute(crate::b::X_SQL, ());
}
fn takes_nested(tx: &Tx) {
    tx.execute(d::Y_SQL, ());
}
fn takes_either(tx: &Tx) {
    tx.execute(X_SQL, ());
}
fn takes_the_only_one(tx: &Tx) {
    tx.execute(Y_SQL, ());
}
fn closes_and_names_two_tables(tx: &Tx) {
    tx.execute(a::X_SQL, ());
    tx.execute(Z_SQL, ());
}
fn takes_none(tx: &Tx) {
    tx.execute(c::X_SQL, ());
    tx.execute(d::X_SQL, ());
}
"#;
    // One name, two tables: the second would read as accounting for embedding
    // windows and excuse a closer that names it bare.
    let node_delete = r#"
pub(crate) const Z_SQL: &str = "DELETE FROM nodes WHERE node_id = ?1";
"#;
    let embedding_delete = r#"
pub(crate) const Z_SQL: &str = "DELETE FROM node_embeddings WHERE node_id = ?1";
"#;
    let (funs, ambiguous) = parse_sources([
        (Path::new("a.rs"), nodes),
        (Path::new("b.rs"), edges),
        (Path::new("d/mod.rs"), nested),
        (Path::new("e.rs"), node_delete),
        (Path::new("f.rs"), embedding_delete),
        (Path::new("c.rs"), callers),
    ]);
    let node_close = "update nodes set snapshot_end = ?1 where node_id = ?2";
    let edge_close = "update edges set snapshot_end = ?1 where from_id = ?2";

    let takes_nodes = fun_named(&funs, "takes_nodes");
    assert_eq!(takes_nodes.literals, [node_close]);
    assert!(is_closer(takes_nodes));
    let takes_edges = fun_named(&funs, "takes_edges");
    assert_eq!(takes_edges.literals, [edge_close]);
    assert!(
        !is_closer(takes_edges),
        "an edge close named through its module is no `nodes` close"
    );

    assert_eq!(
        fun_named(&funs, "own").literals,
        [edge_close],
        "a bare name takes the const of its own file"
    );
    assert!(
        is_closer(fun_named(&funs, "takes_the_only_one")),
        "a bare name the file does not define takes the one const of that name"
    );
    assert!(
        fun_named(&funs, "takes_either").literals.is_empty(),
        "a bare name two other files define takes neither"
    );
    // The closer keeps the close it names by module and gets nothing from the
    // ambiguous name, so the embedding statement of `f` cannot excuse it.
    let two_tables = fun_named(&funs, "closes_and_names_two_tables");
    assert_eq!(two_tables.literals, [node_close]);
    assert!(is_closer(two_tables));
    assert_eq!(
        ambiguous,
        [
            "c.rs takes_either: bare `X_SQL` could be the const of [\"a\", \"b\"]",
            "c.rs closes_and_names_two_tables: bare `Z_SQL` could be the const of [\"e\", \"f\"]",
        ],
        "each ambiguous use is reported, and the main test fails on any"
    );
    assert!(
        is_closer(fun_named(&funs, "takes_nested")),
        "`mod.rs` defines the module its directory names"
    );
    assert!(
        fun_named(&funs, "takes_none").literals.is_empty(),
        "a module that does not define the name gives nothing"
    );
}

#[test]
fn every_committed_node_window_closer_is_swept_before_its_commit() {
    let mut paths = Vec::new();
    rust_files(&src_root(), &mut paths);
    paths.sort();
    assert!(paths.len() > 5, "src walk found too few files: {paths:?}");

    let sources: Vec<String> = paths
        .iter()
        .map(|p| std::fs::read_to_string(p).expect("read source file"))
        .collect();
    let files = paths.iter().map(PathBuf::as_path);
    let (funs, ambiguous) = parse_sources(files.zip(sources.iter().map(String::as_str)));
    assert!(
        ambiguous.is_empty(),
        "a bare const name two modules define cannot be read; write `module::NAME`:\n{}",
        ambiguous.join("\n")
    );
    let mut by_name: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, f) in funs.iter().enumerate() {
        by_name.entry(f.name.clone()).or_default().push(idx);
    }

    let mut offenders = Vec::new();
    let mut owners_checked: Vec<String> = Vec::new();
    let mut owners_enforced: Vec<String> = Vec::new();
    let mut lean_owners_seen: BTreeSet<(String, String)> = BTreeSet::new();
    for (idx, owner) in funs.iter().enumerate() {
        let Some(commit_at) = owner.commit_at else {
            continue;
        };
        if !owner.opens_tx {
            continue;
        }
        let reach = reachable(&funs, &by_name, idx);
        let closers: Vec<String> = reach
            .iter()
            .filter(|r| is_closer(&funs[**r]))
            .map(|r| format!("{}:{} {}", funs[*r].file, funs[*r].line, funs[*r].name))
            .collect();
        if closers.is_empty() {
            continue;
        }
        owners_checked.push(format!("{}:{} {}", owner.file, owner.line, owner.name));
        // Printed so two runs can be compared owner by owner, not by a count.
        eprintln!(
            "owner {} {} reaches closers {closers:?}",
            owner.file, owner.name
        );
        if reach
            .iter()
            .any(|r| funs[*r].literals.iter().any(|l| working_inplace_advance(l)))
        {
            continue;
        }
        if let Some((_, _, why)) = LEAN_OWNERS_WITHOUT_EMBEDDINGS
            .iter()
            .find(|(file, name, _)| owner.file == *file && owner.name == *name)
        {
            eprintln!("owner {} {} is not swept: {why}", owner.file, owner.name);
            lean_owners_seen.insert((owner.file.clone(), owner.name.clone()));
            continue;
        }
        owners_enforced.push(format!("{}:{} {}", owner.file, owner.line, owner.name));
        eprintln!("owner {} {} must be swept", owner.file, owner.name);
        let swept = reach.iter().any(|r| match funs[*r].sweep_at {
            Some(at) => *r != idx || at < commit_at,
            None => false,
        });
        if !swept {
            offenders.push(format!(
                "{}:{} {} closes committed node windows via [{}] and commits without \
                 vector::sweep_orphan_embedding_windows",
                owner.file,
                owner.line,
                owner.name,
                closers.join(", ")
            ));
        }
    }

    // Positive control on the recogniser itself: a parser that silently stops
    // finding functions, literals or call edges reports zero offenders and
    // passes. The floor makes that failure loud instead.
    assert!(
        owners_checked.len() >= 5,
        "recogniser matched only {} transaction owners — it has gone blind: {owners_checked:?}",
        owners_checked.len()
    );
    // The guarantee is a SET, not a size. A count alone is satisfied by any four
    // owners, so re-exempting one of these while some fifth committed writer
    // appears keeps the count and silently unguards this one. It is also what
    // floors enforcement at all: the `owners_checked` floor above ranges over
    // recogniser REACH, which a widening working-band exemption leaves untouched,
    // so enforcement can otherwise drain to nothing under a green test. Four
    // distinct keys cannot be met by fewer than four entries, so a separate size
    // assertion could never fail where this loop passes.
    //
    // THE KEY IS BOTH HALVES OF "file:line name" — the file basename AND the
    // whole name. The name is matched whole, never as a substring, so `apply`
    // cannot be satisfied by `apply_cas`. The FILE half is load-bearing because
    // this crate carries homonyms (`lib.rs` holds trait forwarders named for all
    // four owners): keyed on the name alone, a same-named helper anywhere in
    // `src` that closes and sweeps satisfies the key while the real owner sits
    // exempted and unguarded.
    for (file, required) in [
        // The transaction `apply` and `apply_forward` share.
        ("apply.rs", "apply_landing"),
        ("apply.rs", "apply_cas_attempt"),
        ("ingest_checkpoint.rs", "apply_ingest_candidate"),
        ("promote.rs", "promote_working"),
    ] {
        assert!(
            owners_enforced.iter().any(|o| {
                let Some((loc, name)) = o.rsplit_once(' ') else {
                    return false;
                };
                name == required && loc.rsplit_once(':').map(|(f, _)| f) == Some(file)
            }),
            "{file} {required} no longer reaches the sweep check — its sweep obligation is \
             unguarded: {owners_enforced:?} (of {owners_checked:?})"
        );
    }
    assert!(
        offenders.is_empty(),
        "unswept committed node-window closers:\n{}",
        offenders.join("\n")
    );
    let listed: BTreeSet<(String, String)> = LEAN_OWNERS_WITHOUT_EMBEDDINGS
        .iter()
        .map(|(file, name, _)| ((*file).to_owned(), (*name).to_owned()))
        .collect();
    assert_eq!(
        lean_owners_seen, listed,
        "each Lean owner excused from the sweep must still own a transaction that deletes item rows"
    );
}

/// The owners whose transaction deletes item rows of a Lean board file, which
/// the sweep never runs for, with the reason. The key is (file basename,
/// function name), as for the sweep owners above, and each must still be such
/// an owner, so the list cannot outlive the code it excuses.
const LEAN_OWNERS_WITHOUT_EMBEDDINGS: &[(&str, &str, &str)] = &[(
    "lean_write.rs",
    "lean_board_write",
    "a Lean file has no node_embeddings table: its open makes none and its vector set-up \
     refuses, so a deleted item row has no embedding window to retire",
)];

/// Every function in `src` that opens a transaction on its own and is not
/// [`begin_checked_write`], with the reason it may: the one form, the open's
/// own set-up after the open read the stamp, a read, another file, or a
/// statement inside a transaction the caller opened through the check. The
/// key is (file basename, function name), as for the sweep owners above.
const OPENERS_WITHOUT_THE_FORMAT_CHECK: &[(&str, &str, &str)] = &[
    (
        "schema.rs",
        "begin_checked_write",
        "the check: the transaction it reads the stamp in",
    ),
    (
        "schema.rs",
        "begin_lean_write",
        "the Lean write's check: the transaction it reads the stamp in, handed out on a Lean file only",
    ),
    (
        "contention.rs",
        "begin_immediate",
        "the publication lock; begin_publication reads the stamp after it",
    ),
    (
        "conn.rs",
        "with_read",
        "a read: BEGIN DEFERRED, and the operation must not write",
    ),
    (
        "board_embedding_settings.rs",
        "capture",
        "a read of the settings file",
    ),
    (
        "schema.rs",
        "probe_in_one_read",
        "the opens' probes: a read transaction that writes nothing",
    ),
    (
        "schema.rs",
        "read_open_format",
        "a read only: the stamp and presence of tables must come from the same snapshot",
    ),
    (
        "schema.rs",
        "stamp_fresh_file",
        "the open's stamp of a fresh file; it reads the stamp under its own lock",
    ),
    (
        "schema.rs",
        "ensure_nodes_uuid",
        "open-time set-up after the open read the stamp",
    ),
    (
        "schema.rs",
        "ensure_external_facts_time",
        "open-time set-up after the open read the stamp",
    ),
    (
        "schema.rs",
        "ensure_edge_span_check",
        "open-time set-up after the open read the stamp",
    ),
    (
        "schema.rs",
        "ensure_open_edge_into_index",
        "open-time set-up after the open read the stamp",
    ),
    (
        "schema.rs",
        "ensure_work_receipt_projection",
        "open-time set-up after the open read the stamp",
    ),
    (
        "schema.rs",
        "ensure_lean_schema",
        "a Lean file's open-time set-up after the open read the stamp",
    ),
    (
        "search.rs",
        "ensure_search_schema_ungated",
        "open-time set-up after the open read the stamp",
    ),
    (
        "board_text.rs",
        "ensure_board_text",
        "open-time set-up after the open read the stamp",
    ),
    (
        "board_embed_queue.rs",
        "ensure_board_embed_queue",
        "open-time set-up after the open read the stamp",
    ),
    (
        "board_embed_guard.rs",
        "ensure_guard_at_open",
        "open-time set-up after the open read the stamp",
    ),
    (
        "work_embedding_jobs.rs",
        "ensure_schema",
        "open-time set-up after the open read the stamp",
    ),
    (
        "vector.rs",
        "migrate_embeddings_uuid_column",
        "open-time set-up after the open read the stamp",
    ),
    (
        "vector.rs",
        "migrate_embeddings_version_columns",
        "open-time set-up after the open read the stamp",
    ),
    (
        "vector.rs",
        "migrate_embeddings_facet_column",
        "open-time set-up after the open read the stamp",
    ),
    (
        "vector.rs",
        "sweep_orphan_embedding_windows_at_open",
        "the open's sweep after the open read the stamp",
    ),
    (
        "work_embedding_jobs.rs",
        "publish_accepted_body",
        "a savepoint in the caller's checked transaction",
    ),
];

/// Whether `fun` opens a transaction itself: a driver constructor, or a
/// literal that starts with `BEGIN` or `SAVEPOINT`.
fn opens_a_transaction(fun: &Fun) -> bool {
    [
        "transaction_with_behavior",
        "transaction",
        "unchecked_transaction",
        "new_unchecked",
    ]
    .iter()
    .any(|opener| fun.calls.contains(*opener))
        || fun
            .literals
            .iter()
            .any(|l| l.starts_with("begin") || l.starts_with("savepoint"))
}

/// A write that opens its own transaction reads the stamp under its lock, so
/// every opener outside the check is named above with its reason, and every
/// name above still opens one. The scan sees the openers
/// [`opens_a_transaction`] names, in production bytes only. It cannot see an
/// autocommit statement run on a bare connection outside any transaction:
/// that write takes its lock statement by statement, and nothing here tells a
/// bare connection from a transaction by its type.
#[test]
fn no_transaction_opens_outside_the_format_check_unless_named() {
    let mut paths = Vec::new();
    rust_files(&src_root(), &mut paths);
    // A file named `*_tests.rs` is a test module: its `mod` line carries
    // `#[cfg(test)]` in the file that declares it.
    paths.retain(|p| !p.to_string_lossy().ends_with("_tests.rs"));
    paths.sort();
    let sources: Vec<String> = paths
        .iter()
        .map(|p| std::fs::read_to_string(p).expect("read source file"))
        .collect();
    let files = paths.iter().map(PathBuf::as_path);
    let (funs, _) = parse_sources(files.zip(sources.iter().map(String::as_str)));

    let found: BTreeSet<(String, String)> = funs
        .iter()
        .filter(|fun| opens_a_transaction(fun))
        .map(|fun| (fun.file.clone(), fun.name.clone()))
        .collect();
    let named: BTreeSet<(String, String)> = OPENERS_WITHOUT_THE_FORMAT_CHECK
        .iter()
        .map(|(file, name, _)| ((*file).to_owned(), (*name).to_owned()))
        .collect();
    let unchecked: Vec<_> = found.difference(&named).collect();
    let stale: Vec<_> = named.difference(&found).collect();
    assert!(
        unchecked.is_empty(),
        "these open a transaction without begin_checked_write: {unchecked:?}"
    );
    assert!(
        stale.is_empty(),
        "these are named but no longer open a transaction: {stale:?}"
    );

    // Positive control: the scan finds the check's own opener and the many
    // writers that call it, so a parser gone blind fails here.
    let checked = funs
        .iter()
        .filter(|fun| fun.calls.contains("begin_checked_write"))
        .count();
    assert!(
        checked >= 30,
        "only {checked} functions call begin_checked_write"
    );
}
