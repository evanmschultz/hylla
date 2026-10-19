//! The drive leg holds NO externally reachable route to an [`AuditDb`], ranged over the NAME axis.
//!
//! The two `compile_fail` locks on `RunComposition` write out `composition.audit` and
//! `composition.spawner.audit`. Those are SPELLINGS. A member bearing an audit handle under any
//! other name leaves both locks green, so the narrowing they encode is indistinguishable from its
//! own absence. This scan removes that: it derives the member population at run time and decides on
//! what a member IS, not on what it is CALLED.
//!
//! THE DECISION: (member is EXTERNALLY REACHABLE) AND (the type it YIELDS names [`AuditDb`]).
//! Externally reachable = an unqualified `pub` token, or a member supplied through a trait impl,
//! which is callable from another crate with no `pub` of its own. `pub(crate)`/`pub(super)` and a
//! private inherent method are NOT reachable from another crate, and reporting them would be a
//! false failure on correct bytes. YIELDS = a field's declared type or a method's RETURN type; a
//! PARAMETER is not a yield, which is why the spawner's `pub fn new(audit: AuditDb)` is sound.
//! No field-name and no method-name allowlist.
//!
//! WHAT IT CATCHES: a renamed public field, a public accessor, a trait-provided member, and a
//! generic wrapper such as `Wrapper<AuditDb>` — which literally names the type.
//!
//! WHAT IT DOES NOT, each a syntax limit rather than a claim: an OPAQUE named wrapper, newtype or
//! alias whose declaration the recogniser does not follow; a `Deref`/`AsRef` impl; a
//! macro-generated member; a re-export through a third crate; an impl block for either type placed
//! in a file other than its declaration site; and a route through the declared type of some OTHER
//! composition field. Each is an exclusion only where the LOCAL declared text does not itself name
//! the token. A `Fn() -> T` field type perturbs the angle-bracket depth counter: the arrow's `>`
//! drives it negative, so a comma INSIDE the return type ends the field early and TRUNCATES the
//! recorded yield. Executed — `pub disguised: fn() -> Wrapper<(), AuditDb>` records
//! `fn() -> Wrapper<()`, the `AuditDb` is dropped, and that reachable member goes UNREPORTED. So
//! the error direction here is SILENCE, not a loud false positive; no bound is claimed the other
//! way, and a shape that over-reports through the same counter is not ruled out.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The type no externally reachable member may yield.
const AUDIT_TYPE: &str = "AuditDb";
/// The struct handed to the drive entry point.
const COMPOSITION: &str = "RunComposition";
/// The step spawner the composition holds.
const STEP_SPAWNER: &str = "StepSpawner";
/// The harness spawner the step spawner wraps, which legitimately keeps the handle PRIVATELY.
const SPAWNER: &str = "WorkflowAgentSpawner";

/// One declared member of a located type.
#[derive(Debug, Clone)]
struct Member {
    name: String,
    /// Declared field type, or method return type. Empty = yields nothing.
    yields: String,
    /// Callable/readable from ANOTHER crate.
    reachable: bool,
    kind: &'static str,
    file: String,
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

/// The identifier starting at `i`, empty when `i` is not on one.
fn word_at(c: &[char], i: usize) -> String {
    let mut k = i;
    while k < c.len() && is_ident_char(c[k]) {
        k += 1;
    }
    c[i..k].iter().collect()
}

/// Index of the delimiter closing the one at `open`, or the last index when unbalanced.
fn matching(c: &[char], open: usize, o: char, cl: char) -> usize {
    let mut depth = 0usize;
    let mut k = open;
    while k < c.len() {
        if c[k] == o {
            depth += 1;
        } else if c[k] == cl {
            depth -= 1;
            if depth == 0 {
                return k;
            }
        }
        k += 1;
    }
    c.len().saturating_sub(1)
}

/// Blank every comment, preserving string and char literals.
///
/// Doc comments carry doctest bodies and prose that name types and braces; scanning them would
/// mint members that do not exist. Literals are preserved because blanking inside one could
/// unbalance the braces the item walkers depend on.
fn strip_comments(src: &str) -> String {
    let c: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    while i < c.len() {
        if c[i] == 'r' && (i == 0 || !is_ident_char(c[i - 1])) {
            let mut k = i + 1;
            let mut hashes = 0usize;
            while k < c.len() && c[k] == '#' {
                hashes += 1;
                k += 1;
            }
            if c.get(k) == Some(&'"') {
                k += 1;
                while k < c.len() {
                    if c[k] == '"' {
                        let mut h = 0usize;
                        while h < hashes && c.get(k + 1 + h) == Some(&'#') {
                            h += 1;
                        }
                        if h == hashes {
                            k = k + 1 + hashes;
                            break;
                        }
                    }
                    k += 1;
                }
                out.extend(c[i..k.min(c.len())].iter());
                i = k;
                continue;
            }
        }
        if c[i] == '"' {
            let start = i;
            let mut k = i + 1;
            while k < c.len() {
                if c[k] == '\\' {
                    k += 2;
                    continue;
                }
                if c[k] == '"' {
                    k += 1;
                    break;
                }
                k += 1;
            }
            out.extend(c[start..k.min(c.len())].iter());
            i = k;
            continue;
        }
        // A char literal, never a lifetime: `'\n'` or `'x'`. `'a,` and `'static` fall through.
        if c[i] == '\''
            && (c.get(i + 1) == Some(&'\\')
                || (c.get(i + 1).is_some() && c.get(i + 2) == Some(&'\'')))
        {
            let mut k = i + 1;
            while k < c.len() {
                if c[k] == '\\' {
                    k += 2;
                    continue;
                }
                if c[k] == '\'' {
                    k += 1;
                    break;
                }
                k += 1;
            }
            out.extend(c[i..k.min(c.len())].iter());
            i = k;
            continue;
        }
        if c[i] == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            out.push(' ');
            continue;
        }
        if c[i] == '/' && c.get(i + 1) == Some(&'*') {
            let mut depth = 0usize;
            while i < c.len() {
                if c[i] == '/' && c.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                    continue;
                }
                if c[i] == '*' && c.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                    continue;
                }
                i += 1;
            }
            out.push(' ');
            continue;
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// Past whitespace and any attributes at `i`, so an item is reached the same with or without one.
fn skip_trivia(c: &[char], mut i: usize) -> usize {
    loop {
        i = skip_ws(c, i);
        if c.get(i) == Some(&'#') {
            let mut k = i + 1;
            if c.get(k) == Some(&'!') {
                k += 1;
            }
            if c.get(k) == Some(&'[') {
                i = matching(c, k, '[', ']') + 1;
                continue;
            }
        }
        return i;
    }
}

/// Index past any visibility qualifier at `i`, and whether it is an UNQUALIFIED `pub`.
///
/// `pub` must be a whole token, so a member named `pubs` is not consumed. `pub(crate)` and
/// `pub(super)` are consumed but report `false`: neither is reachable from another crate.
fn read_visibility(c: &[char], i: usize) -> (usize, bool) {
    if word_at(c, i) != "pub" {
        return (i, false);
    }
    let k = skip_ws(c, i + 3);
    if c.get(k) == Some(&'(') {
        let end = matching(c, k, '(', ')');
        return (skip_trivia(c, end + 1), false);
    }
    (k, true)
}

/// Brace range of `<keyword> <name>`'s body, or `None` when the item is not declared here.
///
/// The name must be a whole token, so `Fixt` does not locate `Fixture`.
fn item_body(c: &[char], keyword: &str, name: &str) -> Option<(usize, usize)> {
    let kw: Vec<char> = keyword.chars().collect();
    let nm: Vec<char> = name.chars().collect();
    let mut i = 0usize;
    while i < c.len() {
        if c[i..].starts_with(kw.as_slice())
            && (i == 0 || !is_ident_char(c[i - 1]))
            && c.get(i + kw.len()).is_some_and(|ch| ch.is_whitespace())
        {
            let j = skip_ws(c, i + kw.len());
            if c[j..].starts_with(nm.as_slice())
                && !c.get(j + nm.len()).copied().is_some_and(is_ident_char)
            {
                let mut k = j + nm.len();
                while k < c.len() && c[k] != '{' && c[k] != ';' {
                    k += 1;
                }
                if c.get(k) == Some(&'{') {
                    return Some((k, matching(c, k, '{', '}')));
                }
                return None;
            }
        }
        i += 1;
    }
    None
}

/// Fields declared between the braces at `open`/`close`.
fn struct_fields(c: &[char], open: usize, close: usize, file: &str) -> Vec<Member> {
    let mut out = Vec::new();
    let mut i = open + 1;
    while i < close {
        i = skip_trivia(c, i);
        if i >= close {
            break;
        }
        let (j, public) = read_visibility(c, i);
        let name = word_at(c, j);
        let after_name = skip_ws(c, j + name.len());
        if name.is_empty() || c.get(after_name) != Some(&':') {
            i = next_top_level_comma(c, i, close) + 1;
            continue;
        }
        let end = next_top_level_comma(c, after_name + 1, close);
        out.push(Member {
            name,
            yields: c[after_name + 1..end]
                .iter()
                .collect::<String>()
                .trim()
                .to_owned(),
            reachable: public,
            kind: "field",
            file: file.to_owned(),
        });
        i = end + 1;
    }
    out
}

/// Index of the next `,` outside any bracket pair, or `close`.
fn next_top_level_comma(c: &[char], from: usize, close: usize) -> usize {
    let mut depth = 0i32;
    let mut m = from;
    while m < close {
        match c[m] {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth <= 0 => return m,
            _ => {}
        }
        m += 1;
    }
    close
}

/// Methods on `type_name` declared in this source, inherent and trait alike.
fn impl_members(c: &[char], type_name: &str, file: &str) -> Vec<Member> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < c.len() {
        if word_at(c, i) == "impl" && (i == 0 || !is_ident_char(c[i - 1])) {
            let mut depth = 0i32;
            let mut k = i + 4;
            let mut brace = None;
            while k < c.len() {
                match c[k] {
                    '<' | '(' | '[' => depth += 1,
                    '>' | ')' | ']' => depth -= 1,
                    '{' if depth <= 0 => {
                        brace = Some(k);
                        break;
                    }
                    ';' if depth <= 0 => break,
                    _ => {}
                }
                k += 1;
            }
            if let Some(b) = brace {
                let header: String = c[i + 4..b].iter().collect();
                let (is_trait, target) = split_impl_header(&header);
                let end = matching(c, b, '{', '}');
                if target == type_name {
                    out.extend(impl_body_methods(c, b, end, is_trait, file));
                }
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Whether the header is a TRAIT impl, and the last path segment of the type it targets.
fn split_impl_header(header: &str) -> (bool, String) {
    let c: Vec<char> = header.chars().collect();
    let mut depth = 0i32;
    let mut for_at = None;
    let mut i = 0usize;
    while i < c.len() {
        match c[i] {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            _ => {}
        }
        if depth == 0 && word_at(&c, i) == "for" && (i == 0 || !is_ident_char(c[i - 1])) {
            for_at = Some(i + 3);
        }
        i += 1;
    }
    let (is_trait, rest) = match for_at {
        Some(p) => (true, c[p..].iter().collect::<String>()),
        None => (false, header.to_owned()),
    };
    let head = rest.split("where").next().unwrap_or("").trim().to_owned();
    let ident: String = head
        .chars()
        .take_while(|ch| is_ident_char(*ch) || *ch == ':')
        .collect();
    (is_trait, ident.rsplit("::").next().unwrap_or("").to_owned())
}

/// Methods declared directly in an impl body.
fn impl_body_methods(
    c: &[char],
    open: usize,
    close: usize,
    in_trait_impl: bool,
    file: &str,
) -> Vec<Member> {
    let mut out = Vec::new();
    let mut i = open + 1;
    while i < close {
        i = skip_trivia(c, i);
        if i >= close {
            break;
        }
        let (j, public) = read_visibility(c, i);
        let mut k = j;
        loop {
            let m = skip_ws(c, k);
            let w = word_at(c, m);
            if matches!(w.as_str(), "async" | "unsafe" | "const" | "default") {
                k = m + w.len();
            } else {
                k = m;
                break;
            }
        }
        if word_at(c, k) != "fn" {
            i = end_of_item(c, k, close);
            continue;
        }
        let np = skip_ws(c, k + 2);
        let name = word_at(c, np);
        let mut p = np + name.len();
        while p < close && c[p] != '(' {
            p += 1;
        }
        let after_params = matching(c, p, '(', ')') + 1;
        let mut q = skip_ws(c, after_params);
        let mut yields = String::new();
        if c.get(q) == Some(&'-') && c.get(q + 1) == Some(&'>') {
            let start = q + 2;
            let mut depth = 0i32;
            let mut m = start;
            while m < close {
                match c[m] {
                    '<' | '(' | '[' => depth += 1,
                    '>' | ')' | ']' => depth -= 1,
                    '{' | ';' if depth <= 0 => break,
                    _ => {}
                }
                if depth <= 0 && word_at(c, m) == "where" && (m == 0 || !is_ident_char(c[m - 1])) {
                    break;
                }
                m += 1;
            }
            yields = c[start..m].iter().collect::<String>().trim().to_owned();
            q = m;
        }
        out.push(Member {
            name,
            yields,
            // A trait impl's members carry no `pub` of their own yet are callable from any crate
            // that can name the trait.
            reachable: public || in_trait_impl,
            kind: "method",
            file: file.to_owned(),
        });
        i = end_of_item(c, q, close);
    }
    out
}

/// Index just past the item starting at `from`: its body, or its terminating `;`.
fn end_of_item(c: &[char], from: usize, close: usize) -> usize {
    let mut m = from;
    while m < close && c[m] != '{' && c[m] != ';' {
        m += 1;
    }
    if c.get(m) == Some(&'{') {
        matching(c, m, '{', '}') + 1
    } else {
        m + 1
    }
}

/// Whether `text` names [`AUDIT_TYPE`] as a WHOLE identifier.
///
/// Whole-identifier, never substring: `AuditDbHandle` is a DIFFERENT type this recogniser does not
/// follow, and a containment test would report it — a false failure on correct bytes. The same
/// rule catches `Wrapper<AuditDb>` and `&AuditDb`, which do name the token.
fn yields_audit_db(text: &str) -> bool {
    let c: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < c.len() {
        if is_ident_char(c[i]) {
            let w = word_at(&c, i);
            if w == AUDIT_TYPE {
                return true;
            }
            i += w.len();
        } else {
            i += 1;
        }
    }
    false
}

fn manifest() -> &'static Path {
    Path::new(hylla_config::source_root::test_package_dir_str())
}

fn composition_site() -> PathBuf {
    manifest().join("src").join("lib.rs")
}

fn step_spawner_site() -> PathBuf {
    manifest().join("src").join("step.rs")
}

fn spawner_site() -> PathBuf {
    manifest()
        .join("..")
        .join("hylla-harness")
        .join("src")
        .join("workflow.rs")
}

/// The declaration sites of the drive leg's types.
fn sites() -> Vec<(PathBuf, &'static str)> {
    vec![
        (composition_site(), COMPOSITION),
        (step_spawner_site(), STEP_SPAWNER),
        (spawner_site(), SPAWNER),
    ]
}

/// Every declared member of `type_name` at `path`.
///
/// Fails loud rather than skipping: an unreadable site or a type that moved makes the population
/// empty, and an empty population is indistinguishable from a clean one at the assertion.
fn members_of(path: &Path, type_name: &str) -> Vec<Member> {
    let src = std::fs::read_to_string(path).unwrap_or_else(|e| {
        panic!(
            "drive-leg audit scan cannot READ the declaration site {} for `{type_name}`: {e}",
            path.display()
        )
    });
    let stripped = strip_comments(&src);
    let c: Vec<char> = stripped.chars().collect();
    let file = path.display().to_string();
    let (open, close) = item_body(&c, "struct", type_name).unwrap_or_else(|| {
        panic!(
            "drive-leg audit scan cannot LOCATE `struct {type_name}` in {}",
            path.display()
        )
    });
    let mut members = struct_fields(&c, open, close, &file);
    members.extend(impl_members(&c, type_name, &file));
    members
}

/// ORACLE. No member of either drive-leg type hands another crate an [`AuditDb`].
#[test]
fn no_externally_reachable_drive_leg_member_yields_an_audit_handle() {
    let mut violations = Vec::new();
    for (path, ty) in sites() {
        for m in members_of(&path, ty) {
            if m.reachable && yields_audit_db(&m.yields) {
                violations.push(format!(
                    "{}: {ty}::{} ({}) yields `{}`",
                    m.file, m.name, m.kind, m.yields
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "the drive leg exposes an externally reachable route to an {AUDIT_TYPE}:\n{}",
        violations.join("\n")
    );
}

/// GUARD against real bytes. The scan finds the ONE private handle, and does not report the
/// constructor that merely TAKES one.
#[test]
fn the_spawner_holds_exactly_one_private_audit_handle_and_its_constructor_is_not_reported() {
    let members = members_of(&spawner_site(), SPAWNER);
    let yielding: Vec<&Member> = members
        .iter()
        // Confined to the UNREACHABLE members: the oracle owns what is reachable, so this control
        // keeps observing its own subject while that oracle reddens.
        .filter(|m| yields_audit_db(&m.yields) && !m.reachable)
        .collect();
    assert_eq!(
        yielding.len(),
        1,
        "expected exactly one PRIVATE {SPAWNER} member yielding an {AUDIT_TYPE}; \
         a count of zero means the scan lost it or mis-read its visibility. \
         Full population: {members:#?}"
    );
    let held = yielding[0];
    assert_eq!(
        held.kind, "field",
        "the handle must be held as a field: {held:#?}"
    );
    let ctor = members
        .iter()
        .find(|m| m.name == "new")
        .unwrap_or_else(|| panic!("the scan did not see `{SPAWNER}::new`: {members:#?}"));
    assert!(
        !yields_audit_db(&ctor.yields),
        "a PARAMETER is not a yield; `new` must not be reported: {ctor:#?}"
    );
}

/// GUARD. The composition's spawner field IS the step spawner, and the step spawner holds the
/// harness spawner: the scan's sites are the chain a handle would travel, not a guessed list.
#[test]
fn the_scanned_sites_are_the_chain_from_composition_to_the_held_handle() {
    let composition = members_of(&composition_site(), COMPOSITION);
    let spawner_field = composition
        .iter()
        .find(|m| m.name == "spawner")
        .unwrap_or_else(|| panic!("no `spawner` field: {composition:#?}"));
    assert_eq!(spawner_field.yields, STEP_SPAWNER);

    let step = members_of(&step_spawner_site(), STEP_SPAWNER);
    assert!(
        step.iter()
            .any(|m| m.kind == "field" && m.yields == SPAWNER && !m.reachable),
        "the step spawner must hold the harness spawner privately: {step:#?}"
    );
}

/// GUARD. Each site parses to a NONEMPTY member list, asserted per type: an aggregate check
/// passes while one whole declaration site goes unscanned.
#[test]
fn each_declaration_site_yields_a_nonempty_member_population() {
    for (path, ty) in sites() {
        let members = members_of(&path, ty);
        assert!(
            !members.is_empty(),
            "`{ty}` in {} parsed to ZERO members, so that site is unscanned",
            path.display()
        );
    }
}

/// A source fixture holding every shape the predicate must separate.
const FIXTURE: &str = r#"
pub struct Fixture {
    /// Public field under a name no lock writes out.
    pub ledger: AuditDb,
    /// Generic wrapper that LITERALLY names the type.
    pub wrapped: Wrapper<AuditDb>,
    /// Unreachable from another crate.
    pub(crate) internal: AuditDb,
    /// Opaque identifier that merely CONTAINS the token.
    pub handle: AuditDbHandle,
}

impl Fixture {
    /// Public accessor returning a reference.
    pub fn ledger_ref(&self) -> &AuditDb { unimplemented!() }
    /// Takes one as a PARAMETER; yields Self.
    pub fn new(audit: AuditDb) -> Self { unimplemented!() }
    /// Private inherent method: not reachable from another crate.
    fn secret(&self) -> &AuditDb { unimplemented!() }
}

impl Provider for Fixture {
    /// Trait-provided, carrying no pub token of its own.
    fn provide(&self) -> AuditDb { unimplemented!() }
}
"#;

fn fixture_members() -> Vec<Member> {
    let stripped = strip_comments(FIXTURE);
    let c: Vec<char> = stripped.chars().collect();
    let (open, close) =
        item_body(&c, "struct", "Fixture").expect("the fixture declares `struct Fixture`");
    let mut members = struct_fields(&c, open, close, "<fixture>");
    members.extend(impl_members(&c, "Fixture", "<fixture>"));
    members
}

fn names(members: &[Member]) -> BTreeSet<String> {
    members.iter().map(|m| m.name.clone()).collect()
}

/// GUARD on the predicate itself, and it must DISCRIMINATE rather than merely fire.
#[test]
fn the_predicate_separates_violations_from_look_alikes_on_a_fixture() {
    let members = fixture_members();

    // Positive control ON the control: a name absent from the reported set is a real
    // non-violation only if the scan saw the member at all.
    let expected_population: BTreeSet<String> = [
        "ledger",
        "wrapped",
        "internal",
        "handle",
        "ledger_ref",
        "new",
        "secret",
        "provide",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    assert_eq!(
        names(&members),
        expected_population,
        "the scan did not see every fixture member: {members:#?}"
    );

    let reported: BTreeSet<String> = members
        .iter()
        .filter(|m| m.reachable && yields_audit_db(&m.yields))
        .map(|m| m.name.clone())
        .collect();
    let expected: BTreeSet<String> = ["ledger", "wrapped", "ledger_ref", "provide"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    assert_eq!(
        reported, expected,
        "the predicate mis-separates the fixture; full population: {members:#?}"
    );
}

/// GUARD. The locator reports ABSENCE instead of passing over it, and will not match a prefix.
#[test]
fn the_locator_reports_absence_rather_than_passing_over_it() {
    let stripped = strip_comments(FIXTURE);
    let c: Vec<char> = stripped.chars().collect();
    assert!(item_body(&c, "struct", "Fixture").is_some());
    assert!(
        item_body(&c, "struct", "Fixt").is_none(),
        "a PREFIX must not locate a longer type name"
    );
    assert!(item_body(&c, "struct", "Absent").is_none());
    for (path, ty) in sites() {
        assert!(
            path.exists(),
            "the declaration site for `{ty}` is gone: {}",
            path.display()
        );
    }
}
