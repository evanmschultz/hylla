# Constitution detail — check commands and the pre-push gate

> Detail tier of the constitution, same authority. "this file" below means the constitution. Read this before running the gate or any
> Cargo command.

> **The hosted gate holds the merge.** `.github/workflows/hosted-gate.yml` runs the hosted gate on
> each pull request to main, on each push to main and on demand (see "Local entry points" below).
> Its `gate` check, green on the pull request's exact head commit, is the merge gate (AGENTS.md,
> "Git and worktrees"); no gate round runs on this Mac (card a62797e3-da9f-46eb-b543-914352be7c02).
> `.github/workflows/ci.yml` runs `format` (`cargo fmt --check` for the three cargo workspaces) and
> `dependencies` (osv-scanner and cargo-deny with our ignore files) on a free Linux runner: on each
> pull request to main, on demand, and the dependencies job once a day; it holds no merge.
> `.github/workflows/nightly.yml` runs the nightly jobs once a night and on demand, never on a push
> or a pull request; it holds no merge either. The parts below that describe a local gate round, the
> gate's checkout, a batch or a `ci-job changed` receipt describe xtask's local recipe; no merge
> needs it, and they are being cut (card ec2ebe12-81a3-436d-996d-5ab3549ffa5e). Composite actions,
> Dependabot configuration and the upstream-advisory configuration are removed.
> The other hosted, security and advisory duties remain owed; their replacement must be built and
> proven. [Release step](hylla://card/release-turn-github-ci-back-on) tracks the hosted rebuild.

## Check commands

```bash
cargo xtask check-mine # the checks a change reaches, before a ready call. The merge gate is the
                    #   hosted gate; its jobs are `ci-job` groups (xtask/src/ci_job.rs).
cargo xtask coverage # the tests under cargo-llvm-cov, judged against the 70% line floor.
                    #   Degrades to a REPORTED SKIP when cargo-llvm-cov is absent (`coverage()` in
                    #   xtask/src/main.rs). The push recipe never runs coverage. Scheduled
                    #   coverage is owed, not running.
cargo xtask size    # the size report: hylla-cli built in release mode with LTO, its size and the
                    #   biggest growth by crate. It never fails, and the push gate does not run
                    #   it; run it when a stable or a release is built.
cargo xtask feature-checks # hylla-fe-api checked with each declared feature alone, and none.
# EVERY cargo build lands in its checkout's own build folder under the declared scratch root, with
# no prefix. `.cargo/config.toml` includes the checkout's untracked `.hylla/cargo-build.toml`
# (`[build] target-dir = "<folder>"`), which the worktrunk pre-start hook (`.config/wt.toml`) writes
# from `hylla-build claim`, with `jobs` as half the cores outside the gate's checkout. A
# checkout without that file builds in `target/`: check with
# `cargo metadata --no-deps --format-version 1` (`target_directory`). CARGO_TARGET_DIR and
# `--target-dir` still win over the file; the recipe below sets its own dirs that way.
# WHY: a target dir outside the root fills a disk no cleanup is aimed at.
# The root is CASCADE_SCRATCH_ROOT: an absolute dir holding a `.hylla-scratch-root` marker that
# names the dir's real path (`xtask/src/scratch.rs`).
cargo check --locked -q          # quick sanity
cargo nextest run -p <crate>     # focused tests
```
Machine-specific paths live in AGENTS.md "This Mac: build folders and heavy runs" and skill `heavy-runs`, never here.

## Remaining hooks and local tooling

- Old Python process helpers are gone. Do not invoke `.claude/tools/` helpers.
- Hook removal requires scoped developer approval. Automation deletion does not prove that
  a session's hook wiring changed. Check the active configuration before relying on a guard.
- Read the current hook bytes and settings before relying on a hook. Local check ownership comes
  from `xtask/src/ci_job.rs` and the recipe, not a removed workflow or setup action.

## Mutation testing — never a gate

- **Agents do not mutate code by hand to test a test.** They run these tools, on changed code only,
  in their own lane. One exception: where the tools cannot reach, a checker may inject a temporary
  fault by hand in its own lane, to watch a guard fire, then remove it and show the restored code.
  A checker never repairs code.
- **Neither tool is a gate.** No gate or push step runs them, and a low score
  never fails anything. They run on demand. Scheduled mutation runs remain owed.
- **Every finding is a claim.** A surviving mutant may be a weak test, or an equivalent mutant
  (a change no test can see, such as dropping a fast path). An agent checks which before writing a
  test or changing code, and says which in its report.

### TypeScript: StrykerJS 10.0.0 (app/)

- Pinned exactly in `app/package.json`: `@stryker-mutator/core` and
  `@stryker-mutator/vitest-runner`. No type checker. Config: `app/stryker.config.mjs`.
- Run from `app/`:
  - `pnpm mutate:changed`: only the `app/src` files changed against `main` (committed since the
    merge base, plus uncommitted and untracked). `HYLLA_MUTATE_BASE=<ref>` sets another base;
    extra arguments go to `stryker run`, e.g. `pnpm mutate:changed -- --concurrency 2`.
  - `pnpm mutate`: every source file. Use a separate full run, not a lane's changed-code check.
- **It mutates IN PLACE.** Specs read files beside `app/` by relative path, which a copied sandbox
  breaks. Stryker keeps the originals in `app/.stryker/tmp/backup-*` and restores them when it
  ends. So: **no other agent edits the checkout while it runs**, and after a killed run, check
  `git status` and restore from that backup.
- Concurrency is declared: `STRYKER_CONCURRENCY` when set, else 4 test runners; `--concurrency <n>` for one run outranks both. Incremental: results in
  `app/.stryker/incremental.json` make the next run retest only changed code and tests. The
  summary's "All files" row also counts reused results for files outside this run's `--mutate`
  list; judge each file by its own row.
- Output (gitignored): `app/.stryker/report.html` and `report.json`.
- Trial, done: on `src/modules/editor/lib/eol.ts`, Stryker's initial run executed
  258 tests, the same 258 that `vitest related src/modules/editor/lib/eol.ts --run` runs. A
  deliberately weak spec (one in-range case for a clamp) left all 4 boundary mutants surviving.
- Known limit: TypeScript 7 has no JS API for Stryker's tsconfig rewrite. In-place mode skips the
  rewrite, so it does not bite today.

### Rust: cargo-mutants 27.1.0

- Installed as a tool at `~/.cargo/bin/cargo-mutants`, **never in `Cargo.toml`**.
- **Every run goes through the memory watchdog `hylla-mutant-watch`** (macOS only; card
  mac-restart-mutant-memory-2026-11-03). Build it first:
  `CARGO_TARGET_DIR=$GATE_TARGET cargo build -p xtask --bin hylla-mutant-watch`.
  - Launch with `CARGO=$GATE_TARGET/debug/hylla-mutant-watch`, so every cargo call passes through it.
  - Call `cargo-mutants mutants ...` directly, never `cargo mutants`: cargo sets `CARGO` to itself
    for a subcommand, and the watchdog would be skipped.
  - Test phases are watched: the whole tree's `phys_footprint`, sampled every 200 ms, is killed
    past the cap. Every other phase passes straight through.
  - The cap has ONE declared place: `<scratch root>/.hylla-mutant-cap.json`, key
    `mutants_memory_cap_bytes` (bytes). It is its own file, never a key in
    `.hylla-run-guards.json`: that file refuses unknown keys. No file or no key: 4 GiB per run. A
    file that cannot be read or parsed, or a zero cap, refuses the run.
  - A cap kill never reads as caught or as a pass. The watchdog holds the phase open until
    cargo-mutants' own test timeout ends it: the outcome is `Timeout`, and the scenario log carries
    `HYLLA MUTANT MEMORY CAP`.
  - **Always pass `--timeout`**, so the hold has a declared bound. With none, the watchdog kills
    itself after two hours.
- Run on the lane's changed Rust. Keep its mutation target separate from the baseline target:

```bash
git diff main > <scratchpad>/lane.diff
CARGO_TARGET_DIR=<scratch root>/hylla-gate-lane-<job>-mutants \
  CARGO=$GATE_TARGET/debug/hylla-mutant-watch \
  cargo-mutants mutants --in-diff <scratchpad>/lane.diff -p <crate> --jobs 1 --timeout 1800 \
  --output <scratch root>/hylla-mutants-<job>
```

- For xtask only, replace `-p <crate>` above with `-p xtask --test-tool nextest`: xtask's lock fixtures assume one process per test.
- **The Tauri crate is its own workspace,** and its config pins its baseline (`.hylla/cargo-tauri.toml`
  sets `build.target-dir`). `CARGO_TARGET_DIR` outranks the pinned config in cargo's own order, so the
  build goes to the mutants target. Its path deps point above its folder, which cargo-mutants' copy
  of the tree cannot follow (its Troubleshooting page: such a tree needs `--in-place`). So:
  - **`--in-place`, in a lane of its own** that nothing else uses while it runs, never in `main`: it
    edits the lane's files and puts them back.
  - **No `--jobs`:** cargo-mutants refuses it with `--in-place`.
  - From `app/src-tauri` itself, with a diff relative to that folder. No `-d`, `--dir` or
    `--manifest-path`.
  - **`git status --short` empty before and after.** A run killed midway can leave a mutated file;
    the orchestrator restores it, and nothing lands from the lane until it is clean.
  - Each baseline builds and tests the whole crate: about ten minutes under load.

```bash
git diff --relative=app/src-tauri --output=<scratchpad>/tauri.diff <merge base> -- app/src-tauri
cd app/src-tauri && git status --short && CARGO_TARGET_DIR=<scratch root>/hylla-gate-lane-<job>-mutants \
  CARGO=$GATE_TARGET/debug/hylla-mutant-watch \
  cargo-mutants mutants --in-place --in-diff <scratchpad>/tauri.diff --timeout 1800 \
  --output <scratch root>/hylla-mutants-<job>-tauri && git status --short
```

- Mutation builds can replace cached test binaries. Every artifact destination, including env,
  Cargo config, forwarded arguments and `.cargo/mutants.toml`, must use an absolute
  `<scratch root>/hylla-gate-lane-<job>-mutants` target. The shared guard rejects baseline targets.
  When inherited `CARGO_TARGET_DIR` names an absolute baseline lane directly under the scratch
  root, mutation destinations must be that baseline plus `-mutants`. Without that identity, the
  guard checks the path shape only; it does not prove lane ownership. A baseline name ending in
  `-mutants` is ambiguous and supplies no job identity. Plain `-mutants` targets need no creation
  stamp.
- Forwarded `--config` values use the direct Cargo file check. An existing file is refused even
  when its name looks like `net.retry=3`; that inline setting is allowed when no such file exists.
- Run from the source root. Source relocation and unreadable config fail loudly.
- `--in-diff` tests only mutants that overlap the diff. `-p` narrows to the crates you changed.
- **`--jobs 1` until the trial says otherwise.** cargo-mutants copies the tree once per job, but
  leaves `CARGO_TARGET_DIR` as it is, so parallel jobs would share one target dir and could
  overwrite each other's test binaries. That check is still owed.
- `--output` puts `mutants.out` under the scratch root, not in the source tree.
- **Trial status: not yet trialled across the workspace.** The owed trial checks that it reads the
  whole workspace, that parallel jobs keep their test binaries apart, and that a known-weak test
  shows up. Until that trial passes, results are hints, not evidence.

## 2.1 Pre-push gate recipe

**A GATE TESTS ONLY WHAT CHANGED.**

- Every gate, for a lane and for a push, runs only the tiers the changed files can affect.
- A declared map from paths to tiers decides. A path the map does not know runs everything, so an
  unknown change is never under-tested.
- A tier is skipped only by that map. The gate names every tier it skipped, and why.
- A tier that reaches changed code through another layer still runs: a storage change runs the
  browser tier, because that tier's server sits on storage.
- A docs-only change runs no test tier. A front-end-only change runs no cargo tests.
- The `timing` test group of `.config/nextest.toml` never runs in a round, whatever changed. It
  holds the board cost and speed tests, which seed big boards (up to 3,500 cards) or long
  histories and measure a read or a write, the three measures of the `hylla` program
  (`ingest_mcp_measure`, `ingest_row_measure`, `serve_start_measure`), and the front-end API's
  link and picker scale measures. Every round's nextest selection leaves it out
  (`not group(=timing)`, `gate_filterset` in `xtask/src/gate_map.rs`).
  It runs by name (`cargo xtask ci-job timing`) and in `cargo xtask ci-job nightly`, never before
  an app update. A cost regression therefore lands, and the next nightly run finds it.
- The hook suites (`python3 -B .claude/hooks/*_test.py`) run in `lint` of a merge run
  (`ci-job changed`) only when a path under `.claude/` or one of `xtask/src/ci_job.rs`,
  `xtask/src/gate_map.rs` and `xtask/src/pinned_python.rs` changed, or the plan runs everything;
  `hook_suites_inputs_changed` in `xtask/src/ci_job.rs` decides, and the summary names each
  left-out suite NOT SELECTED. The secret guard's suite keeps its own, narrower input list. A plain
  `ci-job lint` and `all` run every suite, so a tooling change to `.claude/hooks` lands by
  `ci-job lint` with all of them. `ci-job hook-suites` runs all of them by name, and so does
  `ci-job nightly`.
- The `deadline` test group runs in every round that reaches it, one test at a time. It holds the
  tests of behaviour with a time limit: the session daemon's open time limits, a dead daemon's
  typed error within its limit, the agent start deadline and stop, the land-forward retry wait,
  a search that answers within 2 s while work.db is held, and the run service tests' helper,
  which must kill a hung child by its 10 s deadline (`heavy_queue_service`). A deadline
  regression is red in its round. The Tauri crate's own `timing` group still runs in a round
  that reaches it, and so does a test outside both groups that seeds a big board.

**ONE MAP FOR THE RECIPE AND `ci-job changed`.**

- Both commands select work from `xtask/src/gate_map.rs`. There is no second map.
- The recipe runs format, clippy, reached Rust and front-end unit tests, typecheck and real-app,
  the last through `cargo xtask ci-job real-app`.
- `ci-job changed` never runs `real-app` or `e2e`: those run by name and in `ci-job nightly`,
  and the whole browser matrix that holds `e2e` (`e2e-full`) runs in the hosted nightly's
  `browser` job. A red one is a card, never a held merge (`OFF_ROUND_JOBS` in `xtask/src/ci_job.rs` holds `e2e`). `tauri-suites` stays in the round, less the Tauri crates' rustdoc check, which runs in
  the nightly's `docs` job.
- The recipe's default plan can defer `tauri-test`, `mobile-test` and `foundation` to the
  `ci-job changed` run, and `e2e` to `ci-job nightly`. A skip naming pull-request CI is stale
  wording, not evidence that a hosted job will run.
- `real-app` stays in the recipe because it drives the macOS desktop app. Its steps and its
  filter (`REAL_APP_FILTER` in `xtask/src/gate_map.rs`) have one home, `ci-job real-app`; the
  recipe and `ci-job nightly` both call it.
- To include deferred tiers in the recipe: `GATE_HEAVY=tauri-test,foundation` (or `all`).
  `GATE_RESULT: PASS` stays its only pass; it never replaces the changed-job receipt.
- **A tree a passing gate already tested is not tested again.** A passing run
  records the tiers it ran against HEAD's tree, in `<git common dir>/hylla-gate-stamps/<tree>.json`
  (`xtask/src/gate_stamp.rs`), so every worktree reads the same records. A later run on the SAME
  clean tree skips those tiers only when the resolved merge-base, tested package and vitest
  arguments, features and tier environment match. It names the stamp. Legacy tier-only records do
  not apply. The tree also binds the tracked recipe and tier config. Any difference runs them: an edit, an untracked
  file, or a commit that changes a byte. A run that starts with changes records nothing.
  `cargo xtask gate-run prune [--dry-run]` holds the store's limit: it removes each stamp no ref,
  worktree HEAD or lane commit reaches (`xtask/src/gate_run.rs`).
  `GATE_NO_STAMPS=1` runs everything the map selects.

**THE GATE TAKES THE WHOLE MACHINE; A RUN BESIDE IT IS CAPPED BY CONFIG.** No caller
passes a thread or job count, and the recipe sets none.
- **The gate's checkout is marked by hand:** an untracked, empty file `.hylla/gate-checkout` in
  `lanes/wt-batch3`. xtask reads it (`xtask/src/gate_checkout.rs`) for every nextest and vitest
  run it starts or plans. Without it, a run keeps its config's cap, so a builder who runs this
  recipe in its own worktree stays capped.
- **The gate marks its end-to-end job:** in the marked checkout, `ci-job e2e` (alone or under
  `ci-job nightly`) writes the file `gate-e2e-running`, holding its process id, in the folder that
  holds the gate's build folder, and removes it when the job ends, on pass or fail. A job reused
  from an earlier pass writes nothing. While the file exists, other sessions start no heavy run.
  No landing waits on it: no round runs the e2e job.
- **Every `ci-job` run applies two limits to its build folders at its start and at its end**, on
  a pass and on a failure (`xtask/src/build_trim.rs`). The saved-state size limit applies only at
  the end: at the start it would remove the least recently used variants, often the ones the run
  is about to use. A failed trim prints a warning and never changes the run's result. Cargo trims
  neither its saved compile state nor its old build output. The trim holds cargo's lock files in every profile folder first, making any that do not exist
  yet (a dry run makes none and holds only those that exist); a folder a build holds is skipped
  whole, with a line that says so. Never anything else,
  never `cargo clean`. It checks the checkout's build folder and, with a declared
  `CARGO_TARGET_DIR`, its `-tauri` and `-mobile` siblings. Only a folder that holds cargo's
  `.rustc_info.json` is a build folder; a root folder never is. A profile folder is
  `<build folder>/<profile>` or `<build folder>/<target>/<profile>`, never one inside a nested
  build folder.
  - **Saved compile state** (`xtask/src/incremental_cap.rs`), in `<profile>/incremental`. First it
    removes each crate variant folder that no build touched for 48 hours
    (`XTASK_INCREMENTAL_MAX_AGE_HOURS`, `0` off). Then, at a run's end only, if what is left
    still passes 15 GiB,
    or 40 GiB in the gate's checkout (`XTASK_INCREMENTAL_CAP_GIB` overrides both, `0` off), it
    removes the least recently used variant folders
    first and stops as soon as the rest is at or under the limit. A variant whose last use cannot
    be read is reported and kept.
  - **Build output**, in `<profile>/deps`, `.fingerprint` and `build`. Their entries group into
    units by the shared 16-hex hash in their names. Units group by cargo's fingerprint records
    (`.fingerprint/<package>-<hash>/<record>.json`) less the dependencies, the local files and
    the compiler: one group is one package's one target in one mode, profile and feature set,
    from one source path. In each group it keeps the newest 3 units by the newest write of any of
    their files (`XTASK_OBJECT_KEEP_PER_CRATE`, `0` off), and at a run's end every unit written
    during the run. Then it keeps each unit a kept unit was built on, and theirs in turn, as the
    records name and as the fingerprint hash each unit stored finds it: in the same profile folder,
    and for a cross build's `<target>/<profile>` in the host's `<profile>` too. Every unit that
    stored such a hash stays. All profile folders of one build folder are planned before anything
    goes. It removes the rest, whole. Never by read time, never by age alone: a group of 3 or
    fewer loses nothing. A unit with only a fingerprint is a doc build or an example. A doc build
    is ranked in its own group like any other. An example's output is in `<profile>/examples`,
    which the trim does not read, so an example unit is kept and counted. An entry with no unit
    hash, a unit of a shape it does not know, and a unit whose records or stored hash it cannot
    read are kept and counted too. Such a unit whose records it can read still keeps what it was
    built on; the others keep nothing, and what they were built on stays only by its own rank. An
    empty or missing stored hash is not an unreadable one: cargo empties it before it rebuilds the
    unit and reads a missing one as dirty, so that unit is ranked like any other.
- **One build folder by hand:** `cargo xtask build-trim <build folder>` prints what both limits,
  as at a run's end, would remove, with the same settings; only `--delete` removes it. The
  saved-state size limit is the gate's 40 GiB when it runs in the gate's checkout, whatever folder
  it trims, so trim the gate's folders from there.
- **Old object files by age, by hand** (`xtask/src/object_prune.rs`).
  `cargo xtask object-prune <build folder>` reports the units no build read or wrote for 24 hours
  (`XTASK_OBJECT_MAX_AGE_HOURS`, `0` off) and what 12, 24 and 48 hours would free; only
  `--delete` removes them, and it refuses while a cargo build holds the folder's lock.
- **Whole build folders, by hand** (`xtask/src/build_empty.rs`). `cargo xtask build-empty
  <folder>...` takes build folders directly on `/Volumes/HyllaBuild` or `/Volumes/HyllaGate`, or
  their `debug`, `release`, `doc`, `package`, `tmp`, `nextest` or target-triple folder. It empties
  a lane's build folder and keeps its owner marker and `CACHEDIR.TAG`; it removes a stray folder
  whole when it looks like cargo build output. It refuses the tools' folders, the stable build's,
  sccache's, a lock, open files (`lsof +D`) and a held cargo lock, in any letter case, and exits 77
  when it refused one. It refuses the main checkout's warm build (`hylla-build-main` and its
  `-tauri` and `-mobile` siblings) unless `--main-build` is given; the next tool install then
  rebuilds it. A folder swapped or replaced after the checks is refused: removal goes through a
  handle opened on the build folder. It never removes anything on a volume mounted inside a build
  folder: it refuses that folder. Only `--delete` removes, and each folder's line is appended to
  `/Volumes/HyllaBuild/build-empty.log` as it is done.
  With `--skip-busy`, a folder a cargo build holds or with a file open is skipped, not refused: it
  prints `skipped <path>: <why>`, does not make the exit 77, and the last line counts the skips. An
  `lsof` that cannot run still refuses.
- cargo: the worktrunk pre-start hook (`.config/wt.toml`) writes `[build] jobs` as half the cores
  into each new worktree's `.hylla/cargo-build.toml`. The gate's fixed checkout (folder `wt-batch3`)
  and the main checkout carry no cap. The hook matches the folder name: the marker cannot exist
  before the worktree does.
- vitest: each project's config takes `XTASK_VITEST_WORKERS`, default 4. In the marked checkout the
  gate's own vitest runs (`ci-job frontend-unit`) set
  `XTASK_VITEST_WORKERS=100%` in their environment. Never `--maxWorkers`: vitest ranks a project's
  own config above it. A project whose files must not run together sets `fileParallelism: false`.
- nextest: each config xtask runs (`.config/nextest.toml`, and each Tauri crate's own) caps
  `default` at 6 tests, half of the 12-core reference machine; nextest takes no share of the cores.
  Its `gate` profile inherits `default` and runs on every core. In the marked checkout the plan
  sets `GATE_NEXTEST_PROFILE` to `--profile gate`, and the recipe's nextest runs take it, as do
  `ci-job test`, `ci-job tauri-suites`, `cargo xtask foundation`, `cargo xtask test` and coverage
  (by `NEXTEST_PROFILE`). The real-app tier keeps its `gate-flakes` profile, capped: its painting
  tests run one at a time, so the cap never binds. Its weights hold in every run:
  - The `timing` and `deadline` test groups each run their members one at a time, so no member
    competes with another for the cores it measures. `.config/nextest.toml` names each member with
    its reason; the Tauri crate's config has its own `timing` group. No round runs the root
    `timing` group, and every round runs `deadline` (above). `ci-job timing` runs `timing` alone
    and keeps nextest's refusal of a filter that selects no test.
  - A test that starts a language server or a compile takes two slots (`threads-required = 2`);
    a foundation test takes four.
  - `xtask/tests/nextest_groups.rs` fails when a name these weights carry leaves the tree, and
    when a config's `default` is not capped or its `gate` does not take every core.
- Playwright keeps its own default.

**A LOAD FLAKE IS RE-RUN, NEVER HIDDEN.**

- A test that times out while the machine is loaded is re-run alone, by its exact id, twice. It
  counts only if both re-runs pass.
- Only a timeout is re-run. A wrong value is a real failure and is never re-run.
- The first failure's log is kept. The gate result names every re-run test ("PASS, 2 flakes
  re-run").
- Every flake becomes a card at once and is fixed: made fast and deterministic. Never raise a
  timeout to hide it.
- Local `ci-job e2e` uses `webkit-1280x800`; `ci-job e2e-full` runs the full matrix, through
  `gate-flakes e2e` (this rule, Playwright's own retry off).
  **Until release, a batch runs only the browser specs the gate map links to its changed paths;
  shared code links to every spec.** Unknown paths run everything.
  Full browser and accessibility coverage remains required at release.
  nightly.yml's `browser` job runs the full matrix each night in six shards (below); `ci-job
  nightly` runs `e2e`, its one project, and not the matrix. Each shard's run summary lists every red case and
  every flake, by test (file › titles › project), with its class and its re-runs, and names the
  artifact that holds its evidence; orch copies each onto its test's card. No workflow step writes
  to the board.
  A retry-only pass of `ci-job e2e` fails when the local producer sets `--fail-on-flaky-tests`
  (`E2E_FAIL_ON_FLAKY` in `xtask/src/ci_job.rs`); it is not a clean first pass.
- **The recipe does the re-run itself** for `e2e` and the real-app tier, through
  `cargo xtask gate-flakes` (`xtask/src/gate_flakes.rs`). The vitest tiers run on the hosted gate
  only: there `ci-job frontend-unit` reads vitest's reports with the same readers and re-runs a
  test that only timed out alone, twice (`xtask/src/ci_job/reruns.rs`), and names each flake in its
  job summary; the ledger, `GATE_FLAKE_CARD:` and the stamp's `flakes` below are the recipe's:
  - The failed tests come from the tool's own reports, never from console text: Playwright's
    `--reporter=json`, and for vitest its `--reporter=json` plus the gate's second report,
    `xtask/src/gate_flakes_vitest_reporter.mjs`, through vitest's Reporter API. vitest's JSON report
    has no field for an error outside a test (a `beforeAll` or `afterAll` hook, a file that did not
    collect) or an unhandled error, so beside a timed-out test it reads as the timeout alone.
  - **It fails closed.** Each of these is real, and fails the step:
    - an error outside any test, an unhandled error, or an interrupted run;
    - a failed suite the report counts that no failed test sits under (two sibling describes with
      one title count as one, so that case fails too), or a run that did not succeed with no
      failed test;
    - two vitest reports that do not describe one run;
    - a test that did not run and declares no skip (Playwright: skipped with no `skip` or `fixme`
      annotation; vitest: still pending at the end).
  - **A Playwright serial group is one unit.** After a test in a serial group fails, Playwright
    skips the rest of the outermost serial suite, with no annotation. When every failure in such a
    group is a timeout, the whole group is re-run alone, twice, and every test in it must run and
    pass. When its failure is real, the group is no flake, and every test it stopped is real too.
  - Each test that only timed out is re-run alone, by its exact id (vitest: its file and its
    anchored full name; Playwright: a `--test-list` line naming config, project, file and titles,
    one line per test of its group), with its config's own arguments, up to twice. The first
    failed re-run ends it, and the step fails.
  - **A Playwright re-run declares `E2E_PROTOCOL_CAPTURE=1`**, so a re-run that fails
    keeps its browser protocol capture beside its trace (`app/tests/e2e/README.md`). The first
    run declares nothing: the capture costs every test wall time, and a normal gate tier stays
    off. The hosted nightly's `browser` job re-runs through this rule, so its re-runs keep the
    capture too.
  - **Playwright's own retry is off in every `gate-flakes e2e` run** (`--retries=0`): the configs
    retry once where `CI` is set, which would run every failure again, not only a timeout.
  - **The step lists its cases.** A step that ended red or with a flake writes
    `<run>/<suite>/reds.tsv` (`REDS` in that file): one line per case, with the test, its class
    (failed not by a timeout, timed out, did not run, or outside any test), its re-runs alone ("never
    re-run", or "n of 2 passed alone") and the first line of the reason.
  - **Load is logged.** Each flake records the load at its first failure
    (sampled every 5 s through the first run) and at the start of each re-run, in the ledger, the
    stamp's flake entry and the pull request's body.
  - What counts as a timeout is a closed list (`Signal` in that file): Playwright's result status
    `timedOut`; a Playwright error with a `Timeout: <n>ms` header line, `Timeout <n>ms exceeded`,
    or `timeout of <n>ms`; vitest's `Test timed out in <n>ms.` or `Hook timed out in <n>ms.`, or
    the line `Error: STACK_TRACE_ERROR`, which vitest 4.1.11's JSON report records in their place
    (a test holds that reading to the pinned vitest); and `Timed out in waitFor!` or
    `Timed out in waitUntil!`. Every error of the attempt must be one, except that under
    `timedOut` the page call the timeout's teardown cut short ("Target page, context or browser
    has been closed") is part of the timeout, and so is a `locator.press` or an `expect(...)` the
    budget cut short: one that names, exactly, the same result's own `Test timeout of <n>ms
    exceeded.` (the expect on a line `Error: Test timeout of <n>ms exceeded.`).
  - **A web-first assertion reads as a timeout.** `expect(locator)…` retries until its own
    deadline, so one that kept a wrong value also fails with a `Timeout: <n>ms` line, and the list
    above re-runs it alone like any timeout.
  - **Not a timeout, so never re-run:** a wrong value; a test's own helper that throws its own
    words (`settings-models.spec.ts` "backend readiness timed out after"); `vi.waitFor` ending with
    its callback's last error; a run-level error (a web server that did not start, global setup, a
    file that did not load); a vitest hook that timed out; `interrupted`; a report that disagrees
    with the exit status.
  - The step prints `GATE_FLAKE_CARD:` for each flake, with its first failure kept in a
    `hylla-evidence-flake-*` dir under the scratch root; the orchestrator writes the card.
  - The verdict reads `GATE_RESULT: PASS (N flakes re-run: <ids>)`, and the stamp records the ids
    with their load (`flakes`), which the pull request's body names. `e2e-full` is
    recorded only when every e2e test ran and passed, first time or alone twice.
  - `gate-flakes e2e` runs every config `test:e2e` runs, the warm-entry controls and expiry
    configs included, and reads and judges each config's report.
  - **The real-app tier** (`gate-flakes real-app`) runs the filter once under nextest's
    `gate-flakes` profile, whose JUnit report (`app/src-tauri/.config/nextest.toml`) names each
    failed test by binary id and name. Its reader takes only the shape nextest writes; any other
    shape fails the step as real. A failed real-app test is a timeout only by one of three:
    - nextest's own slow-timeout (failure type `test timeout`);
    - its one panic led by the typed bound marker (`app/tests/fixture-bound-protocol.json`), which
      only an owned harness deadline raises: `until_ok`, `until_project`, the WebDriver `/status`
      wait, and a WebDriver request whose client timed out (`app/src-tauri/tests/real_app/mod.rs`);
    - its specs' vitest run, which the harness keeps for the gate with the gate's second report,
      where every failure is a timeout by the vitest rules above and nothing failed outside a test.
      The specs' driver raises the marker for its own request deadline (an abort timeout, never a
      refused connection) and for a poll that only the clock ended (`app/tests/real-app/webdriver.ts`).
    A wrong value after a stall is real: no report can tell it from a bug, so such a test is fixed
    to wait on what it checks.
- The map narrows a spec-only change. When every e2e cause is a top-level
  `app/tests/e2e/*.spec.ts`, a mapped e2e run takes those specs and the settled-summary ledger
  spec. Only `ci-job changed` maps a run, and it leaves e2e out, so no run narrows today.
  The ledger spec lists every spec file, so it always joins.
  - The specs run at desktop width, on both the WebKit and the Chromium desktop projects.
  - `board-poll` runs in the quiet config. `board-send` also runs in the stale config.
  - Any shared path runs the whole tier: a helper, a file in a folder under `app/tests/e2e/`, a
    config, a setup file, front-end source, the devserver, or a path the map cannot place.
  - The plan prints the specs as `GATE_E2E_SPECS`. The recipe's `GATE_HEAVY=e2e` and plain
    `ci-job e2e` stay whole.
- Every mapped local e2e gate runs the warm-entry controls and expiry configs.
  They run whole, with no browser-project, spec-path or shard filter. The expiry check waits
  for the real **30-second** setup deadline; this cost is required, not an optional slow check.

**THE MAP IS `cargo xtask gate-plan` (`xtask/src/gate_map.rs`).** The recipe below asks it once
and runs only what it selects.
- **What it compares:** the tracked tree against the merge-base of `GATE_BASE`. Unset, that is
  the upstream, else `origin/main`: for a push, the pushed range. A lane sets `GATE_BASE=main`.
  An untracked file is never pushed, so it never widens the plan: each one is named as
  "untracked: … not pushed, not gated; commit it to gate it".
- **How it selects:** `RULES` maps path shapes to tiers. A path inside a Rust package selects it
  and every package that depends on it through a path dependency, in all three Cargo graphs
  (`cargo metadata`). `READS` adds the files a package's tests read from outside it, and
  `VITEST_READS` the files an app test reads by path, in its own folder or another (a Rust file,
  a seed, a style sheet): a change to one runs that test, or every test that imports the
  test-support file that reads it. A phone source file (`mobile/src-tauri/src/*.rs`) also selects
  the desktop crate, whose shipped-command lock reads every one. A front-end
  file the Tauri crates' vitest contract specs import, at any depth, selects that crate, and so does
  what vitest reads to run those projects: `app/vite.config.ts`, `app/package.json`, the app's
  lock and workspace file, `app/tsconfig.json`, and the IPC shim the `desktop-link` project's
  plugin swaps in (`CONTRACT_CONFIG` in `xtask/src/ts_imports.rs`).
- **The root lock and manifest:** a root `Cargo.lock` change selects only the
  workspace members whose resolved dependencies changed, from the base's lock against the tree's
  (`xtask/src/cargo_delta.rs`). A changed `[workspace.dependencies]` entry selects the members that
  inherit it, and their dependents. Any other root `Cargo.toml` change (`[profile]`,
  `[workspace.lints]`, members, `[patch]`, `[workspace.package]`), `rust-toolchain.toml`, or a lock
  that cannot be compared selects everything, and says why. `owned-pins`, `lint` (cargo-deny bans)
  and local `deps-security` are still selected on any lock change. `frontend-static` and its
  `licence lists current` are not: the About page's lists read only the two Tauri graphs, which
  resolve from `app/src-tauri/Cargo.lock` and `mobile/src-tauri/Cargo.lock`, and a change to
  either of those selects `frontend-static`.
- **A version bump alone runs only the tests of the code that reads the version.** `ci-job
  changed` first asks whether the change only moves the shared version
  (`xtask/src/version_bump.rs`). It parses each changed file before and after, never its text
  lines. The root `Cargo.toml` must move `[workspace.package] version`. Beyond it, a workspace
  member's or `app/src-tauri`'s manifest may move only `[package] version` and a path
  dependency's `version`; the root lock and `app/src-tauri/Cargo.lock` only the `version` of
  their path packages, every one that inherits the shared version; and `app/package.json` and
  `app/src-tauri/tauri.conf.json` only their `version`, and both must move. Each moves from the
  old shared version to the new one, the same everywhere. Any other difference, or any other file
  (the phone app's version files and manifests among them), and the change selects as any change
  does. A
  batch that carries a bump and code is therefore no bump: today the root manifest's
  `[workspace.package]` change selects everything. When the proof holds, the run takes its first
  steps (the format checks and the locked reads), `deps-security`, the `build` job (`cargo
  build --locked --workspace --all-features`, then `cargo build --locked` of each app manifest in
  its own sibling folder), and the `test` job for the packages whose tracked Rust files outside
  `xtask/` read the package version directly or through clap, with their dependents, as the gate
  map selects them for those files. `hylla-checks` and `hylla-deps` store the version in edge
  provenance, so the first ingest after a bump rewrites those edges and an ingest checkpoint's
  digest moves. `hylla-sessions` uses the version for its ingest build stamp. `hylla-cli`,
  `hylla-mcp` and the launcher report it. Only the readers inherit the shared version; every other
  workspace member keeps its own fixed version (a test in `xtask/src/version_bump.rs` holds
  this), so a bump rebuilds only the readers and the members that depend on them. No clippy or
  doc runs; the summary names every other job NOT SELECTED with the bump.
- **Unknown runs everything:** a path no rule names, `.github/` and the gate's own code under
  `xtask/` run every tier. The gate's own code is what a hosted job runs or plans with: the module of
  each `cargo xtask` command a hosted workflow starts (`ci-job`, `gate-plan`, `build-trim`), every
  module that code names, `main.rs`, `lib.rs` and `Cargo.toml`. Every other xtask file reaches
  xtask alone, as a leaf package's file does, but `check-mine` and `build-empty`, which the local
  plan still judges by every tier: the run service (except `config.rs` and `operator_job.rs`,
  which define the constants the gate checkout takes from it), `heavy-run`, the programs under
  `xtask/src/bin/`, the mutant watchdog, `gate-proof` and the other commands no hosted job
  starts, the coverage floor's judge, the
  scratch root's check, the test-program check that only xtask's own tests run, and
  `xtask/tests/`. Each is a rule in `RULES`. `xtask/src/gate_map/hosted_reach.rs` fails when a
  hosted job's code reaches a narrowed file or a workflow starts xtask in a form it cannot trace.
  A new xtask file runs every tier until a rule narrows it; a new file under the run service's
  folder, `xtask/src/heavy_run/` or `xtask/src/bin/` is a local tool (below), and one under
  `xtask/tests/` reaches xtask alone. A file
  in a module declared only for macOS (a `mod` line under a platform gate, or in a file gated from
  the inside, above it, as most of the run service, the mutant watchdog and the run service tests'
  helper are) brings the macOS test job
  (`mac-crates`), as a file that holds such a gate itself does.
- **Local tools keep only the hosted checks that still read them.** Some paths are tools only
  this Mac runs, and nothing of Hylla uses them for users: worktrunk's hooks (`.config/wt.toml`,
  whose hooks run the build-folder cleaner) and the list of ignored files a new worktree copies
  (`.worktreeinclude`), the explainer kit (`.hylla/explain-kit/`), the contributor
  configuration and hooks (`.claude/`, `.githooks/`), xtask's
  commands no hosted job starts (the narrowed ones above, `check-mine` and `build-empty`), and
  the run service's and the mutant watchdog's tests under `xtask/tests/`. Their rules carry
  `LocalTool`. Hosted lint still compiles the whole workspace and runs the hook suites, the
  guards below still read every tracked file, and xtask's tests still compile and read these
  tools. So the hosted plan (`gate-plan --github-output`, its carry and its push base) gives a
  local tool's path only those checks: `lint`, xtask's tests (`test`, with xtask the one test
  package), the phone suite's team-id search (`frontend-unit`) and, on a pull request, xtask's
  rustdoc check (the hosted gate's `docs` job); an xtask file also brings the
  macOS test job for xtask when it holds macOS code. It reaches no other package and never every
  job, and a local tool outside xtask never brings the macOS test job. The local plan
  (`ci-job changed`, `check-mine`, this recipe) selects for them what it selected before, but for
  worktrunk's two files: their hooks' test lives in the local tools' own repository (`tools/`),
  so in this repository they reach no package and nothing here tests them. A
  change that touches other paths too keeps their whole plan. The agent launcher
  (`.hylla/launcher/`), `scripts/`, `AGENTS.md` and `.hylla/constitutions.json` are not local
  tools. `LOCAL_TOOL_MODULES` in `xtask/src/gate_map/hosted_reach.rs` names each local xtask
  module, and its tests fail when an xtask module has no class or two.
- **It says why:** each changed path, what it selected, every tier as RUN or SKIP with a reason,
  and which jobs the distinct local checkpoint selects.
- **Guards that read every tracked file** (`lint`, the phone suite's team-id search) run for any
  change that is not prose. A change to this file runs `gate-tests`: xtask's tests read and run the
  recipe below. So does a change to `docs/constitution/architecture.md`, `preamble.md`,
  `crates.md` or `docs/MVP_EXECUTION_PLAN.md`: xtask's doc-foundation and doc-counts tests hold
  them to the code. None of these five is prose, so none lands as docs only. xtask's own suite
  (`gate-tests`) runs for any change that is neither prose nor front end, since it reads every
  package's source. So a front-end change does not run xtask's tests that read front-end files;
  lint holds what those tests would see instead: `front-end scans` (the contract walk, the native
  scan and their controls, `ts_imports::tree_problems`; the app tests' folder walks and path
  reads, `gate_map::app_test_problems`) and `e2e parity` (the e2e job's configs,
  their warm-entry and narrowed-spec anchors, the vitest pins).
- **Narrowing:** `clippy` and `discovery` build `--workspace --all-features`, and so do the `tests`
  partitions, which then run only the reached packages through a nextest filterset
  (`-E 'package(=a) | package(=b)'`). `doctests` take `-p` for the reached libraries.
  The app's vitest takes `vitest related` when only app code and tests changed. A script anywhere
  under `app/tests/`, `e2e/` and `real-app/` too, also runs `app/tests/signal-sites.test.ts` and
  `screenshot-paths.test.ts`, and one under `app/tests/e2e/` `axe-chains.test.ts` and
  `e2e-failure-evidence.test.ts`: they read every script there, and no test imports what they
  read. Any file under `app/src/` but five JSON files with rules of their own, which no walker
  reads, runs the app/src walkers (`APP_SRC_WALKERS` in `xtask/src/gate_map.rs`: touch size,
  device words, storage names, fonts, the phone terminal font size, zoom, the settings index,
  hard px, rem font sizes, safe area, type sizes, pills, class strings, licences, hover titles and
  window focus). `cargo xtask check-mine` runs those walker files by name, not their folders.
  Lint's `front-end scans` fail when a test that lists a folder is not named, or a `WALKS`
  walker is gone or not run by a file it walks, and xtask's tests when a rule that can match a
  walked file does not name its walker.
- **Coverage never runs on a push:** it reruns every Rust test instrumented, so the
  push gate would run them twice. No gate runs it; a person runs `cargo xtask coverage` by hand.
  Any plan reason saying "weekly on GitHub" is stale; scheduled coverage remains owed.
  `the_push_gate_runs_the_rust_tests_once` holds the map to the no-repeat rule.
- **A front-end-only change selects e2e, and real-app only when it reaches native code.** No
  round runs either: `ci-job nightly` does. The map
  selects real-app for a changed front-end file whose text reaches native code (Tauri, the
  bridge, a window, the clipboard, drag and drop) now or at the base, or that a real-app spec
  imports (`ts_imports::real_app_reads`). Every other front-end file is judged by vitest and
  the browser tier. Both tiers build their
  backend from this checkout, in the gate's own build dirs: a Rust build is slower, never less
  true, since it tests this head's backend.
  `cargo xtask gate-plan --backend --path <p>...` still answers whether a change set could run on
  prebuilt binaries (`prebuilt_backend` in `xtask/src/gate_map.rs`).
- **Why the build is workspace-wide:** cargo unifies features over the selected packages only, so
  under `-p` a dependency can resolve to other features than under `--workspace` and build a
  second time. `ci-job changed` keeps its test build, clippy and rustdoc check `--workspace` for
  the same reason (a gate round leaves the rustdoc check to the nightly, below), and its foundation ratchet runs inside the test build
  (`--workspace --all-features -E 'package(=hylla-foundation)'`). Measured in a gate round: the
  ratchet's own `-p hylla-foundation --all-features` build, right after the workspace test build,
  compiled 11 workspace crates again in 2 m 22 s. Measured with `cargo tree`: a `hylla-model` + `hylla-storage` closure resolves
  `tokio`, `serde` and `syn` without features the workspace turns on. clippy and discovery build
  `--workspace --all-features`, so the same scope in the partitions leaves every unchanged crate
  Fresh. The filterset is intersected with nextest's `default-filter`, so the foundation stays out.
- **The cost of `-p` on doctests:** rustdoc compiles every doctest afresh on each run, so a
  workspace doctest run would build every crate's doctests for one change. `cargo test --doc -p`
  instead builds the reached libraries under their own feature set.
- **Held to the source:** `every_read_out_of_a_package_is_routed_to_its_reader` scans every
  package for reads out of its own directory, of a file or a whole folder, and fails when a change
  to one would not reach the reader. A read the map leaves unrouted is named there, with why, in
  `UNROUTED_READS`, and the test fails when the map routes a row's read.
  `the_recipe_asks_the_map_about_exactly_its_tiers` holds this recipe to the map's tiers.
- **What it cannot see:** a read built from a path the scan cannot resolve, and a front-end test's
  `fs` read, which `vitest related` does not follow. The rules route the ones in the tree today.
`cargo xtask ci-job changed` runs the local jobs the same map selects.

**Before a ready call, a builder runs `cargo xtask check-mine`**, plainly in its own checkout, as
the builder rule "run check-mine before a ready call" says: it runs what this map says the change reaches and sends
its own heavy parts through the run service. The hosted gate runs
the whole-workspace clippy, the rustdoc check of the reached packages (every package after the
merge, on main's push run), and the whole front-end suite (card a62797e3-da9f-46eb-b543-914352be7c02).
`cargo xtask gate-plan --base main` alone prints what the lane owes without running it.

**LAND THROUGH A PULL REQUEST.** The one proof is the hosted gate's check `gate`, green on the pull
request's exact head commit (card a62797e3-da9f-46eb-b543-914352be7c02). A docs or rules change, the install script and a tooling change land with no `gate` check, as AGENTS.md "Git and worktrees" says.

**Only after `gate` passes, orch lands the pull request**, with `lane land --hosted`
(skill `orch-landing`), or by hand with git and `gh` for a change `lane land` does not
take:
- Check the `gate` result on the exact head SHA first. A red, pending or missing check means no
  merge. If branch protection still requires a deleted check, stop and report the blocker; never
  bypass it.
- Merge with `gh pr merge --merge --match-head-commit <sha>`, never `--auto` or `--admin`.
- Confirm the pull request is MERGED with no auto-merge left on, and that the remote holds the
  head, before main moves locally.
- Nothing pushes main directly.

**AFTER A FIX:** push again; the hosted gate runs on the new exact head, and a newer push cancels
the older run.

**THE LOCAL RUN IS LIGHT; THE HOSTED GATE RUNS THE SELECTED JOBS.** One change
map serves both commands. The recipe keeps its existing `gate-plan --record` contract and tier
reuse. `ci-job changed --base origin/main` executes the selected job set, including foundation
and native Tauri suites when reached, less the browser tests, which `ci-job nightly` runs. It publishes its separate receipt
only after every selected job actually passes; console PASS text alone is not evidence.
The hosted gate runs the same selected jobs on each pull request and is the merge proof
(card a62797e3-da9f-46eb-b543-914352be7c02). Scheduled advisory review and coverage duties remain owed, as does the hosted rebuild at
[release step](hylla://card/release-turn-github-ci-back-on).
A lock change still selects only the crates whose resolved dependencies changed.

Run the recipe on a still tree: nothing edits the lane while its gate runs.

**AN AGENT'S BUILD WORK RUNS AT ITS SESSION'S OWN PRIORITY.** Every Bash call inherits its
session's priority, and no hook changes it.

**BOOT ONE SIMULATOR AT A TIME on this host.**

**`GATE_TARGET` must be exported ONCE and carried by EVERY Cargo-invoking step, including `xtask`** —
later steps run what earlier ones built there: `$GATE_XTASK` is the xtask the plan built, and the
e2e setup builds its binaries into it. A step without it builds again, cold, in the checkout's own
build folder. Prefix `PATH` so rustc/llvm-cov/
llvm-profdata come from ONE matched rustup toolchain. **`GATE_TARGET` is ONE STANDING PATH,
REUSED — never `mktemp -d`.** Reclaim the coverage dir explicitly with
`cargo llvm-cov clean --workspace`; cargo-llvm-cov cleans only pre-run and never reclaims after itself.

**⚠ THE GATE MUST FAIL LOUD. `GATE_RESULT: PASS` with exit 0 is the ONLY pass.** Never end a step
`|| echo`, and never pipe the gate to `tail` — both swallow the failure and report a false green.
**Copy the recipe by its code fence, never by line numbers**: a longer `gate.md` in a lane cut the
verdict off a line-range copy, which then exited 0 with no token. The trap below turns any run that
ends before its verdict into `GATE_RESULT: FAIL`.

**`cargo xtask` HAS NO `--help` FLAG** — `main()` in `xtask/src/main.rs` is a hand-rolled
`std::env::args().nth(1)` match with no clap. An unknown word prints the usage string and exits 2.
The task list is that usage string; what each task does is the header comment of the same file.

```bash
set -o pipefail
GATE_DONE=0
trap '[ "$GATE_DONE" = 1 ] || { echo "GATE_RESULT: FAIL (the recipe ended before its verdict)"; exit 1; }' EXIT
gate_fail() { printf 'GATE_RESULT: FAIL (%s)\n' "$1"; exit 1; }
# The recipe sets no thread or job count. The checkout's cargo config decides cargo's: no cap in the
# gate's checkout, half the cores in a lane. Where `.hylla/gate-checkout` exists, the plan's
# GATE_NEXTEST_PROFILE names nextest's whole-machine `gate` profile; anywhere else nextest keeps
# its config's cap.
export PATH="$HOME/.cargo/bin:$PATH"
# The declared scratch root, by the rule `xtask/src/scratch.rs` applies: an
# absolute, existing dir other than `/`, holding a regular file (not a
# link) `.hylla-scratch-root` that names the dir's real path. A moved or copied marker marks
# nothing, so a build never lands on a disk no one declared.
GATE_ROOT="${CASCADE_SCRATCH_ROOT:-}"
[[ "$GATE_ROOT" == /* ]] || gate_fail "CASCADE_SCRATCH_ROOT must name an absolute dir, not '$GATE_ROOT'"
GATE_ROOT="$(cd "$GATE_ROOT" && pwd -P)" || gate_fail "CASCADE_SCRATCH_ROOT=$CASCADE_SCRATCH_ROOT is not a dir"
[ "$GATE_ROOT" != / ] || gate_fail "CASCADE_SCRATCH_ROOT resolves to /"
GATE_MARKER="$GATE_ROOT/.hylla-scratch-root"
{ [ -f "$GATE_MARKER" ] && [ ! -L "$GATE_MARKER" ]; } || gate_fail "$GATE_MARKER is not a regular file"
[ "$(<"$GATE_MARKER")" = "$GATE_ROOT" ] || gate_fail "$GATE_MARKER does not name $GATE_ROOT"
# The build dirs. A push uses the three standing `hylla-gate` dirs. A lane sets
# GATE_NAME=hylla-gate-lane-<job>, so it builds in dirs of its own.
GATE_NAME="${GATE_NAME:-hylla-gate}"
export GATE_TARGET="$GATE_ROOT/$GATE_NAME"   # STANDING + REUSED. Never mktemp -d.
GATE_TAURI="$GATE_ROOT/$GATE_NAME-tauri"
GATE_MOBILE="$GATE_ROOT/$GATE_NAME-mobile"
# CARGO_INCREMENTAL=0: a gate dir runs full-workspace suites where almost nothing is reused, so
# incremental is pure cache cost here. Worth ~22 GB.
export CARGO_INCREMENTAL=0
# TEST_DEBUG only. CARGO_PROFILE_DEV_DEBUG is a NO-OP here — the manifest's
# [profile.dev.package."*"] override outranks the env var. COST: a failing gate gives a
# symbol-only backtrace; re-run without this var, or in the workspace target/, to debug.
export CARGO_PROFILE_TEST_DEBUG=0
# pdfium for every real-loader test (`hylla_test_support::pdfium`). The library is gitignored, so
# only the main checkout holds it, in vendor/pdfium/lib; a lane names that dir. REQUIRED here, so
# a missing library FAILS those tests; nextest would count their skip as a pass.
[ -n "${PDFIUM_TEST_LIB_DIR:-}" ] || gate_fail "PDFIUM_TEST_LIB_DIR is not set: name the main checkout's vendor/pdfium/lib"
[ -d "$PDFIUM_TEST_LIB_DIR" ] || gate_fail "PDFIUM_TEST_LIB_DIR=$PDFIUM_TEST_LIB_DIR is not a dir"
export PDFIUM_TEST_LIB_DIR PDFIUM_TEST_REQUIRED=1
# This recipe runs as an ordinary user on a file system that obeys permission bits, so a test that
# proves "nothing was read" by a mode-000 folder (`hylla_test_support::file_modes`) FAILS here
# rather than skipping. Never set it where tests run as root, as in an act container.
export FILE_MODES_TEST_REQUIRED=1
mkdir -p "$GATE_TARGET"; echo "GATE_TARGET=$GATE_TARGET CARGO_INCREMENTAL=$CARGO_INCREMENTAL CARGO_PROFILE_TEST_DEBUG=$CARGO_PROFILE_TEST_DEBUG PDFIUM_TEST_LIB_DIR=$PDFIUM_TEST_LIB_DIR"
GATE_FAILURES=""
GATE_SKIPS=""
# This run's load-flake ledger. The real-app and e2e steps re-run a test
# that only timed out alone, twice (`cargo xtask gate-flakes`); each one that passed both is
# written here, and the verdict and the stamp name it.
GATE_FLAKES="$GATE_TARGET/gate-flakes/$(date +%s)-$$"
# The xtask the plan below builds; the real-app tier runs its job through it.
GATE_XTASK="$GATE_TARGET/debug/xtask"
step() { echo "=== $1 ==="; shift; "$@" || GATE_FAILURES="$GATE_FAILURES\n  FAILED: $*"; }

# THE GATE MAP decides every tier below (`cargo xtask gate-plan`, above). It prints each
# changed path, what it selects, and every tier as RUN or SKIP with the reason. A plan that fails
# or stops short fails the gate before anything runs.
# Deferred heavy tiers run in ci-job changed, or in ci-job nightly for e2e;
# GATE_HEAVY=<tier,...|all> runs them here as well. A tier a passing gate already
# ran on this exact clean tree is skipped and names its stamp; GATE_NO_STAMPS=1 runs
# it anyway.
GATE_PLAN="$(env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-plan --shell ${GATE_BASE:+--base "$GATE_BASE"} ${GATE_HEAVY:+--heavy "$GATE_HEAVY"} ${GATE_NO_STAMPS:+--no-stamps})" || { echo "GATE_RESULT: FAIL (no plan)"; exit 1; }
eval "$GATE_PLAN"
[ "${GATE_PLAN_DONE:-}" = 1 ] || { echo "GATE_RESULT: FAIL (plan incomplete)"; exit 1; }
# A tier the plan does not decide RUNS: only the map skips a tier, and each skip is named. Every tier
# that runs is listed in GATE_RAN, which a passing gate records against GATE_TREE at the end.
GATE_RAN=""
runs() {
  local run="GATE_RUN_${1//-/_}" why="GATE_WHY_${1//-/_}"
  if [ "${!run:-1}" != 0 ]; then GATE_RAN="${GATE_RAN:+$GATE_RAN,}$1"; return 0; fi
  echo "=== SKIPPED TIER: $1 — ${!why} ==="
  GATE_SKIPS="$GATE_SKIPS\n  SKIPPED: $1 — ${!why}"
  return 1
}
# A tier only the hosted gate runs: named as skipped, never in GATE_RAN, so no stamp claims it.
hosted_only() {
  echo "=== SKIPPED TIER: $1 — the hosted gate runs it ==="
  GATE_SKIPS="$GATE_SKIPS\n  SKIPPED: $1 — the hosted gate runs it"
}

# FIRST, because it is seconds and it decides whether the rest is worth spending. NETWORK-BOUND
# (`git ls-remote`), which is why it is a PRE-PUSH step: offline, a merge check would turn an
# infrastructure condition into a merge block. It FAILS CLOSED: an unreachable remote,
# an unparseable tag, a `rev`/branch pin, or an empty owned set are all UNKNOWN, and unknown is not
# a pass.
runs owned-pins && step owned-pins env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask owned-pins
# Local lint through its own entry point, minus whole-workspace clippy: fmt,
# env-guard, test-doubles-guard, exact pins and dependency hygiene. Read ci_job.rs for its
# current steps. Duplicate-version bans must still fail locally; no hosted check catches them.
runs lint && step lint env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask ci-job lint-no-clippy
# clippy, discovery and the partitions build the whole workspace with every feature, one
# configuration, so only what the change touched compiles. The partitions then run only the
# packages the plan reached (GATE_TEST_SCOPE, a nextest filterset).
runs clippy && step clippy env CARGO_TARGET_DIR="$GATE_TARGET" cargo clippy --workspace --all-targets --all-features -- -D warnings
runs discovery && step discovery env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run --workspace --all-features --no-run

if runs tests; then
  for N in $(seq 1 "$GATE_PARTITIONS"); do
    step "partition $N/$GATE_PARTITIONS" env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run \
      "${GATE_TEST_SCOPE[@]}" --all-features "${GATE_NEXTEST_PROFILE[@]}" --partition "count:$N/$GATE_PARTITIONS" \
      --no-fail-fast
  done
fi
# xtask's suite holds the gate's own configuration to every package's source; `tests` runs it with
# the workspace when every tier runs.
runs gate-tests && step gate-tests env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run "${GATE_NEXTEST_PROFILE[@]}" -p xtask --no-fail-fast

# This is the local recipe exercised by xtask's tests, not the hosted pull-request workflow.
# The hosted nightly runs workspace doctests without the local recipe's package filter.
# NEXTEST DOES NOT RUN DOCTESTS, so a `compile_fail` seal proving an API cannot be
# misused from outside the crate never executes in the partitions above. Doctests
# compile as EXTERNAL crates, which is exactly why they are the right instrument
# for a seam lock and exactly why they are invisible here without this step.
# The rustdoc check rides the same scope, under the flags the local lint job uses
# (`RUSTDOC_FLAGS` in xtask/src/ci_job.rs): every intra-doc link resolves, private ones included.
# It reuses the check builds the clippy tier left in GATE_TARGET and writes only its `doc` dir.
if runs doctests; then
  step doctests env CARGO_TARGET_DIR="$GATE_TARGET" cargo test --doc "${GATE_DOC_SCOPE[@]}"
  step rustdoc env CARGO_TARGET_DIR="$GATE_TARGET" RUSTDOCFLAGS="-D warnings --document-private-items -A rustdoc::private_intra_doc_links" cargo doc --locked --all-features --no-deps "${GATE_DOC_SCOPE[@]}"
fi
# The plan always skips coverage: `cargo xtask coverage` runs it by hand; the schedule is owed.
runs coverage && step coverage env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask coverage
# No size step in this recipe. The hosted nightly reports the release CLI's size in its summary;
# a person also runs the command when building stable or a release. Size is not a pass/fail limit.
runs feature-checks && step feature-checks env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask feature-checks
# The partitions above skip crates/hylla-foundation (nextest default-filter): it is red BY DESIGN
# until the founding behaviours exist. This step is its gate — a listed test that
# passes, or an unlisted one that fails, is red. Needs the declared language servers on PATH.
runs foundation && step foundation env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask foundation

# `frontend-static` through its local entry point: tsc over src and e2e, biome lint
# and format, and `licence lists current`. It needs `pnpm install --frozen-lockfile` in app/ AND
# mobile/. The vitest tiers run on the hosted gate only (`ci-job frontend-unit`), so the recipe
# names them as skipped and never records them as run.
runs frontend-static && step frontend-static env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask ci-job frontend-static
hosted_only vitest-app
hosted_only vitest-mobile

# THE TWO TAURI CRATES, outside the workspace and so blind to every `--workspace` step. Each runs
# when the change reaches it through a path dependency. Clippy COMPILES test targets and never
# RUNS them: a green check over a red suite is measured, so the run is what counts here.
if runs tauri-clippy; then
  step tauri-fmt env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask fmt-manifest app/src-tauri/Cargo.toml
  step tauri-clippy env CARGO_TARGET_DIR="$GATE_TAURI" cargo clippy --locked \
    --manifest-path app/src-tauri/Cargo.toml --all-targets -- -D warnings
  step tauri-rustdoc env CARGO_TARGET_DIR="$GATE_TAURI" RUSTDOCFLAGS="-D warnings --document-private-items -A rustdoc::private_intra_doc_links" cargo doc --locked --manifest-path app/src-tauri/Cargo.toml --no-deps
fi
runs tauri-test && step tauri-test env CARGO_TARGET_DIR="$GATE_TAURI" cargo nextest run \
  "${GATE_NEXTEST_PROFILE[@]}" --manifest-path app/src-tauri/Cargo.toml --no-fail-fast
if runs mobile-clippy; then
  step mobile-fmt env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask fmt-manifest mobile/src-tauri/Cargo.toml
  step mobile-clippy env CARGO_TARGET_DIR="$GATE_MOBILE" cargo clippy --locked \
    --manifest-path mobile/src-tauri/Cargo.toml --all-targets -- -D warnings
  step mobile-rustdoc env CARGO_TARGET_DIR="$GATE_MOBILE" RUSTDOCFLAGS="-D warnings --document-private-items -A rustdoc::private_intra_doc_links" cargo doc --locked --manifest-path mobile/src-tauri/Cargo.toml --no-deps
fi
runs mobile-test && step mobile-test env CARGO_TARGET_DIR="$GATE_MOBILE" cargo nextest run --locked \
  "${GATE_NEXTEST_PROFILE[@]}" --manifest-path mobile/src-tauri/Cargo.toml --no-fail-fast
# THE REAL-APP FILES TIER: the front end's boundary fakes (`FakeDisk`,
# `FakeAttachments`) checked call for call against the real desktop, and a real AppKit mouse
# drag. `real_app_files` starts the app IN THE BACKGROUND on a throwaway home and data dir and
# runs `app/tests/real-app/{explorer,attachments,markup}.test.ts` on it; a skipped spec fails it.
# `real_app_terminals` runs `terminals.test.ts` on an app of its own: it takes the app's focus and
# windows, which broke the file specs when vitest ran them beside it in one app.
# `real_app_type_look` runs `type-look.test.ts` on an app of its own, its board seeded first: it
# measures each text role's glyphs off screenshots and changes the window's base size as it goes.
# `real_app_terminal_drop` drops files on a real terminal through AppKit, a staged screenshot
# the drag removes among them, and reads what the shell was typed and the kept copy's bytes.
# `real_app_terminal_paste` pastes into a real terminal by Cmd+V and by the terminal's right-click
# Paste, then a copied file and a copied picture, and reads what the program in the shell got. It
# pastes from the app's private pasteboard and fails if the system clipboard's change count moved.
# `real_app_card_drop` drops files on an open board card, one of them while a comment is
# still sending, and reads the files waiting in the box and the saved copies.
# `real_app_card_drop_entropy` drops on a card the careless ways (forty at once, a folder, 100 MB,
# one file five times, a drag whose card closes under it), then relaunches on the same data and
# home and checks the project, the thread and a new drop are all still there.
# `real_app_board_specs` runs `app/tests/real-app/{board,board-send,compose,links,atpicker,board-control}.test.ts`, each on an
# app of its own, one after another, then `links-relaunch-{before,after}.test.ts` on one app that
# quits and relaunches under the same identity and data, then `quit-flush-{before,after}.test.ts`
# the same way, once per mode (`quit-flush.ts` names each): a localStorage key and a comment draft's
# board copy written just before a quit, each with a control quitting 3 s later; a
# comment draft whose recovery-store writes are held, quit in the same script as its last words,
# that must be on this device and in the relaunched box; a burst of localStorage writes; and a
# draft the board cannot take (unreachable, its answer lost, another device's newer draft, the data
# folder moved away), where the quit asks nothing and still ends the app within its save bound;
# the board specs' orchestrator writes through `hylla serve` on
# that app's data dir, with the app binary as the CLI. `REAL_APP_FILTER` (`xtask/src/gate_map.rs`)
# leaves out the standalone full-links,
# Show N more and newest-first entries: the six-spec loop already runs their cases. Their standalone
# entry points remain available for diagnosis and stay in nextest's painting-window group.
# It also leaves out `real_app_quit_at_once_keeps_a_burst_of_stored_writes`, a declared skip:
# it measures WebKit's own localStorage flush, which drafts no longer rely on; turn back on and fix
# once the feature is built; card quitflush-webkit-localstorage-flush-2026-11-09. This tier runs
# ignored tests on purpose, so its `#[ignore]` alone would not keep it out.
# This removes the gate's repeated fresh-process and order contexts for those cases; it does not
# prove order independence. Isolated and alternate-order real-app runs supply that separate evidence.
# `board-meaning.test.ts` is in no tier: it
# needs an embedding key in the app's environment, and this launcher passes environment through
# `open`'s argv, where a secret never goes.
# `real_app_board_control` holds two tests, each calling commands over the real IPC as the
# client's Tauri arm sends them and reading the stores after:
# `real_app_board_control_reaches_the_stores_over_ipc` calls every board-control command, and
# `real_app_client_commands_reach_the_stores_over_ipc` calls the client's other commands: the
# card and board reads and writes, files and their trust, harness and model settings, the
# workflow events, and an ingest the app refuses.
# `real_app_update_keeps_shells` opens a terminal, asks the app to update now, makes its
# executables new files, relaunches it, and needs the same shell running in the new daemon; its
# twin kills the daemon in between and needs that check to fail.
# `real_app_every_quit_asks` sends Cmd-Q, the menu's Quit, the Dock's quit event and the window's
# close through AppKit, and needs each to end the app with no question, its layout saved, and the
# terminal service and its shell still running. It also sends the quit event the Mac sends at a
# shutdown, restart or logout, and needs the app to end without waiting for its page.
# `real_app_exit_failure_visual` holds layout writes at a page-local IPC fault, then rejects them:
# an update must show an inline alert and keep keyboard Not now usable; a quit asks nothing and
# ends the app, after its save bound when the layout write never answers. It writes
# screenshots and axe results under HYLLA_REALAPP_SHOT_DIR for review.
# `real_app_settings_request` asks for a settings change through `hylla serve`, quits the app
# through its own exit, relaunches it and approves in the UI: the change applies exactly once.
# `real_app_private_webkit_call` reads the WebDriver build's binary for the private WebKit setter
# that keeps a parked test window's page visible; the Tauri tier reads the plain build for it, and
# a shipped build must lack it.
# `real_app_parked_frames` paints the parked main and Settings windows a new colour each round and
# checks the screenshot shows it, with AppKit's occlusion read beside each round.
# `real_app_saved_board_refresh` fails the board's refresh through the WebDriver build's fault
# after a healthy read, needs the open card to stay readable under the saved-board notice, then
# clears the fault and needs the board to catch up.
# The binary embeds the front end, so the front end is built first. The WebDriver build shares
# the Tauri dir: features are part of cargo's unit hash, so neither build evicts the other's
# artifacts, and this step runs after `tauri-test` so its binary is the one at the path.
# Real-app and e2e always build this checkout's backend: slower for a front-end-only change,
# and it tests this head's own backend.
# `ci-job real-app` is the tier's one home, here and in `ci-job nightly`: it makes the
# evidence folder (`$GATE_ROOT/hylla-evidence-exit-failure/<build folder name>` unless the
# caller names one), builds the front end, runs `REAL_APP_FILTER` once under nextest's `gate-flakes` profile on
# the WebDriver build in the Tauri dir, re-runs only a timeout alone, twice, and records it in
# "$GATE_FLAKES", then runs the Tauri lib's unit tests under the same features from that build,
# then the policy host proof against that build.
if runs real-app; then
  step real-app env CARGO_TARGET_DIR="$GATE_TARGET" CASCADE_SCRATCH_ROOT="$GATE_ROOT" \
    GATE_FLAKES="$GATE_FLAKES" "$GATE_XTASK" ci-job real-app
fi
# `test:e2e` type-checks only the e2e project; the src project is `frontend-static`'s, above. Its
# devserver sits on hylla-fe-api, so a change reaching that crate runs it.
if runs e2e; then
  # Caller-supplied binaries cannot prove the backend of this head.
  if [ -n "${HYLLA_E2E_PREBUILT_DIR:-}" ]; then
    printf 'GATE_RESULT: FAIL (unmanaged HYLLA_E2E_PREBUILT_DIR)\n'
    exit 1
  fi
  if [ "${HYLLA_E2E_REUSE_SERVER:-}" = 1 ]; then
    printf 'GATE_RESULT: FAIL (unmanaged HYLLA_E2E_REUSE_SERVER)\n'
    exit 1
  fi
  E2E_FAILURES_BEFORE="$GATE_FAILURES"
  # `gate-flakes e2e` runs what `pnpm test:e2e` runs, each config with Playwright's JSON report,
  # then re-runs only a timeout. The e2e setup builds its binaries from this checkout with cargo,
  # into GATE_TARGET (`app/tests/e2e-bins.ts`).
  step e2e env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-flakes e2e --run "$GATE_FLAKES" --keep-in "$GATE_ROOT"
  # Only this completed, unfiltered full command can prove the local matrix ran. A test in it that
  # timed out counts only after it passed alone twice; the stamp names it.
  case ",${GATE_HEAVY:-}," in
    *,e2e,*|*,all,*)
      if [ "$GATE_FAILURES" = "$E2E_FAILURES_BEFORE" ]; then
        GATE_RAN="${GATE_RAN:+$GATE_RAN,}e2e-full"
      fi
      ;;
  esac
fi

# LAST, after every suite: a .profraw or a nested .hylla/ dir in the tree is a run that wrote
# where it should not. Both are gitignored, so git status never shows them.
runs tree-leaks && step tree-leaks env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask tree-leaks

[ -n "$GATE_SKIPS" ] && printf 'GATE_SKIPPED:%b\n' "$GATE_SKIPS"
# A PASS records the tiers it ran against the clean tree it started on, and that
# record is one of the two proofs a pull request needs before it opens. A tree that moved during the
# run fails the gate: its tests read bytes no tree id names. A run that started with changes records
# nothing and says so. The record and the verdict both name every load flake re-run.
GATE_FLAKE_NOTE="$(env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-flakes note --run "$GATE_FLAKES")" \
  || GATE_FAILURES="$GATE_FAILURES\n  FAILED: the load-flake ledger in $GATE_FLAKES"
[ -z "$GATE_FAILURES" ] && step stamp env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-plan --record --tree "$GATE_TREE" --gate "$GATE_NAME" --tiers "$GATE_RAN" --scope "$GATE_STAMP_SCOPE" --head "$GATE_HEAD" --flakes "$GATE_FLAKES"
GATE_DONE=1
if [ -n "$GATE_FAILURES" ]; then
  printf 'GATE_RESULT: FAIL%b\n' "$GATE_FAILURES"; false
else
  echo "GATE_RESULT: PASS$GATE_FLAKE_NOTE"
fi
```

**A PER-CRATE COMMAND IS BLIND TO hylla-fe-api's FEATURE-GATED CODE.** The `devserver` bin (`required-features = ["devserver"]`) and the `router` module
(`#[cfg(feature = "router")]`) are off by default (`crates/hylla-fe-api/Cargo.toml`, `src/lib.rs`), so
`cargo check -p hylla-fe-api --all-targets` compiles CLEAN without them and
`cargo nextest run -p hylla-fe-api` skips their tests. Only `--all-features` builds them. `router.rs`
holds an exhaustive `match` over `SettingsError` with no wildcard (the `SettingsHttpError` status
map). So a change adding a `SettingsError` variant validates `-p hylla-settings`, sees green, and
lands E0004 on whoever next runs `--all-features`. **Any change adding an enum variant to a crate the
devserver consumes MUST run `cargo check --workspace --all-targets --all-features` before reporting
green.** The recipe's `-p` steps pass `--all-features`, and the map reaches the devserver's crate
from every crate it depends on, so the gate itself covers this.

**THE WORKSPACE GATE IS BLIND TO THREE FURTHER SURFACES.**
`app/src-tauri` and `mobile/src-tauri` are EXCLUDED from the workspace (`exclude` in the root
`Cargo.toml`), and Playwright is not a Cargo target at all. A `LiveFeApi::new` arity change breaks
`app/src-tauri`; a devserver that refuses to start without a declaration breaks Playwright — and
`--workspace --all-features` reports neither.
**The recipe reaches all three by the map:** a change reaching either Tauri crate through its path
dependencies runs that crate's clippy and suite, and one reaching hylla-fe-api selects `e2e`,
which `ci-job nightly` runs.

**`step e2e` SUPPLIES ITS OWN BACKEND — NOT ITS OWN CORPUS.** `test:e2e` type-checks the e2e project
and then runs `playwright test`, `playwright test -c playwright.quiet.config.ts`, and
`playwright test -c playwright.stale.config.ts`. Board-poll needs a board no other spec writes;
the stale-list case needs a declared cadence longer than its test budget. Each gets its own
devserver. Every run executes, and any failure fails the tier. `playwright.config.ts`'s `webServer` starts THREE processes — an embeddings fixture, the Rust
devserver on `:4952`, and Vite on `:1420` — so the tier RUNS with no operator setup
(`app/playwright.config.ts`, `webServer`). **What it seeds is the committed standalone crate
`fixtures/e2e-seed` as `hylla-fixture/e2e-seed@main` (`--seed-fixture`, no `--db`), plus the concept
groups `fixtures/e2e-seed-concepts.json` declares (`--seed-concepts`) — NOT the dogfood `hylla@main`
corpus.** Standalone is the requirement: ingest is language-server-first and the server reads a COPY
of the ingest root alone, so a workspace member would seed a copy whose manifest inherits keys no
workspace supplies (`seed_fixture_repo`, `crates/hylla-fe-api/src/bin/devserver.rs`).
`search.spec.ts` and `graph-scale.spec.ts` measure against `hylla@main` and therefore
SKIP, naming the absent scope, what is served and card `graph-scale-test-without-fe3b-db-2026-11-08`
(`skipUnlessDogfoodCorpus`, `app/tests/e2e/corpus-scope.ts`): the fixture database they were pinned to
is deleted, and `docs/fixtures/FE3B_E4C0_FIXTURE.json` keeps only its retired identity. **Those two specs guard nothing in a default
run; a green `step e2e` is not evidence for FE2 search or FE3b scale.** An unreachable or erroring
backend THROWS there rather than skipping — a dead backend must never launder into a pass.
**THE SEED IS ONE ARTIFACT, AND THE CORPUS IS SHARED AND MUTABLE — a spec that needs a second
artifact MUST PROVISION ITS OWN.** `devserver.rs` mints exactly `hylla-fixture/e2e-seed@main`;
every further artifact is a SIDE EFFECT of a spec ingesting one; which specs do is state — search
`app/tests/e2e` for `/ingest`. Under `fullyParallel` an assertion about ANOTHER spec's artifact
is decided by scheduling, which is intermittent and viewport-independent. **Three rules follow, all
measured.** A spec needing a second artifact
POSTs its own with a LITERAL id, so "no other spec reads it" is searchable. It PINS its starting
scope with `?artifact_id=&branch=`, because `useGraphData` otherwise picks the LARGEST artifact by
`node_count` and the default moves as the corpus grows. And it ingests a target measurably SMALLER
than the fixture, so it cannot capture that default — **and the version must be genuinely unique:
`Date.now() % 100_000` REPEATS EVERY 100 SECONDS and a re-mapped snapshot fails
`select_release_candidate` → `mapping_conflict` (`crates/hylla-fe-api/src/api.rs`).** The devserver seeds through the real ingest path BEFORE it
binds, so the fixture must already answer and Vite must not be waited on first, or a devserver build
stall reads as a Vite timeout. "Never a binding-less standalone Vite" is the hazard this
ordering exists to prevent.
**The HOW lives in `app/tests/e2e/README.md`** — the declaration leaves, the `--seed-fixture` line,
and why startup REFUSES without `models.embed_content`. Hylla ships no default embedding route (first
rule), so the devserver cannot start undeclared and no compiled fallback may be added to make it.

## Local check ownership and owed automation

**Only the hosted gate's check `gate` holds a merge**, but for the changes AGENTS.md "Git and worktrees" lands with no `gate` check. The `format` and `dependencies` jobs
(`ci.yml`) and the nightly jobs (`nightly.yml`) hold none; a red one is a
card. Read `steps()` in `xtask/src/ci_job.rs` for the local job bodies.
Other hosted results, workflow YAML, workflow drift checks, hosted cache keys and hosted shard
matrices are not merge evidence. The local producers are being rewired; a reference to deleted
configuration is a tooling defect, not permission to drop a local check or call it passed.

The following duties lost their hosted implementation and remain owed:
- Dependency authorization.
- Scheduled coverage and full browser runs.
- Delivery of a red nightly result, hosted or local, to a card.
- Upstream-repository advisory review and dependency-staleness signals.
- Scheduled-failure delivery to the maintainer.
- Release automation and its full-matrix prerequisite.
- Hosted build-cache warming, if retained by the rebuild.
- A check that the workflow's action pins and its Rust version match `rust-toolchain.toml`
  and `xtask/src/ci_job.rs`. Nothing checks them now.

A local security job is not a replacement schedule. A local maintainer run is not independent
pull-request dependency authorization. Rebuild these duties explicitly; no deletion proves them
complete. The hosted gate runs the checks the map selects.

Local properties that need care:
- `lint` runs cargo-shear and cargo-deny bans over all three Cargo graphs: an unused or a
  duplicated dependency fails it. `cargo xtask unused-deps` and `cargo xtask duplicate-deps` run
  the same pair by hand. cargo-shear is pinned `=1.14.1` and installed with
  `cargo install --locked`.
  - Under `ci-job changed`, `lint` drops its whole-workspace clippy and rustdoc check when the
    plan reaches no workspace package and the map calls every changed path prose or front end
    (`reaches_workspace_builds` in `xtask/src/gate_map.rs`). Its guards still run: each reads the
    whole tree. Its hook suites run only when a hook input changed (above). The Tauri crates are outside the workspace: `tauri-suites` runs their clippy and tests, and the nightly's `docs` job their rustdoc check.
    `ci-job lint` and `all` keep both builds.
  - The git-write tool (`lane`) and the build-folder cleaner (`hylla-build`) live in the local
    tools' own git repository at `tools/` in the main checkout, which this repository's
    `.gitignore` ignores. No gate, hosted or local, builds, lints or tests them.
  - **A gate round leaves the docs build out of `lint`.** In `ci-job changed` in the gate's
    checkout, `lint` drops its whole-workspace rustdoc check (`cargo doc --locked --workspace
    --all-features --no-deps` under `RUSTDOC_FLAGS`). It prints `lint: <step label> is not selected: not in a
    gate round; a builder's lint and the nightly run build them`, and the summary names the step NOT SELECTED.
    The check took 12 min 38 s in a cold round. `changed_selection` and `steps_not_selected` in
    `xtask/src/ci_job.rs` decide it.
  - A plain `ci-job lint` keeps the step in every checkout, the gate's too. So the proof of a tooling
    landing builds the docs: plain `ci-job lint` on the exact commit. `all` and `release-check` keep it, and `changed` in a
    lane keeps it.
  - The `docs` job runs that step, then the same check on each Tauri crate (`cargo doc --locked
    --manifest-path <crate> --no-deps` under `RUSTDOC_FLAGS`, each in its sibling build folder), by
    name and in `ci-job nightly`. On a host other than macOS it runs the workspace step and one
    step that says the run does not cover the Tauri crates. A doc link that only
    the merge of two branches broke is found that night.
  - The ledger keys every job's pass by its scope, and that scope (not the recipe's) holds `lint_workspace_doc`. A round's
    lint pass never stands for a lane's full one, nor the reverse (`mark_lint_docs`).
- **A recorded WHY for a cargo-shear finding is cargo-shear's own metadata, never a comment:**
  the name in `[package.metadata.cargo-shear] ignored` (a file pattern in `ignored-paths`), and its
  reason in the same table's `reasons`, keyed by that name. A missing reason fails the gate.
- `tauri-suites`: the distinct local checkpoint selects it when the map reaches either Tauri crate.
- `frontend-static`: its binaries run from `app/node_modules/.bin`, **never through a `pnpm` script,
  because the script indirection has masked an exit status and this job's whole value is that a
  non-zero status reaches the local verdict.** The `src` project is there because nothing else
  reaches it: `test:e2e` checks only the e2e project, so a `src` module no spec imports is
  type-checked by no other step.
- `frontend-unit`: each vitest project runs independently, so a red project cannot hide the other's
  verdict. Without a shard setting, the selected suites run unsharded.
  - The hosted gate passes the map's `frontend_selection` as JSON in `XTASK_CI_FRONTEND_SELECTION`.
    As under `ci-job changed`, each project runs nothing, `vitest related --run` over the selected
    paths, or its whole suite. If the JSON exceeds 32 KiB, every related selection widens to its
    whole suite. A whole app suite includes real-programs, even when widened. A full fallback
    runs both suites and real-programs. A partial run earns no carry credit for the frontend unit
    group. An enabled job rejects a selection with no runs or an empty related list or path.
    Without a selection, a plain
    `ci-job frontend-unit` or `all` runs both suites whole.
  - Last comes the app's real-programs run: `XTASK_VITEST_REAL_PROGRAMS=1 vitest run
    --allowOnly=false --project=real-programs` in `app/`, on the first shard. Its specs start real
    Node and Playwright programs, so they run alone, on one worker, never beside the unit run's
    workers; the project exists only under that variable. It runs with every whole app suite, and
    under the hosted gate or `ci-job changed` when a changed path is one it reads (the map's `VitestRealPrograms`).
    A test of it that times out is rerun alone, twice, like any other. Its page-server leak check
    runs `app/tests/page-server.test.ts` nested and reads that run's report: a nested test that
    only timed out fails the check as an owned bound's expiry, so the gate reads a timeout; a
    failed assertion, a test that did not run or a folder left behind fails it as real.
- `deps-security`: each scanner runs independently. No step of the push recipe runs it; the
  distinct `ci-job changed` checkpoint must run it when selected. Hosted CI's `dependencies` job
  runs the same scanners on each pull request and once a day, and holds no merge.
  An open advisory needs a dependency fix or a ruled, dated ignore, never a demoted tier.
- `e2e-full`: `gate-flakes e2e`, which runs what `pnpm test:e2e` runs: the e2e type-check, then
  the main, quiet-board, stale-list and warm-entry Playwright configs, each run regardless of the
  others' results, from `app/node_modules/.bin`, under the load-flake rule above. It runs every
  Chromium and WebKit project. `XTASK_CI_E2E_SHARD=<i>/<n>` runs that Playwright shard of each
  browser config and the warm-entry configs whole. It needs `CASCADE_SCRATCH_ROOT`, and
  `GATE_FLAKES` or a build folder for its ledger. It runs by name and in the hosted nightly's
  `browser` job.
- `e2e`: the same type-check, then the exact `webkit-1280x800` project (`E2E_PR_PROJECT`).
  No round runs it: it runs by name, in `all`, `release-check` and `ci-job nightly`.
  Check `app/playwright.config.ts` and `xtask/src/ci_job.rs` together before changing its name.
  - With narrowed specs (no run narrows today: see above), the main line runs on two desktop-width
    projects: `webkit-1280x800` and `desktop-1280x800` (Chromium). It adds one file filter per
    listed spec, the settled-summary ledger spec included. Each project runs only the listed
    files its own `testMatch` admits. If neither project admits any, Playwright fails with "No
    tests found".
  - `board-poll` never runs in the main config. It runs in `-c playwright.quiet.config.ts` on
    `desktop-1280x800`. `board-send` also runs in `-c playwright.stale.config.ts` on
    `desktop-1280x800`.
  - A listed spec not on disk is named and dropped. The warm-entry configs run whole. The job
    prints its narrowing first.
- `GATE_HEAVY=e2e` runs what `pnpm test:e2e` runs through `gate-flakes e2e`.
  Shard variables are not valid merge proof, even if a diagnostic run accepts them.
- Dependency authorization has no hosted implementation: the hosted `dependencies` job scans and
  approves nothing. A local maintainer verdict does
  not prove independent authorization of a pull request.
**Local entry points:** `cargo xtask ci-job <job>` · `all` (every registered per-push job) ·
`changed [--base <rev>] [--keep-going] [--no-reuse]` (the jobs the gate map selects, less `e2e`) · `nightly` · `list`. The verdict is the
`CI_JOB_RESULT` token; missing prerequisites refuse before anything runs, and a macOS job on another
host is a NAMED SKIP. In `nightly` a missing tool fails only the jobs that need it: a night
without the pinned CPython fails `hook-suites` and still runs every other nightly job.
- **`cargo xtask check-mine [--base <rev>] [--list] [--only <check>[,<check>...]]... [--fail-fast]`
  runs here what the hosted gate will check on this change.** It plans the change from the
  merge-base of `--base` (`origin/main` by default) and HEAD to the working tree, untracked files
  included, with the same gate map functions the hosted gate's `changes` job calls, and takes each
  check out of the jobs' own steps. It runs the format checks and locked reads of `quick`, lint's
  in-process guards and its team-id test (one vitest file in `mobile`), cargo-shear and the
  duplicate scans when Rust or a manifest changed, clippy with warnings denied over the reached
  packages, the clippy of each Tauri crate the map reaches (the words the `tauri-suites` job uses,
  built in the lane's `-tauri` folder), one nextest run of the reached packages under the
  gate's filter (a selection with no tests is a PASS, as the hosted `--no-tests=warn` makes it),
  the doc checks after a docs change, the licence check after a lockfile change, the dependency
  scans when selected (a SKIP when offline), and for the front end the type check, biome on the
  changed files (on the whole app when biome's config, `app/package.json` or the app lockfile
  changed) and one vitest run of the changed folders and the named test files, and last rustdoc over the clippy packages
  (`cargo doc --locked -p … --all-features --no-deps` under lint's `RUSTDOCFLAGS`). Every heavy
  command runs one at a time. Each but rustdoc goes through the run service under a new key; a
  denial is a FAIL named "refused: run it by route 2". Rustdoc goes by route 2 itself, from its own
  process under the old two locks as `cargo xtask heavy-run --holder check-mine --wait` takes them,
  because the service's sealed environment does not carry `RUSTDOCFLAGS`: it needs
  `.hylla/heavy-run.toml` (a FAIL that says so when it is missing), builds in the lane's own build
  folder as a plain cargo does, and its result line says "route 2". It takes the lane's own lock (`lane.lock` in the lane's git folder) for its whole run, so a
  `lane sync` skips that lane and a `lane commit` there waits 60 s and refuses. When another
  command holds the lock, it waits 60 s as the lane tool does and then ends with `FAIL lane-lock`,
  naming the holder; no plan is made, and no LEFT count is claimed. A wrong `--only` name and a
  missing merge-base are refused before the lock; `--list` takes no lock. At the start and at the
  end it compares what the tree holds: the head, an open merge, the status of tracked and untracked
  files, the bytes of `git diff HEAD`, and the size and time of each untracked file. A difference
  is `FAIL head-unmoved` and names the first changed path. A new file that git does not ignore
  counts. A git failure is `FAIL lane-git`. A plan that fails under the lock is `FAIL plan`, and a missing run service client is `FAIL heavy-client`; each ends with the total line, and no check runs. When the changed path is a new file, the line says to commit it if a check wrote it, then run again. The
  last line counts passed, failed, skipped and left. A check skipped because its tool is missing
  here (no `app/node_modules` or `mobile/node_modules`, no cargo-shear) makes the run exit
  non-zero and says how to get the tool. `--list` runs nothing. What it does not run it prints as `LEFT` lines, "left to GitHub",
  each with why: the Tauri suites' tests, which launch the apps, the clippy of a Tauri crate the
  change does not reach, a whole-workspace round when the plan selects every job, the
  whole vitest suites, the vite builds, rustdoc of every workspace package it did not document (on
  main's push run and the nightly, not on the pull request) and of the Tauri crates, the hook suites, e2e, the
  macOS job, code under a cfg that only Linux compiles, and the whole-workspace feature set.
- **`nightly` runs what no round runs, on the checkout as it stands, whatever changed:**
  `real-app` (the whole `REAL_APP_FILTER`, and the Tauri lib's unit tests under its `wdio` build), `timing`, `hook-suites` (every hook suite),
  `docs` (lint's whole-workspace rustdoc check and each Tauri crate's) and `e2e`, by name, with `--keep-going`. It runs no first steps. It
  takes no argument and switches no branch. Its first line, `NIGHTLY_HEAD: <commit>; branch:
  <name>|detached; tree: clean|dirty; files differing from origin/main: <count>|unknown`, says
  exactly what it tested (the count is `git diff --name-only origin/main HEAD`'s). Its verdict is
  `NIGHTLY_RESULT: PASS|FAIL`, printed on every end, a failure before the jobs run too. Each job's PASS is
  recorded and reused like `changed`'s, keyed by HEAD's tree and the resolved `origin/main`, with
  its own scope, so a nightly record never stands for a round's and a round's never for a
  nightly's. No one of these jobs runs before an app update.
- **The nightly runs on GitHub's hosted runners.** `.github/workflows/nightly.yml` runs once a
  night (10:37 UTC, night in US Pacific time) and on demand (`workflow_dispatch`), never on a push
  or a pull request. It has eight jobs, each on a free standard runner: `docs` (`cargo doc` with
  warnings denied), `hook-suites` and `timing` on `ubuntu-24.04`,
  and `real-app`, `mac-crates`, `mac-tauri`, `browser-build` and `browser` on `macos-26`. The two
  browser jobs run on macOS because the product runs only there for now: elsewhere every board
  write warns that Hylla could not check who holds a name (`crates/hylla-work/src/queue_holder.rs`),
  and the board specs fail. Each
  job but `docs`, `mac-crates` and `browser-build` calls `cargo xtask ci-job <job>`, the entry
  point a local run uses; `docs` calls `cargo doc` directly, runs workspace examples with
  `cargo xtask doctests`, and writes the release CLI's size to the run summary with `cargo xtask size`. `browser-build` builds the three
  programs the browser suite starts (`E2E_BINARY_BUILDS` in `xtask/src/ci_job.rs`, the config's own
  build arguments, which a test holds to that step) once, as an artifact. `browser` runs
  `ci-job e2e-full` as six Playwright shards (`fail-fast: false`, 120 minutes each, the suite
  step 100), at most two at once (`max-parallel: 2`): GitHub runs at most five macOS jobs of an
  account at once, and two shards leave three runners to the night's other macOS jobs and to
  pull requests. Each shard has one Playwright worker, the
  default of half the runner's 3 cores. Each pins those programs (`HYLLA_E2E_PREBUILT_DIR`) after
  installing Chromium and WebKit. Both jobs restore the hosted `mac-crates` job's cache, read
  only, and save none. Each
  shard writes its red cases to the run summary and, when it is red or has a flake, uploads its
  evidence (gate-flakes' reports and ledger, the kept timeout evidence and Playwright's traces) as
  `browser-evidence-<i>-of-6`, kept one day. `mac-crates` runs the hosted gate's job of that name for every package of
  `gate_map::MAC_PACKAGES`, and saves that job's build cache: it builds the test programs in a
  step of their own and saves when that build passed, even when a test then fails.
  `.github/workflows/mac-cache.yml` saves the same cache after each push to main that changes a
  file the build reads, with the same Build, trim, record and save steps and no tests, so a pull
  request builds from a recent head of main, not the last night's. It is a workflow of its own: in
  the hosted gate its long build would hold back the push runs, which wait for each other, and
  its result would decide which push run is green. One build runs at a time; a newer push waits
  and never cancels a running build.
  `mac-tauri` runs the hosted gate's job of that name (`ci-job tauri-suites`) and saves that
  job's build cache the same way: a step of its own first builds what the suites build, with the
  same commands and flags, and the save follows that build, so each morning a pull request's
  `mac-tauri` builds from the night's build. It is that cache's main saver: a push to main saves
  it only when the push runs the suites, and a push skips them when the merged pull request's run
  passed them on the same files (the hosted gate, below). Its "Restore the build cache", "Source
  times" and "Save the build cache" steps are the hosted job's, line for line, `if:` and comments
  aside, and its `mac-crates` restores and stamps by the hosted job's "Restore the build cache" and
  "Source times" the same way; a test in `xtask/src/gate_map/push_base.rs` holds each pair equal.
  When the suites did not pass, `mac-tauri` first drops what they build at run time and its
  Build step does not (`app/src-tauri/target/protocol-test`), and the commit is recorded and saved
  only when that drop and the trim did not fail. Each Build step also builds the stand-in
  programs its tests start (`cargo xtask stand-ins`, below), so the saved cache holds them.
  `mac-crates` drops nothing: its Build step builds all its tests ask for; its commit is
  recorded and saved when the trim did not fail. It holds no merge: a red night is a card. Every job is off while the repository is private, where each runner minute is billed.
  `cargo xtask ci-job nightly` still runs its five jobs locally, by hand, and the timer and the run
  service's job below still exist.
- **The hosted gate.** `.github/workflows/hosted-gate.yml` runs on each pull request to main, on each
  push to main and on demand, on free standard runners (`ubuntu-24.04`, and `macos-26` for the two
  Mac jobs), and only while the repository is public. `cargo xtask gate-plan` selects its jobs from
  the changed files; a change to local tools alone (above) runs only the checks that still read
  them. It runs the format and lock checks, the dependency scans, `cargo xtask ci-job
  lint` (on a pull request or main push, `ci-job lint-no-doc` with the hosted `docs` job beside it:
  reached packages on a pull request, the whole workspace when main selects lint). Only a successful
  main workspace docs build saves the docs cache; a pull request restores it, with lint as fallback.
  The nightly also builds every package’s docs. The gate runs the test build once as a nextest archive and hashed partitions of it side by
  side (one when the plan selects at most `gate_map::ONE_PART_MAX_PACKAGES` packages, else six),
  the two front-end jobs, the tests of the crates with macOS code and `ci-job tauri-suites` on
  a Mac runner. The partitions compile nothing: their test step sets `TEST_PROGRAMS_PREBUILT`
  (`hylla_config::test_programs_env`), so a stand-in program that a test starts through
  `hylla_test_support` comes from the archive as it is, and a missing one fails its test. Every
  other run asks cargo, which rebuilds a stand-in only when an input changed. Its own test build
  does not make one: cargo builds a package's binaries only for that package's own tests, with
  that run's features, and the desktop app is a workspace of its own. So three jobs whose tests
  cargo builds first run `cargo xtask stand-ins` (`xtask/src/stand_ins.rs`), which builds every
  stand-in with the very command a test asks cargo for, into the stand-ins' own build folder
  inside the tests' (`<build folder>/stand-ins`, so the two builds share no path and no lock),
  and no test of theirs compiles one inside
  its time limit: `mac-crates` in a step before its tests, `ci-job tauri-suites` before the app's
  tests (with `--manifest-path app/src-tauri/Cargo.toml`, inside that crate's own build folder), and
  `ci-job test` after its test build. A plain cargo run in a lane, `cargo xtask check-mine` and the
  coverage and timing jobs run no such step: there the first test that needs a stand-in builds it,
  once for each build folder. A test gets a copy of cargo's output named by its bytes
  (`<program>-<hash>`), made under a lock file that every test process shares, so no test starts
  a file that the ask of another test is writing; copies that no ask served for a day are removed.
  The stand-ins' build folder holds its own cargo mark, so a trim of the outer folder skips it:
  the nightly trims it on its own, and in a lane `cargo xtask build-trim <build folder>/stand-ins
  --delete` trims it. `mac-crates` runs its tests as `gate_map::TEST_PARTITIONS` hashed partitions one
  after another, each with nextest's whole run ceiling. The tests of the crates with macOS code
  (`mac-crates`) run on a pull request or a push to main only when a changed file holds
  macOS-specific code
  (`gate_map::mac_specific_change`): a platform gate in the file now or at the base, so a
  removed gate counts; a file in a module that a module file above it declares under a platform
  gate (`#[cfg(target_os = "macos")] mod x;`), or that a file gated from the inside declares (an
  `#![cfg(target_os = "macos")]` at its top, as a test program that loads a helper by `#[path]`),
  or that nothing declares (an `include!`, a helper no `#[path]` line names);
  `rust-toolchain.toml` or `.cargo/config.toml` at the root; a deleted file
  in one of those crates; the hosted gate's workflow; or a path the check cannot read.
  `Cargo.lock` and the `Cargo.toml` files do not count by themselves: every builder builds a
  dependency change on macOS, on the developer's Mac, before the pull request, and the nightly
  runs the job whole. A push is judged on the change since its base (below), or, when every other
  job runs, on `before..HEAD` itself; a `before` that names no commit runs every package. Otherwise the nightly runs them, and `gate` prints a notice that says so
  (the developer's ruling on card 8ea1e833). What no file check can see goes to the nightly too:
  a change outside a gated file that breaks code inside a gate elsewhere, and the platform's
  run-time checks. On demand they run for every package. The job leaves out the session
  hand-over's tests unless a changed file is one of the hand-over's own (its module, its tests,
  and the client side of its call in `client.rs` and `proto.rs`) or the plan runs every job
  (`gate_map::mac_scope`), and its summary then says "hand-over tests left out"; the nightly runs
  them every night. The filter names the tests' own program only while
  `crates/hylla-sessions/tests/handover.rs` exists in the checkout. Its job `gate` is the one check to
  require. On a pull request a job, the test build with every partition of its run's split as one group, or one
  of the frontend job's two steps, that an earlier run of the same pull request passed on an
  ancestor head does not run again when the map's plan of the change from that head to the tree
  under test, main's changes included, does not select it. A frontend step is judged by its own
  conclusion, since a green job may have run only the other step. Nothing is carried from a pass
  on a run's second or later attempt, since every rerun is named on landing, nor a lint pass from
  a run that started on an earlier UTC day, since lint fails an advisory ignore whose date has
  come. A failure in a newer run, a failed or partial read of the earlier runs, a force push, a
  tree under test that is not the pull request's head merged into main, or a main that changed a
  file and changed it back (every commit of main's first-parent chain counted, a merge's own
  resolution included) carries nothing (`xtask/src/gate_map/carry.rs`). The packages a carried
  test or mac-crates run covered are not read back from its run: a package in today's scope that
  it did not cover was reached by a path changed since, and that change selects the job; a
  hand-over file changed since, macOS code or not, stops the carry of mac-crates. `gate`
  names each carried job, or step, the commit it passed on and the run in the run's summary. Never carried: `quick` with its dependency scans, `docs`, which runs whenever the plan reaches a package, a run by hand,
  a push to main but for its macOS jobs (below), and every job after a change to the workflow, to the gate's own code in xtask or to
  a path the map cannot place. The plan is the pull request's own code, so the map is not the only guard: before the
  plan is trusted, the changes job reads the changed paths with plain git, and a change under
  `.github/` or to a file the plan is built from (the workflow's Plan step names each), or a git
  error, runs every job as a run by hand does, carries nothing and checks that each selection is
  true and that both frontend suites and real-programs run whole. A push to main runs only what changed since the newest push run of main that passed, as
  a pull request runs what changed since its base: `gate-plan --since-green` reads at most twenty
  completed push runs of main, newest first, and plans from the head of the first whose own
  `gate` job passed on the run's first attempt and is an ancestor of the pushed head
  (`xtask/src/gate_map/push_base.rs`). A run whose every job was skipped concludes `success` too,
  and a rerun is named on landing, so neither is a base. A red or cancelled run does not move that
  base, so a job red on main, or a merge whose waiting run a newer push replaced, is judged again
  by the next run. When that run started on an earlier UTC day, or its start cannot be read, lint
  and the dependency scans run whatever the change reaches: lint fails an advisory ignore whose
  date has come, and the scans judge advisories that change with the world. A `before` that names
  no commit or a force push, a failed read of the runs or jobs, no green run among the twenty, or a
  change that cannot be measured runs every job; `gate` names the base in the run's summary. A
  newer run of a pull request cancels the older one. A push to main never cancels a running run:
  main's runs take longer than the time between merges, so cancelling would leave main with no
  verdict and no green base. GitHub keeps one waiting push run and replaces it with a newer one,
  which plans from the last green run and so covers every merge between. A run by hand has a
  group of its own. A push to main skips `mac-crates` or `mac-tauri` when the run of the pull
  request it merged already passed that job on the same files (`xtask/src/gate_map/merged.rs`).
  The push must have a green base, and no path changed since that base may be the plan's own
  code (the workflow Plan step's `plan_code`, the one list, which `merged.rs` reads from the
  workflow); with no green base nothing is skipped. The pushed head is a merge of exactly two
  parents, its first parent is an ancestor of its second, the pull request's head, and its tree
  is that head's tree. Main takes no force push, so the pull request's run tested that same tree.
  Every pull request run of that head, in every status, is completed, is this repository's own
  and names the same head branch, and the newest by id is the newest by creation time: a run
  still queued or running, a rerun included, runs the job. A run's `pull_requests` list, which
  GitHub empties once the pull request is merged, names when not empty one pull request into main
  with that head on the merge's first parent. In the newest run the job passed on its first
  attempt and on its latest, and `gate` passed on its latest, so a job green only by a rerun runs
  again. `mac-crates` runs only the plan's packages and hand-over tests, so two more rules hold
  for it. That run was created strictly after every push run of main for the merge's first parent
  (every push to main starts one; none, an unreadable time or an equal one runs the job), so its
  base was that first parent and its own plan covered the change to the merge; what stays assumed
  is that GitHub forms a run from main as it stood at the event that starts it. And the push's
  green base is the merge's first parent, or the plan of the change from that base to the first
  parent selects neither the job nor its hand-over tests: an earlier merge's macOS work that no
  run of main passed is never hidden behind a later one. `mac-tauri` needs neither rule: it runs
  both Tauri crates whole, so the tested tree alone decides it. A job the pull request's run did
  not run runs as the push's plan says. Before any plan code runs, a merge that itself brings a
  file of the plan's own code, or whose changed paths git cannot read, skips nothing; `merged.rs`
  refuses such a file changed anywhere since the green base. Any doubt (a failed or partial read,
  a missing field, runs that disagree) runs the job. `gate` names each skipped job, the head and
  the run in the run's summary. Build caches are restored in every run and saved only by a push to main, for
  the jobs it runs (so `mac-tauri`'s cache comes mainly from the nightly), by `mac-cache.yml`, and by the nightly's `mac-crates` and `mac-tauri` (above), and only when that job's own build or test step passed: a red or cancelled job
  saves none, since its half-built cache recorded as built on its commit would test stale code. A
  job saves only when it builds the same set in every run; the hosted `mac-crates` tests only the
  packages a change reaches, so it never saves; `mac-cache.yml` and the nightly's `mac-crates`,
  which each build every package, save that cache when their build step passed, whatever the
  nightly's tests then say.
  The test partitions build nothing and restore no build cache: each restores only `~/.cargo`'s
  downloads, which the test build (`rust-build`) saves on a push to main under its own save's guard, and then
  fetches what a changed lock adds. The hosted gate's `gate` check, green on a pull
  request's exact head commit, is the merge gate (AGENTS.md, "Git and worktrees").
- **A timer starts `nightly` every other night.** `cargo xtask nightly-timer install` writes the
  launchd timer `io.hylla.nightly` into `~/Library/LaunchAgents/io.hylla.nightly.plist` and loads
  it; `nightly-timer remove` unloads it and removes the file and the program; `nightly-timer
  status` says whether the file and the program exist, whether it is loaded and what the next
  fire does. Nothing is written by hand (`xtask/src/nightly_timer.rs`). Install copies the
  running xtask program to `.hylla/bin/nightly-timer` in the checkout, and the timer file starts
  that copy, so a later build never changes it. Install waits until launchd no longer finds the
  old timer before it loads the new one. launchd fires at 03:00 each night, or at the next wake
  when the Mac slept through it; a fire runs only from 00:00 to 06:00 local time and otherwise
  logs `skipped: outside the night window` and records nothing. The timer only hands the job
  over: it runs `/Volumes/HyllaBuild/heavy-bin/heavy run-job nightly --holder
  <operator> --key nightly-<date>`, as `orch` unless `--holder` names another operator, and names
  only the path of that operator's credential file. The run service still judges load, disk and
  the gate checkout's lock, and keeps the run's log. launchd has no "every other night", so the
  fire reads the local date of the last run: two or more days after it, the night runs; a night
  the Mac missed runs at the next fire inside the window. An install records no run, so with none
  recorded the first fire inside the window runs.
- **Where a nightly result lands.** The timer keeps `.hylla/logs/nightly/` in the checkout it was
  installed from: `last-run` (written as soon as the run service has taken the run), `fires.log`
  (one line per fire: ran, skipped, refused or failed, and why) and `<date>.result` (the run's
  `NIGHTLY_RESULT` and `NIGHTLY_HEAD` lines, its run id, key, end line and output path). A
  refused hand-over records no run, so the next fire asks again. The folder keeps the
  newest 30 results and 400 fire lines. A red result reaching a card is owed.
- **The run service's `nightly` job** is declared in its config as the `gate` job is: in the
  gate's checkout, under the gate job's environment, `argv = ["cargo", "xtask", "ci-job",
  "nightly"]`, started by `orch`. It writes no marker, so it holds every session while it runs.
- `real-app` needs `CARGO_TARGET_DIR` (or the checkout's `.hylla/cargo-build.toml`) and
  `CASCADE_SCRATCH_ROOT`, and refuses without them. Its WebDriver build goes in the `-tauri`
  sibling of that build folder. `GATE_FLAKES` names the load-flake ledger; without it the job
  writes its own under the build folder, `gate-flakes/real-app-<secs>-<pid>`, and prints its flake
  note; each such run first removes all but the newest 10 of those folders.
- **In the gate's checkout, one run at a time.** `all`, `changed`, `release-check`, `nightly`
  and a by-name `real-app`, `timing`, `e2e`, `e2e-full`, `tauri-suites` or `docs` each hold
  `gate-checkout-run.lock` beside the gate's build folder (`hold_checkout` in
  `xtask/src/gate_checkout.rs`). Whoever starts second waits up to 30 minutes, says once whom it
  waits for, then refuses, names the holder and says to send the run again when that run ends. The lock is held around the run's incremental-state
  trims too. The recipe holds it only through its `real-app` step.
  Another checkout takes no lock.
- Jobs run one at a time, `deps-security` first, then the order of `JOBS` in
  `xtask/src/ci_job.rs`. The scan is cheap, and a new advisory can fail it on an unchanged tree.
- `all`, `changed` and `release-check` stop at the first failed job. The summary names each later
  job NOT RUN, never PASS or SKIP, and the run fails with no receipt. `--keep-going` runs every job
  and reports every red, except after a red first step or a red quick job (`deps-security`, `lint`,
  `frontend-static`): then nothing more runs.
  - **A gate round stops at its first red job, of any kind.** In the gate's checkout `changed`
    ignores `--keep-going` and says so (`round_keeps_going` in `xtask/src/ci_job.rs`). A test
    that only timed out in the test job's nextest run or a vitest run is no red: its step reruns
    it alone twice, the job passes when both reruns pass, and the round goes on. In every other
    step a timeout is red. An assertion failure is never rerun. The passes before the red
    stay recorded, so a rerun on the same tree reuses them. A fix changes the tree, so the run
    after a fix runs every selected job again.
- Each summary line starts with its verdict word, then the job's wall time (`reused` for a reused
  job), then the job. The run's total and its 8 slowest steps follow; `step done:` lines mark each
  step's end in the live log (`xtask/src/job_times.rs`).
- **`changed` keeps each job's PASS, so a fix run does not repeat the jobs that passed.**
  - The job loop records each job's real PASS as it happens, in
    `<git common dir>/hylla-gate-stamps/<tree>-<base>.jobs.json` (`JobLedger` in
    `xtask/src/gate_stamp.rs`).
  - The key is HEAD's tree, the tested base, the job, and a fingerprint: the tested
    selection, the tier environment and the actual toolchain versions. The tested base is the
    resolved `origin/main`, or HEAD's merge-base with it when `origin/main` is past that
    merge-base by docs or rules alone, as the two points below allow (`pin_tested_base` in
    `xtask/src/gate_stamp.rs`). The
    tree binds `xtask/` too, so any change to the gate's own code voids every record.
  - A later run on the same key names each recorded job REUSED, with the id and time of the run
    that passed it, and runs the rest. `--no-reuse` runs every job, and still records.
  - `deps-security` always runs: its advisory database moves while the tree stays the same.
  - A `lint` pass holds only on the UTC day its run started: lint checks each advisory ignore's
    expiry against today.
  - A failed, skipped or NOT RUN job records nothing. `changed` refuses a dirty tree before any
    job runs. A run records nothing once HEAD or the tree moves, or once `origin/main` moves by
    more than docs or rules.
  - **A docs or rules change that lands in main while a round runs keeps the round's passes.**
    "Docs or rules" is the one path list `gate-proof --docs-only` takes (`receipt_docs_path` in
    `xtask/src/gate_stamp.rs`), checked on each commit main gained along its first parents
    (`docs_base_advance`). The round records each pass, and its receipt names the base it tested,
    which `lane land` accepts by the same rule (`tested_base_holds`). A rerun on the same tree
    tests that same base, so it reuses those passes. A move of main that touches any other path,
    alone or beside docs, voids the passes as before.
  - **A rules move of main holds only beside a batch that leaves rules and their checker alone.**
    The rules files are no prose: lint's constitution check reads them. When main's move touched
    one, the batch's own change since the tested base may touch no `AGENTS.md`,
    `.hylla/constitutions.json`, nothing under `.claude/`, `xtask/` or `.hylla/launcher/` (the
    check's code). Else the
    merge would join main's rules to a checker or rule text no round has run together, so the
    passes are void and the batch merges main and runs again. A move of prose alone holds beside
    any batch.
  - The receipt is written only when every selected job PASSED or was REUSED on this exact key.
    Its `passed_by` list names, for each job, the run that passed it.
**THERE IS NO PRE-PUSH HOOK:** `.githooks/` holds only `pre-commit`. Main is reached only by
merging a pull request.
Process records live on the board, not in the tree; do not add a records tier.
**The hosted gate covers `owned-pins`. Workspace doctests and the real-app tier run nightly and
by hand, not per merge.** The nightly reports CLI size without a size threshold. It is not push
proof. A person also runs `cargo xtask size` when building stable or a release.
Coverage runs by `cargo xtask coverage`, outside the push recipe.
**PDFIUM MUST BE REQUIRED WHERE REAL-PDFIUM TESTS SUPPLY PROOF.** The recipe exports
`PDFIUM_TEST_LIB_DIR` and `PDFIUM_TEST_REQUIRED`; missing setup must not become a green skip.
The deleted composite action supplies nothing. Check the distinct local job's environment too.
**THE HOSTED `lint` JOB RUNS `doc-counts` AND `doc-foundation`.** They guard
`docs/constitution/architecture.md`, `preamble.md`, the plan and `docs/constitution/crates.md`; the
gate map sends an edit of one of those to `lint`, so a pull request that breaks one turns red.
`cargo xtask check-mine` runs both when a doc or a crate manifest changed. Run
`cargo xtask doc-counts` and `cargo xtask doc-foundation` by name to check one alone.
**AND THE LINT TIER IS WEAKER THAN ITS NAME IN TWO SEPARATE WAYS, BOTH MEASURED.**
**(1) `biome` EXITS 0 ON WARNINGS.** `app/tests/e2e/kanban.spec.ts` already emits a warn-level
`style/noNonNullAssertion` at HEAD, so the job is green today and catches **error-level rules ONLY**.
`--error-on-warnings` is deliberately NOT set: it would go red immediately and diverge from
`app/package.json`'s `lint` script, which the CI step matches byte for byte. **A rule the ban depends
on is therefore promoted to `error` BY NAME** — `suspicious/noExplicitAny` and `suspicious/noTsIgnore`
both are; a rule left at `warn` enforces nothing.
**(2) `vcs.useIgnoreFile` STILL SUBTRACTS GITIGNORED FILES FROM "`.`".** `app/biome.json`'s
`files.includes` carries NO directory exclusion — `src/components/ui/**` and
`src/components/ai-elements/**` are linted like everything else, because an error-level rule aimed
away from the only file that violates it checks ZERO files and reports green. Vendored
shadcn and ai-elements files are therefore in scope; a violation in one is fixed by a typed wrapper
in `modules/` or a reasoned `@ts-expect-error`, never by a hand-edit a regeneration discards.
**THE PUSH RECIPE RUNS `frontend-static` ITSELF**, by `cargo xtask ci-job frontend-static`, so
tsc, biome and the licence lists reach `GATE_RESULT`; the vitest projects run on the hosted gate
only (`ci-job frontend-unit`), and the recipe names them as skipped. Its
other FE step is `step e2e ... cargo xtask gate-flakes e2e`, which runs what `pnpm test:e2e` runs:
`tsc --noEmit -p tsconfig.e2e.json` followed by the main, quiet-board and stale-list runs
(`playwright.config.ts`, `playwright.quiet.config.ts`, `playwright.stale.config.ts`), read from
the script itself. **Do not read a green `frontend-static` as
"the frontend lints clean"** — see (1) and (2) above.

**NEVER READ THE GATE'S STATUS THROUGH A PIPELINE OR A TRAILING `echo`. Redirect to a log and read
the `GATE_RESULT` token out of it** — the token is the verdict. **A wrapper ending
`; echo "gate exit=$?"` reports exit 0 over a FAILING gate**, because the shell's status is the
echo's. Push is standing-authorized behind a passing gate, so that reads as permission to push
over red. Put NOTHING after the script in the command list. Note `set -o pipefail` above protects
a pipeline INSIDE this script; it does NOT protect `bash gate.sh | tail`, because the pipefail
setting belongs to the shell that owns the pipeline, and there the outer shell owns it.

**A reported SKIP is not a false pass — but it is not a pass either; name every skipped tier.** Then:
orch commits, brings the board up to date and pushes (standing-authorized); the hosted check `gate`
on the exact head SHA is the merge proof, but for the changes AGENTS.md "Git and worktrees" lands
with no `gate` check. The
ORCHESTRATOR may `git add -N` untracked files before diff review — **subagents never stage**.

Sandbox note: loopback-bind tests fail under sandbox solely because local port binding is denied —
rerun that partition outside the sandbox for the authoritative result.

