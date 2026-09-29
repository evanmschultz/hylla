# "Only what changed": how affected-set testing can work in Hylla

Scope: selection logic only (how the tree decides what to run). Read-only research at main `0feb81e4f`
plus the `work/lsptests` lane diff. Nothing was built or run.

## TLDR

1. **Why a UI fix needs every language server today:** 5 of the 6 per-push jobs are `Filter::Always`,
   and tool probes are checked per job before anything runs. So a `.tsx` change still selects `test`,
   and `test` requires every language server. The lsptests lane adds clangd, csharp-ls and .NET 10 to
   that job-wide list.
2. **Two levels of selection are needed.** Job level ("does any Rust / FE / lockfile path change?")
   and package level inside `test`: nextest `-E 'rdeps(=pkg)'` over the changed packages, plus the
   packages that read a changed file.
3. **The crate graph alone under-selects.** Measured examples: tests read files in other crates,
   the frontend unit tests read Rust source, and one crate reads `Cargo.lock`. The existing
   out-of-tree read scanner (today `cfg(test)`-only) is the right tool to close that gap. Any path
   no rule can classify must widen the run to FULL.
4. **Build everything, run the affected set.** Build `--workspace` so features unify exactly as
   they do today, and narrow only which tests run. Missing tools only matter at run time.
5. **The foundation ratchet breaks under filtering.** A listed test that did not run counts as
   "stale" (`foundation.rs:272`), so the ratchet must be told what was filtered out.
6. **Hosted CI stays the backstop:** PRs run affected-only, pushes to main and nightly run FULL, and
   hosted runners always use the strict profile. The risk is under-selection = silent green. The
   safeguards are listed below.

---

## 1. What exists today — MEASURED (file:line)

| Fact | Where |
| --- | --- |
| Path filters live only in xtask; the hook and the hosted `changes` job read one list | `xtask/src/ci_job.rs:7-9` |
| `Filter` has two shapes: `Always`, `SkipOnlyIf(&[Unaffected])` (a DENYLIST of paths that cannot matter) | `ci_job.rs:60-67` |
| Why a denylist: an allowlist missed files read at run time (an example config under `docs/` read by six Tauri tests) | `ci_job.rs:62-65` |
| `lint`, `frontend-static`, `frontend-unit`, `deps-security`, `test` are all `Filter::Always` | `ci_job.rs:185, 215, 244, 270, 287` |
| Only `tauri-suites` is filtered (`TAURI_UNAFFECTED`: docs `.md`, `docs/evidence/`, `.claude/`, `graphify-out/`, 4 root prose files, `coverage.yml`) | `ci_job.rs:154-170, 320` |
| `test` job tools: nextest, rust-analyzer, gopls, TypeScript 7, basedpyright/pyright | `ci_job.rs:288-313` |
| lsptests lane adds clangd, csharp-ls, dotnet 10.x to that SAME job-wide list | `git diff main...work/lsptests -- xtask/src/ci_job.rs` (+24 lines after `:310`) |
| Tool probes run for every selected job BEFORE anything runs; one missing tool = `CI_JOB_RESULT: FAIL (prerequisites)`, nothing run | `ci_job.rs:751-780` |
| `test` runs `nextest --workspace` (foundation excluded), then the foundation ratchet, then tree-leaks | `ci_job.rs:589-619` |
| Foundation ratchet runs ALL of `-p hylla-foundation` with `--ignore-default-filter` | `xtask/src/foundation.rs:58-72` |
| Ratchet: a KNOWN_RED test "not reported by the run" = stale entry = FAIL | `foundation.rs:272` |
| `changed_files` = `git diff --name-only --no-renames <base>` (working tree vs base; untracked files never listed) | `ci_job.rs:1121-1130` |
| Local base = merge-base with `@{upstream}`, else `origin/main`; none → every job | `ci_job.rs:1134-1146, 1175-1196` |
| Pre-push base = merge-base with the remote sha, else `origin/main`; runs on a clean checkout of the pushed commit, using that checkout's own xtask | `xtask/src/prepush.rs:1-10, 92-107, 421-435` |
| Pre-push already has a "NOT COVERED locally, hosted CI still judges them" verdict | `prepush.rs:512-519` |
| Hosted `select`: any event other than `pull_request` selects every job; only `SkipOnlyIf` jobs get outputs (today only `tauri_suites`) | `ci_job.rs:1300-1347`; `ci.yml:92-121` |
| Hosted skip uses a job `if:`; skipped counts as success for required checks; a failed selector never skips | `ci.yml:240-248` |
| act runs the Linux jobs for `.github/**`, `*/linux/*`, or files with `target_os = "linux"` | `xtask/src/act.rs:1042-1056` |
| ci.yml triggers: `pull_request`, `push: main`, `workflow_dispatch`, with no `merge_group` | `ci.yml:50-55` |
| nextest `default-filter = 'not package(hylla-foundation)'` in both profiles | `.config/nextest.toml:22-23, 48-49` |
| Workspace = `crates/*` + `xtask`; Tauri crates EXCLUDED | `Cargo.toml:3-5` |
| `path_dep_closure` (Tauri crates → workspace dirs) exists but is `#[cfg(test)]` | `ci_job.rs:942-1003` |
| `out_of_tree_reads` scanner (`include_*!`, `env!("CARGO_MANIFEST_DIR")` + literals, `../` literals) exists, `cfg(test)`, Tauri closure only | `ci_job.rs:1860-1919, 1935-1957` |
| A pre-push hook the clone already has is kept as `pre-push.local` and run FIRST (untracked, per clone) | `xtask/src/hooks.rs:1-7, 18, 32-37` |

### Cross-boundary reads the crate graph CANNOT see (MEASURED)

| Reader | Reads | Where |
| --- | --- | --- |
| `hylla-mcp` | `crates/hylla-bench/tests/fixtures/golden/openrouter.json` | `crates/hylla-mcp/src/query_settings.rs:330-331` |
| `hylla-mcp` | root `Cargo.lock` | `crates/hylla-mcp/src/lib.rs:2190` |
| `hylla-ingest` | `crates/hylla-deps/tests/fixtures/lockfiles` | `crates/hylla-ingest/src/pipeline.rs:3913-3915`, `src/surfaces/lockfile.rs:755-757` |
| `hylla-test-support` | `app/tests/e2e/fixtures/embedding-declaration.json` | `crates/hylla-test-support/src/fixtures.rs:241` |
| `hylla-cli` | `vendor/pdfium/lib` | `crates/hylla-cli/tests/serve_ingest_blob_root.rs:27` |
| `hylla-foundation` | `fixtures/foundation`, lane: `fixtures/lsp-edges/<lang>` | `tests/support/mod.rs` (`FIXTURE_DIR`, lane `LSP_EDGES_DIR`) |
| **app vitest** | `crates/hylla-workflow/src/event.rs` | `app/src/lib/hylla/client.test.ts:19` |
| **app vitest** | `crates/hylla-settings/seed/notices.json` | `app/src/modules/notices/notices.test.ts:173` |
| Tauri crates | `app/src/lib/remote/rpc-vectors.json`, `docs/examples/desktop-settings.toml` | positive controls, `ci_job.rs:1939-1946` |
| mobile shell | builds its frontend FROM `app/` (`cwd ../../app`, `frontendDist ../../app/dist-mobile`) | `mobile/src-tauri/tauri.conf.json:9,15,17` |

**Whole-tree readers** (paths built with `.parent()` / `.ancestors()` / `join("../..")`, which a
literal scanner cannot resolve to one file):
- `hylla-config/src/providers.rs:1548` (`ancestors().nth(2)`)
- `hylla-config/tests/effort_domain_is_one_domain.rs:43`
- `hylla-runtime/tests/declared_deny_set_reaches_the_spawn.rs:35`
- `hylla-workflow/src/engine.rs:3205` (crates dir)
- `hylla-test-support/tests/self_test.rs:3306` (crates dir)
- `xtask` throughout: `exact_pins.rs:3105`, `licences.rs:1445`, `doc_counts.rs:165`,
  `dep_hygiene.rs:342`, `act.rs:1661`, `prepush.rs:1085`, `foundation.rs:550` and others.

### Size of the win (MEASURED by text match on `crates/*/Cargo.toml`, not `cargo metadata`)
- `hylla-model` is a direct dependency of 23 of the 34 other crates.
- `hylla-settings` of 10, `hylla-ingest` of 8, foundation among them.
- A core-crate change is therefore close to a full run anyway. The savings come from leaf crates
  and FE-only changes, which is exactly the contributor case.

### Tests that name language servers (MEASURED by text match; which ones SPAWN a server is NOT proven)
`hylla-foundation`, `hylla-cli` (≈14 test files), `hylla-ingest`, `hylla-fe-api` (tests +
devserver), `hylla-enrich`, `hylla-bench`, `hylla-test-support`.

## 2. Tool semantics — from Context7 (cited)

- **nextest** (`/websites/nexte_st`; this repo pins **0.9.146**, `ci.yml:31`):
  - `rdeps(x)` matches tests in packages matching `x` AND their reverse dependencies. `=name` gives
    an exact match (`nextest_filtering` parse tests).
  - Several `-E` flags are OR'd together.
  - Since 0.9.77 a command-line filterset is INTERSECTED with the profile's `default-filter`;
    `--ignore-default-filter` lifts it.
  - `-E` narrows what RUNS. `-p/--workspace/--exclude` are the "build scope" arguments.
- **rdeps and dev-dependencies are NOT PROVEN.** nextest computes rdeps with guppy
  `DependsCache::depends_on` over the package graph. Whether dev-only edges count (for example a
  crate whose only link to `hylla-test-support` is a dev-dependency) was not settled from the docs.
  → A positive-control test is required before relying on it (§5).
- **cargo** (`/websites/doc_rust-lang_cargo`, resolver chapter + build-performance guide):
  - Features are unified only across the packages SELECTED for one invocation.
  - A `-p` subset can compile different dependency features than `--workspace`. That costs a
    separate artifact set and "can mask bugs".
  - `resolver.feature-unification = "workspace"` is nightly-only, so it is unusable here
    (toolchain `1.98.1` stable).
- **vitest** (`/vitest-dev/vitest`; repo pins **4.1.11**, `app/package.json:145`,
  `mobile/package.json:29`):
  - `--changed [since]` runs only specs transitively affected through the MODULE GRAPH.
  - `forceRerunTriggers` defaults to `package.json`, `vitest.config.*`, `vite.config.*` only;
    lockfiles, tsconfig and setup files are not included.
  - Plain `fs` reads are not in the module graph.
- **GitHub Actions** (`/websites/github_en_actions`):
  - A workflow skipped by `on.<event>.paths` leaves required checks PENDING and blocks the merge.
  - A job skipped by `if:` reports Success.
  - So filtering must stay job-level `if:` driven by a selector job, as `ci.yml` already does.
    Never use workflow-level `paths:`.
- **pnpm:** `app/pnpm-workspace.yaml` declares no `packages:` (MEASURED: no match), so app and
  mobile are two single-package projects. `pnpm --filter "...[<ref>]"` has no package graph to walk
  here. The useful unit is the directory (`app/`, `mobile/`).

## 3. Where naive "only what changed" UNDER-selects — each is a silent green

| Change | Naive selection | What it misses | Evidence |
| --- | --- | --- | --- |
| `Cargo.lock`, root `Cargo.toml`, `rust-toolchain.toml`, `.cargo/`, `.config/nextest.toml` | no package "owns" it | every crate's build and run | a lockfile moves every dependency; nextest.toml sets timeouts, threads and the foundation filter |
| a member `Cargo.toml` feature change | rdeps(that crate) | other crates whose unified features shift | cargo resolver doc |
| `xtask/**` | xtask tests only | xtask DEFINES the jobs and selection; pre-push runs the pushed xtask | `ci_job.rs:151-152` (it says xtask is deliberately never unaffected); `prepush.rs:6-7` |
| `.github/**`, `.githooks/**` | nothing | runner-only behaviour | `act.rs:1045-1047` |
| `deny.toml`, `osv-scanner.toml`, any lockfile | nothing | `deps-security` verdict | `ci_job.rs:33-47, 551-586` |
| `crates/hylla-bench/tests/fixtures/golden/*` | rdeps(hylla-bench) | `hylla-mcp` tests | `hylla-mcp/src/query_settings.rs:330` |
| `crates/hylla-deps/tests/fixtures/lockfiles/*` | rdeps(hylla-deps) | covered only if hylla-ingest depends on hylla-deps (not verified) | `pipeline.rs:3913` |
| `app/tests/e2e/fixtures/embedding-declaration.json` | FE jobs only | rdeps(hylla-test-support), which includes foundation | `fixtures.rs:241` |
| `crates/hylla-workflow/src/event.rs`, `crates/hylla-settings/seed/notices.json` | Rust only | **app vitest** | `client.test.ts:19`, `notices.test.ts:173` |
| any crate under the whole-tree readers | rdeps(changed) | those readers' tests | list in §1 |
| `fixtures/**` (root) | nothing | foundation, e2e seed | `support/mod.rs` `FIXTURE_DIR` |
| `vendor/**` | nothing | hylla-cli pdfium tests | `serve_ingest_blob_root.rs:27` |
| a file only `fs`-read by a vitest spec | `vitest --changed` skips it | that spec | vitest graph semantics (§2) |
| a new untracked file, when running `ci-job changed` by hand | not in `git diff` | a new `tests/*.rs` is auto-discovered and built | `ci_job.rs:1121-1130` (pre-push is immune: clean checkout) |
| a filtered foundation run | subset of foundation | ratchet reads skipped KNOWN_RED entries as stale → false RED (the opposite failure) | `foundation.rs:272` |
| two PRs, each green on its affected set | — | a semantic conflict between them surfaces only on main | inherent to affected-only PR CI |

## 4. Proposed selection design — INFERRED (nothing below is built or proven)

**Principle: classify every changed path. Anything unclassified widens to FULL (fail-closed:
undecidable must deny).** Keep the denylist philosophy of `ci_job.rs:62-65` at every level.

**Step 1 — path → class.** First match wins, in this order:
1. **Unaffected prose/state** (reuse and extend `TAURI_UNAFFECTED`-style lists) → contributes nothing.
2. **FULL wideners** → every job, full test set:
   - `Cargo.lock`, `Cargo.toml` (root and every member), `rust-toolchain.toml`, `.cargo/**`
   - `.config/**`, `xtask/**`, `.github/**`, `.githooks/**`
   - `deny.toml`, `osv-scanner.toml`, `vendor/**`
   - any path matching nothing below.
3. **Inside a package dir** (longest-prefix over `cargo metadata --no-deps` manifest dirs: the
   workspace plus the two Tauri manifests) → that package.
4. **Read out-of-tree by package R** (scanner, §1) → R.
5. `app/**` → FE jobs + `tauri-suites` (both shells; mobile builds from `app/`), plus whatever the
   scanner maps (for example `hylla-test-support`).
6. `mobile/**` (outside `src-tauri`) → `frontend-unit` (mobile) + `tauri-suites`.
7. Root `fixtures/<x>/**` → the packages the scanner finds reading it. If no reader is found, FULL.

**Step 2 — packages → tests.**
- **Selected packages** = rdeps(changed ∪ readers) ∪ {whole-tree readers} ∪ {xtask}.
  xtask is a whole-tree reader; its tests need no language server.
- **Build:** `cargo nextest run --workspace --all-features --no-run`, unchanged. Features unify as
  today. The reused pre-push checkout keeps unchanged crates fresh (`prepush.rs:201-203`), so the
  incremental cost is what changed.
- **Run:** `cargo nextest run --workspace --all-features -E 'rdeps(=a) | rdeps(=b) | package(=r) …'`.
  This is intersected with the default filter, so foundation stays out of this step.
- **Foundation:** runs only if `hylla-foundation` ∈ selected. The ratchet is handed the same filter
  so it can tell "not selected" from "stale".
- **Tauri:** runs if any changed path is in `path_dep_closure(TAURI_MANIFESTS)` ∪ `app/**` ∪
  `mobile/**` ∪ scanner reads ∪ FULL. Promote `path_dep_closure` and `out_of_tree_reads` from
  `cfg(test)` into production selection code, so the SAME scanner both selects and is tested.

**Step 3 — jobs.**

| Job | Selected when (contributor) | Notes |
| --- | --- | --- |
| `test` | any Rust package selected, or FULL | tools required = the union for the SELECTED packages only (see profile below) |
| `lint` | manifest guards (exact-pins, env-guard, action pins, workflow drift): always (cheap, no build). fmt/clippy: when Rust is selected. `.claude/tools` suites: when `.claude/**` or FULL | today one Always job, `ci_job.rs:464-492` |
| `frontend-static` | `app/**`, `app/pnpm-lock.yaml`, FULL | |
| `frontend-unit` | `app/**`, `mobile/**`, the two Rust files the specs read (via a TS-side read scan), FULL | NOT `vitest --changed`: it cannot see `fs` reads |
| `deps-security` | any lockfile/manifest, `deny.toml`, `osv-scanner.toml`, FULL — **or always under the maintainer profile** | its verdict otherwise changes only with time (new advisories), not with the diff; hosted `security.yml` runs daily anyway |
| `tauri-suites` | as above | keep hosted `if:` shape |

**Step 4 — profiles.**
- **Missing tool for a SELECTED package:**
  - Contributor profile: that package is dropped from the local run and NAMED `NOT COVERED
    locally` (the verdict already exists, `prepush.rs:516`). Never a pass, never a silent skip.
  - Maintainer profile: FAIL (today's behaviour).
- **Hosted CI always runs strict.** Its runners install every server
  (`.github/actions/language-servers`).
- **Tool table per package, not per job.** The lane's C#/.NET/clangd entries attach to
  `hylla-foundation` (and to any other package proven to spawn those servers), not to the whole
  `test` job.
- **Maintainer extras (his "always check deps"):** `deps-security` always, `owned-pins`, and the
  third-party freshness check that `ci.yml:44-46` says nothing machine-checks today.
- **Where the profile lives:**
  - DL-390 governs "any Hylla host" (CLI, MCP server, desktop, devserver, phone —
    `docs/MVP_DECISIONS_LOG.md:14876-14892`). `xtask` and the git hooks are developer tooling,
    not a Hylla host.
  - However, DL-390's "Broken if … a `.hylla/` config file any host needs" and the product-owned
    `.hylla/` directory make `.hylla/ci.local.*` a confusing home. Recommendation: **per-clone git
    config** (`git config --local hylla.ci.profile maintainer`). It is untracked by construction,
    shared by every worktree/lane of the clone, and independent of which shell launched. The
    already-supported untracked `pre-push.local` (`hooks.rs:7`) is where extra maintainer-only
    commands can hang.
  - An env var is weaker, because "a new shell declares nothing" (`.hylla/MACHINE.md`).
  - This is a developer fork: DL-390 item 5 allows env "test switches". Whether dev tooling may
    read a local file needs his word.

**Step 5 — hosted CI.**
- **PR:** `changes` emits per-job booleans plus the nextest filterset for `test`, computed by the
  same code as local. Jobs skip via `if:` (success for required checks). A failed selector selects
  everything (keep the `!= 'false'` shape, `ci.yml:248`).
- **Push to main, `workflow_dispatch`, nightly:** FULL, regardless of the diff. `select` already
  forces this for non-PR events (`ci_job.rs:1316-1320`), and coverage.yml/security.yml already run
  nightly/daily.
- **Option (developer's call; costs macOS minutes):** add `merge_group` + merge queue, running FULL
  before merge. This closes the "two green PRs, red main" hole that main-FULL only catches after
  the merge.
- **Manual override:** a `ci:full` label or `workflow_dispatch` forces FULL on a PR.

## 5. Safeguards against under-selection = silent green — INFERRED; each needs its firing test

1. **Unclassified path ⇒ FULL**, with a test that feeds an unknown path and asserts FULL.
2. **Wideners list locked by test.** Each entry gets a test that asserts it widens. Deleting an
   entry must turn a test red (mutate the list, watch it fire).
3. **Scanner completeness:** the existing positive controls (`ci_job.rs:1939-1946`) extended to
   every §1 cross-read. A whole-tree reader the scanner cannot resolve must be listed by name.
   Add a check that flags any new `.parent()`/`.ancestors()`/`join("../..")` off
   `CARGO_MANIFEST_DIR` not on that list.
4. **rdeps dev-edge positive control:** pick a crate whose only link to `hylla-test-support` is a
   dev-dependency. Assert that `rdeps(=hylla-test-support)` lists its tests (`nextest list -E`).
   If it does not, compute rdeps ourselves from `cargo metadata` including `kind: "dev"` edges.
5. **TS-side read scan** for `readFileSync`/`../../../../crates` in app and mobile specs, mapped
   back to Rust paths (the two measured today).
6. **Ratchet learns the filter**, so a filtered foundation run is neither a false RED nor a false
   GREEN. Test both directions.
7. **The selection verdict prints what it dropped and why**, as `tauri-suites` already does
   (`ci_job.rs:796-798`, "NOT SELECTED — reason"). A bounded pass says what it dropped.
8. **Backstops that ignore the diff:** FULL on main, nightly FULL (coverage.yml), daily
   deps-security. The local `GATE_RESULT` recipe (`docs/constitution/gate.md:56-129`) stays FULL;
   affected-only applies to `ci-job changed`/pre-push only.
9. **Verify stage (HYLLA §4):** a separate agent mutates a widener entry, a scanner rule, and the
   rdeps expression, and confirms each guard fires before this lands.

## 6. Unknowns — stated, not guessed

- Whether nextest `rdeps()` follows dev-only edges (guppy `depends_on`): not proven.
- Which of the ~7 LSP-naming packages actually SPAWN servers in tests: text match only. It needs a
  run with servers hidden from PATH, per package.
- Whether `hylla-ingest` depends on `hylla-deps` (it decides whether `pipeline.rs:3913` is already
  covered by rdeps): not checked.
- The `fixtures/e2e-seed` path construction in `devserver.rs`: not read; the e2e tier is local-gate
  only (`gate.md:223-226`).
- Whether `pull_request.base.sha` can be older than the merge ref's base after the base branch
  advances. If so, it only OVER-selects (safe), but this was not verified.
- Cost of per-PR selection in the hosted `changes` job: it already builds xtask
  (`ci.yml:110-121`), so no new tool is needed.
