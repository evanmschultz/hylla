//! When TypeScript's server, the real `tsc --lsp` on PATH, can be shown to
//! have loaded the project, through the real binary.
//!
//! A use of a name another project file declares is asked first, so a file
//! importing a package before a project file still opens the gate. When every
//! imported name comes from a package the server cannot find, the ingest goes
//! on at once (DL-567), never waiting out the 120 s ready deadline, and names
//! each such import per file in its report. A server running with its private
//! home cannot read a per-user typings cache, and one running without it can.
//! A committed tree's ingest reaches the checkout's installed `node_modules`,
//! so the same package import then resolves.

use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_settings::{LspDeclaration, SettingsDb};
use serde_json::Value;

/// Well under the shipped 120 s ready deadline, well over a cold `tsc` load.
const AT_ONCE: Duration = Duration::from_secs(30);

const HELPERS: &str = "export function twice(n: number): number {\n  return n * 2;\n}\n";

/// Uses only names from packages no copy of the tree holds.
const PACKAGES_ONLY: &str = "import { useState, createRef } from \"react\";\n\nexport function Counter() {\n  const [count] = useState<number[]>([1, 2]);\n  const ref = createRef<HTMLDivElement>();\n  return [count, ref];\n}\n";

/// Uses a package name first, then a name `helpers.ts` declares.
const PACKAGE_FIRST: &str = "import { useState } from \"react\";\nimport { twice } from \"./helpers\";\n\nexport function Counter() {\n  const [count] = useState<number>(1);\n  return twice(count);\n}\n";

const TSCONFIG: &str =
    "{\"compilerOptions\":{\"target\":\"ES2022\",\"strict\":true},\"include\":[\"web/**\"]}\n";

/// The `major.minor` of the TypeScript 7 `tsc` on PATH, which names its
/// typings cache directory.
fn require_tsc_7() -> String {
    let version = Command::new("tsc")
        .arg("--version")
        .output()
        .unwrap_or_else(|e| {
            panic!(
                "precondition: `tsc` not runnable from PATH ({e}); install TypeScript 7: \
                 `npm install -g typescript@7.0.2`"
            )
        });
    let version = String::from_utf8_lossy(&version.stdout);
    assert!(
        version.trim_start().starts_with("Version 7."),
        "precondition: `tsc` on PATH must be TypeScript 7, which serves `--lsp`; got {version:?}"
    );
    let full = version.trim_start().trim_start_matches("Version ").trim();
    let mut parts = full.split('.');
    match (parts.next(), parts.next()) {
        (Some(major), Some(minor)) => format!("{major}.{minor}"),
        _ => panic!("precondition: no major.minor in `tsc --version`: {version:?}"),
    }
}

/// The per-user cache directory `tsc` reads under `home`: Go's
/// `os.UserCacheDir`, which typescript-go's typings cache sits in. macOS
/// fixes it under `Library/Caches`; elsewhere it is `XDG_CACHE_HOME`, which
/// [`World::hylla`] points at `home/.cache` so the runner's own value never
/// decides it.
fn user_cache_dir(home: &std::path::Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Caches")
    } else {
        home.join(".cache")
    }
}

/// A data root, a home, and a tree to ingest, all inside one temp dir.
struct World {
    _dir: tempfile::TempDir,
    data: PathBuf,
    home: PathBuf,
    repo: PathBuf,
    tsc_major_minor: String,
}

impl World {
    fn new(files: &[(&str, &str)]) -> Self {
        let tsc_major_minor = require_tsc_7();
        let dir = tempfile::tempdir().expect("tempdir");
        let data = dir.path().join("state");
        let home = dir.path().join("home");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&home).expect("home");
        for (rel, body) in files {
            let path = repo.join(rel);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
            std::fs::write(path, body).expect("write fixture file");
        }
        let world = Self {
            _dir: dir,
            data,
            home,
            repo,
            tsc_major_minor,
        };
        let seeded = world
            .hylla()
            .args(["--json", "lsp", "list"])
            .output()
            .expect("seed");
        assert!(
            seeded.status.success(),
            "seed: {}",
            String::from_utf8_lossy(&seeded.stderr)
        );
        world
    }

    fn hylla(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hylla"));
        command
            .current_dir(self.data.parent().expect("root"))
            .env("HOME", &self.home)
            .env("XDG_CACHE_HOME", self.home.join(".cache"))
            .env("HYLLA_DATA_DIR", &self.data);
        command
    }

    /// TypeScript typings for `react` where `tsc` looks for its per-user
    /// cache under this world's home, on this platform.
    fn with_cached_react_typings(self) -> Self {
        let cache = user_cache_dir(&self.home)
            .join("typescript")
            .join(&self.tsc_major_minor);
        let types = cache.join("node_modules/@types/react");
        std::fs::create_dir_all(&types).expect("cache dirs");
        std::fs::write(cache.join("package.json"), "{\"private\":true}\n").expect("cache");
        std::fs::write(
            types.join("package.json"),
            "{\"name\":\"@types/react\",\"version\":\"19.0.0\",\"types\":\"index.d.ts\"}\n",
        )
        .expect("types package");
        std::fs::write(
            types.join("index.d.ts"),
            "export function useState<S>(initial: S): [S, (next: S) => void];\n\
             export function createRef<T>(): { current: T | null };\n",
        )
        .expect("types");
        self
    }

    /// Declares the TypeScript servers with their private home `on` or off.
    async fn private_home(&self, on: bool) {
        let path = Utf8PathBuf::from_path_buf(self.data.join("settings.db")).expect("utf8");
        let db = SettingsDb::open(&path).await.expect("open settings.db");
        for language in ["tsx", "typescript"] {
            let declared = db.lsp_declaration(language).await.expect("declared");
            let candidates = declared
                .candidates()
                .iter()
                .cloned()
                .map(|mut candidate| {
                    candidate.private_home = on;
                    candidate
                })
                .collect();
            let redeclared = LspDeclaration::new(
                language,
                candidates,
                declared.root_markers().map(<[String]>::to_vec),
            )
            .expect("declaration");
            db.lsp_declare(&redeclared).await.expect("redeclare");
        }
    }

    /// Makes the tree a git repository with everything `.gitignore` admits
    /// committed on `main`, so the ingest reads the committed tree.
    fn commit(&self) {
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(&self.repo)
                .output()
                .expect("git");
            assert!(out.status.success(), "{args:?}: {out:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "."]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "fixture",
        ]);
    }

    /// `hylla --json ingest repo`, timed.
    fn ingest(&self) -> (Output, Duration) {
        let started = Instant::now();
        let out = self
            .hylla()
            .args(["--json", "ingest", "repo"])
            .arg(&self.repo)
            .args([
                "--mode",
                "structural",
                "--type",
                "code",
                "--prompt-profile",
                "default",
                "--artifact-id",
                "github.com/hylla-io/ts-readiness-fixture",
                "--branch",
                "main",
                "--allow-dirty",
            ])
            .output()
            .expect("spawn hylla");
        (out, started.elapsed())
    }
}

fn report(out: &Output) -> String {
    format!(
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Every use the ingest reported as unresolved, as `(path, name)`.
fn unresolved(json: &Value) -> Vec<(String, String)> {
    json["unresolved_imports"]
        .as_array()
        .unwrap_or_else(|| panic!("no unresolved_imports in the report: {json}"))
        .iter()
        .map(|u| {
            (
                u["path"].as_str().expect("path").to_owned(),
                u["name"].as_str().expect("name").to_owned(),
            )
        })
        .collect()
}

/// The ingest published at once, well inside the ready deadline, and its
/// report names exactly `names` in `web/counter.tsx` as unresolved.
fn ingests_naming(world: &World, names: &[&str]) {
    let json = passes(world);
    let expected: Vec<(String, String)> = names
        .iter()
        .map(|name| ("web/counter.tsx".to_owned(), (*name).to_owned()))
        .collect();
    assert_eq!(unresolved(&json), expected, "{json}");
}

/// The ingest published at once; its `--json` report.
fn passes(world: &World) -> Value {
    let (out, took) = world.ingest();
    assert!(
        out.status.success(),
        "refused after {took:?}: {}",
        report(&out)
    );
    assert!(took < AT_ONCE, "published after {took:?}: {}", report(&out));
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("no --json report ({e}): {}", report(&out)))
}

#[tokio::test(flavor = "multi_thread")]
async fn packages_only_with_a_tsconfig_and_a_private_home_ingests_naming_them() {
    let world = World::new(&[
        ("tsconfig.json", TSCONFIG),
        ("web/counter.tsx", PACKAGES_ONLY),
    ]);
    world.private_home(true).await;
    ingests_naming(&world, &["useState", "createRef"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn packages_only_with_a_tsconfig_and_no_private_home_ingests_naming_them() {
    let world = World::new(&[
        ("tsconfig.json", TSCONFIG),
        ("web/counter.tsx", PACKAGES_ONLY),
    ]);
    world.private_home(false).await;
    ingests_naming(&world, &["useState", "createRef"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn packages_only_without_a_tsconfig_and_a_private_home_ingests_naming_them() {
    let world = World::new(&[("web/counter.tsx", PACKAGES_ONLY)]).with_cached_react_typings();
    world.private_home(true).await;
    ingests_naming(&world, &["useState", "createRef"]);
}

/// The same tree and home: without the private home, the server reads the
/// typings cached under the home and follows `useState` into them, so nothing
/// is unresolved.
#[tokio::test(flavor = "multi_thread")]
async fn packages_only_without_a_private_home_resolves_from_cached_typings() {
    let world = World::new(&[("web/counter.tsx", PACKAGES_ONLY)]).with_cached_react_typings();
    world.private_home(false).await;
    ingests_naming(&world, &[]);
}

/// A committed tree holds no installed package, so its copy would resolve
/// none; the checkout's untracked `node_modules` is linked into the copy
/// (the shipped `workspace.linked_dirs`), so the same imports resolve, under
/// the private home. The control is the first test in this file: the same
/// tree without `node_modules` names both imports.
#[tokio::test(flavor = "multi_thread")]
async fn a_committed_tree_resolves_packages_from_the_checkouts_node_modules() {
    let world = World::new(&[
        ("tsconfig.json", TSCONFIG),
        ("web/counter.tsx", PACKAGES_ONLY),
        (".gitignore", "node_modules/\n"),
        (
            "node_modules/@types/react/package.json",
            "{\"name\":\"@types/react\",\"version\":\"19.0.0\",\"types\":\"index.d.ts\"}\n",
        ),
        (
            "node_modules/@types/react/index.d.ts",
            "export function useState<S>(initial: S): [S, (next: S) => void];\n\
             export function createRef<T>(): { current: T | null };\n",
        ),
    ]);
    world.private_home(true).await;
    world.commit();
    ingests_naming(&world, &[]);
}

/// A package name used before a project name: the project name is asked
/// first, so the gate opens with a tsconfig and without one.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_import_used_after_a_package_import_opens_the_gate() {
    for tsconfig in [true, false] {
        let mut files = vec![
            ("web/helpers.ts", HELPERS),
            ("web/counter.tsx", PACKAGE_FIRST),
        ];
        if tsconfig {
            files.push(("tsconfig.json", TSCONFIG));
        }
        let world = World::new(&files);
        world.private_home(true).await;
        passes(&world);
    }
}
