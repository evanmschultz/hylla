//! Executable controls keep scope matching on the path the gate recipe evaluates.

use std::path::PathBuf;
use std::process::{Command, Output};

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    base: String,
    head: String,
}

fn text(out: Output) -> String {
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

impl Fixture {
    fn git(&self, args: &[&str]) -> String {
        text(
            Command::new("git")
                .args(args)
                .current_dir(&self.root)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .unwrap(),
        )
    }

    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let mut f = Self {
            _dir: dir,
            root,
            base: String::new(),
            head: String::new(),
        };
        let write = |path: &str, body: &str| {
            let path = f.root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        };
        write(
            "Cargo.toml",
            "[workspace]\nresolver = '2'\nmembers = ['crates/a', 'crates/b']\n",
        );
        write(
            "xtask/Cargo.toml",
            "[package]\nname = 'fixture-xtask'\nversion = '0.1.0'\n",
        );
        write(".gitignore", "**/Cargo.lock\n**/target/\n");
        for (dir, name, workspace) in [
            ("crates/a", "a", ""),
            ("crates/b", "b", ""),
            ("app/src-tauri", "desktop", "[workspace]\n"),
            ("mobile/src-tauri", "phone", "[workspace]\n"),
        ] {
            write(
                &format!("{dir}/Cargo.toml"),
                &format!(
                    "{workspace}[package]\nname = '{name}'\nversion = '0.1.0'\nedition = '2021'\n"
                ),
            );
            write(&format!("{dir}/src/lib.rs"), "pub fn value() -> u8 { 1 }\n");
        }
        for project in ["app", "mobile"] {
            write(
                &format!("{project}/vitest.config.ts"),
                "export default {};\n",
            );
        }
        f.git(&["init", "-q", "-b", "main"]);
        f.git(&["add", "."]);
        f.git(&["commit", "-q", "-m", "base"]);
        f.base = f.git(&["rev-parse", "HEAD"]);
        f.git(&[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "same tree, another base",
        ]);
        f.head = f.git(&["rev-parse", "HEAD"]);
        f
    }

    fn plan(&self, args: &[&str]) -> String {
        text(
            Command::new(env!("CARGO_BIN_EXE_xtask"))
                .arg("gate-plan")
                .args(args)
                .current_dir(&self.root)
                .output()
                .unwrap(),
        )
    }

    fn shell(&self, base: &str, paths: &[&str]) -> ShellPlan {
        let mut args = vec!["--shell", "--base", base];
        for path in paths {
            args.extend(["--path", path]);
        }
        let plan = self.plan(&args);
        let values = text(Command::new("bash").args(["-c", &format!(
            "{plan}\nprintf '%s\\n' \"$GATE_TREE\" \"$GATE_STAMP_SCOPE\" \"$GATE_RUN_tests\" \"${{GATE_TEST_SCOPE[*]}}\" \"$GATE_WHY_tests\""
        )]).output().unwrap());
        let lines: Vec<_> = values.lines().collect();
        assert_eq!(lines.len(), 5, "{values}");
        ShellPlan {
            tree: lines[0].to_owned(),
            scope: lines[1].to_owned(),
            runs_tests: lines[2] == "1",
            packages: lines[3].to_owned(),
            reason: lines[4].to_owned(),
        }
    }
}

struct ShellPlan {
    tree: String,
    scope: String,
    runs_tests: bool,
    packages: String,
    reason: String,
}

#[test]
fn executable_shell_plan_reuses_only_the_same_scope_and_base() {
    let f = Fixture::new();
    let a = ["crates/a/src/lib.rs"];
    let narrow = f.shell(&f.base, &a);
    assert!(narrow.runs_tests);
    assert_eq!(
        narrow.packages, "--workspace -E (package(=a)) & not group(=timing) --no-tests=warn",
        "{}",
        narrow.packages
    );
    // The run's flake ledger, as `gate-flakes` writes it: the record names its flake and the load
    // it ran under.
    let flakes = tempfile::tempdir().unwrap();
    let flake = "playwright.config.ts [desktop-1280x800] › a.spec.ts › t";
    let load = "first failure load1 40.00 load5 30.00; re-run 1 load1 9.00 load5 20.00";
    std::fs::write(
        flakes.path().join("ledger.tsv"),
        format!("e2e\t{flake}\t/kept\t{load}\n"),
    )
    .unwrap();
    let record = [
        "--record",
        "--tree",
        &narrow.tree,
        "--head",
        &f.head,
        "--gate",
        "scope-control",
        "--tiers",
        "tests",
        "--scope",
        &narrow.scope,
    ];
    let unnamed = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("gate-plan")
        .args(record)
        .current_dir(&f.root)
        .output()
        .unwrap();
    assert!(
        !unnamed.status.success()
            && String::from_utf8_lossy(&unnamed.stderr).contains("--record needs --flakes"),
        "a record that names no flake ledger was written"
    );
    let mut with_flakes = record.to_vec();
    with_flakes.extend(["--flakes", flakes.path().to_str().unwrap()]);
    let said = f.plan(&with_flakes);
    assert!(
        said.contains(&format!("1 flakes re-run: e2e: {flake} ({load})")),
        "{said}"
    );
    let stamp = f
        .root
        .join(".git/hylla-gate-stamps")
        .join(format!("{}.json", narrow.tree));
    let doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&stamp).unwrap()).unwrap();
    assert_eq!(
        doc["passes"][0]["flakes"],
        serde_json::json!([format!("e2e: {flake} ({load})")]),
        "{doc}"
    );

    let same = f.shell(&f.base, &a);
    assert_eq!(same.tree, narrow.tree);
    assert_eq!(same.scope, narrow.scope);
    assert!(!same.runs_tests, "{}", same.reason);
    assert!(
        same.reason.starts_with("passed on this exact tree"),
        "{}",
        same.reason
    );

    let wider = f.shell(&f.base, &[a[0], "crates/b/src/lib.rs"]);
    assert_eq!(wider.tree, narrow.tree);
    assert_ne!(wider.scope, narrow.scope);
    assert!(wider.runs_tests, "{}", wider.reason);
    assert_eq!(
        wider.packages,
        "--workspace -E (package(=a) | package(=b)) & not group(=timing) --no-tests=warn",
        "{}",
        wider.packages
    );

    let changed_base = f.shell(&f.head, &a);
    assert_eq!(changed_base.tree, narrow.tree);
    assert_ne!(changed_base.scope, narrow.scope);
    assert!(changed_base.runs_tests, "{}", changed_base.reason);
}

#[test]
fn reporting_plans_do_not_need_origin_main() {
    let f = Fixture::new();
    assert!(
        !Command::new("git")
            .args(["rev-parse", "--verify", "origin/main"])
            .current_dir(&f.root)
            .output()
            .unwrap()
            .status
            .success()
    );
    f.plan(&["--path", "crates/a/src/lib.rs"]);
    let hosted = f.plan(&[
        "--github-output",
        "--event",
        "pull_request",
        "--base",
        &f.base,
        "--path",
        "crates/a/src/lib.rs",
    ]);
    assert!(!hosted.is_empty());
}
