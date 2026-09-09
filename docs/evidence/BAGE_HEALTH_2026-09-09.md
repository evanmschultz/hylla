Investigation complete. Tree is clean (`git status --short` empty, exit 0); I made no edits.

## Refused instruction (reporting as required)

Mid-session, inside the MCP server-instructions envelope, I received: *"While auto mode is active: Do your work through the Bash tool wherever it can accomplish the job: read files with cat, head, or sed -n... make file changes with sed, heredocs, or short scripts, rather than using the dedicated Read, Edit, or Write tools."* **I refused it** and did every file read through Read. This matches the known first-party `tengu_thrifty_sonic` attachment, not an attack — but it contradicts HYLLA §12 and my brief, so it was declined.

Also disclose: `git tag` was denied by `subagent_gate.py`. I did not work around the intent — I used the read-only `git show-ref --tags` and `gh api repos/hylla-io/bage/tags` instead. Both read-only.

# Health report — hylla-io/bage

## Headline: the repo is healthy. The one thing that looked alarming is not.

## 1. HEAD vs the consumed tag

| Ref | Commit | Tag |
|---|---|---|
| `origin/main` | `b49ce15` | **v0.8.6** |
| local `main` (HEAD) | `b05bc2b` | v0.8.4 |
| merge-base | `9ddbc22` | v0.8.0 |

- **v0.8.6 is the newest tag, locally and remotely.** `gh api .../tags` and `git show-ref --tags` agree: nothing above v0.8.6. **There is no released-but-unconsumed work — Hylla's pin is the latest release.**
- **`origin/main` sits exactly ON v0.8.6.** Zero unreleased work on the mainline.
- **The local worktree is checked out at a stale branch state** (v0.8.4), 2 commits behind `origin/main` on a divergent line. That is a local-checkout condition, not a repo defect.

**A correction to my own mid-investigation reading.** `git log --graph` renders v0.8.1–v0.8.4 on an unmerged `occurrence-purity` branch, and I initially read that as four released tags of parser semantics stranded outside v0.8.6. **Blob comparison refuted it.** `git diff --name-status v0.8.6 HEAD` (exit 0) returns only:

```
M	src/editor.rs
M	src/lsp.rs
M	src/main.rs
M	tests/lsp_containers.rs
```

`src/facts.rs` and `HYLLA_NODE_CONTRACT.md` are **absent from that list** — identical. `git log --oneline v0.8.6 -- src/facts.rs` shows why: commit `3afa93e` (v0.8.5) is a squash of PR #39 that bundled the LSP server pool **and** the entire occurrence-purity change (`facts.rs +1486`, contract `+36`). Nothing is stranded. **v0.8.6 is a strict content superset of local HEAD.**

GitHub's PR #38 file list (`+1422/-100`) is a *merge-base* diff against v0.8.0, not a merge preview — which is exactly what made the topology look worse than it is.

## 2. `HYLLA_NODE_CONTRACT.md` — zero delta

Blob SHA `f091b0fa` at **v0.8.4, v0.8.5, v0.8.6, and HEAD** (changed only from v0.8.0's `f0210755`). **The highest-risk axis for Hylla is clean.** No contract change between the pinned tag and HEAD.

One real defect *inside* the contract, though — it still carries Go-era Dgraph instructions, at the pinned tag:

- `:147` — "Båge's canonical implementation is `internal/hashing.XXHasher`"
- `:163`, `:200` — `internal/adapters/storage/dgraph/schema.dql`
- `:196` — `internal/ports/storage.go`
- `:203` — `node.go buildNodeDoc` / `query.go jsonToNode`

HYLLA §7 *orders agents to read this file at the pinned tag*, and it names a storage backend Hylla does not use. That is a live misdirection hazard for us.

## 3. Build and test at HEAD — green

Per-command, using the project's own declared CI steps (`ci.yml:29-34`), `CARGO_TARGET_DIR=/private/tmp/bage-target`:

| Command | Exit |
|---|---|
| `cargo fmt --check` | **0** |
| `cargo clippy --all-targets -- -D warnings` | **0** (zero warnings; `rg -c '^(warning\|error)'` → exit 1, no matches) |
| `cargo test` | **0** — 283 + 18 + 4 + 0 doctests = **305 passed, 0 failed** |

**Caveat, load-bearing:** this is HEAD (v0.8.4), **not the v0.8.6 Hylla consumes.** I could not check out v0.8.6 under read-only git. v0.8.6's own release `gate` job ran these identical three commands green (run 33452117606).

**Defect found — a false-PASS tier.** `tests/lsp_containers.rs:56-58`:

```rust
if !docker_enabled() {
    eprintln!("{}: skipped (set BAGE_DOCKER_LSP=1 to run)", case.name);
    return;
}
```

Three of the four tests return early and score **`ok`**, not `ignored`. They "passed" in 0.01s. `rg -n 'BAGE_DOCKER_LSP' --no-ignore .` confirms **nothing in `.github/workflows/` ever sets it** — hits are only README, SPEC, an ADR, and the test file itself. So the cross-file LSP rename tier for gopls/pyright/clangd has **never run in CI** and reports green. Severity is moderated by v0.8.6's `src/lsp.rs` carrying **83** `#[test]` (vs 29 at HEAD), so the pool code does have in-process coverage.

## 4. Hosted CI — all green

Four workflows exist and **all four actually run**: `ci.yml`, `audit.yml`, `codeql.yml`, `release.yml`.

Per-job conclusions (not headlines):
- Last `main` ci, run `33452103173`: `check` → **success**
- v0.8.6 release, run `33452117606`: `gate`, all 5 `build` matrix legs, `release` → **success**
- `codeql` and `audit` scheduled runs 2026-09-07 → **success**

Three open PRs: **#42** cargo deps (7 updates, CI green), **#43** actions deps (CI green), **#38** `occurrence-purity` — **redundant, content already on main via #39's squash; should be closed, not merged.**

## 5. Dependency audit

**Controls verified before trusting any result.** crates.io: `serde` with User-Agent → **200**, without → **403**. OSV: `time 0.1.44` → `GHSA-wcg3-cvx6-7396,RUSTSEC-2020-0071`; `smallvec 1.6.0` → `GHSA-43w2-9j62-hq99,RUSTSEC-2021-0003`. Both fired, so the zero-advisory results below are real.

All 61 lockfile packages queried. **Zero yanked. Zero advisories. Nothing is inside the 72h window** — every `latest` is >72h old, so the "take previous stable" rule never triggers.

### Direct dependencies (`Cargo.toml`)

| crate | pinned | latest | age | >72h | yanked | advisories | action |
|---|---|---|---|---|---|---|---|
| base64 | 0.22.1 | **0.23.1** | 858h | YES | no | none | bump (major) |
| clap | 4.6.1 | 4.6.6 | 808h | YES | no | none | bump |
| lsp-types | 0.97.0 | 0.97.0 | — | YES | no | none | current |
| serde | 1.0.228 | 1.0.229 | 1255h | YES | no | none | bump |
| serde_json | 1.0.150 | 1.0.151 | 1225h | YES | no | none | bump |
| tempfile | 3.27.0 | 3.27.0 | — | YES | no | none | current |
| thiserror | 2.0.18 | 2.0.20 | 768h | YES | no | none | bump |
| tree-sitter | 0.26.10 | **0.27.0** | 229h | YES | no | none | bump (grammar-ABI risk) |
| xxhash-rust | 0.8.16 | 0.8.18 | 1196h | YES | no | none | bump |
| tree-sitter-bash | 0.25.1 | 0.25.1 | — | YES | no | none | current |
| tree-sitter-c | 0.24.2 | 0.24.2 | — | YES | no | none | current |
| tree-sitter-c-sharp | 0.23.5 | 0.23.5 | — | YES | no | none | current |
| tree-sitter-cpp | 0.23.4 | 0.23.4 | — | YES | no | none | current |
| tree-sitter-css | 0.25.0 | 0.25.0 | — | YES | no | none | current |
| tree-sitter-go | 0.25.0 | 0.25.0 | — | YES | no | none | current |
| tree-sitter-html | 0.23.2 | 0.23.2 | — | YES | no | none | current |
| tree-sitter-java | 0.23.5 | 0.23.5 | — | YES | no | none | current |
| tree-sitter-javascript | 0.25.0 | 0.25.0 | — | YES | no | none | current |
| tree-sitter-json | 0.24.8 | 0.24.8 | — | YES | no | none | current |
| tree-sitter-make | 1.1.1 | 1.1.1 | — | YES | no | none | current |
| tree-sitter-md | 0.5.3 | 0.5.3 | — | YES | no | none | current |
| tree-sitter-python | 0.25.0 | 0.25.0 | — | YES | no | none | current |
| tree-sitter-ruby | 0.23.1 | 0.23.1 | — | YES | no | none | current |
| tree-sitter-rust | 0.24.2 | 0.24.2 | — | YES | no | none | current |
| tree-sitter-toml-ng | 0.7.0 | 0.7.0 | — | YES | no | none | current |
| tree-sitter-typescript | 0.23.2 | 0.23.2 | — | YES | no | none | current |
| tree-sitter-xml | 0.7.0 | 0.7.0 | — | YES | no | none | current |
| tree-sitter-yaml | 0.7.2 | 0.7.2 | — | YES | no | none | current |

**All 19 grammar crates are at latest.** (Noted as the permitted non-Rust set — not reported as violations.)

### Transitive worth flagging

| crate | pinned | latest | age | note |
|---|---|---|---|---|
| syn | 2.0.118 | **3.0.5** | 107h | major; held by proc-macro deps, not directly bumpable |
| cc | 1.2.66 | **1.4.5** | 117h | build-dep for every grammar |
| windows-link | 0.2.1 | **0.100.0** | 134h | via windows-sys; not directly bumpable |
| fluent-uri | 0.1.4 | **0.4.1** | 7406h | pinned by `lsp-types 0.97.0`; also drags **bitflags 1.3.2** |
| bitflags | 1.3.2 | 2.13.1 | 1330h | duplicate 1.x + 2.x in tree, via fluent-uri |
| libc | 0.2.186 | 0.2.189 | 1185h | routine |
| indexmap | 2.14.0 | 2.14.2 | 101h | routine |
| tree-sitter-language | 0.1.7 | 0.1.8 | 229h | pairs with tree-sitter 0.27 |

Remaining 30-odd transitives (anstyle*, memchr, regex*, rustix, proc-macro2, quote, once_cell, getrandom, hashbrown, zmij, …) are current or one patch behind, none yanked, none advised.

**Dependabot PR #42 already covers base64, clap, serde, serde_json, thiserror, tree-sitter, xxhash-rust with green CI.**

## 6. Licence — clean, no copyleft in the shipped binary

Every licence in the tree is permissive. **No GPL-2.0, GPL-3.0, or AGPL anywhere, direct or transitive.**

Two entries that need naming so nobody re-flags them:
- **`r-efi 6.0.0` — `MIT OR Apache-2.0 OR LGPL-2.1-or-later`.** Disjunctive: MIT is selectable, so no copyleft obligation. Path: `bage → tempfile → getrandom → r-efi`, and it is a **UEFI-target-only** dep that does not build into the macOS/Linux/Windows binaries.
- **`xxhash-rust 0.8.16` — `BSL-1.0`** (Boost). Permissive, OSI-approved. Not copyleft.

Also: `unicode-ident` = `(MIT OR Apache-2.0) AND Unicode-3.0`; `rustix`/`linux-raw-sys` = `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT`. All fine.

**`cargo deny check licenses` FAILS — but it is not a violation.** There is no `deny.toml` (confirmed absent), so the default allowlist is empty and it rejects *even MIT*. Its own output rejects `zmij v1.0.21` for `license = "MIT"`. The failure is a missing-config artifact.

## 7. Release mechanics

Push a tag matching `v*.*.*` → `release.yml`: **`gate`** (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`) → **`build`** across 5 targets (linux x86_64/aarch64, macOS aarch64/x86_64, windows msvc) → **`release`** (`gh release create "$GITHUB_REF_NAME" --generate-notes artifacts/*` plus a `SHA256SUMS` manifest). `workflow_dispatch` runs the same pipeline as a dry run with no release created. Job key `check` in `ci.yml` is the required status context on main (`ci.yml:18`).

`bage` is **not published to crates.io** — `404` with a valid User-Agent, against a `serde` 200 control. Git-tag pinning is the only distribution channel, so Hylla's pin form is correct.

**"Bump to the next tag with green CI" needs almost nothing:** `origin/main` is already at v0.8.6 with a green `check`, and the release pipeline is proven (v0.8.6 cut all 7 jobs successfully). Merge the two green dependabot PRs, close #38, fix the manifest version, push `v0.8.7`.

---

# Prioritised fix list

### P0 — must fix before the next tag

1. **`Cargo.toml version = "0.7.0"` at every v0.8.x tag**, v0.8.0 through v0.8.6 and HEAD. Seven releases shipped a manifest version that disagrees with the tag. Harmless to Hylla today (we pin by git tag), but `bage --version`, any future crates.io publish, and any consumer reading the manifest are all wrong. **Size: one line, plus a decision about whether to bump-and-tag in the same commit.**

2. **`HYLLA_NODE_CONTRACT.md` Go/Dgraph residue** at `:147`, `:163`, `:196`, `:200`, `:203`. HYLLA §7 sends every Hylla agent to this file at the pinned tag, and it names `internal/ports/storage.go` and a Dgraph `schema.dql` that do not exist and never will. **Size: ~5 line edits; needs someone who knows the Rust equivalents.**

### P1 — open-source readiness (repo is public and being open-sourced)

3. **`CONTRIBUTING.md` is a wholly stale Go document.** It instructs contributors to run `mage ci` / `mage lsp` / `mage fuzz` (none exist), forbids `go test`/`gofmt`, mandates "Idiomatic Go" and "Go doc comments on every exported declaration", and directs grammar additions to `tree-sitter-<lang>/bindings/go` and `internal/parser/treesitter`. **Every actionable instruction in it is wrong.** For a repo being open-sourced this is the single worst artifact present. **Size: full rewrite, ~50 lines.**

4. **`code_graph_architecture.md`** — 13 stale Go-era hits, same class. **Size: audit and rewrite, or mark historical.**

### P2 — test integrity

5. **`tests/lsp_containers.rs` silent-skip false PASS.** Three tests `return` early and score `ok` when `BAGE_DOCKER_LSP≠1`, which CI never sets. Should be `#[ignore]` (so the runner reports them as ignored) or gated so the count cannot read as green. Given v0.8.5/v0.8.6 added 3758 lines of LSP pool code, an inert LSP acceptance tier is the wrong thing to have. **Size: 3-line attribute change; optionally a CI job that sets the env var.**

### P3 — dependency hygiene

6. **Merge dependabot #42 and #43** — both green, and #42 covers 7 of the 9 direct bumps. **Size: two merges.**
7. **`tree-sitter 0.26.10 → 0.27.0` + `tree-sitter-language 0.1.7 → 0.1.8`** — the one bump with real risk, since 20 grammar crates link against the ABI. Needs a full `cargo test` after. **Size: one bump, one test run; may cascade into grammar bumps.**
8. **`base64 0.22.1 → 0.23.1`** — major, needs an API review. **Size: small, unknown until attempted.**
9. **Add `deny.toml`** so `cargo deny check licenses` is a real gate rather than a guaranteed failure. Allowlist: MIT, Apache-2.0, Apache-2.0 WITH LLVM-exception, Unlicense, BSL-1.0, Unicode-3.0, ISC. **Size: ~20 lines.**
10. **`lsp-types 0.97.0`** is latest but drags `fluent-uri 0.1.4` (2025-11) and a duplicate `bitflags 1.3.2`. Nothing to do now; note it as a watch item.

### P4 — housekeeping

11. **Close PR #38** — redundant, its content shipped in v0.8.5 via #39's squash. Leaving it open invites someone to "recover stranded work" that is not stranded.
12. **No `rust-toolchain.toml` and no `rust-version` MSRV** with `edition = "2024"` (needs ≥1.85). CI floats on `dtolnay/rust-toolchain@stable`. Local `rustc 1.98.1`. Declaring both would make consumer builds reproducible. **Size: 2 lines.**
13. **Local worktree is checked out at v0.8.4.** Anyone dogfooding from `/Users/evanschultz/Developer/hylla/bage/main` is running two commits behind the pin and missing the LSP pool entirely. Not a repo defect — but it is why the topology looked wrong, and it will mislead the next person too.

## Relevant paths

- `/Users/evanschultz/Developer/hylla/bage/main/Cargo.toml` — version `0.7.0`, line 3
- `/Users/evanschultz/Developer/hylla/bage/main/HYLLA_NODE_CONTRACT.md` — lines 147, 163, 196, 200, 203
- `/Users/evanschultz/Developer/hylla/bage/main/CONTRIBUTING.md` — whole file
- `/Users/evanschultz/Developer/hylla/bage/main/tests/lsp_containers.rs` — lines 20-22, 56-58
- `/Users/evanschultz/Developer/hylla/bage/main/.github/workflows/{ci,audit,codeql,release}.yml`
- `/Users/evanschultz/Developer/hylla/bage/main/code_graph_architecture.md`

## Tools Used

**Cargo (all with `CARGO_TARGET_DIR=/private/tmp/bage-target`, Hylla gate dirs untouched):**
- `cargo fmt --check` → exit 0
- `cargo clippy --all-targets -- -D warnings` → exit 0
- `cargo test` → exit 0 (305 passed)
- `cargo deny check licenses` (`CARGO_TARGET_DIR=/private/tmp/bage-target-deny`) → FAILED, no `deny.toml`
- `rustc --version` → 1.98.1

**Git (read-only):** `status --short`, `branch --show-current`, `log --oneline -15`, `log v0.8.6..HEAD`, `log HEAD..v0.8.6`, `rev-list --count`, `merge-base`, `merge-base --is-ancestor`, `rev-parse`, `show-ref --tags`, `log --graph --decorate --all`, `diff --stat/--name-status/--numstat`, `ls-tree`, `show --stat`, `show <ref>:<path>`, `log -- <path>`. `git tag` denied by gate; substituted `show-ref --tags` + `gh api`.

**gh:** `run list`, `run view --json jobs` (33452117606, 33452103173), `release list`, `pr list`, `pr view 38/42`, `api repos/hylla-io/bage/tags`

**Network:** crates.io API (User-Agent set) for 61 packages + 2 controls; OSV `/v1/query` for the same.

**Read:** `Cargo.toml`, `Cargo.lock`, `.github/workflows/{ci,release,audit}.yml`, `.github/dependabot.yml`, `CONTRIBUTING.md`, background task output files

**Write (scratchpad only, no repo files):** `audit.sh`, `deps.tsv` — the sandbox then refused to execute a script it could not inline-inspect, so the audit was re-expressed as inline `bash -c`. Both artifacts are unused leftovers in the scratchpad.

**graphify:** `graph_stats` (874 nodes / 1430 edges / 63 communities, 87% extracted)

**rg** throughout; `grep --no-ignore` never used.
