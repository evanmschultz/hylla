# Constitution detail — §2 check commands and §2.1 pre-push gate

> Detail tier of `HYLLA.md`, same authority. `HYLLA.md` §2 and §2.1 state the rules in brief and point
> here; "this file" below means the constitution. Read this before running the gate or any
> Cargo command.

## Check commands

```bash
cargo xtask ci      # the local aggregate gate. Its steps and their order are `ci_steps()` in
                    #   xtask/src/main.rs — read them there, never from a list here.
                    #   The last step is the size REPORT, which never fails (DL-401).
                    #   Coverage floor (70%) is NOT hard — degrades to a REPORTED SKIP when
                    #   cargo-llvm-cov is absent (`coverage()` in xtask/src/main.rs). Nightly
                    #   .github/workflows/coverage.yml IS blocking where it runs. This is the
                    #   before-a-release run: the §2.1 push recipe never runs coverage (DL-591).
# EVERY cargo build lands under the declared scratch root. `.claude/hooks/cargo_target_guard.py`
# REFUSES a Bash call that INVOKES cargo or a `cargo-<sub>` binary unless a target-dir override
# (CARGO_TARGET_DIR, `--target-dir`, `--config build.target-dir`) or the cargo config cargo reads
# puts it inside the root, and every other artefact dir it names lands there too; the refusal names
# the root. A command that only MENTIONS cargo (`rg cargo`, a commit message) passes. Assigning
# CARGO_HOME, unsetting the target var, and `env -i` are refused. Known-open spellings are listed in
# the hook's docstring. WHY: 65 GiB of cargo target dirs accumulated in Claude session scratch —
# outside every sweep's reach, because the reaper only governs the declared root.
export CARGO_TARGET_DIR="$(python3 -B .claude/tools/reap.py root)/hylla-gate-lane-<lane>"
cargo check --locked -q          # quick sanity
cargo nextest run -p <crate>     # focused tests
```
`cargo fmt`, `cargo-fmt`, `cargo --version`, `--help`, `--list` and `cargo locate-project` need no
target dir — they write no artefacts, and the guard lets them through. Machine-specific paths live in `.hylla/MACHINE.md`
(untracked), never here.

## Python for the dev tooling (DL-533)

- The hooks and tools under `.claude/` and `.githooks/` are Python. Its version is pinned exactly.
- **CI and locally: `3.14.10`.** CI installs it with `actions/setup-python`; the WHY is in
  `.github/workflows/ci.yml`'s header. Locally, `python3 --version` must print `Python 3.14.10`.
- **Enforced:** `PYTHON` in `xtask/src/ci_job.rs` is the one pin. `cargo xtask ci-job lint`,
  `cargo xtask tool-suites` and `cargo xtask doctor` refuse another interpreter, and a test fails
  when ci.yml installs a different version.
- **Where the suites run (DL-533 item 5):** the hook suites (`.claude/hooks`, `.githooks`) run in
  `ci-job lint`, so hosted CI runs them. The `.claude/tools` suites run in the local gate only:
  `cargo xtask tool-suites`, part of `cargo xtask ci` and of the recipe below.
- Moving the pin follows §2's rule: the newest stable older than 72h, in CI and here together.

## Mutation testing (DL-581, DL-587) — never a gate

- **Agents do not mutate code by hand to test a test.** They run these tools, on changed code only,
  in their own lane.
- **Neither tool is a gate.** No gate, `cargo xtask ci` or push step runs them, and a low score
  never fails anything. They run on demand and nightly.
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
  - `pnpm mutate`: every source file. Hours; for the nightly run, not a lane.
- **It mutates IN PLACE.** Specs read files beside `app/` by relative path, which a copied sandbox
  breaks. Stryker keeps the originals in `app/.stryker/tmp/backup-*` and restores them when it
  ends. So: **no other agent edits the checkout while it runs**, and after a killed run, check
  `git status` and restore from that backup.
- Concurrency is declared: `STRYKER_CONCURRENCY` (the run queue's budget) when set, else 4 test
  runners; `--concurrency <n>` for one run outranks both. Incremental: results in
  `app/.stryker/incremental.json` make the next run retest only changed code and tests. The
  summary's "All files" row also counts reused results for files outside this run's `--mutate`
  list; judge each file by its own row.
- Output (gitignored): `app/.stryker/report.html` and `report.json`.
- Trial (DL-587 item 2), done: on `src/modules/editor/lib/eol.ts`, Stryker's initial run executed
  258 tests, the same 258 that `vitest related src/modules/editor/lib/eol.ts --run` runs. A
  deliberately weak spec (one in-range case for a clamp) left all 4 boundary mutants surviving.
- Known limit: TypeScript 7 has no JS API for Stryker's tsconfig rewrite. In-place mode skips the
  rewrite, so it does not bite today.

### Rust: cargo-mutants 27.1.0

- Installed as a tool at `~/.cargo/bin/cargo-mutants`, **never in `Cargo.toml`**.
- Run on the lane's changed Rust. Keep its mutation target separate from the baseline target:
  **every run under the memory watchdog (below) is started from the standalone `cargo-mutants`
  binary, never as the `cargo mutants` subcommand — the subcommand resets `CARGO` and would unwrap
  the run silently.** Build the watchdog once into the run's own `-mutants` target first, so no
  build holds the target lock while the lab runs:

```bash
git diff main > <scratchpad>/lane.diff
CARGO_TARGET_DIR=<scratch root>/hylla-gate-lane-<job>-mutants \
  cargo build --release -p xtask --bin hylla-mutant-watch
CARGO_TARGET_DIR=<scratch root>/hylla-gate-lane-<job>-mutants CARGO_BUILD_JOBS=4 \
  CARGO=<scratch root>/hylla-gate-lane-<job>-mutants/release/hylla-mutant-watch \
  cargo-mutants --in-diff <scratchpad>/lane.diff -p <crate> --jobs 1 \
  --output <scratch root>/hylla-mutants-<job>
```

- **The memory watchdog wraps every cargo phase of the lab.** cargo-mutants calls back into cargo
  through `$CARGO` (cargo-mutants 27.1.0 `src/cargo.rs`, `cargo_bin()`), so exporting `CARGO` to
  `hylla-mutant-watch` puts its parent-pid footprint walk (200 ms samples, `phys_footprint`, whole
  descendant tree, fail closed) around every test phase. A cap kill does not exit: the watchdog
  holds the phase open so the lab's own test timeout — explicit `--timeout`, or its 300 s fallback
  (`src/timeouts.rs`) — ends the run as `Timeout`, never as `Caught` and never as a pass (a plain
  SIGKILL reads as `Exit::Signalled` → unclassified `Failure`, which cargo-mutants only warns about
  and counts in no bucket, `src/outcome.rs`). Watchdog output is prefixed `hylla-mutant-watch:`
  and a cap kill says `MEMORY CAP` in the scenario log. The cap lives in
  `<scratch root>/.hylla-mutant-cap.json` as `{"mutants_memory_cap_bytes": N}` — a file of its own,
  because `.hylla-run-guards.json` refuses an unknown key and would refuse every heavy run on the
  machine if the cap were declared there; absent, the ruled default is 4 GiB.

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
  CARGO_BUILD_JOBS=4 CARGO=<scratch root>/hylla-gate-lane-<job>-mutants/release/hylla-mutant-watch \
  cargo-mutants --in-place --in-diff <scratchpad>/tauri.diff \
  --output <scratch root>/hylla-mutants-<job>-tauri && git status --short
```

(The watchdog binary is built once per job into the `-mutants` target before the lab starts, as the
`--in-diff` block above shows. `--in-place` already refuses `--jobs`; the watchdog adds no other
constraint.)

- Mutation builds can replace cached test binaries. Every artifact destination, including env,
  Cargo config, forwarded arguments and `.cargo/mutants.toml`, must use an absolute
  `<scratch root>/hylla-gate-lane-<job>-mutants` target. The shared guard rejects baseline targets.
  When inherited `CARGO_TARGET_DIR` names an absolute baseline lane directly under the scratch
  root, mutation destinations must be that baseline plus `-mutants`. Without that identity, the
  guard checks the path shape only; it does not prove lane ownership. A baseline name ending in
  `-mutants` is ambiguous and supplies no job identity. Plain `-mutants` targets need no creation
  stamp. Lane cleanup enumerates this suffix and keeps a colliding target owned by a registered
  sibling job.
- Forwarded `--config` values use the direct Cargo file check. An existing file is refused even
  when its name looks like `net.retry=3`; that inline setting is allowed when no such file exists.
- Run from the source root. Source relocation and unreadable config fail loudly.
- `--in-diff` tests only mutants that overlap the diff. `-p` narrows to the crates you changed.
- **`--jobs 1` until the trial says otherwise.** cargo-mutants copies the tree once per job, but
  leaves `CARGO_TARGET_DIR` as it is, so parallel jobs would share one target dir and could
  overwrite each other's test binaries. That is the DL-587 item 2 check still owed.
- `--output` puts `mutants.out` under the scratch root, where `reap.py sweep` reclaims it, not in
  the source tree.
- **Trial status: not yet trialled across the workspace.** DL-587 item 2 asks that it reads the
  whole workspace, that parallel jobs keep their test binaries apart, and that a known-weak test
  shows up. Until that trial passes, results are hints, not evidence.

## 2.1 Pre-push gate recipe

**A GATE TESTS ONLY WHAT CHANGED (DL-440).**

- Every gate, for a lane and for a push, runs only the tiers the changed files can affect.
- A declared map from paths to tiers decides. A path the map does not know runs everything, so an
  unknown change is never under-tested.
- A tier is skipped only by that map. The gate names every tier it skipped, and why.
- A tier that reaches changed code through another layer still runs: a storage change runs the
  browser tier, because that tier's server sits on storage.
- A docs-only change runs no test tier. A front-end-only change runs no cargo tests (DL-431 item 3).

**ONE MAP, A LIGHT LOCAL GATE, THE HEAVY TIERS ON THE PULL REQUEST (DL-675, DL-676).**

- The local gate and hosted CI select their work from ONE map, `xtask/src/gate_map.rs`. Hosted
  CI's `changes` job asks it with `cargo xtask gate-plan --github-output`. There is no second map.
- The local gate is light: format, clippy and the unit tests of the changed crates, the changed
  area's front-end unit tests, and the typecheck. Run it before anything goes remote.
- The heavy tiers that a hosted job runs are skipped locally, each named "on the pull request's CI"
  with the job that runs it: `tauri-test` and `mobile-test` (`tauri-suites`), `foundation`
  (`test`), and `e2e` (`e2e`: on a pull request the Playwright project `webkit-1280x800` plus the
  warm-entry setup controls, on Linux; the whole browser matrix runs every other night
  in `e2e-full`, DL-716 item 3, DL-741). Coverage runs weekly.
- `real-app` is heavy too, but it drives the macOS desktop app, which no hosted Linux job can run.
  It stays in the local gate and says so, because a check no gate runs is not one.
- To run a heavy tier locally on demand: `GATE_HEAVY=tauri-test,foundation` (or `all`) before the
  recipe. `GATE_RESULT: PASS` stays the only pass.
- **A tree a passing gate already tested is not tested again (DL-676 item 4).** A passing run
  records the tiers it ran against HEAD's tree, in `<git common dir>/hylla-gate-stamps/<tree>.json`
  (`xtask/src/gate_stamp.rs`), so every worktree reads the same records. A later run on the SAME
  clean tree skips those tiers only when the resolved merge-base, tested package and vitest
  arguments, features and tier environment match. It names the stamp. Legacy tier-only records do
  not apply. The tree also binds the tracked recipe and tier config. Any difference runs them: an edit, an untracked
  file, or a commit that changes a byte. A run that starts with changes records nothing. A lane's
  check runs this recipe, so when the lane reaches main with the same tree, the gate on main skips
  what the lane already passed. `GATE_NO_STAMPS=1` runs everything the map selects.

### Machine-wide heavy-run queue

Heavy runs go through `python3 -B .claude/tools/lanes.py run <job> -- <command>`: Cargo builds
and tests, real-app tiers, simulator builds and tests, and full e2e runs. The shared queue prevents
separate lanes from each taking the whole machine. The queue keeps the command's exit status.
The job must have a registered lane. A command starts in that lane, or keeps its current
subfolder when already inside it.

**The run gets the lane's env.** The queue applies what `lanes.py env <job>` prints for the set
the command builds: the `# tauri:` or `# mobile:` line under `app/src-tauri` or
`mobile/src-tauri`, else the first line. A caller's `CARGO_TARGET_DIR` inside the scratch root
stands, and the run says so. A target dir outside the root is refused before the command starts.
So is a cargo command (also inside `bash -c`) that would build outside the root, by
`cargo_target_guard.py`'s own rule. `run --main` applies no lane env: a cargo command there names
its own target dir under the root.

**Each run gets a parallelism budget**: the cores divided by the holders at its admission, at
least 1. A run alone gets the whole machine. An earlier holder keeps its larger share, so six
holders on 12 cores ask at most 12+6+4+3+2+2 = 29 threads, and twelve ask at most 35, under the 76 load limit. The run sets
`CARGO_BUILD_JOBS`, `NEXTEST_TEST_THREADS`, libtest's `RUST_TEST_THREADS`, `PLAYWRIGHT_WORKERS`
(read by `app/playwright.config.ts`) and `STRYKER_CONCURRENCY` (read by `app/stryker.config.mjs`)
to the budget. A caller's lower value stands; a higher one is capped with a printed line.

**A value the command sets itself cannot be capped from outside, so it is judged.** That is an
assignment of one of the five variables (`env X=n`, `X=n cmd`, `export X=n`, inside `bash -c`,
`eval` or an alias body too), a cargo `-j`/`--jobs`/`--build-jobs`/`--config build.jobs`, a
nextest `-j`/`--jobs`/`--test-threads`, a libtest `--test-threads` after `--`, a Playwright
`--workers`/`-j` or a Stryker `--concurrency`/`-c` after any word that runs the tool (its name as
the last path part, or a path through its npm package), and a `--workers`/`--concurrency` after a
package runner (`pnpm`, `npm`, `yarn`, `bun`, `npx`, `pnpx`, `bunx`). A value at or under the budget stands, with
a line. A value over the cores is refused before the wait; one over the budget given at admission
is refused before the command starts.

**Refused before the wait:** the cargo hook's whole rule (target dir and job bound); an `unset`,
`env -u` or `export -n` of a budget variable, and `env -i`; a budget variable's name in any form
other than `NAME=n` or a plain `$NAME` read (`+=`, `printf -v`, `read`, `export $n=`); a command
naming a tool or a parallelism flag that cannot be read.

**The budget bounds honest work; it is not a security boundary.** Working around it is a DL-455
breach. The history's peak process count and load per job is the backstop. Not read: sourced
files, script files, and the flags inside a `pnpm` script. No budget yet: vitest
(`--maxWorkers`), and act's containers (`XTASK_ACT_BUILD_JOBS`).

**An interrupted wrapper** waits 2 s for its child. A child still alive then keeps its slot, and
its history row says `wrapper interrupted; child <pid> still running`, with no end time.

**A simulator boot holds the machine's one boot slot** (`xcrun simctl boot`, `simctl
bootstatus -b`, also inside `bash -c`; and `devices.py sim create --boot`). A second boot waits
and says so. A command that cannot be read and names `simctl` takes the slot too, since it may
boot. The queue guard treats a raw boot as heavy.

**`lanes.py queue --history [N]` shows the last N runs**: job, slot, holders, budget, load1, load5,
memory pressure and free memory at admission, seconds blocked, peak load1, load5 and process count
sampled every 5 s while held, end and exit. Memory stops of test apps follow the rows.
The history keeps the newest 500 rows; it drops the oldest first and counts every drop.

Work that belongs to the main checkout, such as `lanes.py seed refresh`, uses
`lanes.py run --main <job> -- <command>`. The command starts in the main checkout, or keeps its
current subfolder when already inside it. `<job>` is then only the queue label, so no job name
can start a command in main. `--main` is refused inside a lane: there, use `run <job>`. From the
main checkout, the queue guard's suggestion names `run --main <job>`.

`python3 -B .claude/tools/lanes.py queue` shows holders, waiters, settings, guards and memory
stops. The declared scratch root holds the machine-wide state. `queue --load-limit 76 --slots 12` changes admission
settings even while jobs run or wait. Each admission reads these settings again. A lower slot
count keeps current holders and blocks new admissions until the holder count falls below it.
Only an idle queue accepts `--wait-s 7200`, `--no-deadline` or `--poll-s 5`.
New queues have no wait deadline. A declared finite wait fails loudly and names the holders.
`priority <job> <integer>` changes waiting order without preemption; higher values go first,
and equal values keep FIFO order. Any legacy waiter forces FIFO for all waiters.
A run waits for a free slot, load5 below the threshold, load1 below `load1_limit`, memory pressure
at most `pressure_max` and free memory at least `free_memory_min_pct`. "Free memory" here is
`kern.memorystatus_level`, not free RAM: over 56 samples it tracked 100 − (wired + compressor)
percent within about a point, so anonymous pages count as free until they compress. It was tuned on
normal load only (73 to 85) and retunes from `queue --history`. Load 520 froze the Mac, so load1
counts again; the load1 spike of a simulator boot only delays an admission. The waiting line
shows every reading and limit, and each look reads them again. A failed read or a bad guards file
means no admission on that look, said on it.

The guards live in `<root>/.hylla-run-guards.json`, with no compiled default.
`lanes.py queue --load1-limit N --pressure-max N --free-memory-min-pct N --app-memory-limit-bytes N`
declares them, any time; a first declaration needs all four. A missing or bad file refuses
`lanes.py run`, `lanes.py app` and `focus.py open-binary` before anything starts. `release` and
`queue` never refuse. A test app whose footprint goes over `app_memory_limit_bytes` is stopped, that
one pid, and the stop is recorded under `<root>/.hylla-app-stops/`. `queue` prints each record, and
the job's next `release` repeats it once. The footprint covers one pid, not its WebKit children.

A child inherits its slot lock, so killing its wrapper does not
release a slot while that child still runs. A leftover background process that inherits the lock
keeps the slot; queue output and timeout errors name the PIDs with that slot file open.

**A LOAD FLAKE IS RE-RUN, NEVER HIDDEN (DL-600 items 2-3, DL-602 items 1-2).**

- A test that times out while the machine is loaded is re-run alone, by its exact id, twice. It
  counts only if both re-runs pass.
- Only a timeout is re-run. A wrong value is a real failure and is never re-run.
- The first failure's log is kept. The gate result names every re-run test ("PASS, 2 flakes
  re-run").
- Every flake becomes a card at once and is fixed: made fast and deterministic. Never raise a
  timeout to hide it.
- The pull request's CI runs one browser project, `webkit-1280x800`, in the hosted `e2e` job
  (DL-676 item 3, DL-716 item 3), when the map selects the e2e tier. Chromium, the other WebKit
  sizes and the quiet-board and stale-list runs are the whole matrix, in `e2e-full.yml`: every
  other night (DL-741), on dispatch, and before a release publishes. **Until release, a batch runs only the browser specs the
  gate map links to its changed paths; a change to shared code links to every spec (DL-732 item 3).**
  A red night is a card at once (DL-732 item 4). **At release and after it, every pull request runs
  the full set (DL-732 item 6).**
  In hosted CI, a test that passes only on Playwright's CI retry fails the job and is named "flaky"
  (`--fail-on-flaky-tests`, `E2E_FAIL_ON_FLAKY` in `xtask/src/ci_job.rs`); it is never green.
  A change the map cannot place runs everything.
- **The recipe does the re-run itself** for `vitest-app`, `vitest-mobile`, `e2e` and the real-app
  tier, through `cargo xtask gate-flakes` (`xtask/src/gate_flakes.rs`):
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
    off. The nightly `e2e-full.yml` declares it on its `Checks` step.
  - **Load is logged.** Every recipe step prints `gate-load: <step>: start|end: load1 … load5 …`,
    read by `cargo xtask gate-flakes load`. Each flake records the load at its first failure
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
  - **Not a timeout, so never re-run:** a wrong value; a test's own helper that throws its own
    words (`settings-models.spec.ts` "backend readiness timed out after"); `vi.waitFor` ending with
    its callback's last error; a run-level error (a web server that did not start, global setup, a
    file that did not load); a vitest hook that timed out; `interrupted`; a report that disagrees
    with the exit status.
  - The step prints `GATE_FLAKE_CARD:` for each flake, with its first failure kept in a
    `hylla-evidence-flake-*` dir under the scratch root; the orchestrator writes the card.
  - The verdict reads `GATE_RESULT: PASS (N flakes re-run: <ids>)`, and the stamp records the ids
    with their load (`flakes`), which `land.py pr` puts in the pull request's body. `e2e-full` is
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
- Whether the recipe narrows a lane's e2e to its mapped specs (DL-602 item 1) is state: read
  `xtask/src/gate_map.rs` and the recipe below. Until it does, whoever runs the gate narrows by hand
  and names it in the result.
- **A tool suite re-runs only when it writes a whole case report** (`lanetest.run_cases`); today
  these are the four real-desktop suites (`lanes_declare`, `lanes_pair`, `lanes_click`,
  `lanes_real_tier`). A case is a timeout only when it raised `lanetest.BoundExpired`, with no
  other error under it, from a wait on the machine being slow (an app starting, a window or page
  appearing, a server answering) and failed in no other way. Anything the case exists to prove is
  a plain failure, even when it is checked by polling. `cargo xtask tool-suites --run` re-runs
  such a case alone, by name, twice (`xtask/src/tool_suites.rs`). A failure outside any case, a
  missing or partial report, or any other failed case is real. A suite that writes no report has
  no re-run.
- Every mapped e2e gate runs the warm-entry controls and expiry configs, locally and in hosted
  CI. They run whole, with no browser-project, spec-path or shard filter. The expiry check waits
  for the real **30-second** setup deadline; this cost is required, not an optional slow check.

**THE MAP IS `cargo xtask gate-plan` (`xtask/src/gate_map.rs`).** The recipe below asks it once
and runs only what it selects.
- **What it compares:** the tracked tree against the merge-base of `GATE_BASE`. Unset, that is
  the upstream, else `origin/main`: for a push, the pushed range. A lane sets `GATE_BASE=main`.
  An untracked file is never pushed, so it never widens the plan: each one is named as
  "untracked: … not pushed, not gated; commit it to gate it".
- **How it selects:** `RULES` maps path shapes to tiers. A path inside a Rust package selects it
  and every package that depends on it through a path dependency, in all three Cargo graphs
  (`cargo metadata`). `READS` adds the files a package's tests read from outside it. A front-end
  file the Tauri crates' vitest contract specs import, at any depth, selects that crate, and so does
  what vitest reads to run those projects: `app/vite.config.ts`, `app/package.json`, the app's
  lock and workspace file, `app/tsconfig.json`, and the IPC shim the `desktop-link` project's
  plugin swaps in (`CONTRACT_CONFIG` in `xtask/src/ts_imports.rs`).
- **The root lock and manifest (DL-676 item 5):** a root `Cargo.lock` change selects only the
  workspace members whose resolved dependencies changed, from the base's lock against the tree's
  (`xtask/src/cargo_delta.rs`). A changed `[workspace.dependencies]` entry selects the members that
  inherit it, and their dependents. Any other root `Cargo.toml` change (`[profile]`,
  `[workspace.lints]`, members, `[patch]`, `[workspace.package]`), `rust-toolchain.toml`, or a lock
  that cannot be compared selects everything, and says why. `owned-pins`, `lint` (cargo-deny bans)
  and hosted `deps-security` still run on any lock change.
- **Unknown runs everything:** a path no rule names, `xtask/` and `.github/` run every tier.
- **It says why:** each changed path, what it selected, every tier as RUN or SKIP with a reason,
  and which hosted jobs a pull request with this change runs.
- **Guards that read every tracked file** (`lint`, `local-only`, the phone suite's team-id search)
  run for any change that is not prose. xtask's own suite (`gate-tests`) runs for any change that
  is neither prose nor front end, since it reads every package's source.
- **Narrowing:** `clippy` and `discovery` build `--workspace --all-features`, and so do the `tests`
  partitions, which then run only the reached packages through a nextest filterset
  (`-E 'package(=a) | package(=b)'`). `doctests` take `-p` for the reached libraries.
  The app's vitest takes `vitest related` when only app code and tests changed.
- **Coverage never runs on a push (DL-591 item 2):** it reruns every Rust test instrumented, so the
  push gate would run them twice. The plan always names it SKIP, "weekly on GitHub and before a
  release". It runs in `.github/workflows/coverage.yml` weekly (DL-716), and in `cargo xtask ci`, the
  before-a-release run. `the_push_gate_runs_the_rust_tests_once` holds the map to this.
- **A front-end-only change compiles no Rust, and still runs real-app and e2e (DL-591 item 3).**
  When the checkout differs from the base's tip only in paths the map calls prose or front end
  (`lanes.py gate-backend`, which asks `cargo xtask gate-plan --backend`),
  both tiers run on the base's shared builds, made once per base commit: the wdio dev app, the
  terminal daemon's program it runs beside it (`hylla-sessions`, kept per variant, since the app
  opens no terminal without it), and a nextest archive of the Tauri crate's tests
  (`hylla-shared-app`), and the three e2e binaries
  (`hylla-shared-e2e`). The archived tests run remapped onto the checkout, and the app loads the
  checkout's own `app/dist` through `HYLLA_LANE__DEV_URL`; Playwright pins the binaries from
  `HYLLA_E2E_PREBUILT_DIR`. `reap.py sweep` may delete `hylla-shared-e2e`; a run that sets
  `HYLLA_E2E_PREBUILT_DIR` itself gets the dir from `lanes.py shared-e2e [--base main]`, through
  the run queue, which builds only when the base moved or a binary is missing. The dev app serves
  the front end over loopback http where a shipped build embeds it, so this tier checks the
  checkout's front end against the base's backend, not the custom-protocol packaging. Any other
  change compiles both tiers as before.
- **Why the build is workspace-wide:** cargo unifies features over the selected packages only, so
  under `-p` a dependency can resolve to other features than under `--workspace` and build a
  second time. Measured with `cargo tree`: a `hylla-model` + `hylla-storage` closure resolves
  `tokio`, `serde` and `syn` without features the workspace turns on. The lane seed is built
  `--workspace --all-features`, so the same scope here leaves every unchanged crate Fresh. The
  filterset is intersected with nextest's `default-filter`, so the foundation stays out.
- **The cost of `-p` on doctests:** rustdoc compiles every doctest afresh on each run, so a
  workspace doctest run would build every crate's doctests for one change. `cargo test --doc -p`
  instead builds the reached libraries under their own feature set, which the seed does not hold.
- **Held to the source:** `every_read_out_of_a_package_is_routed_to_its_reader` scans every
  package for reads out of its own directory and fails when a change to one would not reach the
  reader. `the_recipe_asks_the_map_about_exactly_its_tiers` holds this recipe to the map's tiers.
- **What it cannot see:** a read built from a path the scan cannot resolve, and a front-end test's
  `fs` read, which `vitest related` does not follow. The rules route the ones in the tree today.
`cargo xtask ci-job changed` runs, locally, the hosted jobs the same map selects.

**A lane runs this same recipe** on its own build dirs: `GATE_NAME=hylla-gate-lane-<job>
GATE_BASE=main`. `lanes.py env <job>` prints that line. `cargo xtask gate-plan --base main` alone
prints what the lane owes without running it. Its dirs start from the shared warm seed, and a
merge into the lane swaps a moved dir for the current seed by itself (DL-591; the after-merge
hooks `lanes.py new` installs, `lanes.py hooks check`). `lanes.py new <job> --card <key>` refuses
while any lane holds unmerged commits with no standing lease or keep, and names each way out.

**LAND THROUGH A PULL REQUEST (DL-675).** After `GATE_RESULT: PASS` on local main's exact head, run
`python3 -B .claude/tools/land.py pr`. It refuses unless this recipe recorded a PASS for that exact
commit, with a distinct `e2e-full` tier. Only a successful full local e2e command requested with
`GATE_HEAVY=e2e` (or `all`) adds that tier; a light PASS does not. **That is what the tool does today, and it is stricter than DL-732 item 3. Until the tool requires the
mapped tier, a batch that ran only its mapped specs passes `--e2e-waiver q-e2e-engine-2026-10-21`, the
card holding his DL-732 words.** It pushes the batch branch `land/<sha12>` with `--no-verify` (DL-436
item 2), opens one pull request into main, and waits, bounded by `--timeout`, until the check named
`ci-result` has passed on that head SHA and no required check is pending or red. It then merges
with `gh pr merge --merge --match-head-commit <sha>`, never `--auto` and never `--admin`, and
checks the pull request is MERGED and that `origin/main` holds the head before it fast-forwards
local main. If `gh pr merge` turned on auto-merge or put the request in a merge queue instead, it
turns that back (`--disable-auto`, or GraphQL `dequeuePullRequest`) and fails, naming any
turn-back that failed. Any step that fails stops the run and names its command; none
falls back to pushing main. Work never lands by a direct push, and CI on the pull request runs
only the jobs its changed paths need. The container run in the pre-push hook is retired (DL-440 item 3).
Hosted CI is the second check, and it is watched.

**AFTER A FIX, RE-RUN ONLY WHAT BROKE (DL-737).** A fix moves the tree, so the old stamp no longer
matches. Do not re-run the whole gate. Re-run the tiers that failed and the tiers the fix's diff maps
to, record them with `cargo xtask gate-run record` (it prints a `GATE_RUN=<digest>` line), then run
`python3 -B .claude/tools/land.py pr --gate-run <digest>`. `land.py` then runs
`cargo xtask gate-run accept --run <digest> --base origin/main --heavy e2e --head <sha>` through the
load queue, from main, and lands only on its `GATE_RUN_ACCEPT: PASS` line with exit 0. The chain
must cover the whole plan, e2e included, and its run must be on the exact head. A stamp on the exact
head still decides first. Every refusal comes before any push or `gh` call. Hosted CI on the pull
request still runs in full.

**A LOCAL E2E WAIVER ONLY WHERE THE DEVELOPER RULED ONE.** `land.py pr --e2e-waiver <card>` names
the board card holding his ruling. It drops only the local full e2e requirement: the stamp's PASSes
on the exact head, counting only those whose scope matches the plan's `GATE_STAMP_SCOPE`
(environment aside), must still hold every tier `cargo xtask gate-plan --no-stamps` runs, and a
chain is accepted without `--heavy e2e` but with every other tier. The working tree must be clean,
since the plan reads it. The run prints `WAIVED: local e2e, by <card>`, the pull request body opens
with the same line (a reused request gets it as one comment), and the hosted e2e job must be green
before the merge. No agent uses it without that card.

**THE LOCAL GATE IS LIGHT; THE PULL REQUEST'S CI RUNS THE HEAVY TIERS (DL-676).** One change map
serves both.
- Locally: format, clippy and unit tests of the changed crates, the changed area's front-end unit
  tests, and typecheck.
- On the pull request: the same, plus the macOS Tauri suites, the e2e project `webkit-1280x800`,
  foundation and security. The whole e2e matrix runs every other night and before a release
  (`e2e-full`, DL-741).
- Tests a lane's check already ran on its tree are not re-run.
- A lock change selects only the crates whose resolved dependencies changed.
- Until it is built, today's gate stands.

Run the recipe on a quiet tree: no agent building and no other Cargo process.

**AN AGENT'S BUILD WORK RUNS AT ITS SESSION'S OWN PRIORITY.** Every Bash call inherits its
session's priority, and no hook changes it. Heavy runs wait their turn in `lanes.py run` instead.

**`lanes.py sim` BOOTS ONE SIMULATOR AT A TIME on this host**, and only while the 1-minute load is
under `sim_boot_load1_limit` (`lanes.py queue --sim-boot-load1-limit N`, no compiled value) and the
run guards hold. The developer's ruling on board card c7effde4 governs it: one simulator at a time,
booted only under the load limit. It waits, reporting, up to 30 minutes,
then refuses with nothing created. A job with a simulator already booted is refused; `lanes.py
release <job>` deletes it.

**`GATE_TARGET` must be exported ONCE and carried by EVERY Cargo-invoking step, including `xtask`** —
`target_dir` in `xtask/src/size.rs` falls back to `<workspace>/target` when `CARGO_TARGET_DIR` is unset, so an
unexported step silently measures the HK8-saturated default. Prefix `PATH` so rustc/llvm-cov/
llvm-profdata come from ONE matched rustup toolchain (§11). **`GATE_TARGET` is ONE STANDING PATH,
REUSED — never `mktemp -d` (DL-167, §11).** Reclaim the coverage dir explicitly with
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
export PATH="$HOME/.cargo/bin:$PATH"
# The declared, initialised scratch root (DL-350 item 1); refuses loudly when undeclared.
GATE_ROOT="$(python3 -B .claude/tools/reap.py root)" || exit 1
# The build dirs. A push uses the three standing `hylla-gate` dirs. A lane sets
# GATE_NAME=hylla-gate-lane-<job>, the dirs `lanes.py new` minted, so it builds on its own.
GATE_NAME="${GATE_NAME:-hylla-gate}"
export GATE_TARGET="$GATE_ROOT/$GATE_NAME"   # STANDING + REUSED. Never mktemp -d — DL-167.
GATE_TAURI="$GATE_ROOT/$GATE_NAME-tauri"
GATE_MOBILE="$GATE_ROOT/$GATE_NAME-mobile"
# The two CARGO_* exports below are a lane's profile env too: `PROFILE_ENV` in
# .claude/tools/lanes.py, which seeds build under and `lanes.py env` prints. lanes_test fails when
# they differ, since a unit built under one shares nothing with a unit built under the other.
# CARGO_INCREMENTAL=0: a gate dir runs full-workspace suites where almost nothing is reused, so
# incremental is pure cache cost here. Worth ~22 GB; see §11.
export CARGO_INCREMENTAL=0
# TEST_DEBUG only. CARGO_PROFILE_DEV_DEBUG is a NO-OP here — the manifest's
# [profile.dev.package."*"] override outranks the env var (§11). COST: a failing gate gives a
# symbol-only backtrace; re-run without this var, or in the workspace target/, to debug.
export CARGO_PROFILE_TEST_DEBUG=0
# pdfium for every real-loader test (`hylla_test_support::pdfium`): the integration checkout's
# gitignored vendor/pdfium/lib, which a lane borrows. REQUIRED here, so a missing library FAILS
# those tests; nextest would count their skip as a pass.
PDFIUM_TEST_LIB_DIR="${PDFIUM_TEST_LIB_DIR:-$(python3 -B .claude/tools/lanes.py pdfium-dir)}" || exit 1
export PDFIUM_TEST_LIB_DIR PDFIUM_TEST_REQUIRED=1
# This recipe runs as an ordinary user on a file system that obeys permission bits, so a test that
# proves "nothing was read" by a mode-000 folder (`hylla_test_support::file_modes`) FAILS here
# rather than skipping. Never set it where tests run as root, as in an act container.
export FILE_MODES_TEST_REQUIRED=1
mkdir -p "$GATE_TARGET"; echo "GATE_TARGET=$GATE_TARGET CARGO_INCREMENTAL=$CARGO_INCREMENTAL CARGO_PROFILE_TEST_DEBUG=$CARGO_PROFILE_TEST_DEBUG PDFIUM_TEST_LIB_DIR=$PDFIUM_TEST_LIB_DIR"
GATE_FAILURES=""
GATE_SKIPS=""
# This run's load-flake ledger (DL-600 items 2-3). The vitest, real-app, e2e and tool-suites steps re-run a test that only
# timed out alone, twice (`cargo xtask gate-flakes`; `cargo xtask tool-suites --run` for the tool
# suites); each one that passed both is written
# here, and the verdict and the stamp name it.
GATE_FLAKES="$GATE_TARGET/gate-flakes/$(date +%s)-$$"
# The xtask the plan below builds. Each step logs the machine's load at its start and its end, read
# by it, so a timeout can be judged against the load it ran under.
GATE_XTASK="$GATE_TARGET/debug/xtask"
step() { echo "=== $1 ==="; local s=$1; shift; "$GATE_XTASK" gate-flakes load "$s: start" || GATE_FAILURES="$GATE_FAILURES\n  FAILED: the load at $s's start"; "$@" || GATE_FAILURES="$GATE_FAILURES\n  FAILED: $*"; "$GATE_XTASK" gate-flakes load "$s: end" || GATE_FAILURES="$GATE_FAILURES\n  FAILED: the load at $s's end"; }

# THE DL-440 MAP decides every tier below (`cargo xtask gate-plan`, §2.1 above). It prints each
# changed path, what it selects, and every tier as RUN or SKIP with the reason. A plan that fails
# or stops short fails the gate before anything runs.
# The heavy tiers a hosted job runs are left to the pull request's CI and named as skipped;
# GATE_HEAVY=<tier,...|all> runs them here as well (DL-676 items 2-3). A tier a passing gate already
# ran on this exact clean tree is skipped and names its stamp (DL-676 item 4); GATE_NO_STAMPS=1 runs
# it anyway.
GATE_PLAN="$(env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-plan --shell ${GATE_BASE:+--base "$GATE_BASE"} ${GATE_HEAVY:+--heavy "$GATE_HEAVY"} ${GATE_NO_STAMPS:+--no-stamps})" || { echo "GATE_RESULT: FAIL (no plan)"; exit 1; }
eval "$GATE_PLAN"
[ "${GATE_PLAN_DONE:-}" = 1 ] || { echo "GATE_RESULT: FAIL (plan incomplete)"; exit 1; }
# A tier the plan does not decide RUNS: only the map skips a tier, and each skip is named. Every tier
# that runs is listed in GATE_RAN, which a passing gate records against GATE_TREE at the end.
GATE_RAN=""
GATE_REALAPP_SKIP_NOTE=""
runs() {
  local run="GATE_RUN_${1//-/_}" why="GATE_WHY_${1//-/_}"
  if [ "${!run:-1}" != 0 ]; then GATE_RAN="${GATE_RAN:+$GATE_RAN,}$1"; return 0; fi
  echo "=== SKIPPED TIER: $1 — ${!why} ==="
  GATE_SKIPS="$GATE_SKIPS\n  SKIPPED: $1 — ${!why}"
  return 1
}

# FIRST, because it is seconds and it decides whether the rest is worth spending. NETWORK-BOUND
# (`git ls-remote`), which is why it is a PRE-PUSH step and NOT in `cargo xtask ci` — offline there
# would turn an infrastructure condition into a merge block. It FAILS CLOSED: an unreachable remote,
# an unparseable tag, a `rev`/branch pin, or an empty owned set are all UNKNOWN, and unknown is not
# a pass.
runs owned-pins && step owned-pins env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask owned-pins
# Hosted CI's lint job through its own entry point, minus its whole-workspace clippy: fmt,
# env-guard, test-doubles-guard, exact pins, the hook suites, and the only tier that runs
# cargo-deny's duplicate-version bans, so a lockfile that quietly gains a second generation of a
# crate fails here and not first on GitHub. Hosted CI's lint keeps the workspace clippy.
runs lint && step lint env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask ci-job lint-no-clippy
# The machine-path scan reads every tracked file; `tool-suites` runs it with the rest when selected.
runs local-only && step local-only python3 -B .claude/tools/local_only_test.py
# clippy, discovery and the partitions build the whole workspace with every feature, as the seed
# does (`STEPS` in .claude/tools/lanes.py), so only what the change touched compiles. The partitions
# then run only the packages the plan reached (GATE_TEST_SCOPE, a nextest filterset).
runs clippy && step clippy env CARGO_TARGET_DIR="$GATE_TARGET" cargo clippy --workspace --all-targets --all-features -- -D warnings
runs discovery && step discovery env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run --workspace --all-features --no-run

if runs tests; then
  for N in $(seq 1 "$GATE_PARTITIONS"); do
    step "partition $N/$GATE_PARTITIONS" env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run \
      "${GATE_TEST_SCOPE[@]}" --all-features --partition "count:$N/$GATE_PARTITIONS" \
      --test-threads=8 --no-fail-fast
  done
fi
# xtask's suite holds the gate's own configuration to every package's source; `tests` runs it with
# the workspace when every tier runs.
runs gate-tests && step gate-tests env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run -p xtask --no-fail-fast

# NEXTEST DOES NOT RUN DOCTESTS, so a `compile_fail` seal proving an API cannot be
# misused from outside the crate never executes in the partitions above. Doctests
# compile as EXTERNAL crates, which is exactly why they are the right instrument
# for a seam lock and exactly why they are invisible here without this step.
# The rustdoc check rides the same scope, under the flags hosted CI's lint job uses
# (`RUSTDOC_FLAGS` in xtask/src/ci_job.rs): every intra-doc link resolves, private ones included.
# It reuses the check builds the clippy tier left in GATE_TARGET and writes only its `doc` dir.
if runs doctests; then
  step doctests env CARGO_TARGET_DIR="$GATE_TARGET" cargo test --doc "${GATE_DOC_SCOPE[@]}"
  step rustdoc env CARGO_TARGET_DIR="$GATE_TARGET" RUSTDOCFLAGS="-D warnings --document-private-items -A rustdoc::private_intra_doc_links" cargo doc --locked --all-features --no-deps "${GATE_DOC_SCOPE[@]}"
fi
# The plan always skips coverage (DL-591): `cargo xtask ci` and the weekly workflow run it.
runs coverage && step coverage env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask coverage
runs size && step size env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask size
runs feature-checks && step feature-checks env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask feature-checks
# The partitions above skip crates/hylla-foundation (nextest default-filter): it is red BY DESIGN
# until the founding behaviours exist (DL-348 item 10). This step is its gate — a listed test that
# passes, or an unlisted one that fails, is red. Needs the declared language servers on PATH.
runs foundation && step foundation env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask foundation

# The .claude/tools suites: hosted CI does not run them (DL-533 item 5), so this is their only gate.
# Each runs with XTASK_TOOL_SUITES_REQUIRE_REAL=1, so a real tier behind a stand-in RUNS or fails: the
# declare and pair suites build this checkout's wdio desktop per identity in "$GATE_TAURI/desktops"
# and launch it in the background. Every SKIP line a suite still prints is named again at the end.
# First, on macOS, it runs `lanes.py shared-app --base main`: main's shared wdio desktop
# (`hylla-shared-app`), built only when main moved, for the pair suite's shared tier, which fails
# under REQUIRE where that build is not current. One shared build per main commit, in this run's
# queue budget; a failed build fails the step.
runs tool-suites && step tool-suites env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask tool-suites --run "$GATE_FLAKES" --keep-in "$GATE_ROOT"
# `frontend-static` through the SAME entry point hosted CI calls: tsc over src and e2e, biome lint
# and format, and `licence lists current`. The vitest steps run each project's binary as
# `ci-job frontend-unit` does, narrowed by the plan to `vitest related` where it can be, through
# `gate-flakes`, which reads vitest's JSON report and re-runs only a timeout. All need
# `pnpm install --frozen-lockfile` in app/ AND mobile/.
runs frontend-static && step frontend-static env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask ci-job frontend-static
runs vitest-app && step vitest-app env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-flakes vitest-app --run "$GATE_FLAKES" --keep-in "$GATE_ROOT" -- "${GATE_VITEST_APP[@]}"
runs vitest-mobile && step vitest-mobile env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-flakes vitest-mobile --run "$GATE_FLAKES" --keep-in "$GATE_ROOT" -- "${GATE_VITEST_MOBILE[@]}"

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
  --manifest-path app/src-tauri/Cargo.toml --no-fail-fast
if runs mobile-clippy; then
  step mobile-fmt env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask fmt-manifest mobile/src-tauri/Cargo.toml
  step mobile-clippy env CARGO_TARGET_DIR="$GATE_MOBILE" cargo clippy --locked \
    --manifest-path mobile/src-tauri/Cargo.toml --all-targets -- -D warnings
  step mobile-rustdoc env CARGO_TARGET_DIR="$GATE_MOBILE" RUSTDOCFLAGS="-D warnings --document-private-items -A rustdoc::private_intra_doc_links" cargo doc --locked --manifest-path mobile/src-tauri/Cargo.toml --no-deps
fi
runs mobile-test && step mobile-test env CARGO_TARGET_DIR="$GATE_MOBILE" cargo nextest run --locked \
  --manifest-path mobile/src-tauri/Cargo.toml --no-fail-fast
# THE REAL-APP FILES TIER (DL-435 item 4): the front end's boundary fakes (`FakeDisk`,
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
# the same way, four times: a localStorage key and a comment draft's board copy written just before
# an answered quit, each with a control quitting 3 s later; the board specs' orchestrator writes through `hylla serve` on
# that app's data dir, with the app binary as the CLI. The gate excludes the standalone full-links,
# Show N more and newest-first entries: the six-spec loop already runs their cases. Their standalone
# entry points remain available for diagnosis and stay in nextest's painting-window group.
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
# close through AppKit, needs "Quit Hylla?" for each with the app still running, and needs its
# Quit to end the app with the terminal service and its shell still running; Cmd-Q with the main
# window minimised behind Settings must bring it back in front to ask, the app never made active.
# `real_app_exit_failure_visual` holds layout writes at a page-local IPC fault, then rejects them:
# quit and update must show an inline alert and keep keyboard Cancel or Not now usable. It writes
# screenshots and axe results under HYLLA_REALAPP_SHOT_DIR for review.
# `real_app_settings_request` asks for a settings change through `hylla serve`, quits the app
# through its own exit, relaunches it and approves in the UI: the change applies exactly once.
# `real_app_private_webkit_call` reads the WebDriver build's binary for the private WebKit setter
# that keeps a parked test window's page visible; the Tauri tier reads the plain build for it, and
# a shipped build must lack it.
# `real_app_parked_frames` paints the parked main and Settings windows a new colour each round and
# checks the screenshot shows it, with AppKit's occlusion read beside each round.
# The binary embeds the front end, so the front end is built first. The WebDriver build shares
# the Tauri dir: features are part of cargo's unit hash, so neither build evicts the other's
# artifacts, and this step runs after `tauri-test` so its binary is the one at the path.
# A checkout that differs from the base's TIP only in what the map calls prose or front end runs
# real-app and e2e on the base's shared prebuilt binaries and compiles no Rust (DL-591 item 3):
# `shared` here, else `lane`. The map's xtask builds in the gate's own dir.
GATE_BACKEND="$(env CARGO_TARGET_DIR="$GATE_TARGET" python3 -B .claude/tools/lanes.py gate-backend --checkout . --base "$GATE_BACKEND_COMMIT")" \
  || { echo "GATE_RESULT: FAIL (no backend decision)"; exit 1; }
GATE_REALAPP_FILTER='test(real_app_files) | binary(real_app_terminals) | binary(real_app_type_look) | binary(real_app_terminal_drop) | binary(real_app_terminal_paste) | binary(real_app_card_drop) | binary(real_app_card_drop_entropy) | binary(real_app_board_control) | binary(real_app_board_specs) & not test(=real_app_board_column_readiness_passes_against_the_real_desktop) & not test(=real_app_links_pass_against_the_real_desktop) & not test(=real_app_links_show_more_passes_against_the_real_desktop) | binary(real_app_settings_request) | binary(real_app_update_keeps_shells) | binary(real_app_every_quit_asks) | binary(real_app_exit_failure_visual) | binary(real_app_private_webkit_call) | binary(real_app_parked_frames)'
if runs real-app; then
  export HYLLA_REALAPP_SHOT_DIR="${HYLLA_REALAPP_SHOT_DIR:-$GATE_ROOT/hylla-evidence-exit-failure/$GATE_NAME}"
  step real-app-evidence mkdir -p "$HYLLA_REALAPP_SHOT_DIR"
  step real-app-frontend env -C app pnpm build
  # `gate-flakes real-app` runs the filter once under nextest's `gate-flakes` profile, reads its
  # JUnit report, then re-runs only a timeout alone, twice, by its binary id and name. It is the
  # xtask the plan built in "$GATE_TARGET", so no xtask build lands in the Tauri dir.
  if [ "$GATE_BACKEND" = shared ]; then
    GATE_REALAPP_SKIP_REPORT="$GATE_FLAKES/real-app-skipped.txt"
    step real-app-skip-report mkdir -p "$GATE_FLAKES"
    step real-app-files env CARGO_TARGET_DIR="$GATE_TARGET" python3 -B .claude/tools/lanes.py gate-tier real-app --checkout . \
      --base "$GATE_BACKEND_COMMIT" --filter "$GATE_REALAPP_FILTER" --embedded-tests "$GATE_REALAPP_EMBEDDED" --skip-report "$GATE_REALAPP_SKIP_REPORT" \
      -- "$GATE_XTASK" gate-flakes real-app --run "$GATE_FLAKES" --keep-in "$GATE_ROOT"
    if [ ! -f "$GATE_REALAPP_SKIP_REPORT" ]; then
      GATE_FAILURES="$GATE_FAILURES\n  FAILED: missing shared real-app skip report"
    elif [ -s "$GATE_REALAPP_SKIP_REPORT" ]; then
      GATE_RAN=",$GATE_RAN,"
      GATE_RAN="${GATE_RAN/,real-app,/,real-app-shared-partial,}"
      GATE_RAN="${GATE_RAN#,}"
      GATE_RAN="${GATE_RAN%,}"
      while IFS= read -r skipped; do
        GATE_SKIPS="$GATE_SKIPS\n  $skipped"
        GATE_REALAPP_SKIP_NOTE="$GATE_REALAPP_SKIP_NOTE [$skipped]"
      done < "$GATE_REALAPP_SKIP_REPORT"
    fi
  else
    step real-app-files env CARGO_TARGET_DIR="$GATE_TAURI" \
      HYLLA_REALAPP_BIN="$GATE_TAURI/debug/hylla-app" "$GATE_XTASK" gate-flakes real-app \
      --run "$GATE_FLAKES" --keep-in "$GATE_ROOT" --filter "$GATE_REALAPP_FILTER" \
      --junit app/src-tauri/target/nextest/gate-flakes/junit.xml -- cargo nextest run \
      --manifest-path app/src-tauri/Cargo.toml --features wdio,tauri/custom-protocol \
      --run-ignored only --no-fail-fast
    step real-app-policy env CARGO_TARGET_DIR="$GATE_TARGET" \
      HYLLA_POLICY_APP_BIN="$GATE_TAURI/debug/hylla-app" cargo nextest run --locked \
      -p hylla-cli --test policy_mint_board --run-ignored only \
      -E 'test(=the_app_host_serves_the_board_gate_and_channel)' --no-fail-fast
  fi
fi
# `test:e2e` type-checks only the e2e project; the src project is `frontend-static`'s, above. Its
# devserver sits on hylla-fe-api, so a change reaching that crate runs it (DL-440 item 4).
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
  # then re-runs only a timeout. On a shared backend it runs inside `gate-tier`, which holds the
  # prebuilt binaries, as the xtask the plan built in "$GATE_TARGET".
  if [ "$GATE_BACKEND" = shared ]; then
    step e2e env CARGO_TARGET_DIR="$GATE_TARGET" python3 -B .claude/tools/lanes.py gate-tier e2e --checkout . --base "$GATE_BACKEND_COMMIT" \
      -- "$GATE_TARGET/debug/xtask" gate-flakes e2e --run "$GATE_FLAKES" --keep-in "$GATE_ROOT"
  else
    step e2e env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-flakes e2e --run "$GATE_FLAKES" --keep-in "$GATE_ROOT"
  fi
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
# A PASS records the tiers it ran against the clean tree it started on (DL-676 item 4), and that
# record is what `land.py pr` asks for before it opens a pull request. A tree that moved during the
# run fails the gate: its tests read bytes no tree id names. A run that started with changes records
# nothing and says so. The record and the verdict both name every load flake re-run (DL-600).
GATE_FLAKE_NOTE="$(env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-flakes note --run "$GATE_FLAKES")" \
  || GATE_FAILURES="$GATE_FAILURES\n  FAILED: the load-flake ledger in $GATE_FLAKES"
[ -z "$GATE_FAILURES" ] && step stamp env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask gate-plan --record --tree "$GATE_TREE" --gate "$GATE_NAME" --tiers "$GATE_RAN" --scope "$GATE_STAMP_SCOPE" --head "$GATE_HEAD" --flakes "$GATE_FLAKES"
GATE_DONE=1
if [ -n "$GATE_FAILURES" ]; then
  printf 'GATE_RESULT: FAIL%b\n' "$GATE_FAILURES"; false
else
  echo "GATE_RESULT: PASS$GATE_FLAKE_NOTE$GATE_REALAPP_SKIP_NOTE"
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
dependencies runs that crate's clippy and suite, and one reaching hylla-fe-api runs `e2e`.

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
SKIP, naming the absent scope and what is served (`skipUnlessDogfoodCorpus`,
`app/tests/e2e/corpus-scope.ts`), unless the devserver is run with `--db` on the DL-104 fixture
(`docs/fixtures/FE3B_E4C0_FIXTURE.json`) and reused. **Those two specs guard nothing in a default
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
stall reads as a Vite timeout. §9's "never a binding-less standalone Vite" is the hazard this
ordering exists to prevent.
**The HOW lives in `app/tests/e2e/README.md`** — the declaration leaves, the `--seed-fixture` line,
and why startup REFUSES without `models.embed_content`. Hylla ships no default embedding route (first
rule), so the devserver cannot start undeclared and no compiled fallback may be added to make it.

**⚠ HOSTED CI AND THIS GATE OVERLAP BUT NEITHER CONTAINS THE OTHER, SO A GREEN CI CONFIRMS ONLY WHAT IT RUNS.** Re-derived
from `.github/workflows/{ci,coverage,security,dependency-guard,upstream-advisories,scheduled-failure}.yml` and `xtask/src/ci_job.rs`. **Every hosted job but `dependency-guard` and `scheduled-failure` keeps only
runner setup plus ONE call to `cargo xtask ci-job <job>`**; the checks live in that entry point, and
`ci-job lint` fails on drift between the YAML and the entry points (`xtask/src/workflow_drift.rs`).
`ci.yml` runs on pull requests and on dispatch, never on a push. Its `changes` job asks the gate
map (`cargo xtask gate-plan --github-output`), and `lint`, `test`, `frontend-static`,
`frontend-unit`, `e2e` (Linux) and `tauri-suites` (macOS) each run unless the map said `false`. A
selector that fails runs them all. The `test` job runs only the map's packages
(`XTASK_CI_TEST_PACKAGES`), the whole workspace when everything is selected. Hosted, it runs as
`TEST_SHARDS` shards (`XTASK_CI_TEST_SHARD`): each builds the whole workspace and runs its
`--partition hash:<i>/<n>` of the tests, so each test runs on exactly one shard, and shard 1 also
runs the foundation ratchet. Unset, `ci-job test` runs everything unsharded. `e2e` runs the
Playwright project `webkit-1280x800` against the real devserver, seeded as the local tier seeds
it (DL-716 item 3). `e2e-full.yml` runs the whole matrix of every config, split across shard jobs
(`XTASK_CI_E2E_SHARD`): every other night (DL-741), on dispatch, and called by `release.yml`, whose every other job
needs it, so nothing publishes past a red matrix.
`ci-result` needs every job and fails on any failure or cancellation, a failed `changes` included:
it is the one required check a skipped job cannot block (DL-676 item 6). `cache-warm.yml` is all a
merge into `main` runs: one build of the test job's artifacts and of xtask, no test, so a pull
request restores a warm main-scoped cache (DL-676 item 7); `cargo xtask ci-job lint` holds its
cache key equal to that of every job restoring it (ci.yml's test, changes and e2e, and e2e-full). rust-cache's key hashes the lockfiles, manifests,
toolchain and CARGO*/RUST* env, never a workflow file, so every rust-cache step under the warm's
shared key carries `prefix-key: v0-rust-${{ hashFiles('.github/workflows/cache-warm.yml') }}`: a
change to the warm workflow then starts a new key on both sides (DL-716). `ci-job lint` refuses a
step under that shared key, in any workflow, without exactly that prefix. rust-cache also hashes the
rustc of every toolchain in the rustup home, so each of those jobs installs the pin into its own
home, `RUSTUP_HOME: /home/runner/.rustup-pinned` at job level, and the image's own `stable` never
moves the key; `ci-job lint` refuses a job without it or a step that moves it. The warm builds the
foundation ratchet's `-p hylla-foundation --all-features` as well, whose features differ from the
workspace build's. The steps of `ci-job cache-warm` in `xtask/src/ci_job.rs` are not in the key. `security.yml` has its own `changes` job on the
same map: `deps-security` runs on a pull request only when a path can change what it reads
(`PATH_JOBS` in `xtask/src/gate_map.rs`: any `Cargo.toml`, `Cargo.lock`, `package.json`,
`pnpm-lock.yaml` or `pnpm-workspace.yaml`, `osv-scanner.toml`, `deny.toml`, `.github/`, or a path
the map cannot place), and daily whatever changed. It stays a required check: a job its `if:`
skips reports success (GitHub docs, "Troubleshooting required status checks"). No workflow a pull
request or the merge queue runs (`pull_request`, `pull_request_target`, `merge_group`) carries a
workflow-level `paths:` or `paths-ignore:` filter, which would leave a required check pending;
`ci-job lint` refuses one there. `cache-warm.yml` runs on every merge into `main`, weekly and on
dispatch, with no path filter either: its first step looks up the cache key, and it builds only on
a miss, so a merge that leaves the key's inputs alone builds nothing (DL-716 item 1); `ci-job lint`
holds the lookup to the saving step's key and every later step to the miss. `coverage.yml` runs
`coverage` weekly and on dispatch, blocking where it runs. `upstream-advisories.yml` runs
`upstream-advisories` weekly and on dispatch: the repositories in `.github/upstream-advisories.toml`
against our lockfiles, for advisories no database holds.
- **A failed scheduled run reaches the maintainer through `scheduled-failure.yml`**: it opens or
  comments on a `scheduled-failure` issue assigned to him. It runs no repository code, so it owes no
  entry point, and its token may write issues and nothing else (`WRITE_WORKFLOWS` in
  `xtask/src/action_pins.rs`). `ci-job lint` refuses a workflow with a `schedule:` that its watch
  list does not name. The session-side twin is `python3 -B .claude/tools/scheduled_runs.py`.
- `.github/dependabot.yml` is a weekly staleness signal, never a merge path; why is in its header.
  `python3 -B .claude/tools/freshness.py` reports every exact pin against the newest stable release
  older than 72 hours.
**What each job runs is `steps()` in `xtask/src/ci_job.rs` — read it there, never from a list here.**
What the code cannot say for itself:
- `lint` runs cargo-shear and cargo-deny bans over all three Cargo graphs: an unused or a
  duplicated dependency fails it (DL-401 item 2). `cargo xtask ci` runs the same pair as
  `unused-deps` and `duplicate-deps`. cargo-shear is pinned `=1.14.0` (DL-418) and installed with
  `cargo install --locked`.
- **A recorded WHY for a cargo-shear finding is cargo-shear's own metadata, never a comment:**
  the name in `[package.metadata.cargo-shear] ignored` (a file pattern in `ignored-paths`), and its
  reason in the same table's `reasons`, keyed by that name. A missing reason fails the gate.
- `tauri-suites`: a PR runs it when the map reaches either Tauri crate.
- `frontend-static`: its binaries run from `app/node_modules/.bin`, **never through a `pnpm` script,
  because the script indirection has masked an exit status and this job's whole value is that a
  non-zero status reaches the workflow conclusion.** The `src` project is there because nothing else
  reaches it: `test:e2e` checks only the e2e project, so a `src` module no spec imports is
  type-checked by no other step (DL-335).
- `frontend-unit`: each vitest project runs independently, so a red project cannot hide the other's
  verdict. Hosted, it runs as `FRONTEND_UNIT_SHARDS` shards (`XTASK_CI_FRONTEND_UNIT_SHARD`): each
  runs its slice of app's spec files, and shard 1 also runs mobile's vitest and the lanes suites.
  Unset, `ci-job frontend-unit` runs everything unsharded.
- `deps-security`: each scanner runs independently. No step of the §2.1 recipe runs it, so an open
  advisory is caught by hosted CI: on a pull request that changes what it reads, and daily. The
  answer is the dependency bump, never demoting the tier. A merge into `main` does not re-run it;
  the daily run does.
- `e2e-full`: `tsc -p tsconfig.e2e.json`, then `playwright test -c playwright.config.ts` and `-c
  playwright.quiet.config.ts` and `-c playwright.stale.config.ts`, each run regardless of the
  others' results, from `app/node_modules/.bin`
  as `pnpm test:e2e` would run them. Nothing narrows the matrix: every Chromium and WebKit
  project, the settled-summary ledger spec included. `ci-job lint` holds it to `pnpm test:e2e`.
- `e2e` (the pull request's): the same type-check, then only `playwright test -c
  playwright.config.ts --project=webkit-1280x800` (`E2E_PR_PROJECT`). An exact name, never a
  wildcard: Playwright refuses an exact name no project carries, while a wildcard runs whatever
  names match it, so a rename changes what runs with no error. `ci-job lint` holds the name to a
  WebKit project of
  `app/playwright.config.ts`.
- `e2e-full` is split into `E2E_FULL_SHARDS` hosted jobs, because the whole matrix on one 2-core
  runner does not fit in the 90-minute job limit. Each shard runs its part of every config
  (`--shard=<i>/<n>`, from `XTASK_CI_E2E_SHARD`); together they run every test. `e2e` is one
  shard (`E2E_SHARDS`): a total of one passes no `--shard`, so Playwright's "No tests found" stays
  armed. `ci-result` needs `e2e`. `ci-job lint` holds each matrix and each shard's total to its
  constant.
- Without the variable, `ci-job e2e` runs the pull request's one project and `ci-job e2e-full`
  the whole matrix, unsharded; `GATE_HEAVY=e2e` runs what `pnpm test:e2e` runs, the whole matrix,
  through `gate-flakes e2e`.
- `dependency-guard` (`dependency-guard.yml`, pull requests only): the one job that does NOT call
  its entry point, because it must never run code from the branch it judges. Its inline script is
  held to `xtask/src/dependency_guard.rs` by `ci-job lint` and by tests that run the script.
  Locally it runs by name only and always passes: a local run stands as the maintainer.
**The same entry points run locally:** `cargo xtask ci-job <job>` · `all` (every per-push job) ·
`changed [--base <rev>]` (only the jobs the gate map selects) · `list`. The verdict is the
`CI_JOB_RESULT` token; missing prerequisites refuse before anything runs, and a macOS job on another
host is a NAMED SKIP.
**THE CONTAINER RUN IN THE PRE-PUSH HOOK IS RETIRED (DL-440 item 3).** So `land.py pr` pushes the
batch branch with `--no-verify` after `GATE_RESULT: PASS` (DL-436 item 2); main is reached only by
merging that pull request. Whether the hook is still
in the tree is state: read `.githooks/` and `xtask/src/`.
Process records live on the board, not in the tree, so CI has no records tier; do not add one.
**HOSTED CI DOES NOT RUN doctests, `owned-pins`, `xtask size`, the real-app files tier
(`real_app_files`) or the `.claude/tools` suites (`cargo xtask tool-suites`), and coverage runs
only nightly.** A `compile_fail` seam lock, the size report and every contract the real desktop
app holds remain invisible to it. **Never treat a green CI as evidence for any of them — the local `GATE_RESULT: PASS`
is the only thing that covers them.**
**HOSTED CI REQUIRES PDFIUM WHERE THE WORKSPACE SUITE RUNS.** `ci.yml`'s `test` job and
`coverage.yml` use `.github/actions/pdfium`: the release the code names, its Linux asset for the
runner's architecture, pinned by URL and sha256 and checked before extraction. It exports
`PDFIUM_TEST_LIB_DIR` and `PDFIUM_TEST_REQUIRED`, so a real-pdfium test there runs or fails, never
skips. No other job sets them, so a real-pdfium test reached from any other job still skips green.
**NOTHING ON THE PUSH PATH RUNS `doc-counts` OR `doc-foundation`.** Only `cargo xtask ci` runs them;
the §2.1 recipe and hosted CI do not. They guard `HYLLA.md`, `SPEC.md`, the plan and
`docs/constitution/crates.md` — after changing one, run `cargo xtask doc-counts` and
`cargo xtask doc-foundation` by name.
**AND THE LINT TIER IS WEAKER THAN ITS NAME IN TWO SEPARATE WAYS, BOTH MEASURED.**
**(1) `biome` EXITS 0 ON WARNINGS.** `app/tests/e2e/kanban.spec.ts` already emits a warn-level
`style/noNonNullAssertion` at HEAD, so the job is green today and catches **error-level rules ONLY**.
`--error-on-warnings` is deliberately NOT set: it would go red immediately and diverge from
`app/package.json`'s `lint` script, which the CI step matches byte for byte. **A rule the ban depends
on is therefore promoted to `error` BY NAME** — `suspicious/noExplicitAny` and `suspicious/noTsIgnore`
both are (DL-335); a rule left at `warn` enforces nothing.
**(2) `vcs.useIgnoreFile` STILL SUBTRACTS GITIGNORED FILES FROM "`.`".** `app/biome.json`'s
`files.includes` carries NO directory exclusion — `src/components/ui/**` and
`src/components/ai-elements/**` are linted like everything else, because an error-level rule aimed
away from the only file that violates it checks ZERO files and reports green (DL-335). Vendored
shadcn and ai-elements files are therefore in scope; a violation in one is fixed by a typed wrapper
in `modules/` or a reasoned `@ts-expect-error`, never by a hand-edit a regeneration discards.
**THE §2.1 RECIPE RUNS `frontend-static` AND THE VITEST PROJECTS ITSELF**, `frontend-static` by
`cargo xtask ci-job frontend-static` and each vitest project by its own binary under
`cargo xtask gate-flakes`, so tsc, biome, the licence lists and vitest reach `GATE_RESULT`. Its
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
affected non-Rust gates; orchestrator commits (the commit's hook rebuilds the graph;
`lanegraph.py wait <checkout>` confirms it is at HEAD, process.md §7);
brings the board up to date; then pushes (standing-authorized, §6; `--no-verify` until MVP, DL-436)
and pins CI to the exact SHA. The
ORCHESTRATOR may `git add -N` untracked files before diff review — **subagents never stage** (§6).

Sandbox note: loopback-bind tests fail under sandbox solely because local port binding is denied —
rerun that partition outside the sandbox for the authoritative result.
