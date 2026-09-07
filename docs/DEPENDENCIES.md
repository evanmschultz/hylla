# Hylla — Verified Dependency Pins (Rust rewrite)

> All versions below were confirmed via LIVE fetch (crates.io JSON API, npm registry, GitHub
> releases, docs.rs) on **2026-07-07** (rustc + bage rows re-verified **2026-07-10**). Per the always-latest-STABLE policy: these are the latest
> STABLE releases; pre-releases are excluded. **Re-verify before pinning if consumed later** — the
> Rust stable toolchain in particular bumps ~every 6 weeks. Never infer a version from memory.

## Toolchain

| Item | Pin | Notes |
|---|---|---|
| rustc (stable) | **1.98.0** | released 2026-08-18, verified 2026-08-31 against both installed toolchains. `rust-toolchain.toml` floats `channel = "stable"` ✓. Homebrew rustc and rustup stable both report `1.98.0 (88d9e12ae 2026-08-18)`, so there is no version skew today; coverage must STILL put `/Users/evanschultz/.cargo/bin` first, because `llvm-tools-preview` ships per-installation and matching versions do not mean a matching toolchain |
| edition | **2024** | stabilized in 1.85.0; `edition = "2024"` |

## Core + tooling

| Crate | Pin | Notes |
|---|---|---|
| tokio | 1.52.3 | async runtime |
| serde | 1.0.228 | `features = ["derive"]` |
| serde_json | 1.0.150 | |
| thiserror | 2.0.18 | v2 line (typed lib errors) |
| anyhow | 1.0.103 | bin edges only |
| clap | 4.6.1 | `features = ["derive"]` |
| tracing | 0.1.44 | + tracing-subscriber 0.3.23 (`env-filter`) |
| log | 0.4.33 | DEV-DEP of `hylla-log` only, declared bare `0.4` and resolved by `Cargo.lock`; the log-bridge tests assert the `log`→`tracing` seam's exact refusal text. Not a shipped-binary dependency in its own right (tracing pulls it transitively) |
| reqwest | 0.13.4 | **0.13 line** (past the familiar 0.12) — check feature/middleware changes |
| sha2 | 0.11.0 | **fresh breaking bump** over 0.10 — verify RustCrypto Digest traits on first use |
| xxhash-rust | 0.8.16 | enable `xxh3` feature; **xxHash64** is the bage region-anchor hash |
| ignore | 0.4.27 | ripgrep's walker |
| csv | 1.4.0 | Retraction-Watch daily-CSV parser (Wt2c1). Verified 2026-07-14: crates.io newest stable, released 2025-10-17 (well past 72h-age floor), not yanked, zero RUSTSEC advisories (no crates/csv dir in advisory-db), BurntSushi canonical parser (DL-33 OQ4) |
| toml | 1.1.2 | crates.io shows `1.1.2+spec-1.1.0`; pin `"1.1.2"`. **1.x line** (past 0.8). Re-verified 2026-09-04 via the crates.io API: `MIT OR Apache-2.0`, not yanked, MSRV 1.85 (workspace MSRV 1.90). Zero advisories: OSV `crates.io/toml` returns 0 with `time@0.1.44` → RUSTSEC-2020-0071 as the positive control, and rustsec/advisory-db has no `crates/toml` directory (918-entry listing). It is the version cargo 1.98 pins (`rust-lang/cargo@rust-1.98.0/Cargo.toml:115`), and `toml::de::DeTable::parse` is cargo's own manifest DOM (`src/cargo/util/toml/mod.rs:171`); `xtask`'s `test_doubles_guard` consumes it via `toml.workspace = true` so the guard's grammar is Cargo's by construction. Latest stable at check time was 1.1.5 (2026-09-02), held back by the §2 72h floor; re-evaluate when 1.1.5 clears 72h or at the next dependency-audit wave. |
| camino | 1.2.4 | Utf8PathBuf |
| insta | 1.48.0 | snapshot tests (+ cargo-insta) |
| cargo-nextest | 0.9.140 | test runner (install-action) |
| cargo-llvm-cov | 0.8.7 | coverage (70% floor) |
| cargo-dist (`dist`) | 0.32.0 | release; CLI renamed to `dist` but crate/repo remain `cargo-dist`. The bare `dist` crate on crates.io is a 0.0.0 placeholder — do NOT use it |

## Storage + search

| Crate | Pin | Notes |
|---|---|---|
| **libsql** | 0.9.30 | **Embedded SQLite-fork, production-ready.** `default-features=false, features=["core"]` → in-process, no server/container. FTS5 (bundled SQLite) + native vector (`F32_BLOB` + `vector_top_k`). **In-process-testable with NO Docker** — the fast test tier. Newest overall is pre-release 0.10.0-pre.4 (excluded by policy) |
| ~~turso~~ | 0.6.1 | **NOT a dependency** — evaluated, not adopted. The Rust SQLite rewrite (ex-"Limbo", renamed 2024). Native vector + tantivy FTS, in-process — but **still BETA**, not production-ready. Acceptable for experiments, risky for the storage core today |
| ~~limbo~~ | 0.0.22 | **NOT a dependency** — superseded by `turso`; do not use |
| ~~tantivy~~ | 0.26.1 | **NOT a dependency** — pure-Rust keyword/FTS, in-process (also what turso uses). Historical row, retained so the evaluation is not repeated |
| ~~usearch~~ | 2.25.3 | **NOT a dependency** — mature C++-backed HNSW vector index (FFI). Historical row |
| ~~hnsw_rs~~ | 0.3.4 | **NOT a dependency** — pure-Rust ANN (no FFI) alternative. Historical row |

## Parsing + docs

| Crate | Pin | Notes |
|---|---|---|
| **bage** (`hylla-io/bage`) | **0.8.6** (`tag = "v0.8.6"` = commit b49ce15 on `main`, OUR first-party crate — 72h rule N/A; v0.8.0 = 13-round adversarial QA + PR #37 MERGED; v0.8.1 BF1 occurrence purity; v0.8.2 BF2 import placement scoping; v0.8.3 BF3 definition-name drop (SIX occurrence drop-classes); v0.8.4 BF4 export-fact completeness (restricted-vis/brace-group-leaf/glob/bare-module/{self}/pub-extern-crate rows for re-export coexistence detection), 305 tests green; v0.8.5 adds the PUBLIC TYPED LSP QUERY SURFACE (`definition`, `type_definition`, `prepare_call_hierarchy`, `outgoing_calls`, `position_at`) plus the persistent `LspPool` from PR #39, squash-merged; the raw `call`/`notify` transport stays PRIVATE by design so callers cannot invent request shapes. 332 tests green, fmt+clippy clean; v0.8.6 adds `await_ready` and a typed `ReadyDeadline` after an executed probe refuted the client contract — empty and not-ready were INDISTINGUISHABLE ON THE WIRE, the query deadline never fired across ~25 sessions, and absence of a `$/progress` token is not a valid readiness signal, so a readiness gate is mandatory for any caller reading results. 359 tests green. **PR #38's content already shipped in v0.8.4 — verified by `git merge-base --is-ancestor`; the open PR is stale, not pending.** — tags carry objects, cargo resolves) | git dep; edition 2024; single crate `bage`; tree-sitter 0.26.10. Matches `Cargo.toml` pin (v0.8.6). **Node contract §8/§8b-§8d + audit table + occurrence drop-classes + import-scoping + export-fact rules in `HYLLA_NODE_CONTRACT.md`**. **⚠ VERSION-STRING SKEW, verified 2026-08-09: bage's own `Cargo.toml` and README still say `0.7.0` at tag `v0.8.6`, and the built binary prints `bage 0.7.0` — the crate version was never bumped for v0.8.0-v0.8.6. Resolve bage by TAG, never by its self-reported version.** **Grammar count: 19 grammar crates (`tree-sitter-typescript` supplies two languages) = 20 grammars; `Lang::ALL` = 21 variants incl. the grammar-free `Text` fallback.** |
| tree-sitter (core) | 0.26.10 | Rust runtime bindings (ABI 14 & 15) |
| tree-sitter-rust | 0.24.2 | |
| tree-sitter-go | 0.25.0 | |
| tree-sitter-python | 0.25.0 | |
| tree-sitter-javascript | 0.25.0 | |
| tree-sitter-typescript | 0.23.2 | version-skewed (0.23.x); TSX + TS |
| tree-sitter-c | 0.24.2 | |
| tree-sitter-cpp | 0.23.4 | |
| tree-sitter-java | 0.23.5 | |
| tree-sitter-ruby | 0.23.1 | oldest of the maintained set |
| tree-sitter-bash | 0.25.1 | |
| tree-sitter-json | 0.24.8 | |
| tree-sitter-toml-ng | 0.7.0 | **use this** (maintained fork); original tree-sitter-toml 0.20.0 is unmaintained |
| tree-sitter-html | 0.23.2 | |
| tree-sitter-css | 0.25.0 | |
| tree-sitter-md | 0.5.3 | MDeiml block/inline split |
| tree-sitter-yaml | 0.7.2 | |
| **pdfium-render** | 0.9.2 | **binding only — ships NO native lib.** Runtime dynamic-bind (default via `libloading`) to a per-platform pdfium |
| pdfium-binaries (bblanchon) | chromium/7934 (PDFium 152.0.7934.0) | native lib source; per-platform `.tgz` (linux/mac/win/musl/wasm). An xtask step downloads the right asset per target triple; load at runtime |
| **lopdf** | **0.44.0** (`crates/hylla-doc/Cargo.toml:24`) | **SHIPPED production dep** — the pure-Rust structural pre-parse gate that runs BEFORE pdfium (`crates/hylla-doc/src/gate.rs`, SPEC §12.24 / DEFERRED RM22). **NOT a pdfium fallback; BOTH run.** **⚠ HARD SECURITY FLOOR: `>= 0.42.0`. NEVER downgrade below it.** RUSTSEC-2026-0187 is a SIGABRT reachable from a ~21 KB crafted file that `catch_unwind` CANNOT contain — it aborts the process, so the gate's own unwind guard is no defence. The gate is the FIRST thing an untrusted PDF touches (HYLLA §1 trust boundary), which makes this the worst place in the tree to regress. 0.44.0 is clear; the floor is recorded because the pin alone does not stop a future downgrade. **Re-evaluation trigger (event-based):** any pdfium-render major bump, any new `PdfGateError` variant, or any advisory naming lopdf |
| ~~pdf-extract / pdf~~ | 0.12.0 / 0.10.0 | **NOT dependencies** — evaluated 2026-07-07, never adopted. Historical row, retained so the evaluation is not repeated |

## MCP + FE

| Item | Pin | Notes |
|---|---|---|
| **rmcp** | 2.1.0 | official Rust MCP SDK; `features=["server"]`, stdio transport supported. **The repo README's `0.16.0` snippet is STALE — pin 2.1.** ⚠ **A FULL MAJOR BEHIND: latest stable is 3.1.4** (2026-08-20, unyanked, MSRV 1.88, zero OSV advisories on a check with a positive control). **The 3.x "stateless" rework is Streamable-HTTP and client-lifecycle and does NOT apply to us — we are stdio on `serve()`, which 3.0 preserves.** What DOES hit us is MRTR: `ServerHandler::call_tool` returns MRTR-aware enums and we HAND-WRITE `call_tool` (`crates/hylla-mcp/src/lib.rs`). Blast radius 24 files referencing rmcp, of which 19 are in `hylla-mcp` and 5 in `hylla-harness`/`hylla-cli`; 38 `#[tool(` sites. **`lagom` carries ZERO rmcp — no lockstep upgrade needed.** Re-evaluation trigger: before the upgrade droplet dispatches, re-verify 3.1.4 is still latest and still unyanked |
| tauri | 2.11.5 | + tauri-build 2.6.3 (versions independently) |
| @tauri-apps/api | 2.11.1 | frontend IPC |
| @tauri-apps/cli | 2.11.2 | `app/package.json:123` `^2.11.2`, resolved `app/pnpm-lock.yaml:2861` |
| ~~solid-js~~ | ~~1.9.14~~ | SUPERSEDED: FE = React 19 terax fork (dev ruling 2026-07-12); Solid rows historical |
| vite | 8.0.16 | `app/package.json:138` `^8.0.16`, resolved `app/pnpm-lock.yaml:5679`. Vite 8 major. UNVERIFIABLE-OFFLINE whether 8.0.16 is still latest stable — settles with an npm `dist-tags` fetch |
| typescript | 6.0.3 | TS 6.0 line — pinned for the Solid FE; re-verify vs app/ terax toolchain before relying on it |
| @playwright/test | 1.61.1 | drives a browser, NOT the Tauri WebView (see e2e note) |
| tauri-driver | 2.0.6 | **NOT INSTALLED** — a planned pin for the blessed Linux e2e path; no manifest in this tree declares it (`app/package.json`, `app/pnpm-lock.yaml`, `Cargo.lock` and `.github/` all lack it). WebDriver proxy for real Tauri e2e |
| **@cosmos.gl/graph** | **3.3.0** | **Ruled FE3 renderer; installed and exact-pinned. FE3b proof is pushed/CI-green under DL-108/109; DL-110/DL-111 retain exact timing as a measured goal/regression signal, not an MVP, merge, or capability veto.** |
| sigma | 3.0.3 | Superseded renderer; still installed only until FE3d removes it |
| graphology | 0.26.0 | Retained semantic graph authority for `toGraphology`/`useFold`; Cosmos consumes its typed-array projection |
| ~~@cosmograph/cosmos~~ | ~~1.3.0~~ | Deprecated predecessor; ruled out — do not use |
| d3-force | 3.0.0 | Historical CPU-layout candidate; not a direct installed dependency |
| **jsdom** | **30.0.1** | **DEV-ONLY.** DOM environment for the `PT-W15` component-render harness, ruled by DL-268. MIT. Released 2026-07-29 (past the 72h floor, which `app/pnpm-workspace.yaml`'s `minimumReleaseAge: 4320` also enforces mechanically). **ZERO OSV advisories ever**, established against a passing positive control. Not deprecated. Activated per-file via a `// @vitest-environment jsdom` docblock — **NEVER a global `test.environment`**. ⚠ requires node `^22.22.2 \|\| ^24.15.0 \|\| >=26.0.0` while `app/package.json:9` declares only `>=22`, so a contributor on 22.0–22.22.1 hits an install failure; owed as its own droplet. Re-evaluation: any advisory against it, or a vitest major past 4.x (the optional-peer contract is version-specific) |
| **@testing-library/react** | **16.3.3** | **DEV-ONLY.** DL-268. MIT, zero OSV advisories, past the age floor. Peer range `^18.0.0 \|\| ^19.0.0` admits the installed React 19.2.7. Re-evaluation: a major past 16.x, or a React upgrade past 19.x since that is the peer upper bound |
| **@testing-library/dom** | **10.4.1** | **DEV-ONLY.** DL-268. MIT, zero OSV advisories. **A non-optional peer of `@testing-library/react`, so it is a THIRD direct package rather than an implementation detail** — it must be declared explicitly. `@testing-library/jest-dom` is NOT authorized and needs its own ruling |
| ~~happy-dom~~ | ~~rejected~~ | **REJECTED as the DOM environment (DL-268), on security history and API completeness — NOT licence (it is MIT).** FIVE package-wide OSV advisories against jsdom's ZERO, including a VM context escape to RCE fixed only at 20.0.0; vitest's own 4.1.9 docs say it "lacks some API"; and its latest two releases were <72h old, so the age floor forces an older pin regardless |
| **react-grab / react-doctor / deslop-js** | **0.1.48 / 0.8.1 / 0.8.1** | **PINNED VIA `app/pnpm-workspace.yaml` `overrides`, and these pins are what make `app/` INSTALLABLE AT ALL.** `react-scan@0.5.7` (dev-only, opt-in via `VITE_REACT_SCAN=true`, dynamically imported at `app/src/main.tsx:18` so it never reaches the production bundle) resolves transitives that declare versions **never published**: `react-grab@0.2.0` wants `bippy@^0.6.1` (latest 0.6.0) and `react-doctor@0.9.12`→`deslop-js` wants `oxc-parser@^0.143.0` (latest 0.139.0). **`pnpm install --frozen-lockfile` succeeds, but ANY re-resolution — i.e. adding any dependency — fails without these pins.** Each override is the version the lockfile already installs, so nothing on disk changed. **Note pnpm 11 no longer reads a `pnpm.overrides` block in `package.json`; overrides live in `pnpm-workspace.yaml`.** Re-evaluation: when `react-scan` publishes a release whose transitive ranges resolve, drop the overrides and re-test a clean `pnpm add` |

## Load-bearing rulings from research

1. **Embedded storage engine:** the adapter targets **libsql 0.9.30** behind the `Storage`
   trait (verified, in-process, no Docker). A once-considered second embedded-engine project was
   dropped entirely (dev ruling 2026-07-12) — libsql is the sole backend. Answers the kickoff's
   open question: **an embedded SQLite-lineage engine is fully in-process-testable without
   Docker.**
2. **Storage adapter (dev ruling 2026-07-10):** the prior graph-database backend is DROPPED from
   the product. Storage = ONE trait, ONE adapter = embedded libsql (sole backend, dev ruling
   2026-07-12), in-process — no server, no Docker, no container test tier. Storage contract suite runs vs the
   embedded adapter; there is no integration container tier for storage.
3. **Pre-release policy:** libsql's newest artifacts are pre-releases; pinned latest STABLE.
   Flag if pre-releases should count.
4. **Tauri e2e reality:** Playwright canNOT drive the Tauri WebView (same false-PASS trap as the old
   Wails/Astro standalone). Real Tauri e2e = **tauri-driver on Linux** (WebKitWebDriver + Xvfb) — the
   blessed CI path. **macOS is unsupported by tauri-driver** (no WKWebView WebDriver) → macOS gets
   manual visual smoke only. Fast FE unit/component tests can still run Playwright/Vitest against a
   dev server, but must guard for binding-less false-positives.

### Wave-1 lane pins (verified crates.io/GitHub 2026-07-12, orch-added in lane worktrees; union into root workspace Cargo.toml at 4-lane merge)

- **dirs 6.0.0** (2025-01-12, MIT/Apache-2.0) — platform data dirs, hylla-config only
  (persistence lane; sole-path-authority invariant). https://crates.io/crates/dirs
- **tokio-util 0.7.18** (2026-01-04) — CancellationToken for hylla-harness spawn engine.
  https://crates.io/crates/tokio-util
- **url 2.5.8** (2026-01-05, serde feature) — ApiConfig.base_url typing, hylla-harness.
  https://crates.io/crates/url
- **lagom-core git-pin `hylla-io/lagom` tag v0.1.0** (tag verified via ls-remote 2026-07-12;
  not on crates.io; own-org git-pin = allowed class) — MintRecord/mint/refire gatekeeper seam.

### rquickjs — sandboxed workflow-hook JS runtime (RUSTSEC-swept 2026-07-12, fable research)

- **Crate:** `rquickjs = "0.12.1"` (latest stable, released 2026-07-06)
- **Source:** https://crates.io/crates/rquickjs · https://github.com/DelSkayn/rquickjs ·
  https://docs.rs/rquickjs/0.12.1
- **License:** MIT
- **Backend:** quickjs-ng v0.15.1 (vendored git submodule, SOLE backend since rquickjs 0.9.0 —
  no bellard option, no selector feature). Rationale: ng has tagged-release cadence (~4–6 wk),
  CVE fixes land in releases (0.9.0, 0.12.0); bellard has no release discipline.
- **Advisory status (verified 2026-07-12):** ZERO open. No RUSTSEC entry (404 on
  rustsec.org/packages/rquickjs.html; OSV crates.io query zero results). Historical:
  format-string UB in `Exception::throw_type` fixed 0.4.2 (GHSA-q3gg-m8hr-h4x4 via surrealdb,
  CVSS 8.5). quickjs-ng CVE-2024-13903 / CVE-2026-0822 / CVE-2026-1144 / CVE-2026-1145 all
  fixed ≤ ng 0.12.0 < bundled 0.15.1. Bellard CVEs (CVE-2025-69653 etc.) N/A — backend is ng.
- **Sandbox guardrails (Runtime, all present in 0.12.1, ALL FOUR mandatory at hook-runtime
  construction):** `set_memory_limit(usize)` · `set_max_stack_size(usize)` ·
  `set_interrupt_handler(...)` (return true = halt; ops budget lives here) ·
  `set_gc_threshold(usize)`.

## gix 0.85.0 commit-leg capability (verified 2026-07-20, registry-source read for D5b)
Pinned 0.85.0 (Cargo.lock; hylla-ingest features revision/status/sha1). D5b hylla_gdd_commit
verified CAPABLE: `commit_as` (repository/object.rs:362) = headless commit — explicit
committer/author SignatureRef, NO gitconfig read (do NOT use `commit()`, object.rs:462 —
that one reads config), writes commit + atomic HEAD ref edit w/ MustExistAndMatch(parent)
+ reflog. `write_blob`/`write_object` ungated; tree-from-file-list = `edit_tree` +
Editor::upsert (feature "tree-editor"); post-commit clean index = `index_from_tree` +
File::write (feature "index"). `Options::isolated()` governs env/config trust ONLY — does
not block ODB writes or ref transactions (same open as hylla-ingest git.rs:186 works for
write). hylla-mcp dep add (ORCH-only): gix default-features=false features = revision,
status, sha1, tree-editor, index. API sketch recorded in DL-82/D5b brief (workflow
gix-commit-capability-check wf_84e072c8-f09).

## tiktoken-rs — OpenAI BPE token pre-counting for Em1 embedding input-cap guard (verified 2026-07-21)

- **Crate:** `tiktoken-rs = "0.12.0"` (latest stable, released 2026-06-02, not yanked; >72h policy clear)
- **Source:** https://crates.io/crates/tiktoken-rs · https://github.com/zurawiki/tiktoken-rs · https://docs.rs/tiktoken-rs/0.12.0
- **License:** MIT · **MSRV 1.85 / edition 2024** · deps: anyhow/base64/bstr/fancy-regex/lazy_static/regex/rustc-hash (optional async-openai + dhat stay OFF)
- **Advisory status (verified 2026-07-21):** ZERO — rustsec.org/packages/tiktoken-rs.html 404, OSV crates.io query empty.
- **Correctness:** vendored upstream tiktoken vocab assets in-crate (`assets/*.tiktoken`) — fully offline at build AND runtime; `cl100k_base` (text-embedding-3-*, the Em1 encoding) + `o200k_base` (GPT-5/o-series, future) singletons.
- **Size (goal §3):** no per-encoding features, but unreferenced encodings are linker-stripped. Reference ONLY `cl100k_base` in Em1 ≈ +1.7MiB (cl100k_base.tiktoken 1,681,126 B); adding o200k ≈ +3.6MiB more — DEFER until a consumer exists; measure at integration against the current 40MiB regression goal and review/rebaseline under DL-111.
- **Runner-up:** `bpe-openai 0.3.0` (github/rust-gems, MIT, ~4x faster, tiktoken-exact, limit-aware counting) — rejected as primary: crate release 2025-05-07 (14 mo stale), 34.8k downloads, no features to drop bundled voyage3 dict, embedded-size delta unmeasured. Revisit if fancy-regex or vocab size bites.
- **Rejected:** HF `tokenizers` — no vendored OpenAI vocabs (external model files) → fails offline/no-network build requirement.

## libfuzzer-sys — AF1 SARIF-parse fuzz harness, fuzz crate only (verified 2026-07-21)

- **Crate:** `libfuzzer-sys = "=0.4.13"` — EXACT pin (latest stable, released 2026-06-04, not yanked; >72h policy clear; prior stable 0.4.12 2026-02-10). `=` not caret: the libfuzzer-sys↔cargo-fuzz ABI is nightly/version-coupled; a silent minor bump could break the harness under a matched cargo-fuzz, so bump deliberately (S13).
- **Source:** https://crates.io/crates/libfuzzer-sys (crates.io API queried directly)
- **Advisory status (verified 2026-07-21):** ZERO — OSV crates.io query returns empty `{}`.
- **Scope:** `crates/hylla-findings/fuzz/` ONLY — self-excluded workspace (own `[workspace]` table), nightly-only deep tier; NEVER a dependency of any shipped crate; stable CI lane = corpus-replay smoke under nextest (no libfuzzer dep).
- **Tool:** `cargo-fuzz` installed 2026-07-21 via `cargo install cargo-fuzz --locked`.

## @cosmos.gl/graph — GPU graph renderer, FE3 cosmos swap (verified 2026-07-23)

- **Pkg:** `@cosmos.gl/graph = "3.3.0"` (npm dist-tag `latest`, released 2026-07-12 per FE3 research, >72h clear; MIT).
- **Source:** https://registry.npmjs.org/@cosmos.gl/graph · https://github.com/cosmosgl/graph
- **Advisory status (verified 2026-07-23):** ZERO — OSV npm query returns empty `{}`.
- **Why:** the prior session reported sigma.js missing the then-used §9 2s camera regression target at 65k but retained no raw capture; Cosmos was ruled as the GPU remeasurement path (luma.gl 9.3.6 WebGL2 engine). Ruled DL-95/96.
- **Deprecation avoided:** `@cosmograph/cosmos` DEPRECATED ("moved to @cosmos.gl/graph"); do NOT use. `@cosmograph/react` wrapper = CC-BY-NC-4.0 (non-commercial) + peer react≤18 → RULED OUT; drive the imperative `Graph` class from React 19 refs directly.
- **Deps pulled:** @luma.gl/core+engine 9.3.6, d3-zoom/d3-drag, gl-matrix, dompurify. Resolved into app/pnpm-lock.yaml.
- **Compat:** requires WebGL2. macOS WKWebView OK; Linux WebKitGTK DMABUF flaky on NVIDIA/Wayland → `WEBKIT_DISABLE_DMABUF_RENDERER=1` workaround + fail-loud [role=alert] on init failure.
- **Size:** current total client JS is 1.68MB gzipped, 123.11kB above the pre-Cosmos 1.56MB goal while Sigma remains installed. This is measured telemetry, not an MVP or merge blocker. FE3d removes Sigma because Cosmos supersedes it, then records the actual delta and explicitly rebaselines the goal under DL-111; no estimate is accepted as the final delta.
- **PERF PROVEN (DL-108; policy clarified DL-110/DL-111):** the exact live 65,275-declaration view measured six headed hardware samples at 28.2–37.4ms; 28/28 durable evidence artifacts and the 37-pass / 23-intentional-skip affected suite were independently audited. `<2s` remains a measured goal/regression signal, not an MVP, merge, or capability veto.

## lagom-config — kebab-aware Policy loader, git-only (verified 2026-08-08)

- **Pin:** `lagom-config = { git = "https://github.com/hylla-io/lagom", tag = "v0.1.0" }` → rev `9221c59f13d2756a3636e91a76a7381da57f9439`, committed 2026-07-06T22:46:36-07:00 (~33 days at pin; §2 >72h clear).
- **TAG MUST MATCH `lagom-core`'s EXACTLY.** `lagom-config` deps `lagom-core` via an intra-repo `workspace = true` path dep; differing tags resolve to two distinct git sources ⇒ two `lagom_core` crates ⇒ `lagom_config::load` returns a `Policy` type-incompatible with `hylla-harness`'s.
- **NOT PUBLISHED.** crates.io API 2026-08-08 returns `{"errors":[{"detail":"crate `lagom-config` does not exist"}]}` for BOTH `lagom-config` and `lagom-core` (positive control: `/crates/serde` returns a full record). No registry version, publish date, or yanked flag exists for either — do not cite one.
- **Advisory status (verified 2026-08-08):** ZERO. rustsec/advisory-db `contents/crates/lagom-{config,core}` → HTTP 404; OSV crates.io query → `{}` for both. Positive controls: advisory-db `crates/time` returns `RUSTSEC-2020-0071.md` + `RUSTSEC-2026-0009.md`; OSV `time` returns those plus `GHSA-r6v5-fh4h-64xc`, `GHSA-wcg3-cvx6-7396`. **CAVEAT: both databases key on crates.io names, so an UNPUBLISHED crate is structurally incapable of carrying an advisory. This zero is vacuous, NOT a code-review signal, and `cargo audit` will never flag it.** Assurance must come from reading the sibling checkout.
- **WHY ADDED — a SILENT FAIL-OPEN, measured 2026-08-08.** `lagom_core::Policy` (`lagom-core/src/policy.rs:102-110`) has NEITHER `#[serde(rename_all)]` NOR `deny_unknown_fields`. A raw `toml::from_str::<Policy>` over `packaging/lagom/*.toml` therefore **SILENTLY IGNORES** `default-presence = "drop"` and falls back through `#[serde(default = "default_presence")]` to **`Presence::Keep` — PASSTHROUGH.** Executed: `toml::from_str::<Policy>("default-presence = \"drop\"")` → `Ok`, `default_presence = Keep`. **A sealed allowlist degrades to an OPEN one with no error** — the silent default-coercion §3 forbids. (An earlier orchestrator claim that the raw parse "does not deserialize" was WRONG and is corrected here; full-file raw parses do error, but on an unrelated later key, which is an accident of these files' contents, not a guard.) `lagom-config` supplies the kebab-aware intermediate `TomlPolicy` (`toml_model.rs:42,56,76`, each `#[serde(deny_unknown_fields, rename_all = "kebab-case")]`) lowered via `TomlPolicy::into_policy`, exposed as `pub fn load(path) -> Result<Policy, ConfigError>` (`lagom-config/src/lib.rs:75`).
- **Round-trip VERIFIED by execution 2026-08-08** at this exact pin against the real packaged files: `researcher.toml` → `default_presence=Drop`, 17 tools; `enrichment.toml` → `Drop`, 5 tools; `gdd-editor.toml` → `Drop`, 8 tools.
- **Weight: ZERO new crates.** Declares only `lagom-core`, `serde`, `serde_json`, `toml`, `thiserror`, all already resolved in `Cargo.lock` (serde:4564, serde_json:4625, toml:5117, toml_datetime:5132, toml_parser:5141, serde_spanned:4661, thiserror:4934/4943), as are lagom-core's regex/regex-automata/regex-syntax/aho-corasick/memchr. Source added: 42,744 bytes across 5 files. **Binary delta NOT measured** — the size gate owns that number; no DL-111 rebaseline is anticipated but none is pre-authorized.
- **Rejected alternatives:** `tag = "v0.1.1"` (`5c7ac1a1`, 2026-07-29) — drags `lagom-core` forward through `merge.rs |619 ++`, `policy.rs |42 ++`, `rewrite.rs |295 ++`, including `fix(core): stop sealing rename against a synthesized base` and `fix(core): refuse tool-name variants instead of forwarding them`; merge/rename semantics change and need their own evaluation, not a drive-by bump · hand-rolling a kebab mirror of `Policy` in `hylla-harness` — duplicates lagom's disk format, which `toml_model.rs:8-10` documents as an OPEN question, and would drift silently · adding `rename_all` upstream to `lagom_core::Policy` — the separation is deliberate per that same comment.
- **Re-evaluation trigger (event-based):** any `lagom-core` tag bump — BOTH pins move together, same tag, and the three-file round-trip is re-run. Also re-check crates.io if lagom is ever published, at which point the advisory queries stop being vacuous.

## keyring — OS credential store for the desktop app, macOS + Windows only (verified 2026-09-07)

- **Pin:** `keyring = { version = "3.6", default-features = false, features = ["apple-native"] }`
  under `[target.'cfg(target_os = "macos")'.dependencies]` and the same with `["windows-native"]`
  under the Windows target, `app/src-tauri/Cargo.toml:88-102`. Resolves to **3.6.3**
  (`app/src-tauri/Cargo.lock:4381`, checksum `eebcc3aff044e5944a8fbaf69eb277d11986064cba30c468730e8b9909fb551c`).
  Consumed by package `terax` only; it is NOT a workspace dependency (`rg keyring Cargo.lock` = zero).
- **Registry (crates.io API 2026-09-07):** 3.6.3 published 2025-07-27, **not yanked**,
  `MIT OR Apache-2.0`, MSRV 1.75, 15,832,211 downloads. §2's 72h floor is clear by over a year.
- **Licence under DL-254 — no copyleft found, tree walk PARTIAL.** `keyring`, `keyring-core`,
  `apple-native-keyring-store`, `windows-native-keyring-store`, `zbus-secret-service-keyring-store`,
  `security-framework`, `secret-service`, `zeroize`, `byteorder`, `log`, `windows-sys` are each
  `MIT OR Apache-2.0` (`zbus` is `MIT`, `byteorder` `Unlicense OR MIT`), verified individually
  against the crates.io API. **The `zbus`, `secret-service` and `security-framework` subtrees were
  NOT walked, and libdbus's licence was not checked** — libdbus is dual AFL/GPL upstream and would
  matter only to the `sync-secret-service` arm, which this pin does not select. A `cargo deny` run
  is still owed before this row may be called complete.
- **Advisory status:** ZERO. OSV `crates.io/keyring@3.6.3` → `{}`, likewise `keyring-core@1.0.0`,
  `secret-service@5.0.0`, `zbus@5.19.0`, `security-framework@3.7.0`. Positive controls on the same
  endpoint in the same session: `time@0.1.45` → RUSTSEC-2020-0071 + GHSA-wcg3-cvx6-7396;
  `atty@0.2.14` → RUSTSEC-2021-0145 + two more. The zeros are real, not a broken query.
- **NO LINUX ARM, AND THAT IS DELIBERATE.** `app/src-tauri/src/modules/secrets.rs:1-12` records the
  reason: the Linux backend is Secret Service over D-Bus, which silently fails without
  gnome-keyring/kwallet, so Linux falls back to a mode-0600 JSON file in the app's local data dir.
  **That file is plaintext, so it is not an acceptable home for a DL-164 secret VALUE.** Any Hylla
  credential resolution built on this crate installs no store on Linux and stays env-only fail-loud.
- **HARDCODES-NOTHING (§1):** satisfied at this pin. `keyring::Entry::new(service, account)` takes
  both as caller strings and the crate compiles in neither. The service constant `terax-ai` is OURS
  (`secrets.rs`), not the crate's.
- **Rejected alternative — `keyring` 4.x.** 4.2.0 selects its backend by `cfg` inside a `LazyLock`
  (`src/v1.rs:107-129`) with no declaration that can override it, which fails §1. Upstream's own
  docs (`src/lib.rs:17-27`) direct applications wanting backend control to depend on `keyring-core`
  plus explicit store crates instead. 4.x is also a restructure, not a bump: the v3 feature names
  (`apple-native`, `windows-native`, `sync-secret-service`) do not exist in 4.x. **Note 4.1.3 is
  YANKED** — an exact pin there would fail to resolve.
- **Re-evaluation trigger (event-based):** any move off the 3.6 line — which means adopting
  `keyring-core` plus declared stores rather than the facade — or any proposal to give Linux a
  credential store.

## ⚠ LEDGER GAP — 16 direct dependencies are recorded NOWHERE in this file (audited 2026-08-09)

**This section is an honest inventory of what is MISSING, not a verification record.** Every crate
below is a real DIRECT dependency with NO entry above: no pin rationale, no advisory sweep, no
verification date, no re-evaluation trigger. **None has been live-fetched. Do NOT cite any row here
as verified** — HYLLA.md §2 requires a concrete artifact check (release date, yanked flag, RUSTSEC
advisory-db) and that work is OWED, not done. Listed so the gap is visible and closable.

Derivation: `[workspace.dependencies]` in the root `Cargo.toml` = 41 entries; per-crate non-workspace
non-path deps = 5; total direct = 45. Diffed against the tables above.

| crate | declared pin | declared at |
|---|---|---|
| `futures` | 0.3 | `Cargo.toml:21` |
| `async-trait` | 0.1 | `Cargo.toml:22` |
| `schemars` | 1.2 | `Cargo.toml:27` |
| `time` | 0.3 (serde/formatting/parsing/macros) | `Cargo.toml:35` |
| `smol_str` | 0.3 | `Cargo.toml:39` |
| `rayon` | 1.10 | `Cargo.toml:46` |
| `petgraph` | 0.8 | `Cargo.toml:48` |
| `uuid` | 1.23 | `Cargo.toml:50` |
| `image` | 0.25 | `Cargo.toml:53` |
| `serde-sarif` | 0.8 | `Cargo.toml:55` |
| `axum` | 0.8 | `Cargo.toml:57` |
| `tempfile` | 3.27 | `Cargo.toml:87` |
| `pretty_assertions` | 1.4 | `Cargo.toml:88` |
| `libc` | 0.2.186 | `crates/hylla-harness/Cargo.toml:26` |
| `unicode-normalization` | 0.1.25 | `crates/hylla-settings/Cargo.toml:22` |
| **`focaccia`** | **2.0.0** | **`crates/hylla-settings/Cargo.toml:23`** |

**HIGHEST SEVERITY — `focaccia`.** It is the Unicode case-folding crate the **TRUST BOUNDARY** runs
on (`crates/hylla-settings/src/trust.rs`, DL-14/DL-15, where DL-15 records a ratified "full-fold
deviation"). A 2.x change to fold semantics silently widens or narrows trust-path matching — a path
that was untrusted becomes trusted — and there is no recorded trigger to force re-verification.
Close this row FIRST.

**THE GAP SECTION IS AN INVENTORY, NOT A VERIFICATION — no crate listed in it has been live-fetched.**
Presence in the table records only that the pin exists and is unrecorded elsewhere; it asserts nothing
about release date, yank status, or advisories, all of which `HYLLA.md` §2 requires before a pin counts
as verified.

**Trigger coverage, measured 2026-08-31:** four of 46 direct pins carry a re-evaluation trigger —
`lopdf`, `rmcp`, `lagom-config` and `shlex`. HYLLA.md §2 requires a dated or event-based
trigger **per recorded pin**. Two near-misses must NOT be counted as satisfying it: the file-level
"re-verify before pinning if consumed later" (`:5`) and the vite/typescript-only "re-verify vs app/
terax toolchain" note. **Recommended structural fix: add a `Trigger` column to all three tables**
rather than prose, so an empty cell is visible.

**Scope caveat, stated rather than implied:** `app/` and `app/src-tauri/` are workspace-EXCLUDED and
were NOT enumerated in this audit, while the MCP+FE table above mixes them in. **The true missing
count may exceed 16** once `app/package.json` and `app/src-tauri/Cargo.toml` are diffed.

## shlex 2.0.1

Pinned for the operator-paste abandon remedy, which interpolates an `artifact_id` and a `branch`
that both originate in ingest input — an UNTRUSTED surface under HYLLA §1.

- Released 2026-05-17T18:56:12Z. Verified 2026-08-28 against the crates.io API; 103 days old, so
  the >72h freshness window is satisfied.
- Never yanked: all nine published versions report `yanked=false`.
- `MIT OR Apache-2.0`. Zero transitive dependencies. `no_std`-capable without default features.
- Checksum `f8fadd59c855ef2080decdef8ff161eb6661b86933c9d82e5ba29dc602a55aba`, identical across the
  crates.io API, a locally hashed tarball, and `Cargo.lock`.
- **RUSTSEC-2024-0006** / CVE-2024-58266 / GHSA-r7qv-8r2h-pg27, severity LOW: `<1.3.0` left `{` and
  `\xa0` unquoted, so one argument could split into several. Patched at `>=1.3.0`; 2.0.1 is not
  affected. It is the ONLY advisory against this crate.
- Already resolved in-tree at exactly 2.0.1 via `cc`, so the direct dependency adds no new compiled
  artifact. `shlex 1.3.0` is also present via `bindgen`, likewise unaffected.
- **API:** the free `quote`/`join` do NOT exist at 2.x. Use
  `try_quote(&str) -> Result<Cow<'_, str>, QuoteError>`.
- **SAFETY CAVEAT, upstream and unfixable:** `try_quote` cannot escape control characters `\x00`-
  `\x1f` and `\x7f`, and upstream calls this **severe** when the destination is an interactive
  shell or a pty — which is exactly what an operator pasting into a terminal is. Quoting alone is
  therefore NOT the fix. A paste-destined string MUST fail loud on a control character or nul in
  `artifact_id`/`branch` BEFORE quoting.
- Rejected alternative: hand-rolling the escaper. Shell escaping is a well-known footgun and this is
  the one defect in its cascade that can execute code; a zero-dependency crate already in the lock
  at the same version is the smaller risk.
- Re-evaluate on: any new `shlex` 2.x release, or any new `crates/shlex/RUSTSEC-*.md` in
  rustsec/advisory-db.
- UNVERIFIED: upstream maintenance recency was not queried, and the changelog naming the release
  that removed `quote`/`join` was not fetched — only the end state at 2.0.1 is verified.

## REJECTED DEPENDENCIES — evaluated, declined, with the reason

Recorded so the same candidate is not re-proposed and re-researched. A rejection here is a
decision, not a shortage of effort.

- **Ferrules** (Rust PDF structure extraction) — **REJECTED.** GPL-3.0 against Hylla's Apache-2.0
  (`Cargo.toml` `license = "Apache-2.0"`), and not on crates.io. It also hard-pins
  `ort = "=2.0.0-rc.9"` — a release candidate, a direct §2 conflict — needs an ONNX YOLO model at
  runtime, is macOS-first, and depends on `pdfium-render` 0.8.27 **static** against our 0.9.2 dylib,
  which collides with the `OnceCell` panic our own loader documents. It does genuinely extract
  figures; every other axis disqualifies it.
- **Microsoft `markitdown`** (Python) — **NOT A DEPENDENCY.** It has **ZERO epub support**, which was
  the gap it was proposed to close, and its core dep `magika` pulls onnxruntime plus a bundled neural
  net that `cargo xtask size` would report as zero. If ever wanted, it is a **user-declared external
  converter** the user installs and declares, never a shipped dep — so §2 never has to govern PyPI.
- **Firecrawl** — **server REJECTED, SDK conditionally allowed.** The server is AGPL-3.0 and EXECUTES
  REMOTE JAVASCRIPT. **The browser is a DETACHABLE SERVICE, not embedded**: the API holds no browser
  and POSTs to `PLAYWRIGHT_MICROSERVICE_URL`, served by a separate `apps/playwright-service-ts`
  container that runs `playwright install chromium`. That architecture — browser optional, supplied
  out-of-process, never in the binary — is the one Hylla wants, and is why this entry is worth
  keeping after the rejection.
  **Their static-vs-dynamic strategy is a QUALITY WATERFALL, not detection:** 15 engines ranked
  (`fetch` 5, `playwright` 20, `chrome-cdp` 50), tried cheapest-first, with the only content signal
  applied post-hoc — `isLongEnough = checkMarkdown.trim().length > 0`. **No production system decides
  client-rendered-vs-static from raw HTML alone**; Crawlee's adaptive crawler instead LEARNS per-site
  by running both ways on a sample. **Do NOT copy their failure mode: thin SPA content returns
  SUCCESS**, which is a silent cap — an empty extraction from a client-rendered page must be
  REPORTED, never passed off as a result.
  SDK licence is **MIT BY MANIFEST ONLY — `apps/rust-sdk/LICENSE` is 404** (verified at commit
  `162e6604`, 2026-08-31); treat the MIT claim as weaker evidence than a licence file. crates.io
  newest is 2.18.0 (2026-08-31); **pin stays 2.17.0** under §2's 72h rule. OSV: zero advisories,
  positive control passed. Permitted only as a **user-declared option** for URL/DOI ingest against a
  service the USER operates — never bundled, never spawned by us, never a local document parser.
  Superseded in preference by the local-first design.
- **Browser-driving crates — NONE ADOPTED; evaluated so DL-251 rests on manifests, not on reputation.**
  All three were read from the published `.crate`, all non-yanked, all **zero OSV advisories**
  (positive control passed: `time 0.1.44` and `smallvec 1.6.0` each returned 2), accessed 2026-08-31.
  **`chromiumoxide` 0.9.1** (2026-02-25, MIT OR Apache-2.0) — `build = false`, `default = ["bytes"]`,
  `fetcher` OPTIONAL, so default features ship **zero browser bytes and no build-time download**;
  `src/detection.rs` locates an installed Chrome/Chromium and errors when absent. It LAUNCHES a
  discovered browser as well as attaching to a running one.
  **`fantoccini` 0.22.1** (2026-02-28, MIT OR Apache-2.0) — no build script, no manager, no fetcher;
  strict connect-only to a WebDriver the user already runs. **The cleanest fit for DL-251.**
  **`thirtyfour` 0.37.5** (2026-08-12, MIT OR Apache-2.0) — **THE TRAP, and it is enabled by default.**
  No build script and it never downloads a BROWSER, but `manager` is in the DEFAULT feature set and
  runtime-downloads chromedriver/geckodriver/msedgedriver from googlechromelabs.github.io and
  github.com/mozilla/geckodriver on the managed constructor. **Requires `default-features = false`
  under DL-251**, which forbids unattended executable downloads.
- **Pure-Rust static web path — the DEFAULT route under DL-251, no browser at any point.**
  Verified 2026-08-31, all non-yanked, all zero OSV, none younger than 72h so §2's window does not
  bite: **`html5ever` 0.39.0** (2026-03-13, MIT OR Apache-2.0) · **`scraper` 0.27.0** (2026-05-11,
  ISC) · **`htmd` 0.5.5** (2026-07-27, **Apache-2.0**) for HTML→Markdown.
  **`html2md` 0.2.17 is REJECTED — GPL-3.0+**, disqualifying for a shipped binary, and it is the
  obvious search hit, which is why the rejection is recorded rather than left implicit.
  ⚠ **UNMEASURED:** `htmd` 0.5.5 pins html5ever **0.38** while `scraper` 0.27.0 is on **0.39**, so
  taking both may duplicate html5ever in the build. Flagged from manifests, not from a resolved
  lockfile — settle with `cargo tree -d` before adopting both.
- **The `epub` crate** — **REJECTED, GPL-3.0.** `rbook` (Apache-2.0) is the permissive alternative and
  is the one to use for the pure-Rust epub path. Recorded because `epub` is the obvious search hit and
  the licence is easy to miss.

## Community detection — CD-1 candidate ledger (verified 2026-08-31, NO PIN TAKEN)

Objective RULED by DL-173 R2 = Infomap / the map equation. **THE ROUTE FORK IS CLOSED: DL-254
(dev-ruled 2026-08-31) rules the implementation is OUR OWN pure-Rust crate, and NO PIN IS TAKEN from
this table.** The rows are retained as the REJECTION EVIDENCE that ruling rests on, not as a live
shortlist — do not read this section as an open choice.

Advisory status from `api.osv.dev/v1/querybatch` with positive controls (`atty` 0.2.14 → 3,
`time` 0.1.44 → 2). **THE PROVEN ZERO APPLIES TO `infomap-rs` ONLY** — that is the one row whose
OSV result and controls were both recorded. `scirs2-graph`, `graphina` and `rust-igraph` were
rejected on other grounds BEFORE an advisory sweep, so their advisory state is UNASKED, not zero.

| candidate | version | published | >72h | yanked | licence | direct deps | RUSTSEC/OSV | seed-deterministic | verdict |
|---|---|---|---|---|---|---|---|---|---|
| infomap-rs | 0.1.1 | 2026-04-20 | yes | no | MIT OR Apache-2.0 | rand ^0.8, serde ^1 (opt) | 0 | YES (`seed`, default 42) | admissible on paper; REJECTED on compiled `max_iterations`/`min_improvement` + declared repo 404 |
| scirs2-graph | 0.6.5 | 2026-07-31 | yes | no | Apache-2.0 | petgraph + scirs2-core direct; scirs2-core pulls libloading, ndarray, chrono, uuid, sysinfo transitively (exact count UNVERIFIED) | UNASKED | NO on exported path | REJECTED — symmetrizes silently, unseeded RNG |
| graphina | 0.4.0-alpha.5 | 2026-07-11 | yes | no | UNRECORDED | n/a | UNASKED | UNVERIFIED | REJECTED — `max_stable_version = null`; all stable-numbered releases yanked |
| rust-igraph | 0.7.0 | 2026-06-08 | yes | no | GPL-2.0-or-later | n/a | UNASKED (rejected on licence before capability was assessed) | UNVERIFIED | REJECTED on licence — copyleft-incompatible with the Apache-2.0 CLI |
| mapequation/infomap (C++, FFI/vendor) | v2.15.1 | 2026-08-04 | yes | n/a | GPL-3.0 | CMake ≥3.21, C++; vendors fmt + nlohmann_json | n/a (not a crate) | YES (`--seed`, default 123) | only arm satisfying all three declaration clauses; GPL-3.0 is the deciding risk |

**A dedicated Infomap crate DOES exist** — `infomap-rs 0.1.1`. Any note claiming a search surfaced no
such crate is refuted: accept-vs-control on crates.io returned `serde` → 200 with body,
`infomap` → 404 `crate does not exist`, `infomap-rs` → 200.

**The resolution-role parameter is MARKOV TIME, not a Louvain-style γ.** `mapequation/infomap`
v2.15.1 `src/io/ParameterCatalog.cpp:631-638`, verbatim: *"Scale link flow to change the cost of
moving between modules. Higher values result in fewer modules."* — default `1`, min `0`, target
`Config::markovTime`. A declaration must use that key and must not invent a γ.

UNVERIFIED, blocked on CD-1's no-Cargo-invocation validation plan: transitive dep counts
(`cargo tree`) and per-arm binary-size delta (`cargo xtask size`). Proxy recorded: standalone
v2.15.1 macOS `Infomap` executable = 1,883,416 B (1.80 MiB). Size does not separate the arms —
DL-252 moved the goal to 40 MiB against 37.82 MiB measured, so headroom is 2.18 MiB.

RE-EVALUATION TRIGGER (event-based), **and it does NOT reopen the route** — DL-254 settled that.
It would only revisit whether a third-party crate is worth using as an additional A/B COMPARISON ARM
(never a shipped dependency): if `github.com/oneb/infomap-rs` becomes reachable, or `infomap-rs`
publishes a version exposing `InfomapConfig` to `Infomap` so its iteration bounds become declarable,
or a crates.io search for `infomap` returns a fifth result. Reopening the route itself needs a new
dated ruling naming DL-254 as superseded.
