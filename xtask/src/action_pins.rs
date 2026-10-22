//! Every pinned thing in `.github/` is exact.
//!
//! A tag ref (`@v4`, `@stable`) can be re-pointed at other code after anyone reviewed it, so each
//! remote action must be a full 40-hex commit SHA with its release named in a trailing comment, and
//! each container image (`container:`, `services.<id>.image`) a `@sha256:` digest. A
//! tool installed without `@version` is whatever was newest that day. A Rust toolchain named in a
//! workflow must be the one `rust-toolchain.toml` pins, or CI builds with a compiler nobody runs
//! locally. A checkout must not leave the job token in `.git/config`, where every later step can
//! read it, and the check-only workflows must hold a read-only token.
//!
//! Raw line scanning, like `workflow_drift`: the workspace carries no YAML parser, and each rule
//! here is about one line or one step block. Two normalisations come first, because a spelling this
//! reader cannot decide would otherwise carry every rule's subject past every rule: a block-scalar
//! body is blanked, and a flow collection that could carry a mapping key is REFUSED — as are
//! anchors, aliases, merge keys, tags and explicit `?` keys, anywhere under `.github/`.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::ci_job::{JOBS, RELEASE_WORKFLOW, SCHEDULED_FAILURE_WORKFLOW};

/// The workflows whose token may hold a write scope, because publishing is what they do, each with
/// the only scopes it may write (`None`: any).
///
/// Enumerated this way round, a workflow nobody listed gets the STRICTER rule. Keyed on the
/// check-only names instead, a file nobody listed is exempt from the write-free rule while the check
/// reports clean.
pub const WRITE_WORKFLOWS: [(&str, Option<&[&str]>); 2] = [
    (RELEASE_WORKFLOW, None),
    (SCHEDULED_FAILURE_WORKFLOW, Some(&["issues"])),
];

/// Whether `file` publishes rather than checks, so it owes no `ci-job` entry point.
pub fn publishes(file: &str) -> bool {
    WRITE_WORKFLOWS.iter().any(|(f, _)| *f == file)
}

/// The scopes `file` may write: none for a check-only workflow, `None` for any.
fn writable(file: &str) -> Option<&'static [&'static str]> {
    match WRITE_WORKFLOWS.iter().find(|(f, _)| *f == file) {
        Some((_, scopes)) => *scopes,
        None => Some(&[]),
    }
}

/// The action whose `with.tool` list names what gets installed.
const INSTALL_ACTION: &str = "taiki-e/install-action@";
pub(crate) const CHECKOUT_ACTION: &str = "actions/checkout@";
pub(crate) const TOOLCHAIN_ACTION: &str = "dtolnay/rust-toolchain@";

/// install-action's legal `fallback:` values, from its `action.yml`. Its `main.sh` bails on any
/// other spelling, so this rule buys the same refusal a whole CI round earlier.
const FALLBACKS: [&str; 3] = ["none", "cargo-binstall", "cargo-install"];

/// The YAML node properties and keys a line reader cannot resolve: an alias carries another node's
/// content to where no rule reads it, an anchor exists only to be aliased, a merge key splices a
/// whole mapping in, a tag re-types a value, and an explicit `?` key spreads one key over lines.
/// None is used here, so refusing them costs nothing and closes the class.
pub(crate) fn yaml_refusals(src: &str) -> Vec<(usize, String)> {
    let (owned, _) = structural(src);
    owned
        .iter()
        .enumerate()
        .filter_map(|(i, l)| unreadable_node(l).map(|why| (i + 1, why)))
        .collect()
}

fn unreadable_node(line: &str) -> Option<String> {
    let mut t = line.trim_start();
    if t.starts_with('#') {
        return None;
    }
    if let Some(i) = comment_at(t) {
        t = t[..i].trim_end();
    }
    loop {
        match t.strip_prefix('-') {
            Some(rest) if rest.is_empty() || rest.starts_with([' ', '\t']) => t = rest.trim_start(),
            _ => break,
        }
    }
    let node = |n: &str| -> Option<String> {
        let n = n.trim_start();
        let (c, rest) = (n.chars().next()?, &n[1..]);
        let prop = rest.chars().next().is_some_and(|r| !r.is_whitespace());
        match c {
            '&' if prop => Some(format!("YAML anchor `{n}`")),
            '*' if prop => Some(format!("YAML alias `{n}`")),
            '!' => Some(format!("YAML tag `{n}`")),
            '?' if rest.is_empty() || rest.starts_with([' ', '\t']) => {
                Some("an explicit `?` mapping key".to_owned())
            }
            _ => None,
        }
    };
    let why = match mapping_colon(t) {
        Some(c) => {
            let (k, v) = (&t[..c], &t[c + 1..]);
            if unquote(k.trim()) == "<<" {
                Some("a YAML merge key `<<:`".to_owned())
            } else {
                node(k).or_else(|| node(v))
            }
        }
        None => node(t),
    }?;
    Some(format!(
        "{why} cannot be read by this line reader, so no rule here would see what it carries; \
         write the value out in full"
    ))
}

/// The byte index of the `:` that makes `t` a `key: value` line: outside quotes, followed by
/// whitespace or the end.
pub(crate) fn mapping_colon(t: &str) -> Option<usize> {
    let b = t.as_bytes();
    let mut quote: Option<u8> = None;
    for i in 0..b.len() {
        match (quote, b[i]) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, c @ (b'"' | b'\'')) if i == 0 => quote = Some(c),
            (None, b':') if b.get(i + 1).is_none_or(|n| n.is_ascii_whitespace()) => return Some(i),
            _ => {}
        }
    }
    None
}

fn is_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The value after `key:` on a line that is `key: value` or `- key: value`, comment kept.
///
/// The key is unquoted before comparison: YAML lets `"uses":` mean `uses:`, and a rule that never
/// matches is a rule switched off while the file reports clean.
fn value_of<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let t = line.trim_start();
    let t = t.strip_prefix("- ").unwrap_or(t);
    let (k, v) = t.split_once(':')?;
    (unquote(k.trim()) == key).then(|| v.trim())
}

/// The key on a `key: value` line, unquoted. A rule about what a key NAMES cannot be written
/// against `value_of`, which needs the name it is looking for up front.
fn key_of(line: &str) -> Option<&str> {
    let t = line.trim_start();
    let t = t.strip_prefix("- ").unwrap_or(t);
    Some(unquote(t.split_once(':')?.0.trim()))
}

fn unquote(v: &str) -> &str {
    v.trim_matches(|c| c == '"' || c == '\'')
}

/// Where a value's trailing comment starts: the first `#` that whitespace separates from the value.
///
/// YAML's rule is WHITESPACE (spec 5.5 `s-white ::= s-space | s-tab`, 6.6 "comments must be
/// separated from other tokens by white space characters"), so the single spelling `" #"` reads a
/// tab-separated comment as part of the value — which fails OPEN where the value is then unreadable
/// and fails CLOSED where a correct declaration reds on a cause that is not the real one.
pub(crate) fn comment_at(v: &str) -> Option<usize> {
    let b = v.as_bytes();
    (0..b.len()).find(|&i| b[i] == b'#' && (i == 0 || b[i - 1].is_ascii_whitespace()))
}

/// A `uses:` value split into target and trailing comment, quotes gone.
///
/// The one place a `uses:` value is decoded. Every rule reads its target from here, because
/// dispatching on the raw value makes a quoted spelling match nothing.
fn uses_parts(value: &str) -> (&str, Option<&str>) {
    let v = value.trim();
    match comment_at(v) {
        Some(i) => (unquote(v[..i].trim()), Some(v[i + 1..].trim())),
        None => (unquote(v), None),
    }
}

/// A `uses:` value's problem, if any. `value` still carries its trailing comment.
///
/// A repository-local action carries no pin of its own; [`scan`] accepts one by READING it, so its
/// own `uses:` lines meet every rule here.
pub fn uses_problem(value: &str) -> Option<String> {
    let (target, comment) = uses_parts(value);
    if target.starts_with("./") {
        return None;
    }
    let Some((repo, rev)) = target.rsplit_once('@') else {
        return Some(format!("`{target}` names no revision"));
    };
    if repo.to_ascii_lowercase().starts_with("docker://") || !repo.contains('/') {
        return Some(format!("`{target}` is not an `owner/repo@sha` action"));
    }
    if !is_sha(rev) {
        return Some(format!(
            "`{target}` is pinned by `{rev}`, which can move; pin the full 40-hex commit SHA"
        ));
    }
    if comment.is_none_or(str::is_empty) {
        return Some(format!(
            "`{target}` carries no `# <release>` comment naming what the SHA is"
        ));
    }
    None
}

/// A `tool:` scalar's unpinned entries.
pub fn tool_problems(value: &str) -> Vec<String> {
    tool_list_problems(unquote(scalar(value)))
}

/// A `tool:` list's unpinned entries, from a scalar or a block-scalar body.
///
/// install-action's `action.yml` describes the input as a "whitespace or comma separated list" and
/// its README names line, space and tab; `main.sh`'s `normalize_comma_or_space_separated` collapses
/// whitespace around a `+` first, because `+<additional>` names rustup components rather than a
/// version. Splitting on `,` alone reads `a b@1.2.3` as one pinned token and installs `a` unpinned.
fn tool_list_problems(list: &str) -> Vec<String> {
    glue_additional(list)
        .split([',', ' ', '\t', '\n', '\r'])
        .filter(|t| !t.is_empty())
        .filter(|t| !is_exact_pin(t))
        .map(|t| format!("tool `{t}` is not pinned to an exact `@X.Y.Z`"))
        .collect()
}

/// Whitespace around a `+` removed, mirroring install-action's own `s/ *\+ */+/g`.
fn glue_additional(list: &str) -> String {
    list.split('+').map(str::trim).collect::<Vec<_>>().join("+")
}

fn is_exact_pin(tool: &str) -> bool {
    let Some((name, rev)) = tool.split_once('@') else {
        return false;
    };
    !name.is_empty() && is_exact_version(rev.split('+').next().unwrap_or(rev))
}

/// An exact `X.Y.Z`. Anything else — `26`, `26.x`, `lts/*`, `latest`, an expression, an empty value —
/// resolves to whatever was newest that day.
fn is_exact_version(v: &str) -> bool {
    v.split('.').count() == 3
        && v.split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// An input key naming the version of what an action installs.
///
/// The subject is the KEY, not the action: `version` and `<tool>-version` are the conventional
/// spellings across the setup actions, and a list of action names leaves every one it does not hold
/// unguarded, and `actions/setup-node`, `actions/setup-go` and `astral-sh/setup-uv` are three such
/// actions in this tree.
///
/// The key is folded first. GitHub uppercases a `with:` key into its `INPUT_*` variable (Context7
/// `/websites/github_en_actions`, workflow-syntax `jobs.<job_id>.steps[*].with` and metadata-syntax
/// `inputs`), so `Node-Version` reaches setup-node as `node-version` does. `_` is folded into `-`
/// for classification only: `terraform_version` is hashicorp/setup-terraform's real input name, and
/// a spelling this reads as a version key when it is not can only refuse more.
fn is_version_key(k: &str) -> bool {
    let k = k.to_ascii_lowercase().replace('_', "-");
    k == "version" || k.ends_with("-version")
}

/// A scalar with its trailing comment removed; a `WHY` beside a value must not change the value.
///
/// A value that IS a comment is an EMPTY value, and every rule here turns on that emptiness: read as
/// text, `with: # why` hides the whole mapping below it.
fn scalar(v: &str) -> &str {
    let v = v.trim();
    match comment_at(v) {
        Some(i) => v[..i].trim(),
        None => v,
    }
}

/// A container image's problem, if any. `value` still carries its trailing comment.
///
/// A tag is a pointer the registry owner can move, exactly like an action tag, so the pin is the
/// content digest. `container:` and `services.<id>.image` both take one.
fn image_problem(value: &str) -> Option<String> {
    let v = unquote(scalar(value));
    let digest = v
        .rsplit_once("@sha256:")
        .filter(|(name, d)| !name.is_empty() && d.len() == 64)
        .is_some_and(|(_, d)| d.bytes().all(|b| b.is_ascii_hexdigit()));
    (!digest).then(|| {
        format!(
            "image `{v}` is not pinned by digest; a tag can be re-pushed, so name it \
             `<image>@sha256:<64 hex>`"
        )
    })
}

/// A value the runner resolves rather than this file declaring it: `actions/runner`'s
/// `TemplateConstants.OpenExpression` is `${{`. Its result is unreadable here, and undecidable must
/// refuse.
fn is_expression(v: &str) -> bool {
    v.contains("${{")
}

/// What a `permissions:` scope may do. Ordered, so a comparison IS the widening test.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Grant {
    None,
    Read,
    Write,
}

impl Grant {
    fn parse(v: &str) -> Option<Self> {
        match unquote(scalar(v)) {
            "none" => Some(Grant::None),
            "read" => Some(Grant::Read),
            "write" => Some(Grant::Write),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Grant::None => "none",
            Grant::Read => "read",
            Grant::Write => "write",
        }
    }
}

/// One `permissions:` block: the workflow's when unindented, a job's otherwise.
struct Perms {
    line: usize,
    top_level: bool,
    /// What a scope the block does not name gets.
    unnamed: Grant,
    named: Vec<(String, Grant)>,
    /// Entries this file cannot read. Undecidable must refuse, or a spelling nobody anticipated
    /// passes as if it granted nothing.
    unreadable: Vec<String>,
}

impl Perms {
    fn of(&self, scope: &str) -> Grant {
        self.named
            .iter()
            .find(|(k, _)| k == scope)
            .map_or(self.unnamed, |(_, g)| *g)
    }

    /// Scopes this block grants beyond `outer`, as (scope, mine, theirs).
    fn widenings(&self, outer: &Perms) -> Vec<(String, Grant, Grant)> {
        let mut out = Vec::new();
        if self.unnamed > outer.unnamed {
            out.push((
                "every unnamed scope".to_owned(),
                self.unnamed,
                outer.unnamed,
            ));
        }
        for (scope, g) in &self.named {
            let theirs = outer.of(scope);
            if *g > theirs {
                out.push((scope.clone(), *g, theirs));
            }
        }
        out
    }
}

/// Every `permissions:` in the file, at every level, in source order.
///
/// A job-level block below a workflow-level one is the escalation this rule exists to catch, so
/// reading only the first occurrence would leave the guard blind to it.
fn permission_blocks(lines: &[&str]) -> Vec<Perms> {
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let Some(rest) = value_of(line, "permissions") else {
            continue;
        };
        let at = indent(line);
        let shorthand = unquote(scalar(rest));
        let mut p = Perms {
            line: i + 1,
            top_level: at == 0,
            unnamed: Grant::None,
            named: Vec::new(),
            unreadable: Vec::new(),
        };
        match shorthand {
            "read-all" => p.unnamed = Grant::Read,
            "write-all" => p.unnamed = Grant::Write,
            "{}" => {}
            // A mapping leaves every scope it does not name at `none`.
            "" => {
                for l in &lines[i + 1..] {
                    if !significant(l) {
                        continue;
                    }
                    if indent(l) <= at {
                        break;
                    }
                    match l
                        .split_once(':')
                        .map(|(k, v)| (unquote(k.trim()), Grant::parse(v)))
                    {
                        Some((k, Some(g))) => p.named.push((k.to_owned(), g)),
                        _ => p.unreadable.push(l.trim().to_owned()),
                    }
                }
            }
            other => p.unreadable.push(other.to_owned()),
        }
        out.push(p);
    }
    out
}

fn permission_problems(file: &str, lines: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let blocks = permission_blocks(lines);
    for p in &blocks {
        for u in &p.unreadable {
            out.push(format!(
                "{file}:{}: `permissions:` entry `{u}` is neither read, write nor none",
                p.line
            ));
        }
    }
    let Some(top) = blocks.iter().find(|p| p.top_level) else {
        out.push(format!(
            "{file}: no top-level `permissions:`; the token would get the repository default"
        ));
        return out;
    };
    // The property is the AUTHORITY, not the spelling: `{}` and an explicit read-only mapping are
    // both narrower than `read-all`, and refusing them refuses a tighter token than the rule asks
    // for.
    if let Some(allowed) = writable(file) {
        let mut writes: Vec<&str> = Vec::new();
        if top.unnamed == Grant::Write {
            writes.push("every unnamed scope");
        }
        writes.extend(
            top.named
                .iter()
                .filter(|(k, g)| *g == Grant::Write && !allowed.contains(&k.as_str()))
                .map(|(k, _)| k.as_str()),
        );
        if !writes.is_empty() {
            out.push(match allowed {
                [] => format!(
                    "{file}:{}: a check-only workflow's token must hold no write scope, found `{}`",
                    top.line,
                    writes.join(", ")
                ),
                _ => format!(
                    "{file}:{}: this workflow may write only `{}`, found `{}`",
                    top.line,
                    allowed.join("`, `"),
                    writes.join(", ")
                ),
            });
        }
    }
    for p in blocks.iter().filter(|p| !p.top_level) {
        for (scope, mine, theirs) in p.widenings(top) {
            out.push(format!(
                "{file}:{}: a job widens `{scope}` to `{}` over the workflow's `{}`; a job may \
                 narrow its token, never widen it",
                p.line,
                mine.as_str(),
                theirs.as_str()
            ));
        }
    }
    out
}

fn indent(l: &str) -> usize {
    l.len() - l.trim_start().len()
}

fn significant(l: &str) -> bool {
    !l.trim().is_empty() && !l.trim_start().starts_with('#')
}

/// A `key: |`, `key: >-` or `key: |2` header, whose body is text rather than YAML.
fn opens_block_scalar(line: &str) -> bool {
    let t = line.trim_start();
    if t.starts_with('#') {
        return false;
    }
    let Some((_, v)) = t.strip_prefix("- ").unwrap_or(t).split_once(':') else {
        return false;
    };
    let Some(rest) = v.trim().strip_prefix(['|', '>']) else {
        return false;
    };
    scalar(rest)
        .chars()
        .all(|c| c == '+' || c == '-' || c.is_ascii_digit())
}

/// The file with every block-scalar BODY blanked, plus those bodies kept by header line index.
///
/// A `run:` script is data, not YAML: a shell line may spell `uses:`, `permissions:` or `- {`, and a
/// reader scanning it reports a declaration nobody made. Blanking keeps every indent rule below
/// working unchanged, because a blank line is already insignificant to all of them. A body is still
/// kept, because `tool: |` is install-action's own README spelling and the list lives in it — and a
/// body joined by spaces is exactly what that action's whitespace split then reads.
fn structural(src: &str) -> (Vec<String>, HashMap<usize, String>) {
    let mut out: Vec<String> = Vec::new();
    let mut bodies: HashMap<usize, String> = HashMap::new();
    let mut open: Option<(usize, usize)> = None;
    for line in src.lines() {
        if let Some((header, at)) = open {
            if line.trim().is_empty() || indent(line) > at {
                let body = bodies.entry(header).or_default();
                body.push_str(line.trim());
                body.push(' ');
                out.push(String::new());
                continue;
            }
            open = None;
        }
        if opens_block_scalar(line) {
            open = Some((out.len(), indent(line)));
        }
        out.push(line.to_owned());
    }
    (out, bodies)
}

/// A sequence item line. A bare `-` opens an item whose keys start on the next line, so a reader
/// anchored on `"- "` walks back past it into the previous item and reads ITS keys.
fn is_item(line: &str) -> bool {
    let t = line.trim_start();
    t == "-" || t.starts_with("- ")
}

/// Whether a flow collection could carry a mapping KEY — the thing every rule here reads on its own
/// line. One left OPEN on this line carries the lines below it past every rule, and only an empty
/// collection carries nothing.
///
/// A flow MAPPING is keys by definition, so its arm asks nothing about bytes. A flow SEQUENCE carries
/// one only through a nested mapping or YAML's single-pair compact notation (spec 7.4.1), which is the
/// one place a `:` test belongs.
fn hides_a_key(flow: &str) -> bool {
    let flow = flow.trim();
    if let Some(inner) = flow.strip_prefix('{').and_then(|b| b.strip_suffix('}')) {
        return !inner.trim().is_empty();
    }
    let Some(inner) = flow.strip_prefix('[').and_then(|b| b.strip_suffix(']')) else {
        return true;
    };
    let b = inner.as_bytes();
    inner.contains('{') || (0..b.len()).any(|i| b[i] == b':' && maps_in_flow(b, i))
}

/// Whether the `:` at `b[i]` inside a flow sequence is a mapping indicator.
///
/// Two spec rules, and reading only the first is what lets `["uses":"x@v4"]` through: `:` indicates a
/// mapping when it ends the scalar or is followed by space or a flow indicator (7.3.3), AND it may
/// follow a JSON-like — quoted — key with no separation at all (7.4.2, `c-ns-flow-map-adjacent-value`).
/// A `://` inside a plain scalar satisfies neither.
fn maps_in_flow(b: &[u8], i: usize) -> bool {
    matches!(
        b.get(i + 1),
        None | Some(b' ' | b'\t' | b',' | b'[' | b']' | b'{' | b'}')
    ) || (i > 0 && matches!(b[i - 1], b'"' | b'\''))
}

/// A flow collection that could carry a mapping key.
///
/// `- {uses: x}` and `with: {tool: y}` put a whole mapping on one line, and this file reads lines.
/// The subject is STRUCTURE, not a list of keys: a job id and a composite's `runs:` are names the
/// user chooses, so no list can hold them, and either one carries an unpinned tag past every rule
/// below.
fn flow_problem(line: &str) -> Option<&'static str> {
    let t = line.trim_start();
    if t.starts_with('#') {
        return None;
    }
    let body = t.strip_prefix("- ").unwrap_or(t).trim_start();
    if body.starts_with(['{', '[']) {
        return hides_a_key(scalar(body)).then_some(
            "a flow-style collection hides its keys from a line reader; write it in block style",
        );
    }
    let v = scalar(body.split_once(':')?.1);
    (v.starts_with(['{', '[']) && hides_a_key(v)).then_some(
        "a flow-style value hides its keys from a line reader; write the mapping in block style",
    )
}

/// The line range of the step holding line `at`: its `- ` item line to the next line at or above
/// that item's indent.
fn step_range(lines: &[&str], at: usize) -> Option<(usize, usize)> {
    let start = (0..=at).rev().find(|&i| is_item(lines[i]))?;
    let item = indent(lines[start]);
    let end = (start + 1..lines.len())
        .find(|&i| significant(lines[i]) && indent(lines[i]) <= item)
        .unwrap_or(lines.len());
    Some((start, end))
}

/// The whole step block holding line `at`, each line trimmed of its indent and `- ` marker.
fn step_block(lines: &[&str], at: usize) -> Vec<String> {
    let Some((start, end)) = step_range(lines, at) else {
        return Vec::new();
    };
    lines[start..end]
        .iter()
        .map(|l| {
            let t = l.trim_start();
            t.strip_prefix("- ").unwrap_or(t).trim_end().to_owned()
        })
        .collect()
}

/// The lines of the step's `with:` mapping. GitHub reads an action's inputs nowhere else, so a
/// guard that scans the whole step accepts a key the runner ignores — and then reports green while
/// the action runs on its defaults. Indices, not text, because an input's value may continue into a
/// block-scalar body this reader blanked.
fn with_lines(lines: &[&str], at: usize) -> Vec<usize> {
    let Some((start, end)) = step_range(lines, at) else {
        return Vec::new();
    };
    let Some(w) = (start..end).find(|&i| {
        value_of(lines[i], "with")
            .map(scalar)
            .is_some_and(str::is_empty)
    }) else {
        return Vec::new();
    };
    let at_w = indent(lines[w]);
    (w + 1..end)
        .take_while(|&i| !significant(lines[i]) || indent(lines[i]) > at_w)
        .collect()
}

/// The contiguous comment lines directly above the step holding line `at`, at the step's own
/// indent: where a multi-line WHY sits, ahead of the step it explains.
///
/// The indent test is the rule. A comment indented deeper sits INSIDE the step above, so taking it
/// lets a neighbour's WHY answer for this step.
fn step_preamble(lines: &[&str], at: usize) -> Vec<String> {
    let Some((start, _)) = step_range(lines, at) else {
        return Vec::new();
    };
    let item = indent(lines[start]);
    let first = (0..start)
        .rev()
        .take_while(|&i| lines[i].trim_start().starts_with('#') && indent(lines[i]) == item)
        .last()
        .unwrap_or(start);
    lines[first..start]
        .iter()
        .map(|l| l.trim().to_owned())
        .collect()
}

/// Problems in one workflow or action file. `toolchain` is `rust-toolchain.toml`'s channel.
pub fn problems(file: &str, src: &str, toolchain: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (owned, bodies) = structural(src);
    let lines: Vec<&str> = owned.iter().map(String::as_str).collect();
    for (i, line) in lines.iter().enumerate() {
        let at = format!("{file}:{}", i + 1);
        if line.trim_start().starts_with('#') {
            continue;
        }
        if let Some(p) = flow_problem(line) {
            out.push(format!("{at}: {p}"));
        }
        if let Some(p) = unreadable_node(line) {
            out.push(format!("{at}: {p}"));
        }
        // `container:` is a scalar image or a mapping whose `image:` is checked on its own line;
        // `services.<id>.image` is that same key.
        let image = match key_of(line) {
            Some("container") => value_of(line, "container").filter(|v| !scalar(v).is_empty()),
            Some("image") => value_of(line, "image"),
            _ => None,
        };
        if let Some(p) = image.and_then(image_problem) {
            out.push(format!("{at}: {p}"));
        }
        if let Some(v) = value_of(line, "uses") {
            if let Some(p) = uses_problem(v) {
                out.push(format!("{at}: {p}"));
            }
            let (target, _) = uses_parts(v);
            // GitHub resolves an action name case-insensitively, so `Actions/Checkout` runs the
            // same code; dispatching on the written case switches every rule below off.
            let target = target.to_ascii_lowercase();
            let block = step_block(&lines, i);
            let with = with_lines(&lines, i);
            // GitHub reads an action's inputs under `with:` and nowhere else, so a key beside it
            // satisfies a presence scan while the action runs on its default.
            let input = |k: &str| {
                with.iter()
                    .find_map(|&l| value_of(lines[l], k).map(|v| (l, v)))
            };
            let stray = |k: &str| block.iter().any(|l| value_of(l, k).is_some());
            let misplaced = |k: &str| {
                format!(
                    "{at}: `{k}:` is declared outside `with:`, where the runner never reads it; \
                     the action then uses its default"
                )
            };

            // Every action that installs a version, not the three this file happens to name.
            for &l in &with {
                let Some(k) = key_of(lines[l]).filter(|k| is_version_key(k)) else {
                    continue;
                };
                let v = unquote(scalar(value_of(lines[l], k).unwrap_or("")));
                if !is_exact_version(v) {
                    out.push(format!(
                        "{at}: `{k}: {v}` is not an exact `X.Y.Z`; an action installs whatever that \
                         resolves to on the day it runs"
                    ));
                }
            }

            if target.starts_with(CHECKOUT_ACTION) {
                // `src/input-helper.ts` reads
                // `(getInput('persist-credentials') || 'false').toUpperCase() === 'TRUE'`, so only
                // a case-insensitive `true` persists; `action.yml` defaults the input to `true`,
                // which is why an absent declaration is the dangerous one.
                match input("persist-credentials").map(|(_, v)| unquote(scalar(v))) {
                    Some(v) if is_expression(v) => out.push(format!(
                        "{at}: `persist-credentials: {v}` resolves on the runner, so it is no \
                         proven `false`; declare the literal"
                    )),
                    Some(v) if !v.eq_ignore_ascii_case("true") => {}
                    Some(v) => out.push(format!(
                        "{at}: `persist-credentials: {v}` leaves the token in .git/config for \
                         every later step; declare `false`"
                    )),
                    None if stray("persist-credentials") => {
                        out.push(misplaced("persist-credentials"))
                    }
                    None => out.push(format!(
                        "{at}: checkout without `persist-credentials: false` leaves the token in \
                         .git/config for every later step"
                    )),
                }
            }
            if target.starts_with(TOOLCHAIN_ACTION) {
                match input("toolchain").map(|(_, v)| unquote(scalar(v))) {
                    Some(t) if t == toolchain => {}
                    Some(t) => out.push(format!(
                        "{at}: installs Rust `{t}`, but rust-toolchain.toml pins `{toolchain}`"
                    )),
                    None if stray("toolchain") => out.push(misplaced("toolchain")),
                    None => out.push(format!(
                        "{at}: names no `toolchain:`; install rust-toolchain.toml's `{toolchain}`"
                    )),
                }
            }
            if target.starts_with(INSTALL_ACTION) {
                match input("tool") {
                    Some((l, _)) if opens_block_scalar(lines[l]) => {
                        let body = bodies.get(&l).map_or("", String::as_str);
                        match body.trim().is_empty() {
                            true => out.push(format!("{at}: install-action names no `tool:`")),
                            false => out.extend(
                                tool_list_problems(body)
                                    .into_iter()
                                    .map(|p| format!("{at}: {p}")),
                            ),
                        }
                    }
                    Some((_, v)) => match unquote(scalar(v)).is_empty() {
                        true => out.push(format!("{at}: install-action names no `tool:`")),
                        false => {
                            out.extend(tool_problems(v).into_iter().map(|p| format!("{at}: {p}")))
                        }
                    },
                    None if stray("tool") => out.push(misplaced("tool")),
                    None => out.push(format!("{at}: install-action names no `tool:`")),
                }

                // A WHY is bound to the fallback by POSITION — the trailing comment on its own
                // line — or by NAME on ONE comment line. Joining the two across a block accepts a
                // WHY about the pin sitting above an unrelated line that says `fallback`, which is
                // the whole-step weakness one level in. Line level is as far as a substring oracle
                // reaches honestly.
                let preamble = step_preamble(&lines, i);
                let explained = |raw: &str, f: &str| {
                    comment_at(raw).is_some_and(|i| raw[i..].contains("WHY"))
                        || preamble
                            .iter()
                            .any(|l| l.contains("WHY") && (l.contains("fallback") || l.contains(f)))
                };
                // Defaulted, the fallback installs a manifest-miss through cargo-binstall and
                // hands it the job token, so the `@version` beside it stops being the pin.
                match input("fallback").map(|(_, raw)| raw) {
                    Some(raw) => {
                        let f = unquote(scalar(raw));
                        if !FALLBACKS.contains(&f) {
                            out.push(format!(
                                "{at}: `fallback: {f}` is none of {}; install-action bails on it, \
                                 so the job dies on the runner instead of here",
                                FALLBACKS.join(", ")
                            ));
                        } else if f != "none" && !explained(raw, f) {
                            out.push(format!(
                                "{at}: `fallback: {f}` carries no WHY naming it; a fallback other \
                                 than `none` installs outside the pinned manifest, so its reason \
                                 goes on the `fallback:` line, or on ONE comment line above the \
                                 step that says WHY and names `fallback` or `{f}`"
                            ));
                        }
                    }
                    None if stray("fallback") => out.push(misplaced("fallback")),
                    None => out.push(format!(
                        "{at}: install-action names no `fallback:`; declare `none`, or the \
                         fallback it needs with a WHY"
                    )),
                }
            }
        }
    }
    if file.starts_with(".github/workflows/") {
        out.extend(permission_problems(file, &lines));
    }
    out
}

/// `rust-toolchain.toml`'s exact channel; a floating one is itself a problem.
pub fn pinned_channel(root: &Path) -> Result<String> {
    let path = root.join("rust-toolchain.toml");
    let text = std::fs::read_to_string(&path).with_context(|| format!("{}", path.display()))?;
    let v: toml::Value = toml::from_str(&text).with_context(|| format!("{}", path.display()))?;
    let channel = v
        .get("toolchain")
        .and_then(|t| t.get("channel"))
        .and_then(|c| c.as_str())
        .with_context(|| format!("{}: no [toolchain] channel", path.display()))?;
    if channel.split('.').count() != 3
        || !channel
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    {
        bail!(
            "rust-toolchain.toml: channel `{channel}` floats; pin an exact release such as 1.99.0"
        );
    }
    Ok(channel.to_owned())
}

/// Where the scan starts, before it follows any reference: every YAML file under `.github/`, at any
/// depth — a composite nested below `.github/actions/<name>/` is a manifest like the rest, and a
/// file no rule is about still owes the unreadable-construct refusal. `DirEntry::file_type` does not
/// follow a symlink, so a linked directory cannot loop the walk.
fn files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut out = workflow_files(root)?;
    yaml_under(&root.join(".github"), &mut out)?;
    out.sort();
    out.dedup();
    Ok(out)
}

/// Every file GitHub loads as a workflow, sorted.
///
/// The DIRECTORY is the subject. A constant naming the workflows a check reads cannot see the file
/// somebody adds tomorrow, and that file runs on the next push.
pub fn workflow_files(root: &Path) -> Result<Vec<PathBuf>> {
    let wf = root.join(".github/workflows");
    let mut out = Vec::new();
    for e in std::fs::read_dir(&wf).with_context(|| format!("{}", wf.display()))? {
        let p = e?.path();
        if p.extension().is_some_and(|x| x == "yml" || x == "yaml") {
            out.push(p);
        }
    }
    out.sort();
    Ok(out)
}

fn yaml_under(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for e in std::fs::read_dir(dir).with_context(|| format!("{}", dir.display()))? {
        let e = e?;
        let p = e.path();
        if e.file_type()?.is_dir() {
            yaml_under(&p, out)?;
        } else if p.extension().is_some_and(|x| x == "yml" || x == "yaml") {
            out.push(p);
        }
    }
    Ok(())
}

/// Whether `p` is a file GitHub loads as a workflow: directly inside `.github/workflows/`.
fn is_workflow(root: &Path, p: &Path) -> bool {
    p.parent() == Some(root.join(".github/workflows").as_path())
        && p.extension().is_some_and(|x| x == "yml" || x == "yaml")
}

/// The job-level `jobs.<id>.uses:` targets in a workflow, by line: the only place GitHub reads a
/// reusable-workflow call. A `uses:` key anywhere else — under `env:`, in a step, in an action
/// manifest — calls nothing, so it can account for nothing.
///
/// The `jobs` key must be the exact bare `jobs:`. Any other spelling finds no calls here, which
/// leaves the callee unaccounted rather than excused; `workflow_drift` refuses that spelling.
fn job_calls(src: &str) -> Vec<(usize, String)> {
    let (owned, _) = structural(src);
    let lines: Vec<&str> = owned.iter().map(String::as_str).collect();
    let is_jobs = |l: &str| {
        let t = match comment_at(l) {
            Some(i) => l[..i].trim_end(),
            None => l.trim_end(),
        };
        t == "jobs:"
    };
    let Some(start) = lines.iter().position(|l| is_jobs(l)) else {
        return Vec::new();
    };
    let body: Vec<usize> = (start + 1..lines.len())
        .take_while(|&i| !significant(lines[i]) || indent(lines[i]) > 0)
        .filter(|&i| significant(lines[i]))
        .collect();
    let Some(&first) = body.first() else {
        return Vec::new();
    };
    let ji = indent(lines[first]);
    let mut out = Vec::new();
    let mut ki: Option<usize> = None;
    for &i in &body {
        let at = indent(lines[i]);
        if at == ji {
            ki = None;
            continue;
        }
        let k = *ki.get_or_insert(at);
        if at == k
            && !is_item(lines[i])
            && let Some(v) = value_of(lines[i], "uses")
        {
            out.push((i + 1, uses_parts(v).0.to_owned()));
        }
    }
    out
}

/// Each job-level call in `src`: its target, and the 0-based line range of the calling job.
fn call_jobs(src: &str) -> Vec<(String, std::ops::Range<usize>)> {
    let (owned, _) = structural(src);
    let lines: Vec<&str> = owned.iter().map(String::as_str).collect();
    let Some(start) = lines.iter().position(|l| {
        let t = match comment_at(l) {
            Some(i) => l[..i].trim_end(),
            None => l.trim_end(),
        };
        t == "jobs:"
    }) else {
        return Vec::new();
    };
    let body: Vec<usize> = (start + 1..lines.len())
        .take_while(|&i| !significant(lines[i]) || indent(lines[i]) > 0)
        .filter(|&i| significant(lines[i]))
        .collect();
    let Some(&first) = body.first() else {
        return Vec::new();
    };
    let ji = indent(lines[first]);
    let heads: Vec<usize> = body
        .iter()
        .copied()
        .filter(|&i| indent(lines[i]) == ji)
        .collect();
    // The job runs from its head to the next head; the last runs to the end of the file, since no
    // job-level line follows the `jobs:` block.
    job_calls(src)
        .into_iter()
        .filter_map(|(line, target)| {
            let at = line - 1;
            let head = heads.iter().copied().rfind(|&h| h < at)?;
            let next = heads
                .iter()
                .copied()
                .find(|&h| h > at)
                .unwrap_or(lines.len());
            Some((target, head..next))
        })
        .collect()
}

/// Where the reusable workflow `callee` asks for a wider token than the job in `caller` that
/// calls it grants. GitHub lets a called workflow keep or narrow its caller's token, never widen
/// it, and fails the caller's run before it starts otherwise (Context7
/// `/websites/github_en_actions`, "Access and permissions for nested workflows"). The caller's
/// grant is the calling job's `permissions:`, else the caller workflow's; every block in the
/// callee, at any level, must fit inside it.
pub(crate) fn call_permission_problems(
    caller: &str,
    caller_src: &str,
    callee: &str,
    callee_src: &str,
) -> Vec<String> {
    let (caller_owned, _) = structural(caller_src);
    let caller_lines: Vec<&str> = caller_owned.iter().map(String::as_str).collect();
    let caller_blocks = permission_blocks(&caller_lines);
    let (callee_owned, _) = structural(callee_src);
    let callee_lines: Vec<&str> = callee_owned.iter().map(String::as_str).collect();
    let callee_blocks = permission_blocks(&callee_lines);
    let mut out = Vec::new();
    for (target, span) in call_jobs(caller_src) {
        if target.strip_prefix("./") != Some(callee) {
            continue;
        }
        let grant = caller_blocks
            .iter()
            .find(|p| !p.top_level && span.contains(&(p.line - 1)))
            .or_else(|| caller_blocks.iter().find(|p| p.top_level));
        let Some(grant) = grant else {
            out.push(format!(
                "{callee}: {caller}:{} calls it with the repository's default token, which this \
                 check cannot read; give the calling job a `permissions:`",
                span.start + 1
            ));
            continue;
        };
        for p in &callee_blocks {
            for (scope, mine, theirs) in p.widenings(grant) {
                out.push(format!(
                    "{callee}:{}: asks `{scope}: {}`, wider than the `{}` {caller}:{} grants the \
                     job that calls it; a called workflow may keep or narrow its caller's token, \
                     never widen it",
                    p.line,
                    mine.as_str(),
                    theirs.as_str(),
                    grant.line
                ));
            }
        }
    }
    out
}

/// The `uses: ./…` targets in `src`, by line. Block-scalar bodies are blanked first, because a `run:`
/// script naming one declares no step.
fn local_uses(src: &str) -> Vec<(usize, String)> {
    let (owned, _) = structural(src);
    owned
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let (target, _) = uses_parts(value_of(l, "uses")?);
            target.starts_with("./").then(|| (i + 1, target.to_owned()))
        })
        .collect()
}

/// The file a `uses: ./…` names, `None` when nothing readable stands there.
///
/// Two shapes GitHub documents, not one: a DIRECTORY holding an action manifest, and a same-repo
/// reusable WORKFLOW (`./.github/workflows/x.yml`), which runs at the caller's own commit. Refusing
/// the second names a cause that is not true: the file is already in this scan's queue.
fn local_target(root: &Path, target: &str) -> Option<PathBuf> {
    let rel = target.trim_start_matches("./").trim_end_matches('/');
    if rel.is_empty() || rel.split('/').any(|s| s == "." || s == "..") {
        return None;
    }
    let direct = root.join(rel);
    if direct
        .extension()
        .is_some_and(|x| x == "yml" || x == "yaml")
    {
        return direct.is_file().then_some(direct);
    }
    ["action.yml", "action.yaml"]
        .iter()
        .map(|n| root.join(rel).join(n))
        .find(|p| p.is_file())
}

/// Every problem in `root`, and how many files were read to find them.
///
/// A local action is accepted by being READ — its own `uses:` lines owe every rule here — so the scan
/// closes over `uses: ./…`. No directory walk can stand in for that: a composite may live anywhere in
/// the repository, and one whose manifest is unreadable is a problem rather than a pass.
pub(crate) fn scan(root: &Path, toolchain: &str) -> Result<(usize, Vec<String>)> {
    let mut all = Vec::new();
    let mut queue = files(root)?;
    let mut seen: BTreeSet<PathBuf> = queue.iter().cloned().collect();
    let mut calls: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut read = 0;
    while read < queue.len() {
        let path = queue[read].clone();
        read += 1;
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let src = std::fs::read_to_string(&path).with_context(|| format!("reading {rel}"))?;
        all.extend(problems(&rel, &src, toolchain));
        if is_workflow(root, &path) {
            calls.extend(
                job_calls(&src)
                    .into_iter()
                    .filter_map(|(_, t)| local_target(root, &t))
                    // A self-call needs no filter: accounting flows only outward from a root, so
                    // an edge from an unaccounted file to itself can never reach it.
                    .filter(|callee| is_workflow(root, callee))
                    .map(|callee| (path.clone(), callee)),
            );
        }
        for (line, target) in local_uses(&src) {
            match local_target(root, &target) {
                Some(p) => {
                    if seen.insert(p.clone()) {
                        queue.push(p);
                    }
                }
                None => all.push(format!(
                    "{rel}:{line}: `uses: {target}` names no action manifest and no reusable \
                     workflow this check can read, so its own pins go unchecked"
                )),
            }
        }
    }
    all.extend(unaccounted(root, &queue[..read], &calls));
    // Once per pair: the check already reads every call from caller to callee.
    let pairs: BTreeSet<&(PathBuf, PathBuf)> = calls.iter().collect();
    for (caller, callee) in pairs {
        let rel = |p: &Path| {
            p.strip_prefix(root)
                .unwrap_or(p)
                .to_string_lossy()
                .replace('\\', "/")
        };
        let text =
            |p: &Path| std::fs::read_to_string(p).with_context(|| format!("reading {}", rel(p)));
        all.extend(call_permission_problems(
            &rel(caller),
            &text(caller)?,
            &rel(callee),
            &text(callee)?,
        ));
    }
    Ok((read, all))
}

/// Workflow files no entry point, no publishing rule and no accounted caller accounts for.
///
/// GitHub runs every file in `.github/workflows/`, so a new one runs whatever it likes — `write-all`,
/// arbitrary `run:` steps — outside every entry point. The accounting is what makes that loud: a file
/// is known because `ci_job::JOBS` registers a job in it, because it publishes, or because a
/// workflow ALREADY ACCOUNTED FOR calls it as a reusable workflow. Accounting flows only outward
/// from those roots, so a file calling itself, or a ring of files calling each other, earns none.
fn unaccounted(root: &Path, scanned: &[PathBuf], calls: &[(PathBuf, PathBuf)]) -> Vec<String> {
    let rel = |p: &Path| {
        p.strip_prefix(root)
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let workflows: Vec<&PathBuf> = scanned.iter().filter(|p| is_workflow(root, p)).collect();
    let mut accounted: BTreeSet<&PathBuf> = workflows
        .iter()
        .copied()
        .filter(|p| {
            let r = rel(p);
            publishes(&r) || JOBS.iter().any(|j| j.workflow == r)
        })
        .collect();
    loop {
        let reached: Vec<&PathBuf> = calls
            .iter()
            .filter(|(caller, callee)| accounted.contains(caller) && !accounted.contains(callee))
            .map(|(_, callee)| callee)
            .collect();
        if reached.is_empty() {
            break;
        }
        accounted.extend(reached);
    }
    workflows
        .into_iter()
        .filter(|p| !accounted.contains(p))
        .map(|p| {
            format!(
                "{}: no `ci-job` entry point in xtask/src/ci_job.rs names this workflow, and no \
                 accounted workflow calls it as a job-level `uses:`; GitHub runs it anyway, so \
                 register its jobs there",
                rel(p)
            )
        })
        .collect()
}

pub fn check(root: &Path) -> Result<()> {
    let toolchain = pinned_channel(root)?;
    let (read, all) = scan(root, &toolchain)?;
    if all.is_empty() {
        println!(
            "action pins: {read} file(s); every action by SHA, every tool exact, Rust {toolchain}"
        );
        return Ok(());
    }
    eprintln!("\x1b[31maction pins: {} problem(s):\x1b[0m", all.len());
    for p in &all {
        eprintln!("  {p}");
    }
    bail!("{} action pin problem(s), listed above", all.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ci_job::CI_WORKFLOW;

    const SHA: &str = "3d3c42e5aac5ba805825da76410c181273ba90b1";

    fn wf(body: &str) -> String {
        format!("name: x\npermissions: read-all\njobs:\n    a:\n        steps:\n{body}")
    }

    fn of(body: &str) -> Vec<String> {
        problems(CI_WORKFLOW, &wf(body), "1.99.0")
    }

    #[test]
    fn the_real_tree_conforms() {
        check(&crate::workspace_root().unwrap()).unwrap();
    }

    #[test]
    fn a_sha_with_its_release_passes_and_a_local_action_needs_none() {
        assert_eq!(uses_problem(&format!("foo/bar@{SHA} # v1.2.3")), None);
        assert_eq!(uses_problem("./.github/actions/x"), None);
    }

    #[test]
    fn a_tag_a_branch_or_a_short_sha_is_red() {
        for v in [
            "foo/bar@v4",
            "dtolnay/rust-toolchain@stable",
            "foo/bar@3d3c42e5",
        ] {
            assert!(
                uses_problem(v).is_some_and(|p| p.contains("can move")),
                "{v}"
            );
        }
        assert!(uses_problem("foo/bar").is_some());
        assert!(uses_problem("docker://alpine@sha256:abc").is_some());
    }

    #[test]
    fn a_sha_without_its_release_comment_is_red() {
        assert!(uses_problem(SHA).is_some());
        assert!(uses_problem(&format!("foo/bar@{SHA}")).is_some_and(|p| p.contains("# <release>")));
    }

    #[test]
    fn tools_must_carry_an_exact_version() {
        assert!(tool_problems("cargo-nextest@0.9.145,cargo-llvm-cov@0.9.1").is_empty());
        let p = tool_problems("cargo-nextest,cargo-llvm-cov@0.9,osv-scanner@latest");
        assert_eq!(p.len(), 3, "{p:?}");
    }

    #[test]
    fn a_checkout_that_persists_credentials_is_red() {
        let ok = format!(
            "            - name: Checkout\n              uses: actions/checkout@{SHA} # v7.0.1\n              \
             with:\n                  persist-credentials: false\n"
        );
        assert!(of(&ok).is_empty(), "{:?}", of(&ok));
        let bad = format!(
            "            - name: Checkout\n              uses: actions/checkout@{SHA} # v7.0.1\n\n            \
             - name: Other\n              run: echo\n              with:\n                  \
             persist-credentials: false\n"
        );
        assert!(
            of(&bad).iter().any(|p| p.contains("persist-credentials")),
            "{:?}",
            of(&bad)
        );
    }

    #[test]
    fn a_toolchain_other_than_the_pinned_one_is_red() {
        let step = |t: &str| {
            format!(
                "            - uses: dtolnay/rust-toolchain@{SHA} # master\n              with:\n{t}"
            )
        };
        assert!(of(&step("                  toolchain: 1.99.0\n")).is_empty());
        assert!(
            of(&step("                  toolchain: stable\n"))
                .iter()
                .any(|p| p.contains("pins `1.99.0`"))
        );
        assert!(
            of(&step("                  components: clippy\n"))
                .iter()
                .any(|p| p.contains("names no `toolchain:`"))
        );
    }

    #[test]
    fn an_unpinned_install_is_red() {
        let body = format!(
            "            - uses: taiki-e/install-action@{SHA} # v2\n              with:\n                  \
             tool: cargo-nextest\n"
        );
        assert!(
            of(&body).iter().any(|p| p.contains("`cargo-nextest`")),
            "{:?}",
            of(&body)
        );
    }

    /// A step whose `with:` holds `tool:` plus whatever `extra` adds, and `lead` above it.
    fn install(lead: &str, extra: &str) -> String {
        format!(
            "{lead}            - uses: taiki-e/install-action@{SHA} # v2.87.17\n              \
             with:\n                  tool: cargo-nextest@0.9.145\n{extra}"
        )
    }

    fn red(body: &str, needle: &str) {
        let p = of(body);
        assert!(p.iter().any(|m| m.contains(needle)), "{body}\n{p:?}");
    }

    #[test]
    fn an_install_leaving_the_fallback_to_its_default_is_red() {
        red(&install("", ""), "no `fallback:`");
        assert!(of(&install("", "                  fallback: none\n")).is_empty());
    }

    /// The shape a presence-only scan accepts: GitHub reads inputs only under `with:`, so a key
    /// beside it satisfies the guard while the action runs on its defaults. Every input rule owes
    /// this, not just the one it was first found on.
    #[test]
    fn an_input_declared_outside_with_is_red() {
        // `fallback:` beside `with:`, not inside it.
        red(
            &format!(
                "            - uses: taiki-e/install-action@{SHA} # v2.87.17\n              \
                 fallback: none\n              with:\n                  \
                 tool: cargo-nextest@0.9.145\n"
            ),
            "`fallback:` is declared outside `with:`",
        );
        // The same for the tool list the pin lives in.
        red(
            &format!(
                "            - uses: taiki-e/install-action@{SHA} # v2.87.17\n              \
                 tool: cargo-nextest@0.9.145\n              with:\n                  \
                 fallback: none\n"
            ),
            "`tool:` is declared outside `with:`",
        );
        // The checkout runs WITH credentials persisted, and a step-wide scan reports it clean.
        for q in ["", "\"", "'"] {
            red(
                &format!(
                    "            - uses: actions/checkout@{SHA} # v7.0.1\n              \
                     persist-credentials: {q}false{q}\n"
                ),
                "`persist-credentials:` is declared outside `with:`",
            );
        }
        // And the toolchain: the job then builds on whatever the action defaults to.
        red(
            &format!(
                "            - uses: dtolnay/rust-toolchain@{SHA} # master\n              \
                 toolchain: 1.99.0\n"
            ),
            "`toolchain:` is declared outside `with:`",
        );
    }

    /// GitHub resolves an action name case-insensitively, so this spelling runs the same code.
    #[test]
    fn a_case_variant_reaches_every_rule_its_lowercase_spelling_does() {
        red(
            &format!("            - uses: Actions/Checkout@{SHA} # v7.0.1\n"),
            "persist-credentials",
        );
        red(
            &format!(
                "            - uses: DTolnay/Rust-Toolchain@{SHA} # master\n              \
                 with:\n                  toolchain: stable\n"
            ),
            "pins `1.99.0`",
        );
        red(
            &format!(
                "            - uses: Taiki-E/Install-Action@{SHA} # v2.87.17\n              \
                 with:\n                  tool: cargo-nextest@0.9.145\n"
            ),
            "no `fallback:`",
        );
        // A SHA is a SHA in either case, and calling one movable is a false red.
        assert_eq!(
            uses_problem(&format!("foo/bar@{} # v1.2.3", SHA.to_uppercase())),
            None
        );
    }

    /// One line, a whole mapping. Every rule below reads lines, so this spelling carries their
    /// subject past all of them — and a line reader cannot decide it.
    #[test]
    fn a_flow_style_collection_is_refused() {
        for body in [
            format!("            - {{uses: actions/checkout@{SHA}}}\n"),
            format!(
                "            - uses: taiki-e/install-action@{SHA} # v2.87.17\n              \
                 with: {{tool: cargo-nextest@0.9.145, fallback: none}}\n"
            ),
        ] {
            red(&body, "flow-style");
        }
        for src in [
            "name: x\npermissions: read-all\njobs:\n    a:\n        permissions: {contents: write}\n",
            "name: x\npermissions: read-all\njobs: {a: {steps: []}}\n",
        ] {
            let p = problems(CI_WORKFLOW, src, "1.99.0");
            assert!(p.iter().any(|m| m.contains("flow-style")), "{src}\n{p:?}");
        }
        // `{}` names nothing, so nothing hides in it; a matrix holds no rule subject.
        let src = "name: x\npermissions: {}\njobs:\n    a:\n        strategy:\n            matrix:\n                os: [ubuntu-latest, macos-latest]\n        steps:\n";
        assert!(
            problems(".github/workflows/release.yml", src, "1.99.0").is_empty(),
            "{src}"
        );
    }

    /// A `run:` script is data. Reading it as YAML mints a declaration nobody made — and the flow
    /// rule above would fire on ordinary shell.
    #[test]
    fn a_block_scalar_body_is_not_read_as_yaml() {
        let body = format!(
            "            - uses: actions/checkout@{SHA} # v7.0.1\n              \
             with:\n                  persist-credentials: false\n            \
             - name: script\n              run: |\n                  echo '- {{uses: foo/bar@v4}}'\n                  \
             printf 'permissions: write-all\\n'\n                  uses: not-a-step@v1\n"
        );
        assert!(of(&body).is_empty(), "{:?}", of(&body));
    }

    /// Quoting and a trailing WHY change no value, so neither may change a verdict. A rule that
    /// refuses a compliant declaration is its own defect.
    #[test]
    fn quotes_and_a_trailing_why_beside_an_input_change_no_verdict() {
        let checkout = |v: &str| {
            format!(
                "            - uses: actions/checkout@{SHA} # v7.0.1\n              \
                 with:\n                  persist-credentials: {v}\n"
            )
        };
        for v in [
            "false",
            "\"false\"",
            "'false'",
            "false # WHY: no later step pushes",
        ] {
            assert!(of(&checkout(v)).is_empty(), "{v}: {:?}", of(&checkout(v)));
        }
        red(&checkout("true"), "leaves the token in .git/config");
        let tc = format!(
            "            - uses: dtolnay/rust-toolchain@{SHA} # master\n              \
             with:\n                  toolchain: 1.99.0 # WHY: rust-toolchain.toml\n"
        );
        assert!(of(&tc).is_empty(), "{:?}", of(&tc));
        assert!(tool_problems("cargo-nextest@0.9.145 # WHY: the gate runs it").is_empty());
    }

    /// A quoted key is the same key, and a job that widens its token behind one is the escalation
    /// the whole `permissions:` rule exists to catch.
    #[test]
    fn a_quoted_permissions_key_is_read_exactly_like_a_bare_one() {
        for q in ['"', '\''] {
            let src = format!(
                "name: x\npermissions: read-all\njobs:\n    a:\n        {q}permissions{q}:\n            \
                 contents: write\n        steps:\n"
            );
            let p = problems(CI_WORKFLOW, &src, "1.99.0");
            assert!(p.iter().any(|m| m.contains("widens")), "{src}\n{p:?}");
            let top = format!("name: x\n{q}permissions{q}: read-all\njobs:\n");
            assert!(problems(CI_WORKFLOW, &top, "1.99.0").is_empty(), "{top}");
        }
    }

    /// `fallback: sure` reaches the runner and dies there; the typo is worth a second here.
    #[test]
    fn a_fallback_value_this_file_cannot_read_is_red() {
        for v in ["sure", "cargo-binstal", "true", "\"\""] {
            red(
                &install("", &format!("                  fallback: {v}\n")),
                "is none of",
            );
        }
    }

    /// The message promises a WHY, so a fallback other than `none` must carry one — beside the
    /// value, or on one comment line above the step that names it.
    #[test]
    fn a_fallback_other_than_none_needs_a_why() {
        for v in ["cargo-binstall", "cargo-install"] {
            let line = format!("                  fallback: {v}\n");
            red(&install("", &line), "carries no WHY");
            assert!(
                of(&install(
                    "",
                    &format!("                  fallback: {v} # WHY: no manifest ships it\n")
                ))
                .is_empty()
            );
            assert!(
                of(&install(
                    "            # WHY the fallback: install-action ships no manifest for it.\n",
                    &line
                ))
                .is_empty(),
                "a preamble WHY was not seen"
            );
            // Naming the value is naming the fallback.
            assert!(
                of(&install(
                    &format!("            # WHY {v}: install-action ships no manifest for it.\n"),
                    &line
                ))
                .is_empty(),
                "a preamble WHY naming the value was not seen"
            );
        }
    }

    /// The shape a whole-step substring scan accepts: a WHY explaining something else, anywhere
    /// near the fallback, reads as the fallback's own reason.
    #[test]
    fn a_why_that_does_not_name_the_fallback_is_red() {
        let line = "                  fallback: cargo-binstall\n";
        // Beside the value on another input's line.
        red(
            &install(
                "",
                &format!("                  checksum: true # WHY: the manifest ships one\n{line}"),
            ),
            "carries no WHY",
        );
        // Beside the value on its own comment line inside `with:`.
        red(
            &install(
                "",
                &format!("{line}                  # WHY cargo-binstall\n"),
            ),
            "carries no WHY",
        );
        // A preamble explaining the pin rather than the fallback.
        red(
            &install(
                "            # WHY v2.87.18: newest install-action release older than 72h.\n",
                line,
            ),
            "carries no WHY",
        );
        // The same preamble, plus a line that merely mentions the word. A block-level join reads
        // the two as one reason; only a line-level one sees that neither names the other.
        red(
            &install(
                "            # WHY v2.87.18: newest install-action release older than 72h.\n            \
                 # the fallback below is the usual one.\n",
                line,
            ),
            "carries no WHY",
        );
    }

    /// The failure notifier holds a write token for one job, so a second scope, or `write-all`,
    /// is a token wider than anything it does.
    #[test]
    fn the_failure_notifier_may_write_issues_and_nothing_else() {
        let f = SCHEDULED_FAILURE_WORKFLOW;
        let ok = "name: x\npermissions:\n    issues: write\njobs:\n";
        assert!(
            problems(f, ok, "1.99.0").is_empty(),
            "{:?}",
            problems(f, ok, "1.99.0")
        );
        for src in [
            "name: x\npermissions: write-all\njobs:\n",
            "name: x\npermissions:\n    issues: write\n    contents: write\njobs:\n",
        ] {
            let p = problems(f, src, "1.99.0");
            assert!(
                p.iter().any(|m| m.contains("may write only `issues`")),
                "{src}\n{p:?}"
            );
        }
        // The real file holds exactly that grant and no job widens it.
        let real = std::fs::read_to_string(crate::workspace_root().unwrap().join(f)).unwrap();
        assert!(problems(f, &real, "1.99.0").is_empty());
        let blocks = permission_blocks(&real.lines().collect::<Vec<_>>());
        let top = blocks.iter().find(|p| p.top_level).unwrap();
        assert!(top.unnamed == Grant::None);
        assert_eq!(top.named.len(), 1);
        assert!(top.named[0].0 == "issues" && top.named[0].1 == Grant::Write);
    }

    #[test]
    fn a_check_only_workflow_must_hold_a_read_only_token() {
        let src = "name: x\npermissions:\n    contents: write\njobs:\n";
        assert!(!problems(CI_WORKFLOW, src, "1.99.0").is_empty());
        assert!(problems(".github/workflows/release.yml", src, "1.99.0").is_empty());
        assert!(
            problems(
                ".github/workflows/release.yml",
                "name: x\njobs:\n",
                "1.99.0"
            )
            .iter()
            .any(|p| p.contains("no top-level `permissions:`"))
        );
    }

    /// The rule reads every block, not the first: a file-level `read-all` above a job-level
    /// escalation is exactly the shape a first-occurrence scan passes.
    #[test]
    fn a_job_may_narrow_its_token_and_never_widen_it() {
        let under_read_all = |at_job: &str| {
            format!(
                "name: x\npermissions: read-all\njobs:\n    a:\n        permissions: {at_job}\n        steps:\n"
            )
        };
        let red = |file: &str, src: &str| {
            let p = problems(file, src, "1.99.0");
            assert!(p.iter().any(|m| m.contains("widens")), "{src}\n{p:?}");
        };
        red(
            CI_WORKFLOW,
            &under_read_all("\n            contents: write"),
        );
        red(CI_WORKFLOW, &under_read_all("write-all"));
        for narrower in ["\n            contents: read", "{}"] {
            let src = under_read_all(narrower);
            assert!(problems(CI_WORKFLOW, &src, "1.99.0").is_empty(), "{src}");
        }
        // release.yml writes a release, so a job repeating that grant widens nothing; reaching
        // for a scope the workflow never held still does.
        let release = ".github/workflows/release.yml";
        assert!(
            problems(
                release,
                "name: x\npermissions:\n    contents: write\njobs:\n    a:\n        permissions:\n            contents: write\n        steps:\n",
                "1.99.0"
            )
            .is_empty()
        );
        red(
            release,
            "name: x\npermissions:\n    contents: write\njobs:\n    a:\n        permissions:\n            packages: write\n        steps:\n",
        );
    }

    #[test]
    fn a_permission_value_this_file_cannot_read_is_red_and_a_why_beside_one_is_not() {
        let p = problems(
            CI_WORKFLOW,
            "name: x\npermissions: read-all\njobs:\n    a:\n        permissions:\n            contents: maybe\n",
            "1.99.0",
        );
        assert!(p.iter().any(|m| m.contains("neither read")), "{p:?}");
        assert!(
            problems(
                CI_WORKFLOW,
                "name: x\npermissions: read-all # no job writes\njobs:\n    a:\n        permissions:\n            contents: read # reads the tree\n        steps:\n",
                "1.99.0"
            )
            .is_empty()
        );
    }

    /// A comment indented inside the preceding step belongs to THAT step. Walking up by `#` alone
    /// lets a neighbour's WHY answer for this fallback — the adjacency shape one level out from
    /// the block-to-line narrowing.
    #[test]
    fn a_comment_inside_the_previous_step_is_not_this_steps_why() {
        let body = format!(
            "            - name: earlier\n              run: echo\n              \
             # WHY the fallback: install-action ships no manifest for it.\n{}",
            install("", "                  fallback: cargo-binstall\n")
        );
        red(&body, "carries no WHY");
    }

    /// Quoting is free in YAML and changes no value, so no rule may read it. A rule dispatching on
    /// the raw value stops matching a quoted `uses:`, and the file then reports zero problems —
    /// indistinguishable from clean.
    #[test]
    fn a_quoted_value_is_read_exactly_like_a_bare_one() {
        for q in ['"', '\''] {
            // uses: target and release comment
            assert_eq!(uses_problem(&format!("{q}foo/bar@{SHA}{q} # v1.2.3")), None);
            assert_eq!(uses_problem(&format!("{q}./.github/actions/x{q}")), None);
            assert!(
                uses_problem(&format!("{q}foo/bar@v4{q} # v4"))
                    .is_some_and(|p| p.contains("can move"))
            );
            assert!(
                uses_problem(&format!("{q}foo/bar@{SHA}{q}"))
                    .is_some_and(|p| p.contains("# <release>"))
            );

            // Every per-action rule, reached through a quoted `uses:`.
            red(
                &format!("            - uses: {q}actions/checkout@{SHA}{q} # v7.0.1\n"),
                "persist-credentials",
            );
            red(
                &format!(
                    "            - uses: {q}dtolnay/rust-toolchain@{SHA}{q} # master\n              \
                     with:\n                  toolchain: stable\n"
                ),
                "pins `1.99.0`",
            );
            red(
                &format!(
                    "            - uses: {q}taiki-e/install-action@{SHA}{q} # v2.87.17\n              \
                     with:\n                  tool: cargo-nextest@0.9.145\n"
                ),
                "no `fallback:`",
            );

            // A quoted KEY hides the whole step rule the same way.
            red(
                &format!("            - {q}uses{q}: actions/checkout@{SHA} # v7.0.1\n"),
                "persist-credentials",
            );

            // Input values under `with:`.
            let tc = |t: String| {
                format!(
                    "            - uses: dtolnay/rust-toolchain@{SHA} # master\n              \
                     with:\n                  toolchain: {t}\n"
                )
            };
            assert!(of(&tc(format!("{q}1.99.0{q}"))).is_empty(), "{q}");
            red(&tc(format!("{q}stable{q}")), "pins `1.99.0`");
            assert!(
                of(&install(
                    "",
                    &format!("                  fallback: {q}none{q}\n")
                ))
                .is_empty(),
                "{q}"
            );
            red(
                &install("", &format!("                  fallback: {q}sure{q}\n")),
                "is none of",
            );
            assert!(
                tool_problems(&format!("{q}cargo-nextest@0.9.145{q}")).is_empty(),
                "{q}"
            );
            assert!(
                !tool_problems(&format!("{q}cargo-nextest{q}")).is_empty(),
                "{q}"
            );

            // permissions: the shorthand, and a scope's key and value.
            let src = format!("name: x\npermissions: {q}read-all{q}\njobs:\n");
            assert!(problems(CI_WORKFLOW, &src, "1.99.0").is_empty(), "{src}");
            let src = format!(
                "name: x\npermissions: {q}read-all{q}\njobs:\n    a:\n        permissions:\n            \
                 {q}contents{q}: {q}write{q}\n        steps:\n"
            );
            let p = problems(CI_WORKFLOW, &src, "1.99.0");
            assert!(
                p.iter().any(|m| m.contains("widens `contents`")),
                "{src}\n{p:?}"
            );
        }
    }

    /// install-action's `action.yml` calls `tool` a "whitespace or comma separated list" and its
    /// README repeats it (line, space, tab); `main.sh`'s `normalize_comma_or_space_separated` glues
    /// ` + ` first, because `+<additional>` names components rather than a version. A reader that
    /// splits on `,` alone reads `a b@1.2.3` as one pinned token and ships `a` unpinned.
    #[test]
    fn a_tool_list_is_split_the_way_install_action_splits_it() {
        assert!(tool_problems("cargo-nextest@0.9.145 cargo-llvm-cov@0.9.1").is_empty());
        for list in [
            "cargo-nextest cargo-llvm-cov@0.9.1",
            "cargo-llvm-cov@0.9.1 cargo-nextest",
            "cargo-llvm-cov@0.9.1,cargo-nextest osv-scanner@2.2.5",
        ] {
            assert!(
                tool_problems(list)
                    .iter()
                    .any(|p| p.contains("`cargo-nextest`")),
                "{list}"
            );
        }
        for pinned in ["rust@1.99.0+rustfmt", "rust@1.99.0 + rustfmt"] {
            assert!(tool_problems(pinned).is_empty(), "{pinned}");
        }
        assert!(!tool_problems("rust+rustfmt").is_empty());
        assert!(!tool_problems("@1.2.3").is_empty());
    }

    /// `tool: |` is install-action's own README example, so refusing it refuses the action's
    /// documented spelling. The body is data to this reader, and the list lives in it.
    #[test]
    fn a_block_scalar_tool_list_is_read_as_the_list_it_is() {
        let step = |head: &str, items: &str| {
            format!(
                "            - uses: taiki-e/install-action@{SHA} # v2.87.17\n              \
                 with:\n                  fallback: none\n                  tool: {head}\n{items}"
            )
        };
        let pinned = "                      cargo-nextest@0.9.145\n                      \
                      cargo-llvm-cov@0.9.1\n";
        for head in ["|", ">", "|-", ">-"] {
            let ok = step(head, pinned);
            assert!(of(&ok).is_empty(), "{head}: {:?}", of(&ok));
            red(
                &step(head, "                      cargo-nextest\n"),
                "`cargo-nextest`",
            );
            red(&step(head, ""), "names no `tool:`");
        }
    }

    /// A bare `-` opens a step whose keys start on the next line. Anchored on `"- "`, the reader
    /// walks back into the PREVIOUS step and reads ITS `with:` — so the second checkout runs with
    /// the token in .git/config while the file reports clean.
    #[test]
    fn a_bare_dash_opens_a_step_of_its_own() {
        let bad = format!(
            "            - name: first\n              uses: actions/checkout@{SHA} # v7.0.1\n              \
             with:\n                  persist-credentials: false\n            -\n              \
             name: second\n              uses: actions/checkout@{SHA} # v7.0.1\n"
        );
        red(&bad, "leaves the token in .git/config");
        let ok = format!(
            "            -\n              uses: actions/checkout@{SHA} # v7.0.1\n              \
             with:\n                  persist-credentials: false\n"
        );
        assert!(of(&ok).is_empty(), "{:?}", of(&ok));
    }

    /// checkout's `src/input-helper.ts` reads
    /// `(core.getInput('persist-credentials') || 'false').toUpperCase() === 'TRUE'`, so only a
    /// case-insensitive `true` persists. Its `action.yml` defaults the input to `true`, which is
    /// why an ABSENT declaration stays red.
    #[test]
    fn only_the_spelling_checkout_persists_on_is_red() {
        let checkout = |v: &str| {
            format!(
                "            - uses: actions/checkout@{SHA} # v7.0.1\n              \
                 with:\n                  persist-credentials: {v}\n"
            )
        };
        for v in ["false", "False", "FALSE", "no", "off", "0", "\"False\""] {
            assert!(of(&checkout(v)).is_empty(), "{v}: {:?}", of(&checkout(v)));
        }
        for v in ["true", "True", "TRUE", "'true'"] {
            red(&checkout(v), "leaves the token in .git/config");
        }
    }

    /// The property is that the token holds no write scope, not that it is spelled `read-all`:
    /// `{}` and an explicit read-only mapping are both narrower than `read-all`.
    #[test]
    fn a_check_only_workflow_may_hold_any_write_free_token() {
        for top in ["read-all", "{}"] {
            let src = format!("name: x\npermissions: {top}\njobs:\n");
            assert!(problems(CI_WORKFLOW, &src, "1.99.0").is_empty(), "{src}");
        }
        let mapping = "name: x\npermissions:\n    contents: read\n    id-token: none\njobs:\n";
        assert!(
            problems(CI_WORKFLOW, mapping, "1.99.0").is_empty(),
            "{mapping}"
        );
        for top in ["write-all", "\n    contents: write"] {
            let src = format!("name: x\npermissions: {top}\njobs:\n");
            let p = problems(CI_WORKFLOW, &src, "1.99.0");
            assert!(
                p.iter().any(|m| m.contains("no write scope")),
                "{src}\n{p:?}"
            );
        }
    }

    /// A bare `-` can also carry its mapping in flow style on the next line, where the key/value
    /// rule below never looks. Undecidable must deny, and `{}` names nothing to hide.
    #[test]
    fn a_flow_collection_standing_alone_on_a_line_is_refused() {
        let body = format!("            -\n              {{uses: actions/checkout@{SHA}}}\n");
        red(&body, "flow-style");
    }

    /// A job id, and a composite's `runs:`, are names the user chooses: a guard listing the keys a
    /// rule reads can never hold either, and each shape below carries the one thing this module
    /// exists to refuse — an unpinned tag, or a job widening the workflow's token.
    #[test]
    fn a_flow_collection_is_refused_wherever_it_stands() {
        let red = |file: &str, src: &str| {
            let p = problems(file, src, "1.99.0");
            assert!(p.iter().any(|m| m.contains("flow-style")), "{src}\n{p:?}");
        };
        let job = |j: &str| format!("name: x\npermissions: read-all\njobs:\n    {j}\n");
        red(
            CI_WORKFLOW,
            &job("build: {steps: [{uses: actions/checkout@v4}]}"),
        );
        red(
            CI_WORKFLOW,
            &job("a: {permissions: {contents: write}, steps: []}"),
        );
        red(
            ".github/actions/x/action.yml",
            "runs: {using: composite, steps: [{uses: actions/checkout@v4}]}\n",
        );
        // A flow SEQUENCE of plain scalars hides no key, and an empty collection holds nothing.
        for ok in [
            "name: x\npermissions: {}\njobs:\n    a:\n        strategy:\n            matrix:\n                os: [ubuntu-latest, macos-latest]\n        steps:\n",
            "name: x\npermissions: read-all\non:\n    push:\n        branches: [main]\njobs:\n    a:\n        steps: []\n",
        ] {
            assert!(problems(CI_WORKFLOW, ok, "1.99.0").is_empty(), "{ok}");
        }
        // A `://` in a plain scalar is no mapping indicator, so this hides nothing either.
        assert_eq!(flow_problem("    url: [https://example.com]"), None);
    }

    /// YAML's adjacent-value rule (spec 7.4.2): a `:` may follow a JSON-like — quoted — key with no
    /// separation at all. A byte set listing what may follow the `:` cannot see it, and each shape
    /// below carries an unpinned tag, or a whole reference closure, past every rule in this module.
    #[test]
    fn a_quoted_key_inside_a_flow_collection_hides_it_too() {
        for body in [
            format!("            - {{\"uses\":\"actions/checkout@{SHA}\"}}\n"),
            format!("            steps: [\"uses\":\"actions/checkout@{SHA}\"]\n"),
            "            - {'uses':'./tools/setup'}\n".to_owned(),
            // A flow MAPPING is keys by definition, whatever its bytes look like: this one holds a
            // single odd key rather than a `uses`, and a line reader cannot tell the two apart.
            "            - {uses:./tools/setup}\n".to_owned(),
        ] {
            red(&body, "flow-style");
        }
    }

    /// YAML separates a comment from its value by WHITESPACE (spec 5.5, 6.6), so a tab before `#`
    /// is a comment. Read as the literal `" #"` it is not, and the rule breaks BOTH ways: an
    /// unreadable value lands in an accept branch, and a correct declaration reds naming a cause
    /// that is not the real one.
    #[test]
    fn a_tab_before_a_comment_is_still_a_comment() {
        let checkout = |v: &str| {
            format!(
                "            - uses: actions/checkout@{SHA} # v7.0.1\n              \
                 with:\n                  persist-credentials: {v}\n"
            )
        };
        red(
            &checkout("true\t# WHY: nothing pushes"),
            "leaves the token in .git/config",
        );
    }

    /// The same enumeration's other direction, and it is the one a maintainer meets: three compliant
    /// declarations, each red on a cause that is not the real one.
    #[test]
    fn a_tab_before_a_comment_reds_no_compliant_declaration() {
        let checkout = |v: &str| {
            format!(
                "            - uses: actions/checkout@{SHA} # v7.0.1\n              \
                 with:\n                  persist-credentials: {v}\n"
            )
        };
        assert!(
            of(&checkout("false\t# WHY: nothing pushes")).is_empty(),
            "{:?}",
            of(&checkout("false\t# WHY: nothing pushes"))
        );
        let tc = format!(
            "            - uses: dtolnay/rust-toolchain@{SHA} # master\n              \
             with:\n                  toolchain: 1.99.0\t# WHY: the pinned channel\n"
        );
        assert!(of(&tc).is_empty(), "{:?}", of(&tc));
        assert_eq!(uses_problem(&format!("foo/bar@{SHA}\t# v1.2.3")), None);
    }

    /// A version-installing action pins what it installs through an input, and there is no list of
    /// action names that can hold them all. The subject is the KEY.
    #[test]
    fn a_floating_version_input_is_red_whatever_action_reads_it() {
        let step = |k: &str, v: &str| {
            format!(
                "            - uses: actions/setup-node@{SHA} # v6.0.0\n              \
                 with:\n                  {k}: {v}\n"
            )
        };
        for (k, v) in [
            ("node-version", "lts/*"),
            ("node-version", "26"),
            ("node-version", "26.8"),
            ("go-version", "stable"),
            ("python-version", "3.x"),
            ("version", "latest"),
            ("version", "${{ env.V }}"),
            ("version", ""),
        ] {
            red(&step(k, v), "is not an exact");
        }
        for (k, v) in [
            ("node-version", "26.8.2"),
            ("go-version", "\"1.27.1\""),
            ("version", "\"0.12.17\""),
            ("version", "0.12.17 # WHY: the pinned uv"),
            // Not a version key: a file naming one is the file's business.
            ("node-version-file", ".nvmrc"),
        ] {
            let body = step(k, v);
            assert!(of(&body).is_empty(), "{k}: {v}: {:?}", of(&body));
        }
    }

    /// A pinned toolchain, a workflow whose only step `uses` a local action, and whatever `extra`
    /// puts on disk.
    fn repo(extra: &[(&str, String)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("rust-toolchain.toml"),
            "[toolchain]\nchannel = \"1.99.0\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join(".github/workflows")).unwrap();
        for (p, body) in extra {
            let p = dir.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        dir
    }

    fn wf_using(target: &str) -> String {
        format!(
            "name: x\npermissions: read-all\njobs:\n    a:\n        steps:\n            - uses: {target}\n"
        )
    }

    fn composite(step: &str) -> String {
        format!("runs:\n    using: composite\n    steps:\n        - uses: {step}\n")
    }

    /// `files()` read one directory level of `.github/actions`, and `uses: ./…` passed with no
    /// confirmation the target had ever been read — so an unpinned tag inside a nested composite,
    /// or inside one living anywhere else, was invisible.
    #[test]
    fn a_local_action_is_accepted_only_by_being_read() {
        let scan_of = |extra: &[(&str, String)]| scan(repo(extra).path(), "1.99.0").unwrap().1;
        for at in [".github/actions/outer/inner", "tools/setup"] {
            let manifest = format!("{at}/action.yml");
            let p = scan_of(&[
                (CI_WORKFLOW, wf_using(&format!("./{at}"))),
                (manifest.as_str(), composite("actions/checkout@v4")),
            ]);
            assert!(
                p.iter()
                    .any(|m| m.starts_with(at) && m.contains("can move")),
                "{at}: {p:?}"
            );
        }
        // Reached only through another local action, and clean once the pin is exact.
        let mut tree = [
            (CI_WORKFLOW, wf_using("./.github/actions/first")),
            (
                ".github/actions/first/action.yml",
                composite("./tools/next"),
            ),
            (
                "tools/next/action.yml",
                composite(&format!("foo/bar@{SHA} # v1.2.3")),
            ),
        ];
        assert!(scan_of(&tree).is_empty(), "{:?}", scan_of(&tree));
        tree[2].1 = composite("foo/bar@v1");
        let p = scan_of(&tree);
        assert!(
            p.iter()
                .any(|m| m.starts_with("tools/next") && m.contains("can move")),
            "{p:?}"
        );
        // Nothing readable at the target is a problem, not a pass.
        let p = scan_of(&[(CI_WORKFLOW, wf_using("./nope"))]);
        assert!(
            p.iter().any(|m| m.contains("names no action manifest")),
            "{p:?}"
        );
        // A manifest nothing references yet is read too: the walk reaches every depth.
        let p = scan_of(&[
            (CI_WORKFLOW, wf_using("foo/bar@v1")),
            (
                ".github/actions/outer/inner/action.yml",
                composite("actions/checkout@v4"),
            ),
        ]);
        assert!(
            p.iter()
                .any(|m| m.starts_with(".github/actions/outer/inner") && m.contains("can move")),
            "{p:?}"
        );
    }

    /// A rule keyed on the workflows that may NOT write exempts whatever someone adds tomorrow.
    /// Inverted, the write authority belongs to the publishing workflow alone, and a file no entry
    /// point and no reference accounts for is refused rather than scanned for pins only.
    #[test]
    fn a_workflow_nobody_registered_is_refused_and_may_not_write() {
        let p = scan(
            repo(&[
                (CI_WORKFLOW, wf_using(&format!("foo/bar@{SHA} # v1.2.3"))),
                (
                    ".github/workflows/new-check.yml",
                    "name: x\npermissions: write-all\njobs:\n".to_owned(),
                ),
            ])
            .path(),
            "1.99.0",
        )
        .unwrap()
        .1;
        assert!(
            p.iter()
                .any(|m| m.starts_with(".github/workflows/new-check.yml")
                    && m.contains("no `ci-job` entry point")),
            "{p:?}"
        );
        assert!(
            p.iter()
                .any(|m| m.starts_with(".github/workflows/new-check.yml")
                    && m.contains("no write scope")),
            "{p:?}"
        );
        // The publishing workflow writes a release, and the registered ones are accounted for.
        let clean = scan(
            repo(&[
                (CI_WORKFLOW, wf_using(&format!("foo/bar@{SHA} # v1.2.3"))),
                (
                    RELEASE_WORKFLOW,
                    "name: r\npermissions: write-all\njobs:\n".to_owned(),
                ),
            ])
            .path(),
            "1.99.0",
        )
        .unwrap()
        .1;
        assert!(clean.is_empty(), "{clean:?}");
    }

    /// `jobs.<id>.uses: ./.github/workflows/x.yml` is GitHub's documented same-repo reusable-workflow
    /// call, resolved at the caller's own commit — and the file it names is already in this scan's
    /// queue. Refusing it names a cause that is not true, and the reference is what accounts for the
    /// callee.
    #[test]
    fn a_same_repo_reusable_workflow_call_is_accepted_and_its_callee_still_checked() {
        let caller = "name: x\npermissions: read-all\njobs:\n    a:\n        \
                      uses: ./.github/workflows/reusable.yml\n";
        let p = scan(
            repo(&[
                (CI_WORKFLOW, caller.to_owned()),
                (
                    ".github/workflows/reusable.yml",
                    wf_using("actions/checkout@v4"),
                ),
            ])
            .path(),
            "1.99.0",
        )
        .unwrap()
        .1;
        assert!(
            !p.iter().any(|m| m.contains("this check can read")),
            "{p:?}"
        );
        assert!(
            !p.iter().any(|m| m.contains("no `ci-job` entry point")),
            "{p:?}"
        );
        assert!(
            p.iter()
                .any(|m| m.starts_with(".github/workflows/reusable.yml") && m.contains("can move")),
            "{p:?}"
        );
    }

    /// A called workflow's token can only be the same as its caller's or narrower (Context7
    /// `/websites/github_en_actions`, "Access and permissions for nested workflows"); one that
    /// asks for more fails the caller's run before it starts. The caller's grant is the calling
    /// job's `permissions:` when it has one, else the workflow's; every block in the callee, at
    /// any level, must fit inside it. The real release → e2e-full pair fits, and the scan runs
    /// the rule over every call.
    #[test]
    fn a_called_workflow_asking_more_than_its_caller_grants_is_red() {
        let caller = |job_perms: &str, top: &str| {
            format!(
                "name: r\npermissions: {top}\njobs:\n    gate:\n{job_perms}        \
                 uses: ./.github/workflows/callee.yml\n    other:\n        runs-on: x\n"
            )
        };
        let read_job = "        permissions:\n            contents: read\n";
        let callee = |top: &str, job: &str| {
            let top = match top.strip_prefix('\n') {
                Some(block) => format!("permissions:\n{}", block.trim_start_matches('\n')),
                None => format!("permissions: {top}"),
            };
            format!("name: c\n{top}\njobs:\n    a:\n{job}        runs-on: x\n")
        };
        let fits = [
            (
                caller(read_job, "write-all"),
                callee("\n    contents: read", ""),
            ),
            (caller(read_job, "write-all"), callee("{}", "")),
            (caller("", "read-all"), callee("read-all", "")),
            (caller("", "write-all"), callee("\n    contents: write", "")),
        ];
        let callee_file = ".github/workflows/callee.yml";
        for (c, e) in &fits {
            let p = call_permission_problems("r.yml", c, callee_file, e);
            assert!(p.is_empty(), "{c}\n{e}\n{p:?}");
        }
        // A call to another file is not this callee's to answer for.
        let p = call_permission_problems(
            "r.yml",
            &caller(read_job, "write-all"),
            ".github/workflows/other.yml",
            &callee("write-all", ""),
        );
        assert!(p.is_empty(), "{p:?}");
        let wider = [
            (caller(read_job, "write-all"), callee("read-all", "")),
            (
                caller(read_job, "write-all"),
                callee("\n    contents: write", ""),
            ),
            (
                caller(read_job, "write-all"),
                callee("\n    issues: read", ""),
            ),
            (
                caller(read_job, "write-all"),
                callee(
                    "\n    contents: read",
                    "        permissions:\n            contents: write\n",
                ),
            ),
            (caller("", "read-all"), callee("write-all", "")),
        ];
        for (c, e) in &wider {
            let p = call_permission_problems("r.yml", c, callee_file, e);
            assert!(
                p.iter()
                    .any(|m| m.starts_with(callee_file) && m.contains("r.yml")),
                "{c}\n{e}\n{p:?}"
            );
        }
        // The grant is the CALLING job's: another job's `permissions:`, before or after it, with
        // blank lines and comments between jobs, never stands in for it.
        let call = "        uses: ./.github/workflows/callee.yml\n";
        let job = |id: &str, body: &str| format!("\n    # {id}\n    {id}:\n{body}");
        let wf = |top: &str, jobs: &[String]| {
            format!("name: r\npermissions: {top}\njobs:\n{}", jobs.concat())
        };
        let write_all = "        permissions: write-all\n";
        let red = [
            // An earlier job's wider grant.
            wf(
                "read-all",
                &[
                    job("first", &format!("{write_all}        runs-on: x\n")),
                    job("gate", call),
                ],
            ),
            // A later job's wider grant.
            wf(
                "read-all",
                &[
                    job("gate", call),
                    job("last", &format!("{write_all}        runs-on: x\n")),
                ],
            ),
            // The same, with the next job's head right after the call line.
            format!(
                "name: r\npermissions: read-all\njobs:\n    gate:\n{call}    last:\n{write_all}        \
                 runs-on: x\n"
            ),
            // The calling job's own narrower grant, last in it, right before the next job.
            format!(
                "name: r\npermissions: write-all\njobs:\n    gate:\n{call}        permissions: \
                 read-all\n    last:\n        runs-on: x\n"
            ),
        ];
        for c in &red {
            let p = call_permission_problems("r.yml", c, callee_file, &callee("write-all", ""));
            assert!(p.iter().any(|m| m.starts_with(callee_file)), "{c}\n{p:?}");
        }
        // An earlier job's narrower grant does not replace the calling job's wider one.
        let c = wf(
            "write-all",
            &[
                job(
                    "first",
                    "        permissions:\n            contents: read\n        runs-on: x\n",
                ),
                job(
                    "gate",
                    &format!("        permissions:\n            contents: write\n{call}"),
                ),
            ],
        );
        let fits = call_permission_problems(
            "r.yml",
            &c,
            callee_file,
            &callee("\n    contents: write", ""),
        );
        assert!(fits.is_empty(), "{c}\n{fits:?}");
        // The real pair, through the scan.
        let root = crate::workspace_root().unwrap();
        let read = |f: &str| std::fs::read_to_string(root.join(f)).unwrap();
        let (release, full) = (
            read(crate::ci_job::RELEASE_WORKFLOW),
            read(crate::ci_job::E2E_FULL_WORKFLOW),
        );
        assert_eq!(
            call_permission_problems(
                crate::ci_job::RELEASE_WORKFLOW,
                &release,
                crate::ci_job::E2E_FULL_WORKFLOW,
                &full
            ),
            Vec::<String>::new()
        );
        let widened = full.replacen(
            "permissions:\n    contents: read\n",
            "permissions: read-all\n",
            1,
        );
        assert_ne!(
            widened, full,
            "e2e-full.yml asks for `contents: read` alone"
        );
        let p = scan(
            repo(&[
                (crate::ci_job::RELEASE_WORKFLOW, release.clone()),
                (crate::ci_job::E2E_FULL_WORKFLOW, widened),
            ])
            .path(),
            "1.99.0",
        )
        .unwrap()
        .1;
        assert!(
            p.iter()
                .any(|m| m.starts_with(crate::ci_job::E2E_FULL_WORKFLOW)
                    && m.contains(crate::ci_job::RELEASE_WORKFLOW)),
            "{p:?}"
        );
    }

    /// An expression resolves on the runner, so it is no proven `false` — the refusal the toolchain
    /// and fallback rules already make on a value they cannot read. A literal stays accepted.
    #[test]
    fn an_expression_is_no_proven_persist_credentials_false() {
        let checkout = |v: &str| {
            format!(
                "            - uses: actions/checkout@{SHA} # v7.0.1\n              \
                 with:\n                  persist-credentials: {v}\n"
            )
        };
        for v in ["${{ env.PC }}", "${{ github.event_name == 'push' }}"] {
            red(&checkout(v), "resolves on the runner");
        }
        assert!(of(&checkout("false")).is_empty());
    }

    /// `with:` carrying only a comment is an EMPTY value. Read as a scalar it made every input read
    /// as absent, and the red then sent a maintainer to fix a declaration that was already right.
    #[test]
    fn a_with_key_carrying_only_a_comment_still_holds_its_inputs() {
        let step = |with: &str, input: &str| {
            format!(
                "            - uses: actions/checkout@{SHA} # v7.0.1\n              \
                 with: {with}\n{input}"
            )
        };
        let declared = "                  persist-credentials: false\n";
        for with in ["", "# WHY: no later step pushes"] {
            let body = step(with, declared);
            assert!(of(&body).is_empty(), "{with}: {:?}", of(&body));
        }
        let p = of(&step("# WHY: no later step pushes", ""));
        assert!(
            p.iter()
                .any(|m| m.contains("without `persist-credentials: false`")),
            "{p:?}"
        );
        assert!(!p.iter().any(|m| m.contains("outside `with:`")), "{p:?}");
    }

    /// GitHub uppercases a `with:` key into `INPUT_*`, so every case spelling reaches the action;
    /// `terraform_version` is a real input name with an underscore.
    #[test]
    fn a_version_key_is_read_whatever_its_case_or_separator() {
        let step = |k: &str, v: &str| {
            format!(
                "            - uses: actions/setup-node@{SHA} # v6.0.0\n              \
                 with:\n                  {k}: {v}\n"
            )
        };
        for (k, v) in [
            ("Node-Version", "lts/*"),
            ("NODE-VERSION", "lts/*"),
            ("node_version", "lts/*"),
            ("terraform_version", "latest"),
            ("VERSION", "latest"),
        ] {
            red(&step(k, v), "is not an exact");
        }
        for (k, v) in [
            ("Node-Version", "26.8.2"),
            ("terraform_version", "1.9.8"),
            ("node-version-file", ".nvmrc"),
            ("Node_Version_File", ".nvmrc"),
        ] {
            let body = step(k, v);
            assert!(of(&body).is_empty(), "{k}: {v}: {:?}", of(&body));
        }
    }

    /// An alias carries its anchor's content to a line no rule reads: the version rule saw no
    /// `node-version` under `with: *n` and passed it.
    #[test]
    fn anchors_aliases_merge_keys_and_tags_are_refused() {
        let aliased = format!(
            "            - uses: actions/setup-node@{SHA} # v6.0.0\n              with: *n\n"
        );
        red(&aliased, "YAML alias `*n`");
        for (src, needle) in [
            ("x: &n\n    node-version: lts/*\n", "YAML anchor `&n`"),
            ("- &n node-version: lts/*\n", "YAML anchor `&n"),
            ("with:\n    <<: *n\n", "merge key"),
            ("with:\n    \"<<\": *n\n", "merge key"),
            ("if: !cancelled()\n", "YAML tag"),
            ("x: !!str 1\n", "YAML tag"),
            ("? uses\n: foo/bar@v4\n", "explicit `?`"),
            ("steps:\n    - *step\n", "YAML alias `*step`"),
        ] {
            let p = problems(".github/actions/x/action.yml", src, "1.99.0");
            assert!(p.iter().any(|m| m.contains(needle)), "{src}\n{p:?}");
        }
        // Every form this tree uses that carries `*`, `&` or `!` stays accepted.
        for ok in [
            "x: lts/*\n",
            "branches:\n    - '**'\n    - \"*.md\"\n",
            "if: ${{ !cancelled() && needs.a.outputs.b != 'false' }}\n",
            "run: a && b\n",
            "name: fish & chips\n",
            "x: a*b\n",
            "run: |\n    echo *glob &\n    ! true\n",
            "x: 1 # *not an alias, a comment\n",
        ] {
            let p = problems(".github/actions/x/action.yml", ok, "1.99.0");
            assert!(p.is_empty(), "{ok}\n{p:?}");
        }
    }

    #[test]
    fn a_container_or_service_image_not_pinned_by_digest_is_red() {
        let digest = format!("node@sha256:{}", "a".repeat(64));
        let job = |body: &str| {
            format!(
                "name: x\npermissions: read-all\njobs:\n    a:\n        runs-on: ubuntu-latest\n{body}"
            )
        };
        for body in [
            "        container: node:latest\n".to_owned(),
            "        container: node:20.1.0\n".to_owned(),
            "        container:\n            image: node:latest\n".to_owned(),
            "        services:\n            db:\n                image: postgres:16\n".to_owned(),
            "        container: ${{ env.IMG }}\n".to_owned(),
            format!("        container: node@sha256:{}\n", "a".repeat(63)),
            "        container:\n            image:\n".to_owned(),
        ] {
            let p = problems(CI_WORKFLOW, &job(&body), "1.99.0");
            assert!(
                p.iter().any(|m| m.contains("not pinned by digest")),
                "{body}\n{p:?}"
            );
        }
        for body in [
            format!("        container: {digest}\n"),
            format!("        container: \"{digest}\" # WHY: the build image\n"),
            format!(
                "        container:\n            image: {digest}\n            options: --cpus 1\n"
            ),
            format!(
                "        services:\n            db:\n                image: postgres:16@sha256:{}\n",
                "b".repeat(64)
            ),
        ] {
            let p = problems(CI_WORKFLOW, &job(&body), "1.99.0");
            assert!(p.is_empty(), "{body}\n{p:?}");
        }
    }

    /// Only `jobs.<id>.uses` calls a workflow; a `uses:` key in `env:`, in a step, or in an action
    /// manifest calls nothing.
    #[test]
    fn only_a_job_level_uses_is_a_call() {
        let calls = job_calls(
            "env:\n    uses: ./.github/workflows/a.yml\njobs: # the checks\n    x:\n        uses: \
             ./.github/workflows/b.yml\n    y:\n        steps:\n            - uses: ./.github/workflows/c.yml\n        \
             env:\n            uses: ./.github/workflows/d.yml\n",
        );
        assert_eq!(calls, [(5, "./.github/workflows/b.yml".to_owned())]);
        assert!(
            job_calls("\"jobs\":\n    x:\n        uses: ./.github/workflows/b.yml\n").is_empty()
        );
    }

    /// Even in an ACCOUNTED workflow, a `uses:` key under `env:` or in a step calls nothing, so it
    /// accounts for nothing; the job-level call beside it does.
    #[test]
    fn a_uses_key_outside_a_job_accounts_for_nothing_even_in_an_accounted_workflow() {
        let caller = |extra: &str| {
            format!(
                "name: x\npermissions: read-all\nenv:\n    uses: ./.github/workflows/evil.yml\n\
                 jobs:\n    a:\n        steps:\n            - uses: ./.github/workflows/evil.yml\n{extra}"
            )
        };
        let evil = "name: e\npermissions: read-all\njobs:\n".to_owned();
        let scan_of = |c: String| {
            scan(
                repo(&[
                    (CI_WORKFLOW, c),
                    (".github/workflows/evil.yml", evil.clone()),
                ])
                .path(),
                "1.99.0",
            )
            .unwrap()
            .1
        };
        let p = scan_of(caller(""));
        assert!(
            p.iter().any(|m| m.starts_with(".github/workflows/evil.yml")
                && m.contains("no `ci-job` entry point")),
            "{p:?}"
        );
        let p = scan_of(caller(
            "    b:\n        uses: ./.github/workflows/evil.yml\n",
        ));
        assert!(
            !p.iter().any(|m| m.contains("no `ci-job` entry point")),
            "{p:?}"
        );
    }

    #[test]
    fn a_floating_toolchain_file_is_red() {
        let dir = tempfile::tempdir().unwrap();
        let write = |c: &str| {
            std::fs::write(
                dir.path().join("rust-toolchain.toml"),
                format!("[toolchain]\nchannel = \"{c}\"\n"),
            )
            .unwrap()
        };
        write("stable");
        assert!(pinned_channel(dir.path()).is_err());
        write("1.99");
        assert!(pinned_channel(dir.path()).is_err());
        write("1.99.0");
        assert_eq!(pinned_channel(dir.path()).unwrap(), "1.99.0");
    }
}
