//! `cargo xtask gate-plan`: which tiers of the local gate a change set can affect (DL-440).
//!
//! The map is declared here and nowhere else: [`RULES`], an ordered path table, plus [`READS`],
//! the files a package's tests read from outside its own directory. The Cargo half comes from
//! `cargo metadata`: a changed path inside a Rust package selects that package and every package
//! that depends on it through a path dependency, across all three Cargo graphs.
//!
//! A path no rule names selects every tier, so an unknown change is never under-tested. A tier is
//! skipped only when the map says so, and the plan names every skipped tier with its reason.
//!
//! The local gate recipe (`docs/constitution/gate.md` §2.1) evaluates `--shell` and runs only what
//! the plan selects. Hosted CI does not read this map: its own path filters live in `ci_job.rs`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::ci_job;

/// One tier of the local gate recipe. Each name is the word the recipe passes to `runs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    OwnedPins,
    Lint,
    LocalOnly,
    Clippy,
    Discovery,
    Tests,
    /// xtask's own suite: it reads every package's source and the gate's configuration.
    GateTests,
    Doctests,
    Coverage,
    Size,
    Foundation,
    ToolSuites,
    FrontendStatic,
    VitestApp,
    VitestMobile,
    TauriClippy,
    TauriTest,
    MobileClippy,
    MobileTest,
    RealApp,
    E2e,
    TreeLeaks,
}

impl Tier {
    pub const ALL: [Tier; 22] = [
        Tier::OwnedPins,
        Tier::Lint,
        Tier::LocalOnly,
        Tier::Clippy,
        Tier::Discovery,
        Tier::Tests,
        Tier::GateTests,
        Tier::Doctests,
        Tier::Coverage,
        Tier::Size,
        Tier::Foundation,
        Tier::ToolSuites,
        Tier::FrontendStatic,
        Tier::VitestApp,
        Tier::VitestMobile,
        Tier::TauriClippy,
        Tier::TauriTest,
        Tier::MobileClippy,
        Tier::MobileTest,
        Tier::RealApp,
        Tier::E2e,
        Tier::TreeLeaks,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Tier::OwnedPins => "owned-pins",
            Tier::Lint => "lint",
            Tier::LocalOnly => "local-only",
            Tier::Clippy => "clippy",
            Tier::Discovery => "discovery",
            Tier::Tests => "tests",
            Tier::GateTests => "gate-tests",
            Tier::Doctests => "doctests",
            Tier::Coverage => "coverage",
            Tier::Size => "size",
            Tier::Foundation => "foundation",
            Tier::ToolSuites => "tool-suites",
            Tier::FrontendStatic => "frontend-static",
            Tier::VitestApp => "vitest-app",
            Tier::VitestMobile => "vitest-mobile",
            Tier::TauriClippy => "tauri-clippy",
            Tier::TauriTest => "tauri-test",
            Tier::MobileClippy => "mobile-clippy",
            Tier::MobileTest => "mobile-test",
            Tier::RealApp => "real-app",
            Tier::E2e => "e2e",
            Tier::TreeLeaks => "tree-leaks",
        }
    }

    /// What a change must touch for this tier to run: the skip reason when nothing did.
    fn selected_by(self) -> &'static str {
        match self {
            Tier::OwnedPins => "no Cargo.toml or Cargo.lock changed",
            Tier::Lint => "only prose changed",
            Tier::LocalOnly => "only prose changed, or tool-suites runs this suite with the rest",
            Tier::Clippy | Tier::Discovery => "no changed path reaches a workspace package",
            Tier::Coverage => COVERAGE_OFF_PUSH,
            Tier::Tests => {
                "no changed path reaches a workspace package with tests outside the foundation \
                 tier"
            }
            Tier::GateTests => "only prose or front end changed",
            Tier::Doctests => "no changed path reaches a workspace package with a library",
            Tier::Size => "no changed path reaches hylla-cli",
            Tier::Foundation => "no changed path reaches hylla-foundation",
            Tier::ToolSuites => {
                "no changed path is dev tooling, the gate recipe, or what declare and pair drive \
                 on the real desktop"
            }
            Tier::FrontendStatic => "no changed path is front-end source, config or lockfile",
            Tier::VitestApp => "no changed path is app front-end code or read by an app test",
            Tier::VitestMobile => "only prose changed",
            Tier::TauriClippy | Tier::TauriTest => "no changed path reaches app/src-tauri",
            Tier::MobileClippy | Tier::MobileTest => "no changed path reaches mobile/src-tauri",
            Tier::RealApp => {
                "no changed path reaches app/src-tauri, the app front end or the real-app specs"
            }
            Tier::E2e => "no changed path reaches hylla-fe-api, the app front end or its specs",
            Tier::TreeLeaks => "no suite ran",
        }
    }
}

/// The two vitest projects (`ci_job::VITEST_PROJECTS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Project {
    App,
    Mobile,
}

impl Project {
    pub fn dir(self) -> &'static str {
        match self {
            Project::App => "app",
            Project::Mobile => "mobile",
        }
    }
}

/// A path shape. Every directory ends in `/`.
pub enum Pat {
    Under(&'static str),
    UnderExt(&'static str, &'static str),
    /// Under the directory, and NOT with this extension.
    UnderNotExt(&'static str, &'static str),
    File(&'static str),
}

impl Pat {
    pub fn matches(&self, path: &str) -> bool {
        match self {
            Pat::Under(d) => path.starts_with(d),
            Pat::UnderExt(d, e) => path.starts_with(d) && path.ends_with(e),
            Pat::UnderNotExt(d, e) => path.starts_with(d) && !path.ends_with(e),
            Pat::File(f) => path == *f,
        }
    }
}

/// What a changed path selects.
pub enum Effect {
    /// Prose no build compiles and no test reads. Selects nothing.
    Prose,
    /// The Rust package owning the path, and everything that depends on it.
    Owner,
    /// The package at this directory, and everything that depends on it.
    PackageAt(&'static str),
    Tier(Tier),
    /// Only the vitest tests whose import graph holds this path (`vitest related`).
    VitestRelated(Project),
    /// One named test file of the project, relative to its directory.
    VitestFile(Project, &'static str),
    /// The project's whole suite.
    VitestFull(Project),
    Everything,
}

pub struct Rule {
    pub pat: Pat,
    pub effects: &'static [Effect],
    pub why: &'static str,
}

use Effect::{
    Everything, Owner, PackageAt, Prose, Tier as T, VitestFile, VitestFull, VitestRelated,
};

/// The map. The FIRST matching rule decides; a path no rule matches selects every tier.
pub const RULES: &[Rule] = &[
    // Files under prose-shaped paths that a suite reads as data come before the prose rules.
    Rule {
        pat: Pat::File("docs/constitution/gate.md"),
        effects: &[T(Tier::ToolSuites)],
        why: "lanes_test reads the gate recipe out of it",
    },
    Rule {
        pat: Pat::Under("docs/evidence/"),
        effects: &[Prose],
        why: "captured evidence",
    },
    Rule {
        pat: Pat::UnderExt("docs/", ".md"),
        effects: &[Prose],
        why: "Markdown prose under docs/",
    },
    Rule {
        pat: Pat::Under("graphify-out/"),
        effects: &[Prose],
        why: "the code-graph index, regenerated from the tree",
    },
    Rule {
        pat: Pat::File("HYLLA.md"),
        effects: &[Prose],
        why: "governance prose",
    },
    Rule {
        pat: Pat::File("CLAUDE.md"),
        effects: &[Prose],
        why: "governance prose",
    },
    Rule {
        pat: Pat::File("SPEC.md"),
        effects: &[Prose],
        why: "governance prose",
    },
    Rule {
        pat: Pat::File("CONTRIBUTING.md"),
        effects: &[Prose],
        why: "governance prose",
    },
    Rule {
        pat: Pat::File("CODE_OF_CONDUCT.md"),
        effects: &[Prose],
        why: "governance prose",
    },
    Rule {
        pat: Pat::File("PLANNING.md"),
        effects: &[Prose],
        why: "planning prose",
    },
    Rule {
        pat: Pat::File("README.md"),
        effects: &[Prose],
        why: "project prose; READS routes the tests that read it",
    },
    // The gate and hosted CI are defined here; a change to either is judged by everything.
    Rule {
        pat: Pat::Under("xtask/"),
        effects: &[Everything],
        why: "xtask defines the gate itself",
    },
    Rule {
        pat: Pat::Under(".github/"),
        effects: &[Everything],
        why: "hosted CI's definition",
    },
    Rule {
        pat: Pat::Under(".claude/tools/"),
        effects: &[
            T(Tier::ToolSuites),
            VitestFile(Project::App, "tests/self-pair/self-pair.test.ts"),
        ],
        why: "dev tooling; the app's self-pair test runs two of its suites",
    },
    Rule {
        pat: Pat::Under(".claude/hooks/"),
        effects: &[T(Tier::Lint), T(Tier::ToolSuites)],
        why: "hook guards; lint runs some suites, tool-suites the rest (build_nice_test.py)",
    },
    Rule {
        pat: Pat::Under(".githooks/"),
        effects: &[T(Tier::Lint)],
        why: "git hook guards, whose suites the lint tier runs",
    },
    Rule {
        pat: Pat::Under(".claude/"),
        effects: &[T(Tier::Lint), T(Tier::ToolSuites)],
        why: "Claude Code settings the hook and tool suites may read",
    },
    // What `lanes.py declare` and `pair` drive on the real desktop, which the tool suites build
    // and run (`lanes_declare_test.py`, `lanes_pair_test.py`). Held to the tool's own calls by
    // `a_change_to_what_declare_and_pair_drive_runs_the_tool_suites`.
    Rule {
        pat: Pat::File("app/src-tauri/src/lib.rs"),
        effects: &[Owner, T(Tier::ToolSuites)],
        why: "defines the remote_* commands declare and pair drive on the real desktop",
    },
    Rule {
        pat: Pat::File("app/src-tauri/capabilities/default.json"),
        effects: &[Owner, VitestFull(Project::App), T(Tier::ToolSuites)],
        why: "grants plugin:app|identifier, which declare and pair ask the real desktop",
    },
    Rule {
        pat: Pat::File("crates/hylla-settings/src/phone_link.rs"),
        effects: &[Owner, T(Tier::ToolSuites)],
        why: "the phone-link row declare and pair save on the real desktop",
    },
    Rule {
        pat: Pat::File("crates/hylla-settings/seed/phone_link_full_app.json"),
        effects: &[Owner, T(Tier::ToolSuites)],
        why: "the shipped list declare reads and puts on the real desktop",
    },
    // The Tauri crates' configs and assets are read by front-end tests as well.
    Rule {
        pat: Pat::UnderNotExt("app/src-tauri/", ".rs"),
        effects: &[Owner, VitestFull(Project::App)],
        why: "desktop app config or asset; app tests read the Tauri configs",
    },
    Rule {
        pat: Pat::UnderNotExt("mobile/src-tauri/", ".rs"),
        effects: &[Owner, VitestFull(Project::App)],
        why: "phone app config or asset; app tests read the Tauri configs",
    },
    Rule {
        pat: Pat::Under("app/src-tauri/"),
        effects: &[Owner],
        why: "desktop app Rust",
    },
    Rule {
        pat: Pat::Under("mobile/src-tauri/"),
        effects: &[Owner],
        why: "phone app Rust",
    },
    Rule {
        pat: Pat::Under("crates/hylla-llm/tests/fixtures/"),
        effects: &[Owner, PackageAt("crates/hylla-test-support/")],
        why: "provider fixtures the shared fixture server compiles in",
    },
    Rule {
        pat: Pat::Under("crates/"),
        effects: &[Owner],
        why: "a workspace crate",
    },
    Rule {
        pat: Pat::File("app/src/lib/remote/rpc-vectors.json"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            T(Tier::E2e),
            T(Tier::RealApp),
            PackageAt("app/src-tauri/"),
        ],
        why: "app source the desktop app compiles in as its RPC test vectors",
    },
    Rule {
        pat: Pat::File("app/src/lib/board-sync-vectors.json"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            PackageAt("crates/hylla-fe-api/"),
        ],
        why: "the fe-api board-sync tests hold the app's test desktop to these vectors",
    },
    Rule {
        pat: Pat::File("app/src/modules/notices/private-words.json"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            T(Tier::E2e),
            T(Tier::RealApp),
            PackageAt("app/src-tauri/"),
        ],
        why: "app source the desktop app compiles in as the words its notices keep private",
    },
    Rule {
        pat: Pat::File("app/src/settings/settingLabels.json"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            T(Tier::E2e),
            T(Tier::RealApp),
            PackageAt("crates/hylla-settings/"),
        ],
        why: "the setting names hylla-settings writes; its test holds the file equal to its table",
    },
    Rule {
        pat: Pat::Under("app/src/"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            T(Tier::E2e),
            T(Tier::RealApp),
        ],
        why: "app front-end source, which the desktop app embeds and the browser tier serves",
    },
    Rule {
        pat: Pat::Under("app/tests/e2e/"),
        effects: &[T(Tier::FrontendStatic), T(Tier::E2e)],
        why: "the Playwright specs",
    },
    Rule {
        pat: Pat::Under("app/tests/real-app/"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            T(Tier::RealApp),
        ],
        why: "the real-app specs",
    },
    Rule {
        pat: Pat::Under("app/tests/"),
        effects: &[T(Tier::FrontendStatic), VitestRelated(Project::App)],
        why: "app tests run by vitest",
    },
    Rule {
        pat: Pat::Under("app/"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestFull(Project::App),
            T(Tier::E2e),
            T(Tier::RealApp),
        ],
        why: "app build config, lockfile, page or asset",
    },
    Rule {
        pat: Pat::Under("mobile/"),
        effects: &[T(Tier::FrontendStatic), VitestFull(Project::Mobile)],
        why: "phone scripts, config or lockfile",
    },
];

/// `(reader package dir, file)`: files a package's TESTS read at run time from outside its own
/// directory, which its dependency edges do not route to it. A change to one selects the reader
/// alone, since nothing is compiled from it. A file compiled in (`include_str!` and kin) changes
/// every dependent too, so it is a [`RULES`] entry instead. Both are held to the source by
/// `every_read_out_of_a_package_is_routed_to_its_reader`.
pub const READS: &[(&str, &str)] = &[
    // The reasoning-effort domain test reads the surfaces that spell the domain out.
    ("crates/hylla-config/", "README.md"),
    (
        "crates/hylla-config/",
        "crates/hylla-mcp/src/tools/settings.rs",
    ),
    (
        "crates/hylla-config/",
        "app/src/settings/sections/AlgoModelsPanel.tsx",
    ),
    (
        "crates/hylla-config/",
        "app/tests/e2e/settings-algo-models.spec.ts",
    ),
    ("crates/hylla-config/", "app/src/lib/hylla/types.ts"),
    // The shipped-defaults test reads the measured golden benchmark.
    (
        "crates/hylla-mcp/",
        "crates/hylla-bench/tests/fixtures/golden/openrouter.json",
    ),
    // The e2e embedding declaration is the one the fixture tests check against.
    (
        "crates/hylla-test-support/",
        "app/tests/e2e/fixtures/embedding-declaration.json",
    ),
    // The app and the desktop say an item's Markdown as the same plain words.
    (
        "crates/hylla-work/",
        "app/src/modules/markdown/plain-words-vectors.json",
    ),
    // The desktop crate's tests hold its Rust to the front end's own copies. Nothing depends on
    // the desktop crate, so a compiled-in read selects everything it reaches as well.
    ("app/src-tauri/", ".claude/tools/focus.py"),
    // The background launcher asks it for the declared scratch root its shared folder sits in.
    ("app/src-tauri/", ".claude/tools/reap.py"),
    ("app/src-tauri/", "app/src/lib/appStore.ts"),
    (
        "app/src-tauri/",
        "app/src/modules/terminal/lib/useTerminalSession.ts",
    ),
    ("app/src-tauri/", "app/src/modules/settings/replayRing.ts"),
    ("app/src-tauri/", "app/src/modules/theme/validateTheme.ts"),
    (
        "app/src-tauri/",
        "app/src/modules/terminal/lib/terminalOwner.ts",
    ),
];

/// Which Cargo graph a package belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Graph {
    Workspace,
    Desktop,
    Mobile,
}

/// The three Cargo graphs, by root manifest. `ci_job::DENY_MANIFESTS` names the same three.
pub const GRAPHS: &[(Graph, &str)] = &[
    (Graph::Workspace, "Cargo.toml"),
    (Graph::Desktop, "app/src-tauri/Cargo.toml"),
    (Graph::Mobile, "mobile/src-tauri/Cargo.toml"),
];

#[derive(Clone, Debug)]
pub struct Package {
    pub name: String,
    /// Root-relative, ending in `/`.
    pub dir: String,
    pub graph: Graph,
    pub lib: bool,
    /// Root-relative directories of its path dependencies, of every kind.
    pub deps: Vec<String>,
}

pub struct Packages(pub Vec<Package>);

impl Packages {
    /// Every package of the three graphs, from `cargo metadata --no-deps`.
    pub fn load(root: &Path) -> Result<Packages> {
        let root = root
            .canonicalize()
            .with_context(|| format!("resolving {}", root.display()))?;
        let mut out = Vec::new();
        for (graph, manifest) in GRAPHS {
            let o = Command::new("cargo")
                .args([
                    "metadata",
                    "--no-deps",
                    "--format-version",
                    "1",
                    "--manifest-path",
                    manifest,
                ])
                .current_dir(&root)
                .output()
                .context("failed to spawn `cargo metadata`")?;
            if !o.status.success() {
                bail!(
                    "`cargo metadata --manifest-path {manifest}` exited with {}:\n{}",
                    o.status,
                    String::from_utf8_lossy(&o.stderr)
                );
            }
            let doc: serde_json::Value = serde_json::from_slice(&o.stdout)
                .with_context(|| format!("parsing cargo metadata for {manifest}"))?;
            out.extend(packages_from_metadata(&root, *graph, &doc)?);
        }
        Ok(Packages(out))
    }

    /// The package whose directory holds `path`: the deepest one, since packages may nest.
    pub fn owner(&self, path: &str) -> Option<usize> {
        self.0
            .iter()
            .enumerate()
            .filter(|(_, p)| path.starts_with(&p.dir))
            .max_by_key(|(_, p)| p.dir.len())
            .map(|(i, _)| i)
    }

    pub fn at(&self, dir: &str) -> Option<usize> {
        self.0.iter().position(|p| p.dir == dir)
    }

    /// `roots` and every package that depends on one of them, transitively.
    pub fn dependents_closure(&self, roots: &BTreeSet<usize>) -> BTreeSet<usize> {
        let mut seen = roots.clone();
        let mut queue: VecDeque<usize> = roots.iter().copied().collect();
        while let Some(i) = queue.pop_front() {
            let dir = &self.0[i].dir;
            for (j, p) in self.0.iter().enumerate() {
                if p.deps.iter().any(|d| d == dir) && seen.insert(j) {
                    queue.push_back(j);
                }
            }
        }
        seen
    }
}

fn rel_dir(root: &Path, abs: &Path) -> Result<String> {
    let rel = abs.strip_prefix(root).with_context(|| {
        format!(
            "{} lies outside the repository {}",
            abs.display(),
            root.display()
        )
    })?;
    let mut s = rel.to_string_lossy().replace('\\', "/");
    if !s.is_empty() {
        s.push('/');
    }
    Ok(s)
}

/// Packages out of one `cargo metadata --no-deps` document. Paths are made root-relative against
/// the canonical `root`; a path dependency outside the repository is refused, since no gate here
/// can test it.
pub fn packages_from_metadata(
    root: &Path,
    graph: Graph,
    doc: &serde_json::Value,
) -> Result<Vec<Package>> {
    let mut out = Vec::new();
    let pkgs = doc["packages"]
        .as_array()
        .context("cargo metadata has no packages array")?;
    for p in pkgs {
        let name = p["name"].as_str().context("package without a name")?;
        let manifest = PathBuf::from(
            p["manifest_path"]
                .as_str()
                .context("package without a manifest_path")?,
        );
        let manifest = manifest.canonicalize().unwrap_or(manifest);
        let dir = rel_dir(
            root,
            manifest
                .parent()
                .context("manifest_path has no parent directory")?,
        )?;
        let lib = p["targets"].as_array().is_some_and(|ts| {
            ts.iter().any(|t| {
                t["kind"].as_array().is_some_and(|k| {
                    k.iter()
                        .any(|k| matches!(k.as_str(), Some("lib" | "rlib" | "proc-macro")))
                })
            })
        });
        let mut deps = Vec::new();
        for d in p["dependencies"].as_array().into_iter().flatten() {
            if let Some(path) = d["path"].as_str() {
                let path = PathBuf::from(path);
                let path = path.canonicalize().unwrap_or(path);
                deps.push(
                    rel_dir(root, &path)
                        .with_context(|| format!("{name}: path dependency {}", d["name"]))?,
                );
            }
        }
        out.push(Package {
            name: name.to_owned(),
            dir,
            graph,
            lib,
            deps,
        });
    }
    Ok(out)
}

/// A rule that selects nothing.
pub fn is_prose(rule: &Rule) -> bool {
    rule.effects.iter().all(|e| matches!(e, Prose))
}

/// A rule whose every effect is a front-end tier: DL-440 runs no cargo test for it.
pub fn is_front_end(rule: &Rule) -> bool {
    !is_prose(rule)
        && rule.effects.iter().all(|e| {
            matches!(
                e,
                Prose
                    | VitestRelated(_)
                    | VitestFile(..)
                    | VitestFull(_)
                    | T(Tier::FrontendStatic | Tier::E2e | Tier::RealApp)
            )
        })
}

/// The rule deciding `path`, or `None` when the map does not know it.
pub fn rule_for(path: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.pat.matches(path))
}

/// Whether the real-app and e2e tiers may run on the base's prebuilt binaries (DL-591 item 3):
/// only when the map calls every changed path prose or front end, so no byte any binary is built
/// from differs. A file a crate compiles in has its own rule naming the crate, which is why this
/// asks the map and never a path's suffix. A file a Tauri crate's checks read holds that crate to
/// it, so its binary is built from the lane too. `Err` names the first path that may reach a
/// binary.
pub fn prebuilt_backend(changed: &[String]) -> Result<String, String> {
    for path in changed {
        if let Some((reader, _)) = READS.iter().find(|(reader, file)| {
            file == path
                && GRAPHS.iter().any(|(g, m)| {
                    *g != Graph::Workspace && m.strip_suffix("Cargo.toml") == Some(*reader)
                })
        }) {
            return Err(format!("{path}: the Tauri crate at {reader} reads it"));
        }
        match rule_for(path) {
            None => return Err(format!("{path}: no rule in the map names it")),
            Some(r) if !is_prose(r) && !is_front_end(r) => {
                return Err(format!("{path}: {}", r.why));
            }
            Some(_) => {}
        }
    }
    Ok(format!(
        "{} path(s), each prose or front end by the gate map",
        changed.len()
    ))
}

/// How much of one vitest project runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Vitest {
    None,
    /// Repo-relative paths whose dependent tests run.
    Related(BTreeSet<String>),
    Full,
}

pub struct Plan {
    /// Why every tier runs, when one path forces it.
    pub everything: Option<String>,
    /// Package indices the change reaches.
    pub reached: BTreeSet<usize>,
    pub decisions: Vec<(Tier, Result<String, String>)>,
    pub app: Vitest,
    pub mobile: Vitest,
    /// Each changed path and what it selected, for the report.
    pub routes: Vec<(String, String)>,
}

impl Plan {
    pub fn workspace<'a>(&self, pkgs: &'a Packages) -> Vec<&'a Package> {
        self.reached
            .iter()
            .map(|i| &pkgs.0[*i])
            .filter(|p| p.graph == Graph::Workspace)
            .collect()
    }
}

/// Why the push gate never runs coverage: it reruns every Rust test instrumented, so a push would
/// run them twice (DL-591 item 2). `cargo xtask ci` and `.github/workflows/coverage.yml` keep it.
pub const COVERAGE_OFF_PUSH: &str = "nightly on GitHub and before a release (`cargo xtask ci`); \
     the push gate runs the Rust tests once (DL-591)";

const FOUNDATION: &str = "hylla-foundation";
const CLI: &str = "hylla-cli";
const FE_API: &str = "hylla-fe-api";

/// The plan for `changed`, repo-relative paths. Pure: the tests drive it with any path set.
pub fn plan(pkgs: &Packages, changed: &[String]) -> Plan {
    plan_with(pkgs, changed, READS)
}

fn force(why: String, everything: &mut Option<String>) {
    everything.get_or_insert(why);
}

type Reads = [(&'static str, &'static str)];

fn plan_with(pkgs: &Packages, changed: &[String], reads: &Reads) -> Plan {
    let mut everything: Option<String> = None;
    let mut roots: BTreeSet<usize> = BTreeSet::new();
    let mut direct: BTreeSet<usize> = BTreeSet::new();
    let mut hit: BTreeMap<Tier, String> = BTreeMap::new();
    let mut app = Vitest::None;
    let mut mobile = Vitest::None;
    let mut routes = Vec::new();
    let mut not_prose: Option<&str> = None;

    let related = |v: &mut Vitest, p: String| match v {
        Vitest::Full => {}
        Vitest::Related(s) => {
            s.insert(p);
        }
        Vitest::None => *v = Vitest::Related(BTreeSet::from([p])),
    };

    for path in changed {
        let readers: Vec<&str> = reads
            .iter()
            .filter(|(_, f)| f == path)
            .map(|(r, _)| *r)
            .collect();
        let Some(rule) = rule_for(path) else {
            force(
                format!("{path}: no rule in the map names it"),
                &mut everything,
            );
            routes.push((path.clone(), "UNKNOWN: every tier".to_owned()));
            continue;
        };
        let mut said: Vec<String> = Vec::new();
        for e in rule.effects {
            match e {
                Prose => {}
                Everything => {
                    force(format!("{path}: {}", rule.why), &mut everything);
                    said.push("every tier".to_owned());
                }
                Owner => match pkgs.owner(path) {
                    Some(i) => {
                        roots.insert(i);
                        said.push(format!("package {}", pkgs.0[i].name));
                    }
                    None => {
                        force(format!("{path}: no package owns it"), &mut everything);
                        said.push("no owning package: every tier".to_owned());
                    }
                },
                PackageAt(dir) => match pkgs.at(dir) {
                    Some(i) => {
                        roots.insert(i);
                        said.push(format!("package {}", pkgs.0[i].name));
                    }
                    None => {
                        force(
                            format!("{path}: the map names {dir}, which holds no package"),
                            &mut everything,
                        );
                        said.push("stale map entry: every tier".to_owned());
                    }
                },
                T(t) => {
                    hit.entry(*t)
                        .or_insert_with(|| format!("{path}: {}", rule.why));
                    said.push(t.name().to_owned());
                }
                VitestRelated(Project::App) => {
                    related(&mut app, path.clone());
                    said.push("vitest-app related".to_owned());
                }
                VitestRelated(Project::Mobile) => {
                    related(&mut mobile, path.clone());
                    said.push("vitest-mobile related".to_owned());
                }
                VitestFile(proj, f) => {
                    let v = if *proj == Project::App {
                        &mut app
                    } else {
                        &mut mobile
                    };
                    related(v, format!("{}/{f}", proj.dir()));
                    said.push(format!("{}/{f}", proj.dir()));
                }
                VitestFull(proj) => {
                    if *proj == Project::App {
                        app = Vitest::Full;
                    } else {
                        mobile = Vitest::Full;
                    }
                    said.push(format!("vitest-{} whole", proj.dir()));
                }
            }
        }
        for reader in &readers {
            match pkgs.at(reader) {
                Some(i) => {
                    direct.insert(i);
                    said.push(format!("read by {}'s tests", pkgs.0[i].name));
                }
                None => {
                    force(
                        format!("{path}: READS names {reader}, which holds no package"),
                        &mut everything,
                    );
                }
            }
        }
        let prose = is_prose(rule) && readers.is_empty();
        if !prose {
            not_prose.get_or_insert(path);
        }
        if !is_prose(rule) && !is_front_end(rule) {
            hit.entry(Tier::GateTests)
                .or_insert_with(|| format!("{path}: xtask's tests hold the gate to the tree"));
        }
        routes.push((
            path.clone(),
            if said.is_empty() {
                format!("nothing ({})", rule.why)
            } else {
                said.join(", ")
            },
        ));
    }

    // Repository-wide guards: lint's case and pin checks, the machine-path scan, and the
    // phone suite's team-id search all read every tracked file, so any non-prose change owes them.
    if let Some(p) = not_prose {
        let why = format!("{p}: not prose, and these guards read every tracked file");
        hit.entry(Tier::Lint).or_insert_with(|| why.clone());
        hit.entry(Tier::LocalOnly).or_insert_with(|| why.clone());
        mobile = Vitest::Full;
        hit.entry(Tier::VitestMobile).or_insert(why);
    }
    for path in changed {
        let file = path.rsplit('/').next().unwrap_or(path);
        if file == "Cargo.toml" || file == "Cargo.lock" {
            hit.entry(Tier::OwnedPins)
                .or_insert_with(|| format!("{path}: a Cargo manifest"));
        }
    }

    let reached: BTreeSet<usize> = if everything.is_some() {
        (0..pkgs.0.len()).collect()
    } else {
        let mut r = pkgs.dependents_closure(&roots);
        r.extend(direct);
        r
    };
    if everything.is_some() {
        app = Vitest::Full;
        mobile = Vitest::Full;
    }

    let names = |g: Graph| -> Vec<&str> {
        reached
            .iter()
            .map(|i| &pkgs.0[*i])
            .filter(|p| p.graph == g)
            .map(|p| p.name.as_str())
            .collect()
    };
    let ws = names(Graph::Workspace);
    let has = |n: &str| ws.contains(&n);
    let list = |v: &[&str]| -> String {
        if v.len() > 6 {
            format!("{} packages, {} and more", v.len(), v[..6].join(", "))
        } else {
            v.join(", ")
        }
    };
    let ws_why = (!ws.is_empty()).then(|| format!("reaches {}", list(&ws)));
    let tested: Vec<&str> = ws.iter().copied().filter(|n| *n != FOUNDATION).collect();
    let libs: Vec<&str> = reached
        .iter()
        .map(|i| &pkgs.0[*i])
        .filter(|p| p.graph == Graph::Workspace && p.lib)
        .map(|p| p.name.as_str())
        .collect();
    let desktop = names(Graph::Desktop);
    let phone = names(Graph::Mobile);

    let mut decisions: Vec<(Tier, Result<String, String>)> = Vec::new();
    for t in Tier::ALL {
        if t == Tier::Coverage {
            decisions.push((t, Err(COVERAGE_OFF_PUSH.to_owned())));
            continue;
        }
        // Both would repeat a suite a sibling tier already runs over everything.
        if everything.is_some() && matches!(t, Tier::LocalOnly | Tier::GateTests) {
            let sibling = if t == Tier::LocalOnly {
                "tool-suites"
            } else {
                "tests"
            };
            decisions.push((
                t,
                Err(format!(
                    "every tier runs, and {sibling} runs this suite with the rest"
                )),
            ));
            continue;
        }
        let run: Option<String> = if let Some(why) = &everything {
            Some(format!("every tier: {why}"))
        } else {
            match t {
                Tier::Clippy | Tier::Discovery => ws_why.clone(),
                Tier::Tests => (!tested.is_empty()).then(|| format!("reaches {}", list(&tested))),
                Tier::Doctests => (!libs.is_empty()).then(|| format!("reaches {}", list(&libs))),
                Tier::Size => has(CLI).then(|| format!("reaches {CLI}")),
                Tier::Foundation => has(FOUNDATION).then(|| format!("reaches {FOUNDATION}")),
                Tier::TauriClippy | Tier::TauriTest => {
                    (!desktop.is_empty()).then(|| format!("reaches {}", desktop.join(", ")))
                }
                Tier::MobileClippy | Tier::MobileTest => {
                    (!phone.is_empty()).then(|| format!("reaches {}", phone.join(", ")))
                }
                Tier::RealApp => hit.get(&t).cloned().or_else(|| {
                    (!desktop.is_empty()).then(|| format!("reaches {}", desktop.join(", ")))
                }),
                Tier::E2e => hit
                    .get(&t)
                    .cloned()
                    .or_else(|| has(FE_API).then(|| format!("reaches {FE_API}, the devserver"))),
                Tier::VitestApp => match &app {
                    Vitest::None => None,
                    Vitest::Full => Some("the whole app suite".to_owned()),
                    Vitest::Related(s) => {
                        Some(format!("the tests importing {} changed file(s)", s.len()))
                    }
                },
                Tier::VitestMobile => hit.get(&t).cloned().or_else(|| {
                    (mobile != Vitest::None).then(|| "the phone scripts' suite".to_owned())
                }),
                Tier::LocalOnly => {
                    if hit.contains_key(&Tier::ToolSuites) {
                        None
                    } else {
                        hit.get(&t).cloned()
                    }
                }
                Tier::TreeLeaks => None,
                _ => hit.get(&t).cloned(),
            }
        };
        decisions.push((t, run.ok_or_else(|| t.selected_by().to_owned())));
    }
    // After every suite, since any of them could have written into the tree.
    let suites = [
        Tier::Tests,
        Tier::GateTests,
        Tier::Doctests,
        Tier::Coverage,
        Tier::Foundation,
        Tier::ToolSuites,
        Tier::VitestApp,
        Tier::VitestMobile,
        Tier::TauriTest,
        Tier::MobileTest,
        Tier::RealApp,
        Tier::E2e,
    ];
    let ran: Vec<&str> = decisions
        .iter()
        .filter(|(t, r)| suites.contains(t) && r.is_ok())
        .map(|(t, _)| t.name())
        .collect();
    if !ran.is_empty() {
        for (t, r) in &mut decisions {
            if *t == Tier::TreeLeaks {
                *r = Ok(format!("after {}", ran.join(", ")));
            }
        }
    }
    Plan {
        everything,
        reached,
        decisions,
        app,
        mobile,
        routes,
    }
}

/// `s` as one single-quoted shell word.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn sh_array(name: &str, words: &[String]) -> String {
    let w: Vec<String> = words.iter().map(|w| sh_quote(w)).collect();
    format!("{name}=({})", w.join(" "))
}

/// The plan as bash assignments for the gate recipe to `eval`. `GATE_PLAN_DONE=1` is the last
/// line, so a truncated plan is told apart from a complete one.
pub fn shell(root: &Path, pkgs: &Packages, p: &Plan) -> Vec<String> {
    let mut out = Vec::new();
    for (t, r) in &p.decisions {
        let var = t.name().replace('-', "_");
        let (on, why) = match r {
            Ok(w) => (1, w),
            Err(w) => (0, w),
        };
        out.push(format!("GATE_RUN_{var}={on}"));
        out.push(format!("GATE_WHY_{var}={}", sh_quote(why)));
    }
    let ws = p.workspace(pkgs);
    let scope = |filter: &dyn Fn(&Package) -> bool, tail: &[&str]| -> Vec<String> {
        if p.everything.is_some() {
            return vec!["--workspace".to_owned()];
        }
        let mut v: Vec<String> = ws
            .iter()
            .filter(|x| filter(x))
            .flat_map(|x| ["-p".to_owned(), x.name.clone()])
            .collect();
        v.extend(tail.iter().map(|s| (*s).to_owned()));
        v
    };
    out.push(sh_array("GATE_SCOPE", &scope(&|_| true, &[])));
    // A narrowed run can reach a package with no tests of its own; that is the truth about the
    // package, so nextest says so and passes. The selection is by package, never by filter.
    out.push(sh_array(
        "GATE_TEST_SCOPE",
        &scope(&|x| x.name != FOUNDATION, &["--no-tests=warn"]),
    ));
    out.push(sh_array("GATE_DOC_SCOPE", &scope(&|x| x.lib, &[])));
    out.push(format!(
        "GATE_PARTITIONS={}",
        if p.everything.is_some() { 6 } else { 1 }
    ));
    let vitest = |v: &Vitest| -> Vec<String> {
        let base = ["run", "--allowOnly=false"].map(str::to_owned);
        match v {
            Vitest::None => Vec::new(),
            Vitest::Full => base.to_vec(),
            Vitest::Related(files) => {
                // `related` matches a test's module ids, which are absolute paths. A changed
                // file no test imports selects no test, which is a pass with nothing to run.
                let mut a: Vec<String> = ["related", "--run", "--allowOnly=false"]
                    .map(str::to_owned)
                    .to_vec();
                a.push("--passWithNoTests".to_owned());
                a.extend(
                    files
                        .iter()
                        .map(|f| root.join(f).to_string_lossy().into_owned()),
                );
                a
            }
        }
    };
    out.push(sh_array("GATE_VITEST_APP", &vitest(&p.app)));
    out.push(sh_array("GATE_VITEST_MOBILE", &vitest(&p.mobile)));
    out.push("GATE_PLAN_DONE=1".to_owned());
    out
}

/// The human report, for stderr and for a lane reading what it owes.
pub fn report(pkgs: &Packages, p: &Plan, base: &str, changed: usize) -> Vec<String> {
    let mut out = vec![format!(
        "gate-plan: {changed} changed path(s) against {base}"
    )];
    for (path, what) in &p.routes {
        out.push(format!("  {path} -> {what}"));
    }
    if let Some(why) = &p.everything {
        out.push(format!("gate-plan: EVERY TIER RUNS ({why})"));
    }
    let ws: Vec<&str> = p.workspace(pkgs).iter().map(|x| x.name.as_str()).collect();
    out.push(format!(
        "gate-plan: {} workspace package(s): {}",
        ws.len(),
        if p.everything.is_some() {
            "--workspace".to_owned()
        } else {
            ws.join(" ")
        }
    ));
    for (t, r) in &p.decisions {
        match r {
            Ok(w) => out.push(format!("  RUN   {:<16} {w}", t.name())),
            Err(w) => out.push(format!("  SKIP  {:<16} {w}", t.name())),
        }
    }
    out
}

/// Every path that differs from `base`: committed, staged, unstaged, and untracked but not
/// ignored. A lane's new file is never staged, so leaving untracked files out would under-test.
pub fn changed_paths(root: &Path, base: &str) -> Result<Vec<String>> {
    let mut set: BTreeSet<String> = ci_job::changed_files(root, &[base])?.into_iter().collect();
    let untracked = ci_job::git(root, &["ls-files", "--others", "--exclude-standard"])?
        .context("`git ls-files --others --exclude-standard` failed")?;
    set.extend(
        untracked
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_owned),
    );
    Ok(set.into_iter().collect())
}

const USAGE: &str = "usage: cargo xtask gate-plan [--base <rev> | --path <p>...] [--shell] | --backend [--path <p>...]";

/// `cargo xtask gate-plan [--base <rev> | --path <p>...] [--shell]`. `--path` asks the map about
/// named paths instead of the change set: for reading the map, never for gating, which is why the
/// recipe never passes it. `--backend` prints `shared` or `lane`, a tab, and why, for the named
/// paths: `lanes.py gate-backend` asks it about the tree's diff against the base's TIP, a
/// different change set from the plan's merge-base one.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let mut base_arg: Option<String> = None;
    let mut paths: Vec<String> = Vec::new();
    let mut shell_out = false;
    let mut backend = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--base" => {
                base_arg = Some(
                    it.next()
                        .filter(|b| !b.is_empty())
                        .context("gate-plan: --base needs a revision")?
                        .clone(),
                )
            }
            "--path" => paths.push(
                it.next()
                    .filter(|p| !p.is_empty())
                    .context("gate-plan: --path needs a repo-relative path")?
                    .clone(),
            ),
            "--shell" => shell_out = true,
            "--backend" => backend = true,
            other => bail!("gate-plan: unexpected argument '{other}'\n{USAGE}"),
        }
    }
    if base_arg.is_some() && !paths.is_empty() {
        bail!("gate-plan: --base and --path are two different change sets; pass one\n{USAGE}");
    }
    if backend {
        if base_arg.is_some() || shell_out {
            bail!("gate-plan: --backend takes only --path\n{USAGE}");
        }
        match prebuilt_backend(&paths) {
            Ok(why) => println!("shared\t{why}"),
            Err(why) => println!("lane\t{why}"),
        }
        return Ok(());
    }
    // The map's vitest half names two projects; a third would be a suite it never selects. Only
    // assignments may reach stdout, since the recipe evaluates it.
    let problems = ci_job::vitest_projects_problems_in(root)?;
    if !problems.is_empty() {
        bail!(
            "gate-plan: the vitest projects disagree with the map:\n  {}",
            problems.join("\n  ")
        );
    }
    let pkgs = Packages::load(root)?;
    let (label, changed) = match base_arg {
        _ if !paths.is_empty() => ("the paths named by --path".to_owned(), Some(paths)),
        Some(rev) => {
            let mb = ci_job::git(root, &["merge-base", "HEAD", &rev])?
                .with_context(|| format!("gate-plan: no merge-base between HEAD and {rev}"))?;
            (
                format!("{rev} (merge-base {})", short(&mb)),
                Some(changed_paths(root, &mb)?),
            )
        }
        None => match ci_job::local_base(root)? {
            Some((label, mb)) => (
                format!("{label} (merge-base {})", short(&mb)),
                Some(changed_paths(root, &mb)?),
            ),
            None => ("nothing: no upstream and no origin/main".to_owned(), None),
        },
    };
    let p = match &changed {
        Some(c) => plan(&pkgs, c),
        None => {
            let mut p = plan(&pkgs, &["<no base>".to_owned()]);
            p.routes.clear();
            p
        }
    };
    for line in report(&pkgs, &p, &label, changed.as_ref().map_or(0, Vec::len)) {
        eprintln!("{line}");
    }
    if shell_out {
        for line in shell(root, &pkgs, &p) {
            println!("{line}");
        }
    }
    Ok(())
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(12)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        crate::workspace_root().expect("the test binary runs inside the workspace")
    }

    fn real() -> Packages {
        Packages::load(&root()).expect("cargo metadata over the three graphs")
    }

    fn of(pkgs: &Packages, files: &[&str]) -> Plan {
        let files: Vec<String> = files.iter().map(|s| (*s).to_owned()).collect();
        plan(pkgs, &files)
    }

    fn run_set(p: &Plan) -> BTreeSet<&'static str> {
        p.decisions
            .iter()
            .filter(|(_, r)| r.is_ok())
            .map(|(t, _)| t.name())
            .collect()
    }

    fn ws_names(pkgs: &Packages, p: &Plan) -> BTreeSet<String> {
        p.workspace(pkgs).iter().map(|x| x.name.clone()).collect()
    }

    /// Every package that depends on `name`, transitively, computed from the manifests' own
    /// path tables rather than from the closure under test.
    fn dependents_by_toml(pkgs: &Packages, name: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::from([name.to_owned()]);
        loop {
            let before = out.len();
            for p in &pkgs.0 {
                let text = std::fs::read_to_string(root().join(&p.dir).join("Cargo.toml"))
                    .expect("manifest");
                let doc: toml::Table = text.parse().expect("manifest parses");
                let mut deps: Vec<String> = Vec::new();
                for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
                    if let Some(t) = doc.get(key).and_then(|d| d.as_table()) {
                        deps.extend(t.keys().cloned());
                    }
                }
                if deps.iter().any(|d| out.contains(d)) {
                    out.insert(p.name.clone());
                }
            }
            if out.len() == before {
                return out;
            }
        }
    }

    #[test]
    fn a_leaf_crate_change_selects_it_and_its_dependents_only() {
        let pkgs = real();
        let p = of(&pkgs, &["crates/mapeq/src/lib.rs"]);
        assert!(p.everything.is_none(), "{:?}", p.everything);
        let got = ws_names(&pkgs, &p);
        let want: BTreeSet<String> = dependents_by_toml(&pkgs, "mapeq")
            .into_iter()
            .filter(|n| {
                pkgs.0
                    .iter()
                    .any(|x| &x.name == n && x.graph == Graph::Workspace)
            })
            .collect();
        assert_eq!(got, want);
        assert!(
            got.contains("mapeq") && got.contains("hylla-search"),
            "{got:?}"
        );
        // A dependency of the changed crate's dependents is not a dependent.
        for not in ["hylla-model", "hylla-storage", "hylla-remote-link", "xtask"] {
            assert!(!got.contains(not), "{not} selected: {got:?}");
        }
        assert!(
            got.len()
                < pkgs
                    .0
                    .iter()
                    .filter(|x| x.graph == Graph::Workspace)
                    .count()
        );
        let runs = run_set(&p);
        for t in ["clippy", "tests", "lint"] {
            assert!(runs.contains(t), "{t}: {runs:?}");
        }
    }

    /// The app and `hylla-work` hold one set of plain-word vectors: a change to it alone runs the
    /// Rust tests that read it, not only the app's.
    #[test]
    fn the_plain_words_vectors_alone_select_hylla_works_tests() {
        let pkgs = real();
        let p = of(
            &pkgs,
            &["app/src/modules/markdown/plain-words-vectors.json"],
        );
        assert!(p.everything.is_none(), "{:?}", p.everything);
        let got = ws_names(&pkgs, &p);
        assert!(got.contains("hylla-work"), "{got:?}");
        assert!(run_set(&p).contains("tests"), "{:?}", run_set(&p));
    }

    #[test]
    fn an_unknown_path_selects_every_tier() {
        let pkgs = real();
        for f in [
            "some/new/dir/file.txt",
            "Cargo.lock",
            "fixtures/e2e-seed/src/lib.rs",
        ] {
            let p = of(&pkgs, &[f, "docs/notes.md"]);
            assert!(p.everything.is_some(), "{f}");
            // Every tier but two whose suites a sibling already runs over everything, and
            // coverage, which never runs on a push.
            let runs = run_set(&p);
            assert_eq!(runs.len(), Tier::ALL.len() - 3, "{f}: {runs:?}");
            assert!(!runs.contains("local-only") && runs.contains("tool-suites"));
            assert!(!runs.contains("gate-tests") && runs.contains("tests"));
            assert_eq!(p.app, Vitest::Full);
            let sh = shell(&root(), &pkgs, &p);
            assert!(
                sh.contains(&"GATE_SCOPE=('--workspace')".to_owned()),
                "{sh:?}"
            );
            assert!(sh.contains(&"GATE_PARTITIONS=6".to_owned()), "{sh:?}");
        }
    }

    /// DL-591 item 2: whatever changed, the push gate never selects coverage, which reruns every
    /// Rust test instrumented, and it names where coverage runs instead.
    #[test]
    fn the_push_gate_runs_the_rust_tests_once() {
        let pkgs = real();
        for files in [
            &["crates/mapeq/src/lib.rs"][..],
            &["Cargo.lock"],
            &["some/new/dir/file.txt"],
            &["xtask/src/main.rs"],
        ] {
            let p = of(&pkgs, files);
            let cov = p
                .decisions
                .iter()
                .find(|(t, _)| *t == Tier::Coverage)
                .expect("the plan decides coverage");
            assert_eq!(
                cov.1,
                Err(COVERAGE_OFF_PUSH.to_owned()),
                "{files:?} selected coverage on a push"
            );
            assert!(run_set(&p).contains("tests"), "{files:?}: no test tier ran");
        }
        assert!(COVERAGE_OFF_PUSH.contains("nightly on GitHub and before a release"));
        // `cargo xtask ci`, the before-a-release run, still owns coverage.
        let main = std::fs::read_to_string(root().join("xtask/src/main.rs")).unwrap();
        assert!(
            main.contains("(\"test + coverage\", |_| coverage())"),
            "cargo xtask ci no longer runs coverage"
        );
    }

    #[test]
    fn a_docs_only_change_selects_no_tier() {
        let pkgs = real();
        let p = of(
            &pkgs,
            &[
                "docs/notes.md",
                "docs/constitution/process.md",
                "docs/evidence/run.json",
                "HYLLA.md",
                "PLANNING.md",
                "graphify-out/graph.json",
            ],
        );
        assert!(p.everything.is_none());
        assert_eq!(run_set(&p), BTreeSet::new());
        assert!(p.reached.is_empty());
        let skipped = p.decisions.iter().filter(|(_, r)| r.is_err()).count();
        assert_eq!(skipped, Tier::ALL.len(), "every tier is named as skipped");
    }

    #[test]
    fn a_tauri_only_change_skips_the_workspace_tiers() {
        let pkgs = real();
        let p = of(&pkgs, &["app/src-tauri/src/lib.rs"]);
        assert!(p.everything.is_none());
        let runs = run_set(&p);
        for t in [
            "tauri-clippy",
            "tauri-test",
            "real-app",
            "lint",
            "gate-tests",
        ] {
            assert!(runs.contains(t), "{t}: {runs:?}");
        }
        for t in [
            "clippy",
            "discovery",
            "tests",
            "doctests",
            "coverage",
            "size",
            "foundation",
            "mobile-test",
            "e2e",
            "vitest-app",
        ] {
            assert!(
                !runs.contains(t),
                "{t} runs on a desktop-only change: {runs:?}"
            );
        }
        assert!(ws_names(&pkgs, &p).is_empty());
    }

    #[test]
    fn a_front_end_only_change_runs_no_cargo_test_tier() {
        let pkgs = real();
        let p = of(&pkgs, &["app/src/App.tsx"]);
        let runs = run_set(&p);
        for t in [
            "clippy",
            "discovery",
            "tests",
            "doctests",
            "coverage",
            "tauri-test",
            "mobile-test",
            "foundation",
            "gate-tests",
        ] {
            assert!(!runs.contains(t), "{t}: {runs:?}");
        }
        for t in ["frontend-static", "vitest-app", "e2e"] {
            assert!(runs.contains(t), "{t}: {runs:?}");
        }
        assert_eq!(
            p.app,
            Vitest::Related(BTreeSet::from(["app/src/App.tsx".to_owned()]))
        );
    }

    /// DL-440 item 4: a storage change runs the browser tier, whose server sits on storage.
    #[test]
    fn a_storage_change_runs_the_browser_tier_and_both_tauri_crates() {
        let pkgs = real();
        let p = of(&pkgs, &["crates/hylla-storage/src/lib.rs"]);
        let runs = run_set(&p);
        for t in ["e2e", "tauri-test", "size", "tests"] {
            assert!(runs.contains(t), "{t}: {runs:?}");
        }
        assert!(ws_names(&pkgs, &p).contains("hylla-fe-api"));
    }

    #[test]
    fn a_shared_crate_reaches_the_tauri_crates_through_path_deps() {
        let pkgs = real();
        let p = of(&pkgs, &["crates/hylla-remote-link/src/lib.rs"]);
        let runs = run_set(&p);
        assert!(
            runs.contains("tauri-test") && runs.contains("mobile-test"),
            "{runs:?}"
        );
    }

    #[test]
    fn a_tool_change_runs_its_suites_and_the_self_pair_test_only() {
        let pkgs = real();
        let p = of(&pkgs, &[".claude/tools/lanes.py"]);
        let runs = run_set(&p);
        for t in [
            "tool-suites",
            "vitest-app",
            "lint",
            "vitest-mobile",
            "tree-leaks",
        ] {
            assert!(runs.contains(t), "{t}: {runs:?}");
        }
        assert!(!runs.contains("local-only"), "tool-suites already runs it");
        assert!(!runs.contains("tests"));
        assert_eq!(
            p.app,
            Vitest::Related(BTreeSet::from([
                "app/tests/self-pair/self-pair.test.ts".to_owned()
            ]))
        );
    }

    /// A hook's own suite (`build_nice_test.py` for `build_nice.py`) runs in tool-suites, so a
    /// hooks-only change must select it as well as lint.
    #[test]
    fn a_hook_change_runs_lint_and_the_tool_suites() {
        let pkgs = real();
        let p = of(&pkgs, &[".claude/hooks/build_nice.py"]);
        let runs = run_set(&p);
        for t in ["lint", "tool-suites"] {
            assert!(runs.contains(t), "{t}: {runs:?}");
        }
        assert!(!runs.contains("tests"), "{runs:?}");
    }

    /// Every `.rs` file under `dir`, root-relative.
    fn rust_files(dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("read a source dir") {
            let path = entry.expect("a dir entry").path();
            if path.is_dir() {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let rel = path.strip_prefix(root()).expect("under the root");
                out.push(rel.to_string_lossy().into_owned());
            }
        }
    }

    /// The files that define what `lanes.py declare` and `pair` drive on the real desktop: each
    /// command they invoke, the capability granting `plugin:app|identifier`, the row type the
    /// save takes, and the shipped list they read. Found from the tool's own calls, so a command
    /// it starts to invoke is held here without anyone naming it.
    fn real_tier_files() -> BTreeSet<String> {
        let lanes = std::fs::read_to_string(root().join(".claude/tools/lanes.py")).unwrap();
        let mut commands = BTreeSet::new();
        for (at, m) in lanes.match_indices("invoke(\"") {
            let rest = &lanes[at + m.len()..];
            commands.insert(rest[..rest.find('"').unwrap()].to_owned());
        }
        assert!(
            commands.contains("plugin:app|identifier")
                && commands.contains("remote_link_settings_save")
                && commands.len() >= 6,
            "the scan of lanes.py found too few commands: {commands:?}"
        );
        let mut sources = Vec::new();
        rust_files(&root().join("app/src-tauri/src"), &mut sources);
        let mut files = BTreeSet::new();
        for cmd in &commands {
            if let Some(plugin) = cmd.strip_prefix("plugin:") {
                assert_eq!(
                    plugin, "app|identifier",
                    "a plugin command no rule here names"
                );
                let caps = "app/src-tauri/capabilities/default.json";
                let text = std::fs::read_to_string(root().join(caps)).unwrap();
                assert!(
                    text.contains("\"core:default\""),
                    "{caps} grants no core:default"
                );
                files.insert(caps.to_owned());
                continue;
            }
            let defining: Vec<&String> = sources
                .iter()
                .filter(|f| {
                    let text = std::fs::read_to_string(root().join(f)).unwrap();
                    text.contains(&format!("fn {cmd}(")) || text.contains(&format!("fn {cmd}<"))
                })
                .collect();
            assert!(
                !defining.is_empty(),
                "no file under app/src-tauri/src defines {cmd}"
            );
            files.extend(defining.into_iter().cloned());
        }
        let row = "crates/hylla-settings/src/phone_link.rs";
        let text = std::fs::read_to_string(root().join(row)).unwrap();
        assert!(
            text.contains("pub struct PhoneLink {"),
            "{row} no longer holds the row"
        );
        files.insert(row.to_owned());
        let seed = "crates/hylla-settings/seed/phone_link_full_app.json";
        assert!(lanes.contains("phone_link_full_app.json") && root().join(seed).is_file());
        files.insert(seed.to_owned());
        files
    }

    /// The declare and pair suites run the real desktop (`lanes_declare_test.py`,
    /// `lanes_pair_test.py`), so a change to what they drive must run them, while another file of
    /// the same crates does not.
    #[test]
    fn a_change_to_what_declare_and_pair_drive_runs_the_tool_suites() {
        let pkgs = real();
        let files = real_tier_files();
        assert!(files.contains("app/src-tauri/src/lib.rs"), "{files:?}");
        for f in &files {
            let p = of(&pkgs, &[f.as_str()]);
            assert!(p.everything.is_none(), "{f}: {:?}", p.everything);
            let runs = run_set(&p);
            assert!(runs.contains("tool-suites"), "{f}: {runs:?}");
        }
        for f in [
            "app/src-tauri/src/cli_install.rs",
            "app/src-tauri/capabilities/clipboard.json",
            "crates/hylla-settings/src/lib.rs",
        ] {
            assert!(!files.contains(f), "{f} is one of them: {files:?}");
            let runs = run_set(&of(&pkgs, &[f]));
            assert!(!runs.contains("tool-suites"), "{f}: {runs:?}");
        }
    }

    #[test]
    fn a_file_read_by_another_crates_tests_selects_that_crate_alone() {
        let pkgs = real();
        let p = of(&pkgs, &["README.md"]);
        assert!(p.everything.is_none());
        assert_eq!(
            ws_names(&pkgs, &p),
            BTreeSet::from(["hylla-config".to_owned()])
        );
    }

    #[test]
    fn the_shell_plan_round_trips_through_bash() {
        let pkgs = real();
        let p = of(
            &pkgs,
            &["crates/mapeq/src/lib.rs", "app/src/it's $(odd).ts"],
        );
        let mut script = shell(&root(), &pkgs, &p).join("\n");
        script.push_str(
            "\nprintf '%s\\n' \"$GATE_PLAN_DONE\" \"$GATE_RUN_clippy\" \"$GATE_RUN_tool_suites\" \
             \"${GATE_SCOPE[@]}\" -- \"${GATE_VITEST_APP[@]}\"\n",
        );
        let o = Command::new("bash")
            .args(["-c", &script])
            .output()
            .expect("bash runs");
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let out = String::from_utf8(o.stdout).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(&lines[..3], ["1", "1", "0"], "{out}");
        assert!(lines.contains(&"mapeq"), "{out}");
        let odd = root().join("app/src/it's $(odd).ts");
        assert!(lines.contains(&odd.to_str().unwrap()), "{out}");
    }

    /// Every tier the map decides is one the recipe runs through `runs <tier>`, and the recipe
    /// gates nothing the map does not decide: a tier the recipe never asks about always runs, and
    /// one it asks about that the map never names is a step nobody can select.
    #[test]
    fn the_recipe_asks_the_map_about_exactly_its_tiers() {
        let recipe = [recipe()];
        let asked: BTreeSet<String> = recipe[0]
            .lines()
            .map(str::trim)
            .filter_map(|l| {
                l.strip_prefix("if runs ")
                    .or_else(|| l.strip_prefix("runs "))
            })
            .filter_map(|s| s.split([' ', ';']).next())
            .map(str::to_owned)
            .collect();
        let named: BTreeSet<String> = Tier::ALL.iter().map(|t| t.name().to_owned()).collect();
        assert_eq!(asked, named);
        assert!(recipe[0].contains("cargo xtask gate-plan --shell"));
    }

    /// The one bash block in gate.md that prints the gate's verdict.
    fn recipe() -> String {
        let text = std::fs::read_to_string(root().join("docs/constitution/gate.md")).unwrap();
        let recipe: Vec<&str> = text
            .split("```bash")
            .skip(1)
            .map(|b| b.split("```").next().unwrap())
            .filter(|b| b.contains("GATE_RESULT: PASS"))
            .collect();
        assert_eq!(
            recipe.len(),
            1,
            "gate.md holds {} recipe blocks",
            recipe.len()
        );
        recipe[0].to_owned()
    }

    /// DL-591 item 3 in the recipe: on a `shared` backend, real-app and e2e run through
    /// `lanes.py gate-tier` and compile nothing; any other backend compiles them. A recipe that
    /// always compiles passes every other suite, so this is what holds the branch.
    #[test]
    fn the_recipe_runs_real_app_and_e2e_prebuilt_on_a_shared_backend() {
        let recipe = recipe();
        let decided = recipe
            .lines()
            .find(|l| l.starts_with("GATE_BACKEND=\"$("))
            .expect("the recipe assigns GATE_BACKEND");
        assert!(
            decided.contains("lanes.py gate-backend --checkout ."),
            "GATE_BACKEND comes from `lanes.py gate-backend`: {decided}"
        );
        for tier in ["real-app", "e2e"] {
            let open = format!("if runs {tier}; then\n");
            let at = recipe
                .find(&open)
                .unwrap_or_else(|| panic!("no `{open}` block"));
            let block = recipe[at + open.len()..].split("\nfi\n").next().unwrap();
            let (shared, compiled) = block
                .split_once("if [ \"$GATE_BACKEND\" = shared ]; then\n")
                .and_then(|(_, rest)| rest.split_once("\n  else\n"))
                .unwrap_or_else(|| {
                    panic!("`{tier}` has no shared-backend branch with an else:\n{block}")
                });
            let wants = format!("python3 -B .claude/tools/lanes.py gate-tier {tier} --checkout .");
            assert!(
                shared.contains(&wants),
                "the shared `{tier}` branch does not run `{wants}`:\n{shared}"
            );
            assert!(
                !shared.contains("cargo") && !shared.contains("pnpm test:e2e"),
                "the shared `{tier}` branch compiles or runs the tier itself:\n{shared}"
            );
            assert!(
                !compiled.contains("gate-tier"),
                "the lane `{tier}` branch runs on prebuilt binaries:\n{compiled}"
            );
            // Unset, the tier's cargo builds in `<checkout>/target`, outside the scratch root.
            assert!(
                compiled.contains("CARGO_TARGET_DIR=\"$GATE_"),
                "the compiling `{tier}` branch does not name a gate build dir:\n{compiled}"
            );
        }
    }

    /// A file a crate compiles in is a Rust change, whatever its suffix or directory; the app's
    /// own source is front end. The prebuilt backend is the map's answer, never a path pattern.
    #[test]
    fn the_prebuilt_backend_is_the_maps_answer() {
        let ask =
            |p: &[&str]| prebuilt_backend(&p.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        let lane = ask(&["app/src/modules/notices/private-words.json"]);
        assert!(
            lane.as_ref()
                .is_err_and(|w| w.starts_with("app/src/modules/notices/private-words.json: ")),
            "{lane:?}"
        );
        assert!(
            ask(&["app/src/App.tsx"]).is_ok(),
            "{:?}",
            ask(&["app/src/App.tsx"])
        );
        assert!(ask(&["app/src/App.tsx", "docs/DEFERRED.md"]).is_ok());
        // The recipe is read by lanes_test, so it is dev tooling, not prose.
        assert!(ask(&["docs/constitution/gate.md"]).is_err());
        assert!(ask(&["app/src/App.tsx", "crates/hylla-model/src/lib.rs"]).is_err());
        assert!(ask(&["no/rule/names/this"]).is_err());
        assert!(ask(&[]).is_ok());
    }

    /// A Cargo graph the map does not read is a set of packages no change can select.
    #[test]
    fn every_graph_the_deny_tier_judges_is_a_graph_the_map_reads() {
        let mine: BTreeSet<&str> = GRAPHS.iter().map(|(_, m)| *m).collect();
        let deny: BTreeSet<&str> = ci_job::DENY_MANIFESTS.iter().copied().collect();
        assert_eq!(mine, deny);
    }

    #[test]
    fn owners_and_rules_land_on_real_paths() {
        let pkgs = real();
        for (path, owner) in [
            ("crates/hylla-model/src/lib.rs", "hylla-model"),
            ("app/src-tauri/src/lib.rs", "hylla-app"),
        ] {
            let i = pkgs
                .owner(path)
                .unwrap_or_else(|| panic!("{path} has no owner"));
            assert_eq!(pkgs.0[i].name, owner);
        }
        assert!(pkgs.owner("crates/").is_none());
        // README.md is prose by rule, and data to the tests READS names.
        assert!(is_prose(rule_for("README.md").unwrap()));
        assert!(is_front_end(rule_for("app/src/App.tsx").unwrap()));
        assert!(!is_front_end(
            rule_for("crates/hylla-model/src/lib.rs").unwrap()
        ));
    }

    /// Reads out of a package, found in its source, must reach the reader: through the
    /// dependency closure of the file's owner, a `READS` entry, or a rule that runs everything.
    /// A file that reaches up to the repository root reads paths the scan cannot resolve, so
    /// every literal in it that names a tracked file is held to the same rule.
    #[test]
    fn every_read_out_of_a_package_is_routed_to_its_reader() {
        let pkgs = real();
        let (seen, problems) = unrouted(&pkgs, READS);
        assert!(
            seen >= 3,
            "the scan found only {seen} reads out of a package"
        );
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// The control on the scan above: without the `READS` table, the reads it declares are named.
    #[test]
    fn the_read_scan_names_a_read_the_map_does_not_route() {
        let pkgs = real();
        let (_, problems) = unrouted(&pkgs, &[]);
        for want in ["app/src/settings/sections/AlgoModelsPanel.tsx", "README.md"] {
            assert!(
                problems
                    .iter()
                    .any(|p| p.contains(&format!("reads {want},")) && p.ends_with("hylla-config")),
                "{want}: {problems:#?}"
            );
        }
    }

    /// A file compiled into a crate's shipped code changes every binary built from that crate.
    /// `READS` routes a file to the reader's tests alone and says nothing to the prebuilt-backend
    /// question, so such a file must be routed by a `RULES` entry: with `READS` emptied, a change
    /// to it still selects every dependent of the reader, and when a Tauri crate reads it, the
    /// prebuilt backend is refused.
    #[test]
    fn every_file_compiled_into_shipped_code_is_routed_by_a_rule() {
        let pkgs = real();
        let tauri: BTreeSet<String> = tauri_dirs();
        let mut checked = BTreeSet::new();
        let mut problems = Vec::new();
        for r in scanned_reads(&pkgs) {
            if !r.compiled || r.test_only {
                continue;
            }
            let p = &pkgs.0[r.reader];
            checked.insert(r.target.clone());
            let plan = plan_with(&pkgs, std::slice::from_ref(&r.target), &[]);
            let routed = plan.everything.is_some()
                || pkgs
                    .dependents_closure(&BTreeSet::from([r.reader]))
                    .is_subset(&plan.reached);
            if !routed {
                problems.push(format!(
                    "{} compiles in {}, which only READS routes to {}",
                    r.at, r.target, p.name
                ));
            }
            if tauri.contains(&p.dir) && prebuilt_backend(std::slice::from_ref(&r.target)).is_ok() {
                problems.push(format!(
                    "{} compiles {} into {}, yet the prebuilt backend is allowed for it",
                    r.at, r.target, p.name
                ));
            }
        }
        // The scan sees the desktop crate's compiled-in files, so it is not vacuous.
        let want = "app/src/modules/notices/private-words.json";
        assert!(checked.contains(want), "{want} not seen: {checked:#?}");
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// The Tauri crates' directories, one per non-workspace graph.
    fn tauri_dirs() -> BTreeSet<String> {
        GRAPHS
            .iter()
            .filter(|(g, _)| *g != Graph::Workspace)
            .map(|(_, m)| m.trim_end_matches("Cargo.toml").to_owned())
            .collect()
    }

    /// Every path a Tauri crate reads, as `READS` declares it, refuses the prebuilt backend: the
    /// binary under test would not be the one the reader's checks were held to.
    #[test]
    fn a_path_a_tauri_crate_reads_refuses_the_prebuilt_backend() {
        let tauri = tauri_dirs();
        let mut n = 0;
        for (reader, file) in READS {
            if tauri.contains(*reader) {
                n += 1;
                let got = prebuilt_backend(&[(*file).to_owned()]);
                assert!(got.is_err(), "{file}: {got:?}");
            }
        }
        assert!(n >= 3, "only {n} READS entries name a Tauri crate");
    }

    struct ScannedRead {
        reader: usize,
        at: String,
        target: String,
        compiled: bool,
        /// Seen only by the reader's own tests: in its `tests/` or after its first `#[cfg(test)]`.
        test_only: bool,
    }

    /// `(reads checked, reads a change would not route to their reader)`.
    fn unrouted(pkgs: &Packages, table: &Reads) -> (usize, Vec<String>) {
        let mut problems = Vec::new();
        let mut seen = 0;
        for r in scanned_reads(pkgs) {
            seen += 1;
            let i = r.reader;
            let p = &pkgs.0[i];
            let plan = plan_with(pkgs, std::slice::from_ref(&r.target), table);
            if plan.everything.is_some() {
                continue;
            }
            if p.dir == "xtask/" {
                // The gate-tests tier runs xtask's suite for every change that is neither
                // prose nor front end. Those two run no cargo test (DL-440); hosted CI's
                // test job still runs xtask's suite on every push.
                continue;
            }
            // A test-only read reaches the reader alone; anything else, and every compiled-in
            // read, reaches its dependents too.
            let test_only = r.test_only && !r.compiled;
            let ok = if test_only {
                plan.reached.contains(&i)
            } else {
                pkgs.dependents_closure(&BTreeSet::from([i]))
                    .is_subset(&plan.reached)
            };
            if !ok {
                problems.push(format!(
                    "{} ({}) reads {}, and a change to it does not select {}",
                    r.at,
                    if test_only {
                        "in its tests"
                    } else {
                        "for its dependents too"
                    },
                    r.target,
                    p.name
                ));
            }
        }
        (seen, problems)
    }

    /// Every read out of a package that names a tracked file, found in source.
    fn scanned_reads(pkgs: &Packages) -> Vec<ScannedRead> {
        let root = root();
        let tracked: BTreeSet<String> = ci_job::git(&root, &["ls-files"])
            .unwrap()
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        let line_of = |src: &str, pos: usize| src[..pos].matches('\n').count() + 1;
        let mut out = Vec::new();
        for (i, p) in pkgs.0.iter().enumerate() {
            let dirs = BTreeSet::from([p.dir.clone()]);
            let mut reads: Vec<(String, String, bool)> =
                ci_job::tests::out_of_tree_reads(&root, &dirs)
                    .into_iter()
                    .map(|r| (r.at, r.target, r.compiled))
                    .collect();
            // A read that resolves to a directory joins the rest of its path at run time; the
            // literals in that file naming tracked files are what it reads.
            let wide: BTreeSet<String> = reads
                .iter()
                .filter(|(_, t, _)| root.join(t).is_dir())
                .map(|(at, _, _)| at.split(':').next().unwrap().to_owned())
                .collect();
            for file in &wide {
                let src = std::fs::read_to_string(root.join(file)).unwrap();
                for (pos, lit) in ci_job::tests::string_literals(&src) {
                    if tracked.contains(&lit) && !lit.starts_with(&p.dir) {
                        reads.push((format!("{file}:{}", line_of(&src, pos)), lit, false));
                    }
                }
            }
            for (at, target, compiled) in reads {
                if !tracked.contains(&target) {
                    continue;
                }
                let (file, line) = at.rsplit_once(':').unwrap();
                if NOT_READS.iter().any(|(f, t, _)| *f == file && *t == target) {
                    continue;
                }
                let src = std::fs::read_to_string(root.join(file)).unwrap();
                let test_from = src.find("#[cfg(test)]").map(|pos| line_of(&src, pos));
                let line: usize = line.parse().unwrap();
                let test_only = file.starts_with(&format!("{}tests/", p.dir))
                    || test_from.is_some_and(|t| line > t);
                out.push(ScannedRead {
                    reader: i,
                    at,
                    target,
                    compiled,
                    test_only,
                });
            }
        }
        out
    }

    /// Literals the scan finds that name a tracked file the source never reads from the tree.
    const NOT_READS: &[(&str, &str, &str)] = &[
        (
            "crates/hylla-ingest/src/surfaces/lockfile.rs",
            "app/src-tauri/Cargo.lock",
            "a path shape inside a temp repository the test builds",
        ),
        (
            "crates/hylla-ingest/src/pipeline.rs",
            "README.md",
            "a file the tests write into a temp repository",
        ),
    ];

    #[test]
    fn sh_quote_survives_quotes_and_expansions() {
        for s in ["plain", "it's", "$(rm -rf /)", "a b", "`x`", "\\n", ""] {
            let o = Command::new("bash")
                .args(["-c", &format!("printf %s {}", sh_quote(s))])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8(o.stdout).unwrap(), s);
        }
    }
}
