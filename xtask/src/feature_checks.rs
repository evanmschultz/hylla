//! `cargo xtask feature-checks`: every feature `hylla-fe-api` declares builds alone.
//!
//! Each host enables its own set, and every shipped one includes `card-answer`, so a module gated
//! on a narrower feature can import across that gate and no build notices: `work-board` alone sat
//! broken that way. The features come from the manifest, so a new one is covered with no list to
//! keep. Check-only, since what can break here is the gating, not the code generated.

use std::path::Path;

use anyhow::{Context, Result, bail};

const PACKAGE: &str = "hylla-fe-api";
const MANIFEST: &str = "crates/hylla-fe-api/Cargo.toml";

/// The features a manifest declares, sorted, `default` left out: it is no feature of its own.
fn declared_features(manifest: &str) -> Result<Vec<String>> {
    let parsed: toml::Table = manifest.parse().context("the manifest is not TOML")?;
    let Some(features) = parsed.get("features") else {
        bail!("the manifest declares no [features], so this check would prove nothing");
    };
    let table = features
        .as_table()
        .context("[features] in the manifest is not a table")?;
    let mut names: Vec<String> = table.keys().filter(|k| *k != "default").cloned().collect();
    names.sort();
    Ok(names)
}

/// One `cargo check` argv per feature, and one with no feature at all.
fn check_commands(features: &[String]) -> Vec<(String, Vec<String>)> {
    let base = |extra: &[&str]| {
        ["check", "--locked", "-p", PACKAGE, "--no-default-features"]
            .iter()
            .chain(extra)
            .map(ToString::to_string)
            .collect::<Vec<String>>()
    };
    let mut out = vec![("no feature".to_owned(), base(&[]))];
    out.extend(
        features
            .iter()
            .map(|f| (f.clone(), base(&["--features", f]))),
    );
    out
}

/// Runs every build, so one failure hides no other, and fails naming each that did not build.
fn run_all(features: &[String], mut run: impl FnMut(&[&str]) -> Result<()>) -> Result<()> {
    let mut failed = Vec::new();
    for (name, argv) in check_commands(features) {
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        if let Err(e) = run(&argv) {
            failed.push(format!("{name}: {e:#}"));
        }
    }
    if failed.is_empty() {
        return Ok(());
    }
    bail!(
        "{PACKAGE} does not build with: {}; its feature gates are wrong",
        failed.join("; ")
    );
}

pub fn check(workspace_root: &Path) -> Result<()> {
    let path = workspace_root.join(MANIFEST);
    let manifest =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    run_all(&declared_features(&manifest)?, |argv| {
        crate::run("cargo", argv)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST_TEXT: &str = "[package]\nname = \"x\"\n\n[features]\ndefault = [\"a\"]\n\
                                 zeta = []\na = [\"dep:y\"]\n";

    #[test]
    fn features_come_from_the_manifest_sorted_and_without_default() {
        assert_eq!(declared_features(MANIFEST_TEXT).unwrap(), ["a", "zeta"]);
    }

    #[test]
    fn the_real_manifest_declares_what_was_broken() {
        // Read through the same path the check reads, so a moved manifest fails here too.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let text = std::fs::read_to_string(root.join(MANIFEST)).unwrap();
        let names = declared_features(&text).unwrap();
        for wanted in ["work-board", "run-control", "card-answer", "router"] {
            assert!(names.iter().any(|n| n == wanted), "{wanted}: {names:?}");
        }
    }

    #[test]
    fn a_manifest_with_no_features_refuses_rather_than_passing_on_nothing() {
        let err = declared_features("[package]\nname = \"x\"\n").unwrap_err();
        assert!(format!("{err:#}").contains("no [features]"), "{err:#}");
        assert!(declared_features("not = [toml").is_err());
        assert!(declared_features("features = 1\n").is_err());
    }

    #[test]
    fn each_feature_is_built_alone_and_the_bare_crate_too() {
        let mut seen = Vec::new();
        run_all(&["a".to_owned(), "zeta".to_owned()], |argv| {
            seen.push(argv.join(" "));
            Ok(())
        })
        .unwrap();
        assert_eq!(
            seen,
            [
                "check --locked -p hylla-fe-api --no-default-features",
                "check --locked -p hylla-fe-api --no-default-features --features a",
                "check --locked -p hylla-fe-api --no-default-features --features zeta",
            ]
        );
    }

    #[test]
    fn a_failure_is_named_and_hides_no_later_build() {
        let mut ran = 0;
        let err = run_all(&["a".to_owned(), "zeta".to_owned()], |argv| {
            ran += 1;
            if argv.contains(&"a") {
                bail!("E0432");
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(ran, 3);
        let said = format!("{err:#}");
        assert!(said.contains("a: E0432"), "{said}");
        assert!(!said.contains("zeta"), "{said}");
    }
}
