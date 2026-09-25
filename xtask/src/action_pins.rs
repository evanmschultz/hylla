//! Every pinned thing in `.github/` is exact.
//!
//! A tag ref (`@v4`, `@stable`) can be re-pointed at other code after anyone reviewed it, so each
//! remote action must be a full 40-hex commit SHA with its release named in a trailing comment. A
//! tool installed without `@version` is whatever was newest that day. A Rust toolchain named in a
//! workflow must be the one `rust-toolchain.toml` pins, or CI builds with a compiler nobody runs
//! locally. A checkout must not leave the job token in `.git/config`, where every later step can
//! read it, and the check-only workflows must hold a read-only token.
//!
//! Raw line scanning, like `workflow_drift`: the workspace carries no YAML parser, and each rule
//! here is about one line or one step block.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::ci_job::{CI_WORKFLOW, COVERAGE_WORKFLOW, SECURITY_WORKFLOW};

/// Workflows that only check, so their token needs no write scope.
const READ_ONLY_WORKFLOWS: [&str; 3] = [CI_WORKFLOW, COVERAGE_WORKFLOW, SECURITY_WORKFLOW];

/// The action whose `with.tool` list names what gets installed.
const INSTALL_ACTION: &str = "taiki-e/install-action@";
const CHECKOUT_ACTION: &str = "actions/checkout@";

fn is_sha(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The value after `key:` on a line that is `key: value` or `- key: value`, comment kept.
fn value_of<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let t = line.trim_start();
    let t = t.strip_prefix("- ").unwrap_or(t);
    t.strip_prefix(key)?.strip_prefix(':').map(str::trim)
}

fn unquote(v: &str) -> &str {
    v.trim_matches(|c| c == '"' || c == '\'')
}

/// A `uses:` value's problem, if any. `value` still carries its trailing comment.
pub fn uses_problem(value: &str) -> Option<String> {
    let (target, comment) = match value.split_once(" #") {
        Some((t, c)) => (unquote(t.trim()), Some(c.trim())),
        None => (unquote(value), None),
    };
    if target.starts_with("./") {
        return None;
    }
    let Some((repo, rev)) = target.rsplit_once('@') else {
        return Some(format!("`{target}` names no revision"));
    };
    if repo.starts_with("docker://") || !repo.contains('/') {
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

/// A `tool:` list's unpinned entries.
pub fn tool_problems(value: &str) -> Vec<String> {
    unquote(value)
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .filter(|t| {
            !t.split_once('@').is_some_and(|(_, v)| {
                v.split('.').count() == 3
                    && v.split('.')
                        .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            })
        })
        .map(|t| format!("tool `{t}` is not pinned to an exact `@X.Y.Z`"))
        .collect()
}

/// The step block holding line `at`: from its `- ` item line to the next line at or above that
/// item's indent.
fn step_block(lines: &[&str], at: usize) -> Vec<String> {
    let indent = |l: &str| l.len() - l.trim_start().len();
    let significant = |l: &str| !l.trim().is_empty() && !l.trim_start().starts_with('#');
    let Some(start) = (0..=at)
        .rev()
        .find(|&i| lines[i].trim_start().starts_with("- "))
    else {
        return Vec::new();
    };
    let item = indent(lines[start]);
    let end = (start + 1..lines.len())
        .find(|&i| significant(lines[i]) && indent(lines[i]) <= item)
        .unwrap_or(lines.len());
    lines[start..end]
        .iter()
        .map(|l| {
            let t = l.trim_start();
            t.strip_prefix("- ").unwrap_or(t).trim_end().to_owned()
        })
        .collect()
}

/// Problems in one workflow or action file. `toolchain` is `rust-toolchain.toml`'s channel.
pub fn problems(file: &str, src: &str, toolchain: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lines: Vec<&str> = src.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let at = format!("{file}:{}", i + 1);
        if line.trim_start().starts_with('#') {
            continue;
        }
        if let Some(v) = value_of(line, "uses") {
            if let Some(p) = uses_problem(v) {
                out.push(format!("{at}: {p}"));
            }
            let block = step_block(&lines, i);
            if v.starts_with(CHECKOUT_ACTION)
                && !block.iter().any(|l| l == "persist-credentials: false")
            {
                out.push(format!(
                    "{at}: checkout without `persist-credentials: false` leaves the token in \
                     .git/config for every later step"
                ));
            }
            if v.starts_with("dtolnay/rust-toolchain@") {
                match block.iter().find_map(|l| value_of(l, "toolchain")) {
                    Some(t) if unquote(t) == toolchain => {}
                    Some(t) => out.push(format!(
                        "{at}: installs Rust `{}`, but rust-toolchain.toml pins `{toolchain}`",
                        unquote(t)
                    )),
                    None => out.push(format!(
                        "{at}: names no `toolchain:`; install rust-toolchain.toml's `{toolchain}`"
                    )),
                }
            }
            if v.starts_with(INSTALL_ACTION) {
                match block.iter().find_map(|l| value_of(l, "tool")) {
                    Some(t) => {
                        out.extend(tool_problems(t).into_iter().map(|p| format!("{at}: {p}")))
                    }
                    None => out.push(format!("{at}: install-action names no `tool:`")),
                }
            }
        }
    }
    if file.starts_with(".github/workflows/") {
        let perms = lines.iter().find_map(|l| l.strip_prefix("permissions:"));
        match perms.map(str::trim) {
            None => out.push(format!(
                "{file}: no top-level `permissions:`; the token would get the repository default"
            )),
            Some(p) if READ_ONLY_WORKFLOWS.contains(&file) && p != "read-all" => out.push(format!(
                "{file}: a check-only workflow must declare `permissions: read-all`, found `{p}`"
            )),
            Some(_) => {}
        }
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
            "rust-toolchain.toml: channel `{channel}` floats; pin an exact release such as 1.98.1"
        );
    }
    Ok(channel.to_owned())
}

fn files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let wf = root.join(".github/workflows");
    for e in std::fs::read_dir(&wf).with_context(|| format!("{}", wf.display()))? {
        let p = e?.path();
        if p.extension().is_some_and(|x| x == "yml" || x == "yaml") {
            out.push(p);
        }
    }
    let actions = root.join(".github/actions");
    if actions.is_dir() {
        for e in std::fs::read_dir(&actions)? {
            let dir = e?.path();
            for name in ["action.yml", "action.yaml"] {
                let p = dir.join(name);
                if p.is_file() {
                    out.push(p);
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

pub fn check(root: &Path) -> Result<()> {
    let toolchain = pinned_channel(root)?;
    let mut all = Vec::new();
    let found = files(root)?;
    for path in &found {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let src = std::fs::read_to_string(path).with_context(|| format!("reading {rel}"))?;
        all.extend(problems(&rel, &src, &toolchain));
    }
    if all.is_empty() {
        println!(
            "action pins: {} file(s); every action by SHA, every tool exact, Rust {toolchain}",
            found.len()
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

    const SHA: &str = "3d3c42e5aac5ba805825da76410c181273ba90b1";

    fn wf(body: &str) -> String {
        format!("name: x\npermissions: read-all\njobs:\n    a:\n        steps:\n{body}")
    }

    fn of(body: &str) -> Vec<String> {
        problems(CI_WORKFLOW, &wf(body), "1.98.1")
    }

    #[test]
    fn the_real_tree_conforms() {
        check(&crate::workspace_root()).unwrap();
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
        assert!(of(&step("                  toolchain: 1.98.1\n")).is_empty());
        assert!(
            of(&step("                  toolchain: stable\n"))
                .iter()
                .any(|p| p.contains("pins `1.98.1`"))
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

    #[test]
    fn a_check_only_workflow_must_hold_a_read_only_token() {
        let src = "name: x\npermissions:\n    contents: write\njobs:\n";
        assert!(!problems(CI_WORKFLOW, src, "1.98.1").is_empty());
        assert!(problems(".github/workflows/release.yml", src, "1.98.1").is_empty());
        assert!(
            problems(
                ".github/workflows/release.yml",
                "name: x\njobs:\n",
                "1.98.1"
            )
            .iter()
            .any(|p| p.contains("no top-level `permissions:`"))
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
        write("1.98");
        assert!(pinned_channel(dir.path()).is_err());
        write("1.98.1");
        assert_eq!(pinned_channel(dir.path()).unwrap(), "1.98.1");
    }
}
