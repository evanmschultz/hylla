//! The typed, exact parse of the main checkout's untracked `.hylla/heavy-queue.toml`.
//!
//! Every key is required and no other key is allowed. Every path is absolute with no `..` part:
//! a relative path would mean a different place to each reader, so it is refused, never resolved.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use super::request::valid_holder;

/// The config file, relative to the main checkout.
pub const CONFIG_FILE: &str = ".hylla/heavy-queue.toml";

/// ci-job names the config may never list: they reach every job, or need a scratch root the
/// service does not give.
pub const EXCLUDED_CI_JOBS: [&str; 4] = ["all", "changed", "e2e", "e2e-full"];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The build volume every admitted build folder lies under.
    pub disk: PathBuf,
    /// Free space on `disk` below which nothing is admitted.
    pub floor_gib: u64,
    /// The gate's end-to-end marker file; no run starts while it exists.
    pub gate_marker: PathBuf,
    /// The service's own folder: socket, run store and audit log.
    pub state_dir: PathBuf,
    /// The child's whole `PATH`, a list of absolute folders.
    pub path: String,
    /// The cargo program every cargo run starts.
    pub cargo: PathBuf,
    /// The folder that holds the `playwright` and `knip` programs.
    pub node_bin: PathBuf,
    /// The ci-job names a request may run.
    pub ci_jobs: Vec<String>,
    /// Each holder's one worktree.
    pub holders: BTreeMap<String, PathBuf>,
}

impl Config {
    /// Parses and checks the text of [`CONFIG_FILE`]. The error says what is wrong.
    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Config = toml::from_str(text)
            .map_err(|e| format!("cannot be parsed ({})", e.to_string().trim_end()))?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), String> {
        for (key, path) in [
            ("disk", &self.disk),
            ("gate_marker", &self.gate_marker),
            ("state_dir", &self.state_dir),
            ("cargo", &self.cargo),
            ("node_bin", &self.node_bin),
        ] {
            check_path(key, path)?;
        }
        if self.path.is_empty() {
            return Err("has an empty `path`".into());
        }
        for entry in self.path.split(':') {
            check_path("path", Path::new(entry))?;
        }
        // The gate's guard suites need Python 3.14 found first.
        if !self
            .path
            .split(':')
            .next()
            .is_some_and(|first| first.contains("python@3.14"))
        {
            return Err(
                "has a `path` whose first folder is not Python 3.14's (python@3.14)".into(),
            );
        }
        for name in &self.ci_jobs {
            if !valid_job_name(name) {
                return Err(format!(
                    "has the ci-job name {name:?}, which is not a job name"
                ));
            }
            if EXCLUDED_CI_JOBS.contains(&name.as_str()) {
                return Err(format!(
                    "lists the ci-job {name:?}, which the queue never runs"
                ));
            }
        }
        let mut seen: BTreeMap<&Path, &str> = BTreeMap::new();
        for (holder, checkout) in &self.holders {
            if !valid_holder(holder) {
                return Err(format!(
                    "has the holder {holder:?}, which is not 1 to 64 of [A-Za-z0-9._-] \
                     starting with no '-'"
                ));
            }
            check_path(&format!("holders.{holder}"), checkout)?;
            if let Some(other) = seen.insert(checkout.as_path(), holder) {
                return Err(format!(
                    "binds {} to both {other:?} and {holder:?}; each holder needs its own worktree",
                    checkout.display()
                ));
            }
        }
        Ok(())
    }
}

/// A path value is non-empty, absolute and has no `..` part.
fn check_path(key: &str, path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err(format!("has an empty `{key}`"));
    }
    if !path.is_absolute() {
        return Err(format!(
            "has `{key}` {:?}, which is not an absolute path",
            path.display()
        ));
    }
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(format!(
            "has `{key}` {:?}, which contains `..`",
            path.display()
        ));
    }
    Ok(())
}

fn valid_job_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const GOOD: &str = r#"
disk = "/Volumes/HyllaBuild"
floor_gib = 25
gate_marker = "/Volumes/HyllaGate/gate-e2e-running"
state_dir = "/Volumes/HyllaBuild/heavy-queue"
path = "/opt/homebrew/opt/python@3.14/libexec/bin:/usr/bin:/bin"
cargo = "/opt/cargo/bin/cargo"
node_bin = "/opt/node/bin"
ci_jobs = ["lint", "frontend-static"]

[holders]
ada = "/repo/lanes/wt-ada"
bo = "/repo/lanes/wt-bo"
"#;

    fn with(from: &str, to: &str) -> String {
        assert!(GOOD.contains(from), "fixture lacks {from:?}");
        GOOD.replacen(from, to, 1)
    }

    #[test]
    fn a_complete_config_parses_to_its_values() {
        let config = Config::parse(GOOD).unwrap();
        assert_eq!(config.disk, PathBuf::from("/Volumes/HyllaBuild"));
        assert_eq!(config.floor_gib, 25);
        assert_eq!(config.ci_jobs, ["lint", "frontend-static"]);
        assert_eq!(config.holders["ada"], PathBuf::from("/repo/lanes/wt-ada"));
    }

    #[test]
    fn an_unknown_top_level_key_is_refused() {
        let text = format!("lock_root = \"/Volumes/HyllaBuild\"\n{GOOD}");
        let err = Config::parse(&text).unwrap_err();
        assert!(err.contains("lock_root"), "{err}");
    }

    #[test]
    fn every_key_is_required() {
        for key in [
            "disk = ",
            "floor_gib = ",
            "gate_marker = ",
            "state_dir = ",
            "path = ",
            "cargo = ",
            "node_bin = ",
            "ci_jobs = ",
        ] {
            let text: String = GOOD
                .lines()
                .filter(|line| !line.starts_with(key))
                .map(|line| format!("{line}\n"))
                .collect();
            let missing = key.trim_end_matches(" = ");
            let err = Config::parse(&text).unwrap_err();
            assert!(err.contains(missing), "{missing}: {err}");
        }
        let without_holders = GOOD.split("[holders]").next().unwrap();
        let err = Config::parse(without_holders).unwrap_err();
        assert!(err.contains("holders"), "{err}");
    }

    #[test]
    fn a_relative_path_is_refused() {
        for (from, to) in [
            (
                r#"disk = "/Volumes/HyllaBuild""#,
                r#"disk = "Volumes/HyllaBuild""#,
            ),
            (r#"cargo = "/opt/cargo/bin/cargo""#, r#"cargo = "cargo""#),
            (
                r#"node_bin = "/opt/node/bin""#,
                r#"node_bin = "node_modules/.bin""#,
            ),
            (r#"ada = "/repo/lanes/wt-ada""#, r#"ada = "lanes/wt-ada""#),
            (":/usr/bin:", ":usr/bin:"),
        ] {
            let err = Config::parse(&with(from, to)).unwrap_err();
            assert!(err.contains("not an absolute path"), "{to}: {err}");
        }
    }

    #[test]
    fn a_parent_dir_part_is_refused() {
        let err = Config::parse(&with(
            r#"state_dir = "/Volumes/HyllaBuild/heavy-queue""#,
            r#"state_dir = "/Volumes/HyllaBuild/../heavy-queue""#,
        ))
        .unwrap_err();
        assert!(err.contains(".."), "{err}");
    }

    #[test]
    fn an_empty_path_list_is_refused() {
        let err = Config::parse(&with(
            r#"path = "/opt/homebrew/opt/python@3.14/libexec/bin:/usr/bin:/bin""#,
            r#"path = """#,
        ))
        .unwrap_err();
        assert!(err.contains("empty"), "{err}");
    }

    #[test]
    fn a_wrongly_typed_value_is_refused() {
        let err = Config::parse(&with("floor_gib = 25", r#"floor_gib = "25""#)).unwrap_err();
        assert!(err.contains("cannot be parsed"), "{err}");
    }

    #[test]
    fn a_ci_job_that_reaches_every_job_or_needs_a_scratch_root_is_refused() {
        for job in EXCLUDED_CI_JOBS {
            let err = Config::parse(&with(r#""lint", "#, &format!("\"{job}\", "))).unwrap_err();
            assert!(err.contains("never runs"), "{job}: {err}");
        }
    }

    #[test]
    fn a_holder_name_outside_the_charset_is_refused() {
        for name in [r#""a da""#, r#"".""#, r#""..""#] {
            let err = Config::parse(&with("ada = ", &format!("{name} = "))).unwrap_err();
            assert!(err.contains("not 1 to 64"), "{name}: {err}");
        }
    }

    #[test]
    fn a_holder_name_starting_with_a_dash_is_refused() {
        for name in [r#""-ada""#, r#""--locked""#] {
            let err = Config::parse(&with("ada = ", &format!("{name} = "))).unwrap_err();
            assert!(err.contains("starting with no '-'"), "{name}: {err}");
        }
    }

    #[test]
    fn a_ci_job_name_outside_its_charset_is_refused() {
        for job in ["Lint", "-x", ""] {
            let err = Config::parse(&with(r#""lint", "#, &format!("\"{job}\", "))).unwrap_err();
            assert!(err.contains("not a job name"), "{job:?}: {err}");
        }
    }

    #[test]
    fn a_path_without_python_first_is_refused() {
        let err = Config::parse(&with(
            r#"path = "/opt/homebrew/opt/python@3.14/libexec/bin:/usr/bin:/bin""#,
            r#"path = "/usr/bin:/opt/homebrew/opt/python@3.14/libexec/bin:/bin""#,
        ))
        .unwrap_err();
        assert!(err.contains("python@3.14"), "{err}");
    }

    #[test]
    fn two_holders_bound_to_one_worktree_are_refused() {
        let err = Config::parse(&with(
            r#"bo = "/repo/lanes/wt-bo""#,
            r#"bo = "/repo/lanes/wt-ada""#,
        ))
        .unwrap_err();
        assert!(err.contains("both"), "{err}");
    }
}
