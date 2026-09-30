# Test only what changed: contributor and maintainer profiles (v2)

Base: main `0feb81e4f`, plus the `work/lsptests` lane at `56f36778c`.
Read-only design. Nothing was built or run.
**M** = I read it in the file. **I** = inferred. **P** = probed read-only.

v2 answers every finding of the adversarial review. The table below maps each one to its fix.

---

## TLDR

1. **Local runs test only what changed. Hosted CI and the §2.1 gate stay FULL.**
2. **Every filter is a denylist ("skip only if…"), never an allowlist.** An unknown path runs everything.
3. **Tests that read across the tree are a named, lint-locked set.** They run on any change outside a short prose list.
4. **Contributor is the default.** Heavy tools are optional: a missing one skips its tests, by name. Never a plain PASS.
5. **Maintainer is one global git setting.** A missing tool or a wrong version fails the push. He also gets dependency checks on every push.
6. **The tool-to-test map is proven by running.** A nightly hosted job with no language servers must pass with every skip named.
7. **pdfium's silent passes become named skips locally and panics everywhere else.**
8. **Five decisions are left for you (g).** The fixes settled the rest.

---

## Review findings and what v2 does

| # | finding | v2 |
|---|---|---|
| 1 | Whole-tree readers were dropped | Adopted. The named set W, a lint, a positive control (c3) |
| 2 | Level 1 became an allowlist | Adopted. Per-step `SkipOnlyIf`, minus every measured read (c1) |
| 3 | The §2.1 gate went affected-only | Adopted. The gate stays FULL. No scoped mode is built (d2) |
| 4 | Hosted PR scoping (L9, Q7) | Adopted. Dropped. PRs keep every job (d1) |
| 5 | The tool map could not see variable or helper calls | Adopted. The map is derived by running, and a nightly no-server job proves it (e) |
| 6 | pdfium early returns pass silently | Adopted. All 12 sites listed. Tool, SKIP or FAIL, then panics (e3) |
| 7 | Tool versions were ranges and unchecked | Adopted. Exact pins from the workflow files; probes check the version (b4) |
| 8 | The profile failed open | Adopted. An unknown value is a hard error. `--global` recommended (b1) |
| 9 | Q4 was too narrow | Adopted. Q4 now covers both profiles; the ratchet is tested both ways (c6, g1) |
| 10 | nextest filter edge cases | Adopted. Terms come only from existing members; nothing selected means no nextest call (c4) |
| 11 | Simpler options | Adopted: rust-analyzer in the toolchain, `nextest list` for skip names, clippy's cost stated truthfully |
| 12 | Minor items | Adopted: doctor and node agree; untracked files; the read list comes from the scanner; GUI git clients |

**Two corrections to the review.**
- `hylla-llm/src/guard.rs` and `hylla-cli/src/cmd/workflow.rs` do not test pdfium. They are env-gated live tests (`OPENAI_API_KEY` at `guard.rs:1596`, `HYLLA_TEST_HARNESS` at `workflow.rs:1379`). They have the same silent-PASS defect, so they get their own lane (L11).
- 10 of the 12 pdfium sites already fail loud under `HYLLA_REQUIRE_PDFIUM` (M). Two do not (e3).

**Two corrections to v1.**
- The `.claude/` Python suites are **not** scoped today. They run on every push, inside `lint` (M `ci_job.rs:437-458`, `:491`).
- The git hook is `#!/bin/sh` (M `.githooks/pre-push:1`). It reads no zsh file. It inherits the PATH of whatever ran `git push`.

---

## Why a button fix needs every language server today (M)

| fact | where |
|---|---|
| 5 of the 6 per-push jobs are `Filter::Always` | `xtask/src/ci_job.rs:185,215,244,270,287` |
| `lint` needs rustfmt, clippy, cargo-deny and python3 on every push | `ci_job.rs:186-208` |
| The `test` job needs every language server | `ci_job.rs:288-313` |
| One missing tool means nothing runs, and the run fails | `ci_job.rs:751-780` |
| The pre-push hook always runs `pnpm install` in `app/` and `mobile/` | `prepush.rs:440-459` |
| The lsptests lane adds clangd, csharp-ls and dotnet 10 to the whole `test` job | lane `ci_job.rs:316-332` |
| A test asserts that a docs-only change runs 5 jobs | `ci_job.rs:1423-1434` |
| main is protected, but **no status check is required** | P: `gh api …/branches/main` → `contexts: []`, `enforcement_level: off` |

---

## (a) Contributor experience

### What they install

| kind | tools | when |
|---|---|---|
| **Always** | rustup (the toolchain comes from `rust-toolchain.toml`), a C compiler, cargo-nextest 0.9.146, the git hook | every push. `cargo xtask` is Rust, and clippy builds C code (see below) |
| **Needed by the change** | node 26.8.2 and pnpm (corepack) | a frontend step is selected |
| | python3 | a `.claude/` suite is selected |
| | cargo-deny 0.20.2, osv-scanner 2.6.0 | a manifest, lockfile, `deny.toml` or `osv-scanner.toml` changed |
| **Optional, never required** (Q2) | language servers, .NET 10 and csharp-ls, pdfium, act and Docker | if missing, their tests SKIP by name |

- A "needed" tool that is missing **fails**, with its install line. Their change needs it.
- An "optional" tool that is missing **skips** its tests by name. Hosted CI judges them on the PR.
- **Clippy is not cheap.** It is a check build of every workspace crate and target.
  That includes C code (`libsql-ffi`, the tree-sitter grammars, M `Cargo.lock:3715,5938`).
  So it needs a C compiler. Cold, it builds everything once. Later pushes rebuild only changed crates (`prepush.rs:201-203`).
- rust-analyzer joins the toolchain components (L6). Every contributor gets it at the pinned version, with no extra step.

### What runs on push

- Only the steps whose denylist does not cover every changed path (c1).
- Inside `test`: the changed packages, everything that depends on them, the whole-tree readers W, and xtask (c3).
- `pnpm install` runs only when a frontend step is selected.

### Example output

```
PROFILE: contributor (default: hylla.devProfile is unset)
NOT SELECTED  lint/python — every changed path is on its unaffected list
SKIP csharp-ls: 1 test [hylla-foundation::lsp calls_edge_cross_file_csharp]
     install: dotnet 10.0.401 + csharp-ls 0.28.0 — CONTRIBUTING.md#language-servers
PRE_PUSH_RESULT: PASS (NOT COVERED locally, hosted CI still judges them: csharp-ls ×1)
```

- `NOT COVERED` already exists (`prepush.rs:516`). No new result state.
- Skip names come from `cargo nextest list -E '<skip filter>' --message-format json`.
  Each test carries a `filter-match` status (Context7 `/websites/nexte_st`, machine-readable list).
- A skip is never a plain `PASS`. The count and the names always print.

---

## (b) Maintainer profile

### b1. Where it lives, and how it is read

Recommended for him: `git config --global hylla.devProfile maintainer`.

| why global | |
|---|---|
| A fresh clone on his machine (a G12 check, say) is still maintainer | the per-clone form would silently be contributor there |
| Untracked by construction | nothing to commit or gitignore |
| Seen by every lane and by the pre-push clean checkout | that checkout is a worktree of the same repo (M `prepush.rs:152`, `:197-199`) |
| No new format or dependency | xtask already reads git config (M `hooks.rs:107`) |

**Resolution — fails closed:**

| source (first wins) | value | result |
|---|---|---|
| `HYLLA_DEV_PROFILE` env | `contributor` or `maintainer` | that profile |
| `HYLLA_DEV_PROFILE` env | anything else, or empty | **hard error**, naming the variable and both values |
| `git config hylla.devProfile` (git's own local > global > system order) | `contributor` or `maintainer` | that profile |
| same | anything else (`maintaner`) | **hard error**, naming the key and the file it came from |
| unset everywhere | — | contributor, printed as `default: … unset` |

- Unset must mean contributor, because a new contributor sets nothing.
- The `PROFILE:` line always prints with its source, so an unintended lenient run is visible.
- Strict commands never read the profile at all (b2).

**Rejected: a gitignored `.hylla/profile` file.** The pre-push checkout cannot see it.
DL-390's "Broken if … a `.hylla/` config file" clause would also make it look like a product violation.

### b2. Strictness follows the command

| command | profile read? |
|---|---|
| `ci-job <job>`, `all`, `release-check` | no, always strict |
| §2.1 gate | no, always strict and FULL |
| `ci-job changed` (the pre-push hook) | yes |
| `ci-job contributor-proof` (new, e) | forces contributor. Its own token, never `CI_JOB_RESULT` |

- `GITHUB_ACTIONS=true` forces strict for `changed`.
- act sets GitHub's default environment variables (Context7 `/nektos/act` README; not probed). So the backstop holds inside act.
- `contributor-proof` is exempt from the backstop. It exists only to run in hosted CI by name.
- A forgotten setting can therefore only make a run stricter.

### b3. What maintainer turns on

| behaviour | contributor | maintainer |
|---|---|---|
| Optional tool missing for a selected test | SKIP, named | **FAIL**, named |
| Tool version differs from its pin | WARN, named | **FAIL**, naming the pin and its file |
| `HYLLA_REQUIRE_PDFIUM` | unset | set to 1 |
| `deps-security` | only when a manifest, lockfile, `deny.toml` or `osv-scanner.toml` changed | **every push** |
| `owned-pins` (lagom and bage tags, network) | never locally | **every push** |
| Freshness report | never | **every push**, report only |
| act Linux jobs when selected | NOT COVERED if Docker is absent (Q2) | FAIL if Docker is absent |
| `doctor` | requires the "always" row; lists the rest as "needed when you change …" | requires everything, at the pinned versions |

**Freshness report (settled, report only).**
- `pnpm outdated`, plus the crates.io API through the system `curl` with `--max-time` and `--connect-timeout`.
- It applies the 72h rule and names yanked versions.
- It adds no new crate. A network failure prints `FRESHNESS: NOT CHECKED (reason)` in red. It never prints a clean report.

### b4. Exact tool pins, one source

Each probe checks the version, not just presence. Pins are read from the workflow files by a drift lint, so xtask and CI cannot differ.

| tool | pin | source (M) |
|---|---|---|
| Rust, rustfmt, clippy, rust-analyzer | 1.98.1 | `rust-toolchain.toml:6` |
| cargo-nextest | 0.9.146 | `ci.yml:217`, `coverage.yml:92` |
| cargo-deny | 0.20.2 | `ci.yml:169`, `security.yml:59` |
| osv-scanner | 2.6.0 | `security.yml:59` |
| cargo-llvm-cov | 0.9.1 | `coverage.yml:92` |
| node | 26.8.2 | `ci.yml:318`, `action.yml:45` |
| pnpm | `app/package.json` `packageManager` | `ci.yml:307` |
| go / gopls | 1.27.1 / v0.23.0 | `action.yml:29,36` |
| TypeScript | 7.0.2 | `action.yml:53,76` |
| uv / basedpyright | 0.12.17 / 1.40.1 | `action.yml:62,68` |
| clangd | 20.1.2 | lane `action.yml:84,140` |
| .NET SDK / csharp-ls | 10.0.401 / 0.28.0 | lane `action.yml:114,122,141` |
| python3 | none pinned; the runner's own | named as unpinned in `doctor` |
| pdfium | **none pinned anywhere** | `release.yml:93-94` is a comment only (Q3) |

Install hints that are ranges today, and become exact: `gopls@latest` (`ci_job.rs:298`), `typescript@7` (`:305`), basedpyright (`:311`), nextest (`:129`), cargo-llvm-cov (`:334`).

- **New probe:** `Probe::Version` runs the tool and matches the pinned version in its output.
- **clangd on macOS (I):** the pin is an Ubuntu package. L6 settles whether 20.1.2 can be installed on macOS. If not, the probe names the deviation. It never silently accepts another version.
- **`cargo xtask lsp-install`** moves into L6 (not "later"). It installs these pins into `~/.local/share/hylla-lsp` and writes `env.sh`.

### b5. Language servers in every shell

- Add one line to `~/.zshenv`: `source ~/.local/share/hylla-lsp/env.sh`
- zsh reads `.zshenv` for every zsh it starts: interactive shells, scripts and agent Bash tools.
  (zsh documentation; not checked against Context7.)
- **The hook is `/bin/sh` and reads no zsh file.** It inherits the PATH of whatever ran `git push`.
  A terminal or an agent shell has read `.zshenv`, so that works.
- **A GUI git client does not.** Under maintainer this is a loud FAIL naming the missing server. CONTRIBUTING says so.
- **Limit (I):** an app started from the Dock gets launchd's PATH. The desktop app's own LSP detection will not see these servers. That is a separate product question.

---

## (c) Affected-only selection (local runs only)

### c1. Level 1: every step skips only by denylist

Today `lint` is one job with mixed tools. Locally, each **step** gets its own tools and its own `SkipOnlyIf`.
Hosted CI keeps one `lint` job and runs every step.

**The rule for every step:**

> A step is skipped only when **every** changed path is on its unaffected list
> **and** no changed path is something that step's tests read.

- The reads come from the production scanner (c2), at selection time.
- So a read the scanner finds can only select more, never less.
- A path on no list selects the step. That is the fail-closed default.

| step | tools | its unaffected list (starting shape; the lock decides) |
|---|---|---|
| guards (workflow drift, action pins, exact-pins, env-guard, bans files …) | none beyond xtask | none: always runs, seconds |
| fmt | rustfmt | PROSE + `app/src/`, `app/tests/`, `mobile/src/`, `.claude/` |
| clippy | clippy, C compiler | same as fmt |
| duplicate deps, unused-dep reasons | cargo-deny | PROSE + `.rs` under `crates/`, `app/src/`, `mobile/src/`, `.claude/`, `fixtures/` |
| `.claude/` Python suites | python3 | PROSE + `crates/`, `app/`, `mobile/`, `fixtures/` |
| frontend-static | node, pnpm | PROSE + `crates/`, `.claude/`, `fixtures/` |
| frontend-unit (app, mobile) | node, pnpm | same as frontend-static |
| deps-security | osv-scanner, cargo-deny | contributor: PROSE + source dirs. Maintainer: never skipped |
| test | nextest (+ per-test tools, e) | PROSE + `.claude/` |
| tauri-suites | unchanged | `TAURI_UNAFFECTED` (M `ci_job.rs:154`) |

**PROSE** = `docs/**/*.md`, `docs/evidence/`, `graphify-out/`, `HYLLA.md`, `CLAUDE.md`, `SPEC.md`, `CONTRIBUTING.md`.
`README.md` is **not** PROSE: a test reads it (c3).

**The lock** extends `out_of_tree_reads_are_never_on_the_unaffected_list` (M `ci_job.rs:1935`) to every list:
- Rust side: every crate's reads, not just the Tauri closure.
- TS side: a new scan of `readFileSync` and `../` literals in app and mobile specs.
  It must catch `client.test.ts:19` (reads `crates/hylla-workflow/src/event.rs`) and `notices.test.ts:173` (reads `crates/hylla-settings/seed/notices.json`).
- Python side: path literals in the `.claude/` test files.
- Each scan has a positive control. A planted read of a listed path must turn it red.

### c2. The scanner goes into production

- `path_dep_closure` and `out_of_tree_reads` are `#[cfg(test)]` today (M `ci_job.rs:942`, `:1863`).
- Both move into the production selector. The same code then selects and is tested.
- The research's cross-read table is **not** the source of truth. The list comes from the scanner.
  The review found reads the table missed, for example `hylla-doc/src/gate.rs:650` and `hylla-test-support/src/fixture_server.rs:398`. L2 checks the scanner reports both.

### c3. Level 2: which tests run inside `test`

**Selected = closure(changed packages ∪ readers) ∪ W ∪ xtask.**

1. Map each changed file to its package with `cargo metadata`.
2. Add every package the scanner finds reading the file.
3. **Closure:** compute the reverse dependencies ourselves from `cargo metadata`, following normal, **dev** and build edges.
   - This replaces nextest `rdeps()`. It removes the unknown about dev-only edges.
   - A positive control: a crate linked to `hylla-test-support` only as a dev-dependency must be selected.
4. **W, the whole-tree readers.** A test file is in W when the scanner resolves a read to the repo root or above.
   - Example (M): `crates/hylla-config/tests/effort_domain_is_one_domain.rs:42-46` joins `CARGO_MANIFEST_DIR` with `../..`.
     It reads `README.md`, `app/src/lib/hylla/types.ts`, `AlgoModelsPanel.tsx`, an e2e spec and `crates/hylla-mcp/src/tools/settings.rs` (`:22-36`).
     `hylla-config` does not depend on `hylla-mcp`. Without W, editing `settings.rs` never runs it.
   - Others the scanner flags (M, by text): `hylla-config/src/providers.rs:1547`, `hylla-runtime/tests/declared_deny_set_reaches_the_spawn.rs:34`, `hylla-mcp/src/lib.rs:2190`.
   - **W runs on any change except one where every path is on `W_UNAFFECTED`.**
   - `W_UNAFFECTED` = PROSE only. The lock: no path-like literal in any W file may match it.
   - **The lint:** any read resolving to the root or above that is not in W fails the build.
     It covers `join("../..")`, `.parent()` chains and `.ancestors()` off `CARGO_MANIFEST_DIR`, and root helpers such as `repo_root()`.
   - **Positive control:** a planted `Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")` in a new test turns the lint red.
   - **Rejected: a per-file read list for W.** It would be an allowlist in disguise, the thing `ci_job.rs:60-66` measured failing.
5. **xtask** always runs. Its tests read the whole tree, and it defines the jobs.

**Cost, stated truthfully.** A button fix in `app/src/` selects W, so the `test` job runs.
- Build stays `--workspace`. Cargo unifies features only across what is selected, so `-p` would build a second configuration.
- On the reused pre-push checkout, an unchanged workspace is already fresh. The cost is W's tests (seconds).
- On a contributor's first push, it is one cold build of the workspace.

### c4. Building the nextest filter safely

- nextest rejects a `package()` or `rdeps()` term that matches nothing (`expect_non_empty_packages`, Context7 `/websites/nexte_st`).
- So every term comes only from **workspace members** in this run's `cargo metadata`.
  - A changed Tauri crate is outside the workspace; it drives `tauri-suites` only.
  - A deleted package no longer exists, so it never enters `-E`. Its dependants enter through the manifest change, which is FULL.
- W terms are `binary_id(…)` values taken from this build's `cargo nextest list --list-type binaries-only`.
- **Nothing selected:** nextest is not called. The step prints `NOT SELECTED — <reason>`.
- **Never** `--no-tests=pass` or `--no-tests=warn`. The default `auto` (fail) stays, so an empty run is loud.

### c5. Widening rules: fail closed

| a changed path that is… | runs |
|---|---|
| on no step's list | that step (the default) |
| `Cargo.lock`, any `Cargo.toml`, `rust-toolchain.toml`, `.cargo/`, `.config/` | FULL |
| `xtask/`, `.github/`, `.githooks/` | FULL |
| `deny.toml`, `osv-scanner.toml`, `vendor/` | FULL |
| root `fixtures/` with no reader the scanner can find | FULL |

- A test locks every row. Deleting a row must turn it red.
- Every run prints each dropped step, package and test group with its reason.
- `--full` forces everything locally.
- **Hand runs see new files.** `ci-job changed` adds `git ls-files --others --exclude-standard` to the diff. The pre-push checkout has none, so it is unaffected.

### c6. Foundation ratchet

Today a known-red test the run never reports is "stale", which fails (M `foundation.rs:272`).
A run with no outcomes bails (M `:246`).

| state | meaning | verdict |
|---|---|---|
| filtered | not selected by the change | named, NOT COVERED; never stale, never fixed |
| tool-skipped | contributor lacks a server | named, NOT COVERED |
| nothing to run | every test filtered or skipped | ratchet not called; `foundation: NOT RUN (reason)` |

- A filtered run never edits `KNOWN_RED.txt`.
- **Tested both directions.** A filtered known-red test is not a false RED ("stale").
  A filtered known-red test is not a false GREEN ("passes — remove it").
- This applies under **both** profiles (Q1).

---

## (d) Hosted CI and the §2.1 gate

### d1. Hosted CI: unchanged, plus one proof job

| event | runs |
|---|---|
| pull request | every job; `tauri-suites` filtered as today (M `ci_job.rs:1312-1340`) |
| push to main, manual run | everything (M `ci_job.rs:1316`) |
| nightly `coverage.yml`, daily `security.yml` | everything |
| **nightly, new** | `ci-job contributor-proof` (e2) |

- **v1's L9 and Q7 are dropped.** Under-selection must never report success on the only check before merge.
- **Required checks are off today** (P, table above). "Hosted CI protects main" holds only once they are on (Q4).

### d2. The §2.1 gate stays FULL

- It is the only runner of doctests, `doc-counts`, `doc-foundation`, `owned-pins`, `xtask size` and e2e (HYLLA §2.1).
- Push authority rests on `GATE_RESULT: PASS` (HYLLA §6).
- v1's default flip and `GATE_FULL=1` are dropped. A forgotten flag would have weakened it.
- **No scoped gate mode is built now.** If one is ever wanted, it may never print `GATE_RESULT: PASS` and must exit non-zero.

---

## (e) Tools per test, proven by running

### e1. The map

Each `Tool` gains `tests:`, an exact nextest filterset: `binary_id(…)` plus `test(=…)` names.

**Why a text lint cannot build it (M, lane):**
- `require_server` is called with a variable (`lsp.rs:19,104`) and through `require_all_servers()` (`support/mod.rs:164-168`).
- `implements_edge_from_server_rust` calls `require_server("rust")` (`lsp.rs:199`).
  But `Foundation::new()` ingests all five fixture languages (`lsp.rs:200`, `support/mod.rs:45,53`).
  Ingest refuses the whole run when any server is missing (DL-383 item 3). So it truly needs all five.
- Other crates check servers their own way (`hylla-cli/tests/ingest_typescript_tsc_lsp.rs:18-32`) or only through product ingest.

**So the map is derived by running (L4):**
1. Hide one tool group from PATH. Run the full suite. The tests that fail are that group's set.
2. Groups:
   - `lsp-core` (rust-analyzer, gopls, TypeScript 7, basedpyright): most of `hylla-foundation`, plus the named others.
   - `clangd`: `calls_edge_cross_file_c`, `calls_edge_cross_file_cpp` (own fixtures, `lsp.rs:97-152`).
   - `csharp-ls` + `dotnet`: `calls_edge_cross_file_csharp` (`lsp.rs:154-164`).
   - `pdfium`: the 12 tests in e3.
3. A `require_all_servers()` test is listed under every group.
4. A cheap text lint stays as an early warning. A variable argument or `require_all_servers()` counts as "all".

### e2. The nightly proof job

`ci-job contributor-proof`, hosted, nightly:

1. **Control on the environment first.** Assert that every optional tool is absent from PATH.
   The ubuntu image ships dotnet (M `ci.yml:137` removes it for space). A present tool fails the job.
2. Run the full per-push set as a contributor.
3. **PASS only if:** every test that ran passed; every skipped test is named under a tool; the skip set is not empty.
4. Token: `CONTRIBUTOR_PROOF: PASS (N skipped, named)`. It never prints `CI_JOB_RESULT`.

**What it proves:** a contributor with none of the optional tools gets a clean, named run.
An unmapped test that needs a server fails here, by name.

### e3. pdfium: the 12 silent passes

`vendor/pdfium` is untracked. No workflow provides pdfium (M). So these tests return early and nextest counts a PASS everywhere, including hosted CI.

| site | test | honours `HYLLA_REQUIRE_PDFIUM`? |
|---|---|---|
| `hylla-mcp/src/tools/ingest.rs:1992` | `the_mcp_loader_binds_under_the_declared_pdf_gate_row` | yes (`:1978`) |
| `hylla-mcp/src/tools/ingest.rs:2567` | `a_pdf_ingest_naming_no_blob_root_…` | yes (via `:2498`) |
| `hylla-mcp/src/tools/ingest.rs:2590` | `a_pdf_ingest_naming_a_blob_root_…` | yes |
| `hylla-mcp/src/tools/ingest.rs:3432` | `tools_ingest_wires_the_configured_pdfium_lib_path_…` | **no**, and hardcodes `.dylib` (`:3426`) |
| `hylla-cli/src/cmd/ingest.rs:1171` | `ingest_wires_the_configured_pdfium_lib_path_…` | **no**, and hardcodes `.dylib` (`:1165`) |
| `hylla-cli/src/cmd/ingest.rs:1256` | `a_settings_row_pdf_gate_cap_refuses_an_ingested_pdf` | yes (`:1252`) |
| `hylla-cli/tests/serve_ingest_blob_root.rs:183` | first blob-root test | yes (`:36`) |
| `hylla-cli/tests/serve_ingest_blob_root.rs:204` | second blob-root test | yes |
| `hylla-doc/src/loader.rs:437` | `pdfium_loads_a_real_pdf_into_page_images_and_page_text` | yes (`:297`, `:335`) |
| `hylla-doc/src/loader.rs:464` | `pdfium_loads_the_hand_built_fixture` | yes |
| `hylla-doc/src/loader.rs:487` | `pdfium_loader_refuses_hostile_and_malformed_pdfs_at_the_gate` | yes |
| `hylla-doc/tests/declared_caps.rs:84` | `a_declared_page_cap_refuses_at_the_real_loader` | yes (`:16`) |

**Fix (L5):**
1. The two "no" sites use the shared lookup, which knows each platform's library name.
2. Every early return becomes a precondition panic naming pdfium and how to get it.
   A plain `cargo nextest run` without pdfium then fails loud, never passes.
3. `pdfium` becomes a `Tool` whose `tests:` names these 12.
   Contributor without it: SKIP, named. Maintainer: FAIL.
4. Hosted CI: provide a pinned, hash-checked pdfium in the `test` job (Q3).
   If you say no, the hosted `test` job names these 12 as NOT COVERED on every run.

### e4. The lsptests lane

| fact | M |
|---|---|
| It adds clangd, csharp-ls and dotnet 10 to the whole `test` job and to `doctor` | lane `ci_job.rs:316-332` |
| C, C++ and C# tests each ingest their own fixture | lane `lsp.rs:97-164` |
| The Java test (`lsp_gate_lifts_e2e.rs`) never spawns jdtls | `:6-8` |
| Java ingest tests are in `pending/`, not built | `hylla-foundation/pending/lsp_calls_csharp_java_ruby.rs` |

- It rebases onto L4. Its tools move from job-wide to the e1 groups.
- It is safe for him alone sooner, once the `.zshenv` line is in. He is the only pusher today.

---

## (f) Migration: small lanes, in order

Each lane: a builder, then a separate verify agent that mutates the guard and confirms it fires.

| # | lane | does | acceptance observables |
|---|---|---|---|
| L0 | his dotfiles (Q5) | `git config --global hylla.devProfile maintainer`; `.zshenv` sources `env.sh` | `git config --show-origin --get hylla.devProfile` names the global file; a fresh clone prints `PROFILE: maintainer (git config, global)`; a new zsh resolves `command -v csharp-ls` |
| L1 | `devprofile` | resolution table (b1); strict by command (b2); `GITHUB_ACTIONS` backstop | `hylla.devProfile=maintaner` exits non-zero naming the key and its file; `HYLLA_DEV_PROFILE=x` exits non-zero naming the variable; `ci-job test` under contributor still fails on a missing tool; deleting the backstop turns a test red |
| L2 | `stepscope` | per-step tools and `SkipOnlyIf`; PROSE; the "minus reads" rule; scanner in production; TS and Python read scans with positive controls; `pnpm install` only when a frontend step runs; untracked files; replace the test at `ci_job.rs:1423` | `docs/evidence/x.md` alone: only guards run, every other step `NOT SELECTED` with its reason; `app/src/components/X.tsx`: frontend steps and `test`, no python, no cargo-deny; `crates/hylla-settings/seed/notices.json`: frontend-unit selected by the TS read; a planted read of a PROSE path turns the lock red; a new untracked file is selected in a hand run |
| L3 | `testscope` | closure from `cargo metadata` (normal, dev, build); W and its lint; xtask; filter rules (c4); `--full` | editing `crates/hylla-mcp/src/tools/settings.rs` runs `effort_domain_is_one_domain`; a planted root read outside W turns the lint red; a dev-dep-only dependant is selected; a changed Tauri crate or a deleted package never appears in `-E`; zero selected: nextest not called, `NOT SELECTED` printed; `--full` matches today's run |
| L4 | `tooltests` | e1 map derived by running; `tests:` per tool; SKIP or FAIL by profile; skip names via `nextest list`; ratchet states (c6) | contributor, no csharp-ls, ingest change: `SKIP csharp-ls: 1 test [...]` and `NOT COVERED`; same under maintainer: FAIL naming csharp-ls; contributor with no core servers: `foundation: NOT RUN`; a filtered known-red test is neither "stale" nor "passes" |
| L5 | `pdfium` | e3 steps 1-3; maintainer sets `HYLLA_REQUIRE_PDFIUM` | contributor without pdfium: `SKIP pdfium: 12 tests`; `cargo nextest run -p hylla-doc` without pdfium FAILS naming pdfium; the two fixed sites find `libpdfium.so` on Linux |
| L6 | `toolpins` + `doctorprofile` | `Probe::Version`; pins drift lint (b4); exact hints; rust-analyzer in `rust-toolchain.toml` components; `lsp-install`; profile-aware `doctor` and `setup` | gopls v0.22 on PATH: maintainer FAIL naming v0.23.0 and `action.yml:36`, contributor WARN; editing a pin in only one file turns the drift lint red; contributor `doctor` passes with only the "always" row; maintainer `doctor` fails on any missing or wrong-version tool |
| L7 | `lsptests` (exists) | rebase onto L4; tools per test | a contributor run without dotnet passes with the skip named; hosted CI runs the C, C++ and C# tests |
| L8 | `maintdeps` | maintainer: `deps-security` and `owned-pins` every push; freshness report | a maintainer push prints the pin table and the freshness table; with the network off it prints `FRESHNESS: NOT CHECKED`; a contributor push runs neither unless a manifest changed |
| L9 | `contribproof` | e2 nightly job; hosted pdfium if Q3 is yes | the environment control fails when `dotnet` is left on PATH; the job ends `CONTRIBUTOR_PROOF: PASS (N skipped, named)`; a planted unmapped server-needing test turns it red |
| L10 | docs | `gate.md` and CONTRIBUTING (profiles, optional tools, GUI clients); HYLLA §2.1 gains one line saying the gate stays FULL; the stale `.gitignore:27-29` comment; the `ci_job.rs:263-264` comment | `cargo xtask doc-counts` green; CONTRIBUTING's install list matches `doctor` |
| L11 | `livetiers` (follow-up) | the same named-SKIP treatment for env-gated live tests (`guard.rs:1596,1628`, `workflow.rs:1379`, and the other files printing `SKIP`) | a run without the key names each one as SKIP, never PASS (HYLLA §3) |

- **Order:** L1 → L2 → L3 → L4. Then L5, L6 and L7 in parallel. Then L8, L9, L10. L11 after.
- **Disk:** about 7 GiB per lane. At most 3 at once, with `CARGO_BUILD_JOBS` set. `cargo clean` each lane when it lands.

---

## Unknowns

- Whether a macOS clangd 20.1.2 build exists. L6 settles it.
- The exact tests in `lsp-core`. L4 derives them by running, not by reading.
- Which of the other files printing `SKIP` return early. L11 audits each one.
- The scanner cannot see paths built at run time from non-literal strings.
  W, the positive controls, the nightly proof and the FULL hosted PR run are the backstops. None of them is local.

---

## (g) Your decisions

Settled by the fixes, no longer asked: the profile's home (global git config); the §2.1 gate (stays FULL); hosted PR scoping (dropped); contributors' `deps-security` (only on a manifest change, by your "maintainer always gets dependency checks"); rust-analyzer in the toolchain; the freshness report (report only).

1. **May the foundation tests be left out of a local run when the change cannot reach them, under both profiles?**
   DL-348 item 10 says no one may skip them (`MVP_DECISIONS_LOG.md:13576-13578`).
   Recommend yes. They print as NOT COVERED. The full §2.1 gate and every hosted run still run them. None is ever marked done. `KNOWN_RED.txt` is never touched by a filtered run.
2. **May a contributor skip, by name, the tests needing language servers, .NET, pdfium or act and Docker?**
   The act part reverses `act.rs:5-6`, which stops the push today.
   Recommend yes. The maintainer still needs all of them. Hosted CI runs them on every PR (pdfium only if Q3 is yes).
3. **May hosted CI download a pinned, hash-checked pdfium for the `test` job?**
   No workflow provides it today, so its 12 tests have never run in CI. It is a new binary source (DL-382).
   Recommend yes. If no, those 12 are named NOT COVERED on every hosted run.
4. **Turn on required status checks for main?**
   Measured: none required, enforcement off. A red PR can merge today.
   Recommend yes, for every per-push job, before the first outside PR. A merge queue: not now.
5. **Your two dotfile lines: will you add them, or may I?**
   `git config --global hylla.devProfile maintainer` and `source ~/.local/share/hylla-lsp/env.sh` in `~/.zshenv`.
   Recommend you add both. They are your files.
