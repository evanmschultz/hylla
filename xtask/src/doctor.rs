//! `cargo xtask doctor`: is this machine able to run the local CI?
//!
//! REQUIRED items are what `cargo xtask ci-job changed` needs on every push; any one missing exits
//! non-zero. OPTIONAL items serve coverage or the size report and are reported without failing.
//! Each check group names its own missing prerequisites when reached.

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Result, bail};

pub struct Check {
    pub what: &'static str,
    pub required: bool,
    /// `Ok(detail)` when present; `Err(why + install hint)` when not.
    pub outcome: Result<String, String>,
}

fn stdout_of(root: &Path, prog: &str, args: &[&str]) -> Option<String> {
    Command::new(prog)
        .args(args)
        .current_dir(root)
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

/// A `--version` line for the report; some tools append build metadata on further lines.
fn version_of(root: &Path, prog: &str, args: &[&str]) -> Option<String> {
    stdout_of(root, prog, args).map(|s| s.lines().next().unwrap_or("").to_owned())
}

/// The first string value of `"key"` in a JSON text. package.json is the only input and xtask
/// carries no JSON parser; a shape this cannot read reports MISSING, never a false OK.
pub fn json_string(text: &str, key: &str) -> Option<String> {
    let at = text.find(&format!("\"{key}\""))? + key.len() + 2;
    let rest = text[at..].trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_owned())
}

/// `pnpm@12.4.1+sha512.…` → `12.4.1`.
pub fn pinned_pnpm(package_json: &str) -> Option<String> {
    let pm = json_string(package_json, "packageManager")?;
    let v = pm.strip_prefix("pnpm@")?;
    Some(v.split('+').next()?.to_owned())
}

/// `engines.node` of the `>=N` form → N. Any other form is not something this check can judge.
pub fn node_min_major(package_json: &str) -> Option<u32> {
    let engines = &package_json[package_json.find("\"engines\"")?..];
    json_string(engines, "node")?
        .strip_prefix(">=")?
        .trim()
        .split('.')
        .next()?
        .parse()
        .ok()
}

/// `v24.1.0` → 24.
pub fn node_major(version: &str) -> Option<u32> {
    version
        .trim()
        .strip_prefix('v')?
        .split('.')
        .next()?
        .parse()
        .ok()
}

/// Declared toolchain components absent from `rustup component list --installed`. The installed
/// list names components with a target triple and without `-preview`.
pub fn missing_components(declared: &[String], installed: &str) -> Vec<String> {
    declared
        .iter()
        .filter(|c| {
            let base = c.strip_suffix("-preview").unwrap_or(c);
            !installed
                .lines()
                .any(|l| l.trim() == base || l.trim().starts_with(&format!("{base}-")))
        })
        .cloned()
        .collect()
}

fn declared_components(root: &Path) -> Result<Vec<String>, String> {
    let path = root.join("rust-toolchain.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let v: toml::Value = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(v.get("toolchain")
        .and_then(|t| t.get("components"))
        .and_then(|c| c.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default())
}

/// Pure over `rustc --version` and whether rustup answers.
pub fn rustc_verdict(version: Option<&str>, rustup: bool) -> Result<String, String> {
    let Some(v) = version else {
        return Err("`rustc --version` failed; install rustup: https://rustup.rs".into());
    };
    // Homebrew's rustc ships no llvm-tools in the layout cargo-llvm-cov probes, so it breaks the
    // coverage step with an error naming the wrong cause.
    if v.contains("Homebrew") {
        return Err(format!(
            "`{v}` is Homebrew's; put ~/.cargo/bin (rustup) ahead of the Homebrew bin dir on PATH"
        ));
    }
    if !rustup {
        return Err(format!(
            "`{v}` is on PATH but rustup is not; install rustup: https://rustup.rs"
        ));
    }
    Ok(v.to_owned())
}

fn rustc_check(root: &Path) -> Result<String, String> {
    rustc_verdict(
        stdout_of(root, "rustc", &["--version"]).as_deref(),
        stdout_of(root, "rustup", &["--version"]).is_some(),
    )
}

fn components_check(root: &Path) -> Result<String, String> {
    let declared = declared_components(root)?;
    let installed = stdout_of(root, "rustup", &["component", "list", "--installed"])
        .ok_or("`rustup component list --installed` failed; install rustup: https://rustup.rs")?;
    let missing = missing_components(&declared, &installed);
    if missing.is_empty() {
        Ok(declared.join(", "))
    } else {
        Err(format!("rustup component add {}", missing.join(" ")))
    }
}

fn cargo_sub(root: &Path, sub: &str, hint: &str) -> Result<String, String> {
    version_of(root, "cargo", &[sub, "--version"]).ok_or_else(|| hint.to_owned())
}

fn package_json(root: &Path) -> Result<String, String> {
    let p = root.join("app/package.json");
    std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))
}

fn node_check(root: &Path) -> Result<String, String> {
    let min = node_min_major(&package_json(root)?)
        .ok_or("app/package.json declares no `engines.node` of the form >=N")?;
    let v = stdout_of(root, "node", &["--version"])
        .ok_or(format!("node not found; install Node {min} or newer"))?;
    match node_major(&v) {
        Some(m) if m >= min => Ok(format!("{v} (engines: >={min})")),
        _ => Err(format!("node {v} is older than the declared >={min}")),
    }
}

fn pnpm_check(root: &Path) -> Result<String, String> {
    let want = pinned_pnpm(&package_json(root)?)
        .ok_or("app/package.json declares no `packageManager: pnpm@<version>`")?;
    // Run in app/ so a corepack shim resolves the version that directory pins.
    let got = stdout_of(&root.join("app"), "pnpm", &["--version"]).ok_or(format!(
        "pnpm not found; corepack enable (pins pnpm {want})"
    ))?;
    if got == want {
        Ok(got)
    } else {
        Err(format!(
            "pnpm {got} ≠ pinned {want}; corepack enable, or install pnpm {want}"
        ))
    }
}

fn tsc_check(root: &Path) -> Result<String, String> {
    match stdout_of(root, "tsc", &["--version"]) {
        Some(v) if v.starts_with("Version 7.") => Ok(v),
        Some(v) => Err(format!(
            "first tsc on PATH reports `{v}`; npm install -g typescript@7 and put it ahead"
        )),
        None => Err("tsc not found; npm install -g typescript@7".into()),
    }
}

/// The interpreter the lint steps run, found as they find it.
fn python_check(root: &Path) -> Result<String, String> {
    crate::pinned_python::pinned(root).map(|found| {
        format!(
            "CPython {} at {}",
            crate::ci_job::PYTHON_PIN,
            found.program.display()
        )
    })
}

fn on_path(names: &[&str], hint: &str) -> Result<String, String> {
    names
        .iter()
        .find(|n| crate::ci_job::on_path(n))
        .map(|n| format!("{n} on PATH"))
        .ok_or_else(|| hint.to_owned())
}

pub fn checks(root: &Path) -> Vec<Check> {
    let req = |what, outcome| Check {
        what,
        required: true,
        outcome,
    };
    let opt = |what, outcome| Check {
        what,
        required: false,
        outcome,
    };
    vec![
        req("rustc from rustup (not Homebrew)", rustc_check(root)),
        req(
            "rust-toolchain.toml components (incl. llvm-tools)",
            components_check(root),
        ),
        req(
            "cargo-nextest",
            cargo_sub(root, "nextest", "cargo install --locked cargo-nextest"),
        ),
        opt(
            "cargo-llvm-cov (nightly coverage job)",
            cargo_sub(root, "llvm-cov", "cargo install --locked cargo-llvm-cov"),
        ),
        req(
            "cargo-deny (duplicate crates, advisories, licences)",
            cargo_sub(root, "deny", "cargo install --locked cargo-deny@0.20.2"),
        ),
        req(
            "cargo-shear (unused dependencies)",
            cargo_sub(
                root,
                "shear",
                "cargo install --locked cargo-shear --version =1.14.1",
            ),
        ),
        opt(
            "cargo-bloat (size report's growth by crate)",
            cargo_sub(root, "bloat", "cargo install --locked cargo-bloat"),
        ),
        req("node (app/package.json engines)", node_check(root)),
        req("pnpm (app/package.json packageManager)", pnpm_check(root)),
        req("TypeScript 7 (`tsc --version`)", tsc_check(root)),
        req("the pinned guard-suite CPython", python_check(root)),
        req(
            "rust-analyzer",
            version_of(root, "rust-analyzer", &["--version"])
                .ok_or_else(|| "rustup component add rust-analyzer".to_owned()),
        ),
        req(
            "gopls",
            on_path(&["gopls"], "go install golang.org/x/tools/gopls@latest"),
        ),
        req(
            "Python language server (basedpyright-langserver or pyright-langserver)",
            on_path(
                &["basedpyright-langserver", "pyright-langserver"],
                "uv tool install basedpyright (or: npm install -g pyright)",
            ),
        ),
    ]
}

/// The printed report and whether every required item is present.
pub fn verdict(checks: &[Check]) -> (String, bool) {
    let mut out = String::new();
    let (mut req_missing, mut opt_missing) = (0, 0);
    for c in checks {
        let tag = if c.required { "required" } else { "optional" };
        match &c.outcome {
            Ok(d) => out.push_str(&format!("OK       [{tag}] {}: {d}\n", c.what)),
            Err(h) => {
                if c.required {
                    req_missing += 1;
                } else {
                    opt_missing += 1;
                }
                out.push_str(&format!("MISSING  [{tag}] {}: {h}\n", c.what));
            }
        }
    }
    let ok = req_missing == 0;
    out.push_str(&format!(
        "DOCTOR_RESULT: {} ({req_missing} required missing, {opt_missing} optional missing)\n",
        if ok { "PASS" } else { "FAIL" }
    ));
    (out, ok)
}

pub fn run(root: &Path) -> Result<()> {
    let (report, ok) = verdict(&checks(root));
    print!("{report}");
    if !ok {
        bail!("doctor: a required tool is missing; each MISSING line names its install command");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PKG: &str = r#"{
  "name": "app",
  "packageManager": "pnpm@12.4.1+sha512.2e81",
  "engines": {
    "node": ">=22"
  },
  "dependencies": { "node": "1.0.0" }
}"#;

    #[test]
    fn package_json_pins_are_read() {
        assert_eq!(pinned_pnpm(PKG).as_deref(), Some("12.4.1"));
        assert_eq!(node_min_major(PKG), Some(22));
        assert_eq!(pinned_pnpm(r#"{"packageManager": "yarn@4"}"#), None);
        assert_eq!(node_min_major(r#"{"engines": {"node": "^22"}}"#), None);
        assert_eq!(node_min_major(r#"{"node": ">=22"}"#), None);
    }

    #[test]
    fn the_real_package_json_is_readable() {
        let text =
            std::fs::read_to_string(crate::workspace_root().unwrap().join("app/package.json"))
                .expect("app/package.json");
        assert!(pinned_pnpm(&text).is_some());
        assert!(node_min_major(&text).is_some());
    }

    #[test]
    fn node_versions_parse() {
        assert_eq!(node_major("v24.1.0\n"), Some(24));
        assert_eq!(node_major("24.1.0"), None);
    }

    #[test]
    fn components_match_triple_suffixed_and_preview_names() {
        let installed = "cargo-aarch64-apple-darwin\nclippy-aarch64-apple-darwin\n\
                         llvm-tools-aarch64-apple-darwin\nrustfmt-aarch64-apple-darwin\n";
        let d = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(
            missing_components(&d(&["rustfmt", "clippy", "llvm-tools-preview"]), installed)
                .is_empty()
        );
        assert_eq!(
            missing_components(&d(&["llvm-tools-preview", "rust-src"]), "rustfmt-x\n"),
            d(&["llvm-tools-preview", "rust-src"])
        );
        // A bare prefix of an installed name (`clip` of `clippy-…`) is not that component.
        assert_eq!(missing_components(&d(&["clip"]), installed), d(&["clip"]));
    }

    #[test]
    fn only_a_required_miss_fails() {
        let c = |required, outcome: Result<&str, &str>| Check {
            what: "x",
            required,
            outcome: outcome.map(str::to_owned).map_err(str::to_owned),
        };
        let (out, ok) = verdict(&[c(true, Ok("v1")), c(false, Err("install y"))]);
        assert!(ok, "{out}");
        assert!(out.contains("MISSING  [optional] x: install y"), "{out}");
        assert!(out.ends_with("DOCTOR_RESULT: PASS (0 required missing, 1 optional missing)\n"));
        let (out, ok) = verdict(&[c(true, Err("install z")), c(false, Ok("v"))]);
        assert!(!ok);
        assert!(out.contains("MISSING  [required] x: install z"), "{out}");
        assert!(out.ends_with("DOCTOR_RESULT: FAIL (1 required missing, 0 optional missing)\n"));
    }

    #[test]
    fn a_homebrew_rustc_is_named_as_the_cause() {
        let e = rustc_verdict(Some("rustc 1.95.0 (Homebrew)"), true).unwrap_err();
        assert!(
            e.contains("Homebrew's") && e.contains("~/.cargo/bin"),
            "{e}"
        );
        assert!(rustc_verdict(Some("rustc 1.95.0 (abc 2026-01-01)"), false).is_err());
        assert!(rustc_verdict(None, true).is_err());
        assert_eq!(
            rustc_verdict(Some("rustc 1.95.0 (abc 2026-01-01)"), true).unwrap(),
            "rustc 1.95.0 (abc 2026-01-01)"
        );
    }

    /// Every hosted pnpm install lets the action's own switch fail and finishes it in the next
    /// step: a registry that could not be read is tried again, while a release that does not match
    /// its signature or checksum stops the job before any retry. That step reads the version from
    /// the same package.json the action reads, as `pinned_pnpm` does.
    #[test]
    fn every_hosted_pnpm_install_retries_an_unread_registry_only() {
        let root = crate::workspace_root().unwrap();
        for workflow in [
            ".github/workflows/hosted-gate.yml",
            ".github/workflows/nightly.yml",
            ".github/workflows/app-update.yml",
        ] {
            let yml = std::fs::read_to_string(root.join(workflow)).unwrap();
            let steps: Vec<&str> = yml.split("\n            - name: ").collect();
            let mut installs = 0;
            for (i, step) in steps.iter().enumerate() {
                if !step.contains("uses: pnpm/action-setup@") {
                    continue;
                }
                installs += 1;
                for line in ["id: pnpm\n", "continue-on-error: true\n"] {
                    assert!(
                        step.contains(line),
                        "{workflow}: Install pnpm lacks {line:?}"
                    );
                }
                let pkg = step
                    .split_once("package_json_file: ")
                    .and_then(|(_, rest)| rest.lines().next())
                    .unwrap_or_else(|| {
                        panic!("{workflow}: Install pnpm names no package_json_file")
                    });
                let next = steps.get(i + 1).copied().unwrap_or("");
                assert!(
                    next.starts_with("Switch pnpm to its pin\n"),
                    "{workflow}: the step after Install pnpm is not the switch"
                );
                let read = format!(
                    "want=$(sed -n 's/.*\"packageManager\": *\"pnpm@\\([^+\"]*\\).*/\\1/p' {pkg})"
                );
                let at = |text: &str| {
                    next.find(text)
                        .unwrap_or_else(|| panic!("{workflow}: the switch lacks {text:?}"))
                };
                let order = [
                    at(&read),
                    at("cd ~/setup-pnpm\n"),
                    at("for try in 1 2 3 4 5; do\n"),
                    at("*ERR_PNPM_PNPM_ENGINE_IDENTITY_MISMATCH* | *ERR_PNPM_TARBALL_INTEGRITY*)"),
                    at("*ERR_PNPM_PNPM_ENGINE_IDENTITY_UNVERIFIABLE*) ;;"),
                    at("could not be installed after 5 tries"),
                    at("sleep $((try * 10))"),
                    at("test \"$(pnpm --version)\" = \"$want\""),
                ];
                assert!(
                    order.is_sorted(),
                    "{workflow}: the switch's lines are out of order"
                );

                let sed = Command::new("sed")
                    .args([
                        "-n",
                        r#"s/.*"packageManager": *"pnpm@\([^+"]*\).*/\1/p"#,
                        pkg,
                    ])
                    .current_dir(&root)
                    .output()
                    .expect("sed runs");
                let text = std::fs::read_to_string(root.join(pkg)).unwrap();
                assert_eq!(
                    String::from_utf8_lossy(&sed.stdout).trim(),
                    pinned_pnpm(&text).expect("a pnpm pin"),
                    "{workflow}: the switch reads another version than {pkg} pins"
                );
            }
            assert!(installs > 0, "{workflow} installs no pnpm");
        }
    }
}
