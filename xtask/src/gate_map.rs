//! `cargo xtask gate-plan`: which tiers a change set can affect, for both local checkpoints: the
//! gate recipe and `ci-job changed`. This is the one change map.
//!
//! The map is declared here and nowhere else: [`RULES`], an ordered path table, plus [`READS`],
//! the files a package's tests read from outside its own directory. The Cargo half comes from
//! `cargo metadata`: a changed path inside a Rust package selects that package and every package
//! that depends on it through a path dependency, across all three Cargo graphs. A root
//! `Cargo.lock` or `Cargo.toml` change selects only what its resolve or its inheritance reaches
//! (`cargo_delta`).
//!
//! A path no rule names selects every tier, so an unknown change is never under-tested. A tier is
//! skipped only when the map says so, and the plan names every skipped tier with its reason.
//!
//! The local gate recipe (`docs/constitution/gate.md`) evaluates `--shell` and runs only what
//! the plan selects, minus the heavy tiers a `ci-job changed` job carries ([`HEAVY`]).
//! `ci-job changed` runs each job of [`TIER_JOBS`] when one of its tiers is selected, and each
//! job of [`PATH_JOBS`] when its paths change. The hosted gate
//! (`.github/workflows/hosted-gate.yml`) selects its jobs with this map too (`--github-output`),
//! and its `gate` check is the merge gate. `.github/workflows/ci.yml` ([`GITHUB_JOBS`]) runs no
//! tier, only the format check and the dependency scans, and holds no merge; nor does the nightly
//! workflow (`.github/workflows/nightly.yml`), which runs the nightly jobs on a schedule.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::{cargo_delta, ci_job, gate_flakes, gate_stamp, ts_imports};

mod carry;
pub mod mac_scope;
mod merged;
mod push_base;

/// One tier of the local gate recipe. Each name is the word the recipe passes to `runs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    OwnedPins,
    Lint,
    Clippy,
    Discovery,
    Tests,
    /// xtask's own suite: it reads every package's source and the gate's configuration.
    GateTests,
    Doctests,
    Coverage,
    FeatureChecks,
    Foundation,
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
    pub const ALL: [Tier; 20] = [
        Tier::OwnedPins,
        Tier::Lint,
        Tier::Clippy,
        Tier::Discovery,
        Tier::Tests,
        Tier::GateTests,
        Tier::Doctests,
        Tier::Coverage,
        Tier::FeatureChecks,
        Tier::Foundation,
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
            Tier::Clippy => "clippy",
            Tier::Discovery => "discovery",
            Tier::Tests => "tests",
            Tier::GateTests => "gate-tests",
            Tier::Doctests => "doctests",
            Tier::Coverage => "coverage",
            Tier::FeatureChecks => "feature-checks",
            Tier::Foundation => "foundation",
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
            Tier::Clippy | Tier::Discovery => "no changed path reaches a workspace package",
            Tier::Coverage => COVERAGE_OFF_PUSH,
            Tier::Tests => {
                "no changed path reaches a workspace package with tests outside the foundation \
                 tier"
            }
            Tier::GateTests => "only prose or front end changed",
            Tier::Doctests => "no changed path reaches a workspace package with a library",
            Tier::FeatureChecks => "no changed path reaches hylla-fe-api",
            Tier::Foundation => "no changed path reaches hylla-foundation",
            Tier::FrontendStatic => "no changed path is front-end source, config or lockfile",
            Tier::VitestApp => "no changed path is app front-end code or read by an app test",
            Tier::VitestMobile => "only prose changed",
            Tier::TauriClippy | Tier::TauriTest => "no changed path reaches app/src-tauri",
            Tier::MobileClippy | Tier::MobileTest => "no changed path reaches mobile/src-tauri",
            Tier::RealApp => {
                "no changed path reaches app/src-tauri, reaches native code (Tauri, the clipboard, \
                 drag and drop) now or at the base, or is a real-app spec or a file one imports"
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

/// The app's vitest project of specs that start real Node and Playwright programs
/// (`REAL_PROGRAM_SPECS` in app/vite.config.ts). A Playwright start takes seconds, which a busy
/// unit run stretches past any unit limit, so the project runs alone, after the unit run, on one
/// worker; it exists only when [`REAL_PROGRAMS_ENV`] is `1`, so the unit run never meets it.
pub const REAL_PROGRAMS_PROJECT: &str = "real-programs";
/// The variable that makes [`REAL_PROGRAMS_PROJECT`] exist. A rerun of one of its tests keeps the
/// step's environment, so it finds the test in this project.
pub const REAL_PROGRAMS_ENV: &str = "XTASK_VITEST_REAL_PROGRAMS";

/// vitest's arguments, from `app/`, for the real-programs run.
pub fn vitest_real_programs_args() -> Vec<String> {
    vec![
        "run".to_owned(),
        "--allowOnly=false".to_owned(),
        format!("--project={REAL_PROGRAMS_PROJECT}"),
    ]
}

/// A path shape. Every directory ends in `/`.
pub enum Pat {
    Under(&'static str),
    UnderExt(&'static str, &'static str),
    /// Under the directory, and NOT with this extension.
    UnderNotExt(&'static str, &'static str),
    /// Directly in the directory, never in a folder below it, with this extension.
    InExt(&'static str, &'static str),
    File(&'static str),
}

impl Pat {
    pub fn matches(&self, path: &str) -> bool {
        match self {
            Pat::Under(d) => path.starts_with(d),
            Pat::InExt(d, e) => path
                .strip_prefix(d)
                .is_some_and(|rest| !rest.contains('/') && rest.ends_with(e)),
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
    /// These app tests, which start the path by its file name: `vitest related` follows imports
    /// only, so it would select none of them.
    VitestTests(&'static [&'static str]),
    /// The project's whole suite.
    VitestFull(Project),
    /// The app's real-programs run ([`REAL_PROGRAMS_PROJECT`]): its specs start the programs
    /// these paths are, or read them, so `vitest related` cannot see them.
    VitestRealPrograms,
    /// The root lock: the workspace members whose resolved dependencies changed.
    RootLock,
    /// The root manifest: the members inheriting a changed `[workspace.dependencies]` entry, and
    /// everything for any other change.
    RootManifest,
    /// This one Playwright spec: the e2e tier runs it with the ledger spec, not the whole folder.
    E2eSpec,
    /// The real-app tier, only for a file that reaches native code: its text holds a native sign
    /// now or at the base, or a real-app spec imports it (`ts_imports::real_app_reads`).
    RealAppIfNative,
    Everything,
    /// A local-only tool: code and configuration only this Mac runs, which nothing of Hylla uses
    /// for users. The hosted plan ([`Target::Hosted`]) keeps for the path only the checks a hosted
    /// job still runs on it ([`hosted_local_effects`]); the local plan reads the rule's other
    /// effects as if this one were absent.
    LocalTool,
}

/// The app tests that start a wrapper, fixture or runner by its path ([`Effect::VitestTests`]).
const OWNED_PROCESS_TEST: &str = "app/tests/owned-process.test.ts";
const PHONE_VITE_TEST: &str = "app/tests/phone-vite.test.ts";
const WORK_WRITES_TEST: &str = "app/tests/work-writes.test.ts";
/// Reads every script under app/tests, e2e/ and real-app/ too, for an unlisted signal site, and no
/// test imports what it reads, so every rule under app/tests/ names it.
const SIGNAL_SITES_TEST: &str = "app/tests/signal-sites.test.ts";
/// Reads every script under app/tests for a picture saved beside the code.
const SCREENSHOT_PATHS_TEST: &str = "app/tests/screenshot-paths.test.ts";
/// Read every script under app/tests/e2e: the axe chains and the specs' failure evidence.
const AXE_CHAINS_TEST: &str = "app/tests/axe-chains.test.ts";
const E2E_EVIDENCE_TEST: &str = "app/tests/e2e-failure-evidence.test.ts";

/// The app tests that walk app/tests, which no test imports: every rule under app/tests/ names
/// them (`every_rule_a_walker_reads_names_it`).
const APP_TESTS_WALKERS: &[&str] = &[SIGNAL_SITES_TEST, SCREENSHOT_PATHS_TEST];
/// The walkers of app/tests that also read every Playwright script under app/tests/e2e.
const E2E_WALKERS: &[&str] = &[
    SIGNAL_SITES_TEST,
    SCREENSHOT_PATHS_TEST,
    AXE_CHAINS_TEST,
    E2E_EVIDENCE_TEST,
];
/// The app tests that walk app/src and hold every file there to a rule. No test imports what they
/// read, so the `app/src/` rule names them.
const APP_SRC_WALKERS: &[&str] = &[
    "app/src/components/ui/touch-size.test.ts",
    "app/src/features/graph/noHoverTitle.test.ts",
    "app/src/lib/deviceWords.test.ts",
    "app/src/lib/storageNames.test.ts",
    "app/src/lib/windowForward.test.ts",
    "app/src/modules/settings/fontSettings.test.ts",
    "app/src/modules/settings/phoneTerminalFontSize.test.ts",
    "app/src/modules/settings/zoomLevel.test.ts",
    "app/src/settings/licences.test.ts",
    "app/src/settings/settingsIndex.test.ts",
    "app/src/styles/class-strings.test.ts",
    "app/src/styles/hardPx.test.ts",
    "app/src/styles/no-pills.test.ts",
    "app/src/styles/remFontSizes.test.ts",
    "app/src/styles/safeArea.test.ts",
    "app/src/styles/typeSizes.test.ts",
];

const MODULE_CASE_TEST: &str = "app/src/moduleCase.test.ts";

/// The case guard lists tracked module names. The plan has paths, not change statuses.
fn module_case_reader(path: &str) -> Option<&'static str> {
    let (_, ext) = path.rsplit_once('.')?;
    let script = ext.strip_prefix(['c', 'm']).unwrap_or(ext);
    (path.starts_with("app/src/")
        && (ext == "json" || matches!(script, "js" | "jsx" | "ts" | "tsx")))
    .then_some(MODULE_CASE_TEST)
}

pub struct Rule {
    pub pat: Pat,
    pub effects: &'static [Effect],
    pub why: &'static str,
}

use Effect::{
    E2eSpec, Everything, LocalTool, Owner, PackageAt, Prose, RealAppIfNative, RootLock,
    RootManifest, Tier as T, VitestFull, VitestRealPrograms, VitestRelated, VitestTests,
};

/// The map. The FIRST matching rule decides; a path no rule matches selects every tier.
pub const RULES: &[Rule] = &[
    // Files under prose-shaped paths that a suite reads as data come before the prose rules.
    // xtask's own tests parse the gate recipe out of gate.md and run its bash, so a recipe edit
    // must run them; as prose it would select nothing.
    Rule {
        pat: Pat::File("docs/constitution/gate.md"),
        effects: &[T(Tier::GateTests)],
        why: "xtask's tests read and run the gate recipe out of it",
    },
    // Lint's doc-foundation and doc-counts checks, and xtask's tests of them, read these and hold
    // them to the code. A rule that is not prose selects lint, so these need no lint effect.
    Rule {
        pat: Pat::File("docs/constitution/architecture.md"),
        effects: &[T(Tier::GateTests)],
        why: "lint's doc-foundation check and its test hold its clauses",
    },
    Rule {
        pat: Pat::File("docs/constitution/preamble.md"),
        effects: &[T(Tier::GateTests)],
        why: "lint's doc-foundation check and its test hold its clauses",
    },
    Rule {
        pat: Pat::File("docs/constitution/crates.md"),
        effects: &[T(Tier::GateTests)],
        why: "lint's doc-foundation and doc-counts checks and their tests hold its clauses and \
              crate table",
    },
    Rule {
        pat: Pat::File("docs/MVP_EXECUTION_PLAN.md"),
        effects: &[T(Tier::GateTests)],
        why: "lint's doc-foundation check and its test hold its clauses",
    },
    // The scanners' configuration: lint's advisory-ignores check reads both, and the
    // deps-security job selects itself by path (`PATH_JOBS`).
    Rule {
        pat: Pat::File("deny.toml"),
        effects: &[T(Tier::Lint)],
        why: "cargo-deny's configuration, read by lint's advisory-ignores check",
    },
    Rule {
        pat: Pat::File("osv-scanner.toml"),
        effects: &[T(Tier::Lint)],
        why: "osv-scanner's configuration, read by lint's advisory-ignores check",
    },
    Rule {
        pat: Pat::File(".hylla/constitutions.json"),
        effects: &[T(Tier::Lint)],
        why: "the contributor constitutions, which lint's constitution check validates",
    },
    Rule {
        pat: Pat::Under("docs/evidence/"),
        effects: &[Prose],
        why: "captured evidence",
    },
    Rule {
        pat: Pat::UnderExt("fixtures/keys/", ".md"),
        effects: &[Prose],
        why: "the fixture repos' answer keys, prose no test reads",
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
        pat: Pat::File("CLAUDE.md"),
        effects: &[Prose],
        why: "governance prose",
    },
    Rule {
        pat: Pat::File("AGENTS.md"),
        effects: &[T(Tier::Lint)],
        why: "it holds the shared rules between its marker lines, which lint's constitution check \
              compares with the rules file",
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
    Rule {
        pat: Pat::File("SECURITY.md"),
        effects: &[Prose],
        why: "governance prose",
    },
    Rule {
        pat: Pat::File("CONNECTIONS_PARADOX_KICKOFF.md"),
        effects: &[Prose],
        why: "planning prose",
    },
    // A test that depends on ignore rules writes its own `.gitignore` into a temp repository.
    Rule {
        pat: Pat::File(".gitignore"),
        effects: &[Prose],
        why: "the checkout's ignore rules; no build or test reads the root file",
    },
    Rule {
        pat: Pat::File("rustfmt.toml"),
        effects: &[T(Tier::Lint)],
        why: "rustfmt's configuration, which lint's format checks read",
    },
    // The root lock and manifest reach what their resolve or inheritance reaches; what cannot be
    // compared reaches everything. `rust-toolchain.toml` has no rule, so it reaches everything.
    Rule {
        pat: Pat::File("Cargo.lock"),
        effects: &[RootLock],
        why: "the workspace's resolve graph",
    },
    Rule {
        pat: Pat::File("Cargo.toml"),
        effects: &[RootManifest],
        why: "the workspace manifest",
    },
    // xtask's code that no hosted job runs or plans with reaches xtask alone, as a leaf package's
    // would, but check-mine and build-empty (below). The commands only a person or the run
    // service starts are local tools as well (`LocalTool`): on GitHub they reach xtask alone too
    // (`hosted_local_effects`). xtask's own tests reach xtask alone. Every other xtask file is the
    // gate's own code and runs every job. The gate's code takes a few items from
    // the run service, so the files that define them stay with the gate.
    // `hosted_reach` (a test module of this file) fails when a hosted job's code reaches a
    // narrowed or local file, or a hosted workflow starts an xtask command it does not trace.
    Rule {
        pat: Pat::File("xtask/src/heavy_queue/config.rs"),
        effects: &[Everything],
        why: "the run service's configuration; the gate checkout's marker limit is defined here",
    },
    Rule {
        pat: Pat::File("xtask/src/heavy_queue/operator_job.rs"),
        effects: &[Everything],
        why: "the run service's jobs; the gate checkout's marker variable and limits are defined \
              here",
    },
    Rule {
        pat: Pat::Under("xtask/src/heavy_queue/"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "the local run service, which no hosted job runs",
    },
    Rule {
        pat: Pat::File("xtask/src/heavy_run.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "`cargo xtask heavy-run`, the builders' turn locks on this Mac",
    },
    Rule {
        pat: Pat::Under("xtask/src/heavy_run/"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "`cargo xtask heavy-run`, the builders' turn locks on this Mac",
    },
    Rule {
        pat: Pat::Under("xtask/src/bin/"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "the run service's client and the mutant watchdog's programs, which no hosted job runs",
    },
    Rule {
        pat: Pat::File("xtask/src/mutant_watch.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "the mutant watchdog, which no hosted job runs",
    },
    Rule {
        pat: Pat::File("xtask/src/nightly_timer.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "the launchd timer that hands the nightly job to the run service, which no hosted job \
              runs",
    },
    Rule {
        pat: Pat::File("xtask/src/gate_proof.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "`cargo xtask gate-proof`, the landing check orch runs",
    },
    Rule {
        pat: Pat::File("xtask/src/gate_overlap.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "`cargo xtask gate-overlap`, the landing check orch runs",
    },
    Rule {
        pat: Pat::File("xtask/src/board_db_report.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "`cargo xtask board-db-report`, a report a person runs",
    },
    Rule {
        pat: Pat::File("xtask/src/coverage.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "the coverage floor's judge, which only `cargo xtask coverage` runs",
    },
    Rule {
        pat: Pat::File("xtask/src/doctor.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "`cargo xtask doctor`, this machine's tool check",
    },
    Rule {
        pat: Pat::File("xtask/src/feature_checks.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "`cargo xtask feature-checks`, which no hosted job runs",
    },
    Rule {
        pat: Pat::File("xtask/src/lane_cleanup.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "the cleanup worker of a landed local lane",
    },
    Rule {
        pat: Pat::File("xtask/src/reclaim.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "`cargo xtask reclaim`, a local disk report",
    },
    Rule {
        pat: Pat::File("xtask/src/scratch.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "the local scratch root's check, which no hosted job runs",
    },
    Rule {
        pat: Pat::File("xtask/src/version_set.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "`cargo xtask version-set`, which orch runs by hand to bump versions",
    },
    // These two plan or run only here, so the local plan still judges a change to them by
    // everything; the hosted plan gives them xtask alone.
    Rule {
        pat: Pat::File("xtask/src/check_mine.rs"),
        effects: &[Everything, LocalTool],
        why: "`cargo xtask check-mine`, a builder's local checks before a pull request",
    },
    Rule {
        pat: Pat::File("xtask/src/build_empty.rs"),
        effects: &[Everything, LocalTool],
        why: "`cargo xtask build-empty`, which empties build folders on this Mac",
    },
    Rule {
        pat: Pat::Under("xtask/src/build_empty/"),
        effects: &[Everything, LocalTool],
        why: "`cargo xtask build-empty`, which empties build folders on this Mac",
    },
    Rule {
        pat: Pat::File("xtask/src/test_programs.rs"),
        effects: &[PackageAt("xtask/")],
        why: "a check that only xtask's own tests run",
    },
    Rule {
        pat: Pat::File("xtask/tests/heavy_queue_fixture.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "the run service's live fixture test, a local tool",
    },
    Rule {
        pat: Pat::File("xtask/tests/heavy_queue_restart.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "the run service's restart test, a local tool",
    },
    Rule {
        pat: Pat::File("xtask/tests/heavy_queue_service.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "the run service's tests, a local tool",
    },
    Rule {
        pat: Pat::File("xtask/tests/heavy_serve_fixture.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "the run service's operator fixture test, a local tool",
    },
    Rule {
        pat: Pat::File("xtask/tests/support/heavy_issuer.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "the run service tests' helper, a local tool",
    },
    Rule {
        pat: Pat::File("xtask/tests/it/mutant_watch.rs"),
        effects: &[PackageAt("xtask/"), LocalTool],
        why: "the mutant watchdog's tests, a local tool",
    },
    Rule {
        pat: Pat::Under("xtask/tests/"),
        effects: &[PackageAt("xtask/")],
        why: "xtask's integration tests, which run only in xtask's own suite",
    },
    // The rest of xtask is the gate's own code, and hosted CI is defined under .github/; a change
    // to either is judged by everything.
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
        pat: Pat::Under(".claude/hooks/"),
        effects: &[T(Tier::Lint), T(Tier::GateTests), LocalTool],
        why: "contributor hooks reach the native gate's configuration checks",
    },
    Rule {
        pat: Pat::Under(".githooks/"),
        effects: &[T(Tier::Lint), T(Tier::GateTests), LocalTool],
        why: "git hooks reach the native gate's checks",
    },
    Rule {
        pat: Pat::Under("scripts/"),
        effects: &[T(Tier::GateTests)],
        why: "the install, signing and update scripts; their `.test.sh` suites run by hand, and \
              xtask's tests hold the map to the tree",
    },
    Rule {
        pat: Pat::Under(".claude/"),
        effects: &[T(Tier::Lint), T(Tier::GateTests), LocalTool],
        why: "contributor configuration reaches the native gate's checks",
    },
    // The agent launcher is a workspace member: a change reaches it and its dependents.
    Rule {
        pat: Pat::Under(".hylla/launcher/"),
        effects: &[Owner],
        why: "the agent launcher, a workspace package",
    },
    Rule {
        pat: Pat::Under(".hylla/explain-kit/"),
        effects: &[LocalTool],
        why: "the explainer kit, which only an agent building a page runs",
    },
    Rule {
        pat: Pat::Under(".hylla/explain/"),
        effects: &[Prose],
        why: "the explainer pages, content and sources, which no build, test or installed part reads",
    },
    // Worktrunk's hooks run the build-folder cleaner, which lives in the local tools' own
    // repository (`tools/build-clean`, outside this one); no build or test here reads either file.
    Rule {
        pat: Pat::File(".config/wt.toml"),
        effects: &[LocalTool],
        why: "worktrunk's hooks, which run the build-folder cleaner",
    },
    Rule {
        pat: Pat::File(".worktreeinclude"),
        effects: &[LocalTool],
        why: "which ignored files a new worktree copies",
    },
    // `licence lists current` (frontend-static) reads both Tauri graphs through cargo metadata;
    // the root lock feeds neither, so it does not select frontend-static.
    Rule {
        pat: Pat::File("app/src-tauri/Cargo.lock"),
        effects: &[Owner, VitestFull(Project::App), T(Tier::FrontendStatic)],
        why: "the desktop's resolve; the About page's licence lists are checked against it",
    },
    Rule {
        pat: Pat::File("app/src-tauri/Cargo.toml"),
        effects: &[Owner, VitestFull(Project::App), T(Tier::FrontendStatic)],
        why: "the desktop's manifest; the About page's licence lists are checked against it",
    },
    Rule {
        pat: Pat::File("mobile/src-tauri/Cargo.lock"),
        effects: &[Owner, VitestFull(Project::App), T(Tier::FrontendStatic)],
        why: "the phone's resolve; the About page's licence lists are checked against it",
    },
    Rule {
        pat: Pat::File("mobile/src-tauri/Cargo.toml"),
        effects: &[Owner, VitestFull(Project::App), T(Tier::FrontendStatic)],
        why: "the phone's manifest; the About page's licence lists are checked against it",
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
    // The desktop crate's shipped-command lock reads every phone source file for the commands the
    // phone defines and registers; nothing depends on the desktop crate.
    Rule {
        pat: Pat::UnderExt("mobile/src-tauri/src/", ".rs"),
        effects: &[Owner, PackageAt("app/src-tauri/")],
        why: "phone app Rust, which the desktop's shipped-command lock reads",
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
        pat: Pat::File("crates/hylla-cli/tests/policy_mint_board.rs"),
        effects: &[Owner, T(Tier::RealApp)],
        why: "board mint acceptance runs the app host's gate and channel",
    },
    Rule {
        pat: Pat::File("crates/hylla-cli/src/cmd/serve.rs"),
        effects: &[Owner, T(Tier::RealApp)],
        why: "board serving owns the app host's channel identity",
    },
    Rule {
        pat: Pat::File("crates/hylla-cli/src/cmd/common.rs"),
        effects: &[Owner, T(Tier::RealApp)],
        why: "the mint resolves the canonical app executable here",
    },
    Rule {
        pat: Pat::File("crates/hylla-cli/src/cmd/policy.rs"),
        effects: &[Owner, T(Tier::RealApp)],
        why: "policy mint records the app host and board identity",
    },
    Rule {
        pat: Pat::File("crates/hylla-harness/src/gate.rs"),
        effects: &[Owner, T(Tier::RealApp)],
        why: "the app host serves the compiled board gate",
    },
    Rule {
        pat: Pat::File("crates/hylla-harness/src/lagom_gate.rs"),
        effects: &[Owner, T(Tier::RealApp)],
        why: "the app host dispatches the persisted board gate",
    },
    // No package depends on the stand-ins: hylla-test-support builds them by their manifest for
    // the tests that start them, so a change to one reaches every test that hylla-test-support
    // reaches.
    Rule {
        pat: Pat::Under("crates/hylla-stand-ins/"),
        effects: &[Owner, PackageAt("crates/hylla-test-support/")],
        why: "the stand-in programs hylla-test-support builds for other crates' tests",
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
        pat: Pat::File("app/src/lib/recovery-purge-vectors.json"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            PackageAt("crates/hylla-recovery/"),
        ],
        why: "the recovery store's test holds the app's purge answer type to these vectors",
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
    // The real app runs only where a change reaches native code: the browser tier and vitest
    // judge the rest.
    Rule {
        pat: Pat::Under("app/src/"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            T(Tier::E2e),
            RealAppIfNative,
            VitestTests(APP_SRC_WALKERS),
        ],
        why: "app front-end source, which the desktop app embeds and the browser tier serves",
    },
    // No spec imports a top-level spec, so a change to one can break only itself and the ledger
    // spec that lists it. A file in a folder below is a shared helper or a mount harness,
    // whatever its name, so it stays with the rule after this one and runs the whole tier.
    Rule {
        pat: Pat::InExt("app/tests/e2e/", ".spec.ts"),
        effects: &[T(Tier::FrontendStatic), E2eSpec, VitestTests(E2E_WALKERS)],
        why: "one Playwright spec",
    },
    // The real-app specs import some of the e2e helpers.
    Rule {
        pat: Pat::File("app/tests/e2e/serve-session.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            T(Tier::E2e),
            RealAppIfNative,
            VitestTests(&[WORK_WRITES_TEST]),
            VitestTests(E2E_WALKERS),
        ],
        why: "the MCP session runner the work-writes test starts by path",
    },
    Rule {
        pat: Pat::Under("app/tests/e2e/"),
        effects: &[
            T(Tier::FrontendStatic),
            T(Tier::E2e),
            RealAppIfNative,
            VitestTests(E2E_WALKERS),
        ],
        why: "the Playwright specs",
    },
    Rule {
        pat: Pat::Under("app/tests/real-app/"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            T(Tier::RealApp),
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "the real-app specs",
    },
    Rule {
        pat: Pat::File("app/tests/global-setup.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            T(Tier::E2e),
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "the Playwright global setup",
    },
    Rule {
        pat: Pat::File("app/tests/stale-setup.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            T(Tier::E2e),
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "the stale-list Playwright setup",
    },
    Rule {
        pat: Pat::File("app/tests/vite-warm-entry.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            T(Tier::E2e),
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "the Playwright Vite entry warm-up",
    },
    Rule {
        pat: Pat::File("app/tests/page-server.mjs"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            VitestRealPrograms,
            T(Tier::E2e),
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "the browser tier's page-server lifetime owner",
    },
    Rule {
        pat: Pat::Under("app/tests/fixtures/page-server-exit/"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            VitestRealPrograms,
            T(Tier::E2e),
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "the page-server exit and normal-teardown controls",
    },
    Rule {
        pat: Pat::File("app/tests/page-server-watch.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            VitestRealPrograms,
            T(Tier::E2e),
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "how the browser tier's runner stops when its page server fails",
    },
    // The page-server suite starts real Playwright runs, so the real-programs run runs it, under
    // its own Node config, from inside its leak check; neither is in the unit run.
    Rule {
        pat: Pat::File("app/tests/page-server.test.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRealPrograms,
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "the page-server suite, which starts real Playwright runs",
    },
    Rule {
        pat: Pat::File("app/tests/page-server-leaves-nothing.test.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRealPrograms,
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "the page-server suite's leak check, which runs that suite",
    },
    Rule {
        pat: Pat::File("app/tests/page-server.vitest.config.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRealPrograms,
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "the Node config the page-server suite runs under",
    },
    Rule {
        pat: Pat::File("app/tests/page-server-report.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            VitestRealPrograms,
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "how the leak check reads the page-server suite's report",
    },
    Rule {
        pat: Pat::File("app/tests/owned-process.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            T(Tier::E2e),
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "the Playwright setup process owner",
    },
    Rule {
        pat: Pat::File("app/tests/owned-child.mjs"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestTests(&[OWNED_PROCESS_TEST, PHONE_VITE_TEST]),
            VitestTests(APP_TESTS_WALKERS),
            T(Tier::E2e),
        ],
        why: "the wrapper that ends an owned process's group for the Playwright setup",
    },
    Rule {
        pat: Pat::Under("app/tests/fixtures/owned-child/"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestTests(&[OWNED_PROCESS_TEST]),
            VitestTests(APP_TESTS_WALKERS),
            T(Tier::E2e),
        ],
        why: "the owned-child wrapper's controls",
    },
    Rule {
        pat: Pat::File("app/tests/nested-runner.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            VitestRealPrograms,
            T(Tier::E2e),
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "how a Playwright spec reads a nested runner's failure",
    },
    Rule {
        pat: Pat::Under("app/tests/fixtures/vite-warm-entry/"),
        effects: &[
            T(Tier::FrontendStatic),
            T(Tier::E2e),
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "the Playwright warm-entry controls and expiry probes",
    },
    Rule {
        pat: Pat::File("app/tests/fixture-bound-protocol.json"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            VitestRealPrograms,
            PackageAt("xtask/"),
            T(Tier::RealApp),
            PackageAt("app/src-tauri/"),
        ],
        why: "the fixture timeout protocol shared by app tests, the real-app harness and the \
              compiled gate classifier",
    },
    Rule {
        pat: Pat::File("app/tests/fixture-bound.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            VitestRealPrograms,
            T(Tier::E2e),
            T(Tier::RealApp),
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "how the e2e setup and the real-app driver raise an owned deadline's expiry",
    },
    Rule {
        pat: Pat::File("app/tests/unmount-timers.setup.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestFull(Project::App),
            RealAppIfNative,
        ],
        why: "the app checkout's app and phone Vitest projects load this setup",
    },
    Rule {
        pat: Pat::File("app/tests/serve-folder.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestFull(Project::App),
            RealAppIfNative,
            T(Tier::E2e),
        ],
        why: "the app Vitest setup releases serve folders and the board-link view spec takes \
              one via work-writes",
    },
    Rule {
        pat: Pat::File("app/tests/serve-folder.setup.ts"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestFull(Project::App),
            RealAppIfNative,
        ],
        why: "the app Vitest project loads this setup",
    },
    Rule {
        pat: Pat::Under("app/tests/"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestRelated(Project::App),
            RealAppIfNative,
            VitestTests(APP_TESTS_WALKERS),
        ],
        why: "app tests run by vitest; the real-app specs import some of the helpers",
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
        pat: Pat::File("mobile/package.json"),
        effects: &[
            T(Tier::FrontendStatic),
            VitestFull(Project::Mobile),
            VitestTests(&["app/src/packageManager.test.ts"]),
        ],
        why: "phone dependencies and the package-manager pin the desktop test compares",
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
    // The launcher's tests check each role's ceiling against the seeded lagom policies.
    (
        ".hylla/launcher/",
        "crates/hylla-settings/seed/lagom_policies.json",
    ),
    // The sessions tests hold the client-write bound to the product's seeded value.
    (
        "crates/hylla-sessions/",
        "crates/hylla-settings/seed/terminal_sessions.json",
    ),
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
    ("app/src-tauri/", "app/src/lib/appStore.ts"),
    ("app/src-tauri/", "app/src/modules/terminal/lib/reattach.ts"),
    (
        "app/src-tauri/",
        "app/src/modules/terminal/lib/openedElsewhere.ts",
    ),
    (
        "app/src-tauri/",
        "app/src/modules/terminal/lib/terminalNames.ts",
    ),
    (
        "app/src-tauri/",
        "app/src/modules/sidebar/lib/desktopSession.ts",
    ),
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

/// `(reader, file)`: files an app vitest file reads by path, which no import makes
/// `vitest related` see. A change to one runs the reader: a test file runs alone,
/// a test-support file runs every test that imports it. A folder an app test walks is a
/// [`RULES`] entry instead. [`app_test_problems`] holds this to the source.
pub const VITEST_READS: &[(&str, &str)] = &[
    // The React Compiler is run on the card detail's source, read as text.
    (
        "app/src/features/kanban/KanbanCardDetail.compiled.test.ts",
        "app/src/features/kanban/KanbanCardDetail.tsx",
    ),
    // The seeded workflow event names, byte-equal to the Rust golden.
    (
        "app/src/lib/hylla/client.test.ts",
        "crates/hylla-workflow/src/event.rs",
    ),
    // The question poller's fallback cadence and the settings host's shipped notices.
    (
        "app/src/modules/notices/notices.test.ts",
        "crates/hylla-settings/seed/notices.json",
    ),
    (
        "app/src/settings/sections/settingsHost.test-support.ts",
        "crates/hylla-settings/seed/notices.json",
    ),
    (
        "app/src/settings/sections/settingsHost.test-support.ts",
        "crates/hylla-settings/seed/notice_read_sync.json",
    ),
    // The phone lock's store name and shipped state.
    (
        "app/src/mobile/UnlockWithSetting.test.tsx",
        "mobile/src-tauri/src/phone_lock.rs",
    ),
    (
        "app/src/mobile/phoneStore.test.ts",
        "mobile/src-tauri/src/phone_lock.rs",
    ),
    // The shared style sheet's tokens and the phone's select rule.
    (
        "app/src/features/flow/flowColors.test.ts",
        "app/src/styles/globals.css",
    ),
    (
        "app/src/lib/useZoom.phone.test.ts",
        "app/src/styles/globals.css",
    ),
    (
        "app/src/modules/theme/themes/contrast.test.ts",
        "app/src/styles/globals.css",
    ),
    (
        "app/src/styles/readable.test.ts",
        "app/src/mobile/phoneSelect.css",
    ),
    // Files a test reads by path from its own folder: a style sheet, or source it holds to a rule.
    (
        "app/src/features/flow/FlowSurface.test.tsx",
        "app/src/features/flow/flow.css",
    ),
    (
        "app/src/features/flow/FlowSurface.test.tsx",
        "app/src/features/flow/FlowSurface.tsx",
    ),
    (
        "app/src/features/flow/FlowSurface.test.tsx",
        "app/src/features/flow/flowDraw.ts",
    ),
    (
        "app/src/features/flow/FlowSurface.test.tsx",
        "app/src/features/flow/FlowStepList.tsx",
    ),
    (
        "app/src/features/flow/flowColors.test.ts",
        "app/src/features/flow/flow.css",
    ),
    // The phone bundle the bundle check builds starts at this entry, which the check imports
    // nowhere: its page, `app/mobile.html`, and the Vite config are app files the whole suite
    // runs for. The rows after it are what only the entry imports (`BUILT_FROM` holds them).
    (
        "app/src/mobile/MobileApp.test.tsx",
        "app/src/mobile/main.tsx",
    ),
    (
        "app/src/mobile/MobileApp.test.tsx",
        "app/src/mobile/MobileShell.tsx",
    ),
    (
        "app/src/mobile/MobileApp.test.tsx",
        "app/src/mobile/QuestionLinks.tsx",
    ),
    (
        "app/src/mobile/MobileApp.test.tsx",
        "app/src/mobile/selectionDrag.ts",
    ),
    (
        "app/src/mobile/MobileApp.test.tsx",
        "app/src/mobile/phoneInputs.css",
    ),
    (
        "app/src/mobile/MobileApp.test.tsx",
        "app/src/mobile/phoneLayers.css",
    ),
    (
        "app/src/mobile/MobileApp.test.tsx",
        "app/src/mobile/phoneSelect.css",
    ),
    (
        "app/src/mobile/MobileApp.test.tsx",
        "app/src/styles/globals.css",
    ),
    (
        "app/src/mobile/MobileApp.test.tsx",
        "app/src/styles/code-highlight.css",
    ),
    (
        "app/src/mobile/MobileApp.test.tsx",
        "app/src/styles/shadcn-tailwind.css",
    ),
    (
        "app/src/mobile/phoneInputs.test.ts",
        "app/src/mobile/phoneInputs.css",
    ),
    (
        "app/src/mobile/phoneInputs.test.ts",
        "app/src/mobile/main.tsx",
    ),
    (
        "app/src/mobile/phoneInputs.test.ts",
        "app/src/mobile/phoneLayers.css",
    ),
    (
        "app/src/mobile/phoneSelect.test.ts",
        "app/src/mobile/phoneSelect.css",
    ),
    (
        "app/src/mobile/phoneSelect.test.ts",
        "app/src/mobile/main.tsx",
    ),
    (
        "app/src/modules/markdown/MarkdownPreviewPane.test.ts",
        "app/src/modules/markdown/MarkdownPreviewPane.tsx",
    ),
    (
        "app/src/modules/markdown/MarkdownPreviewPane.test.ts",
        "app/src/modules/markdown/MarkdownText.tsx",
    ),
    (
        "app/src/modules/preview/PreviewPane.test.ts",
        "app/src/modules/preview/PreviewPane.tsx",
    ),
    (
        "app/src/modules/terminal/block/blockFont.test.ts",
        "app/src/modules/terminal/block/block.css",
    ),
    (
        "app/src/styles/readable.test.ts",
        "app/src/styles/globals.css",
    ),
    (
        "app/src/styles/shadcnVendored.test.ts",
        "app/src/styles/globals.css",
    ),
    (
        "app/src/styles/shadcnVendored.test.ts",
        "app/src/styles/shadcn-tailwind.css",
    ),
    (
        "app/src/styles/shadcnVendored.test.ts",
        "app/src/styles/shadcn-tailwind.LICENSE.md",
    ),
    (
        "app/tests/page-server-watch.test.ts",
        "app/tests/page-server-watch.ts",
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

/// Every package of the three graphs; the front-end files a Tauri suite runs mapped to that
/// crate's directory (`ts_imports::contract_reads`); and the files that reach native code in the
/// tree (`ts_imports::real_app_reads`).
pub struct Packages(
    pub Vec<Package>,
    pub BTreeMap<String, BTreeSet<String>>,
    pub BTreeSet<String>,
);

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
        Ok(Packages(
            out,
            ts_imports::contract_reads(&root)?,
            ts_imports::real_app_reads(&root)?,
        ))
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

/// A rule whose every effect is a front-end tier: no cargo test runs for it.
pub fn is_front_end(rule: &Rule) -> bool {
    !is_prose(rule)
        && rule.effects.iter().all(|e| {
            matches!(
                e,
                Prose
                    | VitestRelated(_)
                    | VitestTests(_)
                    | VitestFull(_)
                    | VitestRealPrograms
                    | E2eSpec
                    | RealAppIfNative
                    | T(Tier::FrontendStatic | Tier::E2e | Tier::RealApp)
            )
        })
}

/// The rule deciding `path`, or `None` when the map does not know it.
pub fn rule_for(path: &str) -> Option<&'static Rule> {
    RULES.iter().find(|r| r.pat.matches(path))
}

/// Which plan a caller makes: the local gate's (`ci-job changed`, `check-mine`, the recipe), or
/// the hosted gate's (`gate-plan --github-output`, its carry and its push base).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Local,
    /// Gives a local tool's path ([`Effect::LocalTool`]) only [`hosted_local_effects`].
    Hosted,
}

/// What the hosted plan selects for a local tool's path. Hosted lint still compiles the whole
/// workspace and runs the hook suites, the guards that read every tracked file still read the
/// path, and xtask's tests (on Linux and, for its macOS modules, on the Mac runner) still compile
/// and read the local tools. So the path keeps those checks: as a path that is neither prose nor
/// front end it selects lint, xtask's tests and the phone suite's team-id search, and an xtask
/// file reaches xtask. It reaches no other package and never every job.
pub fn hosted_local_effects(path: &str) -> &'static [Effect] {
    if path.starts_with("xtask/") {
        &[PackageAt("xtask/")]
    } else {
        &[]
    }
}

/// The changed paths whose macOS code a hosted job can build: `changed` less each local tool's
/// path outside xtask, which no hosted macOS job compiles.
pub fn hosted_mac_paths(changed: &[String]) -> Vec<String> {
    changed
        .iter()
        .filter(|p| p.starts_with("xtask/") || !is_local_tool(p))
        .cloned()
        .collect()
}

/// Whether `path`'s rule marks it a local tool ([`Effect::LocalTool`]). A path no rule names is
/// none.
pub fn is_local_tool(path: &str) -> bool {
    rule_for(path).is_some_and(|r| r.effects.iter().any(|e| matches!(e, LocalTool)))
}

/// Whether the real-app and e2e tiers may run on the base's prebuilt binaries:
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

/// Whether the change can alter what lint's whole-workspace clippy and rustdoc check see. It
/// cannot only when the plan reaches no workspace package and the map calls every changed path
/// prose or front end. The Tauri crates are outside the workspace (`exclude` in the root
/// `Cargo.toml`), so a front-end file only they read leaves both builds as they were; the
/// `tauri-suites` job runs their own. A Rust file, a Cargo manifest or lock, Cargo or toolchain
/// configuration, and a path the map cannot place always can.
pub fn reaches_workspace_builds(p: &Plan) -> bool {
    p.everything.is_some()
        || p.decisions
            .iter()
            .any(|(t, r)| matches!(t, Tier::Clippy | Tier::Doctests) && r.is_ok())
        || p.routes.iter().any(|(path, _)| {
            builds_rust(path) || !rule_for(path).is_some_and(|r| is_prose(r) || is_front_end(r))
        })
}

/// A path whose shape alone says it feeds a Rust build, whatever rule the map gives it.
fn builds_rust(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    path.ends_with(".rs")
        || path.starts_with(".cargo/")
        || path.contains("/.cargo/")
        || matches!(
            file,
            "Cargo.toml"
                | "Cargo.lock"
                | "rust-toolchain"
                | "rust-toolchain.toml"
                | "clippy.toml"
                | ".clippy.toml"
        )
}

/// How much of one vitest project runs.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Vitest {
    None,
    /// Repo-relative paths whose dependent tests run.
    Related(BTreeSet<String>),
    Full,
}

/// The frontend unit selection passed between hosted jobs as one JSON value.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrontendSelection {
    pub app: Vitest,
    pub mobile: Vitest,
    pub real_programs: bool,
}

// Leave room for the variable name and runner overhead in a single environment entry.
const HOSTED_SELECTION_BYTES: usize = 32 * 1024;

impl FrontendSelection {
    fn hosted_json(mut self) -> String {
        let json = serde_json::to_string(&self).expect("JSON frontend selection");
        if json.len() <= HOSTED_SELECTION_BYTES {
            return json;
        }
        for project in [&mut self.app, &mut self.mobile] {
            if matches!(project, Vitest::Related(_)) {
                *project = Vitest::Full;
            }
        }
        self.real_programs |= self.app == Vitest::Full;
        serde_json::to_string(&self).expect("JSON frontend selection")
    }
}

impl From<&Plan> for FrontendSelection {
    fn from(plan: &Plan) -> Self {
        Self {
            app: plan.app.clone(),
            mobile: plan.mobile.clone(),
            real_programs: plan.real_programs,
        }
    }
}

/// Which Playwright specs the e2e tier runs, so a change to specs alone pays for those specs only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum E2eSpecs {
    None,
    /// Repo-relative spec paths, the ledger spec always among them.
    Specs(BTreeSet<String>),
    Full,
}

/// The spec whose ledger names every spec file in the folder. A changed or added spec can leave
/// it red with no other spec failing, so every narrowed run carries it.
pub const E2E_LEDGER_SPEC: &str = "app/tests/e2e/settled-summary.spec.ts";

/// Whether `path` is safe as one bare shell word and one Playwright file filter. The map narrows
/// only such a path; any other runs the whole tier.
pub fn plain_spec_path(path: &str) -> bool {
    !path.is_empty()
        && path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"./-".contains(&b))
}

pub struct Plan {
    /// Why every tier runs, when one path forces it.
    pub everything: Option<String>,
    /// Package indices the change reaches.
    pub reached: BTreeSet<usize>,
    /// Package indices a changed path selects by itself (its owner, a package the map names for
    /// it, a package whose tests read it), before their dependents; every package when every
    /// tier runs. `gate-overlap` compares one change's with another's reach.
    pub touched: BTreeSet<usize>,
    pub decisions: Vec<(Tier, Result<String, String>)>,
    pub app: Vitest,
    pub mobile: Vitest,
    /// Whether the app's real-programs run ([`REAL_PROGRAMS_PROJECT`]) runs: a changed path it
    /// reads, or the whole app suite.
    pub real_programs: bool,
    pub e2e: E2eSpecs,
    /// Whether a changed path selects the e2e tier by itself (a spec, or a path every spec
    /// shares), or every tier runs; not when e2e runs only because the change reaches
    /// hylla-fe-api. `gate-overlap` compares it with the other change's e2e run.
    pub e2e_touched: bool,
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
/// run them twice. `cargo xtask coverage` runs it.
pub const COVERAGE_OFF_PUSH: &str = "weekly on GitHub and before a release \
     (`cargo xtask coverage`); the push gate runs the Rust tests once";

const FOUNDATION: &str = "hylla-foundation";
const FE_API: &str = "hylla-fe-api";
const XTASK: &str = "xtask";

/// The tiers that run a suite. Tree-leaks runs after them, since any could write into the tree.
const SUITES: [Tier; 11] = [
    Tier::Tests,
    Tier::GateTests,
    Tier::Doctests,
    Tier::Coverage,
    Tier::Foundation,
    Tier::VitestApp,
    Tier::VitestMobile,
    Tier::TauriTest,
    Tier::MobileTest,
    Tier::RealApp,
    Tier::E2e,
];

/// Each per-push `ci-job` job the map selects, and the tiers whose selection runs it.
/// `ci-job changed` runs the job when any of its tiers is selected, unless
/// [`ci_job::OFF_ROUND_JOBS`] names it. No hosted job runs these.
pub const TIER_JOBS: &[(&str, &[Tier])] = &[
    ("lint", &[Tier::Lint, Tier::Clippy]),
    ("test", &[Tier::Tests, Tier::GateTests, Tier::Foundation]),
    (
        "tauri-suites",
        &[
            Tier::TauriClippy,
            Tier::TauriTest,
            Tier::MobileClippy,
            Tier::MobileTest,
        ],
    ),
    ("frontend-static", &[Tier::FrontendStatic]),
    ("frontend-unit", &[Tier::VitestApp, Tier::VitestMobile]),
    // The browser tier against the real devserver: one WebKit project
    // (`ci_job::E2E_PR_PROJECT`). One job id for all its shards (`ci_job::E2E_SHARDS`): the map
    // selects or skips them together.
    ("e2e", &[Tier::E2e]),
];

/// A per-push `ci-job` job the changed paths select by themselves, with no tier between: the
/// security scans judge manifests, lockfiles and their own configuration, which no gate tier
/// models. A change the map cannot place still runs it, since every job runs then.
pub struct PathJob {
    pub job: &'static str,
    /// A file with one of these names, in any directory.
    pub names: &'static [&'static str],
    /// These exact paths, and everything under one that ends in `/`.
    pub paths: &'static [&'static str],
    /// What the paths above are: the skip reason reads `no changed path is <why>`.
    pub why: &'static str,
}

impl PathJob {
    pub fn selects(&self, path: &str) -> bool {
        let file = path.rsplit('/').next().unwrap_or(path);
        self.names.contains(&file)
            || self
                .paths
                .iter()
                .any(|p| path == *p || (p.ends_with('/') && path.starts_with(p)))
    }
}

/// A change whose paths cannot change what the scans read does not run them in `ci-job changed`.
/// `ci.yml`'s `deps` job runs the same scans on every pull request and once a day, whatever
/// changed ([`GITHUB_JOBS`]).
pub const PATH_JOBS: &[PathJob] = &[PathJob {
    job: "deps-security",
    names: &[
        "Cargo.toml",
        "Cargo.lock",
        "package.json",
        "pnpm-lock.yaml",
        "pnpm-workspace.yaml",
    ],
    paths: &["osv-scanner.toml", "deny.toml", ".github/"],
    why: "a dependency manifest, a lockfile, the scanners' configuration or a workflow",
}];

/// The `ci-job` jobs the map does not select, each with when it runs instead. None is per push.
/// Only the nightly workflow runs some of them on hosted runners, and it holds no merge.
pub const NOT_MAPPED: &[(&str, &str)] = &[
    ("coverage", "by name only"),
    (
        "cache-warm",
        "by name only, building the test artifacts only when its cache key misses; it runs no \
         test",
    ),
    (
        "build",
        "by name, and in `ci-job changed` when the change only moves the shared version \
         (`xtask/src/version_bump.rs`): then it runs in place of every test job",
    ),
    (
        "e2e-full",
        "by name, and in the hosted nightly workflow's `browser` job: the whole browser matrix, \
         which the recipe's GATE_HEAVY=e2e also runs",
    ),
    (
        "real-app",
        "in a local round as the real-app tier, which calls this job, and in `ci-job nightly` and \
         the hosted nightly workflow, which run the whole filter whatever changed",
    ),
    (
        "timing",
        "never in a round: by name, in `ci-job nightly` and in the hosted nightly workflow",
    ),
    (
        "hook-suites",
        "by name, in `ci-job nightly` and in the hosted nightly workflow; `lint` runs the suites when a path under \
         `.claude/` or one of `xtask/src/ci_job.rs`, `xtask/src/gate_map.rs` and \
         `xtask/src/pinned_python.rs` changed, or the plan runs everything",
    ),
    (
        "docs",
        "no hosted job: by name, and in `ci-job nightly`; `lint` builds the workspace docs in every run but a gate round (`ci-job changed` in the gate's checkout)",
    ),
];

/// The jobs `ci.yml` runs on GitHub for a pull request, each with the local `ci-job` job it
/// mirrors and how much of it. Both run on every pull request, whatever changed, and hold no
/// merge: the map selects neither, and no tier is left to them. `.github/workflows/ci.yml`
/// defines them. The merge gate is the hosted gate's `gate` check, whose jobs the map selects
/// ([`github_output`]).
pub const GITHUB_JOBS: &[(&str, &str, &str)] = &[
    (
        "fmt",
        "lint",
        "lint's format checks, cargo fmt --check for the three cargo workspaces",
    ),
    (
        "deps",
        "deps-security",
        "the same osv-scanner and cargo-deny scans, also once a day",
    ),
];

/// The tiers no `ci-job` job carries, each with why: the gate recipe is their only gate.
pub const LOCAL_ONLY: &[(Tier, &str)] = &[
    (
        Tier::OwnedPins,
        "network-bound against our owned packages' remotes",
    ),
    (Tier::Discovery, "the test job builds before it runs"),
    (Tier::Doctests, "no ci-job job runs doctests"),
    (
        Tier::Coverage,
        "the coverage job runs by name, not per push",
    ),
    (
        Tier::FeatureChecks,
        "one crate's feature gates, which no shipped build narrows to",
    ),
    (Tier::RealApp, REAL_APP_LOCAL),
    (Tier::TreeLeaks, "every suite job ends with its own"),
];

/// Why real-app stays in the gate recipe though it is heavy: no `ci-job` job carries it, since it
/// launches the macOS desktop app and drives it through AppKit.
pub const REAL_APP_LOCAL: &str = "it drives the macOS desktop app, so it stays local";

/// The tiers too heavy for the gate recipe. One a `ci-job` job carries ([`TIER_JOBS`]) is
/// skipped in the recipe and left to that job: in `ci-job changed`, the other local checkpoint,
/// or for [`ci_job::OFF_ROUND_JOBS`] in `ci-job nightly`, and in the whole matrix
/// (`ci-job e2e-full`) of the hosted nightly; one no job carries stays in the
/// recipe, since a check no gate runs is not one. No tier is left to
/// `ci.yml`, whose jobs run none ([`GITHUB_JOBS`]). `--heavy` runs any of them here on
/// demand.
pub const HEAVY: &[Tier] = &[
    Tier::TauriTest,
    Tier::MobileTest,
    Tier::RealApp,
    Tier::E2e,
    Tier::Foundation,
    Tier::Coverage,
];

/// The `ci-job` job that carries `t`, if one does.
pub fn tier_job(t: Tier) -> Option<&'static str> {
    TIER_JOBS
        .iter()
        .find(|(_, tiers)| tiers.contains(&t))
        .map(|(job, _)| *job)
}

/// Parses `--heavy`: comma-separated heavy tier names, or `all`.
pub fn parse_heavy(s: &str) -> Result<BTreeSet<Tier>> {
    let mut out = BTreeSet::new();
    for w in s.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        if w == "all" {
            out.extend(HEAVY.iter().copied());
            continue;
        }
        match HEAVY.iter().find(|t| t.name() == w) {
            Some(t) => {
                out.insert(*t);
            }
            None => {
                let names: Vec<&str> = HEAVY.iter().map(|t| t.name()).collect();
                bail!(
                    "gate-plan: --heavy takes all or {}, not '{w}'",
                    names.join(", ")
                );
            }
        }
    }
    Ok(out)
}

/// What the gate recipe runs: the map's decisions, minus each heavy tier a `ci-job changed` job
/// carries unless `heavy` asks for it here, and minus each tier `stamp` says a passing gate
/// already ran on this exact tree. Tree-leaks follows the suites that remain.
pub fn local_decisions(
    p: &Plan,
    heavy: &BTreeSet<Tier>,
    stamp: Option<&gate_stamp::Stamp>,
) -> Vec<(Tier, Result<String, String>)> {
    let mut out: Vec<(Tier, Result<String, String>)> = p
        .decisions
        .iter()
        .map(|(t, r)| {
            let stamped = stamp
                .filter(|_| r.is_ok() && !heavy.contains(t))
                .and_then(|s| s.passed(t.name()).map(|pass| (s, pass)));
            let r = if let Some((s, pass)) = stamped {
                Err(format!(
                    "passed on this exact tree {} by gate {} at {} (stamp {})",
                    short(&s.tree),
                    pass.gate,
                    short(&pass.head),
                    s.path.display()
                ))
            } else if heavy.contains(t) {
                Ok(format!(
                    "requested by --heavy; the map: {}",
                    match r {
                        Ok(w) | Err(w) => w,
                    }
                ))
            } else if !HEAVY.contains(t) {
                r.clone()
            } else {
                match (r, tier_job(*t)) {
                    (Ok(w), Some(job)) => Err(format!(
                        "{}: {w}{}; GATE_HEAVY={} runs it here",
                        if ci_job::OFF_ROUND_JOBS.contains(&job) {
                            format!(
                                "left to ci-job {job} by name and in ci-job nightly, never a round"
                            )
                        } else {
                            format!("left to ci-job changed ({job})")
                        },
                        if job == ci_job::E2E {
                            format!(
                                "; ci-job {job} runs {} only, and the whole matrix runs \
                                 locally once per batch (GATE_HEAVY=e2e or ci-job {}) and in \
                                 the hosted nightly",
                                ci_job::E2E_PR_PROJECT,
                                ci_job::E2E_FULL
                            )
                        } else {
                            String::new()
                        },
                        t.name()
                    )),
                    (Ok(w), None) => Ok(format!(
                        "{w} (heavy, but {})",
                        LOCAL_ONLY
                            .iter()
                            .find(|(l, _)| l == t)
                            .map_or("no ci-job job carries it", |(_, why)| *why)
                    )),
                    (Err(w), _) => Err(w.clone()),
                }
            };
            (*t, r)
        })
        .collect();
    let ran: Vec<&str> = out
        .iter()
        .filter(|(t, r)| SUITES.contains(t) && r.is_ok())
        .map(|(t, _)| t.name())
        .collect();
    let leaks = if ran.is_empty() {
        Err(Tier::TreeLeaks.selected_by().to_owned())
    } else {
        Ok(format!("after {}", ran.join(", ")))
    };
    for (t, r) in &mut out {
        if *t == Tier::TreeLeaks {
            *r = leaks.clone();
        }
    }
    out
}

/// Each `ci-job` job the map selects ([`TIER_JOBS`], then [`PATH_JOBS`]): whether the plan runs
/// it, and why.
pub fn job_selection(p: &Plan) -> Vec<(&'static str, Result<String, String>)> {
    let by_tier = TIER_JOBS.iter().map(|(job, tiers)| {
        let hit = p
            .decisions
            .iter()
            .filter(|(t, _)| tiers.contains(t))
            .find_map(|(t, r)| r.as_ref().ok().map(|w| format!("{}: {w}", t.name())));
        let names: Vec<&str> = tiers.iter().map(|t| t.name()).collect();
        (
            *job,
            hit.ok_or_else(|| format!("the map selects none of {}", names.join(", "))),
        )
    });
    let by_path = PATH_JOBS.iter().map(|j| {
        let hit = match &p.everything {
            Some(why) => Some(format!("every job: {why}")),
            None => p
                .routes
                .iter()
                .find(|(path, _)| j.selects(path))
                .map(|(path, _)| format!("{path}: {}", j.why)),
        };
        (
            j.job,
            hit.ok_or_else(|| format!("no changed path is {}", j.why)),
        )
    });
    by_tier.chain(by_path).collect()
}

/// The packages `ci-job changed`'s `test` job runs, space-separated, or `--workspace` when every
/// tier runs. Its own selection decides whether it runs at all.
pub fn test_packages(pkgs: &Packages, p: &Plan) -> String {
    if p.everything.is_some() {
        return "--workspace".to_owned();
    }
    let on = |t: Tier| p.decisions.iter().any(|(d, r)| *d == t && r.is_ok());
    let mut names: BTreeSet<&str> = BTreeSet::new();
    if on(Tier::Tests) {
        names.extend(
            p.workspace(pkgs)
                .iter()
                .map(|x| x.name.as_str())
                .filter(|n| *n != FOUNDATION),
        );
    }
    if on(Tier::GateTests) {
        names.insert(XTASK);
    }
    if on(Tier::Foundation) {
        names.insert(FOUNDATION);
    }
    names.into_iter().collect::<Vec<_>>().join(" ")
}

/// The hosted gate's `rust-tests` parts for a wide selection: hashed partitions side by side.
pub const HOSTED_TEST_PARTS: u32 = 6;

/// The most packages a selection holds and still runs its hosted tests as one part. Each part
/// pays about six minutes of runner set-up before its first test. xtask's own tests, the most
/// common narrow selection, take under a minute in one part; fifteen packages take about ten
/// minutes and the whole workspace about twelve, too near nextest's 20-minute run ceiling.
pub const ONE_PART_MAX_PACKAGES: usize = 4;

/// Archive scope, shard filter and matrix all describe the same selected tests. The extra
/// stand-ins in a narrow archive supply programs to tests without adding tests to their scope.
struct HostedTests {
    archive: String,
    filter: String,
    parts: String,
}

fn hosted_tests(packages: &str, selected: bool) -> Result<HostedTests> {
    let full = packages == "--workspace";
    let mut names = Vec::new();
    if !full && (!packages.is_empty() || selected) {
        for name in packages.split(' ') {
            if name.is_empty()
                || name.starts_with('-')
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                || names.contains(&name)
            {
                bail!("invalid hosted test package selection: {packages:?}");
            }
            names.push(name);
        }
    }
    let filter = if packages.is_empty() {
        String::new()
    } else {
        gate_filterset(&names)
    };
    let parts = hosted_test_parts(names.len());
    let archive = if names.is_empty() {
        packages.to_owned()
    } else {
        if !names.contains(&"hylla-stand-ins") {
            names.push("hylla-stand-ins");
        }
        names.join(" ")
    };
    Ok(HostedTests {
        archive,
        filter,
        parts,
    })
}

/// A narrow selection uses one runner. The disabled job keeps a valid, unused matrix.
fn hosted_test_parts(count: usize) -> String {
    let parts = if count == 0 || count > ONE_PART_MAX_PACKAGES {
        HOSTED_TEST_PARTS
    } else {
        1
    };
    let list: Vec<String> = (1..=parts).map(|k| k.to_string()).collect();
    format!("[{}]", list.join(","))
}

/// The workspace packages whose sources or manifest hold a platform gate that sets macOS apart
/// from Linux (`MAC_GATES`). The hosted gate's Linux partitions run only the Linux side of such a
/// gate, so its `mac-crates` job runs these packages' tests on macOS.
/// `every_package_with_a_macos_gate_runs_on_macos` keeps the list whole: a new gate in a package
/// left off it fails xtask's own tests.
pub const MAC_PACKAGES: &[&str] = &[
    "hylla-cli",
    "hylla-config",
    "hylla-core",
    "hylla-fe-api",
    "hylla-harness",
    "hylla-mcp",
    "hylla-runtime",
    "hylla-sessions",
    "hylla-settings",
    "hylla-sqlite",
    "hylla-storage-sqlite",
    "hylla-test-support",
    "hylla-work",
    "xtask",
];

/// The words of a platform gate that sets macOS apart from Linux, with no spaces.
pub const MAC_GATES: [&str; 3] = [
    r#"target_os="macos""#,
    r#"target_vendor="apple""#,
    r#"target_os="linux""#,
];

/// The packages of [`MAC_PACKAGES`] the plan's test packages reach, space-separated: all of them
/// when every tier runs.
pub fn mac_packages(pkgs: &Packages, p: &Plan) -> String {
    let reached = test_packages(pkgs, p);
    let reached: BTreeSet<&str> = reached.split(' ').collect();
    let all = reached.contains("--workspace");
    MAC_PACKAGES
        .iter()
        .copied()
        .filter(|n| all || reached.contains(n))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The hosted gate's workflow. A change to it runs its macOS job on the pull request.
pub const HOSTED_GATE_WORKFLOW: &str = ".github/workflows/hosted-gate.yml";

/// Whether `text`, with its spaces removed, holds one of [`MAC_GATES`].
pub fn holds_mac_gate(text: &str) -> bool {
    let flat: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    MAC_GATES.iter().any(|g| flat.contains(g))
}

/// The root build inputs that hold no gate text but change how every platform builds; a change to
/// one counts as macOS-specific. `Cargo.lock` and the `Cargo.toml` files do not count by
/// themselves: every builder builds a dependency change on macOS, on the developer's Mac, before
/// the pull request, and the nightly runs the macOS job whole.
pub const MAC_BUILD_INPUTS: [&str; 2] = ["rust-toolchain.toml", ".cargo/config.toml"];

/// Whether `path` names a file whose text can hold compiled platform code, so a platform gate in it
/// decides what each platform builds: a Rust source (`.rs`, build scripts too), a Cargo manifest
/// (`Cargo.toml`, for its `[target.'cfg(...)'.*]` tables) and a Cargo config (`.cargo/config.toml`
/// or `.cargo/config`, at any depth, for its `[target.'cfg(...)']` tables). Prose and data
/// (markdown, JSON, YAML, text, and every other file) never do, even when they quote a gate.
fn can_hold_platform_code(path: &str) -> bool {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    let in_cargo_dir = dir == ".cargo" || dir.ends_with("/.cargo");
    file.ends_with(".rs")
        || file == "Cargo.toml"
        || (in_cargo_dir && matches!(file, "config.toml" | "config"))
}

/// The first of `changed` that holds macOS-specific code: the hosted gate's workflow; one of
/// [`MAC_BUILD_INPUTS`]; and, of the files that can hold platform code ([`can_hold_platform_code`]),
/// a file whose text in `root`'s working tree, or at `base`, holds a
/// platform gate ([`holds_mac_gate`]), so an edit that removes a gate counts too; a file whose
/// module a module file above it declares behind such a gate ([`under_mac_gated_module`]); a file
/// gone from the tree inside a [`MAC_PACKAGES`] package. In doubt a path counts: a name git quoted (it
/// starts with `"`), a file that cannot be read for a reason other than its absence, or a base
/// version that cannot be read for a reason other than the path's absence at `base`. `None` when
/// no changed file does.
pub fn mac_specific_change(
    root: &Path,
    pkgs: &Packages,
    base: Option<&str>,
    changed: &[String],
) -> Option<String> {
    changed
        .iter()
        .find(|path| {
            if path.as_str() == HOSTED_GATE_WORKFLOW
                || MAC_BUILD_INPUTS.contains(&path.as_str())
                || path.starts_with('"')
            {
                return true;
            }
            if !can_hold_platform_code(path) {
                return false;
            }
            let now = match std::fs::read(root.join(path)) {
                Ok(bytes) => {
                    holds_mac_gate(&String::from_utf8_lossy(&bytes))
                        || under_mac_gated_module(root, path)
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => pkgs
                    .owner(path)
                    .is_some_and(|i| MAC_PACKAGES.contains(&pkgs.0[i].name.as_str())),
                Err(_) => true,
            };
            now || base.is_some_and(|base| gated_at(root, base, path))
        })
        .cloned()
}

/// Whether a module file above the Rust file `path`, up to its crate root, declares the module
/// `path` belongs to behind a platform gate ([`holds_mac_gate`] on the declaration's
/// attributes, or on the declaring file's own inner attributes, `#![cfg(...)]` at its top): the
/// Linux jobs never compile such a file, though its own text may hold no gate. The declaring file
/// is `<parent>/mod.rs`, `<parent>.rs`, `lib.rs` or `main.rs`; else, as [`other_declarers`]
/// finds them, a target root beside the module's folder, a file with an inline `mod <parent> {}`,
/// or a file whose `#[path]` attribute names `path`. A target root of its own (a file directly
/// in `tests/`, `src/bin/`, `benches/` or `examples/`, or a crate's `build.rs`) stops the walk.
/// In doubt it counts: a file that cannot be read on the way, or one that nothing declares (an
/// `include!`, a helper no `#[path]` names).
fn under_mac_gated_module(root: &Path, path: &str) -> bool {
    let mut path = path.to_owned();
    // A bound on the walk, so a cycle of `#[path]` declarations counts instead of looping.
    for _ in 0..64 {
        let Some((dir, file)) = path.rsplit_once('/') else {
            return false;
        };
        let Some(stem) = file.strip_suffix(".rs") else {
            return false;
        };
        if matches!(stem, "lib" | "main") {
            return false;
        }
        let (name, parent) = match (stem, dir.rsplit_once('/')) {
            ("mod", Some((parent, name))) => (name, parent),
            ("mod", None) => return false,
            _ => (stem, dir),
        };
        let mut any_parent = false;
        let mut declared = None;
        for at in ["/mod.rs", ".rs", "/lib.rs", "/main.rs"].map(|end| format!("{parent}{end}")) {
            let text = match std::fs::read(root.join(&at)) {
                Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return true,
            };
            any_parent = true;
            if let Some(attrs) = mod_declaration(&text, |n, _| n == name) {
                if holds_mac_gate(&attrs) || holds_mac_gate(&inner_attributes(&text)) {
                    return true;
                }
                declared.get_or_insert(at);
            }
        }
        if declared.is_none() {
            if !any_parent && target_root(root, dir, file) {
                return false;
            }
            let Ok(found) = other_declarers(root, &path, name, parent, any_parent) else {
                return true;
            };
            // Linux compiles the file when one declaration of it is ungated.
            match found.iter().find(|(_, gated)| !gated) {
                Some((at, _)) => declared = Some(at.clone()),
                None if !found.is_empty() => return true,
                None => {}
            }
        }
        match declared {
            Some(at) => path = at,
            None => return true,
        }
    }
    true
}

/// Whether `file` in `dir` is a target's own root, which no module file declares: a file
/// directly in a target folder ([`target_dir`]), or a `build.rs` beside its crate's
/// `Cargo.toml`.
fn target_root(root: &Path, dir: &str, file: &str) -> bool {
    target_dir(dir) || (file == "build.rs" && root.join(dir).join("Cargo.toml").is_file())
}

/// Whether each `.rs` file directly in `dir` is a target root: `tests/`, `benches/`,
/// `examples/` or `src/bin/`, or a `src/` with no `lib.rs` or `main.rs`, whose roots its
/// `Cargo.toml` names by path.
fn target_dir(dir: &str) -> bool {
    let last = dir.rsplit('/').next().unwrap_or(dir);
    matches!(last, "tests" | "benches" | "examples" | "src")
        || dir == "src/bin"
        || dir.ends_with("/src/bin")
}

/// The nearest folder at or above `dir` that holds a `Cargo.toml`, if any.
fn crate_dir(root: &Path, dir: &str) -> Option<String> {
    let mut at = dir;
    loop {
        if root.join(at).join("Cargo.toml").is_file() {
            return Some(at.to_owned());
        }
        at = at.rsplit_once('/')?.0;
    }
}

/// The files that declare `path`, the module `name` in the folder `parent`, when no module file
/// of `parent` does, each with whether its declaration is gated ([`holds_mac_gate`] on the
/// `mod` line's attributes, an inline block's, or the file's inner ones). With no module file of
/// `parent` at all (`any_parent` false) they are: a target root directly in `parent` with
/// `mod <name>;`; a module file or target root of the folder above `parent` with an inline
/// `mod <parent> { ... }` and `mod <name>;`. Always: a file whose `#[path]` attribute names
/// `path`, searched beside it and, with no module file of `parent`, in the folder above and in
/// its crate's `tests/` and `src/`. `Err` when a folder or a file there cannot be read.
fn other_declarers(
    root: &Path,
    path: &str,
    name: &str,
    parent: &str,
    any_parent: bool,
) -> Result<Vec<(String, bool)>, ()> {
    let read = |at: &str| -> Result<Option<String>, ()> {
        match std::fs::read(root.join(at)) {
            Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(()),
        }
    };
    let gated =
        |attrs: &str, text: &str| holds_mac_gate(attrs) || holds_mac_gate(&inner_attributes(text));
    let named = |n: &str, _: &str| n == name;
    let mut found = Vec::new();
    let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
    let mut dirs = vec![dir.to_owned()];
    if !any_parent {
        if target_dir(parent) {
            for at in rs_files(root, parent)? {
                let text = read(&at)?.unwrap_or_default();
                if let Some(attrs) = mod_declaration(&text, named) {
                    found.push((at, gated(&attrs, &text)));
                }
            }
        }
        if let Some((up, inline)) = parent.rsplit_once('/') {
            let mut files: Vec<String> = ["/mod.rs", ".rs", "/lib.rs", "/main.rs"]
                .map(|end| format!("{up}{end}"))
                .into();
            if target_dir(up) {
                files.extend(rs_files(root, up)?);
            }
            for at in files {
                let Some(text) = read(&at)? else {
                    continue;
                };
                if let (Some(outer), Some(attrs)) =
                    (inline_module(&text, inline), mod_declaration(&text, named))
                {
                    let gate = holds_mac_gate(&outer) || gated(&attrs, &text);
                    found.push((at, gate));
                }
            }
            dirs.push(up.to_owned());
        }
        if let Some(krate) = crate_dir(root, dir) {
            dirs.extend([format!("{krate}/tests"), format!("{krate}/src")]);
        }
    }
    let mut searched = Vec::new();
    for dir in dirs {
        if searched.contains(&dir) {
            continue;
        }
        for at in rs_files(root, &dir)? {
            if at == path {
                continue;
            }
            let text = read(&at)?.unwrap_or_default();
            let names_path = |_: &str, attrs: &str| {
                path_attribute(attrs)
                    .and_then(|value| joined(&dir, &value))
                    .is_some_and(|resolved| resolved == path)
            };
            if let Some(attrs) = mod_declaration(&text, names_path) {
                found.push((at, gated(&attrs, &text)));
            }
        }
        searched.push(dir);
    }
    Ok(found)
}

/// The `.rs` files directly in `dir`, sorted; none when `dir` does not exist, `Err` when it
/// cannot be read.
fn rs_files(root: &Path, dir: &str) -> Result<Vec<String>, ()> {
    let entries = match std::fs::read_dir(root.join(dir)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(()),
    };
    let mut files: Vec<String> = entries
        .filter_map(|e| {
            let e = e.ok()?;
            e.file_type().ok()?.is_file().then_some(())?;
            e.file_name().into_string().ok()
        })
        .filter(|n| n.ends_with(".rs"))
        .map(|n| format!("{dir}/{n}"))
        .collect();
    files.sort();
    Ok(files)
}

/// The value of the `path = "..."` attribute among `attrs`, with spaces removed.
fn path_attribute(attrs: &str) -> Option<String> {
    let flat: String = attrs.chars().filter(|c| !c.is_whitespace()).collect();
    let (_, after) = flat.split_once("path=\"")?;
    Some(after.split_once('"')?.0.to_owned())
}

/// `rel` read from the folder `dir`, with `.` and `..` resolved; `None` when it leaves the
/// tree.
fn joined(dir: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// The inner attributes (`#![...]`) at the top of `text`, joined, skipping blank and comment
/// lines. An attribute that does not close takes the rest of the text, so its gate still reads.
fn inner_attributes(text: &str) -> String {
    let mut rest = text;
    let mut attrs = String::new();
    loop {
        rest = rest.trim_start();
        if rest.starts_with("//") {
            rest = rest.split_once('\n').map_or("", |(_, r)| r);
            continue;
        }
        if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, r)| r);
            continue;
        }
        let Some(body) = rest
            .strip_prefix("#!")
            .map(str::trim_start)
            .filter(|b| b.starts_with('['))
        else {
            return attrs;
        };
        let mut depth = 0usize;
        let close = body.char_indices().find(|&(_, c)| {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                _ => {}
            }
            depth == 0
        });
        let Some((end, _)) = close else {
            attrs.push_str(rest);
            return attrs;
        };
        attrs.push_str("#!");
        attrs.push_str(&body[..=end]);
        rest = &body[end + 1..];
    }
}

/// The attributes, joined, of the first `mod <name>;` line in `text` that `wanted` accepts by its
/// name and attributes. Only the attributes directly above the line count, with comment lines
/// between them skipped.
fn mod_declaration(text: &str, wanted: impl Fn(&str, &str) -> bool) -> Option<String> {
    mod_item(text, ';', wanted)
}

/// The attributes, joined, of the first inline `mod <name> {` line in `text`, as
/// [`mod_declaration`] reads them.
fn inline_module(text: &str, name: &str) -> Option<String> {
    mod_item(text, '{', |n, _| n == name)
}

/// The attributes of the first `mod <name>` line in `text` whose name is followed by `opener` and
/// that `wanted` accepts.
fn mod_item(text: &str, opener: char, wanted: impl Fn(&str, &str) -> bool) -> Option<String> {
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let at = start;
        start += line.len();
        let mut rest = line.trim_start();
        if let Some(after) = rest.strip_prefix("pub") {
            rest = match after.strip_prefix('(') {
                Some(scope) => scope.split_once(')').map_or("", |(_, r)| r),
                None => after,
            };
            if !rest.starts_with(char::is_whitespace) {
                continue;
            }
            rest = rest.trim_start();
        }
        let Some(rest) = rest.strip_prefix("mod") else {
            continue;
        };
        if !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let rest = rest.trim_start();
        let rest = rest.strip_prefix("r#").unwrap_or(rest);
        let end = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        let (name, tail) = rest.split_at(end);
        if name.is_empty() || !tail.trim_start().starts_with(opener) {
            continue;
        }
        let attrs = attributes_above(&text[..at]);
        if wanted(name, &attrs) {
            return Some(attrs);
        }
    }
    None
}

/// The outer attributes at the end of `before`, joined, skipping comment lines between them.
fn attributes_above(before: &str) -> String {
    let mut rest = before;
    let mut attrs = String::new();
    loop {
        rest = rest.trim_end();
        let line = rest.rfind('\n').map_or(0, |i| i + 1);
        if rest[line..].trim_start().starts_with("//") {
            rest = &rest[..line];
            continue;
        }
        if !rest.ends_with(']') {
            return attrs;
        }
        let mut depth = 0usize;
        let open = rest.char_indices().rev().find(|&(_, c)| {
            match c {
                ']' => depth += 1,
                '[' => depth -= 1,
                _ => {}
            }
            depth == 0
        });
        let Some(start) = open
            .and_then(|(i, _)| rest[..i].strip_suffix('#'))
            .map(str::len)
        else {
            return attrs;
        };
        attrs.push_str(&rest[start..]);
        rest = &rest[..start];
    }
}

/// Whether `path` at the revision `base` holds a platform gate. A path absent at `base` does
/// not; one whose version there cannot be read for any other reason does.
fn gated_at(root: &Path, base: &str, path: &str) -> bool {
    match ci_job::git(root, &["show", &format!("{base}:{path}")]) {
        Ok(Some(text)) => holds_mac_gate(&text),
        Ok(None) => !matches!(
            ci_job::git(root, &["ls-tree", "--name-only", base, "--", path]),
            Ok(Some(listed)) if listed.is_empty()
        ),
        Err(_) => true,
    }
}

/// How `--github-output` selects the `mac-crates` job (the developer's ruling on card 8ea1e833).
pub enum MacRule {
    /// A run by hand or the nightly: the job runs for every [`MAC_PACKAGES`] package the plan
    /// reaches.
    Every,
    /// A pull request or a push to main: the job runs for the [`MAC_PACKAGES`] packages the
    /// change reaches (`reached`, as [`mac_packages`] gives them), only when `why` names a changed
    /// file that holds macOS-specific code; otherwise the nightly runs them.
    Changed {
        reached: String,
        why: Option<String>,
    },
}

/// The [`MacRule::Changed`] for a change: `change` is the plan of the `changed` paths alone,
/// read in `root`'s working tree and at `base`, the revision the change is measured from.
pub fn mac_rule(
    root: &Path,
    pkgs: &Packages,
    base: Option<&str>,
    change: &Plan,
    changed: &[String],
) -> MacRule {
    MacRule::Changed {
        reached: mac_packages(pkgs, change),
        why: mac_specific_change(root, pkgs, base, changed),
    }
}

/// The [`MacRule`] of a push to main with no green run to plan from: the change `before..HEAD`
/// itself, not from a merge-base, so a force push that drops a commit is judged too. A `before`
/// that names no commit here (GitHub's all-zero id, or a commit a force push left out of the
/// fetch) runs every macOS package.
pub fn push_mac_rule(root: &Path, pkgs: &Packages, before: Option<&str>) -> Result<MacRule> {
    let resolved = match before {
        Some(rev) => commit_of(root, rev)?,
        None => None,
    };
    let Some(before) = resolved.filter(|c| !c.is_empty()) else {
        eprintln!(
            "gate-plan: mac-crates: no commit before the push to compare against; \
             it runs every macOS package"
        );
        return Ok(MacRule::Every);
    };
    let (changed, change) = plan_between(root, pkgs, &before)?;
    Ok(mac_rule(
        root,
        pkgs,
        Some(&before),
        &change,
        &hosted_mac_paths(&changed),
    ))
}

/// The paths changed from the commit `from` to HEAD itself, not from a merge-base, and their plan,
/// the root lock and manifest compared against `from`.
fn plan_between(root: &Path, pkgs: &Packages, from: &str) -> Result<(Vec<String>, Plan)> {
    let changed = ci_job::changed_files(root, &[from, "HEAD"])?;
    let delta = delta_for(root, from, pkgs, &changed);
    let plan = plan_with(pkgs, &changed, READS, &delta, None, Target::Hosted);
    Ok((changed, plan))
}

/// The commit `rev` names in `root`, or `None` when it names none there.
fn commit_of(root: &Path, rev: &str) -> Result<Option<String>> {
    let spec = format!("{rev}^{{commit}}");
    ci_job::git(root, &["rev-parse", "--verify", "--quiet", &spec])
}

/// `gate-plan --github-output`: `<job>=true|false` per mapped job, with hyphens replaced by
/// underscores, then the test matrix, archive packages, shard filter and selected test packages,
/// `frontend_selection`, `mac_crates`, `mac_packages` and `mac_in_nightly`
/// for the `mac-crates` job, then that job's hand-over scope in checkout `root`
/// ([`mac_scope::github_output`]). `mac_in_nightly` is true when `rule` leaves reached macOS
/// packages to the nightly.
/// `.github/workflows/hosted-gate.yml` selects its jobs by these lines, and nightly.yml takes
/// `mac_packages` from them.
pub fn github_output(
    root: &Path,
    pkgs: &Packages,
    p: &Plan,
    rule: &MacRule,
) -> Result<Vec<String>> {
    let mut out: Vec<String> = job_selection(p)
        .into_iter()
        .map(|(job, r)| format!("{}={}", job.replace('-', "_"), r.is_ok()))
        .collect();
    let tests = test_packages(pkgs, p);
    let selection = hosted_tests(&tests, out.iter().any(|line| line == "test=true"))?;
    out.push(format!("test_parts={}", selection.parts));
    out.push(format!("archive_packages={}", selection.archive));
    out.push(format!("test_filter={}", selection.filter));
    out.push(format!("test_packages={tests}"));
    out.push(format!(
        "frontend_selection={}",
        FrontendSelection::from(p).hosted_json()
    ));
    let (mac, specific) = match rule {
        MacRule::Every => (mac_packages(pkgs, p), true),
        MacRule::Changed { reached, why } => (reached.clone(), why.is_some()),
    };
    let reached = !mac.is_empty();
    out.push(format!("mac_crates={}", reached && specific));
    out.push(format!("mac_packages={mac}"));
    out.push(format!("mac_in_nightly={}", reached && !specific));
    out.extend(mac_scope::github_output(root, p, rule));
    Ok(out)
}

/// What only a comparison with the base can say. Each root half, `Cargo.lock` and `Cargo.toml`,
/// is the package names it reaches, or why it reaches everything.
pub struct RootDelta {
    pub lock: Result<BTreeSet<String>, String>,
    pub manifest: Result<BTreeSet<String>, String>,
    /// The front-end files whose base text called native code (`ts_imports::native_at`), or why
    /// the base cannot be read; `None` when no base was read, so the tree's text alone decides.
    pub native_at_base: Option<Result<BTreeSet<String>, String>>,
}

pub const ROOT_LOCK: &str = "Cargo.lock";
pub const ROOT_MANIFEST: &str = "Cargo.toml";

impl RootDelta {
    /// Nothing to compare against: either file changing reaches everything.
    pub fn unknown(why: &str) -> RootDelta {
        RootDelta {
            lock: Err(why.to_owned()),
            manifest: Err(why.to_owned()),
            native_at_base: None,
        }
    }

    /// Both halves against `base` (a revision), the head being the working tree. Never fails:
    /// whatever cannot be read reaches everything, and says why.
    pub fn compute(root: &Path, base: &str, pkgs: &Packages) -> RootDelta {
        let both = |file: &str| -> Result<(String, String), String> {
            let old = ci_job::git(root, &["show", &format!("{base}:{file}")])
                .map_err(|e| format!("{file}: {e:#}"))?
                .ok_or_else(|| format!("{file} is absent at the base {base}"))?;
            let new = std::fs::read_to_string(root.join(file))
                .map_err(|e| format!("{file} cannot be read in the tree: {e}"))?;
            Ok((old, new))
        };
        let lock = both(ROOT_LOCK).and_then(|(old, new)| {
            cargo_delta::lock_reaches(&old, &new)
                .map_err(|e| format!("{ROOT_LOCK} cannot be compared: {e:#}"))
        });
        let manifest = both(ROOT_MANIFEST).and_then(|(old, new)| {
            let deps = cargo_delta::manifest_changed_deps(&old, &new)?;
            let mut out = BTreeSet::new();
            for p in pkgs.0.iter().filter(|p| p.graph == Graph::Workspace) {
                let path = root.join(&p.dir).join("Cargo.toml");
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                let inherits = cargo_delta::inherited(&text)
                    .map_err(|e| format!("{}: {e:#}", path.display()))?;
                if !inherits.is_disjoint(&deps) {
                    out.insert(p.name.clone());
                }
            }
            Ok(out)
        });
        RootDelta {
            lock,
            manifest,
            native_at_base: None,
        }
    }
}

/// The plan for `changed`, repo-relative paths, with no base to compare the root lock against.
/// Pure: the tests drive it with any path set, and a version bump plans the files that read the
/// version with it.
pub fn plan(pkgs: &Packages, changed: &[String]) -> Plan {
    plan_with(
        pkgs,
        changed,
        READS,
        &RootDelta::unknown("no base to compare it against"),
        None,
        Target::Local,
    )
}

fn force(why: String, everything: &mut Option<String>) {
    everything.get_or_insert(why);
}

type Reads = [(&'static str, &'static str)];

/// The workspace package named `name`, for a name the root lock or manifest reached.
fn workspace_package(pkgs: &Packages, name: &str) -> Option<usize> {
    pkgs.0
        .iter()
        .position(|p| p.name == name && p.graph == Graph::Workspace)
}

/// `forced` selects every tier whatever changed, naming why. The hosted plan leaves out each local
/// tool's path ([`Target::Hosted`]).
pub fn plan_with(
    pkgs: &Packages,
    changed: &[String],
    reads: &Reads,
    delta: &RootDelta,
    forced: Option<String>,
    target: Target,
) -> Plan {
    let mut everything: Option<String> = forced;
    let mut roots: BTreeSet<usize> = BTreeSet::new();
    let mut direct: BTreeSet<usize> = BTreeSet::new();
    let mut hit: BTreeMap<Tier, String> = BTreeMap::new();
    let mut app = Vitest::None;
    let mut mobile = Vitest::None;
    let mut real_programs = false;
    let mut routes = Vec::new();
    let mut not_prose: Option<&str> = None;
    let mut e2e_specs: BTreeSet<String> = BTreeSet::new();
    let mut e2e_whole = false;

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
        let vitest_readers: Vec<&str> = VITEST_READS
            .iter()
            .filter(|(_, f)| f == path)
            .map(|(r, _)| *r)
            .chain(module_case_reader(path))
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
        let effects = match target {
            Target::Hosted if is_local_tool(path) => {
                said.push("a local tool: only the hosted checks that still read it".to_owned());
                hosted_local_effects(path)
            }
            _ => rule.effects,
        };
        for e in effects {
            match e {
                Prose | LocalTool => {}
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
                // The lock's walk already holds every workspace dependent, and the Tauri graphs
                // resolve from their own locks, so its packages are not widened further.
                RootLock => match &delta.lock {
                    Ok(names) => {
                        for n in names {
                            match workspace_package(pkgs, n) {
                                Some(i) => {
                                    direct.insert(i);
                                }
                                None => force(
                                    format!(
                                        "{path}: it reaches {n}, which is no workspace package"
                                    ),
                                    &mut everything,
                                ),
                            }
                        }
                        said.push(format!(
                            "{} package(s) whose resolved dependencies changed",
                            names.len()
                        ));
                    }
                    Err(why) => {
                        force(format!("{path}: {why}"), &mut everything);
                        said.push("every tier".to_owned());
                    }
                },
                // An inheriting member's dependents build it too, the Tauri crates included.
                RootManifest => match &delta.manifest {
                    Ok(names) => {
                        for n in names {
                            match workspace_package(pkgs, n) {
                                Some(i) => {
                                    roots.insert(i);
                                }
                                None => force(
                                    format!(
                                        "{path}: it reaches {n}, which is no workspace package"
                                    ),
                                    &mut everything,
                                ),
                            }
                        }
                        said.push(format!(
                            "{} package(s) inheriting a changed workspace dependency",
                            names.len()
                        ));
                    }
                    Err(why) => {
                        force(format!("{path}: {why}"), &mut everything);
                        said.push("every tier".to_owned());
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
                    e2e_whole |= *t == Tier::E2e;
                    said.push(t.name().to_owned());
                }
                E2eSpec => {
                    hit.entry(Tier::E2e)
                        .or_insert_with(|| format!("{path}: {}", rule.why));
                    if plain_spec_path(path) {
                        e2e_specs.insert(path.clone());
                        said.push("e2e this spec".to_owned());
                    } else {
                        e2e_whole = true;
                        said.push("e2e whole: the path is no plain word".to_owned());
                    }
                }
                VitestRelated(Project::App) => {
                    related(&mut app, path.clone());
                    said.push("vitest-app related".to_owned());
                }
                VitestRelated(Project::Mobile) => {
                    related(&mut mobile, path.clone());
                    said.push("vitest-mobile related".to_owned());
                }
                VitestTests(tests) => {
                    for t in *tests {
                        related(&mut app, (*t).to_owned());
                    }
                    said.push(format!("vitest-app {}", tests.join(" ")));
                }
                VitestFull(proj) => {
                    if *proj == Project::App {
                        app = Vitest::Full;
                    } else {
                        mobile = Vitest::Full;
                    }
                    said.push(format!("vitest-{} whole", proj.dir()));
                }
                VitestRealPrograms => {
                    real_programs = true;
                    said.push(format!("vitest-app {REAL_PROGRAMS_PROJECT}"));
                }
                RealAppIfNative => {
                    let why = if pkgs.2.contains(path) {
                        Some(format!(
                            "{path}: it reaches native code (Tauri, the bridge, a window, drag and \
                             drop or the clipboard), or a real-app spec imports it"
                        ))
                    } else {
                        match &delta.native_at_base {
                            Some(Ok(base)) if base.contains(path) => Some(format!(
                                "{path}: its text at the base reached native code (Tauri, \
                                     the clipboard, drag and drop)"
                            )),
                            Some(Err(e)) => Some(format!(
                                "{path}: the base cannot be read for native calls: {e}"
                            )),
                            _ => None,
                        }
                    };
                    match why {
                        Some(w) => {
                            hit.entry(Tier::RealApp).or_insert(w);
                            said.push("real-app".to_owned());
                        }
                        None => said.push("no real-app: no native call".to_owned()),
                    }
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
        // A Tauri suite runs this file through its vitest contract project.
        for dir in pkgs.1.get(path).into_iter().flatten() {
            match pkgs.at(dir) {
                Some(i) => {
                    roots.insert(i);
                    said.push(format!("run by {}'s contract specs", pkgs.0[i].name));
                }
                None => force(
                    format!("{path}: a contract spec names {dir}, which holds no package"),
                    &mut everything,
                ),
            }
        }
        if !vitest_readers.is_empty() {
            for r in &vitest_readers {
                related(&mut app, (*r).to_owned());
            }
            said.push(format!("read by {}", vitest_readers.join(" ")));
        }
        let prose = is_prose(rule) && readers.is_empty() && vitest_readers.is_empty();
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

    // Repository-wide guards: lint's case and pin checks and the phone suite's team-id search
    // both read every tracked file, so any non-prose change owes them.
    if let Some(p) = not_prose {
        let why = format!("{p}: not prose, and these guards read every tracked file");
        hit.entry(Tier::Lint).or_insert_with(|| why.clone());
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

    let mut touched: BTreeSet<usize> = roots.union(&direct).copied().collect();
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
        touched = reached.clone();
    }
    // The whole app suite holds its real-programs run.
    let real_programs = real_programs || app == Vitest::Full;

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
        // It would repeat the suite `tests` already runs over everything.
        if everything.is_some() && t == Tier::GateTests {
            decisions.push((
                t,
                Err("every tier runs, and tests runs this suite with the rest".to_owned()),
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
                Tier::FeatureChecks => has(FE_API).then(|| format!("reaches {FE_API}")),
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
                    Vitest::None => {
                        real_programs.then(|| format!("the {REAL_PROGRAMS_PROJECT} run alone"))
                    }
                    Vitest::Full => Some("the whole app suite".to_owned()),
                    Vitest::Related(s) => {
                        Some(format!("the tests importing {} changed file(s)", s.len()))
                    }
                },
                Tier::VitestMobile => hit.get(&t).cloned().or_else(|| {
                    (mobile != Vitest::None).then(|| "the phone scripts' suite".to_owned())
                }),
                Tier::TreeLeaks => None,
                _ => hit.get(&t).cloned(),
            }
        };
        decisions.push((t, run.ok_or_else(|| t.selected_by().to_owned())));
    }
    let ran: Vec<&str> = decisions
        .iter()
        .filter(|(t, r)| SUITES.contains(t) && r.is_ok())
        .map(|(t, _)| t.name())
        .collect();
    if !ran.is_empty() {
        for (t, r) in &mut decisions {
            if *t == Tier::TreeLeaks {
                *r = Ok(format!("after {}", ran.join(", ")));
            }
        }
    }
    let e2e_runs = decisions.iter().any(|(t, r)| *t == Tier::E2e && r.is_ok());
    let e2e_touched = e2e_runs && (everything.is_some() || e2e_whole || !e2e_specs.is_empty());
    // A path every spec shares, the devserver, or an unplaceable path can break any spec.
    let e2e = if !e2e_runs {
        E2eSpecs::None
    } else if everything.is_some() || e2e_whole || has(FE_API) || e2e_specs.is_empty() {
        E2eSpecs::Full
    } else {
        e2e_specs.insert(E2E_LEDGER_SPEC.to_owned());
        E2eSpecs::Specs(e2e_specs)
    };
    Plan {
        everything,
        reached,
        touched,
        decisions,
        app,
        mobile,
        real_programs,
        e2e,
        e2e_touched,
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

/// The nextest filterset selecting exactly `names`, one `package()` per crate, or `None` for no
/// name. The `=` matcher, because the bare form is a glob and nextest's reference says a built
/// expression always names its matcher. A filterset is intersected with the profile's
/// `default-filter`, so the foundation stays out unless a caller passes
/// `--ignore-default-filter`.
pub fn package_filterset<S: AsRef<str>>(names: &[S]) -> Option<String> {
    let parts: Vec<String> = names
        .iter()
        .map(|n| format!("package(={})", n.as_ref()))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" | "))
}

/// The nextest test group a gate round leaves out: the root workspace's `timing` group, the board
/// cost and speed tests, the `hylla` program's three measures and the other scale measures
/// (`.config/nextest.toml` names each with its reason). `cargo xtask ci-job timing` and
/// `cargo xtask ci-job nightly` run it by name. The `deadline` group, the tests of behaviour with
/// a time limit, stays in every round.
pub const OFF_GATE_GROUP: &str = "timing";

/// The filterset a gate round's nextest runs take: the packages `names` holds, or every package
/// when it is empty, less [`OFF_GATE_GROUP`]. nextest intersects it with the profile's
/// `default-filter`, so the foundation stays out as well.
pub fn gate_filterset<S: AsRef<str>>(names: &[S]) -> String {
    let off = format!("not group(={OFF_GATE_GROUP})");
    match package_filterset(names) {
        Some(packages) => format!("({packages}) & {off}"),
        None => off,
    }
}

/// The real-app tier's filterset over the Tauri crate's ignored tests. Each real-app suite is a
/// module of the crate's one test program `it`, so a test is named `<suite>::<test>`. It runs every
/// real-app suite but three standalone board diagnostics, whose cases the six-spec board loop already runs,
/// and one declared skip: `real_app_quit_at_once_keeps_a_burst_of_stored_writes` measures WebKit's
/// own localStorage flush, which drafts no longer rely on; turn back on and fix once the feature
/// is built; card quitflush-webkit-localstorage-flush-2026-11-09. The tier runs ignored tests on
/// purpose, so an `#[ignore]` alone would not keep a test out. `cargo xtask ci-job real-app`
/// runs it whole, whatever changed.
pub const REAL_APP_FILTER: &str = "package(=hylla-app) & binary(=it) & test(/^real_app_(files|card_text|terminals|type_look|terminal_drop|terminal_paste|card_drop|card_drop_entropy|board_control|board_search_setup|settings_request|update_keeps_shells|every_quit_asks|exit_failure_visual|private_webkit_call|parked_frames|saved_board_refresh)::/) | package(=hylla-app) & binary(=it) & test(/^real_app_board_specs::/) & not test(=real_app_board_specs::real_app_board_column_readiness_passes_against_the_real_desktop) & not test(=real_app_board_specs::real_app_links_pass_against_the_real_desktop) & not test(=real_app_board_specs::real_app_links_show_more_passes_against_the_real_desktop) & not test(=real_app_board_specs::real_app_quit_at_once_keeps_a_burst_of_stored_writes)";

/// How many nextest partitions a whole-workspace test run is split into: the gate recipe's
/// `GATE_PARTITIONS`, the runs `ci-job changed` makes of its test job one after another, and
/// the runs of the hosted `mac-crates` job's test step (its `PARTITIONS`, in hosted-gate.yml and
/// nightly.yml).
/// nextest's run ceiling (`global-timeout`, 20 m) is per run, and two keep each run far inside
/// it. Each partition lists every test binary again, so each one more costs time.
pub const TEST_PARTITIONS: u32 = 2;

/// The test partitions' selection. They build `--workspace --all-features`, the seed's and the
/// discovery step's own configuration, so only what the change touched compiles; the filterset
/// runs only the reached packages. A narrowed run can reach a package with no tests of its own;
/// that is the truth about the package, so nextest says so and passes. No reached package is no
/// arguments at all, never an empty filter: the tests tier is skipped then. Every selection leaves
/// out [`OFF_GATE_GROUP`] ([`gate_filterset`]).
fn test_scope(p: &Plan, ws: &[&Package]) -> Vec<String> {
    let whole = |filter: String| vec!["--workspace".to_owned(), "-E".to_owned(), filter];
    if p.everything.is_some() {
        return whole(gate_filterset::<&str>(&[]));
    }
    let names: Vec<&str> = ws
        .iter()
        .map(|x| x.name.as_str())
        .filter(|n| *n != FOUNDATION)
        .collect();
    if names.is_empty() {
        return Vec::new();
    }
    let mut args = whole(gate_filterset(&names));
    args.push("--no-tests=warn".to_owned());
    args
}

type Decisions = [(Tier, Result<String, String>)];

/// These checks need the embedded origin rather than a served frontend.
pub const REAL_APP_EMBEDDED: &[(&str, &str)] = &[(
    "real_app_files_local_pdf_draws_in_the_embedded_desktop",
    "checks embedded origin, CSP and asset protocol; the shared frontend uses HTTP",
)];

/// vitest's arguments for the tests that import `files` (repo-relative) under checkout `root`, as
/// the gate recipe and `ci-job changed` both run them. `related` matches a test's module ids, which
/// are absolute paths. A changed file no test imports selects no test, which is a pass with nothing
/// to run.
pub fn vitest_related_args(root: &Path, files: &BTreeSet<String>) -> Vec<String> {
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

/// The plan as bash assignments for the gate recipe to `eval`, with `decisions` (the local ones,
/// [`local_decisions`]) deciding each tier. `GATE_NEXTEST_PROFILE` is `root`'s nextest profile
/// ([`crate::gate_checkout::nextest_profile`]). `GATE_TREE` is the clean tree the run starts on, empty
/// when the checkout has changes, for the stamp a passing run records. `GATE_PLAN_DONE=1` is the
/// last line, so a truncated plan is told apart from a complete one.
/// `GATE_REALAPP_EMBEDDED` names checks the shared HTTP origin cannot prove.
pub fn shell(
    root: &Path,
    pkgs: &Packages,
    p: &Plan,
    decisions: &Decisions,
    tree: &Result<String, String>,
) -> Vec<String> {
    let mut out = vec![format!(
        "GATE_TREE={}",
        sh_quote(tree.as_deref().unwrap_or(""))
    )];
    out.push(format!(
        "GATE_REALAPP_EMBEDDED={}",
        sh_quote(&serde_json::to_string(REAL_APP_EMBEDDED).expect("static test requirements"))
    ));
    for (t, r) in decisions {
        let var = t.name().replace('-', "_");
        let (on, why) = match r {
            Ok(w) => (1, w),
            Err(w) => (0, w),
        };
        out.push(format!("GATE_RUN_{var}={on}"));
        out.push(format!("GATE_WHY_{var}={}", sh_quote(why)));
    }
    let mut ws = p.workspace(pkgs);
    ws.sort_by(|a, b| a.name.cmp(&b.name));
    out.push(sh_array("GATE_TEST_SCOPE", &test_scope(p, &ws)));
    // The recipe's nextest runs take the whole machine only in the gate's marked checkout; any
    // other keeps each config's capped `default`. Threads change no verdict, so the
    // stamp's scope leaves this out.
    let profile: Vec<String> = crate::gate_checkout::nextest_profile(root)
        .iter()
        .map(|a| (*a).to_owned())
        .collect();
    out.push(sh_array("GATE_NEXTEST_PROFILE", &profile));
    // rustdoc builds every doctest afresh on each run, so a workspace doctest run would compile
    // every crate's doctests for one change; the reached libraries alone stay `-p`.
    let docs: Vec<String> = if p.everything.is_some() {
        vec!["--workspace".to_owned()]
    } else {
        ws.iter()
            .filter(|x| x.lib)
            .flat_map(|x| ["-p".to_owned(), x.name.clone()])
            .collect()
    };
    out.push(sh_array("GATE_DOC_SCOPE", &docs));
    out.push(format!(
        "GATE_PARTITIONS={}",
        if p.everything.is_some() {
            TEST_PARTITIONS
        } else {
            1
        }
    ));
    let vitest = |v: &Vitest| -> Vec<String> {
        match v {
            Vitest::None => Vec::new(),
            Vitest::Full => ["run", "--allowOnly=false"].map(str::to_owned).to_vec(),
            Vitest::Related(files) => vitest_related_args(root, files),
        }
    };
    out.push(sh_array("GATE_VITEST_APP", &vitest(&p.app)));
    out.push(sh_array("GATE_VITEST_MOBILE", &vitest(&p.mobile)));
    let real_programs = if p.real_programs {
        vitest_real_programs_args()
    } else {
        Vec::new()
    };
    out.push(sh_array("GATE_VITEST_REAL_PROGRAMS", &real_programs));
    // Bare words, so the line reads as the paths it names; only a plain path is ever narrowed.
    let specs: Vec<&str> = match &p.e2e {
        E2eSpecs::Specs(s) => s.iter().map(String::as_str).collect(),
        E2eSpecs::None | E2eSpecs::Full => Vec::new(),
    };
    if let Some(bad) = specs.iter().find(|s| !plain_spec_path(s)) {
        panic!("gate-plan: narrowed e2e spec {bad:?} is not a plain path; the map must refuse it");
    }
    out.push(format!("GATE_E2E_SPECS=({})", specs.join(" ")));
    out.push("GATE_PLAN_DONE=1".to_owned());
    out
}

/// The human report, for stderr and for a lane reading what it owes: each tier as `decisions`
/// decides it, then what `ci-job changed` runs with this change, then what `ci.yml` runs.
pub fn report(
    pkgs: &Packages,
    p: &Plan,
    base: &str,
    changed: usize,
    decisions: &Decisions,
) -> Vec<String> {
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
    for (t, r) in decisions {
        match r {
            Ok(w) => out.push(format!("  RUN   {:<16} {w}", t.name())),
            Err(w) => out.push(format!("  SKIP  {:<16} {w}", t.name())),
        }
    }
    out.push("gate-plan: ci-job changed:".to_owned());
    for (job, r) in job_selection(p) {
        match r {
            Ok(w) => out.push(format!("  RUN   {job:<16} {w}")),
            Err(w) => out.push(format!("  SKIP  {job:<16} {w}")),
        }
    }
    for (job, when) in NOT_MAPPED {
        out.push(format!("  ALSO  {job:<16} {when}"));
    }
    out.push(format!("  test packages: {}", test_packages(pkgs, p)));
    out.push("gate-plan: ci.yml, every pull request, holds no merge:".to_owned());
    for (job, mirrors, what) in GITHUB_JOBS {
        out.push(format!("  ALSO  {job:<16} mirrors {mirrors}: {what}"));
    }
    out
}

/// Every tracked path that differs from `base`: committed, staged and unstaged. An untracked
/// file is never pushed, so it never widens the plan; [`untracked_paths`] names it instead.
/// Every gate runs on a committed tree, where a lane's new files are tracked.
pub fn changed_paths(root: &Path, base: &str) -> Result<Vec<String>> {
    let set: BTreeSet<String> = ci_job::changed_files(root, &[base])?.into_iter().collect();
    Ok(set.into_iter().collect())
}

/// Every untracked file git does not ignore: not pushed, so not gated.
pub fn untracked_paths(root: &Path) -> Result<Vec<String>> {
    let untracked = ci_job::git(root, &["ls-files", "--others", "--exclude-standard"])?
        .context("`git ls-files --others --exclude-standard` failed")?;
    Ok(untracked
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect())
}

/// The warning for one untracked file.
fn untracked_warning(path: &str) -> String {
    format!("gate-plan: untracked: {path}: not pushed, not gated; commit it to gate it")
}

const USAGE: &str = "usage: cargo xtask gate-plan [--base <rev>] [--path <p>...] \
     [--shell [--heavy <tier,...|all>] [--no-stamps] \
     | --github-output [--event <github event>] [--carry <pull request head> | --since-green [--merged]]] \
     | --backend [--path <p>...] \
     | --record --tree <tree id or ''> --gate <GATE_NAME> --tiers <tier,...> --scope <JSON> --head <commit> \
     --flakes <the run's flake dir>";

/// The plan for the change set since `base`'s merge-base with HEAD (the working tree included),
/// the root lock and manifest compared against that merge-base. `None` when there is no base:
/// every tier runs. Returns the report's label, the changed paths, and the plan.
pub fn plan_since(
    root: &Path,
    pkgs: &Packages,
    base: Option<&str>,
    target: Target,
) -> Result<(String, Vec<String>, Plan)> {
    let Some(rev) = base else {
        let p = plan_with(
            pkgs,
            &[],
            READS,
            &RootDelta::unknown("no base"),
            Some("no upstream and no origin/main to compare against".to_owned()),
            target,
        );
        return Ok(("nothing: no base".to_owned(), Vec::new(), p));
    };
    let mb = ci_job::git(root, &["merge-base", "HEAD", rev])?
        .with_context(|| format!("gate-plan: no merge-base between HEAD and {rev}"))?;
    let changed = changed_paths(root, &mb)?;
    let delta = delta_for(root, &mb, pkgs, &changed);
    let p = plan_with(pkgs, &changed, READS, &delta, None, target);
    Ok((format!("{rev} (merge-base {})", short(&mb)), changed, p))
}

/// The root delta, computed only when the root lock or manifest is among `changed`; and the base's
/// native front-end files, read only when a front-end code file is.
pub(crate) fn delta_for(root: &Path, base: &str, pkgs: &Packages, changed: &[String]) -> RootDelta {
    let mut d = if changed.iter().any(|c| c == ROOT_LOCK || c == ROOT_MANIFEST) {
        RootDelta::compute(root, base, pkgs)
    } else {
        RootDelta::unknown("not changed")
    };
    if changed.iter().any(|c| ts_imports::scanned_for_signs(c)) {
        d.native_at_base = Some(ts_imports::native_at(root, base));
    }
    d
}

/// `cargo xtask gate-plan`. `--path` asks the map about named paths instead of the change set:
/// for reading the map, never for gating, which is why the recipe never passes it; with `--base`
/// as well, the root lock and manifest are compared against that revision. `--shell` prints the
/// recipe's assignments, `--heavy` running heavy tiers locally on demand. `--github-output`
/// prints the job selection as `key=value` lines; `--event` other than `pull_request` selects
/// every job. `--carry`, with `--event pull_request` only, leaves out what an earlier run of the
/// same pull request passed and the change since does not reach (`carry`), and adds the `carried`
/// line. `--since-green`, with `--event push` and `--base` naming main's commit before the push,
/// plans the change from the head of the newest green push run of main to HEAD, as a pull request
/// is planned, and adds the `push_base` line, `<head>:<run>`, empty when every job runs
/// (`push_base`); a base run that did not start today also selects the day-bound jobs
/// (`push_base::day_bound`); `--merged` with it also skips each macOS job the merged pull
/// request's run passed on the same files (`merged`). `mac-crates` follows [`MacRule`]:
/// `pull_request` judges the change from its merge-base, a push planned from a green run judges
/// the change since its head, and any other
/// `push` with `--base` naming main's commit before the push judges `<base>..HEAD` itself
/// ([`push_mac_rule`]); every other event, or a push whose base does not resolve, runs every
/// macOS package.
/// `--backend` prints `shared` or `lane`, a tab, and why, for the named paths: `shared` when no
/// byte any binary is built from differs, so a base's prebuilt binaries could serve them.
/// `--shell` skips a tier a passing gate ran on this exact tree unless `--no-stamps`; `--record`
/// is how the recipe records such a pass (`gate_stamp`).
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let mut base_arg: Option<String> = None;
    let mut paths: Vec<String> = Vec::new();
    let mut shell_out = false;
    let mut github = false;
    let mut event: Option<String> = None;
    let mut heavy: BTreeSet<Tier> = BTreeSet::new();
    let mut backend = false;
    let mut no_stamps = false;
    let mut record = false;
    let mut tree: Option<String> = None;
    let mut gate: Option<String> = None;
    let mut tiers: Option<String> = None;
    let mut recorded_scope: Option<String> = None;
    let mut recorded_head: Option<String> = None;
    let mut flakes_run: Option<PathBuf> = None;
    let mut carry_head: Option<String> = None;
    let mut since_green = false;
    let mut merged_skip_on = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--flakes" => {
                flakes_run = Some(
                    it.next()
                        .filter(|d| !d.is_empty())
                        .context("gate-plan: --flakes needs the run's flake dir")?
                        .into(),
                )
            }
            "--head" => {
                recorded_head = Some(
                    it.next()
                        .context("gate-plan: --head needs a commit")?
                        .clone(),
                )
            }
            "--scope" => {
                recorded_scope = Some(it.next().context("gate-plan: --scope needs JSON")?.clone())
            }
            "--no-stamps" => no_stamps = true,
            "--record" => record = true,
            // Empty is meaningful for these three: a dirty start, or a gate that ran no tier.
            "--tree" => {
                tree = Some(
                    it.next()
                        .context("gate-plan: --tree needs a value")?
                        .clone(),
                )
            }
            "--gate" => {
                gate = Some(
                    it.next()
                        .context("gate-plan: --gate needs a value")?
                        .clone(),
                )
            }
            "--tiers" => {
                tiers = Some(
                    it.next()
                        .context("gate-plan: --tiers needs a value")?
                        .clone(),
                )
            }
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
            "--heavy" => heavy.extend(parse_heavy(
                it.next().context("gate-plan: --heavy needs tier names")?,
            )?),
            "--github-output" => github = true,
            "--event" => {
                event = Some(
                    it.next()
                        .filter(|e| !e.is_empty())
                        .context("gate-plan: --event needs the GitHub event name")?
                        .clone(),
                )
            }
            "--carry" => {
                carry_head = Some(
                    it.next()
                        .filter(|h| !h.is_empty())
                        .context("gate-plan: --carry needs the pull request's head commit")?
                        .clone(),
                )
            }
            "--since-green" => since_green = true,
            "--merged" => merged_skip_on = true,
            "--backend" => backend = true,
            other => bail!("gate-plan: unexpected argument '{other}'\n{USAGE}"),
        }
    }
    if record {
        let (Some(tree), Some(gate), Some(tiers)) = (tree, gate, tiers) else {
            bail!("gate-plan: --record needs --tree, --gate and --tiers\n{USAGE}");
        };
        if shell_out || github || backend || base_arg.is_some() || !paths.is_empty() {
            bail!("gate-plan: --record takes only --tree, --gate and --tiers\n{USAGE}");
        }
        let scope: serde_json::Value =
            serde_json::from_str(&recorded_scope.context("gate-plan: --record needs --scope")?)?;
        if !scope.is_object() || scope["merge_base"].as_str().is_none() {
            bail!("gate-plan: invalid scope");
        }
        let expected_head = recorded_head.context("gate-plan: --record needs --head")?;
        if ci_job::git(root, &["rev-parse", "HEAD"])?.as_deref() != Some(expected_head.as_str()) {
            bail!("gate-plan: HEAD moved during the gate run");
        }
        // The recipe always names its ledger dir, so a record never omits a flake it re-ran.
        let run = flakes_run.context("gate-plan: --record needs --flakes")?;
        let flakes: Vec<String> = gate_flakes::read_ledger(&run)?
            .iter()
            .map(gate_flakes::Flake::record)
            .collect();
        gate_stamp::record_scoped(root, &tree, &gate, &[tiers], &scope, &flakes)?;
        return Ok(());
    }
    if tree.is_some()
        || gate.is_some()
        || tiers.is_some()
        || recorded_scope.is_some()
        || recorded_head.is_some()
        || flakes_run.is_some()
    {
        bail!("gate-plan: --tree, --gate and --tiers go with --record\n{USAGE}");
    }
    if no_stamps && !shell_out {
        bail!("gate-plan: --no-stamps shapes the local gate's --shell plan\n{USAGE}");
    }
    if shell_out && github {
        bail!("gate-plan: --shell and --github-output are two outputs; pass one\n{USAGE}");
    }
    if !heavy.is_empty() && !shell_out {
        bail!("gate-plan: --heavy shapes the local gate's --shell plan\n{USAGE}");
    }
    if event.is_some() && !github {
        bail!("gate-plan: --event selects jobs, with --github-output\n{USAGE}");
    }
    if carry_head.is_some()
        && (!github || event.as_deref() != Some("pull_request") || !paths.is_empty())
    {
        bail!(
            "gate-plan: --carry reads a pull request's earlier runs, with --github-output \
             --event pull_request and no --path\n{USAGE}"
        );
    }
    if since_green
        && (!github || event.as_deref() != Some("push") || base_arg.is_none() || !paths.is_empty())
    {
        bail!(
            "gate-plan: --since-green plans a push to main from its newest green run, with \
             --github-output --event push --base <before> and no --path\n{USAGE}"
        );
    }
    if merged_skip_on && !since_green {
        bail!(
            "gate-plan: --merged skips the macOS jobs the merged pull request's run passed, on a \
             push planned with --since-green\n{USAGE}"
        );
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
    let producer = if shell_out && paths.is_empty() && gate_stamp::clean_tree(root)?.is_ok() {
        Some(gate_stamp::recipe_producer(root)?)
    } else {
        None
    };
    let pkgs = Packages::load(root)?;
    let resolved_base = match base_arg.as_deref() {
        // A push is judged on main's commit before it, which may not resolve (an all-zero id, or
        // a commit a force push dropped); `push_mac_rule` then runs every macOS package.
        Some(rev) if event.as_deref() == Some("push") => commit_of(root, rev)?.unwrap_or_default(),
        Some(rev) => {
            ci_job::git(root, &["merge-base", "HEAD", rev])?.context("gate-plan: no merge-base")?
        }
        None => ci_job::local_base(root)?
            .map(|(_, mb)| mb)
            .unwrap_or_default(),
    };
    let green = if since_green {
        match green_push(root, &pkgs, &resolved_base) {
            Ok(g) => Some(g),
            Err(why) => {
                eprintln!("gate-plan: push: every job runs: {why}");
                None
            }
        }
    } else {
        None
    };
    let push_base_line = since_green.then(|| match &green {
        Some(g) => format!("push_base={}:{}", g.head, g.run),
        None => "push_base=".to_owned(),
    });
    let green_head = green.as_ref().map(|g| g.head.clone());
    let green_changed = green.as_ref().map(|g| g.changed.clone());
    let target = if github {
        Target::Hosted
    } else {
        Target::Local
    };
    let day_bound = green.as_ref().and_then(|g| g.day_bound.clone());
    let (label, changed, p) = match (&event, base_arg.as_deref()) {
        (Some(e), _) if e != "pull_request" => {
            (format!("event {e}"), Vec::new(), every_job_plan(&pkgs, e))
        }
        _ if !paths.is_empty() => {
            let delta = match base_arg.as_deref() {
                Some(rev) => delta_for(root, rev, &pkgs, &paths),
                None => RootDelta::unknown("no --base to compare it against"),
            };
            let p = plan_with(&pkgs, &paths, READS, &delta, None, target);
            ("the paths named by --path".to_owned(), paths.clone(), p)
        }
        (Some(_), None) => bail!("gate-plan: a pull_request event needs --base <base sha>"),
        (_, Some(_)) => plan_since(root, &pkgs, Some(&resolved_base), target)?,
        (None, None) => {
            let base = (!resolved_base.is_empty()).then_some(("resolved base", &resolved_base));
            let (label, changed, p) = plan_since(
                root,
                &pkgs,
                base.as_ref().map(|(_, mb)| mb.as_str()),
                target,
            )?;
            let label = match &base {
                Some((name, _)) => format!("{name}, {label}"),
                None => label,
            };
            (label, changed, p)
        }
    };
    // A push planned from a green run of main is judged like a pull request: on its change alone.
    let (label, changed, p) = match green {
        Some(g) => (
            format!(
                "{}, the head of push run {} (the newest green run of main)",
                short(&g.head),
                g.run
            ),
            g.changed,
            g.plan,
        ),
        None => (label, changed, p),
    };
    let n = changed.len();
    if paths.is_empty() && event.is_none() {
        for path in untracked_paths(root)? {
            eprintln!("{}", untracked_warning(&path));
        }
    }
    let mut scope = stamp_scope(&pkgs, &p, &resolved_base);
    if let Some(producer) = producer {
        scope["recipe_producer"] = producer;
    }
    // Only the shell plan executes shared binaries from the base tip, not its merge-base.
    let backend_commit = if shell_out {
        let backend_ref = base_arg.as_deref().unwrap_or("origin/main");
        let commit = ci_job::git(root, &["rev-parse", "--verify", backend_ref])?
            .context("gate-plan: backend ref has no commit")?;
        scope["backend_base"] = serde_json::json!(commit);
        Some(commit)
    } else {
        None
    };
    let (tree, mut stamp, _) = local_plan(root, &p, &heavy, shell_out, no_stamps)?;
    match_scope(&mut stamp, &scope);
    let local = local_decisions(&p, &heavy, stamp.as_ref());
    for line in report(&pkgs, &p, &label, n, &local) {
        eprintln!("{line}");
    }
    if shell_out {
        match (&tree, &stamp) {
            (Ok(t), Some(s)) => eprintln!(
                "gate-plan: tree {} is stamped by {} passing run(s){}",
                short(t),
                s.passes.len(),
                if no_stamps {
                    "; --no-stamps runs it all"
                } else {
                    ""
                }
            ),
            (Ok(t), None) => eprintln!("gate-plan: tree {} carries no stamp", short(t)),
            (Err(why), _) => eprintln!("gate-plan: no stamp applies: {why}"),
        }
        println!(
            "GATE_HEAD={}",
            sh_quote(&ci_job::git(root, &["rev-parse", "HEAD"])?.context("gate-plan: no HEAD")?)
        );
        println!(
            "GATE_BACKEND_COMMIT={}",
            sh_quote(
                backend_commit
                    .as_deref()
                    .context("gate-plan: no shell backend commit")?
            )
        );
        let hosted = job_selection(&p);
        let selected_jobs: Vec<_> = ci_job::per_push_jobs()
            .into_iter()
            .filter(|job| {
                !hosted
                    .iter()
                    .any(|(name, decision)| *name == job.name && decision.is_err())
            })
            .map(|job| job.name)
            .collect();
        println!(
            "GATE_SELECTED_JOBS={}",
            sh_quote(&serde_json::to_string(&selected_jobs)?)
        );
        println!(
            "GATE_STAMP_SCOPE={}",
            sh_quote(&serde_json::to_string(&scope)?)
        );
        for line in shell(root, &pkgs, &p, &local, &tree) {
            println!("{line}");
        }
    }
    if github {
        let rule = match event.as_deref() {
            Some("pull_request") => {
                let base = (!resolved_base.is_empty()).then_some(resolved_base.as_str());
                mac_rule(root, &pkgs, base, &p, &hosted_mac_paths(&changed))
            }
            Some("push") => match &green_head {
                Some(head) => mac_rule(root, &pkgs, Some(head), &p, &hosted_mac_paths(&changed)),
                None => push_mac_rule(root, &pkgs, base_arg.as_deref())?,
            },
            _ => MacRule::Every,
        };
        if let MacRule::Changed { reached, why } = &rule {
            match why {
                _ if reached.is_empty() => {
                    eprintln!("gate-plan: mac-crates: the change reaches no macOS package")
                }
                Some(path) => eprintln!("gate-plan: mac-crates: {path} holds macOS-specific code"),
                None => eprintln!(
                    "gate-plan: mac-crates: no changed file holds macOS-specific code; \
                     it runs in the nightly"
                ),
            }
        }
        for path in changed.iter().filter(|p| is_local_tool(p)) {
            eprintln!(
                "gate-plan: {path}: a local tool; it keeps only the hosted checks that still read it"
            );
        }
        let mut lines = github_output(root, &pkgs, &p, &rule)?;
        if let Some(head) = carry_head {
            lines = carried(root, &pkgs, head, &lines);
        }
        if let Some(why) = &day_bound {
            let jobs: Vec<&str> = push_base::day_bound().collect();
            eprintln!("gate-plan: push: {} run: {why}", jobs.join(" and "));
            lines = push_base::select_day_bound(lines);
        }
        if merged_skip_on {
            let green = green_head
                .as_deref()
                .zip(green_changed.as_deref())
                .map(|(head, changed)| merged::Green { head, changed });
            lines = merged_skip(root, &pkgs, green, &lines);
        }
        lines.extend(push_base_line);
        for line in lines {
            println!("{line}");
        }
    }
    Ok(())
}

/// The main plan's `lines` less what an earlier run of this pull request passed (`carry`). The
/// repository and the head branch come from the job's `GITHUB_REPOSITORY` and `GITHUB_HEAD_REF`;
/// with either missing, nothing is carried.
fn carried(root: &Path, pkgs: &Packages, head: String, lines: &[String]) -> Vec<String> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let (Some(repo), Some(branch)) = (env("GITHUB_REPOSITORY"), env("GITHUB_HEAD_REF")) else {
        eprintln!(
            "gate-plan: carry: nothing carried: GITHUB_REPOSITORY or GITHUB_HEAD_REF is unset"
        );
        return lines
            .iter()
            .cloned()
            .chain(["carried=".to_owned()])
            .collect();
    };
    let edges = carry::GitHub {
        root,
        pkgs,
        repo,
        branch,
        head,
    };
    let outcome = carry::carry(&edges, lines);
    for note in &outcome.notes {
        eprintln!("gate-plan: {note}");
    }
    eprintln!("gate-plan: carry: {} job(s) carried", outcome.carried.len());
    outcome.lines
}

/// The push's `lines` less each macOS job the merged pull request's run passed on the same files
/// (`merged`). `green` is the push's green base and the paths changed since it. The repository
/// comes from the job's `GITHUB_REPOSITORY`; with it missing, every macOS job runs as the plan says.
fn merged_skip(
    root: &Path,
    pkgs: &Packages,
    green: Option<merged::Green<'_>>,
    lines: &[String],
) -> Vec<String> {
    let Some(repo) = std::env::var("GITHUB_REPOSITORY")
        .ok()
        .filter(|v| !v.is_empty())
    else {
        eprintln!(
            "gate-plan: merged: every macOS job as the plan says: GITHUB_REPOSITORY is unset"
        );
        return lines
            .iter()
            .cloned()
            .chain(["carried=".to_owned()])
            .collect();
    };
    let edges = merged::GitHub { root, pkgs, repo };
    let outcome = merged::skip(&edges, green, lines);
    for note in &outcome.notes {
        eprintln!("gate-plan: {note}");
    }
    eprintln!(
        "gate-plan: merged: {} macOS job(s) skipped",
        outcome.carried.len()
    );
    outcome.lines
}

/// A push to main planned from the newest green push run of main: its head and run, the paths
/// changed since that head, the plan of them, and why the day-bound jobs run whatever that plan
/// selects (`push_base::day_bound`), when they do.
struct GreenPush {
    head: String,
    run: u64,
    changed: Vec<String>,
    plan: Plan,
    day_bound: Option<String>,
}

/// `--since-green`: the push's plan from the newest green push run of main ([`push_base`]), or why
/// every job runs. `before` is main's commit before the push, empty when it names none here. The
/// repository comes from the job's `GITHUB_REPOSITORY`.
fn green_push(root: &Path, pkgs: &Packages, before: &str) -> Result<GreenPush, String> {
    let repo = std::env::var("GITHUB_REPOSITORY")
        .ok()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "GITHUB_REPOSITORY is unset".to_owned())?;
    let edges = push_base::GitHub { root, repo };
    match push_base::base(&edges, (!before.is_empty()).then_some(before)) {
        push_base::Base::Every(why) => Err(why),
        push_base::Base::Green {
            head,
            run,
            day_bound,
        } => {
            let (changed, plan) = plan_between(root, pkgs, &head).map_err(|e| {
                format!(
                    "the change since {} cannot be measured: {e:#}",
                    short(&head)
                )
            })?;
            eprintln!(
                "gate-plan: push: planned from {}, the head of push run {run}, the newest green run of main",
                short(&head)
            );
            Ok(GreenPush {
                head,
                run,
                changed,
                plan,
                day_bound,
            })
        }
    }
}

/// The plan of an event that runs every job: a run by hand, the nightly, a push to main that has
/// no green run of main to plan from.
fn every_job_plan(pkgs: &Packages, event: &str) -> Plan {
    plan_with(
        pkgs,
        &[],
        READS,
        &RootDelta::unknown("not compared"),
        Some(format!("event {event} runs every job")),
        Target::Hosted,
    )
}

fn match_scope(stamp: &mut Option<gate_stamp::Stamp>, scope: &serde_json::Value) {
    if let Some(s) = stamp {
        s.passes.retain(|pass| pass.scope == *scope);
    }
}

/// Uses the recipe's own argument builder so scope and execution cannot disagree.
pub(crate) fn stamp_scope(pkgs: &Packages, p: &Plan, merge_base: &str) -> serde_json::Value {
    stamp_scope_with(pkgs, p, merge_base, &|key| std::env::var(key).ok())
}

/// [`stamp_scope`] reading each environment variable through `var`.
pub(crate) fn stamp_scope_with(
    pkgs: &Packages,
    p: &Plan,
    merge_base: &str,
    var: &dyn Fn(&str) -> Option<String>,
) -> serde_json::Value {
    let args: Vec<String> = shell(Path::new("/"), pkgs, p, &[], &Err(String::new()))
        .into_iter()
        .filter(|line| {
            line.starts_with("GATE_TEST_SCOPE=")
                || line.starts_with("GATE_DOC_SCOPE=")
                || line.starts_with("GATE_VITEST_")
                || line.starts_with("GATE_E2E_")
                || line.starts_with("GATE_PARTITIONS=")
        })
        .collect();
    let config: BTreeMap<&str, Option<String>> = [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_TARGET",
        "CARGO_PROFILE_TEST_DEBUG",
        "CARGO_INCREMENTAL",
        "NEXTEST_PROFILE",
        "CI",
        "XTASK_CI_E2E_SHARD",
        "XTASK_CI_TEST_SHARD",
        "XTASK_CI_FRONTEND_UNIT_SHARD",
        "XTASK_CI_TEST_PACKAGES",
        // A required real Pdfium turns a skipped PDF test into a run, so a pass without it
        // proves less.
        "PDFIUM_TEST_LIB_DIR",
        "PDFIUM_TEST_REQUIRED",
        // Tests take the stand-in programs as they are, never asking cargo, so a pass with it set
        // may have run programs older than the tree.
        "TEST_PROGRAMS_PREBUILT",
        "NEXTEST_RETRIES",
        "RUSTDOCFLAGS",
    ]
    .into_iter()
    .map(|key| (key, var(key)))
    .collect();
    serde_json::json!({
        "merge_base": merge_base,
        "arguments": args,
        "environment": config,
        "features": ["workspace:all-features", "tauri:default", "mobile:default", "real-app:wdio,tauri/custom-protocol"],
        "frontend_static_commands": ci_job::frontend_static_commands(),
        "config": "tracked recipe and tier configuration are bound by the tree id",
    })
}

type LocalPlan = (
    Result<String, String>,
    Option<gate_stamp::Stamp>,
    Vec<(Tier, Result<String, String>)>,
);

/// The checkout's tree, the stamp the plan honours, and each tier's local decision, as `run`
/// reports and prints them.
fn local_plan(
    root: &Path,
    p: &Plan,
    heavy: &BTreeSet<Tier>,
    shell_out: bool,
    no_stamps: bool,
) -> Result<LocalPlan> {
    // Stamps shape only the local gate: hosted CI never reads this machine's records.
    let (tree, stamp) = if shell_out {
        gate_stamp::current(root)?
    } else {
        (Err("not the local gate".to_owned()), None)
    };
    let stamp = honoured_stamp(stamp, no_stamps);
    let local = local_decisions(p, heavy, stamp.as_ref());
    Ok((tree, stamp, local))
}

/// The stamp the plan honours: none under `--no-stamps`, which asks for every selected tier.
fn honoured_stamp(stamp: Option<gate_stamp::Stamp>, no_stamps: bool) -> Option<gate_stamp::Stamp> {
    stamp.filter(|_| !no_stamps)
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(12)]
}

#[cfg(test)]
mod hosted_reach;

/// `(app test, folder it walks, extensions it reads)`: the app tests that read every file of a
/// folder, which no test imports.
const WALKS: &[(&str, &str, &[&str])] = &[
    (SIGNAL_SITES_TEST, "app/tests/", SCRIPTS),
    (SCREENSHOT_PATHS_TEST, "app/tests/", SCRIPTS),
    (AXE_CHAINS_TEST, "app/tests/e2e/", TS),
    (E2E_EVIDENCE_TEST, "app/tests/e2e/", &[".spec.ts"]),
    (
        "app/src/components/ui/touch-size.test.ts",
        "app/src/",
        &[".tsx", ".css"],
    ),
    (
        "app/src/features/graph/noHoverTitle.test.ts",
        "app/src/features/graph/",
        TS,
    ),
    (
        "app/src/features/graph/noHoverTitle.test.ts",
        "app/src/components/",
        TS,
    ),
    ("app/src/lib/deviceWords.test.ts", "app/src/", TS),
    ("app/src/lib/storageNames.test.ts", "app/src/", TS),
    ("app/src/lib/windowForward.test.ts", "app/src/", TS),
    (
        "app/src/modules/settings/fontSettings.test.ts",
        "app/src/",
        TS,
    ),
    (
        "app/src/modules/settings/phoneTerminalFontSize.test.ts",
        "app/src/",
        TS,
    ),
    (
        "app/src/modules/settings/zoomLevel.test.ts",
        "app/src/",
        TS_CSS,
    ),
    (
        "app/src/settings/licences.test.ts",
        "app/src/styles/",
        &[".css"],
    ),
    (
        "app/src/settings/settingsIndex.test.ts",
        "app/src/settings/",
        TS,
    ),
    (
        "app/src/settings/settingsIndex.test.ts",
        "app/src/features/pairing/",
        TS,
    ),
    ("app/src/styles/class-strings.test.ts", "app/src/", TS_CSS),
    ("app/src/styles/hardPx.test.ts", "app/src/", TS_CSS),
    ("app/src/styles/no-pills.test.ts", "app/src/", TS_CSS),
    ("app/src/styles/remFontSizes.test.ts", "app/src/", TS_CSS),
    ("app/src/styles/safeArea.test.ts", "app/src/", TS_CSS),
    ("app/src/styles/typeSizes.test.ts", "app/src/", TS_CSS),
];
const SCRIPTS: &[&str] = &[".js", ".cjs", ".mjs", ".ts", ".tsx"];
const TS: &[&str] = &[".ts", ".tsx"];
const TS_CSS: &[&str] = &[".ts", ".tsx", ".css"];

/// The app tests that list a folder of their own making, and walk no app source.
const NOT_WALKS: &[(&str, &str)] = &[
    (
        "app/src/mobile/MobileApp.test.tsx",
        "lists the assets folder of the phone bundle its own build writes",
    ),
    (
        "app/tests/page-server.test.ts",
        "lists the report and failure folders its runs write",
    ),
    (
        "app/tests/page-server-leaves-nothing.test.ts",
        "lists the temporary folder its run used",
    ),
    (
        "app/tests/serve-folder.test.ts",
        "lists the serve folders it made",
    ),
    (
        "app/tests/serve-folder-owned.test.ts",
        "lists the serve folder it made",
    ),
    (
        "app/tests/standalone-repo-load.test.ts",
        "lists the temporary folder for its own leftovers",
    ),
];

/// A vitest file of the app's unit runs: a test or a test's support file. The real-app tests
/// and the Playwright specs run in their own tiers.
fn is_app_test(f: &str) -> bool {
    (f.starts_with("app/src/") || f.starts_with("app/tests/"))
        && !f.starts_with("app/tests/real-app/")
        && !f.ends_with(".spec.ts")
        && (f.contains(".test.") || f.contains(".test-support."))
        && [".ts", ".tsx", ".mjs", ".js"]
            .iter()
            .any(|e| f.ends_with(e))
}

/// Whether the plan runs the app test `test`.
fn runs_app_test(p: &Plan, test: &str) -> bool {
    p.everything.is_some()
        || p.app == Vitest::Full
        || matches!(&p.app, Vitest::Related(s) if s.contains(test))
}

/// Literals in app tests that name a file and are no read of it.
const NOT_APP_READS: &[(&str, &str, &str)] = &[
    (
        "app/src/features/kanban/KanbanCardDetail.asides.test.tsx",
        "app/src/main.tsx",
        "a link target the test passes as data",
    ),
    (
        "app/src/mobile/phoneInputs.test.ts",
        "app/src/styles/globals.css",
        "an import of the phone entry, which the test reads from that entry",
    ),
];

/// `(reader, entry, page)`: a build the reader runs starts at the entry, which the page the
/// reader names by path loads, so no literal names the entry itself. Every file the entry's imports
/// reach and the reader's own imports do not needs a `VITEST_READS` row: `vitest related` follows
/// only the reader's imports.
const BUILT_FROM: &[(&str, &str, &str)] = &[(
    "app/src/mobile/MobileApp.test.tsx",
    "app/src/mobile/main.tsx",
    "app/mobile.html",
)];

/// The tracked app files `file` imports: `from`, `import`, `import(` and a style sheet's
/// `@import`, each a double-quoted path relative to the file or under `@/` (`app/src/`), with
/// the extensions Vite tries. A package import names no file of ours.
fn app_imports(root: &Path, file: &str, tracked: &BTreeSet<String>) -> Vec<String> {
    let Ok(src) = std::fs::read_to_string(root.join(file)) else {
        return Vec::new();
    };
    let dir = file.rfind('/').map_or("", |i| &file[..=i]);
    let mut out = Vec::new();
    for line in src.lines() {
        // A type-only import is gone before Vite builds or vitest follows a graph.
        if ["import type ", "export type "]
            .iter()
            .any(|w| line.trim_start().starts_with(w))
        {
            continue;
        }
        let parts: Vec<&str> = line.split('"').collect();
        for k in (1..parts.len().saturating_sub(1)).step_by(2) {
            let before = parts[..k].join("\"");
            let before = before.trim_end();
            if !["from", "import", "import("]
                .iter()
                .any(|w| before.ends_with(w))
            {
                continue;
            }
            let lit = parts[k];
            let base = if let Some(rest) = lit.strip_prefix("@/") {
                format!("app/src/{rest}")
            } else if lit.starts_with("./") || lit.starts_with("../") {
                match joined(dir, lit) {
                    Some(b) => b,
                    None => continue,
                }
            } else {
                continue;
            };
            let found = ["", ".ts", ".tsx", "/index.ts", "/index.tsx"]
                .iter()
                .map(|ext| format!("{base}{ext}"))
                .find(|c| tracked.contains(c));
            out.extend(found);
        }
    }
    out
}

/// `start` and every tracked app file its imports reach, through [`app_imports`].
fn import_closure(root: &Path, start: &str, tracked: &BTreeSet<String>) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut next = vec![start.to_owned()];
    while let Some(f) = next.pop() {
        if seen.insert(f.clone()) {
            next.extend(app_imports(root, &f, tracked));
        }
    }
    seen
}

/// What the app tests' folder walks and path reads, as the tree at `root` holds them, no longer
/// match the map: a walker gone or not run by a file it walks, a test that lists a folder and is
/// named in no table, a file an app test reads by path whose change does not run it, and a
/// `WALKS`, `NOT_WALKS`, `VITEST_READS` or `NOT_APP_READS` row the tree no longer bears out.
/// `ci-job lint` asks it for every change that is not prose: a front-end change runs no xtask
/// test, and a front-end change is what adds a walker or a read.
pub fn app_test_problems(root: &Path) -> Vec<String> {
    let pkgs = match Packages::load(root) {
        Ok(p) => p,
        Err(e) => {
            return vec![format!(
                "the app-test scans cannot load the packages: {e:#}"
            )];
        }
    };
    let tracked: BTreeSet<String> = match ci_job::git(root, &["ls-files"]) {
        Ok(Some(t)) => t.lines().map(str::to_owned).collect(),
        Ok(None) => return vec!["the app-test scans: `git ls-files` failed".to_owned()],
        Err(e) => return vec![format!("the app-test scans: {e:#}")],
    };
    let mut out = walker_problems(root, &pkgs, &tracked);
    out.extend(folder_lister_problems(root, &tracked));
    out.extend(app_read_problems(root, &pkgs, &tracked));
    out
}

/// Each `WALKS` test is on disk, and a tracked file it walks runs it.
fn walker_problems(root: &Path, pkgs: &Packages, tracked: &BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    for (test, dir, exts) in WALKS {
        if !root.join(test).is_file() {
            out.push(format!(
                "{test} is gone: a WALKS row in xtask/src/gate_map.rs names it"
            ));
            continue;
        }
        let Some(sample) = tracked.iter().find(|f| {
            f.starts_with(dir) && !f.contains(".test.") && exts.iter().any(|e| f.ends_with(e))
        }) else {
            out.push(format!("{test}: no file it walks under {dir}"));
            continue;
        };
        let p = plan(pkgs, std::slice::from_ref(sample));
        if !runs_app_test(&p, test) {
            out.push(format!("{sample} does not run {test}, which walks {dir}"));
        }
    }
    out
}

/// What an app test calls to list a folder.
const LISTS_A_FOLDER: [&str; 3] = ["readdirSync(", "readdir(", "glob("];

/// Every app test that lists a folder is a `WALKS` row or names why it walks only what it made
/// (`NOT_WALKS`), so a new walker of app source cannot go unselected; and every row still lists
/// one.
fn folder_lister_problems(root: &Path, tracked: &BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for f in tracked.iter().filter(|f| is_app_test(f)) {
        let src = match std::fs::read_to_string(root.join(f)) {
            Ok(s) => s,
            Err(e) => {
                out.push(format!("{f}: {e}"));
                continue;
            }
        };
        let Some(at) = src
            .lines()
            .position(|l| LISTS_A_FOLDER.iter().any(|c| l.contains(c)))
        else {
            continue;
        };
        seen.insert(f.as_str());
        if !WALKS.iter().any(|(t, _, _)| t == f) && !NOT_WALKS.iter().any(|(t, _)| t == f) {
            out.push(format!(
                "{f}:{}: lists a folder: name what it walks in WALKS, or why it walks no app \
                 source in NOT_WALKS (xtask/src/gate_map.rs)",
                at + 1
            ));
        }
    }
    let rows: BTreeSet<&str> = WALKS
        .iter()
        .map(|(t, _, _)| *t)
        .chain(NOT_WALKS.iter().map(|(t, _)| *t))
        .collect();
    for t in rows.difference(&seen) {
        out.push(format!(
            "{t} lists no folder now: drop its row in xtask/src/gate_map.rs"
        ));
    }
    out
}

/// Where a double-quoted literal of an app test names a file from the repository root.
const APP_READ_ROOTS: [&str; 6] = [
    "crates/",
    "mobile/",
    "app/",
    "fixtures/",
    "docs/",
    "scripts/",
];

/// Every tracked file an app test names by path, and does not import from inside app/, runs
/// that test: by `VITEST_READS`, a rule, or the whole app suite. A path is a double-quoted
/// literal: a bare file name in the test's own folder, or a path relative to that folder
/// (`./`, `../`) or to the root. Every `VITEST_READS` and `NOT_APP_READS` row is a literal the
/// scan sees.
fn app_read_problems(root: &Path, pkgs: &Packages, tracked: &BTreeSet<String>) -> Vec<String> {
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut out = Vec::new();
    for f in tracked.iter().filter(|f| is_app_test(f)) {
        let dir = f.rfind('/').map_or("", |i| &f[..=i]);
        // An unreadable test is named by the folder-lister scan.
        let Ok(src) = std::fs::read_to_string(root.join(f)) else {
            continue;
        };
        for (n, line) in src.lines().enumerate() {
            let parts: Vec<&str> = line.split('"').collect();
            for k in (1..parts.len().saturating_sub(1)).step_by(2) {
                let lit = parts[k];
                let target = if lit.starts_with("./") || lit.starts_with("../") {
                    match joined(dir, lit) {
                        Some(t) => t,
                        None => continue,
                    }
                } else if APP_READ_ROOTS.iter().any(|r| lit.starts_with(r)) {
                    lit.to_owned()
                } else if !lit.is_empty() && !lit.contains('/') {
                    format!("{dir}{lit}")
                } else {
                    continue;
                };
                if !tracked.contains(&target) || target == *f {
                    continue;
                }
                let before = parts[..k].join("\"");
                let before = before.trim_end();
                let import = ["from", "import", "import("]
                    .iter()
                    .any(|w| before.ends_with(w));
                if import && target.starts_with("app/") {
                    continue;
                }
                if !seen.insert((f.clone(), target.clone()))
                    || NOT_APP_READS.iter().any(|(r, t, _)| r == f && *t == target)
                {
                    continue;
                }
                if !runs_app_test(&plan(pkgs, std::slice::from_ref(&target)), f) {
                    out.push(format!(
                        "{f}:{}: reads {target}, and a change to it does not run {f}: add a \
                         VITEST_READS row, or a NOT_APP_READS row when it is no read \
                         (xtask/src/gate_map.rs)",
                        n + 1
                    ));
                }
            }
        }
    }
    let mut built: BTreeSet<(String, String)> = BTreeSet::new();
    for (r, t, page) in BUILT_FROM {
        if !VITEST_READS.contains(&(*r, *t)) {
            out.push(format!("({r}, {t}) is no VITEST_READS row"));
        }
        let own = import_closure(root, r, tracked);
        for f in import_closure(root, t, tracked) {
            if own.contains(&f) {
                continue;
            }
            if f != *t && !runs_app_test(&plan(pkgs, std::slice::from_ref(&f)), r) {
                out.push(format!(
                    "{f}: the build {r} runs from {t} imports it, and a change to it does not \
                     run {r}: add a VITEST_READS row (xtask/src/gate_map.rs)"
                ));
            }
            built.insert(((*r).to_owned(), f));
        }
        if !seen.contains(&((*r).to_owned(), (*page).to_owned())) {
            out.push(format!("{r} reads no {page}"));
        }
        let loads = format!("\"/{}\"", t.trim_start_matches("app/"));
        if !std::fs::read_to_string(root.join(page)).is_ok_and(|s| s.contains(&loads)) {
            out.push(format!("{page} loads no {loads}"));
        }
    }
    for (r, t) in VITEST_READS
        .iter()
        .copied()
        .filter(|(r, t)| !built.contains(&((*r).to_owned(), (*t).to_owned())))
        .chain(NOT_APP_READS.iter().map(|(r, t, _)| (*r, *t)))
    {
        if !seen.contains(&(r.to_owned(), t.to_owned())) {
            out.push(format!(
                "({r}, {t}) is no read the scan sees: drop the row in xtask/src/gate_map.rs"
            ));
        }
    }
    out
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
        for not in ["hylla-model", "hylla-storage", "hylla-remote-link"] {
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

    /// The app's purge answer type and `hylla-recovery` hold one file of vectors: a change to it
    /// alone runs the Rust test that writes it, not only the app's.
    #[test]
    fn the_recovery_purge_vectors_alone_select_hylla_recoverys_tests() {
        let pkgs = real();
        let p = of(&pkgs, &["app/src/lib/recovery-purge-vectors.json"]);
        assert!(p.everything.is_none(), "{:?}", p.everything);
        let got = ws_names(&pkgs, &p);
        assert!(got.contains("hylla-recovery"), "{got:?}");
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
            // Every tier but gate-tests, whose suite `tests` already runs over everything, and
            // coverage, which never runs on a push.
            let runs = run_set(&p);
            assert_eq!(runs.len(), Tier::ALL.len() - 2, "{f}: {runs:?}");
            assert!(!runs.contains("gate-tests") && runs.contains("tests"));
            assert_eq!(p.app, Vitest::Full);
            let sh = shell(&root(), &pkgs, &p, &p.decisions, &Err("a test".to_owned()));
            for line in [
                "GATE_TEST_SCOPE=('--workspace' '-E' 'not group(=timing)')",
                "GATE_DOC_SCOPE=('--workspace')",
            ] {
                assert!(sh.contains(&line.to_owned()), "{line}: {sh:?}");
            }
            assert!(!sh.iter().any(|l| l.contains("package(")), "{sh:?}");
            assert!(sh.contains(&"GATE_PARTITIONS=2".to_owned()), "{sh:?}");
        }
    }

    /// Whatever changed, the push gate never selects coverage, which reruns every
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
        assert!(COVERAGE_OFF_PUSH.contains("weekly on GitHub and before a release"));
        // `cargo xtask coverage` still runs it.
        let main = std::fs::read_to_string(root().join("xtask/src/main.rs")).unwrap();
        assert!(
            main.contains("Some(\"coverage\") => coverage(),"),
            "cargo xtask coverage is gone"
        );
    }

    /// The release-mode, LTO build of hylla-cli only reports its size and never fails, so the
    /// push gate does not pay for it: no tier is named for it, and the recipe never runs it.
    /// A person runs `cargo xtask size` by hand when a release is built.
    #[test]
    fn the_push_gate_leaves_the_size_report_to_release() {
        assert!(
            Tier::ALL.iter().all(|t| t.name() != "size"),
            "a push gate tier builds the release CLI"
        );
        let recipe = recipe();
        assert!(
            !recipe.contains("cargo xtask size"),
            "the recipe builds the release CLI"
        );
        let main = std::fs::read_to_string(root().join("xtask/src/main.rs")).unwrap();
        assert!(main.contains("Some(\"size\") => size::size(&workspace_root()?)"));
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
                "docs/BOARD_SETUP.md",
                "fixtures/keys/hylla-fixture-docs.md",
                "CLAUDE.md",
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

    /// Root files no build compiles and no test reads select nothing, each on its own.
    #[test]
    fn root_prose_and_checkout_files_select_no_tier() {
        let pkgs = real();
        for f in [
            "SECURITY.md",
            "CONNECTIONS_PARADOX_KICKOFF.md",
            ".gitignore",
        ] {
            assert!(is_prose(rule_for(f).unwrap()), "{f}");
            let p = of(&pkgs, &[f]);
            assert!(p.everything.is_none(), "{f}: {:?}", p.everything);
            assert_eq!(run_set(&p), BTreeSet::new(), "{f}");
            assert!(p.reached.is_empty(), "{f}");
            assert_eq!(outputs(&pkgs, &p)["deps_security"], "false", "{f}");
        }
    }

    /// The agent launcher is a workspace package: a change to it reaches that package and its
    /// dependents, never every tier.
    #[test]
    fn contributor_tool_paths_select_their_own_package() {
        let pkgs = real();
        for (f, owner) in [
            (".hylla/launcher/src/main.rs", "hylla-agent-launch"),
            (".hylla/launcher/profiles.json", "hylla-agent-launch"),
            (
                ".hylla/launcher/roles/builder.settings.json",
                "hylla-agent-launch",
            ),
            (".hylla/launcher/tests/roles.rs", "hylla-agent-launch"),
        ] {
            let p = of(&pkgs, &[f]);
            assert!(p.everything.is_none(), "{f}: {:?}", p.everything);
            let got = ws_names(&pkgs, &p);
            let want: BTreeSet<String> = dependents_by_toml(&pkgs, owner)
                .into_iter()
                .filter(|n| {
                    pkgs.0
                        .iter()
                        .any(|x| &x.name == n && x.graph == Graph::Workspace)
                })
                .collect();
            assert_eq!(got, want, "{f}");
            let runs = run_set(&p);
            assert!(runs.contains("tests"), "{f}: {runs:?}");
            for t in ["vitest-app", "tauri-test", "real-app", "e2e"] {
                assert!(!runs.contains(t), "{f} selects {t}: {runs:?}");
            }
        }
    }

    /// Worktrunk's hooks and the include list they copy are local tools that no package here
    /// builds or tests: a change to one reaches no package and never every tier.
    #[test]
    fn worktrunk_files_are_local_tools_that_reach_no_package() {
        let pkgs = real();
        for f in [".config/wt.toml", ".worktreeinclude"] {
            assert!(is_local_tool(f), "{f}");
            let p = of(&pkgs, &[f]);
            assert!(p.everything.is_none(), "{f}: {:?}", p.everything);
            assert!(p.reached.is_empty(), "{f}: {:?}", p.reached);
        }
    }

    /// rustfmt's configuration changes only what the format checks judge, so it runs lint.
    #[test]
    fn the_rustfmt_configuration_runs_lint_not_every_tier() {
        let pkgs = real();
        let p = of(&pkgs, &["rustfmt.toml"]);
        assert!(p.everything.is_none(), "{:?}", p.everything);
        let runs = run_set(&p);
        assert!(runs.contains("lint"), "{runs:?}");
        for t in [
            "tests",
            "foundation",
            "vitest-app",
            "tauri-test",
            "real-app",
            "e2e",
        ] {
            assert!(!runs.contains(t), "rustfmt.toml selects {t}: {runs:?}");
        }
        assert_eq!(outputs(&pkgs, &p)["deps_security"], "false");
    }

    /// A root file the map has not been taught, and the configuration it leaves unmapped, still
    /// select every tier.
    #[test]
    fn an_unknown_root_file_still_selects_every_tier() {
        let pkgs = real();
        for f in ["NEW_ROOT_FILE.md", "new-tool.toml", ".config/nextest.toml"] {
            assert!(rule_for(f).is_none(), "{f} has a rule");
            let p = of(&pkgs, &[f]);
            assert!(p.everything.is_some(), "{f}");
            assert_eq!(run_set(&p).len(), Tier::ALL.len() - 2, "{f}");
        }
    }

    #[test]
    fn every_tier_names_why_it_skips() {
        for t in Tier::ALL {
            assert!(!t.selected_by().trim().is_empty(), "{}", t.name());
        }
    }

    #[test]
    fn feature_checks_run_only_when_a_change_reaches_fe_api() {
        let pkgs = real();
        let runs = |path| run_set(&of(&pkgs, &[path])).contains("feature-checks");
        assert!(runs("crates/hylla-fe-api/src/lib.rs"));
        assert!(runs("crates/hylla-fe-api/Cargo.toml"));
        // A dependency can break a gated module as surely as the crate can.
        assert!(runs("crates/hylla-work/src/lib.rs"));
        // What depends on it cannot change how it builds.
        assert!(!runs("crates/hylla-cli/src/main.rs"));
        assert!(!runs("app/src/app/App.tsx"));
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
            "feature-checks",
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
        let p = of(&pkgs, &["app/src/app/App.tsx"]);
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
            Vitest::Related(named(
                &["app/src/app/App.tsx", MODULE_CASE_TEST],
                APP_SRC_WALKERS
            ))
        );
    }

    /// `files` and `tests` as the set a related app run is given.
    fn named(files: &[&str], tests: &[&str]) -> BTreeSet<String> {
        files.iter().chain(tests).map(|f| (*f).to_owned()).collect()
    }

    /// A front-end change runs the real app only when it reaches native code: a file that calls
    /// into Tauri, a file a real-app spec imports, or a file the desktop crate's tests read. The
    /// browser tier and vitest still run for every front-end change.
    #[test]
    fn a_front_end_change_runs_real_app_only_when_it_reaches_native_code() {
        let pkgs = real();
        // It calls nothing native itself; it reaches native code only through its imports,
        // which the tier does not follow.
        let plain = "app/src/features/kanban/BoardColumns.tsx";
        let p = of(&pkgs, &[plain]);
        let runs = run_set(&p);
        for t in ["frontend-static", "vitest-app", "e2e"] {
            assert!(runs.contains(t), "{plain}: {t}: {runs:?}");
        }
        let real = p
            .decisions
            .iter()
            .find(|(t, _)| *t == Tier::RealApp)
            .unwrap();
        assert_eq!(
            real.1,
            Err(Tier::RealApp.selected_by().to_owned()),
            "{plain}"
        );
        for f in [
            // The bridge, windows, drag and drop and the clipboard.
            "app/src/lib/hylla/transport.ts",
            "app/src/lib/hylla/client.ts",
            "app/src/components/WindowControls.tsx",
            "app/src/modules/header/Header.tsx",
            "app/src/modules/tabs/TabBar.tsx",
            "app/src/modules/explorer/lib/useExplorerDnd.ts",
            "app/src/features/kanban/CopyText.tsx",
            // The app's own bridge module, imported with no other sign.
            "app/src/modules/spaces/lib/useSpacesBoot.ts",
            "app/src/modules/source-control/useSourceControlPanel.ts",
            // The real-app harness: what the specs import, in the app and beside the e2e specs.
            "app/src/modules/explorer/fsBoundary.test-support.ts",
            "app/src/features/attachments/attachmentBoundary.test-support.ts",
            "app/src/features/kanban/markup/desktopMarkup.test-support.ts",
            "app/src/modules/explorer/lib/searchMatch.ts",
            "app/tests/e2e/work-writes.ts",
            "app/tests/e2e/typed-line.ts",
            "app/tests/e2e/fixtures/standard14Pdf.ts",
            "app/tests/checkout-own.ts",
            // Read by the desktop crate's tests.
            "app/src/lib/appStore.ts",
        ] {
            let runs = run_set(&of(&pkgs, &[f]));
            assert!(runs.contains("real-app"), "{f}: {runs:?}");
        }
        // The e2e helpers keep the browser tier.
        assert!(run_set(&of(&pkgs, &["app/tests/e2e/work-writes.ts"])).contains("e2e"));
    }

    /// A storage change runs the browser tier, whose server sits on storage.
    #[test]
    fn a_storage_change_runs_the_browser_tier_and_both_tauri_crates() {
        let pkgs = real();
        let p = of(&pkgs, &["crates/hylla-storage/src/lib.rs"]);
        let runs = run_set(&p);
        for t in ["e2e", "tauri-test", "tests"] {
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

    /// Contributor configuration reaches the gate checks, not product test suites.
    #[test]
    fn contributor_configuration_runs_lint_and_native_gate_tests() {
        let pkgs = real();
        for f in [
            ".claude/hooks/signal_guard.py",
            ".claude/settings.json",
            ".githooks/pre-commit",
        ] {
            let p = of(&pkgs, &[f]);
            assert!(p.everything.is_none(), "{f}: {:?}", p.everything);
            let runs = run_set(&p);
            assert!(
                runs.contains("lint") && runs.contains("gate-tests"),
                "{f}: {runs:?}"
            );
            assert!(
                !runs.contains("tests") && !runs.contains("vitest-app"),
                "{f}: {runs:?}"
            );
        }
    }

    /// xtask's own tests read the recipe in gate.md and run it, and hold the pinned docs to the
    /// code (doc-foundation, doc-counts), so an edit of one runs them, and only them among the
    /// Rust tiers. Lint runs the two doc checks, so an edit of one runs lint too. None of them
    /// lands as docs only.
    #[test]
    fn a_doc_xtask_reads_runs_the_gate_tests() {
        let pkgs = real();
        for f in [
            "docs/constitution/gate.md",
            "docs/constitution/architecture.md",
            "docs/constitution/preamble.md",
            "docs/constitution/crates.md",
            "docs/MVP_EXECUTION_PLAN.md",
        ] {
            assert!(root().join(f).is_file(), "{f} is gone");
            let p = of(&pkgs, &[f]);
            assert!(p.everything.is_none(), "{f}: {:?}", p.everything);
            let runs = run_set(&p);
            assert!(runs.contains("gate-tests"), "{f}: {runs:?}");
            assert!(runs.contains("lint"), "{f}: {runs:?}");
            assert!(
                !runs.contains("tests") && !runs.contains("clippy"),
                "{f}: {runs:?}"
            );
            assert!(p.reached.is_empty(), "{f} reaches no package");
            assert!(
                !crate::gate_stamp::receipt_docs_path(f),
                "{f} lands as docs only"
            );
        }
        let plain = of(&pkgs, &["docs/notes.md"]);
        assert_eq!(run_set(&plain), BTreeSet::new());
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

    /// The sessions tests read their client-write bound from the seed: a change to that seed file
    /// selects them beside the file's owner, and a change to another seed file does not.
    #[test]
    fn the_terminal_sessions_seed_selects_hylla_sessions_tests() {
        let pkgs = real();
        for (path, reaches) in [
            ("crates/hylla-settings/seed/terminal_sessions.json", true),
            ("crates/hylla-settings/seed/lsp_servers.json", false),
        ] {
            let p = of(&pkgs, &[path]);
            assert!(p.everything.is_none(), "{path}: {:?}", p.everything);
            let got = ws_names(&pkgs, &p);
            assert!(got.contains("hylla-settings"), "{path}: {got:?}");
            assert_eq!(got.contains("hylla-sessions"), reaches, "{path}: {got:?}");
        }
    }

    #[test]
    fn the_shell_plan_round_trips_through_bash() {
        let pkgs = real();
        let p = of(
            &pkgs,
            &["crates/mapeq/src/lib.rs", "app/src/it's $(odd).ts"],
        );
        let mut script =
            shell(&root(), &pkgs, &p, &p.decisions, &Err("a test".to_owned())).join("\n");
        script.push_str(
            "\nprintf '%s\\n' \"$GATE_PLAN_DONE\" \"$GATE_RUN_clippy\" \"$GATE_RUN_coverage\" \
             \"${GATE_TEST_SCOPE[@]}\" -- \"${GATE_VITEST_APP[@]}\"\n",
        );
        let o = Command::new("bash")
            .args(["-c", &script])
            .output()
            .expect("bash runs");
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let out = String::from_utf8(o.stdout).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(&lines[..3], ["1", "1", "0"], "{out}");
        let tested: Vec<String> = ws_names(&pkgs, &p)
            .into_iter()
            .filter(|n| n != FOUNDATION)
            .collect();
        let filter = package_filterset(&tested).expect("mapeq is reached");
        assert!(filter.contains("package(=mapeq)"), "{filter}");
        let filter = gate_filterset(&tested);
        assert_eq!(
            &lines[3..7],
            ["--workspace", "-E", filter.as_str(), "--no-tests=warn"],
            "{out}"
        );
        assert_eq!(lines[7], "--", "{out}");
        let odd = root().join("app/src/it's $(odd).ts");
        assert!(lines.contains(&odd.to_str().unwrap()), "{out}");
    }

    /// Every selection the recipe's partitions run leaves the timing group out, for a change that
    /// runs everything and for a narrowed one; the run by name is `ci-job timing`.
    #[test]
    fn the_recipe_partitions_leave_the_timing_group_out() {
        let pkgs = real();
        for files in [&["Cargo.lock"][..], &["crates/mapeq/src/lib.rs"]] {
            let p = of(&pkgs, files);
            let sh = shell(&root(), &pkgs, &p, &p.decisions, &Err("a test".to_owned()));
            let line = sh
                .iter()
                .find(|l| l.starts_with("GATE_TEST_SCOPE="))
                .expect("a test scope line");
            assert!(
                line.contains(&format!("not group(={OFF_GATE_GROUP})")),
                "{files:?}: {line}"
            );
        }
        assert_eq!(OFF_GATE_GROUP, "timing");
        assert_eq!(
            gate_filterset(&["a", "b"]),
            "(package(=a) | package(=b)) & not group(=timing)"
        );
        assert_eq!(gate_filterset::<&str>(&[]), "not group(=timing)");
    }

    /// The groups a filterset leaves out: each `not group(=<name>)` term in it.
    fn left_out_groups(filter: &str) -> Vec<&str> {
        filter
            .match_indices("not group(=")
            .map(|(at, call)| {
                let rest = &filter[at + call.len()..];
                &rest[..rest.find(')').expect("a closed call")]
            })
            .collect()
    }

    /// A round leaves out the off-gate group and no other: every test the root config puts in
    /// `timing` is out of the round, and every test it puts in `deadline` is in it. Each group the
    /// config declares is checked against the filterset a whole round and a narrowed round take.
    #[test]
    fn a_round_leaves_out_the_timing_group_and_keeps_the_deadline_group() {
        let text = std::fs::read_to_string(root().join(".config/nextest.toml")).unwrap();
        let config: toml::Table = text.parse().expect("the nextest config parses");
        let groups: Vec<&str> = config["test-groups"]
            .as_table()
            .expect("[test-groups]")
            .keys()
            .map(String::as_str)
            .collect();
        assert!(groups.contains(&OFF_GATE_GROUP), "{groups:?}");
        assert!(groups.contains(&"deadline"), "{groups:?}");
        let members = |group: &str| {
            config["profile"]["default"]["overrides"]
                .as_array()
                .expect("overrides")
                .iter()
                .filter(|o| o.get("test-group").and_then(toml::Value::as_str) == Some(group))
                .count()
        };
        assert!(
            members(OFF_GATE_GROUP) > 0,
            "no test is in {OFF_GATE_GROUP}"
        );
        assert!(members("deadline") > 0, "no test is in deadline");
        for filter in [
            gate_filterset::<&str>(&[]),
            gate_filterset(&["hylla-work", "hylla-cli"]),
        ] {
            let out = left_out_groups(&filter);
            for group in &groups {
                assert_eq!(
                    out.contains(group),
                    *group == OFF_GATE_GROUP,
                    "group {group} in the round's filter {filter}"
                );
            }
        }
    }

    /// The partitions build what the seed and discovery build (`--workspace`) and run exactly the
    /// reached packages bar the foundation: one `=` matcher per package, joined by `|` only
    /// between predicates. A change reaching no tested package emits no filter and skips the tier.
    #[test]
    fn the_test_scope_filters_the_workspace_to_exactly_the_reached_packages() {
        let pkgs = real();
        for files in [
            &["crates/hylla-findings/src/finding.rs"][..],
            &["crates/mapeq/src/lib.rs"],
            &["crates/hylla-model/src/lib.rs"],
        ] {
            let p = of(&pkgs, files);
            assert!(p.everything.is_none(), "{files:?}");
            let want: BTreeSet<String> = ws_names(&pkgs, &p)
                .into_iter()
                .filter(|n| n != FOUNDATION)
                .collect();
            assert!(!want.is_empty(), "{files:?}");
            let sh = shell(&root(), &pkgs, &p, &p.decisions, &Err("a test".to_owned()));
            let line = sh
                .iter()
                .find(|l| l.starts_with("GATE_TEST_SCOPE="))
                .expect("a test scope line");
            let filter = package_filterset(&want.iter().collect::<Vec<_>>()).unwrap();
            assert_eq!(
                *line,
                format!(
                    "GATE_TEST_SCOPE=('--workspace' '-E' {} '--no-tests=warn')",
                    sh_quote(&gate_filterset(&want.iter().collect::<Vec<_>>()))
                ),
                "{files:?}"
            );
            let got: BTreeSet<String> = filter
                .split(" | ")
                .map(|part| {
                    let name = part
                        .strip_prefix("package(=")
                        .and_then(|s| s.strip_suffix(')'))
                        .unwrap_or_else(|| panic!("{part} is not one package(=name)"));
                    assert!(!name.contains(['|', '(', ')', ' ']), "{part}");
                    name.to_owned()
                })
                .collect();
            assert_eq!(got, want, "{files:?}");
            assert_eq!(filter.matches("package(").count(), want.len(), "{filter}");
            assert!(
                !sh.iter()
                    .any(|l| l.contains("'-p'") && l.starts_with("GATE_TEST"))
            );
        }
        let p = of(&pkgs, &["crates/hylla-foundation/src/lib.rs"]);
        assert!(p.everything.is_none());
        let sh = shell(&root(), &pkgs, &p, &p.decisions, &Err("a test".to_owned()));
        assert!(sh.contains(&"GATE_TEST_SCOPE=()".to_owned()), "{sh:?}");
        assert!(!run_set(&p).contains("tests"), "{:?}", run_set(&p));
        assert_eq!(package_filterset::<&str>(&[]), None);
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
        // A tier the recipe leaves to the hosted gate is named, never asked and never run.
        let hosted: BTreeSet<String> = recipe[0]
            .lines()
            .filter_map(|l| l.trim().strip_prefix("hosted_only "))
            .map(str::to_owned)
            .collect();
        assert!(asked.is_disjoint(&hosted), "{asked:?} {hosted:?}");
        let named: BTreeSet<String> = Tier::ALL.iter().map(|t| t.name().to_owned()).collect();
        assert_eq!(&asked | &hosted, named);
        assert!(recipe[0].contains("cargo xtask gate-plan --shell"));
    }

    /// clippy and discovery compile the whole workspace with every feature, the configuration the
    /// shared seed holds, so a lane's unchanged crates are Fresh; the partitions take the plan's
    /// filtered scope with the same features. A `-p` scope here rebuilds most crates under other
    /// feature sets.
    #[test]
    fn the_recipe_compiles_at_workspace_scope() {
        let recipe = recipe().replace("\\\n", " ");
        let line = |tier: &str| -> String {
            let head = format!("runs {tier} && step {tier} ");
            recipe
                .lines()
                .find(|l| l.starts_with(&head))
                .unwrap_or_else(|| panic!("no `{head}` line"))
                .to_owned()
        };
        assert!(
            line("clippy")
                .ends_with("cargo clippy --workspace --all-targets --all-features -- -D warnings"),
            "{}",
            line("clippy")
        );
        assert!(
            line("discovery").ends_with("cargo nextest run --workspace --all-features --no-run"),
            "{}",
            line("discovery")
        );
        assert!(
            !recipe.contains("GATE_SCOPE["),
            "a -p scope is back in the recipe"
        );
        let partition = recipe
            .lines()
            .find(|l| l.contains("step \"partition"))
            .expect("a partition step")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            partition.contains("cargo nextest run \"${GATE_TEST_SCOPE[@]}\" --all-features "),
            "{partition}"
        );
    }

    /// The plan names the gate's whole-machine nextest profile only in the gate's marked
    /// checkout; any other gets none, so its runs keep the capped `default`.
    #[test]
    fn the_plan_names_the_gate_profile_only_in_the_marked_checkout() {
        let pkgs = real();
        let p = of(&pkgs, &["crates/mapeq/src/lib.rs"]);
        for (gate, want) in [
            (true, "GATE_NEXTEST_PROFILE=('--profile' 'gate')"),
            (false, "GATE_NEXTEST_PROFILE=()"),
        ] {
            let checkout = crate::gate_checkout::tests::checkout(gate);
            let sh = shell(
                checkout.path(),
                &pkgs,
                &p,
                &p.decisions,
                &Err("a test".to_owned()),
            );
            let lines: Vec<&String> = sh
                .iter()
                .filter(|l| l.starts_with("GATE_NEXTEST_PROFILE="))
                .collect();
            assert_eq!(lines, [want], "gate {gate}");
        }
        // Threads change no verdict: a lane's stamp serves the gate's checkout and back.
        let scope = stamp_scope(&pkgs, &p, "base");
        assert!(
            !scope.to_string().contains("GATE_NEXTEST_PROFILE"),
            "{scope}"
        );
    }

    /// The stamp scope records each environment key that changes what a pass proves, and a pass
    /// made with one set serves no run without it: here `TEST_PROGRAMS_PREBUILT`, under which
    /// tests take stand-in programs as they are and never ask cargo to rebuild them.
    #[test]
    fn the_stamp_scope_records_each_environment_key_that_changes_a_pass() {
        let pkgs = Packages(Vec::new(), Default::default(), Default::default());
        let p = plan(&pkgs, &[]);
        let scope_with = |set: Option<&str>| {
            stamp_scope_with(&pkgs, &p, "base", &|key| {
                (Some(key) == set).then(|| "1".to_owned())
            })
        };
        let unset = scope_with(None);
        let keys: Vec<&str> = unset["environment"]
            .as_object()
            .expect("an environment map")
            .keys()
            .map(String::as_str)
            .collect();
        let mut want = vec![
            "RUSTFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
            "CARGO_BUILD_TARGET",
            "CARGO_PROFILE_TEST_DEBUG",
            "CARGO_INCREMENTAL",
            "NEXTEST_PROFILE",
            "CI",
            "XTASK_CI_E2E_SHARD",
            "XTASK_CI_TEST_SHARD",
            "XTASK_CI_FRONTEND_UNIT_SHARD",
            "XTASK_CI_TEST_PACKAGES",
            "PDFIUM_TEST_LIB_DIR",
            "PDFIUM_TEST_REQUIRED",
            "TEST_PROGRAMS_PREBUILT",
            "NEXTEST_RETRIES",
            "RUSTDOCFLAGS",
        ];
        want.sort_unstable();
        assert_eq!(keys, want, "the stamp's environment keys");
        for key in &want {
            assert_ne!(
                scope_with(Some(key)),
                unset,
                "a pass made with {key} set serves a run without it"
            );
        }
    }

    /// Every recipe step that runs nextest tests takes the plan's profile, so the gate's checkout
    /// runs them on the whole machine. A `--no-run` build needs none, and the real-app tier's
    /// command takes `gate-flakes`'s own `--profile` from xtask, so a second would clash. A new
    /// step that forgets the profile fails here.
    #[test]
    fn every_recipe_nextest_run_takes_the_plans_profile() {
        let recipe = recipe().replace("\\\n", " ");
        let profile = "\"${GATE_NEXTEST_PROFILE[@]}\"";
        let mut runs = 0;
        for line in recipe.lines().filter(|l| !l.trim_start().starts_with('#')) {
            if !line.contains("nextest run") {
                continue;
            }
            if line.contains("--no-run") {
                assert!(!line.contains(profile), "a build takes no profile: {line}");
            } else {
                runs += 1;
                let run = line.find("nextest run").unwrap();
                assert!(
                    line[run..].contains(profile),
                    "a recipe nextest run without the plan's profile: {line}"
                );
            }
        }
        // The partitions, gate-tests, tauri-test and mobile-test. The real-app tier's runs are
        // `ci-job real-app`'s.
        assert_eq!(runs, 4, "{recipe}");
    }

    /// The recipe's partitions, run under bash with the plan of a marked and an unmarked
    /// checkout: nextest gets `--profile gate` in the first and no profile in the second.
    #[test]
    fn the_partitions_run_the_profile_the_plan_names() {
        let pkgs = real();
        let p = of(&pkgs, &["crates/mapeq/src/lib.rs"]);
        let recipe = recipe();
        let partitions = recipe
            .split_once("if runs tests; then\n")
            .unwrap()
            .1
            .split_once("\nfi\n")
            .unwrap()
            .0;
        let tools = tempfile::tempdir().unwrap();
        let cargo = tools.path().join("cargo");
        std::fs::write(&cargo, "#!/bin/sh\nprintf '<%s>\\n' \"$@\"\n").unwrap();
        let mut permissions = std::fs::metadata(&cargo).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
        std::fs::set_permissions(&cargo, permissions).unwrap();
        let path = format!(
            "{}:{}",
            tools.path().display(),
            std::env::var("PATH").unwrap_or_default()
        );
        for gate in [true, false] {
            let checkout = crate::gate_checkout::tests::checkout(gate);
            let plan = shell(
                checkout.path(),
                &pkgs,
                &p,
                &p.decisions,
                &Err("a test".to_owned()),
            )
            .join("\n");
            let script =
                format!("{plan}\nstep() {{ shift; \"$@\"; }}\nGATE_TARGET=/unused\n{partitions}\n");
            let output = Command::new("bash")
                .args(["-c", &script])
                .env("PATH", &path)
                .env_remove("BASH_ENV")
                .output()
                .unwrap();
            let stdout = String::from_utf8(output.stdout).unwrap();
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(output.status.success(), "{stdout}{stderr}");
            assert!(stdout.contains("<nextest>\n<run>"), "{stdout}");
            assert_eq!(
                stdout.contains("<--profile>\n<gate>\n"),
                gate,
                "gate {gate}: {stdout}"
            );
            assert_eq!(
                stdout.contains("<--profile>"),
                gate,
                "gate {gate}: {stdout}"
            );
        }
    }

    /// The recipe declares no thread or job count, and the partitions run with no budget variable
    /// in the environment: the checkout's config sets any cap.
    #[test]
    fn the_recipe_leaves_parallelism_to_each_tool() {
        let recipe = recipe();
        let code: String = recipe
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        for fixed in [
            "NEXTEST_TEST_THREADS",
            "RUST_TEST_THREADS",
            "CARGO_BUILD_JOBS",
            "--test-threads",
            "--jobs",
            "PLAYWRIGHT_WORKERS",
        ] {
            assert!(!code.contains(fixed), "the recipe fixes {fixed}");
        }
        let partitions = recipe
            .split_once("if runs tests; then\n")
            .unwrap()
            .1
            .split_once("\nfi\n")
            .unwrap()
            .0;
        let script = format!(
            "step() {{ shift; \"$@\"; }}\n\
             GATE_PARTITIONS=1\nGATE_TARGET=/unused\n\
             GATE_TEST_SCOPE=(--workspace)\n{partitions}\n"
        );
        let dir = tempfile::tempdir().unwrap();
        let cargo = dir.path().join("cargo");
        std::fs::write(&cargo, "#!/bin/sh\nprintf '<%s>\\n' \"$@\"\n").unwrap();
        let mut permissions = std::fs::metadata(&cargo).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut permissions, 0o755);
        std::fs::set_permissions(&cargo, permissions).unwrap();
        let path = format!(
            "{}:{}",
            dir.path().display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let output = Command::new("bash")
            .args(["-c", &script])
            .env("PATH", &path)
            .env_remove("BASH_ENV")
            .env_remove("NEXTEST_TEST_THREADS")
            .env_remove("CARGO_BUILD_JOBS")
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{stdout}{stderr}");
        assert!(stdout.contains("<nextest>\n<run>"), "{stdout}");
        assert!(
            stdout.contains("<--partition>\n<count:1/1>"),
            "the partition ran with another split: {stdout}"
        );
        assert!(
            !stdout.contains("<--test-threads") && !stdout.contains("<-j"),
            "the partition fixed a thread count: {stdout}"
        );
    }

    /// The recipe's scratch-root check, run under bash: a marked root resolves to its real path,
    /// and every way a root can be wrong fails the gate before anything is built. The same rule
    /// as `scratch::root_from`.
    #[test]
    fn the_recipe_refuses_any_scratch_root_but_a_marked_one() {
        let recipe = recipe();
        let fail = recipe
            .lines()
            .find(|l| l.starts_with("gate_fail() {"))
            .expect("the recipe defines gate_fail()");
        let from = recipe
            .find("GATE_ROOT=\"${CASCADE_SCRATCH_ROOT:-}\"\n")
            .expect("the recipe reads CASCADE_SCRATCH_ROOT");
        let to = recipe[from..]
            .find("\nGATE_NAME=")
            .expect("the build dirs follow the scratch root");
        let check = &recipe[from..from + to];
        assert!(!check.contains("python3"), "{check}");
        let script = format!("{fail}\n{check}\nprintf 'ROOT=%s\\n' \"$GATE_ROOT\"\n");
        let run = |root: Option<&str>| {
            let mut command = Command::new("bash");
            command
                .args(["-c", &script])
                .env_remove("BASH_ENV")
                .env_remove("CASCADE_SCRATCH_ROOT");
            if let Some(root) = root {
                command.env("CASCADE_SCRATCH_ROOT", root);
            }
            let o = command.output().unwrap();
            (o.status.success(), String::from_utf8(o.stdout).unwrap())
        };
        let marked = tempfile::tempdir().unwrap();
        let real = marked.path().canonicalize().unwrap();
        // The scratch root's marker, as gate.md names it: the gate's tests name no local tool.
        let marker = ".hylla-scratch-root";
        std::fs::write(real.join(marker), format!("{}\n", real.display())).unwrap();
        let (ok, out) = run(Some(marked.path().to_str().unwrap()));
        assert!(ok, "{out}");
        assert_eq!(out, format!("ROOT={}\n", real.display()));

        let moved = tempfile::tempdir().unwrap();
        std::fs::write(moved.path().join(marker), format!("{}\n", real.display())).unwrap();
        let linked = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(real.join(marker), linked.path().join(marker)).unwrap();
        let unmarked = tempfile::tempdir().unwrap();
        let dir_marker = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir_marker.path().join(marker)).unwrap();
        let absent = real.join("absent");
        for bad in [
            None,
            Some(""),
            Some("relative/root"),
            Some("/"),
            Some(absent.to_str().unwrap()),
            Some(unmarked.path().to_str().unwrap()),
            Some(moved.path().to_str().unwrap()),
            Some(linked.path().to_str().unwrap()),
            Some(dir_marker.path().to_str().unwrap()),
        ] {
            let (ok, out) = run(bad);
            assert!(!ok, "{bad:?} passed: {out}");
            assert!(out.contains("GATE_RESULT: FAIL ("), "{bad:?}: {out}");
            // A line of its own: a refusal may name CASCADE_SCRATCH_ROOT=<value>.
            assert!(
                !out.lines().any(|l| l.starts_with("ROOT=")),
                "{bad:?} went on: {out}"
            );
        }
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

    /// The recipe's rustdoc check runs under the flags `ci-job lint` uses, with the doctests
    /// over the reached libraries, and beside each Tauri crate's clippy in that crate's own dir.
    /// Each tier is asked once, since every `runs` call records its tier as run.
    #[test]
    fn the_recipe_runs_the_ruled_rustdoc_check_in_the_doc_and_tauri_tiers() {
        let recipe = recipe();
        let flags = crate::ci_job::RUSTDOC_FLAGS;
        for (tier, dir, doc) in [
            (
                "doctests",
                "GATE_TARGET",
                "cargo doc --locked --all-features --no-deps \"${GATE_DOC_SCOPE[@]}\"".to_owned(),
            ),
            (
                "tauri-clippy",
                "GATE_TAURI",
                "cargo doc --locked --manifest-path app/src-tauri/Cargo.toml --no-deps".to_owned(),
            ),
            (
                "mobile-clippy",
                "GATE_MOBILE",
                "cargo doc --locked --manifest-path mobile/src-tauri/Cargo.toml --no-deps"
                    .to_owned(),
            ),
        ] {
            let open = format!("if runs {tier}; then\n");
            let at = recipe
                .find(&open)
                .unwrap_or_else(|| panic!("no `{open}` block"));
            let block = recipe[at + open.len()..].split("\nfi\n").next().unwrap();
            let wants = format!("env CARGO_TARGET_DIR=\"${dir}\" RUSTDOCFLAGS=\"{flags}\" {doc}");
            assert!(
                block.contains(&wants),
                "the `{tier}` block does not run `{wants}`:\n{block}"
            );
            assert_eq!(
                recipe.matches(&format!("runs {tier} ")).count()
                    + recipe.matches(&format!("runs {tier};")).count(),
                1,
                "`{tier}` is asked more than once"
            );
        }
    }

    /// The workspace fmt check in `lint` cannot reach a Tauri crate, so each Tauri clippy block
    /// checks its crate's formatting first, through xtask's rustfmt proof.
    #[test]
    fn the_recipe_format_checks_each_tauri_crate_beside_its_clippy() {
        let recipe = recipe();
        for (tier, manifest) in [
            ("tauri-clippy", "app/src-tauri/Cargo.toml"),
            ("mobile-clippy", "mobile/src-tauri/Cargo.toml"),
        ] {
            let open = format!("if runs {tier}; then\n");
            let at = recipe
                .find(&open)
                .unwrap_or_else(|| panic!("no `{open}` block"));
            let block = recipe[at + open.len()..].split("\nfi\n").next().unwrap();
            let wants = format!(
                "env CARGO_TARGET_DIR=\"$GATE_TARGET\" cargo xtask fmt-manifest {manifest}"
            );
            let fmt = block
                .find(&wants)
                .unwrap_or_else(|| panic!("the `{tier}` block does not run `{wants}`:\n{block}"));
            let clippy = block.find("cargo clippy").expect("the block runs clippy");
            assert!(
                fmt < clippy,
                "the `{tier}` fmt check runs after clippy:\n{block}"
            );
        }
    }

    /// A renamed embedded test must not leave a stale declaration that hides missing coverage.
    #[test]
    fn declared_embedded_tests_exist() {
        assert!(!REAL_APP_EMBEDDED.is_empty());
        let text: Vec<String> = test_files(&root().join("app/src-tauri/tests"))
            .iter()
            .map(|f| std::fs::read_to_string(f).unwrap())
            .collect();
        for (name, _) in REAL_APP_EMBEDDED {
            let declaration = format!("fn {name}(");
            assert!(
                text.iter().any(|t| t.contains(&declaration)),
                "declared embedded test {name} does not exist"
            );
        }
    }

    /// Every `.rs` file under `dir`.
    fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rs_files(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    /// The real-app harness's module name. It is a helper: a function it holds is no test.
    const HARNESS: &str = "real_app";

    /// The files under `tests` that hold tests: each program, `tests/x.rs` or `tests/x/main.rs` with
    /// its folder, and `tests/it/main.rs` with each module it declares, `it/x.rs` and its folder
    /// `it/x/`, or `it/x/mod.rs` and its folder. Never the harness module of `it`, `real_app`, nor a
    /// file of `it` that `main.rs` declares no module for: cargo compiles none of those as tests.
    fn test_files(tests: &Path) -> Vec<PathBuf> {
        let entries = |dir: &Path| -> Vec<PathBuf> {
            std::fs::read_dir(dir)
                .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
                .map(|e| e.unwrap().path())
                .collect()
        };
        let one = tests.join("it");
        let mut files = Vec::new();
        for path in entries(tests) {
            if path.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            } else if path.is_dir() && path != one && path.join("main.rs").is_file() {
                rs_files(&path, &mut files);
            }
        }
        let Ok(main) = std::fs::read_to_string(one.join("main.rs")) else {
            return files;
        };
        files.push(one.join("main.rs"));
        for path in entries(&one) {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let module = match name.strip_suffix(".rs") {
                Some("main") => continue,
                Some(stem) if path.is_file() => stem.to_owned(),
                None if path.is_dir() => name,
                _ => continue,
            };
            if module == HARNESS || !crate::module_lines::declares(&main, &module) {
                continue;
            }
            if path.is_file() {
                files.push(path);
            } else {
                rs_files(&path, &mut files);
            }
        }
        files
    }

    /// The embedded-test check reads programs, a folder program too, and the modules `it` declares
    /// with their folders, a folder beside its `x.rs` too; never the harness, nor a helper folder
    /// or file of `it` that no `mod` line names.
    #[test]
    fn the_embedded_test_files_leave_out_the_harness() {
        let dir = tempfile::tempdir().unwrap();
        let tests = dir.path();
        for (path, body) in [
            ("program.rs", "fn a() {}"),
            ("prog/main.rs", "mod part;"),
            ("prog/part.rs", "fn e() {}"),
            ("real_app/mod.rs", "fn helper() {}"),
            (
                "it/main.rs",
                "mod flat;\nmod nested;\npub(crate) mod beside;\nmod real_app;",
            ),
            ("it/flat.rs", "fn b() {}"),
            ("it/nested/mod.rs", "mod inner;"),
            ("it/nested/inner.rs", "fn c() {}"),
            ("it/beside.rs", "mod sub;"),
            ("it/beside/sub.rs", "fn d() {}"),
            ("it/helpers/mod.rs", "fn helper() {}"),
            ("it/stray.rs", "fn helper() {}"),
            ("it/real_app/mod.rs", "fn helper() {}"),
            ("it/real_app.rs", "fn helper() {}"),
        ] {
            let path = tests.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        let mut found: Vec<String> = test_files(tests)
            .iter()
            .map(|f| f.strip_prefix(tests).unwrap().display().to_string())
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                "it/beside.rs",
                "it/beside/sub.rs",
                "it/flat.rs",
                "it/main.rs",
                "it/nested/inner.rs",
                "it/nested/mod.rs",
                "prog/main.rs",
                "prog/part.rs",
                "program.rs"
            ]
        );
    }

    /// Real-app and e2e build their backend from this checkout, in a gate build dir: no step
    /// runs them on binaries built elsewhere, which could hide a backend this head breaks.
    #[test]
    fn the_recipe_builds_real_app_and_e2e_from_this_checkout() {
        let recipe = recipe();
        assert!(
            !recipe.contains("GATE_BACKEND=") && !recipe.contains("gate-tier"),
            "the recipe picks a prebuilt backend"
        );
        for tier in ["real-app", "e2e"] {
            let open = format!("if runs {tier}; then\n");
            let at = recipe
                .find(&open)
                .unwrap_or_else(|| panic!("no `{open}` block"));
            let block = recipe[at + open.len()..].split("\nfi\n").next().unwrap();
            // Unset, the tier's cargo builds in `<checkout>/target`, outside the scratch root.
            assert!(
                block.contains("CARGO_TARGET_DIR=\"$GATE_"),
                "the `{tier}` block does not name a gate build dir:\n{block}"
            );
            assert!(
                !block.contains("python3"),
                "the `{tier}` block runs a script:\n{block}"
            );
        }
    }

    /// The recipe runs the real-app tier as one call of its job, `ci-job real-app`, which holds
    /// the tier's steps and its filter: the recipe holds neither, so no second copy can drift.
    /// The command is captured, not matched in a comment: a step runs only when it is an `env`
    /// command, and `env` only prints its arguments.
    #[test]
    fn the_recipe_runs_the_real_app_tier_through_its_one_job() {
        let recipe = recipe();
        assert!(
            !recipe.contains("GATE_REALAPP_FILTER"),
            "a second home of the filter"
        );
        assert!(
            !recipe.contains("gate-flakes real-app"),
            "a second home of the tier's steps"
        );
        let block = recipe
            .split_once("if runs real-app; then\n")
            .expect("the real-app tier is gated")
            .1
            .split_once("\nfi\n")
            .expect("the real-app tier ends")
            .0;
        let script = format!(
            r#"
set -eu
step() {{ shift; if [ "$1" = env ]; then "$@"; fi; }}
env() {{ printf '%s\n' COMMAND "$@" END; }}
GATE_TARGET=/owned/workspace
GATE_XTASK=/owned/xtask
GATE_ROOT=/owned
GATE_FLAKES=/owned/flakes
{block}
"#
        );
        let output = Command::new("bash")
            .args(["-c", &script, "real-app-gate-guard"])
            .output()
            .expect("bash runs the real-app recipe branch");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).expect("command arguments are UTF-8");
        let commands: Vec<Vec<&str>> = stdout
            .split("COMMAND\n")
            .skip(1)
            .map(|command| command.split("\nEND\n").next().unwrap().lines().collect())
            .collect();
        assert_eq!(
            commands,
            [vec![
                "CARGO_TARGET_DIR=/owned/workspace",
                "CASCADE_SCRATCH_ROOT=/owned",
                "GATE_FLAKES=/owned/flakes",
                "/owned/xtask",
                "ci-job",
                "real-app",
            ]],
            "{stdout}"
        );
    }

    /// Where a real-app test file sits: its own program, `tests/x.rs`, or a module of the crate's
    /// one program, `tests/it/x.rs`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Layout {
        Program,
        Module,
    }

    /// One top-level `|` term of a real-app filter: where the suites it selects sit, the suites,
    /// and its text.
    #[derive(Debug)]
    struct RealAppTerm<'a> {
        layout: Layout,
        suites: Vec<String>,
        text: &'a str,
    }

    /// The modules a `^…::` regex of the one program names: one name, or a group
    /// `prefix(a|b|c)`, each a plain name.
    fn module_names(pattern: &str) -> Option<Vec<String>> {
        let plain =
            |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        let names: Vec<String> = match pattern.split_once('(') {
            Some((prefix, group)) => group
                .strip_suffix(')')?
                .split('|')
                .map(|alt| format!("{prefix}{alt}"))
                .collect(),
            None => vec![pattern.to_owned()],
        };
        names.iter().all(|n| plain(n)).then_some(names)
    }

    /// The suites one `|` term of a real-app filter selects, and where they sit. A program is
    /// `binary(x)` or `binary(=x)`; modules of `it` are
    /// `binary(=it) & test(/^x::/)` or `binary(=it) & test(/^prefix(a|b)::/)`. Either may start
    /// with `package(=hylla-app) & `.
    fn real_app_suite(term: &str) -> Option<(Layout, Vec<String>)> {
        let mut term = term.trim();
        if let Some(rest) = term.strip_prefix("package(=") {
            let (package, rest) = rest.split_once(") & ")?;
            if package != "hylla-app" {
                return None;
            }
            term = rest;
        }
        if let Some(rest) = term.strip_prefix("binary(=it) & test(/^") {
            let (pattern, _) = rest.split_once("::/)")?;
            return module_names(pattern).map(|s| (Layout::Module, s));
        }
        let first = term.split(" & ").next()?;
        // `test(…)` matches test names, never a suite: a bare `test(x)` is any test whose name
        // holds x, and `test(=x)` the one test named x.
        let suite = first
            .strip_prefix("binary(")?
            .strip_suffix(')')?
            // `=` asks nextest for an exact name; the suite is the same.
            .trim_start_matches('=');
        (suite != "it" && !suite.starts_with('/'))
            .then(|| (Layout::Program, vec![suite.to_owned()]))
    }

    /// The top-level `|` terms of `filter`: a `|` inside parentheses, a regex group's too,
    /// splits nothing.
    fn top_level_terms(filter: &str) -> Vec<&str> {
        let mut terms = Vec::new();
        let (mut depth, mut start) = (0usize, 0);
        for (at, c) in filter.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                '|' if depth == 0 => {
                    terms.push(&filter[start..at]);
                    start = at + 1;
                }
                _ => {}
            }
        }
        terms.push(&filter[start..]);
        terms
    }

    /// Each top-level term of a real-app filter with the suites it selects; a term this cannot
    /// read fails.
    fn real_app_terms(filter: &str) -> Vec<RealAppTerm<'_>> {
        top_level_terms(filter)
            .into_iter()
            .map(|text| {
                let (layout, suites) = real_app_suite(text)
                    .unwrap_or_else(|| panic!("an unknown filter term {text:?} in {filter}"));
                RealAppTerm {
                    layout,
                    suites,
                    text: text.trim(),
                }
            })
            .collect()
    }

    /// Whether `term` leaves out the test `name` of `suite`. nextest's `test(=…)` matches a whole
    /// name: a program's test is named `name`, a module's `suite::name`, so each form counts
    /// only in its own layout.
    fn leaves_out(term: &RealAppTerm<'_>, suite: &str, name: &str) -> bool {
        let full = match term.layout {
            Layout::Program => name.to_owned(),
            Layout::Module => format!("{suite}::{name}"),
        };
        term.suites.iter().any(|s| s == suite)
            && term.text.contains(&format!(" & not test(={full})"))
    }

    /// Both forms of a suite's term read as the same suite, each in its layout.
    #[test]
    fn a_real_app_term_reads_as_its_suite_in_either_layout() {
        let one = |s: &str| vec![s.to_owned()];
        for (term, layout, suites) in [
            ("binary(real_app_x)", Layout::Program, one("real_app_x")),
            ("binary(=real_app_x)", Layout::Program, one("real_app_x")),
            (
                "binary(=it) & test(/^real_app_x::/)",
                Layout::Module,
                one("real_app_x"),
            ),
            (
                "binary(real_app_x) & not test(=t)",
                Layout::Program,
                one("real_app_x"),
            ),
            (
                "binary(=it) & test(/^real_app_x::/) & not test(=real_app_x::t)",
                Layout::Module,
                one("real_app_x"),
            ),
            (
                "package(=hylla-app) & binary(=it) & test(/^real_app_x::/)",
                Layout::Module,
                one("real_app_x"),
            ),
            (
                "package(=hylla-app) & binary(=it) & test(/^real_app_(a|b|c)::/)",
                Layout::Module,
                vec![
                    "real_app_a".into(),
                    "real_app_b".into(),
                    "real_app_c".into(),
                ],
            ),
        ] {
            assert_eq!(real_app_suite(term), Some((layout, suites)), "{term}");
        }
        for term in [
            "binary(=it)",
            "test(real_app_x)",
            "test(=real_app_x)",
            "binary(=it) & test(real_app_x)",
            "kind(lib)",
            "package(=hylla-mobile) & binary(=it) & test(/^real_app_x::/)",
            "binary(=it) & test(/^real_app_(a|b c)::/)",
            "binary(=it) & test(/^real_app_.*::/)",
        ] {
            assert_eq!(real_app_suite(term), None, "{term}");
        }
        let terms =
            real_app_terms("binary(=it) & test(/^real_app_x::/) & not test(=real_app_x::t)");
        assert!(leaves_out(&terms[0], "real_app_x", "t"));
        assert!(!leaves_out(&terms[0], "real_app_x", "u"));
    }

    /// A short exclusion in a module's term matches no test, and a full one in a program's term
    /// neither: each leaves the test in.
    #[test]
    fn an_exclusion_counts_only_in_its_own_layout() {
        let skipped = "real_app_quit_at_once_keeps_a_burst_of_stored_writes";
        let short_in_module =
            format!("binary(=it) & test(/^real_app_board_specs::/) & not test(={skipped})");
        let full_in_program =
            format!("binary(real_app_board_specs) & not test(=real_app_board_specs::{skipped})");
        for filter in [&short_in_module, &full_in_program] {
            let board = board_specs_term(filter);
            assert!(
                !leaves_out(&board, "real_app_board_specs", skipped),
                "{filter}"
            );
        }
        let program = format!("binary(real_app_board_specs) & not test(={skipped})");
        let terms = real_app_terms(&program);
        assert!(leaves_out(&terms[0], "real_app_board_specs", skipped));
    }

    /// The real-app filter reads without a panic, as modules of `it` only: its group regex names
    /// each suite, and only the board term leaves tests out.
    #[test]
    fn the_real_app_filter_reads_as_modules_of_the_one_program() {
        let terms = real_app_terms(REAL_APP_FILTER);
        assert!(
            terms.iter().all(|t| t.layout == Layout::Module),
            "{terms:?}"
        );
        let whole = terms
            .iter()
            .find(|t| selects_whole(t))
            .expect("a whole-suite term");
        for suite in [
            "real_app_files",
            "real_app_card_drop",
            "real_app_card_drop_entropy",
            "real_app_parked_frames",
        ] {
            assert!(
                whole.suites.iter().any(|s| s == suite),
                "{suite}: {whole:?}"
            );
        }
        assert!(!leaves_out(
            whole,
            "real_app_files",
            "real_app_links_pass_against_the_real_desktop"
        ));
    }

    /// Whether `term` runs each of its suites whole: one `binary(…)` of a program, or one
    /// module regex of `it`, with no other condition after it.
    fn selects_whole(term: &RealAppTerm<'_>) -> bool {
        let text = term
            .text
            .strip_prefix("package(=hylla-app) & ")
            .unwrap_or(term.text);
        match term.layout {
            Layout::Program => text.starts_with("binary(") && !text.contains(" & "),
            Layout::Module => text
                .strip_prefix("binary(=it) & test(/^")
                .and_then(|rest| rest.split_once("::/)"))
                .is_some_and(|(_, after)| after.trim().is_empty()),
        }
    }

    /// Whether `filter` runs `suite` whole, in either layout.
    fn runs_whole(filter: &str, suite: &str) -> bool {
        real_app_terms(filter)
            .iter()
            .any(|t| selects_whole(t) && t.suites.iter().any(|s| s == suite))
    }

    /// The control on the two whole-suite checks: a term with another condition, or a fuzzy
    /// `test(…)`, does not run its suite whole.
    #[test]
    fn a_suite_with_another_condition_is_not_run_whole() {
        for filter in [
            "binary(real_app_x)",
            "binary(=real_app_x)",
            "package(=hylla-app) & binary(=it) & test(/^real_app_(x|y)::/)",
        ] {
            assert!(runs_whole(filter, "real_app_x"), "{filter}");
        }
        for filter in [
            "binary(real_app_x) & not test(=t)",
            "binary(real_app_x) & test(=t)",
            "binary(=it) & test(/^real_app_x::/) & not test(=real_app_x::t)",
        ] {
            assert!(!runs_whole(filter, "real_app_x"), "{filter}");
        }
    }

    /// The real-app filter runs the card-text suite whole.
    #[test]
    fn the_real_app_filter_runs_the_card_text_binary() {
        assert!(
            runs_whole(REAL_APP_FILTER, "real_app_card_text"),
            "the real-app filter leaves out real_app_card_text: {REAL_APP_FILTER}"
        );
    }

    /// The board specs' term, or what is wrong. A program's term must start with `binary(…)`:
    /// a fuzzy `test(…)` matches by test name, so it is not the suite's term.
    fn find_board_specs_term(filter: &str) -> Result<RealAppTerm<'_>, String> {
        real_app_terms(filter)
            .into_iter()
            .find(|t| {
                let text = t.text.trim();
                let text = text.strip_prefix("package(=hylla-app) & ").unwrap_or(text);
                t.suites.iter().any(|s| s == "real_app_board_specs")
                    && (t.layout == Layout::Module || text.starts_with("binary("))
            })
            .ok_or_else(|| {
                format!(
                    "no `binary(real_app_board_specs)` or `it` module term for the board suite in {filter}"
                )
            })
    }

    /// The board specs' term.
    fn board_specs_term(filter: &str) -> RealAppTerm<'_> {
        find_board_specs_term(filter).unwrap_or_else(|p| panic!("{p}"))
    }

    /// The control on the board suite's term: a fuzzy `test(…)` naming the suite is not it.
    #[test]
    fn a_fuzzy_test_term_is_not_the_board_suite() {
        let skipped = "real_app_quit_at_once_keeps_a_burst_of_stored_writes";
        let filter =
            format!("package(=hylla-app) & test(=real_app_board_specs) & not test(={skipped})");
        // `test(=x)` is the one test named x: no suite's term at all.
        assert_eq!(real_app_suite(&filter), None, "{filter}");
        for filter in [
            format!("binary(real_app_board_specs) & not test(={skipped})"),
            format!("package(=hylla-app) & binary(=real_app_board_specs) & not test(={skipped})"),
            format!(
                "binary(=it) & test(/^real_app_board_specs::/) & not test(=real_app_board_specs::{skipped})"
            ),
        ] {
            assert!(find_board_specs_term(&filter).is_ok(), "{filter}");
        }
    }

    #[test]
    fn the_real_app_filter_does_not_repeat_cases_in_the_board_suite() {
        let board = board_specs_term(REAL_APP_FILTER);
        for diagnostic in [
            "real_app_board_column_readiness_passes_against_the_real_desktop",
            "real_app_links_pass_against_the_real_desktop",
            "real_app_links_show_more_passes_against_the_real_desktop",
        ] {
            assert!(
                leaves_out(&board, "real_app_board_specs", diagnostic),
                "the full board suite already runs this diagnostic's cases: {diagnostic}; {}",
                board.text
            );
        }
    }

    /// The real-app tier runs `#[ignore]`d tests on purpose, so a declared skip in a suite it
    /// selects stays out only by name in the filter.
    #[test]
    fn the_real_app_filter_leaves_out_each_declared_skip() {
        let board = board_specs_term(REAL_APP_FILTER);
        let skipped = "real_app_quit_at_once_keeps_a_burst_of_stored_writes";
        assert!(
            leaves_out(&board, "real_app_board_specs", skipped),
            "a declared skip the tier would still run: {skipped}; {}",
            board.text
        );
        assert!(
            !board
                .text
                .contains("real_app_quit_at_once_keeps_a_draft_box_on_this_device"),
            "the recovery-store quit proof must run: {}",
            board.text
        );
    }

    #[test]
    fn the_real_app_filter_runs_the_exit_failure_visual_binary() {
        assert!(
            runs_whole(REAL_APP_FILTER, "real_app_exit_failure_visual"),
            "the exit-failure visual tests must run: {REAL_APP_FILTER}"
        );
    }

    /// Real-app suites no gate runs, each with why. A suite left out of the tier goes stale
    /// unseen, so a new one fails the test below until it joins the filter or this list.
    const REAL_APP_OUTSIDE_THE_GATE: &[(&str, &str)] = &[
        (
            "real_app_ipc",
            "it wants a real corpus, which the gate does not provide",
        ),
        ("real_app_board", "not yet chosen for the tier"),
        (
            "real_app_asset_frames",
            "diagnostic for the partial asset fix only; the full repair must require this suite",
        ),
        (
            "real_app_phone_smoke",
            "opt-in: it wants an owned, booted simulator and a person driving the phone",
        ),
    ];

    /// The `real_app_*` suites under `tests`, each with where it sits: `tests/x.rs` or
    /// `tests/x/main.rs` a program, `tests/it/x.rs` or `tests/it/x/mod.rs` a module of `it` when
    /// `tests/it/main.rs` declares it, as cargo compiles no other. A suite in both is a half-done
    /// move, named in the problems.
    fn real_app_suites_found(tests: &Path) -> (BTreeMap<String, Layout>, Vec<String>) {
        let mut found = BTreeMap::new();
        let mut problems = Vec::new();
        let one = tests.join("it");
        let main = std::fs::read_to_string(one.join("main.rs")).ok();
        for (dir, layout) in [(tests, Layout::Program), (one.as_path(), Layout::Module)] {
            if !dir.is_dir() {
                continue;
            }
            for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let suite = match name.strip_suffix(".rs") {
                    Some(stem) if path.is_file() => stem.to_owned(),
                    None if layout == Layout::Module && path.join("mod.rs").is_file() => name,
                    None if layout == Layout::Program && path.join("main.rs").is_file() => name,
                    _ => continue,
                };
                if !suite.starts_with("real_app_") {
                    continue;
                }
                if layout == Layout::Module
                    && !main
                        .as_deref()
                        .is_some_and(|m| crate::module_lines::declares(m, &suite))
                {
                    continue;
                }
                if found.insert(suite.clone(), layout).is_some() {
                    problems.push(format!(
                        "{suite} is in both {} and {}: a half-done move",
                        tests.display(),
                        one.display()
                    ));
                }
            }
        }
        (found, problems)
    }

    /// What is wrong between `filter` and the `real_app_*` suites under `tests`: each suite is
    /// in the filter, in the form its place asks for, or in `outside`, never both; and each name
    /// either holds is a suite there.
    fn real_app_suite_problems(
        filter: &str,
        tests: &Path,
        outside: &[(&str, &str)],
    ) -> Vec<String> {
        let (found, mut problems) = real_app_suites_found(tests);
        let named: Vec<(String, Layout)> = real_app_terms(filter)
            .into_iter()
            .flat_map(|t| t.suites.into_iter().map(move |s| (s, t.layout)))
            .collect();
        for (suite, layout) in &found {
            let in_filter = named.iter().any(|(s, _)| s == suite);
            let listed = outside.iter().any(|(name, _)| name == suite);
            if in_filter == listed {
                problems.push(format!(
                    "{suite}: in the filter {in_filter}, listed outside the gate {listed}; \
                     add it to REAL_APP_FILTER in xtask/src/gate_map.rs or to REAL_APP_OUTSIDE_THE_GATE"
                ));
            }
            for (_, wrong) in named.iter().filter(|(s, l)| s == suite && l != layout) {
                problems.push(format!(
                    "{suite} is a {layout:?} in {} but the filter names it as a {wrong:?}: \
                     nextest would select nothing",
                    tests.display()
                ));
            }
        }
        for name in named
            .iter()
            .map(|(s, _)| s.as_str())
            .chain(outside.iter().map(|(n, _)| *n))
        {
            if !found.contains_key(name) {
                problems.push(format!(
                    "{name} is named but no such suite exists in {}",
                    tests.display()
                ));
            }
        }
        problems
    }

    /// The real-app filter names every `app/src-tauri/tests/real_app_*.rs` program or
    /// `app/src-tauri/tests/it/real_app_*.rs` module, in its form, or the suite is in
    /// `REAL_APP_OUTSIDE_THE_GATE`; never both.
    #[test]
    fn the_real_app_filter_names_every_real_app_suite() {
        let dir = root().join("app/src-tauri/tests");
        let (found, _) = real_app_suites_found(&dir);
        assert!(
            found.contains_key("real_app_terminal_paste"),
            "no real-app suites read from {}: {found:?}",
            dir.display()
        );
        let problems = real_app_suite_problems(REAL_APP_FILTER, &dir, REAL_APP_OUTSIDE_THE_GATE);
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// A suite moved into `it` while the filter keeps its program form is named, and so are a
    /// module form for a program, a suite in both places, and a group naming a missing module. A
    /// module `tests/it/main.rs` does not declare is no suite.
    #[test]
    fn a_real_app_term_in_the_wrong_layout_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let tests = dir.path();
        let write = |rel: &str, text: &str| {
            let path = tests.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let put = |rel: &str| write(rel, "");
        put("real_app_files.rs");
        put("it/real_app_card_text.rs");
        put("it/real_app_board_specs/mod.rs");
        put("it/real_app_undeclared.rs");
        // With no `main.rs`, cargo builds no `it`, so no module of it is a suite.
        let (found, _) = real_app_suites_found(tests);
        assert_eq!(found.keys().collect::<Vec<_>>(), ["real_app_files"]);
        write(
            "it/main.rs",
            "mod common;\n#[cfg(test)] pub mod real_app_card_text; // the card text\npub(crate) mod real_app_board_specs;\n// mod real_app_undeclared;\n",
        );
        let (found, _) = real_app_suites_found(tests);
        assert!(!found.contains_key("real_app_undeclared"), "{found:?}");
        assert_eq!(found.get("real_app_card_text"), Some(&Layout::Module));
        assert_eq!(found.get("real_app_board_specs"), Some(&Layout::Module));
        let good =
            "binary(real_app_files) | binary(=it) & test(/^real_app_(card_text|board_specs)::/)";
        assert_eq!(
            real_app_suite_problems(good, tests, &[]),
            Vec::<String>::new()
        );
        for (bad, why) in [
            (
                "binary(real_app_files) | binary(=real_app_card_text) \
                 | binary(=it) & test(/^real_app_board_specs::/)",
                "real_app_card_text is a Module",
            ),
            (
                "binary(=it) & test(/^real_app_(files|card_text|board_specs)::/)",
                "real_app_files is a Program",
            ),
            (
                "binary(real_app_files) | binary(=it) & test(/^real_app_(card_text|board_specs|gone)::/)",
                "real_app_gone is named but no such suite exists",
            ),
        ] {
            let problems = real_app_suite_problems(bad, tests, &[]);
            assert!(
                problems.iter().any(|p| p.contains(why)),
                "{bad}: {problems:?}"
            );
        }
        put("it/real_app_files.rs");
        assert!(real_app_suite_problems(good, tests, &[]).is_empty());
        write(
            "it/main.rs",
            "mod real_app_card_text;\nmod real_app_board_specs;\nmod real_app_files;\n",
        );
        let problems = real_app_suite_problems(good, tests, &[]);
        assert!(
            problems
                .iter()
                .any(|p| p.contains("real_app_files is in both")),
            "{problems:?}"
        );
        // A program may be a folder with its own `main.rs`.
        put("real_app_folder/main.rs");
        let (found, _) = real_app_suites_found(tests);
        assert_eq!(found.get("real_app_folder"), Some(&Layout::Program));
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
        // xtask's tests read the recipe, so it is gate configuration, not prose.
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

    /// Every `READS` row names a read the scan sees: a row whose reader reads no such file routes a
    /// change to tests that do not look at it, and claims a coupling the code does not have. The
    /// scan does not follow a path joined to the workspace root, so those reads are listed here.
    #[test]
    fn every_reads_row_is_a_read_the_scan_sees() {
        const FROM_THE_WORKSPACE_ROOT: &[(&str, &str)] = &[
            (
                "crates/hylla-test-support/",
                "app/tests/e2e/fixtures/embedding-declaration.json",
            ),
            (
                "crates/hylla-work/",
                "app/src/modules/markdown/plain-words-vectors.json",
            ),
        ];
        let pkgs = real();
        let seen: BTreeSet<(String, String)> = scanned_reads(&pkgs)
            .into_iter()
            .map(|r| (pkgs.0[r.reader].dir.clone(), r.target))
            .collect();
        let stale: Vec<&(&str, &str)> = READS
            .iter()
            .filter(|(dir, target)| !seen.contains(&((*dir).to_owned(), (*target).to_owned())))
            .filter(|row| !FROM_THE_WORKSPACE_ROOT.contains(row))
            .collect();
        assert!(stale.is_empty(), "READS rows no read backs: {stale:#?}");
        // A row the scan cannot see is still a real read: a READS row whose file name its
        // reader's sources name.
        for row in FROM_THE_WORKSPACE_ROOT {
            let (dir, target) = row;
            assert!(READS.contains(row), "{row:?} is no READS row");
            let name = target.rsplit('/').next().unwrap();
            let mut sources = Vec::new();
            rs_files(&root().join(dir), &mut sources);
            assert!(
                sources.iter().any(|f| std::fs::read_to_string(f)
                    .unwrap_or_else(|e| panic!("{}: {e}", f.display()))
                    .contains(name)),
                "{dir}: no source names {name}"
            );
        }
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

    /// The control on the stale-row check: an `UNROUTED_READS` row whose read the map routes is
    /// named stale. A scratch table declares the first read the map routes, so the control rests
    /// on no row of the real table.
    #[test]
    fn an_unrouted_reads_row_the_map_routes_is_named_stale() {
        let pkgs = real();
        let r = scanned_reads(&pkgs)
            .into_iter()
            .find(|r| {
                let file = r.at.rsplit_once(':').unwrap().0;
                pkgs.0[r.reader].dir != "xtask/"
                    && !UNROUTED_READS
                        .iter()
                        .any(|(f, t, _)| *f == file && *t == r.target)
            })
            .expect("a read the map routes");
        let file = r.at.rsplit_once(':').unwrap().0;
        let declared = [(file, r.target.as_str(), "the control's scratch row")];
        let (_, problems) = unrouted_with(&pkgs, READS, &declared);
        assert!(
            problems.iter().any(|p| {
                p.contains(&format!("reads {},", r.target))
                    && p.ends_with("is routed now: drop the row")
            }),
            "{}: {problems:#?}",
            r.at
        );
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
            let plan = plan_with(
                &pkgs,
                std::slice::from_ref(&r.target),
                &[],
                &RootDelta::unknown("not compared"),
                None,
                Target::Local,
            );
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
        /// A file, or a folder with its trailing `/`.
        target: String,
        /// The tracked files a change to which changes what the read sees.
        files: Vec<String>,
        compiled: bool,
        /// Seen only by the reader's own tests: in its `tests/` or after its first `#[cfg(test)]`.
        test_only: bool,
    }

    /// `(reads checked, reads a change would not route to their reader)`.
    fn unrouted(pkgs: &Packages, table: &Reads) -> (usize, Vec<String>) {
        unrouted_with(pkgs, table, UNROUTED_READS)
    }

    /// [`unrouted`], with `declared` as the table of reads the map leaves unrouted.
    fn unrouted_with(
        pkgs: &Packages,
        table: &Reads,
        declared_rows: &[(&str, &str, &str)],
    ) -> (usize, Vec<String>) {
        let mut problems = Vec::new();
        let mut seen = 0;
        for r in scanned_reads(pkgs) {
            seen += 1;
            let i = r.reader;
            let p = &pkgs.0[i];
            let file = r.at.rsplit_once(':').unwrap().0;
            let declared = declared_rows
                .iter()
                .any(|(f, t, _)| *f == file && *t == r.target);
            if p.dir == "xtask/" {
                // The gate-tests tier runs xtask's suite for every change that is neither prose
                // nor front end, which run no cargo test, and `ci-job changed`'s test job
                // runs only the packages the map reaches. So a front-end file xtask's TESTS read is
                // not re-read on a front-end-only change; a check that must hold on one belongs in
                // `ci-job lint`, which runs for every change that is not prose (as
                // `ci_job::e2e_parity_problems` and `ts_imports::tree_problems` do).
                continue;
            }
            // A test-only read reaches the reader alone; anything else, and every compiled-in
            // read, reaches its dependents too.
            let test_only = r.test_only && !r.compiled;
            let routed = |file: &String| {
                let plan = plan_with(
                    pkgs,
                    std::slice::from_ref(file),
                    table,
                    &RootDelta::unknown("not compared"),
                    None,
                    Target::Local,
                );
                plan.everything.is_some()
                    || if test_only {
                        plan.reached.contains(&i)
                    } else {
                        pkgs.dependents_closure(&BTreeSet::from([i]))
                            .is_subset(&plan.reached)
                    }
            };
            let unrouted_file = r.files.iter().find(|f| !routed(f));
            if declared {
                // A row the map now routes would go on excusing the read.
                if unrouted_file.is_none() {
                    problems.push(format!(
                        "{} reads {}, and every change to it selects {}: its UNROUTED_READS row \
                         (xtask/src/gate_map.rs) is routed now: drop the row",
                        r.at, r.target, p.name
                    ));
                }
            } else if let Some(file) = unrouted_file {
                problems.push(format!(
                    "{} ({}) reads {}, and a change to {} does not select {}",
                    r.at,
                    if test_only {
                        "in its tests"
                    } else {
                        "for its dependents too"
                    },
                    r.target,
                    if *file == r.target { "it" } else { file },
                    p.name
                ));
            }
        }
        (seen, problems)
    }

    /// Every read out of a package that names a tracked file or a folder that holds one, found in
    /// source, less the literals `NOT_READS` names.
    fn scanned_reads(pkgs: &Packages) -> Vec<ScannedRead> {
        scanned_reads_less(pkgs, NOT_READS)
    }

    fn scanned_reads_less(pkgs: &Packages, not_reads: &[(&str, &str, &str)]) -> Vec<ScannedRead> {
        let root = root();
        let tracked: BTreeSet<String> = ci_job::git(&root, &["ls-files"])
            .unwrap()
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        // Each folder that holds a tracked file, with its trailing `/`: a test that walks one reads
        // every file under it.
        let folders: BTreeSet<String> = tracked
            .iter()
            .flat_map(|f| f.match_indices('/').map(move |(at, _)| f[..=at].to_owned()))
            .collect();
        let under = |folder: &str| -> Vec<String> {
            tracked
                .iter()
                .filter(|f| f.starts_with(folder))
                .cloned()
                .collect()
        };
        let line_of = |src: &str, pos: usize| src[..pos].matches('\n').count() + 1;
        let mut out = Vec::new();
        for (i, p) in pkgs.0.iter().enumerate() {
            let dirs = BTreeSet::from([p.dir.clone()]);
            let mut reads: Vec<(String, String, bool)> =
                ci_job::tests::out_of_tree_reads(&root, &dirs)
                    .into_iter()
                    .inspect(|r| {
                        assert!(
                            r.resolved,
                            "{}: a path from CARGO_MANIFEST_DIR the scan cannot follow",
                            r.at
                        );
                    })
                    .map(|r| (r.at, r.target, r.compiled))
                    .collect();
            // A read that resolves to a directory joins the rest of its path at run time; the
            // literals in that file naming tracked files are what it reads.
            let wide: BTreeSet<String> = reads
                .iter()
                .filter(|(_, t, _)| root.join(t).is_dir())
                .map(|(at, _, _)| at.split(':').next().unwrap().to_owned())
                .collect();
            for (_, target, _) in &mut reads {
                if folders.contains(&format!("{target}/")) {
                    target.push('/');
                }
            }
            for file in &wide {
                let src = std::fs::read_to_string(root.join(file)).unwrap();
                for (pos, lit) in ci_job::tests::string_literals(&src) {
                    let folder = format!("{}/", lit.trim_end_matches('/'));
                    let target = if tracked.contains(&lit) {
                        lit
                    } else if folders.contains(&folder) {
                        folder
                    } else {
                        continue;
                    };
                    if !target.starts_with(&p.dir) {
                        reads.push((format!("{file}:{}", line_of(&src, pos)), target, false));
                    }
                }
            }
            for (at, target, compiled) in reads {
                let files = if folders.contains(&target) {
                    under(&target)
                } else if tracked.contains(&target) {
                    vec![target.clone()]
                } else {
                    continue;
                };
                let (file, line) = at.rsplit_once(':').unwrap();
                if not_reads.iter().any(|(f, t, _)| *f == file && *t == target) {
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
                    files,
                    compiled,
                    test_only,
                });
            }
        }
        out
    }

    /// Literals the scan finds that name a tracked file or folder the source never reads from the
    /// tree, or reads only where another rule routes that read; such a row's why names the rule.
    const NOT_READS: &[(&str, &str, &str)] = &[
        (
            "crates/hylla-ingest/src/surfaces/lockfile.rs",
            "app/src-tauri/",
            "a folder the tests make in a temp repository",
        ),
        (
            "crates/hylla-harness/src/rundir.rs",
            "crates/hylla-mcp/",
            "a dependency path the test looks for in its own manifest",
        ),
        (
            "app/src-tauri/src/modules/pty/daemon.rs",
            "app/",
            "the bytes a test writes into a stand-in program file",
        ),
        (
            "mobile/src-tauri/src/markup_contract.rs",
            "app/",
            "the folder the phone's contract spec runs vitest in: the spec, its imports and \
             vitest's config select this crate through the contract map",
        ),
        (
            "crates/hylla-ingest/src/surfaces/lockfile.rs",
            "app/src-tauri/Cargo.lock",
            "a path shape inside a temp repository the test builds",
        ),
        (
            "crates/hylla-ingest/src/surfaces/lockfile.rs",
            ".gitignore",
            "a file the tests write into a temp repository",
        ),
        (
            "crates/hylla-ingest/src/pipeline.rs",
            "README.md",
            "a file the tests write into a temp repository",
        ),
        (
            "crates/hylla-ingest/src/pipeline.rs",
            ".gitignore",
            "a file the tests write into a temp repository",
        ),
    ];

    /// Reads the scan finds that the map does not route to their reader, each with why. Each is a
    /// hole in the gate, held here so that a new one cannot join it unnamed.
    const UNROUTED_READS: &[(&str, &str, &str)] = &[(
        "app/src-tauri/tests/it/shipped_commands.rs",
        "app/src/",
        SHIPPED_COMMANDS_WALK,
    )];
    const SHIPPED_COMMANDS_WALK: &str = "the desktop's shipped-command lock walks the front end for \
        the commands it invokes; routed, every front-end change would run the desktop crate's tests";

    /// Every `NOT_READS` and `UNROUTED_READS` row is a literal the scan finds: a row it no longer
    /// finds would excuse a read written there later.
    #[test]
    fn every_not_reads_row_is_a_literal_the_scan_sees() {
        let pkgs = real();
        let seen: BTreeSet<(String, String)> = scanned_reads_less(&pkgs, &[])
            .into_iter()
            .map(|r| (r.at.rsplit_once(':').unwrap().0.to_owned(), r.target))
            .collect();
        for (table, rows) in [("NOT_READS", NOT_READS), ("UNROUTED_READS", UNROUTED_READS)] {
            for (file, target, _) in rows {
                assert!(
                    seen.contains(&((*file).to_owned(), (*target).to_owned())),
                    "({file}, {target}) is no literal the scan sees: drop its {table} row \
                     (xtask/src/gate_map.rs)"
                );
            }
        }
    }

    /// One map: every `ci-job` job is either selected by the map or named as not selected, never
    /// both, and every tier either selects a job or is named as local only. A job or a tier
    /// added without a place here is red.
    #[test]
    fn every_ci_job_and_every_tier_has_one_place_in_the_map() {
        let mapped: BTreeSet<&str> = mapped_jobs().into_iter().collect();
        assert_eq!(
            mapped.len(),
            TIER_JOBS.len() + PATH_JOBS.len(),
            "a job mapped twice"
        );
        let unmapped: BTreeSet<&str> = NOT_MAPPED.iter().map(|(j, _)| *j).collect();
        let jobs: BTreeSet<&str> = ci_job::JOBS.iter().map(|j| j.name).collect();
        assert!(mapped.is_disjoint(&unmapped), "{mapped:?} vs {unmapped:?}");
        let all: BTreeSet<&str> = mapped.union(&unmapped).copied().collect();
        assert_eq!(
            all, jobs,
            "TIER_JOBS + PATH_JOBS + NOT_MAPPED against ci_job::JOBS"
        );
        for j in &mapped {
            let job = ci_job::job(j).unwrap();
            assert!(job.per_push, "{j} is selected per change but not per push");
        }
        for t in Tier::ALL {
            let carried = TIER_JOBS.iter().filter(|(_, ts)| ts.contains(&t)).count();
            let local = LOCAL_ONLY.iter().filter(|(l, _)| *l == t).count();
            assert_eq!(
                carried + local,
                1,
                "{} has {carried} job and {local} local places",
                t.name()
            );
        }
    }

    #[test]
    fn full_mac_jobs_belong_to_nightly_not_the_pull_request_gate() {
        let hosted = std::fs::read_to_string(root().join(HOSTED_GATE_WORKFLOW)).unwrap();
        let nightly = std::fs::read_to_string(root().join(".github/workflows/nightly.yml")).unwrap();
        for job in ["mac-crates", "mac-tauri"] {
            let header = format!("\n    {job}:\n");
            assert_eq!(nightly.matches(&header).count(), 1, "nightly owns {job}");
            assert!(!hosted.contains(&header), "PR gate still runs {job}");
        }
    }

    /// The `mac-crates` test step, in the hosted gate and in the nightly, runs every package it
    /// names as [`TEST_PARTITIONS`] hashed partitions one after another: nextest's run ceiling is
    /// per run, and one run of every macOS package outlasts it. A red partition stops none after it.
    #[test]
    fn the_mac_test_step_runs_every_partition_of_test_partitions() {
        for workflow in [HOSTED_GATE_WORKFLOW, ".github/workflows/nightly.yml"] {
            let yml = std::fs::read_to_string(root().join(workflow)).unwrap();
            let (_, job) = yml
                .split_once("\n    mac-crates:\n")
                .unwrap_or_else(|| panic!("{workflow} has a mac-crates job"));
            let end = job
                .match_indices("\n    ")
                .map(|(at, _)| at)
                .find(|at| !job[at + 5..].starts_with([' ', '#']))
                .unwrap_or(job.len());
            let job = &job[..end];
            let (_, step) = job
                .split_once("- name: Tests\n")
                .unwrap_or_else(|| panic!("{workflow}'s mac-crates job has a Tests step"));
            let step = step.split("\n            - name: ").next().unwrap();
            let count = format!("PARTITIONS: {TEST_PARTITIONS}\n");
            for want in [
                count.as_str(),
                r#"for part in $(seq 1 "$PARTITIONS"); do"#,
                r#"--partition "hash:$part/$PARTITIONS""#,
                "--no-fail-fast || failed=1",
                r#"exit "$failed""#,
            ] {
                assert!(
                    step.contains(want),
                    "{workflow}'s mac Tests step lacks {want:?}"
                );
            }
            assert_eq!(
                step.matches("cargo nextest run").count(),
                1,
                "{workflow}'s mac Tests step runs nextest only inside its partition loop"
            );
        }
    }

    /// `GITHUB_JOBS` is what `.github/workflows/ci.yml` runs: the same job ids, each mirroring a
    /// real `ci-job` job, and none of them a job the map selects, so no tier is left to GitHub.
    #[test]
    fn the_github_jobs_are_the_workflows_jobs() {
        let yml = std::fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
        let (_, jobs) = yml
            .split_once("\njobs:\n")
            .expect("ci.yml has a jobs: block");
        let ids: BTreeSet<&str> = jobs
            .lines()
            .filter(|l| l.starts_with("    ") && !l.starts_with("     ") && l.ends_with(':'))
            .map(|l| l.trim().trim_end_matches(':'))
            .collect();
        let named: BTreeSet<&str> = GITHUB_JOBS.iter().map(|(j, _, _)| *j).collect();
        assert_eq!(ids, named, "the jobs in ci.yml against GITHUB_JOBS");
        let mapped: BTreeSet<&str> = mapped_jobs().into_iter().collect();
        for (job, mirrors, _) in GITHUB_JOBS {
            assert!(
                ci_job::job(mirrors).is_some(),
                "{job} mirrors no ci-job job {mirrors}"
            );
            assert!(
                !mapped.contains(job),
                "{job} is a GitHub job the map selects"
            );
        }
    }

    /// A heavy tier a `ci-job` job carries is skipped in the recipe and named as that job's, in
    /// `ci-job changed` or, for a job no round runs, in the nightly; `--heavy` brings it back; a
    /// heavy tier no job carries stays in the recipe.
    #[test]
    fn the_recipe_leaves_carried_heavy_tiers_to_ci_job_changed() {
        let pkgs = real();
        let p = of(&pkgs, &["app/src-tauri/src/lib.rs"]);
        let local = local_decisions(&p, &BTreeSet::new(), None);
        let of_tier = |d: &Decisions, t: Tier| d.iter().find(|(x, _)| *x == t).unwrap().1.clone();
        let tauri = of_tier(&local, Tier::TauriTest);
        assert!(
            tauri
                .as_ref()
                .is_err_and(|w| w.starts_with("left to ci-job changed (tauri-suites)")
                    && w.contains("GATE_HEAVY=tauri-test")),
            "{tauri:?}"
        );
        assert!(
            of_tier(&local, Tier::TauriClippy).is_ok(),
            "clippy stays local"
        );
        assert!(
            of_tier(&local, Tier::RealApp).is_ok(),
            "no ci-job job carries real-app"
        );
        assert!(
            of_tier(&p.decisions, Tier::TauriTest).is_ok(),
            "the map still selects it"
        );
        let asked = local_decisions(&p, &parse_heavy("tauri-test").unwrap(), None);
        assert!(of_tier(&asked, Tier::TauriTest).is_ok());
        let all = local_decisions(&p, &parse_heavy("all").unwrap(), None);
        for t in HEAVY {
            assert!(of_tier(&all, *t).is_ok(), "{}", t.name());
        }
        assert!(
            parse_heavy("clippy").is_err(),
            "only a heavy tier may be asked for"
        );
        // A foundation change leaves its ratchet to ci-job changed's test job.
        let f = local_decisions(
            &of(&pkgs, &["crates/hylla-foundation/src/lib.rs"]),
            &BTreeSet::new(),
            None,
        );
        assert!(of_tier(&f, Tier::Foundation).is_err());
        assert!(of_tier(&f, Tier::Tests).is_ok() || of_tier(&f, Tier::GateTests).is_ok());
        // The e2e tier is the nightly's; real-app needs the macOS desktop
        // app, so it stays in the recipe and says why.
        let fe = local_decisions(
            &of(&pkgs, &["app/src/lib/hylla/transport.ts"]),
            &BTreeSet::new(),
            None,
        );
        let e2e = of_tier(&fe, Tier::E2e);
        assert!(
            e2e.as_ref()
                .is_err_and(|w| w.starts_with("left to ci-job e2e by name and in ci-job nightly")),
            "{e2e:?}"
        );
        // ci-job e2e runs one project, so the skip says where the rest runs.
        assert!(
            e2e.as_ref()
                .is_err_and(|w| w.contains(ci_job::E2E_PR_PROJECT)
                    && w.contains(ci_job::E2E_FULL)
                    && w.contains("locally once per batch")),
            "{e2e:?}"
        );
        let real = of_tier(&fe, Tier::RealApp);
        assert!(
            real.as_ref().is_ok_and(|w| w.contains(REAL_APP_LOCAL)),
            "{real:?}"
        );
        assert_eq!(tier_job(Tier::RealApp), None);
        assert!(LOCAL_ONLY.iter().any(|(t, _)| *t == Tier::RealApp));
        // Every heavy tier skipped in the recipe has a ci-job job that carries it.
        for t in HEAVY {
            if tier_job(*t).is_none() {
                assert!(LOCAL_ONLY.iter().any(|(l, _)| l == t), "{}", t.name());
            }
        }
        // No skip leaves a tier to hosted CI.
        for d in [&local, &f, &fe] {
            for (t, r) in d.iter() {
                let left = r.as_ref().is_err_and(|w| w.contains("pull request's CI"));
                assert!(!left, "{}: {r:?}", t.name());
            }
        }
    }

    fn mapped_jobs() -> Vec<&'static str> {
        TIER_JOBS
            .iter()
            .map(|(job, _)| *job)
            .chain(PATH_JOBS.iter().map(|job| job.job))
            .collect()
    }

    fn outputs(pkgs: &Packages, p: &Plan) -> BTreeMap<String, String> {
        outputs_by(pkgs, p, &MacRule::Every)
    }

    fn outputs_by(pkgs: &Packages, p: &Plan, rule: &MacRule) -> BTreeMap<String, String> {
        github_output(&root(), pkgs, p, rule)
            .unwrap()
            .into_iter()
            .map(|l| {
                let (k, v) = l.split_once('=').unwrap();
                (k.to_owned(), v.to_owned())
            })
            .collect()
    }

    /// `--github-output` names every job the hosted plan selects, keyed with underscores, and the
    /// test packages.
    #[test]
    fn the_github_output_names_every_mapped_job_and_the_test_packages() {
        let pkgs = real();
        let of = |pkgs: &Packages, files: &[&str]| {
            let files: Vec<String> = files.iter().map(|s| (*s).to_owned()).collect();
            plan_with(
                pkgs,
                &files,
                READS,
                &RootDelta::unknown("no base"),
                None,
                Target::Hosted,
            )
        };
        for path in [
            "docs/notes.md",
            ".hylla/explain/content/README.md",
            ".hylla/explain/site/option-1-learn/index.html",
        ] {
            let docs = outputs(&pkgs, &of(&pkgs, &[path]));
            for job in mapped_jobs() {
                let key = job.replace('-', "_");
                assert_eq!(
                    docs.get(&key).map(String::as_str),
                    Some("false"),
                    "{path}: {key}"
                );
            }
            assert_eq!(docs["test_packages"], "", "{path}");
            assert_eq!(docs["mac_crates"], "false", "{path}");
            assert_eq!(docs["mac_packages"], "", "{path}");
            // A blank package list is the wide split; the test job itself is skipped.
            assert_eq!(docs["test"], "false", "{path}");
            assert_eq!(docs["test_parts"], all_parts(), "{path}");
        }
        let unknown = outputs(&pkgs, &of(&pkgs, &["some/new/file"]));
        assert!(
            mapped_jobs()
                .iter()
                .all(|j| unknown[&j.replace('-', "_")] == "true"),
            "{unknown:?}"
        );
        assert_eq!(unknown["test_packages"], "--workspace");
        assert_eq!(
            unknown["frontend_selection"],
            r#"{"app":"full","mobile":"full","real_programs":true}"#
        );
        assert_eq!(unknown["mac_crates"], "true", "{unknown:?}");
        assert_eq!(
            unknown["mac_packages"],
            MAC_PACKAGES.join(" "),
            "{unknown:?}"
        );
        for (path, tests, archive) in [
            (
                "xtask/src/heavy_queue/request.rs",
                "xtask",
                "xtask hylla-stand-ins",
            ),
            ("xtask/src/gate_map.rs", "--workspace", "--workspace"),
            (
                ".github/workflows/hosted-gate.yml",
                "--workspace",
                "--workspace",
            ),
            (
                "crates/hylla-chat-client/src/lib.rs",
                "hylla-chat-client hylla-cli hylla-foundation hylla-mcp xtask",
                "hylla-chat-client hylla-cli hylla-foundation hylla-mcp xtask hylla-stand-ins",
            ),
        ] {
            let selected = outputs(&pkgs, &of(&pkgs, &[path]));
            assert_eq!(selected["test_packages"], tests, "{path}");
            assert_eq!(selected["archive_packages"], archive, "{path}");
        }
        let tool = outputs(&pkgs, &of(&pkgs, &[".config/wt.toml"]));
        assert_eq!(tool["test"], "true");
        assert_eq!(tool["tauri_suites"], "false", "{tool:?}");
        assert_eq!(tool["test_packages"], "xtask", "{tool:?}");
        let mapeq = outputs(&pkgs, &of(&pkgs, &["crates/mapeq/src/lib.rs"]));
        let names: BTreeSet<&str> = mapeq["test_packages"].split(' ').collect();
        assert!(
            names.contains("mapeq") && names.contains("xtask"),
            "{names:?}"
        );
        assert!(!names.contains("hylla-model"), "{names:?}");
        assert_eq!(tool["test_parts"], "[1]", "{tool:?}");
        assert_eq!(unknown["test_parts"], all_parts(), "{unknown:?}");
    }

    #[test]
    fn hosted_archive_build_scope_for_main_and_pull_requests() {
        let workflow = include_str!("../../.github/workflows/hosted-gate.yml");
        let (_, build) = workflow
            .split_once("- name: Build the test archive\n")
            .unwrap();
        let (_, body) = build.split_once("run: |\n").unwrap();
        let (script, _) = body.split_once("\n\n").unwrap();
        for (save, packages, tested, expected, whole) in [
            ("false", "hylla-stand-ins", "xtask", "", false),
            (
                "true",
                "xtask hylla-stand-ins",
                "xtask",
                "--workspace",
                true,
            ),
            (
                "false",
                "xtask hylla-stand-ins",
                "xtask",
                "-p xtask -p hylla-stand-ins",
                false,
            ),
            ("false", "--workspace", "--workspace", "--workspace", true),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let output = temp.path().join("output");
            let run = std::process::Command::new("bash")
                .arg("-c")
                .arg(format!(
                    "cargo() {{ printf '%s\\n' \"$*\"; }}\nexport -f cargo\n{script}"
                ))
                .current_dir(root())
                .env("GITHUB_STEP_SUMMARY", temp.path().join("summary"))
                .env("PACKAGES", packages)
                .env("TEST_PACKAGES", tested)
                .env("SAVE_CACHE", save)
                .env("GITHUB_OUTPUT", &output)
                .env("RUNNER_TEMP", temp.path())
                .output()
                .unwrap();
            if expected.is_empty() {
                assert!(
                    !run.status.success(),
                    "archive omitted selected package {tested}"
                );
                assert!(String::from_utf8_lossy(&run.stderr).contains(tested));
                assert!(run.stdout.is_empty(), "must fail before building");
                continue;
            }
            assert!(
                run.status.success(),
                "{}",
                String::from_utf8_lossy(&run.stderr)
            );
            let stdout = String::from_utf8(run.stdout).unwrap();
            assert_eq!(
                stdout.lines().next().unwrap(),
                format!(
                    "nextest archive --timings --locked --all-features {expected} --archive-file {}/nextest-archive.tar.zst",
                    temp.path().display()
                ),
                "SAVE_CACHE={save}, packages={packages}"
            );
            assert_eq!(
                std::fs::read_to_string(output).unwrap_or_default().trim() == "workspace=true",
                whole
            );
        }
    }

    /// The matrix list of every hosted test part, `[1,...,HOSTED_TEST_PARTS]`.
    fn all_parts() -> String {
        let list: Vec<String> = (1..=HOSTED_TEST_PARTS).map(|k| k.to_string()).collect();
        format!("[{}]", list.join(","))
    }

    #[test]
    fn hosted_archives_match_the_shards_and_include_their_helpers() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/hosted-archive.json")).unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let result = hosted_tests(case["packages"].as_str().unwrap(), true);
            if case.get("archive").is_none() {
                assert!(result.is_err(), "{case}");
                continue;
            }
            let selection = result.unwrap();
            assert_eq!(
                selection.archive,
                case["archive"].as_str().unwrap(),
                "{case}"
            );
            assert_eq!(selection.filter, case["filter"].as_str().unwrap(), "{case}");
            assert_eq!(selection.parts, case["parts"].as_str().unwrap(), "{case}");
        }
        let helpers: BTreeSet<_> = std::fs::read_dir(root().join("crates/hylla-stand-ins/src/bin"))
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                path.file_stem().unwrap().to_str().unwrap().to_owned()
            })
            .collect();
        let required = fixture["helpers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|name| name.as_str().unwrap().to_owned())
            .collect::<BTreeSet<_>>();
        assert_eq!(helpers, required);
    }

    /// The macOS job runs exactly the reached packages that hold a macOS gate, and nothing when
    /// none is reached.
    #[test]
    fn the_mac_packages_are_the_reached_packages_that_hold_a_macos_gate() {
        let pkgs = real();
        let cases: &[(&str, &[&str])] = &[
            ("crates/hylla-cli/src/main.rs", &["hylla-cli"]),
            (
                "crates/hylla-sessions/src/lib.rs",
                &["hylla-sessions", "hylla-core"],
            ),
            ("crates/hylla-model/src/lib.rs", &["hylla-config", "xtask"]),
            ("crates/hylla-foundation/src/lib.rs", &[]),
        ];
        for (path, must) in cases {
            let o = outputs(&pkgs, &of(&pkgs, &[path]));
            let reached: BTreeSet<&str> = o["test_packages"].split(' ').collect();
            let mac: BTreeSet<&str> = o["mac_packages"]
                .split(' ')
                .filter(|s| !s.is_empty())
                .collect();
            let want: BTreeSet<&str> = MAC_PACKAGES
                .iter()
                .copied()
                .filter(|n| reached.contains(n))
                .collect();
            assert_eq!(mac, want, "{path}: {o:?}");
            assert_eq!(
                o["mac_crates"],
                (!mac.is_empty()).to_string(),
                "{path}: {o:?}"
            );
            for name in *must {
                assert!(mac.contains(name), "{path}: {name} missing from {o:?}");
            }
        }
    }

    /// A package whose tracked sources or manifest hold a gate that sets macOS apart is listed in
    /// `MAC_PACKAGES`, and every listed package holds one, so no macOS side of a gate goes
    /// untested and no stale name stays.
    #[test]
    fn every_package_with_a_macos_gate_runs_on_macos() {
        let pkgs = real();
        let root = root();
        let files = ci_job::git(&root, &["ls-files", "--", "*.rs", "*Cargo.toml"])
            .expect("git runs")
            .expect("git ls-files");
        let mut gated = BTreeSet::new();
        for path in files.lines() {
            let Some(pkg) = pkgs.owner(path).map(|i| &pkgs.0[i]) else {
                continue;
            };
            if pkg.graph != Graph::Workspace {
                continue;
            }
            // A tracked file deleted in the working tree holds no gate.
            let text = match std::fs::read_to_string(root.join(path)) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => panic!("{path}: {e}"),
            };
            if holds_mac_gate(&text) {
                gated.insert(pkg.name.as_str());
            }
        }
        let listed: BTreeSet<&str> = MAC_PACKAGES.iter().copied().collect();
        assert_eq!(gated, listed, "gated packages against MAC_PACKAGES");
    }

    /// On a pull request and on a push to main `mac-crates` runs only when a changed file holds
    /// macOS-specific code, for the macOS packages the change reaches; otherwise `mac_in_nightly`
    /// leaves them to the nightly. A run by hand, like the nightly, runs every macOS package.
    #[test]
    fn mac_crates_runs_for_a_change_only_when_it_holds_macos_specific_code() {
        let pkgs = real();
        let tree = tempfile::tempdir().unwrap();
        let files: &[(&str, &str)] = &[
            ("crates/hylla-cli/src/plain.rs", "pub fn plain() {}\n"),
            (
                "crates/hylla-cli/src/mac.rs",
                "#[cfg(target_os = \"macos\")]\npub fn mac() {}\n",
            ),
            (
                "crates/hylla-model/src/vendor.rs",
                "#[cfg( target_vendor = \"apple\" )]\npub fn apple() {}\n",
            ),
            (
                "docs/notes.md",
                "Gate it with `#[cfg(target_os = \"macos\")]`.\n",
            ),
            (HOSTED_GATE_WORKFLOW, "name: hosted gate\n"),
            (
                "CONTRIBUTING.md",
                "Gate macOS code with `#[cfg(target_os = \"macos\")]`.\n",
            ),
            (
                "docs/constitution/gate.md",
                "The gate reads `cfg(target_os = \"macos\")` and `target_vendor = \"apple\"`.\n",
            ),
            (
                "crates/hylla-cli/tests/fixtures/gate.json",
                "{\"gate\": \"#[cfg(target_os = \\\"macos\\\")]\"}\n",
            ),
            (
                "crates/hylla-cli/Cargo.toml",
                "[package]\nname = \"hylla-cli\"\n\n[target.'cfg(target_os = \"macos\")'.dependencies]\nlibc = \"0.2\"\n",
            ),
        ];
        for (path, text) in files {
            let at = tree.path().join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        // A push to main with no green run of main to plan from runs every other job, so its plan
        // is the every-job plan; its macOS rule still judges the change alone. A push planned from
        // a green run is a pull request's case (`a_push_from_a_green_run_runs_only_what_it_reaches`
        // below).
        let every = every_job_plan(&pkgs, "push");
        // (case, changed paths, mac_crates on a pull request and on a push, mac_in_nightly)
        let cases: &[(&str, &[&str], bool, bool)] = &[
            (
                "no changed file holds a gate",
                &["crates/hylla-cli/src/plain.rs"],
                false,
                true,
            ),
            (
                "a changed file holds a macOS gate",
                &[
                    "crates/hylla-cli/src/plain.rs",
                    "crates/hylla-cli/src/mac.rs",
                ],
                true,
                false,
            ),
            (
                "a gate with spaces, in a package that reaches a macOS one",
                &["crates/hylla-model/src/vendor.rs"],
                true,
                false,
            ),
            (
                "a deleted file inside a macOS package",
                &["crates/hylla-cli/src/gone.rs"],
                true,
                false,
            ),
            (
                "a deleted file outside every macOS package",
                &["crates/hylla-foundation/src/gone.rs"],
                false,
                true,
            ),
            (
                "the hosted gate's workflow",
                &[HOSTED_GATE_WORKFLOW],
                true,
                false,
            ),
            (
                "gate words in a file that reaches no macOS package",
                &["docs/notes.md"],
                false,
                false,
            ),
            (
                "CONTRIBUTING.md quoting a gate, beside a plain change to a macOS package",
                &["crates/hylla-cli/src/plain.rs", "CONTRIBUTING.md"],
                false,
                true,
            ),
            (
                "a constitution doc quoting a gate, beside a plain change to a macOS package",
                &["crates/hylla-cli/src/plain.rs", "docs/constitution/gate.md"],
                false,
                true,
            ),
            (
                "a JSON fixture holding the gate words, inside a macOS package",
                &["crates/hylla-cli/tests/fixtures/gate.json"],
                false,
                true,
            ),
            (
                "a Cargo.toml with a macOS target table",
                &["crates/hylla-cli/Cargo.toml"],
                true,
                false,
            ),
        ];
        for (case, changed, runs, in_nightly) in cases {
            let changed: Vec<String> = changed.iter().map(|s| (*s).to_owned()).collect();
            let change = plan(&pkgs, &changed);
            let reached = mac_packages(&pkgs, &change);
            let rule = mac_rule(tree.path(), &pkgs, None, &change, &changed);
            let pr = outputs_by(&pkgs, &change, &rule);
            let push = outputs_by(&pkgs, &every, &rule);
            for (event, o) in [("pull request", &pr), ("push", &push)] {
                assert_eq!(o["mac_crates"], runs.to_string(), "{case}, {event}: {o:?}");
                assert_eq!(
                    o["mac_in_nightly"],
                    in_nightly.to_string(),
                    "{case}, {event}: {o:?}"
                );
                assert_eq!(o["mac_packages"], reached, "{case}, {event}");
            }
            assert_eq!(push["test_packages"], "--workspace", "{case}: {push:?}");
        }
        let by_hand = every_job_plan(&pkgs, "workflow_dispatch");
        let by_hand = outputs_by(&pkgs, &by_hand, &MacRule::Every);
        assert_eq!(by_hand["mac_crates"], "true", "{by_hand:?}");
        assert_eq!(
            by_hand["mac_packages"],
            MAC_PACKAGES.join(" "),
            "{by_hand:?}"
        );
        assert_eq!(by_hand["mac_in_nightly"], "false", "{by_hand:?}");
    }

    /// A file with no gate text of its own counts when a module file above it declares its module
    /// behind a gate, by `x.rs`, `x/mod.rs` or a `#[path]` line, at any depth, or is gated from
    /// the inside by an `#![cfg(...)]` at its top; the gate is the one [`holds_mac_gate`] reads in
    /// a file's text. A module file that cannot be read, or a file nothing declares, counts; a
    /// target root of its own stops the walk.
    #[test]
    fn a_file_under_a_module_declared_only_for_macos_counts() {
        let d = tempfile::tempdir().unwrap();
        let tree = d.path();
        let files: &[(&str, &str)] = &[
            (
                "k/src/lib.rs",
                "pub mod plain;\n\
                 #[cfg(target_os = \"macos\")]\n\
                 pub mod mac;\n\
                 #[cfg(target_os = \"macos\")]\n\
                 mod dirmac;\n\
                 /// A doc line.\n\
                 #[cfg(any(\n    test,\n    target_os = \"macos\"\n))]\n\
                 // A comment line.\n\
                 #[allow(dead_code)]\n\
                 pub(crate) mod multi;\n\
                 #[cfg(not(target_os = \"macos\"))]\n\
                 mod notmac;\n\
                 #[cfg(unix)]\n\
                 mod unixy;\n\
                 mod broken;\n\
                 mod inner_gated;\n\
                 mod nest {\n    pub mod deep;\n}\n\
                 #[cfg(target_os = \"macos\")]\n\
                 mod macnest {\n    pub mod deep_mac;\n}\n",
            ),
            ("k/src/mac.rs", "pub mod child;\n"),
            ("k/src/mac/child.rs", "pub mod grand;\n"),
            ("k/src/mac/child/grand.rs", "fn g() {}\n"),
            ("k/src/dirmac/mod.rs", "mod inner;\n"),
            ("k/src/dirmac/inner.rs", "fn i() {}\n"),
            (
                "k/src/plain.rs",
                "mod leaf;\n#[cfg(target_os = \"macos\")]\n#[path = \"plain_mac.rs\"]\nmod mac_part;\n",
            ),
            ("k/src/plain/leaf.rs", "fn l() {}\n"),
            ("k/src/plain_mac.rs", "fn m() {}\n"),
            ("k/src/multi.rs", "fn m() {}\n"),
            ("k/src/notmac.rs", "fn n() {}\n"),
            ("k/src/unixy.rs", "fn u() {}\n"),
            ("k/src/swallowed.rs", "fn s() {}\n"),
            ("k/src/broken/child.rs", "fn c() {}\n"),
            ("k/src/bin/tool.rs", "fn main() {}\n"),
            ("k/tests/it/main.rs", "mod case;\n"),
            ("k/tests/it/case.rs", "fn c() {}\n"),
            (
                "k/src/inner_gated.rs",
                "//! Gated from the inside.\n#![cfg(target_os = \"macos\")]\npub mod kid;\n",
            ),
            ("k/src/inner_gated/kid.rs", "fn k() {}\n"),
            (
                "k/tests/mac_prog.rs",
                "//! A test program only macOS compiles.\n\
                 #![cfg(target_os = \"macos\")]\n\
                 #[path = \"support/mac_helper.rs\"]\n\
                 mod mac_helper;\n\
                 mod mac_common;\n",
            ),
            ("k/tests/mac_common/mod.rs", "fn m() {}\n"),
            ("k/tests/uses_common.rs", "mod common;\n"),
            ("k/tests/common/mod.rs", "fn c() {}\n"),
            ("k/src/nest/deep.rs", "fn d() {}\n"),
            ("k2/src/alone.rs", "fn a() {}\n"),
            ("k/src/macnest/deep_mac.rs", "fn d() {}\n"),
            ("k/tests/support/mac_helper.rs", "fn h() {}\n"),
            (
                "k/tests/plain_prog.rs",
                "#[path = \"support/shared.rs\"]\nmod shared;\n",
            ),
            ("k/tests/support/shared.rs", "fn s() {}\n"),
            ("k/tests/support/orphan.rs", "fn o() {}\n"),
            ("k/tests/plain_test.rs", "fn t() {}\n"),
        ];
        for (path, text) in files {
            let at = tree.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        // `broken.rs` is a directory: the module file above `broken/child.rs` cannot be read.
        std::fs::create_dir_all(tree.join("k/src/broken.rs")).unwrap();
        // (case, changed file, counts)
        let cases: &[(&str, &str, bool)] = &[
            (
                "a child of a gated module, by x.rs",
                "k/src/mac/child.rs",
                true,
            ),
            (
                "a grandchild of a gated module",
                "k/src/mac/child/grand.rs",
                true,
            ),
            ("the gated module's own file", "k/src/mac.rs", true),
            ("a gated module by mod.rs", "k/src/dirmac/mod.rs", true),
            (
                "a child of a gated mod.rs module",
                "k/src/dirmac/inner.rs",
                true,
            ),
            (
                "a gate over several lines, under a doc and a comment",
                "k/src/multi.rs",
                true,
            ),
            ("a gate that leaves macOS out", "k/src/notmac.rs", true),
            (
                "a sibling's gated #[path] declaration",
                "k/src/plain_mac.rs",
                true,
            ),
            ("cfg(unix) alone", "k/src/unixy.rs", false),
            ("an ungated module", "k/src/plain.rs", false),
            ("a child of an ungated module", "k/src/plain/leaf.rs", false),
            ("the crate root", "k/src/lib.rs", false),
            ("a binary's own root", "k/src/bin/tool.rs", false),
            ("a test program's module", "k/tests/it/case.rs", false),
            ("a file no module file declares", "k/src/swallowed.rs", true),
            (
                "a child of a module file gated from the inside",
                "k/src/inner_gated/kid.rs",
                true,
            ),
            (
                "a helper a #[path] line declares from a test program gated from the inside",
                "k/tests/support/mac_helper.rs",
                true,
            ),
            (
                "a helper a #[path] line declares from an ungated test program",
                "k/tests/support/shared.rs",
                false,
            ),
            (
                "a helper in a subfolder that nothing declares",
                "k/tests/support/orphan.rs",
                true,
            ),
            ("a test program's own root", "k/tests/plain_test.rs", false),
            (
                "a shared test module an ungated test program declares",
                "k/tests/common/mod.rs",
                false,
            ),
            (
                "a test module only a gated test program declares",
                "k/tests/mac_common/mod.rs",
                true,
            ),
            ("a child of an inline module", "k/src/nest/deep.rs", false),
            (
                "a root a Cargo.toml names, in a src/ with no lib.rs or main.rs",
                "k2/src/alone.rs",
                false,
            ),
            (
                "a child of a gated inline module",
                "k/src/macnest/deep_mac.rs",
                true,
            ),
            (
                "a module file above it that cannot be read",
                "k/src/broken/child.rs",
                true,
            ),
        ];
        for (case, path, counts) in cases {
            assert_eq!(
                under_mac_gated_module(tree, path),
                *counts,
                "{case}: {path}"
            );
        }

        // The run service's modules, the mutant watchdog and the run service tests' helper are
        // declared only for macOS, though these files hold no gate of their own.
        let pkgs = real();
        let real_cases: &[(&str, bool)] = &[
            ("xtask/src/heavy_queue/command_runner/run_wide.rs", true),
            ("xtask/src/mutant_watch.rs", true),
            ("xtask/tests/support/heavy_issuer.rs", true),
            ("xtask/tests/support/constitution_harness2.rs", false),
            ("crates/hylla-mcp/src/tools/admin_agent_types.rs", false),
            ("crates/hylla-cli/tests/common/mod.rs", false),
            ("xtask/src/gate_proof.rs", false),
        ];
        for (path, counts) in real_cases {
            let changed = vec![(*path).to_owned()];
            let got = mac_specific_change(&root(), &pkgs, None, &changed);
            assert_eq!(got.is_some(), *counts, "{path}: {got:?}");
        }
    }

    /// A push to main planned from the newest green push run of main runs what the change since
    /// that run's head reaches, as a pull request does: a docs merge no Rust and no macOS job, a
    /// merge under xtask or `.github/` every job. A push with no green run to plan from runs every
    /// job; its macOS job follows the change before..HEAD (`push_mac_rule`).
    #[test]
    fn a_push_from_a_green_run_runs_only_what_it_reaches() {
        let pkgs = real();
        let tree = tempfile::tempdir().unwrap();
        let files: &[(&str, &str)] = &[
            (HOSTED_GATE_WORKFLOW, "name: hosted gate\n"),
            (".github/workflows/nightly.yml", "name: nightly\n"),
            ("xtask/src/ci_job.rs", "pub fn plain() {}\n"),
            ("docs/notes.md", "Notes.\n"),
        ];
        for (path, text) in files {
            let at = tree.path().join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        let jobs = [
            "lint",
            "test",
            "tauri_suites",
            "frontend_static",
            "frontend_unit",
            "mac_crates",
        ];
        // (case, the paths changed since the green run's head, the jobs that run)
        let cases: &[(&str, &[&str], &[&str])] = &[
            ("a docs merge", &["docs/notes.md"], &[]),
            (
                "a merge under xtask",
                &["xtask/src/ci_job.rs"],
                &[
                    "lint",
                    "test",
                    "tauri_suites",
                    "frontend_static",
                    "frontend_unit",
                ],
            ),
            (
                "a merge of the hosted gate's workflow",
                &[HOSTED_GATE_WORKFLOW],
                &[
                    "lint",
                    "test",
                    "tauri_suites",
                    "frontend_static",
                    "frontend_unit",
                    "mac_crates",
                ],
            ),
            (
                "a merge under .github/ that is not the hosted gate",
                &[".github/workflows/nightly.yml"],
                &[
                    "lint",
                    "test",
                    "tauri_suites",
                    "frontend_static",
                    "frontend_unit",
                ],
            ),
        ];
        for (case, changed, runs) in cases {
            let changed: Vec<String> = changed.iter().map(|s| (*s).to_owned()).collect();
            let change = plan(&pkgs, &changed);
            let rule = mac_rule(tree.path(), &pkgs, None, &change, &changed);
            let o = outputs_by(&pkgs, &change, &rule);
            for job in jobs {
                assert_eq!(
                    o[job],
                    runs.contains(&job).to_string(),
                    "{case}: {job}: {o:?}"
                );
            }
            let every = change.everything.is_some();
            assert_eq!(every, !runs.is_empty(), "{case}: {:?}", change.everything);
            if every {
                assert_eq!(o["test_packages"], "--workspace", "{case}");
            }
        }
        let every = outputs_by(&pkgs, &every_job_plan(&pkgs, "push"), &MacRule::Every);
        for job in jobs {
            assert_eq!(every[job], "true", "no green run: {job}: {every:?}");
        }
    }

    /// What a file check reads beyond the working tree: a gate the change removed reads at the
    /// base; the root build inputs count; a dependency change alone does not; and what cannot be
    /// read or resolved counts. A push judges `before..HEAD`, and runs every macOS package when
    /// `before` names no commit.
    #[test]
    fn mac_specific_change_reads_the_base_and_counts_what_it_cannot_read() {
        let pkgs = real();
        let d = tempfile::tempdir().unwrap();
        let repo = d.path();
        let git = |args: &[&str]| {
            let o = Command::new("git")
                .args(args)
                .current_dir(repo)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .unwrap();
            assert!(
                o.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
            String::from_utf8_lossy(&o.stdout).trim().to_owned()
        };
        let put = |path: &str, text: &str| {
            let at = repo.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        };
        let pair = "crates/hylla-foundation/src/pair.rs";
        git(&["init", "-q", "-b", "main"]);
        put(
            pair,
            "#[cfg(target_os = \"macos\")]\nfn a() {}\n#[cfg(not(target_os = \"macos\"))]\nfn a() {}\n",
        );
        put("Cargo.lock", "version = 4\n");
        put("crates/hylla-foundation/src/plain.rs", "fn p() {}\n");
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "one"]);
        let base = git(&["rev-parse", "HEAD"]);
        put(pair, "fn a() {}\n");
        put("Cargo.lock", "version = 4\n# changed\n");
        put("crates/hylla-foundation/src/plain.rs", "fn p() { }\n");
        put("crates/hylla-foundation/src/added.rs", "fn n() {}\n");
        std::fs::create_dir_all(repo.join("crates/hylla-foundation/src/dir.rs")).unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "two"]);
        // (case, base, changed path, counts)
        let cases: &[(&str, Option<&str>, &str, bool)] = &[
            ("a gate removed: held at the base", Some(&base), pair, true),
            ("a gate removed, with no base to read", None, pair, false),
            (
                "the toolchain file",
                Some(&base),
                "rust-toolchain.toml",
                true,
            ),
            (
                "the cargo configuration",
                Some(&base),
                ".cargo/config.toml",
                true,
            ),
            ("the root lock alone", Some(&base), "Cargo.lock", false),
            (
                "a plain file, plain at the base",
                Some(&base),
                "crates/hylla-foundation/src/plain.rs",
                false,
            ),
            (
                "a plain file absent at the base",
                Some(&base),
                "crates/hylla-foundation/src/added.rs",
                false,
            ),
            (
                "a base that cannot be read",
                Some("no-such-revision"),
                "crates/hylla-foundation/src/plain.rs",
                true,
            ),
            (
                "a path that cannot be read: a directory",
                Some(&base),
                "crates/hylla-foundation/src/dir.rs",
                true,
            ),
            (
                "a name git quoted",
                Some(&base),
                "\"crates/hylla-foundation/src/caf\\303\\251.rs\"",
                true,
            ),
        ];
        for (case, at, path, counts) in cases {
            let changed = vec![(*path).to_owned()];
            let got = mac_specific_change(repo, &pkgs, *at, &changed);
            assert_eq!(got.is_some(), *counts, "{case}: {got:?}");
        }

        for before in [
            None,
            Some("0000000000000000000000000000000000000000"),
            Some("no-such-revision"),
        ] {
            let rule = push_mac_rule(repo, &pkgs, before).unwrap();
            assert!(matches!(rule, MacRule::Every), "push from {before:?}");
        }
        match push_mac_rule(repo, &pkgs, Some(&base)).unwrap() {
            MacRule::Changed { why, .. } => {
                assert_eq!(why.as_deref(), Some(pair), "the push's gate removal")
            }
            MacRule::Every => panic!("a push from a resolved commit judges its change"),
        }
    }

    /// The Tauri contract tests run vitest's `desktop-link` and `phone-markup` projects in app/:
    /// the config declaring them and the dependencies they run on change what those suites test,
    /// so each selects both Tauri crates, in the recipe and in `ci-job changed`. An app file no
    /// contract reads does not.
    #[test]
    fn the_app_config_the_contract_projects_run_on_selects_both_tauri_crates() {
        let pkgs = real();
        for f in ts_imports::CONTRACT_CONFIG {
            assert!(root().join(f).is_file(), "{f} is not in the tree");
            let p = of(&pkgs, &[f]);
            let runs = run_set(&p);
            for t in ["tauri-test", "mobile-test", "tauri-clippy", "mobile-clippy"] {
                assert!(runs.contains(t), "{f}: {t}: {runs:?}");
            }
            assert_eq!(outputs(&pkgs, &p)["tauri_suites"], "true", "{f}");
        }
        for f in [
            "app/vite.config.ts",
            "app/package.json",
            "app/pnpm-lock.yaml",
        ] {
            assert!(ts_imports::CONTRACT_CONFIG.contains(&f), "{f}");
        }
        // Control: an app page no contract spec reaches runs no Tauri suite.
        let page = outputs(&pkgs, &of(&pkgs, &["app/index.html"]));
        assert_eq!(page["tauri_suites"], "false", "{page:?}");
    }

    #[test]
    fn registered_vitest_setup_files_run_the_whole_app_checkout() {
        let pkgs = real();
        for (file, e2e) in [
            ("app/tests/unmount-timers.setup.ts", false),
            ("app/tests/serve-folder.setup.ts", false),
            ("app/tests/serve-folder.ts", true),
        ] {
            let plan = of(&pkgs, &[file]);
            assert_eq!(plan.app, Vitest::Full, "{file}");
            // The phone's team-ID test independently reads every tracked non-prose change.
            assert_eq!(plan.mobile, Vitest::Full, "{file}");
            assert!(plan.real_programs, "{file}");
            assert_eq!(run_set(&plan).contains("e2e"), e2e, "{file}");
        }
        let unit_test = "app/tests/serve-folder.test.ts";
        assert!(!run_set(&of(&pkgs, &[unit_test])).contains("e2e"));
    }

    #[test]
    fn hosted_selection_widens_only_above_the_serialized_byte_limit() {
        let selection = |path: String| FrontendSelection {
            app: Vitest::Related([path].into()),
            mobile: Vitest::None,
            real_programs: false,
        };
        let prefix = "app/src/é\"";
        let overhead = serde_json::to_string(&selection(prefix.to_owned()))
            .unwrap()
            .len();
        for extra in [0, 1] {
            let path = format!(
                "{prefix}{}",
                "x".repeat(HOSTED_SELECTION_BYTES - overhead + extra)
            );
            let json = selection(path.clone()).hosted_json();
            assert!(json.len() <= HOSTED_SELECTION_BYTES);
            let actual: FrontendSelection = serde_json::from_str(&json).unwrap();
            if extra == 0 {
                assert_eq!(json.len(), HOSTED_SELECTION_BYTES);
                assert_eq!(actual.app, Vitest::Related([path].into()));
                assert!(!actual.real_programs);
            } else {
                assert_eq!(actual.app, Vitest::Full);
                assert!(actual.real_programs);
            }
            assert_eq!(actual.mobile, Vitest::None);
        }
    }

    /// A browser setup change must run the browser tier, not only static checks.
    #[test]
    fn playwright_setup_changes_run_e2e() {
        let pkgs = real();
        for file in ["app/tests/global-setup.ts", "app/tests/stale-setup.ts"] {
            let plan = of(&pkgs, &[file]);
            assert!(run_set(&plan).contains("e2e"), "{file}");
        }
    }

    #[test]
    fn page_server_owner_changes_run_e2e() {
        let pkgs = real();
        for file in [
            "app/tests/page-server.mjs",
            "app/tests/page-server-watch.ts",
            "app/tests/fixtures/page-server-exit/server.mjs",
        ] {
            let plan = of(&pkgs, &[file]);
            assert!(run_set(&plan).contains("e2e"), "{file}");
            assert!(plan.everything.is_none());
        }
    }

    /// Each path the real-programs run reads selects that run, and with it the vitest-app tier,
    /// though no app unit test imports the path; an ordinary app test selects neither the run
    /// nor the whole suite; every whole app suite holds it. The recipe gets the run's arguments,
    /// or none.
    #[test]
    fn real_program_inputs_run_the_real_programs_run() {
        let pkgs = real();
        for file in [
            "app/tests/page-server.test.ts",
            "app/tests/page-server-leaves-nothing.test.ts",
            "app/tests/page-server.vitest.config.ts",
            "app/tests/page-server-report.ts",
            "app/tests/page-server.mjs",
            "app/tests/page-server-watch.ts",
            "app/tests/fixtures/page-server-exit/owner.mjs",
            "app/tests/nested-runner.ts",
            "app/tests/fixture-bound.ts",
            "app/tests/fixture-bound-protocol.json",
        ] {
            let plan = of(&pkgs, &[file]);
            assert!(plan.everything.is_none(), "{file}: {:?}", plan.everything);
            assert!(plan.real_programs, "{file}");
            assert!(run_set(&plan).contains("vitest-app"), "{file}");
        }
        let ordinary = of(&pkgs, &["app/tests/fixture-bound.test.ts"]);
        assert!(!ordinary.real_programs);
        assert!(run_set(&ordinary).contains("vitest-app"));
        let whole = of(&pkgs, &["app/vite.config.ts"]);
        assert_eq!(whole.app, Vitest::Full);
        assert!(whole.real_programs);

        let line = |p: &Plan| -> String {
            shell(&root(), &pkgs, p, &p.decisions, &Err("a test".to_owned()))
                .into_iter()
                .find(|l| l.starts_with("GATE_VITEST_REAL_PROGRAMS="))
                .expect("the plan names the real-programs run's arguments")
        };
        assert_eq!(line(&ordinary), "GATE_VITEST_REAL_PROGRAMS=()");
        let alone = of(&pkgs, &["app/tests/page-server.test.ts"]);
        assert_eq!(alone.app, Vitest::Related(named(&[], APP_TESTS_WALKERS)));
        assert_eq!(
            line(&alone),
            "GATE_VITEST_REAL_PROGRAMS=('run' '--allowOnly=false' '--project=real-programs')"
        );
    }

    /// A wrapper, fixture or runner that an app test starts by its path, and no test imports,
    /// runs that test: `vitest related` alone would select nothing and pass. Each named test is
    /// on disk, so a rename cannot leave the rule naming nothing.
    #[test]
    fn a_path_a_test_starts_runs_that_test() {
        let pkgs = real();
        let cases: &[(&str, &[&str])] = &[
            (
                "app/tests/owned-child.mjs",
                &[OWNED_PROCESS_TEST, PHONE_VITE_TEST, SIGNAL_SITES_TEST],
            ),
            (
                "app/tests/fixtures/owned-child/parent.mjs",
                &[OWNED_PROCESS_TEST, SIGNAL_SITES_TEST],
            ),
            (
                "app/tests/fixtures/owned-child/holder.mjs",
                &[OWNED_PROCESS_TEST, SIGNAL_SITES_TEST],
            ),
            (
                "app/tests/e2e/serve-session.ts",
                &[WORK_WRITES_TEST, SIGNAL_SITES_TEST],
            ),
        ];
        for (file, tests) in cases {
            let plan = of(&pkgs, &[file]);
            assert!(plan.everything.is_none(), "{file}: {:?}", plan.everything);
            assert!(run_set(&plan).contains("vitest-app"), "{file}");
            let Vitest::Related(ref named) = plan.app else {
                panic!("{file}: the app plan is {:?}", plan.app);
            };
            for t in *tests {
                assert!(named.contains(*t), "{file}: {t} is not run: {named:?}");
                assert!(root().join(t).is_file(), "{t} is gone");
            }
            let line = shell(
                &root(),
                &pkgs,
                &plan,
                &plan.decisions,
                &Err("a test".to_owned()),
            )
            .into_iter()
            .find(|l| l.starts_with("GATE_VITEST_APP="))
            .expect("the plan names the app run's arguments");
            for t in *tests {
                assert!(line.contains(t), "{file}: {line}");
            }
        }
    }

    /// The signal-sites test reads every script under app/tests, and no test imports what it
    /// reads: a script anywhere below, e2e/ and real-app/ too, runs it, and no Rust tier.
    #[test]
    fn a_script_under_app_tests_runs_the_signal_sites_test() {
        let pkgs = real();
        assert!(
            root().join(SIGNAL_SITES_TEST).is_file(),
            "{SIGNAL_SITES_TEST} is gone"
        );
        let cases: &[(&str, &[&str])] = &[
            ("app/tests/e2e/graph.spec.ts", &["e2e"]),
            ("app/tests/e2e/backend.ts", &["e2e"]),
            ("app/tests/e2e/mount/compose.tsx", &["e2e"]),
            ("app/tests/real-app/webdriver.ts", &["real-app"]),
            ("app/tests/real-app/new-helper.ts", &["real-app"]),
            ("app/tests/new-helper.ts", &[]),
        ];
        for (file, also) in cases {
            let p = of(&pkgs, &[file]);
            assert!(p.everything.is_none(), "{file}: {:?}", p.everything);
            let runs = run_set(&p);
            for t in ["frontend-static", "vitest-app"].iter().chain(also.iter()) {
                assert!(runs.contains(*t), "{file}: no {t}: {runs:?}");
            }
            for t in ["tests", "gate-tests", "clippy", "foundation", "tauri-test"] {
                assert!(!runs.contains(t), "{file} selects {t}: {runs:?}");
            }
            let Vitest::Related(ref run) = p.app else {
                panic!("{file}: the app plan is {:?}", p.app);
            };
            let walkers = if file.starts_with("app/tests/e2e/") {
                E2E_WALKERS
            } else {
                APP_TESTS_WALKERS
            };
            for w in walkers {
                assert!(run.contains(*w), "{file}: no {w}: {run:?}");
            }
        }
        let spec = of(&pkgs, &["app/tests/e2e/graph.spec.ts"]);
        assert!(!run_set(&spec).contains("real-app"));
        let real_app = of(&pkgs, &["app/tests/real-app/new-helper.ts"]);
        assert!(!run_set(&real_app).contains("e2e"));
        let Vitest::Related(ref run) = real_app.app else {
            panic!("the real-app helper's app plan is {:?}", real_app.app);
        };
        assert!(!run.contains(AXE_CHAINS_TEST), "{run:?}");
        // The control: app source outside app/tests runs the tests that import it and the app/src
        // walkers, never the app/tests walkers.
        assert_eq!(
            of(&pkgs, &["app/src/app/App.tsx"]).app,
            Vitest::Related(named(
                &["app/src/app/App.tsx", MODULE_CASE_TEST],
                APP_SRC_WALKERS
            ))
        );
    }

    fn tracked() -> BTreeSet<String> {
        ci_job::git(&root(), &["ls-files"])
            .unwrap()
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Whether `pat` can match a file under `dir` whose name ends in one of `exts`.
    fn may_match(pat: &Pat, dir: &str, exts: &[&str]) -> bool {
        let near = |d: &str| d.starts_with(dir) || dir.starts_with(d);
        match pat {
            Pat::Under(d) => near(d),
            Pat::UnderNotExt(d, x) => near(d) && exts.iter().any(|e| !e.ends_with(x)),
            Pat::UnderExt(d, e) | Pat::InExt(d, e) => {
                near(d) && exts.iter().any(|w| e.ends_with(w) || w.ends_with(e))
            }
            Pat::File(f) => f.starts_with(dir) && exts.iter().any(|w| f.ends_with(w)),
        }
    }

    /// Every rule that can match a file an app test walks names that test, or runs the whole app
    /// suite or every tier, so a rule added there later cannot leave the walk unrun. Each walker
    /// is on disk, and a real file it walks runs it.
    #[test]
    fn every_rule_a_walker_reads_names_it() {
        for (i, rule) in RULES.iter().enumerate() {
            if rule
                .effects
                .iter()
                .any(|e| matches!(e, Everything | VitestFull(Project::App)))
            {
                continue;
            }
            for (test, dir, exts) in WALKS {
                // An earlier rule over a folder that holds `dir` decides every file there.
                let shadowed = RULES[..i]
                    .iter()
                    .any(|r| matches!(r.pat, Pat::Under(d) if dir.starts_with(d)));
                if !shadowed && may_match(&rule.pat, dir, exts) {
                    assert!(
                        rule.effects
                            .iter()
                            .any(|e| matches!(e, VitestTests(t) if t.contains(test))),
                        "{test} walks {dir}, and the rule for {} does not name it",
                        rule.why
                    );
                }
            }
        }
        assert_eq!(
            walker_problems(&root(), &real(), &tracked()),
            Vec::<String>::new()
        );
    }

    /// Every app test that lists a folder is a `WALKS` row or named in `NOT_WALKS`, and every
    /// row still lists one. A front-end change runs lint, not this suite, so lint's front-end
    /// scans ask the same scan; each case below is a test file in a scratch tree.
    #[test]
    fn every_app_test_that_lists_a_folder_is_a_walker_or_named() {
        assert_eq!(
            folder_lister_problems(&root(), &tracked()),
            Vec::<String>::new()
        );
        let runs = run_set(&of(&real(), &["app/src/lib/deviceWords.test.ts"]));
        assert!(
            runs.contains("lint") && !runs.contains("gate-tests"),
            "{runs:?}"
        );
        // (case, file, source, the problem it gives, if any)
        let cases: &[(&str, &str, &str, Option<&str>)] = &[
            (
                "an unnamed test that lists a folder",
                "app/src/lib/newWalker.test.ts",
                "import x from \"y\";\nconst all = readdirSync(dir);\n",
                Some("app/src/lib/newWalker.test.ts:2: lists a folder"),
            ),
            (
                "a WALKS row",
                "app/src/lib/deviceWords.test.ts",
                "glob(\"*.ts\");\n",
                None,
            ),
            (
                "a NOT_WALKS row",
                "app/tests/serve-folder.test.ts",
                "readdir(made);\n",
                None,
            ),
            (
                "no test file",
                "app/src/lib/walk.ts",
                "readdirSync(dir);\n",
                None,
            ),
        ];
        for (case, file, src, want) in cases {
            let d = tempfile::tempdir().unwrap();
            let path = d.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, src).unwrap();
            let p = folder_lister_problems(d.path(), &BTreeSet::from([(*file).to_owned()]));
            let about: Vec<&String> = p.iter().filter(|m| m.starts_with(file)).collect();
            match want {
                Some(w) => assert!(about.iter().any(|m| m.starts_with(w)), "{case}: {p:?}"),
                None => assert!(about.is_empty(), "{case}: {p:?}"),
            }
        }
    }

    /// Every tracked file an app test reads by path runs that test, and every `VITEST_READS` and
    /// `NOT_APP_READS` row is a read the scan sees; lint's front-end scans ask the same scan.
    /// Each case below is a test file in a scratch tree that reads a real tracked file.
    #[test]
    fn every_read_of_an_app_test_is_routed() {
        let pkgs = real();
        assert_eq!(
            app_read_problems(&root(), &pkgs, &tracked()),
            Vec::<String>::new()
        );
        let lib = "crates/hylla-workflow/src/lib.rs";
        let event = "crates/hylla-workflow/src/event.rs";
        let client = "app/src/lib/hylla/client.test.ts";
        // (case, test file, the file it reads, whether the read is a problem)
        let cases: &[(&str, &str, &str, bool)] = &[
            (
                "a read no row routes",
                "app/src/lib/reads.test.ts",
                lib,
                true,
            ),
            ("a VITEST_READS row", client, event, false),
            (
                "an import from inside app/",
                "app/src/lib/reads.test.ts",
                "app/src/lib/hylla/client.ts",
                false,
            ),
        ];
        for (case, test, target, bad) in cases {
            let d = tempfile::tempdir().unwrap();
            let path = d.path().join(test);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let src = if target.starts_with("app/") {
                format!("import x from \"{target}\";\n")
            } else {
                format!("const s = readFileSync(\"{target}\");\n")
            };
            std::fs::write(&path, src).unwrap();
            let tracked = BTreeSet::from([(*test).to_owned(), (*target).to_owned()]);
            let p = app_read_problems(d.path(), &pkgs, &tracked);
            let flagged = p
                .iter()
                .any(|m| m.starts_with(&format!("{test}:1: reads {target}")));
            assert_eq!(flagged, *bad, "{case}: {p:?}");
        }
    }

    /// A file the built entry imports and its reader's own imports do not reach runs the reader:
    /// one no row routes is named, through a folder, `@/` or a style sheet's `@import`.
    #[test]
    fn a_file_only_the_built_entry_imports_runs_its_reader() {
        let pkgs = real();
        let (reader, entry, page) = BUILT_FROM[0];
        let both = "app/src/mobile/Both.tsx";
        let sheet = "app/src/mobile/a.css";
        // (case, the entry's source, the file it reaches, whether that file is a problem)
        let cases: &[(&str, &str, &str, bool)] = &[
            (
                "a file in the entry's folder",
                "import \"./NewPart\";",
                "app/src/mobile/NewPart.tsx",
                true,
            ),
            (
                "a file under @/",
                "import { x } from \"@/lib/newPart\";",
                "app/src/lib/newPart.ts",
                true,
            ),
            (
                "a style sheet another style sheet imports",
                "import \"./a.css\";",
                "app/src/mobile/b.css",
                true,
            ),
            (
                "a file a VITEST_READS row routes",
                "import { MobileShell } from \"./MobileShell\";",
                "app/src/mobile/MobileShell.tsx",
                false,
            ),
            (
                "a file the reader imports too",
                "import \"./Both\";",
                both,
                false,
            ),
            (
                "a type-only import",
                "import type { X } from \"./Types\";",
                "app/src/mobile/Types.ts",
                false,
            ),
        ];
        for (case, imports, target, bad) in cases {
            let d = tempfile::tempdir().unwrap();
            let put = |f: &str, s: &str| {
                let p = d.path().join(f);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, s).unwrap();
            };
            put(entry, &format!("{imports}\n"));
            put(reader, "import \"./Both\";\n");
            put(sheet, "@import \"./b.css\";\n");
            put(page, "");
            put(both, "");
            put(target, "");
            let tracked: BTreeSet<String> = [reader, entry, page, both, sheet, target]
                .into_iter()
                .map(str::to_owned)
                .collect();
            let p = app_read_problems(d.path(), &pkgs, &tracked);
            let flagged = p
                .iter()
                .any(|m| m.starts_with(&format!("{target}: the build {reader}")));
            assert_eq!(flagged, *bad, "{case}: {p:?}");
        }
    }

    /// A file an app test reads by path, in its own folder or another, a file an app test walks,
    /// or a phone source file the desktop's shipped-command lock reads runs its reader; a
    /// neighbour none of them reads does not.
    #[test]
    fn a_file_an_app_test_reads_runs_the_reader() {
        let pkgs = real();
        let client = "app/src/lib/hylla/client.test.ts";
        let notices = "app/src/modules/notices/notices.test.ts";
        let host = "app/src/settings/sections/settingsHost.test-support.ts";
        let unlock = "app/src/mobile/UnlockWithSetting.test.tsx";
        let store = "app/src/mobile/phoneStore.test.ts";
        let flow = "app/src/features/flow/flowColors.test.ts";
        let readable = "app/src/styles/readable.test.ts";
        let shadcn = "app/src/styles/shadcnVendored.test.ts";
        let phone = "app/src/mobile/MobileApp.test.tsx";
        let touch = APP_SRC_WALKERS[0];
        // (changed file, the app tests it runs, the app tests it does not, whether it reaches the
        // desktop crate when that is what the case is about). A workspace crate reaches the desktop
        // through its dependents already.
        type Case<'a> = (&'a str, &'a [&'a str], &'a [&'a str], Option<bool>);
        let cases: &[Case] = &[
            (
                "crates/hylla-workflow/src/event.rs",
                &[client],
                &[notices],
                None,
            ),
            ("crates/hylla-workflow/src/lib.rs", &[], &[client], None),
            (
                "crates/hylla-settings/seed/notices.json",
                &[notices, host],
                &[client],
                None,
            ),
            (
                "crates/hylla-settings/seed/notice_read_sync.json",
                &[host],
                &[notices],
                None,
            ),
            (
                "crates/hylla-settings/seed/phone_link.json",
                &[],
                &[notices, host],
                None,
            ),
            (
                "mobile/src-tauri/src/phone_lock.rs",
                &[unlock, store],
                &[],
                Some(true),
            ),
            ("mobile/src-tauri/src/lib.rs", &[], &[unlock], Some(true)),
            (
                "mobile/src-tauri/src/link_commands.rs",
                &[],
                &[store],
                Some(true),
            ),
            ("mobile/src-tauri/build.rs", &[], &[unlock], Some(false)),
            (
                "app/src/settings/settingLabels.json",
                &[MODULE_CASE_TEST],
                &[client],
                None,
            ),
            (
                "app/src/styles/globals.css",
                &[flow, readable, shadcn, touch],
                &[client, MODULE_CASE_TEST],
                None,
            ),
            (
                "app/src/mobile/phoneSelect.css",
                &[readable, touch],
                &[flow],
                None,
            ),
            // The phone bundle check builds from the entry, its page and the Vite config.
            ("app/src/mobile/main.tsx", &[phone, touch], &[client], None),
            ("app/mobile.html", &[phone], &[], None),
            ("app/vite.config.ts", &[phone], &[], None),
            (
                "app/src/features/kanban/BoardColumns.tsx",
                APP_SRC_WALKERS,
                &[SIGNAL_SITES_TEST, AXE_CHAINS_TEST, client],
                None,
            ),
            (
                "app/tests/e2e/new-helper.ts",
                E2E_WALKERS,
                &[touch, client],
                None,
            ),
            (
                "app/tests/new-helper.ts",
                APP_TESTS_WALKERS,
                &[AXE_CHAINS_TEST, E2E_EVIDENCE_TEST, touch],
                None,
            ),
        ];
        let desktop = pkgs.at("app/src-tauri/").expect("the desktop crate");
        for (file, runs, not, reaches) in cases {
            let p = of(&pkgs, &[file]);
            assert!(p.everything.is_none(), "{file}: {:?}", p.everything);
            for t in *runs {
                assert!(runs_app_test(&p, t), "{file} does not run {t}: {:?}", p.app);
                assert!(root().join(t).is_file(), "{t} is gone");
            }
            for t in *not {
                assert!(!runs_app_test(&p, t), "{file} runs {t}: {:?}", p.app);
            }
            let suites = run_set(&p);
            if let Some(reaches) = reaches {
                assert_eq!(p.reached.contains(&desktop), *reaches, "{file}");
                assert_eq!(
                    suites.contains("tauri-test"),
                    *reaches,
                    "{file}: {suites:?}"
                );
            }
            if !runs.is_empty() {
                assert!(suites.contains("vitest-app"), "{file}: {suites:?}");
            }
        }
    }

    #[test]
    fn fixture_bound_protocol_changes_run_app_and_xtask_tests() {
        let pkgs = real();
        let file = "app/tests/fixture-bound-protocol.json".to_owned();
        let plan = plan_with(
            &pkgs,
            std::slice::from_ref(&file),
            &[],
            &RootDelta::unknown("not compared"),
            None,
            Target::Local,
        );
        assert!(plan.everything.is_none(), "{:?}", plan.everything);
        assert!(ws_names(&pkgs, &plan).contains("xtask"));
        assert!(run_set(&plan).contains("frontend-static"));
        assert!(matches!(plan.app, Vitest::Related(ref paths) if paths.contains(&file)));
    }

    #[test]
    fn playwright_warm_entry_infrastructure_changes_run_e2e() {
        let pkgs = real();
        let ordinary = "app/tests/fixture-bound.test.ts";
        let control = of(&pkgs, &[ordinary]);
        assert!(!run_set(&control).contains("e2e"));
        assert_eq!(outputs(&pkgs, &control)["e2e"], "false");

        for file in [
            "app/tests/vite-warm-entry.ts",
            "app/tests/owned-process.ts",
            "app/tests/owned-child.mjs",
            "app/tests/fixtures/owned-child/parent.mjs",
            "app/tests/nested-runner.ts",
            "app/tests/fixtures/vite-warm-entry/nested-failure.config.ts",
            "app/tests/fixtures/vite-warm-entry/controls.config.ts",
            "app/tests/fixtures/vite-warm-entry/expiry.config.ts",
            "app/tests/fixtures/vite-warm-entry/controls.probe.ts",
            "app/tests/fixtures/vite-warm-entry/expiry.probe.ts",
            "app/tests/fixtures/vite-warm-entry/expiry.setup.ts",
            "app/tests/e2e/vite-warm-entry.spec.ts",
        ] {
            for files in [&[file][..], &[file, ordinary], &[ordinary, file]] {
                let p = of(&pkgs, files);
                assert!(p.everything.is_none(), "{files:?}: {:?}", p.everything);
                let runs = run_set(&p);
                assert!(runs.contains("e2e"), "{files:?}: no E2e tier: {runs:?}");
                assert!(runs.contains("frontend-static"), "{files:?}: {runs:?}");
                assert_eq!(outputs(&pkgs, &p)["e2e"], "true", "{files:?}");
            }
        }
    }

    /// A constitution edit is data only lint's `constitution check` reads. As an unknown path it
    /// would run every tier, so a red anywhere in main's code or locks would block a JSON-only lane.
    /// AGENTS.md holds the shared rules that check compares, so an edit of it alone reaches lint too.
    #[test]
    fn a_constitution_document_runs_lint_not_every_tier() {
        let pkgs = real();
        for f in [".hylla/constitutions.json", "AGENTS.md"] {
            let p = of(&pkgs, &[f]);
            assert!(p.everything.is_none(), "{f}: {:?}", p.everything);
            let runs = run_set(&p);
            assert!(runs.contains("lint"), "{f}: {runs:?}");
            // gate-tests and vitest-mobile run on every non-prose path, as for deny.toml.
            for t in [
                "tests",
                "foundation",
                "vitest-app",
                "tauri-test",
                "real-app",
                "e2e",
            ] {
                assert!(!runs.contains(t), "{f} selects {t}: {runs:?}");
            }
            assert_eq!(outputs(&pkgs, &p)["deps_security"], "false", "{f}");
        }
    }

    /// The security scans: `ci-job changed` runs them only when a change touches what they read,
    /// or when the map cannot place a path; an `--event` other than `pull_request` runs them too.
    #[test]
    fn deps_security_runs_only_on_what_the_scanners_read() {
        let pkgs = real();
        let sel = |files: &[&str]| outputs(&pkgs, &of(&pkgs, files))["deps_security"].clone();
        for f in [
            "Cargo.lock",
            "Cargo.toml",
            "crates/hylla-model/Cargo.toml",
            "app/src-tauri/Cargo.lock",
            "app/package.json",
            "app/pnpm-lock.yaml",
            "app/pnpm-workspace.yaml",
            "mobile/pnpm-lock.yaml",
            "osv-scanner.toml",
            "deny.toml",
            ".github/workflows/ci.yml",
            "xtask/src/ci_job.rs",
            "some/unknown/path",
        ] {
            assert_eq!(sel(&[f]), "true", "{f}");
        }
        for f in [
            "docs/notes.md",
            "crates/hylla-model/src/lib.rs",
            "app/src/App.tsx",
            "app/tests/e2e/graph.spec.ts",
            ".claude/hooks/signal_guard.py",
        ] {
            assert_eq!(sel(&[f]), "false", "{f}");
        }
        // The scanners' configuration is a path the map knows, so the scan runs because
        // `PATH_JOBS` names it, not because an unknown path runs every job; and it alone runs
        // lint, which reads it, rather than every tier.
        for f in ["deny.toml", "osv-scanner.toml"] {
            let p = of(&pkgs, &[f]);
            assert!(p.everything.is_none(), "{f}: {:?}", p.everything);
            let (_, why) = job_selection(&p)
                .into_iter()
                .find(|(j, _)| *j == "deps-security")
                .unwrap();
            assert_eq!(
                why,
                Ok(format!("{f}: {}", PATH_JOBS[0].why)),
                "{f} selects the scan by its PATH_JOBS entry"
            );
            let runs = run_set(&p);
            assert!(
                runs.contains("lint") && !runs.contains("tests"),
                "{f}: {runs:?}"
            );
        }
        let daily = plan_with(
            &pkgs,
            &[],
            READS,
            &RootDelta::unknown("not compared"),
            Some("event schedule runs every job".to_owned()),
            Target::Local,
        );
        assert_eq!(outputs(&pkgs, &daily)["deps_security"], "true");
    }

    /// The e2e tier is the e2e `ci-job` job's, selected like the local tier.
    #[test]
    fn the_e2e_job_runs_when_the_map_selects_the_e2e_tier() {
        let pkgs = real();
        let sel = |f: &str| outputs(&pkgs, &of(&pkgs, &[f]))["e2e"].clone();
        assert_eq!(sel("app/tests/e2e/graph.spec.ts"), "true");
        assert_eq!(sel("app/src/App.tsx"), "true");
        assert_eq!(sel("crates/hylla-storage/src/lib.rs"), "true");
        assert_eq!(sel("docs/notes.md"), "false");
        assert_eq!(sel(".claude/hooks/signal_guard.py"), "false");
        assert_eq!(tier_job(Tier::E2e), Some("e2e"));
    }

    const LEDGER_SPEC: &str = "app/tests/e2e/settled-summary.spec.ts";

    fn specs(paths: &[&str]) -> E2eSpecs {
        E2eSpecs::Specs(paths.iter().map(|s| (*s).to_owned()).collect())
    }

    /// The ledger spec judges the whole folder, so it joins every narrowed run.
    #[test]
    fn a_spec_only_change_narrows_e2e_to_that_spec_and_the_ledger() {
        let pkgs = real();
        let p = of(&pkgs, &["app/tests/e2e/graph.spec.ts"]);
        assert!(p.everything.is_none(), "{:?}", p.everything);
        assert!(run_set(&p).contains("e2e"));
        assert_eq!(outputs(&pkgs, &p)["e2e"], "true");
        assert_eq!(p.e2e, specs(&["app/tests/e2e/graph.spec.ts", LEDGER_SPEC]));
    }

    #[test]
    fn several_spec_changes_narrow_to_each_of_them() {
        let pkgs = real();
        let graph = "app/tests/e2e/graph.spec.ts";
        let card = "app/tests/e2e/board-card.spec.ts";
        let p = of(&pkgs, &[graph, card]);
        assert!(run_set(&p).contains("e2e"));
        assert_eq!(p.e2e, specs(&[card, graph, LEDGER_SPEC]));
    }

    #[test]
    fn the_ledger_spec_alone_narrows_to_itself() {
        let pkgs = real();
        let p = of(&pkgs, &[LEDGER_SPEC]);
        assert!(run_set(&p).contains("e2e"));
        assert_eq!(p.e2e, specs(&[LEDGER_SPEC]));
    }

    /// A path every spec shares can break any of them, so it runs the whole tier.
    #[test]
    fn a_shared_e2e_path_runs_the_whole_tier() {
        let pkgs = real();
        for shared in [
            "app/tests/e2e/backend.ts",
            "app/tests/e2e/fixtures/embedding-declaration.json",
            "app/tests/e2e/mount/compose.tsx",
            "app/playwright.config.ts",
            "app/playwright.quiet.config.ts",
            "app/tests/global-setup.ts",
            "app/tests/stale-setup.ts",
            "app/tests/fixture-bound.ts",
            "app/tests/page-server.mjs",
            "app/src/app/App.tsx",
            "app/tests/e2e/mount/x.spec.ts",
            "crates/hylla-fe-api/src/lib.rs",
        ] {
            for files in [&[shared][..], &[shared, "app/tests/e2e/graph.spec.ts"]] {
                let p = of(&pkgs, files);
                assert!(run_set(&p).contains("e2e"), "{shared}: {files:?}");
                assert_eq!(p.e2e, E2eSpecs::Full, "{shared}: {files:?}");
            }
        }
    }

    #[test]
    fn an_unplaceable_path_beside_a_spec_runs_the_whole_tier() {
        let pkgs = real();
        let p = of(&pkgs, &["some/unknown/path", "app/tests/e2e/graph.spec.ts"]);
        assert!(p.everything.is_some());
        assert_eq!(p.e2e, E2eSpecs::Full);
    }

    #[test]
    fn a_non_e2e_change_selects_no_specs() {
        let pkgs = real();
        let p = of(&pkgs, &["docs/notes.md"]);
        assert!(!run_set(&p).contains("e2e"));
        assert_eq!(p.e2e, E2eSpecs::None);
    }

    /// A narrowed spec run still runs on the base's prebuilt binaries.
    #[test]
    fn a_spec_change_stays_front_end_only() {
        let pkgs = real();
        let spec = "app/tests/e2e/graph.spec.ts";
        assert!(
            prebuilt_backend(&[spec.to_owned()]).is_ok(),
            "{:?}",
            prebuilt_backend(&[spec.to_owned()])
        );
        let runs = run_set(&of(&pkgs, &[spec]));
        assert!(!runs.contains("gate-tests"), "{runs:?}");
    }

    /// The recipe reads the narrowed specs from the plan, and a stamp from a narrow run never
    /// passes a wider one.
    #[test]
    fn the_shell_and_stamp_scope_name_the_narrowed_specs() {
        let pkgs = real();
        let line = |p: &Plan| -> Vec<String> {
            shell(Path::new("/"), &pkgs, p, &p.decisions, &Err(String::new()))
                .into_iter()
                .filter(|l| l.starts_with("GATE_E2E_SPECS="))
                .collect()
        };
        let a = of(&pkgs, &["app/tests/e2e/graph.spec.ts"]);
        let b = of(&pkgs, &["app/tests/e2e/board-card.spec.ts"]);
        let full = of(&pkgs, &["app/tests/e2e/backend.ts"]);
        let want = format!("GATE_E2E_SPECS=(app/tests/e2e/graph.spec.ts {LEDGER_SPEC})");
        assert_eq!(line(&a), vec![want]);
        assert_eq!(line(&full), vec!["GATE_E2E_SPECS=()".to_owned()]);
        let scope = |p: &Plan| stamp_scope(&pkgs, p, "base");
        let wider = "a narrow and a whole run share a stamp scope";
        assert_ne!(scope(&a), scope(&b), "spec A and B share a stamp scope");
        assert_ne!(scope(&a), scope(&full), "{wider}");
        assert_ne!(scope(&b), scope(&full), "{wider}");
    }

    fn delta(lock: &[&str], manifest: Result<&[&str], &str>) -> RootDelta {
        let set = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<BTreeSet<_>>();
        RootDelta {
            lock: Ok(set(lock)),
            manifest: manifest.map(set).map_err(str::to_owned),
            native_at_base: None,
        }
    }

    /// A root lock change selects the members its resolve reaches and not their
    /// Tauri dependents, which resolve from their own locks; a workspace dependency change
    /// selects its inheritors and their dependents; any other manifest change selects
    /// everything.
    #[test]
    fn a_root_lock_or_manifest_change_selects_only_what_it_reaches() {
        let pkgs = real();
        let lock = ["Cargo.lock".to_owned()];
        let p = plan_with(
            &pkgs,
            &lock,
            READS,
            &delta(&["mapeq"], Ok(&[])),
            None,
            Target::Local,
        );
        assert!(p.everything.is_none(), "{:?}", p.everything);
        assert_eq!(ws_names(&pkgs, &p), BTreeSet::from(["mapeq".to_owned()]));
        let runs = run_set(&p);
        for t in ["owned-pins", "lint", "tests"] {
            assert!(runs.contains(t), "{t}: {runs:?}");
        }
        assert!(!runs.contains("tauri-test"), "{runs:?}");
        let man = ["Cargo.toml".to_owned()];
        let p = plan_with(
            &pkgs,
            &man,
            READS,
            &delta(&[], Ok(&["hylla-remote-link"])),
            None,
            Target::Local,
        );
        assert!(p.everything.is_none());
        assert!(
            run_set(&p).contains("tauri-test"),
            "an inheritor's Tauri dependents build it"
        );
        let p = plan_with(
            &pkgs,
            &man,
            READS,
            &delta(&[], Err("[profile] changed")),
            None,
            Target::Local,
        );
        assert!(
            p.everything
                .as_deref()
                .is_some_and(|w| w.contains("[profile] changed"))
        );
        let p = plan_with(
            &pkgs,
            &lock,
            READS,
            &RootDelta::unknown("no base"),
            None,
            Target::Local,
        );
        assert!(p.everything.is_some());
        // A name the lock reaches that is no workspace package is never dropped.
        let p = plan_with(
            &pkgs,
            &lock,
            READS,
            &delta(&["no-such-member"], Ok(&[])),
            None,
            Target::Local,
        );
        assert!(p.everything.is_some());
    }

    /// The About page's licence lists (`licence lists current`, in frontend-static) read the two
    /// Tauri graphs through `cargo metadata` and the app's npm list, never the root lock: the
    /// Tauri crates are excluded from the root workspace and resolve from their own locks. So each
    /// Tauri lock selects frontend-static on GitHub, and a root lock or plain Rust change does not.
    #[test]
    fn a_tauri_lock_change_selects_the_licence_check_and_the_root_lock_does_not() {
        let pkgs = real();
        // (case, the changed path, frontend_static on GitHub)
        let cases: &[(&str, &str, bool)] = &[
            ("the desktop's lock", "app/src-tauri/Cargo.lock", true),
            ("the phone's lock", "mobile/src-tauri/Cargo.lock", true),
            ("the root lock", "Cargo.lock", false),
            (
                "a plain Rust change",
                "crates/hylla-model/src/lib.rs",
                false,
            ),
        ];
        for (case, path, selects) in cases {
            let p = plan_with(
                &pkgs,
                &[(*path).to_owned()],
                READS,
                &delta(&["mapeq"], Ok(&[])),
                None,
                Target::Hosted,
            );
            assert!(p.everything.is_none(), "{case}: {:?}", p.everything);
            assert_eq!(
                outputs(&pkgs, &p)["frontend_static"],
                selects.to_string(),
                "{case}"
            );
        }
    }

    /// The delta against a real base: this lane's merge-base with HEAD has the same lock and
    /// manifest as HEAD's own commit, so each half reaches nothing, and a lock that is unreadable
    /// at the base reaches everything.
    #[test]
    fn the_root_delta_against_head_reaches_nothing_and_a_missing_base_everything() {
        let pkgs = real();
        let d = RootDelta::compute(&root(), "HEAD", &pkgs);
        let head_lock = ci_job::git(&root(), &["show", "HEAD:Cargo.lock"]).unwrap();
        let tree_lock = std::fs::read_to_string(root().join("Cargo.lock")).unwrap();
        if head_lock.as_deref() == Some(tree_lock.trim_end()) {
            assert_eq!(d.lock, Ok(BTreeSet::new()));
        }
        let gone = RootDelta::compute(&root(), "0000000000000000000000000000000000000000", &pkgs);
        assert!(gone.lock.is_err() && gone.manifest.is_err());
    }

    #[test]
    fn stamp_scope_binds_packages_files_features_and_resolved_base() {
        let package = |name: &str| Package {
            name: name.to_owned(),
            dir: format!("crates/{name}/"),
            graph: Graph::Workspace,
            lib: true,
            deps: Vec::new(),
        };
        let pkgs = Packages(
            vec![package("a"), package("b")],
            BTreeMap::new(),
            BTreeSet::new(),
        );
        let a = of(&pkgs, &["crates/a/src/lib.rs"]);
        let ab = of(&pkgs, &["crates/a/src/lib.rs", "crates/b/src/lib.rs"]);
        let scope = stamp_scope(&pkgs, &a, &"a".repeat(40));
        assert_ne!(scope, stamp_scope(&pkgs, &ab, &"a".repeat(40)));
        let mut stamped = stamp_of(&["tests"]);
        stamped.passes[0].scope = scope.clone();
        let mut candidate = Some(stamped.clone());
        match_scope(&mut candidate, &stamp_scope(&pkgs, &ab, &"a".repeat(40)));
        let decisions = local_decisions(&ab, &BTreeSet::new(), candidate.as_ref());
        assert!(
            decisions
                .iter()
                .find(|(t, _)| *t == Tier::Tests)
                .unwrap()
                .1
                .is_ok()
        );
        let mut candidate = Some(stamped.clone());
        match_scope(&mut candidate, &stamp_scope(&pkgs, &a, &"b".repeat(40)));
        assert!(candidate.unwrap().passed("tests").is_none());
        let mut candidate = Some(stamped);
        match_scope(&mut candidate, &scope);
        assert!(candidate.unwrap().passed("tests").is_some());
        assert_ne!(scope, stamp_scope(&pkgs, &a, &"b".repeat(40)));
        let reversed = Packages(
            vec![package("b"), package("a")],
            BTreeMap::new(),
            BTreeSet::new(),
        );
        let same = of(&reversed, &["crates/a/src/lib.rs", "crates/b/src/lib.rs"]);
        assert_eq!(
            stamp_scope(&pkgs, &ab, "base"),
            stamp_scope(&reversed, &same, "base")
        );
        let mut other = of(&pkgs, &["crates/a/src/lib.rs"]);
        other.app = Vitest::Related(["app/src/a.ts".to_owned()].into());
        assert_ne!(scope, stamp_scope(&pkgs, &other, &"a".repeat(40)));
    }

    fn stamp_of(tiers: &[&str]) -> gate_stamp::Stamp {
        gate_stamp::Stamp {
            tree: "a".repeat(40),
            path: PathBuf::from("/stamps/aaaa.json"),
            passes: vec![gate_stamp::Pass {
                head: "b".repeat(40),
                gate: "hylla-gate-lane-x".to_owned(),
                tiers: tiers.iter().map(|t| (*t).to_owned()).collect(),
                scope: serde_json::Value::Null,
                flakes: Vec::new(),
            }],
        }
    }

    /// A tier a passing gate ran on this exact tree is skipped and names the
    /// stamp; a tier the stamp lacks still runs; a tier asked for with --heavy runs regardless;
    /// with every suite stamped, tree-leaks has nothing to follow.
    #[test]
    fn a_stamped_tree_skips_exactly_the_tiers_its_pass_ran() {
        let pkgs = real();
        let p = of(&pkgs, &["crates/mapeq/src/lib.rs"]);
        let of_tier = |d: &Decisions, t: Tier| d.iter().find(|(x, _)| *x == t).unwrap().1.clone();
        let none = local_decisions(&p, &BTreeSet::new(), None);
        assert!(of_tier(&none, Tier::Tests).is_ok() && of_tier(&none, Tier::Clippy).is_ok());
        let s = stamp_of(&["tests"]);
        let d = local_decisions(&p, &BTreeSet::new(), Some(&s));
        let tests = of_tier(&d, Tier::Tests);
        assert!(
            tests
                .as_ref()
                .is_err_and(|w| w.starts_with("passed on this exact tree aaaaaaaaaaaa")
                    && w.contains("hylla-gate-lane-x")
                    && w.contains("/stamps/aaaa.json")),
            "{tests:?}"
        );
        assert!(
            of_tier(&d, Tier::Clippy).is_ok(),
            "a tier the stamp lacks runs"
        );
        // A stamp never turns a skipped tier into a run.
        assert_eq!(of_tier(&d, Tier::Coverage), of_tier(&none, Tier::Coverage));
        let ran: Vec<&str> = none
            .iter()
            .filter(|(t, r)| r.is_ok() && SUITES.contains(t))
            .map(|(t, _)| t.name())
            .collect();
        let all = stamp_of(&ran);
        let d = local_decisions(&p, &BTreeSet::new(), Some(&all));
        assert!(
            of_tier(&d, Tier::TreeLeaks).is_err(),
            "no suite ran, so no leak check"
        );
        let f = of(&pkgs, &["crates/hylla-foundation/src/lib.rs"]);
        let s = stamp_of(&["foundation"]);
        let d = local_decisions(&f, &parse_heavy("foundation").unwrap(), Some(&s));
        assert!(
            of_tier(&d, Tier::Foundation).is_ok(),
            "--heavy runs a tier whatever the stamp says"
        );
    }

    /// The recipe records a passing run's tiers against the tree it started on, before its
    /// verdict, and a failed record fails the gate.
    #[test]
    fn the_recipe_records_a_pass_against_the_tree_it_ran_on() {
        let r = recipe();
        let line = r
            .lines()
            .find(|l| l.contains("gate-plan --record"))
            .expect("the recipe records its pass");
        for want in [
            "step stamp ",
            "--tree \"$GATE_TREE\"",
            "--gate \"$GATE_NAME\"",
            "--tiers \"$GATE_RAN\"",
        ] {
            assert!(line.contains(want), "{want}: {line}");
        }
        let at = r.find(line).unwrap();
        assert!(
            at < r.find("GATE_DONE=1\nif").expect("the verdict"),
            "the stamp is recorded after the verdict"
        );
        assert!(
            r.contains("GATE_RAN=\"${GATE_RAN:+$GATE_RAN,}$1\""),
            "runs() no longer records the tiers it ran"
        );
    }

    /// Runs `script` under bash with a `cargo` on PATH that appends its arguments to a log and
    /// prints `stdout`, exiting `code`; a call whose arguments hold `FAKE_CARGO_FAIL_ON` (from
    /// `env`) exits 1 instead and prints nothing. Returns bash's stdout and the log.
    fn with_fake_cargo(
        script: &str,
        env: &[(&str, &str)],
        stdout: &str,
        code: i32,
    ) -> (String, String) {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("cargo.log");
        let fake = dir.path().join("cargo");
        std::fs::write(
            &fake,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\n\
                 if [ -n \"$FAKE_CARGO_FAIL_ON\" ]; then case \"$*\" in *\"$FAKE_CARGO_FAIL_ON\"*) \
                 exit 1;; esac; fi\nprintf '%s' {}\nexit {code}\n",
                sh_quote(log.to_str().unwrap()),
                sh_quote(stdout),
            ),
        )
        .unwrap();
        let mut perms = std::fs::metadata(&fake).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
        std::fs::set_permissions(&fake, perms).unwrap();
        let path = format!(
            "{}:{}",
            dir.path().display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let o = Command::new("bash")
            .args(["-c", script])
            .env("PATH", path)
            .env_remove("GATE_NO_STAMPS")
            .env_remove("GATE_HEAVY")
            .env_remove("GATE_BASE")
            .env_remove("FAKE_CARGO_FAIL_ON")
            .envs(env.iter().copied())
            .output()
            .expect("bash runs");
        (
            String::from_utf8_lossy(&o.stdout).into_owned(),
            std::fs::read_to_string(&log).unwrap_or_default(),
        )
    }

    /// The recipe's own `step()` and everything from its skip summary to the verdict: the part
    /// that decides whether a run records a stamp.
    fn recipe_verdict_tail() -> String {
        let r = recipe();
        let step = r
            .lines()
            .find(|l| l.starts_with("step() {"))
            .expect("the recipe defines step()");
        let from = r
            .find("[ -n \"$GATE_SKIPS\" ]")
            .expect("the recipe prints its skips before the verdict");
        format!("{step}\n{}", &r[from..])
    }

    /// A stamp tells every later gate on the same tree, and the pull request's proof, that this
    /// tree PASSED; a failed run that wrote one would let its tiers be skipped and the tree land. Runs the
    /// recipe's own verdict bytes: a failing run records nothing and fails, a passing run records
    /// once and passes, and a record that fails turns the pass into a failure.
    #[test]
    fn a_failing_gate_run_records_no_stamp() {
        let tail = recipe_verdict_tail();
        let base = [
            ("GATE_TREE", "t"),
            ("GATE_STAMP_SCOPE", "{}"),
            ("GATE_HEAD", "h"),
            ("GATE_NAME", "hylla-gate-lane-x"),
            ("GATE_RAN", "tests"),
            ("GATE_TARGET", "/nowhere"),
            ("GATE_SKIPS", ""),
            ("GATE_FLAKES", "/nowhere/gate-flakes/1-2"),
        ];
        let note = "xtask gate-flakes note --run /nowhere/gate-flakes/1-2";
        let record = "xtask gate-plan --record --tree t --gate hylla-gate-lane-x --tiers tests \
             --scope {} --head h --flakes /nowhere/gate-flakes/1-2";
        let script = format!("GATE_FAILURES=\"$SEED_FAILURES\"\n{tail}");
        let mut failing = base.to_vec();
        failing.push(("SEED_FAILURES", "\\n  FAILED: cargo nextest run"));
        let (out, log) = with_fake_cargo(&script, &failing, "", 0);
        assert_eq!(log.trim(), note, "a failing run recorded a stamp: {log}");
        assert!(out.contains("GATE_RESULT: FAIL"), "{out}");
        let mut passing = base.to_vec();
        passing.push(("SEED_FAILURES", ""));
        let (out, log) = with_fake_cargo(&script, &passing, "", 0);
        assert_eq!(
            log.trim(),
            format!("{note}\n{record}"),
            "a passing run reads its flakes, then records its pass once"
        );
        assert!(out.contains("GATE_RESULT: PASS\n"), "{out}");
        // The flake ledger's note is the verdict's suffix, word for word.
        let flaked = " (1 flakes re-run: e2e: playwright.config.ts [p] › a.spec.ts › t)";
        let (out, _) = with_fake_cargo(&script, &passing, flaked, 0);
        assert!(
            out.contains(&format!("GATE_RESULT: PASS{flaked}\n")),
            "the verdict does not name the flake: {out}"
        );
        let mut record_fails = passing.clone();
        record_fails.push(("FAKE_CARGO_FAIL_ON", "gate-plan --record"));
        let (out, _) = with_fake_cargo(&script, &record_fails, "", 0);
        assert!(
            out.contains("GATE_RESULT: FAIL") && out.contains("gate-plan --record"),
            "a record that failed passed the gate: {out}"
        );
        // A ledger that cannot be read fails the gate before anything is recorded.
        let mut note_fails = passing.clone();
        note_fails.push(("FAKE_CARGO_FAIL_ON", "gate-flakes note"));
        let (out, log) = with_fake_cargo(&script, &note_fails, "", 0);
        assert!(
            out.contains("GATE_RESULT: FAIL") && out.contains("load-flake ledger"),
            "an unreadable ledger passed the gate: {out}"
        );
        assert_eq!(
            log.trim(),
            note,
            "an unreadable ledger still recorded a stamp"
        );
    }

    /// E2e runs through `gate-flakes` with this run's ledger, so no step reaches the verdict
    /// without the re-run rule, and the vitest tiers are left to the hosted gate, never run here;
    /// `GATE_XTASK` is the xtask the plan built, at the path cargo's alias builds it to.
    #[test]
    fn the_recipe_runs_e2e_under_the_load_flake_rule() {
        let r = recipe();
        let flakes = "GATE_FLAKES=\"$GATE_TARGET/gate-flakes/";
        let defined = r.find(flakes).expect("the recipe names its flake ledger");
        assert!(
            defined < r.find("step() {").unwrap(),
            "GATE_FLAKES is set after step()"
        );
        // The real-app tier runs its job through the xtask the plan builds.
        assert!(
            r.find("GATE_XTASK=\"$GATE_TARGET/debug/xtask\"\n")
                .is_some_and(|at| at < r.find("step() {").unwrap()),
            "GATE_XTASK is not set before step()"
        );
        let keep = "--run \"$GATE_FLAKES\" --keep-in \"$GATE_ROOT\"";
        for want in ["hosted_only vitest-app", "hosted_only vitest-mobile"] {
            assert!(r.lines().any(|l| l == want), "no `{want}` line");
        }
        let joined = r.replace("\\\n", " ");
        let open = "if runs e2e; then\n";
        let block = joined[joined.find(open).unwrap()..]
            .split("\nfi\n")
            .next()
            .unwrap();
        let steps: Vec<&str> = block
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("step e2e "))
            .collect();
        assert_eq!(steps.len(), 1, "{block}");
        assert!(
            steps[0].ends_with(&format!("cargo xtask gate-flakes e2e {keep}")),
            "{}",
            steps[0]
        );
        let code: Vec<&str> = r
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .collect();
        assert!(
            code.iter()
                .all(|l| !l.contains("pnpm test:e2e") && !l.contains("node_modules/.bin/vitest")),
            "a step runs vitest or e2e outside the recipe's rules"
        );
        // `cargo xtask` builds xtask's dev profile into CARGO_TARGET_DIR/debug, so GATE_XTASK is
        // the binary the plan just ran.
        let alias = std::fs::read_to_string(root().join(".cargo/config.toml")).unwrap();
        let line = alias
            .lines()
            .find(|l| l.trim_start().starts_with("xtask"))
            .expect("the xtask alias");
        assert!(
            line.contains("run --quiet --package xtask --")
                && !line.contains("--release")
                && !line.contains("--profile"),
            "{line}"
        );
    }

    /// `GATE_NO_STAMPS=1` reaches the map as `--no-stamps`, and only then; the recipe's own plan
    /// line runs against a stand-in `cargo` that records what it was asked.
    #[test]
    fn gate_no_stamps_reaches_the_plan_as_no_stamps() {
        let r = recipe();
        let line = r
            .lines()
            .find(|l| l.starts_with("GATE_PLAN=\"$("))
            .expect("the recipe asks the map for its plan");
        let script = format!("{line}\necho \"plan: $GATE_PLAN\"");
        let ask = |env: &[(&str, &str)]| {
            let (out, log) = with_fake_cargo(&script, env, "GATE_PLAN_DONE=1", 0);
            assert!(out.contains("plan: GATE_PLAN_DONE=1"), "{out}");
            log
        };
        let with = ask(&[("GATE_TARGET", "/nowhere"), ("GATE_NO_STAMPS", "1")]);
        assert!(
            with.contains("gate-plan --shell") && with.contains("--no-stamps"),
            "{with}"
        );
        let without = ask(&[("GATE_TARGET", "/nowhere")]);
        assert!(
            without.contains("gate-plan --shell") && !without.contains("--no-stamps"),
            "{without}"
        );
    }

    /// `--no-stamps` drops the stamp, so a stamped tree plans exactly as an unstamped one, and it
    /// is refused outside the local gate's `--shell` plan, the only output stamps shape.
    #[test]
    fn no_stamps_plans_a_stamped_tree_as_unstamped() {
        let pkgs = real();
        let p = of(&pkgs, &["crates/mapeq/src/lib.rs"]);
        let s = stamp_of(&["tests", "clippy"]);
        let none = local_decisions(&p, &BTreeSet::new(), None);
        let ignored = honoured_stamp(Some(s.clone()), true);
        assert_eq!(
            local_decisions(&p, &BTreeSet::new(), ignored.as_ref()),
            none
        );
        let kept = honoured_stamp(Some(s), false);
        assert_ne!(local_decisions(&p, &BTreeSet::new(), kept.as_ref()), none);
        for args in [
            &["--no-stamps"][..],
            &["--no-stamps", "--github-output"][..],
        ] {
            let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
            let e = run(&root(), &args).expect_err("--no-stamps without --shell");
            assert!(e.to_string().contains("--no-stamps shapes"), "{e}");
        }
    }

    /// Each of the record's own flags, alone, is refused outside `--record`.
    #[test]
    fn a_record_flag_without_record_is_refused() {
        for args in [
            &["--flakes", "/r"][..],
            &["--head", "h"][..],
            &["--scope", "{}"][..],
            &["--tree", "t"][..],
            &["--gate", "g"][..],
            &["--tiers", "tests"][..],
        ] {
            let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
            let e = run(&root(), &args).expect_err("a record flag without --record");
            assert!(e.to_string().contains("go with --record"), "{args:?}: {e}");
        }
    }

    /// On a real checkout whose tree carries a recorded passing stamp, the `--shell` plan skips
    /// the stamped tiers naming the stamp, and `--no-stamps` plans them to run. Drives the path
    /// `run` takes with its parsed flags, through the bash assignments the recipe evaluates.
    #[test]
    fn no_stamps_runs_the_tiers_a_recorded_stamp_would_skip() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path();
        let git = |args: &[&str]| {
            let o = Command::new("git")
                .args(args)
                .current_dir(repo)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .unwrap();
            assert!(
                o.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "one"]);
        let tree = gate_stamp::clean_tree(repo).unwrap().unwrap();
        let stamped = ["tests", "clippy"].map(str::to_owned);
        let path = gate_stamp::record(repo, &tree, "hylla-gate-lane-x", &stamped)
            .unwrap()
            .expect("a clean tree records its pass");
        let pkgs = real();
        let p = of(&pkgs, &["crates/mapeq/src/lib.rs"]);
        let heavy = BTreeSet::new();
        let plan = |no_stamps: bool| {
            let (t, s, local) = local_plan(repo, &p, &heavy, true, no_stamps).unwrap();
            assert_eq!(t, Ok(tree.clone()));
            let lines = shell(repo, &pkgs, &p, &local, &t);
            (s, local, lines)
        };
        let has = |lines: &[String], want: &str| lines.iter().any(|l| l == want);

        let (s, local, lines) = plan(false);
        assert!(s.is_some(), "the recorded stamp is read");
        for t in [Tier::Tests, Tier::Clippy] {
            let r = &local.iter().find(|(x, _)| *x == t).unwrap().1;
            assert!(
                r.as_ref()
                    .is_err_and(|w| w.starts_with("passed on this exact tree")
                        && w.contains(&path.display().to_string())),
                "{}: {r:?}",
                t.name()
            );
            assert!(
                has(&lines, &format!("GATE_RUN_{}=0", t.name())),
                "{lines:?}"
            );
        }

        let (s, local, lines) = plan(true);
        assert!(s.is_none(), "--no-stamps honours no stamp");
        assert_eq!(local, local_decisions(&p, &heavy, None));
        for t in [Tier::Tests, Tier::Clippy] {
            let r = &local.iter().find(|(x, _)| *x == t).unwrap().1;
            assert!(r.is_ok(), "{}: {r:?}", t.name());
            assert!(
                has(&lines, &format!("GATE_RUN_{}=1", t.name())),
                "{lines:?}"
            );
        }
    }

    /// The recipe passes `GATE_HEAVY` through, so a heavy tier runs locally on demand.
    #[test]
    fn the_recipe_lets_a_heavy_tier_run_on_demand() {
        let r = recipe();
        let line = r
            .lines()
            .find(|l| l.contains("cargo xtask gate-plan --shell"))
            .unwrap();
        assert!(
            line.contains("${GATE_HEAVY:+--heavy \"$GATE_HEAVY\"}"),
            "{line}"
        );
    }

    /// A repo on `main` with one commit, then a `work` branch: `git` runs in it with a fixed
    /// identity, and fails the test on any error.
    fn branch_repo() -> (tempfile::TempDir, impl Fn(&[&str])) {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path().to_owned();
        let git = move |args: &[&str]| {
            let o = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .unwrap();
            assert!(
                o.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::create_dir(d.path().join("docs")).unwrap();
        std::fs::write(d.path().join("docs/notes.md"), "a\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "one"]);
        git(&["checkout", "-q", "-b", "work"]);
        (d, git)
    }

    /// The real-app tier reads a changed front-end file on both sides: an edit that removes the
    /// last native call, or deletes a file that held one, changes native behaviour too.
    #[test]
    fn a_change_that_removes_a_native_call_still_runs_real_app() {
        let native = "import { invoke } from \"@tauri-apps/api/core\";\nexport const a = invoke;\n";
        let plain = "export const a = 1;\n";
        let real_app = |change: &dyn Fn(&Path)| -> Result<String, String> {
            let (d, git) = branch_repo();
            let repo = d.path();
            git(&["checkout", "-q", "main"]);
            std::fs::create_dir_all(repo.join("app/src")).unwrap();
            std::fs::write(repo.join("app/src/native.ts"), native).unwrap();
            std::fs::write(repo.join("app/src/plain.ts"), plain).unwrap();
            git(&["add", "-A"]);
            git(&["commit", "-q", "-m", "app"]);
            git(&["checkout", "-q", "-B", "work"]);
            change(repo);
            let pkgs = Packages(
                Vec::new(),
                BTreeMap::new(),
                ts_imports::real_app_reads(repo).unwrap(),
            );
            let (_, _, p) = plan_since(repo, &pkgs, Some("main"), Target::Local).unwrap();
            p.decisions
                .into_iter()
                .find(|(t, _)| *t == Tier::RealApp)
                .unwrap()
                .1
        };
        // The control: a plain file's edit runs no real app; an added call does.
        let edit = |f: &'static str, text: &'static str| {
            move |repo: &Path| std::fs::write(repo.join(f), text).unwrap()
        };
        assert!(real_app(&edit("app/src/plain.ts", "export const a = 2;\n")).is_err());
        let added = real_app(&edit("app/src/plain.ts", native));
        assert!(
            added
                .as_ref()
                .is_ok_and(|w| w.contains("reaches native code")),
            "{added:?}"
        );
        let removed = real_app(&edit("app/src/native.ts", plain));
        assert!(
            removed.as_ref().is_ok_and(|w| w.contains("at the base")),
            "{removed:?}"
        );
        let deleted =
            real_app(&|repo: &Path| std::fs::remove_file(repo.join("app/src/native.ts")).unwrap());
        assert!(
            deleted.as_ref().is_ok_and(|w| w.contains("at the base")),
            "{deleted:?}"
        );
    }

    /// The guide no map rule names: tracked, it alone runs every tier.
    const PASTED: &str = "OpenRouter Claude Code Guide.md";

    /// A file pasted into the checkout and never added is never pushed, so it never widens
    /// the plan: the plan is the one the pushed change makes alone.
    #[test]
    fn an_untracked_file_never_widens_the_plan() {
        let (d, git) = branch_repo();
        let repo = d.path();
        std::fs::write(repo.join("docs/notes.md"), "b\n").unwrap();
        git(&["commit", "-q", "-am", "docs"]);
        std::fs::write(repo.join(PASTED), "pasted\n").unwrap();
        let pkgs = real();
        let (_, changed, p) = plan_since(repo, &pkgs, Some("main"), Target::Local).unwrap();
        assert_eq!(changed, vec!["docs/notes.md".to_owned()]);
        assert_eq!(p.everything, None, "{:?}", p.routes);
        assert_eq!(p.everything, of(&pkgs, &["docs/notes.md"]).everything);
    }

    /// The untracked file is named, with what that means, and an ignored one is not.
    #[test]
    fn an_untracked_file_is_named_and_an_ignored_one_is_not() {
        let (d, git) = branch_repo();
        let repo = d.path();
        std::fs::write(repo.join(".gitignore"), "*.log\n").unwrap();
        git(&["add", ".gitignore"]);
        git(&["commit", "-q", "-m", "ignore"]);
        std::fs::write(repo.join(PASTED), "pasted\n").unwrap();
        std::fs::write(repo.join("build.log"), "ignored\n").unwrap();
        assert_eq!(untracked_paths(repo).unwrap(), vec![PASTED.to_owned()]);
        assert_eq!(
            untracked_warning(PASTED),
            format!("gate-plan: untracked: {PASTED}: not pushed, not gated; commit it to gate it")
        );
    }

    /// The control: the same file committed is in the push, and, named by no rule, it runs
    /// every tier.
    #[test]
    fn a_tracked_file_no_rule_names_still_runs_every_tier() {
        let (d, git) = branch_repo();
        let repo = d.path();
        std::fs::write(repo.join(PASTED), "pasted\n").unwrap();
        git(&["add", PASTED]);
        git(&["commit", "-q", "-m", "guide"]);
        let (_, changed, p) = plan_since(repo, &real(), Some("main"), Target::Local).unwrap();
        assert_eq!(changed, vec![PASTED.to_owned()]);
        assert!(
            p.everything.as_deref().is_some_and(|w| w.contains(PASTED)),
            "{:?}",
            p.everything
        );
    }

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
