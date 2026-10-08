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
                    #   .github/workflows/coverage.yml IS blocking where it runs.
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
- **CI and locally: `3.14.8`.** CI installs it with `actions/setup-python`; the WHY is in
  `.github/workflows/ci.yml`'s header. Locally, `python3 --version` must print `Python 3.14.8`.
- **Enforced:** `PYTHON` in `xtask/src/ci_job.rs` is the one pin. `cargo xtask ci-job lint`,
  `cargo xtask tool-suites` and `cargo xtask doctor` refuse another interpreter, and a test fails
  when ci.yml installs a different version.
- **Where the suites run (DL-533 item 5):** the hook suites (`.claude/hooks`, `.githooks`) run in
  `ci-job lint`, so hosted CI runs them. The `.claude/tools` suites run in the local gate only:
  `cargo xtask tool-suites`, part of `cargo xtask ci` and of the recipe below.
- Moving the pin follows §2's rule: the newest stable older than 72h, in CI and here together.

## 2.1 Pre-push gate recipe

**A GATE TESTS ONLY WHAT CHANGED (DL-440).**

- Every gate, for a lane and for a push, runs only the tiers the changed files can affect.
- A declared map from paths to tiers decides. A path the map does not know runs everything, so an
  unknown change is never under-tested.
- A tier is skipped only by that map. The gate names every tier it skipped, and why.
- A tier that reaches changed code through another layer still runs: a storage change runs the
  browser tier, because that tier's server sits on storage.
- A docs-only change runs no test tier. A front-end-only change runs no cargo tests (DL-431 item 3).

**THE MAP IS NOT BUILT. Until it is, the recipe below is the full run for any change that is not
docs-only: it runs every tier.** A docs-only change runs no test tier and may be pushed by itself
(DL-440).
`cargo xtask ci-job changed` is not that map; its filters are in `xtask/src/ci_job.rs`.

**PUSH, until MVP (DL-436 item 2).** After `GATE_RESULT: PASS`, push with `git push --no-verify` and
pin CI to that exact SHA. The container run in the pre-push hook is retired (DL-440 item 3). Hosted
CI is the second check, and it is watched.

Run the recipe on a quiet tree: no agent building and no other Cargo process.

**`GATE_TARGET` must be exported ONCE and carried by EVERY Cargo-invoking step, including `xtask`** —
`target_dir` in `xtask/src/size.rs` falls back to `<workspace>/target` when `CARGO_TARGET_DIR` is unset, so an
unexported step silently measures the HK8-saturated default. Prefix `PATH` so rustc/llvm-cov/
llvm-profdata come from ONE matched rustup toolchain (§11). **`GATE_TARGET` is ONE STANDING PATH,
REUSED — never `mktemp -d` (DL-167, §11).** Reclaim the coverage dir explicitly with
`cargo llvm-cov clean --workspace`; cargo-llvm-cov cleans only pre-run and never reclaims after itself.

**⚠ THE GATE MUST FAIL LOUD. `GATE_RESULT: PASS` with exit 0 is the ONLY pass.** Never end a step
`|| echo`, and never pipe the gate to `tail` — both swallow the failure and report a false green.

**`cargo xtask` HAS NO `--help` FLAG** — `main()` in `xtask/src/main.rs` is a hand-rolled
`std::env::args().nth(1)` match with no clap. An unknown word prints the usage string and exits 2.
The task list is that usage string; what each task does is the header comment of the same file.

```bash
set -o pipefail
export PATH="$HOME/.cargo/bin:$PATH"
# The declared, initialised scratch root (DL-350 item 1); refuses loudly when undeclared.
GATE_ROOT="$(python3 -B .claude/tools/reap.py root)" || exit 1
export GATE_TARGET="$GATE_ROOT/hylla-gate"   # STANDING + REUSED. Never mktemp -d — DL-167.
# CARGO_INCREMENTAL=0: a gate dir runs full-workspace suites where almost nothing is reused, so
# incremental is pure cache cost here. Worth ~22 GB; see §11.
export CARGO_INCREMENTAL=0
# TEST_DEBUG only. CARGO_PROFILE_DEV_DEBUG is a NO-OP here — the manifest's
# [profile.dev.package."*"] override outranks the env var (§11). COST: a failing gate gives a
# symbol-only backtrace; re-run without this var, or in the workspace target/, to debug.
export CARGO_PROFILE_TEST_DEBUG=0
mkdir -p "$GATE_TARGET"; echo "GATE_TARGET=$GATE_TARGET CARGO_INCREMENTAL=$CARGO_INCREMENTAL CARGO_PROFILE_TEST_DEBUG=$CARGO_PROFILE_TEST_DEBUG"
GATE_FAILURES=""
step() { echo "=== $1 ==="; shift; "$@" || GATE_FAILURES="$GATE_FAILURES\n  FAILED: $*"; }

# FIRST, because it is seconds and it decides whether the rest is worth spending. NETWORK-BOUND
# (`git ls-remote`), which is why it is a PRE-PUSH step and NOT in `cargo xtask ci` — offline there
# would turn an infrastructure condition into a merge block. It FAILS CLOSED: an unreachable remote,
# an unparseable tag, a `rev`/branch pin, or an empty owned set are all UNKNOWN, and unknown is not
# a pass.
step owned-pins env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask owned-pins
step env-guard env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask env-guard
step test-doubles-guard env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask test-doubles-guard
step fmt       cargo fmt --all -- --check
step clippy    env CARGO_TARGET_DIR="$GATE_TARGET" cargo clippy --all-targets --all-features --workspace -- -D warnings
step discovery env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run --workspace --all-features --no-run

for N in 1 2 3 4 5 6; do
  step "partition $N/6" env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run \
    --workspace --all-features --partition "count:$N/6" --test-threads=8 --no-fail-fast
done

# NEXTEST DOES NOT RUN DOCTESTS, so a `compile_fail` seal proving an API cannot be
# misused from outside the crate never executes in the partitions above. Doctests
# compile as EXTERNAL crates, which is exactly why they are the right instrument
# for a seam lock and exactly why they are invisible here without this step.
step doctests env CARGO_TARGET_DIR="$GATE_TARGET" cargo test --doc --workspace
step coverage env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask coverage
step size     env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask size
# The partitions above skip crates/hylla-foundation (nextest default-filter): it is red BY DESIGN
# until the founding behaviours exist (DL-348 item 10). This step is its gate — a listed test that
# passes, or an unlisted one that fails, is red. Needs the declared language servers on PATH.
step foundation env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask foundation

# THE TWO FRONTEND JOBS, through the SAME entry points hosted CI calls, so this gate cannot pass
# what hosted CI refuses. `frontend-static`: tsc over src and e2e, biome lint and
# format, and `licence lists current`. `frontend-unit`: vitest in app/ and in mobile/.
# OUTSIDE GATE_BLIND_SURFACES: a lockfile bump with no Rust change can turn either red.
# Both need `pnpm install --frozen-lockfile` in app/ AND mobile/; without it they refuse, exit 1.
# Hosted CI's lint job, through its own entry point: it is the only tier that runs cargo-deny's
# duplicate-version bans, so a lockfile that quietly gains a second generation of a crate fails here
# and not first on GitHub.
step lint-job        env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask ci-job lint
# The .claude/tools suites: hosted CI does not run them (DL-533 item 5), so this is their only gate.
step tool-suites     env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask tool-suites
step frontend-static env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask ci-job frontend-static
step frontend-unit   env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask ci-job frontend-unit

# THE BLIND SURFACES THIS RECIPE REACHES (app/src-tauri and Playwright) — inside the run, so a
# failure reaches the verdict. GATE_BLIND_SURFACES=0 skips them and names the skip. It is a hand
# switch, NOT the DL-440 map: a storage change still owes the browser tier (DL-440 item 4).
if [ "${GATE_BLIND_SURFACES:-1}" = 1 ]; then
  # `check` COMPILES test targets and never RUNS them: a green check over a red
  # suite is measured, so the run is what counts here.
  step tauri-check env CARGO_TARGET_DIR="$GATE_ROOT/hylla-gate-tauri" cargo check \
    --manifest-path app/src-tauri/Cargo.toml --all-targets
  step tauri-test  env CARGO_TARGET_DIR="$GATE_ROOT/hylla-gate-tauri" cargo nextest run \
    --manifest-path app/src-tauri/Cargo.toml --no-fail-fast
  # THE REAL-APP FILES TIER (DL-435 item 4): the front end's boundary fakes (`FakeDisk`,
  # `FakeAttachments`) checked call for call against the real desktop, and a real AppKit mouse
  # drag. `real_app_files` starts the app IN THE BACKGROUND on a throwaway home and data dir and
  # runs `app/tests/real-app/{explorer,attachments}.test.ts` on it; a skipped spec fails it.
  # `real_app_terminal_drop` drops files on a real terminal through AppKit, a staged screenshot
  # the drag removes among them, and reads what the shell was typed and the kept copy's bytes.
  # `real_app_card_drop` drops files on an open board card, one of them while a comment is
  # still sending, and reads the files waiting in the box and the saved copies.
  # The binary embeds the front end, so the front end is built first. The WebDriver build shares
  # the standing Tauri dir: features are part of cargo's unit hash, so neither build evicts the
  # other's artifacts, and this step runs after `tauri-test` so its binary is the one at the path.
  step real-app-frontend env -C app pnpm build
  step real-app-files env CARGO_TARGET_DIR="$GATE_ROOT/hylla-gate-tauri" \
    HYLLA_REALAPP_BIN="$GATE_ROOT/hylla-gate-tauri/debug/hylla-app" cargo nextest run \
    --manifest-path app/src-tauri/Cargo.toml --features wdio,tauri/custom-protocol \
    --run-ignored only -E 'test(real_app_files) | binary(real_app_terminal_drop) | binary(real_app_card_drop)' --no-fail-fast
  # `test:e2e` type-checks only the e2e project; the src project is `frontend-static`'s, above.
  step e2e   env -C app pnpm test:e2e
else
  echo "SKIPPED TIER: tauri + real-app files + e2e (GATE_BLIND_SURFACES=0)"
fi

# LAST, after every suite: a .profraw or a nested .hylla/ dir in the tree is a run that wrote
# where it should not. Both are gitignored, so git status never shows them.
step tree-leaks env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask tree-leaks

if [ -n "$GATE_FAILURES" ]; then
  printf 'GATE_RESULT: FAIL%b\n' "$GATE_FAILURES"; false
else
  echo "GATE_RESULT: PASS"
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
green.**

**THE WORKSPACE GATE IS BLIND TO THREE FURTHER SURFACES.**
`app/src-tauri` and `mobile/src-tauri` are EXCLUDED from the workspace (`exclude` in the root
`Cargo.toml`), and Playwright is not a Cargo target at all. A `LiveFeApi::new` arity change breaks
`app/src-tauri`; a devserver that refuses to start without a declaration breaks Playwright — and
`--workspace --all-features` reports neither.
**Any change to a `pub` fe-api signature, or to devserver startup, MUST run both `GATE_BLIND_SURFACES`
steps before it is called green.**
**GAP IN THE RECIPE: it checks and tests `app/src-tauri` only.** It runs nothing for
`mobile/src-tauri`, and no clippy on either Tauri crate. `cargo xtask ci-job tauri-suites` runs
both, and so does hosted CI.

**`step e2e` SUPPLIES ITS OWN BACKEND — NOT ITS OWN CORPUS.** `test:e2e` type-checks the e2e project
and then runs `playwright test`, and
`playwright.config.ts`'s `webServer` starts THREE processes — an embeddings fixture, the Rust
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
from `.github/workflows/{ci,coverage,security,dependency-guard}.yml` and `xtask/src/ci_job.rs`. **Every hosted job but `dependency-guard` keeps only
runner setup plus ONE call to `cargo xtask ci-job <job>`**; the checks live in that entry point, and
`ci-job lint` fails on drift between the YAML and the entry points (`xtask/src/workflow_drift.rs`).
`ci.yml` runs `changes` (the PR path-filter selector, `ci-job select`; filters live in `ci_job.rs`
only), `lint`, `test`, `frontend-static` and `frontend-unit` (Linux) and `tauri-suites` (macOS).
`security.yml` runs `deps-security` on every PR, on push to `main`, and daily. `coverage.yml` runs
`coverage` nightly and on dispatch, blocking where it runs.
**What each job runs is `steps()` in `xtask/src/ci_job.rs` — read it there, never from a list here.**
What the code cannot say for itself:
- `lint` runs cargo-shear and cargo-deny bans over all three Cargo graphs: an unused or a
  duplicated dependency fails it (DL-401 item 2). `cargo xtask ci` runs the same pair as
  `unused-deps` and `duplicate-deps`. cargo-shear is pinned `=1.14.0` (DL-418) and installed with
  `cargo install --locked`.
- **A recorded WHY for a cargo-shear finding is cargo-shear's own metadata, never a comment:**
  the name in `[package.metadata.cargo-shear] ignored` (a file pattern in `ignored-paths`), and its
  reason in the same table's `reasons`, keyed by that name. A missing reason fails the gate.
- `tauri-suites`: a PR skips it only when EVERY changed path is on `TAURI_UNAFFECTED`; a push to
  `main` always runs it.
- `frontend-static`: its binaries run from `app/node_modules/.bin`, **never through a `pnpm` script,
  because the script indirection has masked an exit status and this job's whole value is that a
  non-zero status reaches the workflow conclusion.** The `src` project is there because nothing else
  reaches it: `test:e2e` checks only the e2e project, so a `src` module no spec imports is
  type-checked by no other step (DL-335).
- `frontend-unit`: each vitest project runs independently, so a red project cannot hide the other's
  verdict.
- `deps-security`: each scanner runs independently. No step of the §2.1 recipe runs it, so an open
  advisory is caught by hosted CI: on a pull request, and AFTER a push to `main`. The answer is the
  dependency bump, never demoting the tier.
- `dependency-guard` (`dependency-guard.yml`, pull requests only): the one job that does NOT call
  its entry point, because it must never run code from the branch it judges. Its inline script is
  held to `xtask/src/dependency_guard.rs` by `ci-job lint` and by tests that run the script.
  Locally it runs by name only and always passes: a local run stands as the maintainer.
**The same entry points run locally:** `cargo xtask ci-job <job>` · `all` (every per-push job) ·
`changed [--base <rev>]` (only the jobs whose path filters match) · `list`. The verdict is the
`CI_JOB_RESULT` token; missing prerequisites refuse before anything runs, and a macOS job on another
host is a NAMED SKIP.
**THE CONTAINER RUN IN THE PRE-PUSH HOOK IS RETIRED (DL-440 item 3).** Until MVP a push goes out with
`git push --no-verify` after `GATE_RESULT: PASS` (DL-436 item 2). Whether the hook is still
in the tree is state: read `.githooks/` and `xtask/src/`.
Process records live on the board, not in the tree, so CI has no records tier; do not add one.
**HOSTED CI DOES NOT RUN doctests, `owned-pins`, `xtask size`, `pnpm test:e2e`, the real-app
files tier (`real_app_files`) or the `.claude/tools` suites (`cargo xtask tool-suites`), and
coverage runs only nightly.** A `compile_fail` seam lock, the size report and every RUNTIME FE contract remain
invisible to it. **Never treat a green CI as evidence for any of them — the local `GATE_RESULT: PASS`
is the only thing that covers them.**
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
**THE §2.1 RECIPE RUNS `frontend-static` AND `frontend-unit` ITSELF**, by `cargo xtask ci-job <job>`,
so tsc, biome, the licence lists and vitest reach `GATE_RESULT`. Its
other FE step is `step e2e env -C app pnpm test:e2e`, which is
`tsc --noEmit -p tsconfig.e2e.json && playwright test`. **Do not read a green `frontend-static` as
"the frontend lints clean"** — see (1) and (2) above.

**NEVER READ THE GATE'S STATUS THROUGH A PIPELINE OR A TRAILING `echo`. Redirect to a log and read
the `GATE_RESULT` token out of it** — the token is the verdict. **A wrapper ending
`; echo "gate exit=$?"` reports exit 0 over a FAILING gate**, because the shell's status is the
echo's. Push is standing-authorized behind a passing gate, so that reads as permission to push
over red. Put NOTHING after the script in the command list. Note `set -o pipefail` above protects
a pipeline INSIDE this script; it does NOT protect `bash gate.sh | tail`, because the pipefail
setting belongs to the shell that owns the pipeline, and there the outer shell owns it.

**A reported SKIP is not a false pass — but it is not a pass either; name every skipped tier.** Then:
affected non-Rust gates; orchestrator commits and runs `graphify update .` after every commit;
brings the board up to date; then pushes (standing-authorized, §6; `--no-verify` until MVP, DL-436)
and pins CI to the exact SHA. The
ORCHESTRATOR may `git add -N` untracked files before diff review — **subagents never stage** (§6).

Sandbox note: loopback-bind tests fail under sandbox solely because local port binding is denied —
rerun that partition outside the sandbox for the authoritative result.
