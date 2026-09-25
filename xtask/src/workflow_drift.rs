//! Workflow ↔ `ci-job` drift check.
//!
//! Every job in the checked workflows must run its checks through exactly one
//! `cargo xtask ci-job <its name>` step, every registered entry point must have its job, and a
//! path-filtered job must take its decision from the `changes` selector job — otherwise the local
//! run and the hosted run test different things and a local green says nothing about CI.
//! Setup — a step named as setup, or a repository-local composite action — must come before the
//! entry point, a local action must not call xtask itself, and each job's `runs-on` must match its
//! registered host, because that host decides which jobs act runs.
//!
//! The workspace carries no YAML parser, so this is a strict line parser for the block-style
//! subset the workflows use. Anything it does not recognise is an error, never a guess.

use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::ci_job::{
    self, CI_WORKFLOW, COVERAGE_WORKFLOW, Filter, JOBS, SECURITY_WORKFLOW, SELECTOR_JOB,
};

/// `release.yml` publishes artifacts and checks nothing, so it has no entry point.
const CHECKED_WORKFLOWS: [&str; 3] = [CI_WORKFLOW, COVERAGE_WORKFLOW, SECURITY_WORKFLOW];
/// Step names a non-entry `run:` step may carry: runner setup, never a check.
const SETUP_PREFIXES: [&str; 3] = ["Install ", "Prepare ", "Free runner disk"];

#[derive(Debug, Default)]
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

#[derive(Debug, Default)]
pub struct Job {
    pub id: String,
    pub runs_on: Option<String>,
    pub needs: Vec<String>,
    pub if_expr: Option<String>,
    pub body: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Default)]
pub struct Workflow {
    pub on_block: Vec<String>,
    pub jobs: Vec<Job>,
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

pub fn parse(src: &str) -> Result<Workflow> {
    let ls = lines(src)?;
    let mut wf = Workflow::default();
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
        let body = block(&ls, i, 0);
        match l.text {
            "on:" => wf.on_block = body.iter().map(|b| b.text.to_owned()).collect(),
            "jobs:" => wf.jobs = parse_jobs(body)?,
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
            _ => {}
        }
        i += 1 + body.len();
    }
    Ok(job)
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

/// Problems with `wf` (the text of workflow file `file`) against the registered jobs.
pub fn problems(file: &str, wf: &Workflow) -> Vec<String> {
    let mut out = Vec::new();
    for line in &wf.on_block {
        let t = line.trim_start_matches("- ");
        if t.starts_with("paths:") || t.starts_with("paths-ignore:") {
            out.push(format!(
                "{file}: workflow-level `{t}` filters CI in a way `ci-job changed` cannot see; \
                 declare path filters in xtask/src/ci_job.rs"
            ));
        }
    }
    let filtered: Vec<_> = JOBS
        .iter()
        .filter(|j| j.workflow == file && matches!(j.filter, Filter::SkipOnlyIf(_)))
        .collect();

    for job in &wf.jobs {
        let run_steps: Vec<&Step> = job.steps.iter().filter(|s| s.run.is_some()).collect();
        let entry = if job.id == SELECTOR_JOB {
            "cargo xtask ci-job select ".to_owned()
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
            let want = match j.host {
                ci_job::Host::MacOs => "macos-",
                ci_job::Host::Any => "ubuntu-",
            };
            if !job.runs_on.as_deref().is_some_and(|r| r.starts_with(want)) {
                out.push(format!(
                    "{file}: job `{}` must run on `{want}*` (its registered host, which decides \
                     whether act runs it), found {:?}",
                    job.id, job.runs_on
                ));
            }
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
            }
            None if refs_selector => out.push(format!(
                "{file}: job `{}` is filtered in the workflow but not in xtask/src/ci_job.rs",
                job.id
            )),
            None => {}
        }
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
                for j in &filtered {
                    let want = selector_output(&j.output_key());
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

pub fn check(root: &Path) -> Result<()> {
    let mut all = Vec::new();
    for file in CHECKED_WORKFLOWS {
        let path = root.join(file);
        let src = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let wf = parse(&src).with_context(|| format!("parsing {file}"))?;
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
        if !CHECKED_WORKFLOWS.contains(&j.workflow) {
            all.push(format!(
                "ci-job {} names {}, which the drift check does not read",
                j.name, j.workflow
            ));
        }
    }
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
    fn a_job_on_the_wrong_runner_is_red() {
        let p = mutated(
            CI_WORKFLOW,
            "        runs-on: macos-latest\n",
            "        runs-on: ubuntu-latest\n",
        );
        assert!(
            p.iter()
                .any(|m| m.contains("`tauri-suites` must run on `macos-*`")),
            "{p:?}"
        );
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
