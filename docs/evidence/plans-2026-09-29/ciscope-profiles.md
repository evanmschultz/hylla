# Local developer profiles: maintainer vs contributor

Read-only survey. Line numbers were re-read in bytes on 2026-09-29 and are hints, so re-derive them before editing.

## TL;DR

1. **The profile flag goes in git config under one key, `hylla.devProfile`**. The maintainer sets it to `maintainer`, and a contributor sets nothing.
   - It is untracked by construction.
   - It is visible from the bare root, every lane, and the pre-push hook's clean checkout.
   - An optional env override lets anyone simulate the other profile.
2. **Tool PATH goes in `~/.zshenv` (plus fish `conf.d`)**, which sources `~/.local/share/hylla-lsp/env.sh`.
   - Today nothing sources it (MEASURED).
3. **The tool-to-test mapping goes in tracked code, in the `Tool` entries in `xtask/src/ci_job.rs`**.
   - Each entry gains a nextest filterset naming the tests that need the tool.
   - For a contributor, a missing tool becomes a NAMED SKIP, and only when a selected test needs it.
4. **Strictness is keyed to the ENTRY POINT, never to a flag the YAML must remember.**
   - `ci-job <job>`, `all` and `release-check` are always strict. Hosted CI calls `ci-job <job>`.
   - Only `ci-job changed` (what the pre-push hook runs) reads the profile.
5. **Dependency checks:**
   - Maintainer: always.
   - Contributor: only when a lockfile or manifest changed.
   - `security.yml` runs on every PR, on every push to main and daily, so main stays protected.
6. **`doctor` becomes profile-aware**:
   - Contributor: only the core tools are required.
   - Maintainer: everything is required.
7. **The product rule DL-390 ("settings.db only") does not govern developer tooling.** It does say "no `.hylla/` config file", so keep the profile out of `.hylla/`.

---

## MEASURED (read in bytes)

### What the local gate does today

- **A missing tool fails the whole run, and nothing runs.** `run_jobs` probes every tool of every selected job, then prints `CI_JOB_RESULT: FAIL (prerequisites)` (`xtask/src/ci_job.rs:751-780`). There is no per-test skip.
- **The `test` job requires every language server** as job-level tools: rust-analyzer, gopls, TS7 `tsc` and a Python server (`ci_job.rs:282-314`).
  - Its filter is `Filter::Always` (`:287`), so a one-line FE fix still needs all of them.
- **The lsptests lane (`work/lsptests`, `56f36778c`) adds three more REQUIRED tools**: `clangd`, `csharp-ls`, and `dotnet` reporting `10.` (its `xtask/src/ci_job.rs` diff +24).
  - It also adds three `req(...)` entries to `doctor.rs`.
  - This is the failure the developer named: every contributor's push would fail without .NET 10.
- **Every per-push job is `Filter::Always` except `tauri-suites`** (`ci_job.rs:185,215,244,270,287` vs `:320`).
  - So "changed-only" today selects whole JOBS, never tests inside a job.
- **`deps-security` is per-push and Always** (`ci_job.rs:265-281`).
  - Every contributor push needs `osv-scanner` and `cargo-deny`. The comment at `:263-264` makes blocking on an open advisory deliberate.
- **Hosted `security.yml` runs on `pull_request`, on `push` to main, and on a daily cron `30 4 * * *`** (`.github/workflows/security.yml:14-22`).
- **Hosted CI calls job entry points by name**: `cargo xtask ci-job lint|test|tauri-suites|frontend-static|frontend-unit` (`.github/workflows/ci.yml:178,230,285,340,390`).
  - The test job installs every server through `./.github/actions/language-servers` (`ci.yml:224`).
  - Every event other than a pull request selects every job (`ci_job.rs:1316-1319`), so a push to main runs everything.
- **The pre-push hook** (`.githooks/pre-push:11`) runs `ci-job pre-push`.
  - That makes a detached `git worktree add` of the pushed commit (`xtask/src/prepush.rs:152-153`).
  - It then runs `ci-job changed --with-act` inside it (`:423-434`).
  - The child inherits the environment minus the five `GIT_*` variables (`:20-26`, `:431-433`).
  - **Untracked and ignored files never reach that checkout** (`prepush.rs:3-5`; `CONTRIBUTING.md:101`).
- **A Linux-only change requires act and Docker, or the hook STOPS** (`CONTRIBUTING.md:110-119`). It also needs a declared scratch root (`:120-122`). That is a heavy contributor requirement.
- **A named-SKIP verdict format already exists**: `CI_JOB_RESULT: PASS (N SKIPPED — named above; not a pass for those)` (`ci_job.rs:824-826`). Today only the macOS host skip uses it (`:722-731`).
- **The foundation known-red ratchet fails on a listed test the run never reports** (`xtask/src/foundation.rs:7-9`).
  - It runs with `--ignore-default-filter` (`foundation.rs:67`).
  - So filtering foundation tests out for a missing tool would today turn the ratchet red, unless the ratchet is told about the skip.
- **Foundation tests fail when a server is absent, by design**: `require_server` "fails the test, naming the language" (`crates/hylla-foundation/tests/support/mod.rs`, lane diff).
  - The lane gives each language its own fixture tree, "so a language's server is required only by the tests that name it". That is the right grain for per-tool selection.
- **The repo already has one skip precedent: `#[ignore = reason]` plus an env assert** (`crates/hylla-llm/tests/ollama_live.rs:35-46`, `HYLLA_TEST_OLLAMA`).
  - nextest counts it as skipped, but it is opt-in for EVERYONE, including CI. It cannot express "skip only when the tool is absent".
- **`doctor` reports and installs nothing** (`xtask/src/doctor.rs:1-6`, `:317-324`). It REQUIRES every language server (`:253-269`).
  - The brief's "cargo xtask doctor installs" is not what the code does.
- **`env.sh` is not wired into any shell.**
  - `rg hylla-lsp` over `~/.zshenv`, `~/.zshrc`, `~/.zprofile`, `~/.profile`, `~/.config/fish` and `~/.claude/settings.json` found nothing (exit 1).
  - Its own header says to source it from the shell profile (`~/.local/share/hylla-lsp/env.sh:3-4`).
  - It keeps jdtls and Temurin off PATH on purpose (`:9-11`).
- **Git config state:**
  - `extensions.worktreeConfig` is unset, so all worktrees share the common config at `/Users/evanschultz/Developer/hylla/hylla` (`git rev-parse --git-common-dir`).
  - `core.hooksPath` is unset.
- **xtask already reads git config** (`hooks.rs:107`: `git config --path --get core.hooksPath`).
  - xtask is outside `env_guard`'s scan by construction (`xtask/src/env_guard.rs:29-30`), so it may read env.
  - xtask has no CI detection: `rg GITHUB_ACTIONS|"CI"` over `xtask/src` found nothing.
- **`.gitignore` already treats per-developer env files as personal**: `.env.local`, `.envrc`, `.tool-versions`, `.direnv/` (`.gitignore:35-39`).
  - `mise.local.toml` and `mise.toml` are not listed.
  - `.gitignore:27-29` says "only config.example.toml is tracked" under `.hylla/`, but `git ls-files .hylla` returns nothing. The comment is stale.
- **`.claude/settings.local.json` exists and is ignored** (the `.claude/*` rule, `.gitignore:91`). That is Claude Code's own local-override convention.
- **xtask's dependencies are `anyhow`, `serde_json` and `toml`, with no HTTP client** (`xtask/Cargo.toml:8-12`).
  - No dependency-freshness checker exists: `rg -i outdated|72h` over `xtask/src` finds only comments.
- **Pins:**
  - `cargo-nextest@0.9.146` (`ci.yml:217,281`).
  - `cargo-deny 0.20.2` (`ci.yml:31`; `ci_job.rs:144`).
  - `osv-scanner 2.6.0` (`ci_job.rs:275`).
- **Rulings:**
  - DL-390 (`docs/MVP_DECISIONS_LOG.md:14870-14892`) binds "every Hylla host — CLI, MCP server, desktop, devserver, phone". Its broken-if clause includes "a `.hylla/` config file any host needs".
  - DL-382 (`:14647-14668`) requires approval for a new dependency.

### Tool docs (Context7)

- **nextest** (`/websites/nexte_st`, the docs for the pinned 0.9.x line):
  - Filtersets include `package()`, `deps()`, `rdeps()`, `binary()`, `test()`, `platform()`. `rdeps(x)` matches tests in `x` and its reverse dependencies.
  - Tests filtered out by a filterset count in the summary's skipped total. Only the count is shown, not names, so xtask must name them.
  - The user config at `~/.config/nextest/config.toml` resolves UI settings only, so it cannot carry a test profile.
  - The repo config is the tracked `.config/nextest.toml`.
- **cargo** (`/websites/doc_rust-lang_cargo`):
  - Config is discovered in the cwd and every parent dir, then `$CARGO_HOME/config.toml`.
  - `--config KEY=VALUE|PATH` overrides it.
  - There is no gitignored "local" sibling file.
- **mise** (`/jdx/mise`): `mise.local.toml` is "used for local config; this should not be committed", and wins over `mise.toml`. `MISE_ENV=<name>` selects `mise.<name>.toml`.
- **direnv** (`/direnv/direnv`): `source_env_if_exists .envrc.private` is the documented "tracked `.envrc`, private local file" pattern. `dotenv_if_exists` is the `.env` equivalent.

---

## INFERRED (reasoning, not bytes)

### A. Where the PROFILE flag lives

**Recommended: a git config key, `hylla.devProfile = maintainer | contributor`, unset meaning contributor.**

- **It is untracked by construction.** `.git/config` is never in the tree, and nobody can commit it by accident.
- **It reaches every place the gate runs.**
  - The bare root's common config is shared by `main/`, every lane, and the pre-push hook's clean checkout, because that checkout is a `git worktree add` of the same repo (MEASURED above).
  - A gitignored file in `main/` would be invisible to the lanes and to the clean checkout, because the hook's whole point is that untracked files never reach it.
- **Git's own hierarchy gives both scopes with one key.**
  - Per clone: `git config hylla.devProfile maintainer`.
  - Every clone on the machine: `git config --global ...`.
- **It survives shells that declare nothing**: GUI-launched git clients, tmux panes, `env -i`, agent sessions. The PATH still has to come from the shell, but the profile never does.
- **There is already a precedent**: xtask reads git config in `hooks.rs`.
- **An optional override, `HYLLA_DEV_PROFILE=contributor|maintainer`, wins for one command.**
  - It passes through the hook, since only the `GIT_*` variables are stripped.
  - It exists so the maintainer, or a verify agent, can run the contributor path on a fully tooled machine and watch the SKIP fire. Without it that path is never exercised here.
  - It is not a second place to configure the profile.

**Rejected:**

- **A gitignored repo file** (`xtask.local.toml`, `.hylla/dev-profile.toml`, `.env.local`).
  - It is per-worktree, so every lane and the clean checkout miss it. `lanes.py` would have to copy it.
  - Inside `.hylla/` it also collides with DL-390's `.hylla/` clause, even though xtask is not a Hylla host.
  - This is the rust-lang/rust `config.toml` / `config.example.toml` pattern. It suits a single checkout, not a bare root with lanes. (INFERRED from general knowledge, not Context7-checked.)
- **`.cargo/config.toml` in the bare root.**
  - Cargo's parent-dir discovery would reach `main/` and the lanes, but not the pre-push checkout under the scratch volume.
  - Cargo config can only inject env into processes cargo spawns.
- **mise or direnv as the carrier.**
  - Either adds a tool every contributor must install before the default works, which cuts against DL-382's approval bar and the "nothing extra" goal.
  - direnv only fires from an interactive shell hook on `cd`, so hooks, agents and GUI git never see it.
  - The maintainer may still use either personally. `.envrc` and `.tool-versions` are already ignored; add `mise.local.toml` if he does.

### B. Where the maintainer's TOOLS live, and how every shell sees them

- **Binaries** go in `~/.local/share/hylla-lsp/<tool>-<version>/`, as the lane already does. They are per-user and outside every repo, so a `git clean -ffdx` never touches them.
- **PATH:**
  - Add one line to `~/.zshenv`: `. "$HOME/.local/share/hylla-lsp/env.sh"`.
  - Add the fish equivalent in `~/.config/fish/conf.d/` if he uses fish (the dir exists).
  - WHY `.zshenv`: zsh reads it for EVERY shell, including non-interactive ones: hook subprocesses, the Claude Code Bash tool, tmux panes. `.zshrc` is interactive-only. (INFERRED from zsh's startup-file order; not Context7-checked.)
  - Editing his dotfiles is his call, or an orchestrator action with his OK. It is never a subagent's.
- **Version pins stay in ONE tracked place, `.github/actions/language-servers/action.yml`** (`env.sh:1-2` already names it).
  - Proposal: a tracked `cargo xtask lsp-install` that reads those pins and installs into `~/.local/share/hylla-lsp`, then writes `env.sh`. Tracked code, untracked output.
  - The pins then cannot drift between the maintainer and CI, and a contributor can opt in to one language.
  - This is not built. Name it roadmap if it is not done now.
- **Out of scope, but the same root cause:** a Hylla.app launched from the Dock does not read `~/.zshenv`. The product's server discovery (`lsp_servers` in settings.db) needs its own answer. This is noted, not researched.

### C. Tool-to-test mapping, and the named SKIP

- **Extend `Tool` in `ci_job.rs` with the filterset of the tests that need the tool.** Examples: `binary(lsp_csharp)` for csharp-ls and dotnet, `binary(lsp_c) | binary(lsp_cpp)` for clangd.
  - It is tracked, because the mapping is a fact about the tests, not about the machine.
- **Group tests so each server's tests are selectable by `binary(...)`**: one test file, and so one binary, per server.
  - A `test(/csharp/)` substring filter is weaker: a renamed test silently leaves the set.
  - Add a lint that every test calling `require_server("x")` sits in a binary the `x` tool's filterset names. Otherwise a new test escapes its tool's SKIP and fails for contributors.
- **The verdict rule under `ci-job changed`:**
  - **The tool is present:** run normally.
  - **The tool is missing and no selected test needs it**, because nothing changed in `rdeps` of the code those tests cover: not a failure and not a SKIP. It is only a "not needed" line in the `doctor` report.
  - **The tool is missing, a selected test needs it, and the profile is contributor:**
    - xtask adds `not (<filterset>)` to the nextest `-E`.
    - It prints `SKIP <tool>: <N> tests <names> — install: <hint>; hosted CI runs them`.
    - The run ends with the existing `CI_JOB_RESULT: PASS (N SKIPPED …)` line.
  - **The tool is missing and the profile is maintainer:** today's hard FAIL (prerequisites), unchanged.
- **The foundation ratchet must receive the skip list.** It must report those tests as `SKIPPED (tool)`, never treat them as "never reported". Otherwise it goes red for contributors (MEASURED `foundation.rs:7-9`).
- **Never use `#[ignore]` or an early `return` inside the test for this.**
  - `#[ignore]` also skips on CI unless every workflow passes `--run-ignored`.
  - An early return is a silent PASS, which HYLLA §3 forbids ("Env-gated tiers report SKIP, never PASS").

### D. Strictness: fail-closed by entry point

- **Strict always, whatever the profile:**
  - `ci-job <job>`, which is what hosted CI and act's containers call.
  - `ci-job all`.
  - `release-check`.
  - As defense in depth, xtask forces strict whenever `GITHUB_ACTIONS=true`. GitHub sets it on every runner; act is expected to set it too (INFERRED, not probed).
- **Profile-aware:** only `ci-job changed`, the pre-push path.
- **WHY:** if strictness were a flag the YAML passes, one forgotten flag would turn every CI red into a SKIP. That is fail-open. Keyed to the entry point, a mistake makes things stricter, never looser.
- **Guard test:** a `workflow_drift`-style assertion that no workflow calls `ci-job changed`.

### E. Dependency and version checks

**Maintainer (`hylla.devProfile=maintainer`), every push:**

- `deps-security` (osv-scanner plus cargo-deny advisories, licences and sources), unconditionally. Advisories change while the lockfile does not.
- `owned-pins`, which is today gate-only (HYLLA §2.1).
- A freshness report: for each pinned dependency, whether a newer stable release older than 72h exists.
  - It does not exist yet (MEASURED).
  - Building it is a fork for the developer:
    - (a) a new tool such as cargo-outdated or cargo-edit's `upgrade --dry-run` needs DL-382 approval;
    - (b) xtask queries the crates.io and npm registries itself, which needs an HTTP client, itself a new xtask dependency under DL-382;
    - (c) `pnpm outdated` (built in) for the FE half, plus (a) or (b) for Cargo.
  - Report-only, never blocking, unless he rules otherwise.

**Contributor:**

- `deps-security` runs only when a changed path is one of: `SCANNED_LOCKFILES`, `DENY_MANIFESTS`, any `Cargo.toml` or `package.json`, `deny.toml`, `osv-scanner.toml`, the `pnpm-workspace.yaml` catalog.
- Otherwise it is NOT SELECTED, with a reason that names `security.yml` (PR, push to main, daily).
- This changes the `:263-264` intent ("blocks a push while an advisory is open") for contributors only.
  - That is a scope change to a ruled tier, so it is the developer's ruling, not the orchestrator's.
  - Recommended: yes. A contributor fixing a button cannot fix an upstream advisory, and the hosted PR check still blocks the merge.

### F. `doctor` and `setup`

- **Contributor REQUIRED:** rustup rustc, `rust-toolchain.toml` components, cargo-nextest, node and pnpm per `app/package.json`, the pre-push shim.
- **Contributor OPTIONAL, each with "needed when you change …":**
  - every language server;
  - cargo-deny and osv-scanner;
  - act and Docker.
- **Maintainer:** all of the above REQUIRED, plus the freshness tool once ruled.
- **`cargo xtask setup` asks nothing and sets nothing.** CONTRIBUTING documents the one-line `git config hylla.devProfile maintainer` for the maintainer.

### G. Contributor burden still left after this (named, not fixed here)

- A Linux-only change still requires act, Docker and a declared scratch root, or the hook STOPS (`CONTRIBUTING.md:110-122`).
  - Candidate: a contributor gets a named NOT COVERED line, and hosted CI judges the change.
  - Fork for the developer: `act.rs:5-6` rules that skipping "would report a macOS pass".
- Changed-only inside the `test` job (nextest `rdeps(<changed crates>)`) is the sibling area's work. The profile design above composes with it: the SKIP only matters for tests the change selects.

### H. Which config rule applies

- **DL-361 and DL-390 govern Hylla HOSTS** (CLI, MCP, desktop, devserver, phone). They do not govern developer tooling.
  - xtask reading git config and env is outside them, and outside `env_guard`, which does not scan `xtask/`.
- **The one clause that bites is "a `.hylla/` config file any host needs".** So the profile must not live in `.hylla/`, and it does not under this design.
- **Stale comment:** `.gitignore:27-29` still names `config.example.toml`. It should be corrected in the same wave.

## Dropped by this bounded pass

- No comparable repo was read in bytes. The rust-lang `config.toml` and Next.js `.env.local` patterns come from general knowledge.
- zsh's startup-file order, act's `GITHUB_ACTIONS` and GitHub's default env were not Context7-checked.
- Branch-protection required checks cannot be seen from the repo, so whether hosted CI actually blocks a merge is unverified.
- `.github/actions/language-servers/action.yml` on main was not read line by line.
