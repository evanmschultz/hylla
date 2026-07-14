# HANDOFF — next session (2026-07-14 EOD · W9 + G14-A/B/D COMPLETE · main = dc07400, CI green)

> THE resume doc. Method: Workflow-tool orchestration; adversarial pairs (proof ∥ sol/xhigh
> falsification: `git diff -- <scope> | codex exec -m gpt-5.6-sol -c model_reasoning_effort=xhigh
> -s read-only --skip-git-repo-check -C <repo> '<brief>' -`, wrapper verifies every finding);
> **EVERY codex dispatch gets the graphify MCP for ITS branch** (mcp_servers.graphify in spawn
> CODEX_HOME config.toml → target worktree's fresh graphify-out/graph.json; dev rule 2026-07-14);
> orchestrator-only git; graphify-first; **workspace nextest before EVERY push**. Decisions =
> `docs/MVP_DECISIONS_LOG.md` (DL-1..41) · residuals = `docs/DEFERRED.md` WG1–WG10.

## 0. STANDING DIRECTIVES

- Ultracode to MVP feature-complete; stop only for serious architectural questions; log every
  decision; push per green group (DL-24).
- **Tiers: codex gpt-5.6-{luna,terra,sol} + claude {opus,fable} ONLY. No sonnet/haiku** except
  trivia (one-line commit messages). Sol/xhigh = planner + RISKY-unit falsification lens.
- Codex auth = BYO-auth OR key (subscription auth.json seeding shipped, W9-B). MCPs always
  available to agents; user+orch decide which/how-much via lagom through hylla workflows.
- **DL-41 e2e enrichment (dev 2026-07-14)**: luna via SUBSCRIPTION auth, effort=low summaries /
  raised for concept mapping; opus/fable + orch verify Luna output quality (explicit checkpoint).
  dogfood.db delete PRE-AUTHORIZED at e2e → fresh multi-commit multi-paper `hylla-dev.db`.
  OUR dev/tests embeddings = OpenAI via API, no Ollama; contributors BYO.

## 1. STATE (measured at close, 2026-07-14)

- **Gates**: `cargo xtask ci` ALL GREEN · coverage **94.63% line / 93.84% region / 89.81% fn**
  (floor 70) · workspace **1445/1445** (12 env-gated skips) · clippy -D warnings + fmt clean ·
  CI green, nightly coverage isolated (`coverage.yml`) + validated cold.
- **Live tier 5/5 PASS on real binaries+tokens**: claude bare isolation · codex subscription-auth
  isolated 0600 auth.json · omp non-inherit · lagom minted-server-only · **real claude through
  the production `WorkflowAgentSpawner` under a polluted fake HOME** (audit row by workflow+step,
  RunDir GC'd only after promotion).
- **Binary**: release `hylla` = **33.1 MiB** vs ≤30 budget (already strip=symbols/thin-LTO/cgu=1/
  panic=abort) — **WG9, needs dev ruling** (budget bump vs Q4 feature-matrix slim build); the
  xtask `size` gate itself is unbuilt (Q3).
- **Size of the thing** (rak): Rust 77,427 code + 26,797 comment lines (112,884 total, 20 crates);
  FE ~63k TS/TSX code lines; repo 200,354 lines. Heaviest: mcp/tools 12.4k · workflow 10.5k ·
  storage-libsql 8.9k · harness 5.9k.
- **Speed (measured only — NO runtime benchmark suite exists yet)**: warm workspace tests 14s;
  CI warm lint ~2min / test ~6.5min (cold 50–60min once, cached); warm release build 1m40s;
  live isolated agent spawn 1.3–6.8s. Graph-op latency benchmarks = wave-3 hardening slot.
- **QA telemetry (why the dual lens stays)**: sol/xhigh caught 1 BLOCKER + 3 MAJORs that
  builders+proof missed (W9-E dropped req.inputs; VersionRange deserialize bypass; imports_find
  hydration leak; confounded cache test); claude wrappers refuted 5+ sol false BLOCKERs with byte
  evidence. Every finding fixed pre-commit; zero deferred MAJORs.

## 2. SHIPPED this session (all pushed, all adversarially green — full text DL-37..39)

- **CI**: coverage → own workflow + concurrency isolation (starvation bug found by sol BEFORE it
  fired); nextest global-timeout 20m; killpg-era hangs closed; lesson enforced: per-crate green ≠
  push-safe (a wire-contract change broke hylla-cli's integration test → 3 red runs).
- **W9 A–G complete**: bounded teardown · SpawnCredentials (subscription + typed key-env) · spawn
  authority + audit events · inline-JS conditional predicates + hook-seed cache identity (def
  schema v2) · **production WorkflowAgentSpawner** (fenced inputs via hylla-llm fence_untrusted,
  promotion-before-return on all four terminal paths, retained-evidence on infra errors, UUIDv7
  child runs) · golden DAG + SIGKILL byte-replay determinism · live bridge e2e + classify_exit
  honesty (exit-0-after-error ≠ "ok").
- **G14 A/B/D complete**: AuthorityClass on all 28 registry entries + version_pin/version_range
  wire + 7 stable error tags + atomic bound serve · temporally bounded reads across ALL 11 live
  R/RProjection tools with per-family leak tests (pin-N/branch/working-row/partial-authority) +
  registry-driven conformance sweep (future tools auto-swept) + zero-data bound-server e2e ·
  lagom overlay compiler (live-schema pins, @LATEST rejected at mint, verify vs PERSISTED
  MintRecord). G14-C (write-band) deliberately sequenced behind G7 → GDD group.

## 3. REMAINING to MVP feature-complete (dispatch order)

1. **W1b finish** — workflow_defs in settings.db are opaque JSON; add deserialize/validate vs
   WorkflowDefinition (schema v2!) + schemars. Then **FE5 kanban** (W4 event stream exists).
2. **Group 3 weights** (deck DL-33): SERIAL Wt1 veracity → Wt2a external_facts → Wt3 activation →
   then Wt2b config ∥ Wt2c retraction ∥ Wt4 rerank+UCB. Wt5 TrustRank stays EG1-deferred.
3. **Group 4**: Sk1 rename (debrief→skill, ATOMIC, first of MCP-name work) → Track S S1–S4.
4. **Group 5 GDD**: G7 mode-2 legs → G14-C (write pins/CAS/working-band/shadow-session) →
   **V3b/G13 `hylla_gdd_commit`** (promote_working is built+tested; only the MCP tool is missing)
   → G6/G9 → **G12** (deny-builtin-tools e2e = the dogfood PROOF) → CR1–3 → WG1 root-cause
   (evict must close incident edge windows; read-side defenses hold meanwhile).
5. **Group 6 wave-3/4**: **Em1 embedding input-cap guard FIRST (gates E4; DL-41 — openai_compat
   has NO length guard today; Ollama-class silent truncation = silent-cap violation)** → E4
   embeddings-at-creation (+WG6 vector snapshot columns) ∥ Em2 node-split op ∥ Em3 tiering/effort
   config family ∥ Em4 FE + orch-surface customization (incl. owed SPEC §5 orch-surface
   amendment) ∥ Em5 Ollama-default supersession sweep ∥ Hs1–Hs2 harness usage skills
   (SPEC §6.14) ∥ E6→E8, Playwright@scale, fusion blind eval, cargo-fuzz (AF1), Q3 size gate +
   WG9 ruling, Q4 feature matrix, /code-review ultra.
6. **Codex tiers through the product (Option A)**: luna/terra/sol as harness profiles via the
   codex adapter (auth shipped). One empirical check owed: openai/codex#24135 — does
   approval_policy="never" allow MCP tool calls non-interactively on 0.144.4.

## 4. FULL-DOGFOOD critical path (agents edit ONLY through Hylla)

Bridge + read-cage are DONE and live-proven. Remaining: **V3b/G13 → G14-C (behind G7) → G12** —
~6–8 units total (G7×4, G14-C, V3b, G12). Orchestration dogfood (Hylla running its own build
agents) additionally wants W1b + §3.6 codex routing. Everything else is polish, not blocker.

## 4b. LSP RULING (DL-40, dev 2026-07-14 EOD) — REQUIRED for proper GDD

- **BYO-LSP ratified**: Hylla never bundles language servers. Devs bring system binaries (18 FE
  presets + user-defined). Supersedes SPEC §1.1.12's Go-era "distribution bundles LSPs" —
  SPEC amendment unit owed (also: state BYO + fail-loud posture user-facing; today it's nowhere).
- **HARD GATE (not built yet — new GDD-group unit)**: missing LSP for a language = SCREAM (typed
  error, FE + MCP surfaced) and **GDD code edits REFUSE** for that language. Same for parsing:
  no bage grammar = typed GDD refusal. Never a silent degraded edit.
- **Cross-repo work in `../bage` (we own it) — REQUIRED**: persistent-LSP lifecycle +
  hover/goto-def/find-refs (bage's known gaps). GDD needs this to work properly; no hylla-side
  workaround.
- **Edge-resolution reality (SPEC §1.1.11)**: ratified invariant = LSP-required for graph
  creation (tree-sitter cannot resolve cross-file calls/aliases/vendoring — those ARE the dep
  edges). Shipped ingest is tree-sitter-static-only = the grammar-walk FALLBACK tier. Trust
  reconciliation (DL-40b): untrusted ingest stays static-only as the DEFAULT (rust-analyzer runs
  build.rs/proc-macros, tsserver loads tsconfig plugins — analysis ≠ inert); TRUSTED repos get
  LSP-assisted edge resolution. **RM23 (roadmap)**: once Hylla ships defense-in-depth sandboxing
  as a tool (RM22 pdfium-worker class: subprocess + OS sandbox, no network, exec-vectors
  force-disabled, inert servers first), untrusted-repo LSP becomes allowed for PROPER parsing —
  hard precondition: a verified cannot-corrupt-the-system story + adversarial falsification of
  the sandbox on the ingest surface FIRST. New lane, sequence with Track S/GDD.

## 5. MISSING REAL E2E (carried forward deliberately — the honest gaps)

- **G12 does not exist yet**: no e2e proves an agent with Read/Edit/Write DENIED completes a full
  read→edit→commit cycle through GDD MCP alone. This is THE dogfood proof; blocked on V3b/G13.
- **Engine-literal live e2e** (WG10): the live keystone test drives `WorkflowAgentSpawner`
  directly (Engine::new needs hylla-settings EventEmitter — dep boundary). Engine wrapper is
  covered by e2e_golden vs real subprocesses; add hylla-settings dev-dep if literal is wanted.
- **FE Playwright@scale** vs the live dogfood corpus = wave-3 (FE QA so far ran at build-time
  scale, not 64k-node scale).
- **B5 funnel residual** (WG8): behavioral conformance exercises the shared resolve_authority
  funnel, not each tool body (rmcp client feature absent) — a future schema-correct but
  funnel-skipping tool body escapes behavioral detection until G12/review.
- **cargo-fuzz on SARIF/PDF hostile inputs** (AF1) unrun.
- **No graph-op runtime benchmarks** — speed claims limited to build/test/CI walls (paper
  posture: publish nothing without methodology).

## 6. RUN IT (FE + dev db — for the dev, works today)

```bash
# 1. backend: FeApi devserver on 127.0.0.1:4952 against the persistent dogfood corpus (138MB)
cd /Users/evanschultz/Developer/hylla/hylla/main
PATH="$HOME/.cargo/bin:$PATH" cargo run -p hylla-fe-api --features devserver --bin devserver -- \
  --db .hylla/dogfood.db

# 2. FE: vite on http://localhost:1420 (graph page = /graph.html; terax shell = /)
cd app && pnpm install && pnpm dev

# graph view: pan/zoom/fold/detail over the live corpus; search + artifacts + settings UI wired.
# full desktop shell instead: cd app && pnpm tauri dev   (Tauri v2 window over the same surface)
# fresh corpus instead of dogfood: hylla ingest <path> --db <new.db>, then --db <new.db> above.
# trust popup: GDD/edit surfaces refuse until the repo/dir is trusted (settings.db, T4 dialog).
```

Devserver is dev-only (CORS + trust/settings HTTP routes for browser Playwright; FB1–4 gaps
listed in DEFERRED). `.hylla/db.sqlite3` = small scratch corpus; `dogfood.db` = the 64k-node one.

## 7. Gotchas that stay true

- Builders misuse `blocked` for non-blocking notes → read it before treating a unit as blocked.
- Builder scope-budget self-blocks are GOOD — ratify the re-split; SERIALIZE same-crate sub-units.
- Wire-contract changes sweep workspace callers in-unit; workspace nextest before push, always.
- sol falsifier: trailing `-` arg sometimes errors (retry without); a run may return no verdict —
  wrapper sets codex_ran=false and attacks on its own.
- graphify MCP tools may not load in a session (check); post-commit hook rebuilds graph.json.
- Homebrew rust shadows rustup → PATH-prefix `$HOME/.cargo/bin` for xtask/coverage.
- Memory (`~/.claude/projects/<encoded>/memory/MEMORY.md`): tier ruling, codex auth ruling,
  CI process lesson, killpg/Docker-repro method.
