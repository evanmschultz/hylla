# CI / local-check inventory — what runs, when, what it needs, can it be scoped

Tree read: `main` @ 0feb81e4f, plus lane `work/lsptests` @ 56f36778c (not merged). Read-only; nothing built or run.
Docs: nextest filtersets via Context7 `/websites/nexte_st` (current site; repo pins cargo-nextest 0.9.146, ci.yml:217) ·
dorny/paths-filter via Context7 `/dorny/paths-filter` (not used here; would be a new dep, DL-382).

Legend: **M** = MEASURED (read in bytes, file:line) · **I** = INFERRED.

## 1. Who triggers what

| trigger | runs | selection | source |
|---|---|---|---|
| hosted `ci.yml` on `pull_request`, push to `main`, dispatch | `changes`, `lint`, `test`, `tauri-suites` (macOS), `frontend-static`, `frontend-unit` | Only `tauri-suites` is filterable; only on `pull_request`; any other event selects all | M ci.yml:50-55, 245-248; ci_job.rs:1312-1320 |
| hosted `security.yml` on PR, push `main`, daily 04:30 UTC, dispatch | `deps-security` | always | M security.yml:14-22 |
| hosted `coverage.yml` nightly 03:00 UTC, dispatch | `coverage` | always; not per-push | M coverage.yml:28-32; ci_job.rs:326 |
| hosted `release.yml` on tag `v*`, dispatch | cli (4 targets, cargo-dist), tauri (4 OS) | never run; `dist build` fails today | M release.yml:24-33, 84-86 |
| `.githooks/pre-commit` (after `install-hooks`) | refuses non-merge commit on default branch | — | M .githooks/pre-commit:14-32 |
| `.githooks/pre-push` → `cargo xtask ci-job pre-push` (after `install-hooks`; opt-in per clone) | per pushed commit, on a clean reused checkout: `pnpm install` app+mobile, then `ci-job changed --with-act` | see §3 | M .githooks/pre-push:11; prepush.rs:421-466 |
| installed shim (bare-root `hooks/pre-push`) | runs `hooks/pre-push.local` FIRST if executable, then tracked `.githooks/pre-push` | untracked, per-clone hook slot already exists | M hooks/pre-push:11-19 |
| `cargo xtask ci` (manual) | env-guard, test-doubles-guard, exact-pins, unused-dep reasons, duplicate-deps, doc-counts, doc-foundation, fmt, clippy, test+coverage, doctests, tree-leaks, size | always everything | M main.rs:172-205 |
| HYLLA §2.1 gate recipe (manual, macOS) | owned-pins, env-guard, test-doubles-guard, fmt, clippy, discovery, 6 nextest partitions, doctests, coverage, size, foundation, [tauri-check, tauri-test, fe-types, e2e unless `GATE_BLIND_SURFACES=0`], tree-leaks | everything; the only knob is `GATE_BLIND_SURFACES` | M gate.md:56-128 |
| `cargo xtask doctor` / `setup` | tool presence report; FAIL on a required miss | — | M doctor.rs:213-289, 317-324; main.rs:145-151 |

## 2. Every check — needs, coverage, scopability

Scopable column is **I** unless it cites bytes.

| check (entry point) | where it runs today | needs installed | covers | scopable to changed files? |
|---|---|---|---|---|
| workflow drift, action pins, advisory ignores, case collisions, env-guard, test-doubles-guard, exact-pins, bans files, unused-dep ignore reasons (`ci-job lint` tasks) | CI lint; pre-push (lint is `Always`); `xtask ci` has a subset | Rust only (+`git` for case guard) | manifests, workflows, source text | Cheap (seconds, file reads); keep always. Could skip when no manifest/workflow/.rs changed, low value. |
| duplicate-deps: `cargo deny … check bans` ×3 graphs | CI lint, pre-push, `xtask ci` | cargo-deny 0.20.2 | duplicate crates, every Cargo graph | Only when a Cargo.toml/Cargo.lock/deny-bans.toml changed. M args dep_hygiene.rs:70-90 |
| `cargo fmt --all -- --check` (fmt_gate) | CI lint, pre-push, `xtask ci`, §2.1 | rustfmt (rustup) | all Rust | rustfmt accepts file paths; scope to changed `.rs`. |
| `cargo clippy --all-targets --all-features --workspace -D warnings` | CI lint, pre-push, `xtask ci`, §2.1 | clippy | workspace Rust | `-p` changed packages + their reverse deps (from `cargo metadata`). Needs the full build graph of those packages either way. |
| `.claude/tools/*_test.py` ×5 + 2 hook tests | CI lint, pre-push | python3, `/private/tmp`, lsof | reap/worktrees/land/targetgc/devices, cargo_target_guard, secret_guard | Yes: only when `.claude/` changes. M ci_job.rs:437-458 |
| `tsc -p tsconfig.json`, `tsc -p tsconfig.e2e.json`, `biome lint .`, `biome format .` (frontend-static) | CI, pre-push (`Always`) | node, pnpm, `app/node_modules` | app TS/TSX | Only when `app/` (non-src-tauri) or its configs change. biome `.` must stay whole-scope by design (ci_job.rs:513-521); scope the job, not the args. |
| licence lists current (`licences::check`) | CI frontend-static, pre-push | cargo metadata, pnpm, app/node_modules | About-page licence files vs lockfiles | Only when a lockfile, Cargo.toml or app/package.json changes. M licences.rs:747-781 |
| vitest app + mobile (frontend-unit) | CI, pre-push (`Always`) | node, both `node_modules` | FE unit tests | Per project: app/ changes → app suite; mobile/ → mobile suite. |
| osv-scanner over 5 lockfiles + `cargo deny advisories licenses sources` ×3 (deps-security) | CI per PR/push + DAILY; pre-push (`Always`) | osv-scanner 2.6.0 (Go binary), cargo-deny | known vulns, malware, licences, sources | Only when a lockfile/manifest/osv-scanner.toml/deny.toml changes; the daily hosted run catches new advisories on unchanged pins. I: both query the network. |
| `cargo nextest run --workspace --all-features` (+ `--no-run`) (test) | CI, pre-push (`Always`) | nextest + **rust-analyzer, gopls, TypeScript 7 tsc, basedpyright/pyright** (+ on lane: **clangd, csharp-ls, dotnet 10**) | every workspace test except foundation | `-p` owner packages + rdeps; nextest `rdeps()` filterset exists (Context7) but only filters RUN, `-p` also narrows BUILD. Needs runtime-read awareness (fixtures/, seeds, docs/examples). |
| foundation known-red ratchet (`xtask foundation`) | CI test job, pre-push (inside test job), §2.1 | nextest + every seeded LSP; refuses above load 4×cores | DL-348 foundation behaviour | Only when ingest/settings/foundation crates, fixtures/foundation, fixtures/lsp-edges or seeds change. Per-language tests could require only their own server (lane already does `require_server(language)` per test). |
| tree leaks | end of test, tauri-suites, coverage; `xtask ci`; §2.1 | none | `*.profraw`, nested `.hylla/` | Always (cheap). |
| tauri-suites: clippy + nextest for `mobile/src-tauri`, `app/src-tauri` | CI macOS; pre-push when on macOS | macOS, clippy, nextest | the two workspace-excluded Tauri crates | Already scoped by denylist `TAURI_UNAFFECTED`. M ci_job.rs:154-170 |
| coverage (llvm-cov, 70% floor) | CI nightly only; `xtask ci` (SKIP if llvm-cov absent); §2.1 | cargo-llvm-cov + LSPs | line coverage | Not meaningful per-change; keep nightly / maintainer. |
| act run of Linux jobs | pre-push only, when a change touches `.github/`, a `linux` dir, or a `target_os = "linux"` arm | act or `gh act`, Docker daemon, image by digest | workflows/composite actions/Linux paths | Already scoped. M act.rs:1042-1056. Absent act/Docker is a hard STOP. M act.rs:1060-1077 |
| doctests (`cargo test --doc --workspace`) | `xtask ci`, §2.1 only (not CI, not pre-push) | Rust | compile_fail seam locks | `-p` changed + rdeps. |
| doc-counts, doc-foundation | `xtask ci`, §2.1 only | Rust | crates.md table, DL-348 wording | Only when docs/HYLLA/SPEC/crates change. |
| owned-pins (`git ls-remote`) | §2.1 only; NETWORK | git, network | lagom/bage pinned to newest tag | Maintainer-only candidate; not per-change. M main.rs:40-41; owned_pins.rs:439-440 |
| size | `xtask ci`, §2.1; report only | Rust release build (+cargo-bloat optional) | CLI binary size | Maintainer-only candidate. |
| e2e (`pnpm test:e2e`) | §2.1 only | Playwright browsers (I: not probed anywhere; no `playwright install` in xtask/.github, M rg 0 hits), embeddings fixture, devserver build | FE runtime contracts | Scope to app/ + fe-api/devserver changes (gate.md:146-147 already says so as prose). |
| mobile iOS build/sim (`pnpm ios:*`) | manual only; no gate | Xcode, simulators | phone app | No gate runs it. M rg 0 hits for `simctl`/`xcrun` in xtask/.github |
| third-party version freshness | NOTHING | — | — | M ci.yml:44-46 "NOTHING MACHINE-CHECKS THIRD-PARTY FRESHNESS". Maintainer-only candidate. |

## 3. How `changed` / pre-push selects today — the contributor burden (all M)

1. Five of six per-push jobs are `Filter::Always`: lint, frontend-static, frontend-unit, deps-security, test. Only tauri-suites filters. ci_job.rs:185, 215, 244, 270, 287, 320.
2. A docs-only change still selects all five. The repo's own test asserts it: `a_docs_only_change_selects_every_job_but_tauri_suites`. ci_job.rs:1423-1434.
3. Prerequisites are probed for EVERY selected job before any runs. One missing tool → "prerequisites missing; nothing was run", `CI_JOB_RESULT: FAIL`. ci_job.rs:751-780.
4. So a button fix on a pushed branch needs rustfmt, clippy, cargo-deny, python3, node, pnpm, osv-scanner, nextest, rust-analyzer, gopls, tsc 7, a Python LSP. With the lane: also clangd, csharp-ls, dotnet 10. ci_job.rs:186-313; lane diff ci_job.rs +24.
5. Pre-push always runs `pnpm install --frozen-lockfile` in app/ AND mobile/, whatever changed. prepush.rs:440-459.
6. `doctor` marks every LSP REQUIRED, so `cargo xtask setup` fails for a contributor without them. doctor.rs:254-269; lane adds clangd/csharp-ls/dotnet as required.
7. Workspace tests fail loud without servers; there is no skip. Example: `tsc` precondition panics unless TypeScript 7. crates/hylla-cli/tests/ingest_typescript_tsc_lsp.rs:18-30. Other test files naming servers: fresh_install_e2e.rs, ingest_seeds_declarations.rs, settings_cli.rs, kept_edit_warnings.rs, hylla-test-support/tests/legacy_fixtures.rs (I: which of these spawn a real server not verified line by line).
8. The pre-push base is the merge-base with the remote tip, else `origin/main`; no base → every job. prepush.rs:92-107. A new branch pushed first time has remote sha zero → falls to origin/main merge-base.
9. The escape is `git push --no-verify`, which skips everything. .githooks/pre-push:5-6.

## 4. Hosted CI protects main — what it has (M)

- Push to main runs every ci.yml job; security.yml runs on push + daily; coverage nightly. ci_job.rs:1316-1320; security.yml:14-22.
- Hosted runners install every LSP via `.github/actions/language-servers` (rust-analyzer, Go 1.27.1 + gopls 0.23.0, Node 26.8.2 + TS 7.0.2, uv 0.12.17 + basedpyright 1.40.1); lane adds clangd-20 (apt) and .NET SDK 10.0.401 + csharp-ls 0.28.0. action.yml:19-77; lane diff.
- A job skipped by `if:` reports success to a required check; the selector skips only on explicit `'false'`. ci.yml:242-248.
- Hosted CI does NOT run doctests, doc-counts, doc-foundation, owned-pins, size, e2e. gate.md:223-226.

## 5. Where a maintainer-only, untracked config could live — what exists

| mechanism | exists? | evidence |
|---|---|---|
| `.hylla/*` gitignored (MACHINE.md lives there) | yes | M .gitignore:27-29; `git ls-files .hylla` → empty (so `config.example.toml` named in the negation is NOT tracked) |
| untracked per-clone hook slot `hooks/pre-push.local`, run before the tracked hook | yes | M hooks/pre-push:11-19 |
| env knobs xtask already reads | `HYLLA_ACT_ARCH`, `HYLLA_ACT_LOCK_WAIT_SECS`, `HYLLA_ACT_BUILD_JOBS`, `HYLLA_FOUNDATION_MAX_LOAD`, `CARGO_TARGET_DIR`; gate: `GATE_BLIND_SURFACES` | M act.rs:37, 666, 908; foundation.rs:41; gate.md:105 |
| `.gitignore` already ignores `.envrc`, `.env.local`, `.tool-versions` | yes | M .gitignore:35-38 |
| `.cargo/config.toml` (tracked) — alias + incremental=false | yes, tracked | M .cargo/config.toml:1-22 |
| nextest user config `~/.config/nextest/config.toml` | absent on host; per Context7 it holds user/experimental settings, separate from repo profiles | M ls; I scope from docs |
| maintainer LSP install dir `~/.local/share/hylla-lsp` | present: bin, csharp-ls-0.28.0, dotnet-10.0.401, env.sh, jdtls-1.61.0, temurin-25.0.4.1 | M ls. Not referenced by any tracked file (M rg). I: `env.sh` must be sourced to put them on PATH. |

Which rule applies: DL-361/390 "settings.db only, no TOML" governs the PRODUCT's settings. Developer tooling already uses tracked TOML (`.cargo/config.toml`, `.config/nextest.toml`, `deny.toml`, `osv-scanner.toml`) and untracked `.hylla/MACHINE.md` (I: the rule has not been applied to dev tooling; confirm with the developer before adding a dev config file).

## 6. Gaps a scoping design must handle (I, from the above)

- Runtime reads outside a crate (fixtures/, seeds via include_str!, docs/examples) — the repo already has a scanner test for this for the Tauri list (ci_job.rs:149-150, `out_of_tree_reads_are_never_on_the_unaffected_list`).
- Global inputs must select everything: Cargo.lock, rust-toolchain.toml, .cargo/config.toml, .config/nextest.toml, xtask/, .github/.
- Tool probes must follow the scoped selection (per test group), not the job.
- Per-language foundation tests could each require only their own server (lane's `require_server(language)` already does per test; support/mod.rs diff).
- Hosted CI stays full on push to main so scoping never weakens main's protection; only the PR path and local path scope.
- `rdeps()` in nextest filters what RUNS; only `-p`/`--exclude` narrows what BUILDS (I from Context7 TestBuildFilter docs).
