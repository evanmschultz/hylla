# HANDOFF — next session (2026-07-19 · Group D ~⅔ + §0b-audit fix wave · resume = §0b)

## 0b. GROUP-D RESUME STATE (2026-07-19; audited + fix-waved same day; supersedes §2/§3 sequencing below)

- **§0b-CLAIMS AUDIT RAN 2026-07-19 (DL-79)**: every done/not-done claim byte-verified
  (proof ∥ falsification, sol xhigh ×2 + terra lens). All done-claims done-right; all
  not-done claims absent EXCEPT shadow.rs laundering (already fixed — old D6 line was
  stale). Audit fix wave landed 6 commits: `35f64c8` devserver E0004 (CI red root cause) ·
  `2d5dfb5` promote band-leapfrog guard · `fd34978` re-added-node ingest-owned edge
  retirement (4 adversarial rounds) · `de66ea6` fe-api gate parity · `703a61d` settings
  NITs · `7d972f7` omp deny key `ast_edit` (DL-62 amended). New DEFERRED: AF18 edge-owner
  column, AF19 lockfile-removal residue.
- **PUSH/CI STATE**: prior session's commits WERE pushed; that CI run FAILED both jobs
  (E0004 devserver — L1 added SettingsError::LspNotRegistered; feature-gated bin only
  builds under --all-features, which the local gate skipped). **STANDING RULE (DL-79a):
  local pre-push workspace gates run `--all-features`** — per-crate/default-features green
  ≠ push-safe. Fix wave committed, push pending quiet-machine gate.
- Decisions log DL-60..79 = authoritative wave-by-wave record.
- Prior stop's nextest (default features): 1860 passed / 0 failed / 15 skipped; 13
  HK7-class false-timeouts under CPU oversubscription, all PASS isolated. Pre-push gate
  MUST run on a quiet machine w/ no graphify rebuild in flight, or timeouts recur.
- **REGRESSION CAUGHT AT STOP**: D1's dup-identity reject (DL-63, extended to plain apply)
  fired on a duplicated god-nodes test fixture in hylla-search — a copy of the one F-D1-3
  fixed in hylla-mcp, missed because hylla-search was never in a per-unit 5-crate gate.
  Fixed (`515230a`, test-only dedup). PROCESS LESSON: when a ruling changes cross-cutting
  behavior (dup-identity reject), grep ALL crates for the affected fixture pattern, not just
  the unit's gate crates.
- **COMMITTED THIS SESSION**: SD1 (7198e12) · G12a-claude (586cdd6) · L1+F-L1 (3d694a2) ·
  G12a-2 codex/omp (388d1ad) · **D1 storage-hardening** (71e6c27) · D1c fe-api (71b1b02) ·
  **D1b ingest** (f556022) — AF7(i) arc CLOSED · **D3s working-band substrate** (1c87e8a,
  +7899 LOC, ~40 invariant tests, 9 adversarial rounds, 4 BLOCKERs + 14 executed MAJORs
  closed pre-commit). **B1 bage LSP pool SHIPPED**: lsp-pool 0bd07db pushed, **PR #39 OPEN**
  (dev merges, merge-commit not squash).
- **PUSH GATE**: push per green group (DL-24 standing consent) once the workspace gate is
  green on a quiet machine — `cargo nextest run --workspace --all-features --test-threads=4
  --no-fail-fast` (DL-79a: --all-features MANDATORY; watch HK7 flakes — PASS isolated, fail
  only under cold-build CPU contention).
- **DISCARDED (re-run next session)**: wave-12 D3 ∥ D2 was mid-build and non-compiling
  (reingest.rs id()→identity() half-migrated) — restored to HEAD, NOT committed. Briefs =
  `~/.claude/projects/-Users-evanschultz-Developer-hylla-hylla-main/eb1f0dca-203e-4d48-bc53-0921d4faa120/workflows/scripts/group-d-wave12-wf_a89edce9-570.js`;
  rulings intact. Just re-dispatch.
- **NEXT (D3 ∥ D2, then serial)**: **D3** = 4 mode-2 graph_edit MCP legs over the substrate
  (add_node→Open, add_edge→EdgeOpen, remove_edge→EdgeClose, update_metadata→content_hash
  Advance); trust-gated, registry↔router parity, flip planned:false; corpus-scope metadata
  rides the corpus-SENTINEL ArtifactRef (DL-70 r5, U2 idiom in hylla-concept); MANDATORY
  rider = migrate hylla-gdd reingest.rs test helpers op.id()→identity() (panics on edge ops,
  reingest.rs:1877/1894/1964/1972) BEFORE any fold carries edge ops. **D2** = AF8 id↔scope
  coherence + window sanity (backward/negative/i64::MIN ends — DL-78 F1 executed, DL-63/67
  routed) + model-side committedness helper; hylla-model is LEAF, check all consumers
  compile. Then → **D4** (G14-C write authority) → **D5** (G13 hylla_gdd_commit,
  gix-through-Hylla per DL-60 fork-3; PRE-REQ: unify dual head-band source — promote never
  advances artifacts.latest_version, gdd.rs:697 reads it → post-promote SessionBandMismatch
  brick, DL-79 routed) → **D6** (shadow over working band; shadow.rs laundering ALREADY
  FIXED — audit-refuted; D6 residual scope = reads.rs:451 blanket working-end carve-out
  (DL-79 routed) + AF17 adapter-clone concurrency) → **D7/D8** (worktree session + abandon/crash) →
  **L2** (GDD LSP refusal gate) → **CR1-3** → **G12a-final/b/c/d** (THE dogfood proof).
- **DEFERRED rows added this session**: AF16 (concurrent same-committed-band ingest TOCTOU),
  AF17 (libsql adapter Clone shares one connection — IMMEDIATE txn excludes connections not
  clones). Plus routed: D2 owns the backward-window model-validation class; D6 owns shadow.rs
  working-row laundering; AF7(g) ungated-Structural-sibling stays the trait-doc'd KNOWN WINDOW.
- **METHOD that worked (keep it)**: RISKY storage/GDD units = opus build / fable falsification
  + sol xhigh lens + EXECUTED probe-harness (path-dep bin crate in scratchpad running real
  libsql ops). Probes out-caught static review EVERY round; fix-the-CLASS (not the instance)
  ended each class in one structural close. Falsifiers executed counterexamples in ~14/14
  risky rounds. HARD-won gotcha: NEVER run concurrent `cargo nextest` invocations — they
  oversubscribe CPU and manufacture false 90s timeouts (recurred all session; one -j4 run).

> THE resume doc. Method: Workflow-tool orchestration; adversarial pairs (proof ∥ falsification);
> **RISKY units get BOTH the sol/xhigh lens AND an executed probe harness** (path-dep bin crate in
> session scratchpad running REAL ingests/ops — probe harnesses out-caught static review every
> XH2/XB2 round; sol recipe: `git diff -- <scope> | codex exec -m gpt-5.6-sol -c
> model_reasoning_effort=xhigh -s read-only --skip-git-repo-check -C <repo> '<brief>'`, no
> trailing `-`; seed isolated CODEX_HOME w/ mcp_servers.graphify → this worktree's graph.json);
> orchestrator-only git; graphify-first; **workspace nextest before EVERY push** (use
> `--test-threads=4`, see §1). Decisions = `docs/MVP_DECISIONS_LOG.md` (DL-1..59) · residuals =
> `docs/DEFERRED.md` (WG1-10, AF7-AF15, HK7, RM*, EG*). K5-class StructuredOutput retry-cap
> kills orphaned a fixer ~4× this session — ALWAYS recoverable: the work is in the tree, verify
> the draft + finish, never rebuild blind (§3b).

## 0. STANDING DIRECTIVES

- Ultracode to MVP feature-complete; stop only for serious architectural questions; log every
  decision; push per green group (DL-24). Dev consents live for: bage PR flow (PR #37 merged;
  **PR #38 = v0.8.1-v0.8.4 OPEN, dev merges when ready** — non-blocking, tags resolve). Session
  ended on explicit user STOP after Group C; Group D was mid-planning.
- **Tiers (DL-42)**: builders=opus; falsification=fable + sol lens + probe harness on RISKY
  (storage/GDD/MCP contract/concurrency/edge-fabrication surfaces), opus on routine; proof=opus;
  planning=fable. No sonnet/haiku except trivia.
- **QA brief clauses now STANDARD (session-proven)**: anti-fabrication 5-pack · NO placeholder
  findings rows (empty array = none) · Edit/Write tools ONLY, no shell-writes (perl -pi caught) ·
  probes confined to session scratchpad + deleted before final output (stray probe broke bage CI
  clippy) · gates = the repo's OWN CI commands (clippy --all-targets) · file-scope honesty
  checked vs git status (two understated reports caught) · **tests must probe the previously-
  false scope/shape** (two builder blind-spot tests caught) · compact structured output
  (<4000-char evidence; a verbose agent died on StructuredOutput retry cap — recover per §3b).
- **Fix the CLASS not the instance**: every XH2/XB2 lap patching an instance leaked; the laps
  that ended classes (role enums, deny-by-default, conservative-span-default, poison backstops,
  terminal audit tables) stuck. When a falsifier finds the same class twice → force the
  generalization + a stated safety invariant.
- Dependency rule: latest stable >72h old, verified + recorded in DEPENDENCIES.md (bage = ours,
  72h N/A). OUR dev/tests embeddings = OpenAI API (DL-41).

## 1. STATE (measured at close)

- Gates at close: `cargo nextest run --workspace --test-threads=4` = 1766 passed / 15 skipped
  (env-gated) / 0 failed · clippy --workspace --all-targets -D warnings clean · fmt clean.
  main = 961c1f2, pushed; gh CI watched green post-push (Docker rust:1-bookworm repro = CI2 if a
  NEW failure appears). USE `--test-threads=4` on workspace nextest — the unbounded run
  spuriously TIMEOUTs sub-second tests under cold-build CPU contention (recurred all session; NOT
  real failures, every crate passes isolated).
- **Groups A, B, C — DONE + PUSHED.** Group B (retraction stack, DL-42..52). Group C = 13 units
  over ~35 adversarial QA rounds (DL-53..59): Sk1 skill rename (1b3b840) · X0 fixtures (d9d35d0) ·
  S2a/S2b/S2c tier-2 substrate (ca79f13/8d253cf/5da03ac) · S3a checks (a1d0e24) · S3b check-packs
  (1ea4417) · EA1 (58923db) · XH1 resolver (b89a07a) · XH2 cross-file imports (1e43c7a, 6 gates) ·
  XH3 decl references (14ca8f5, 6 gates, chokepoint uniqueness) · S4 dep-nav + surface subsystem
  production-wired (35e0875) · XD1 SPEC amendment (961c1f2). Full arc + design in DL-53..59.
- **GROUP D DECK PERSISTED → `docs/GROUP_D_PLAN.md`** (byte-verified, main=961c1f2; supersedes
  the stale ~35% GDD_GAP_INVENTORY). 20 units, dependency-leveled, 13 forks needing orch
  ratification. **RESUME: ratify Fork #1 (G6 shadow-vs-working-band — planner REC = SUBSUME) +
  Fork #3 (G13 commit = gix-through-Hylla) FIRST, log a DL, then dispatch L0 = D1 ∥ D3 (deck A)
  ∥ L1/B1/G12a/SD1 (deck B).** Track V already LANDED most of GDD L0 — see the deck's
  byte-verified state table, do NOT rebuild whole-file legs / WAL / CAS / promote / mapping /
  reconcile / G14-A-B-D.
- CI at stop: 961c1f2 (code) + docs pushes all gh-green.
- Graphify: FRESH at stop (15.6M, rebuilt by post-commit hook, zero crate files newer). Re-verify
  mtime before the next wave anyway.

## 2. GROUP STATUS

- **A, B, C — DONE + PUSHED** (DL-42..59). **START HERE = Group D.**
- **bage** at v0.8.4 (tag pinned, hylla green); occurrence/import/export/scope contract complete
  through BF1-BF4. **PR #38 carries v0.8.1-v0.8.4 to bage main — pending dev merge** (tags carry
  objects, cargo resolves; not blocking). Bage-side ROADMAP owed for XH3 residual precision
  (AF15): TS §8d.1 scope binding (nested-enum/namespace/using), macro-expanded export facts,
  Python export-fact folding — all currently honest documented known-gaps, false-ambiguity or
  documented-wrong-target direction, NOT correctness blockers.
- **D — GDD critical path (NOT started, fresh fable planners needed)**: G7 → G14-C → V3b/G13
  (hylla_gdd_commit) → G6/G9 (fold AF7 eviction/versioning-hardening cluster + WG1 + AF8 here) →
  **G12 dogfood proof** (agent w/ builtin file tools denied completes read→edit→commit through
  GDD MCP alone) → CR1-3 → DL-40 LSP hard gate (trust half SHIPPED in gdd.rs, LSP/grammar
  refusal half UNBUILT) + ../bage persistent-LSP lifecycle (cross-repo).
- **E — codex Option A** (first unit: live #24135 check on 0.144.4).
- **F — wave-3/4**: Em1 embedding guard GATES E4 → E4 (fixes 0-embeddings + WG6) · Em2-Em5 ·
  Hs1-Hs2 usage skills · E6→E8 concepts · Playwright@scale · AF1 fuzz · Q3 size gate + WG9
  ruling (33.1MiB vs ≤30MiB budget — needs dev) · Q4 · /code-review ultra.
- Then the **DL-41 Luna e2e capstone** (fresh hylla-dev.db, scored rubric, corpus manifest).

## 3. GROUP D — DISPATCH FIRST (GDD critical path; fresh fable planners — never decomposed)

Sequence (from §2 + full-dogfood §4): **G7 mode-2 metadata legs → G14-C write contract →
V3b/G13 `hylla_gdd_commit` MCP tool + ingest reconcile → G6/G9** (FOLD IN here: AF7
eviction/versioning-hardening cluster + WG1 evict-edge-window + AF8 id↔scope coherence — all
adjacency-ready) **→ G12 THE dogfood proof** (agent with builtin Read/Edit/Write DENIED
completes read→edit→commit through GDD MCP + hylla_gdd_commit alone) → CR1-3 crash recovery.
Plus **DL-40 LSP hard gate** (trust half SHIPPED in hylla-mcp gdd.rs trust_gate; LSP/grammar
refusal half UNBUILT — GDD edits refuse on missing-LSP OR missing-grammar) + `../bage`
persistent-LSP lifecycle (cross-repo, we own bage; hover/goto-def/find-refs known gaps).
Fresh fable planning run first (parallel ta-rs-planning, structured decks, byte-verified GDD
seams from hylla-gdd + hylla-mcp gdd.rs); ratify forks; then build waves. GDD/storage =
RISKY tier (sol lens + probe harness). See docs/GDD_GAP_INVENTORY.md for the G0 inventory.

Then E (codex Option A) → F (embeddings/skills/concepts/hardening) → DL-41 Luna e2e capstone.

## 3a. GROUP C RESIDUALS (all landed; these are follow-up units, none blocking)

AF7 (versioning-hardening: evict forward-guard, working-band edges, per-row close — fold into
G6/G9) · AF8 (id↔scope coherence, model/apply unit) · AF9 (tier-2 CFG dominance) · AF10 (non-Rust
XH positive golden promotion when module-norm lands) · AF11 (bage ImportFact.conditional for
cfg-gated imports) · AF12 (single-parse widening) · AF13 (check snapshot-pin threading) · AF14
(check resource bounds + CLI registry) · AF15 (bage-side TS §8d.1 scope binding + macro-export
facts + Python export folding — XH residual precision). All honest documented known-gaps.

## 3b. THE WAVE RECIPE (core unchanged; §0 clause additions apply)

Plan (fable, structured decks, byte-verified seams) → orch ratifies forks (log DL) → build
waves (disjoint files parallel; same-file serialize + green-gate in-script) → QA pair per unit
pipelined → fix rounds (NITs first-class) → orch re-runs workspace nextest → commit per unit
selective-staged → push per green group → refresh handoff. StructuredOutput retry-cap kill =
treat orphan files as unverified draft: verify+finish (Sk1a recovered this way — check
journal.jsonl + tree state before rebuilding anything).

## 3c. DEV-FACING ITEMS (none blocking; surface at the right moments)

- WG9 size budget: RULED 2026-07-18 (DL-55, ≤36 MiB) — closed. HK5 ts-language-server:
  INSTALLED 2026-07-18 — closed.
- HK2 nightly /schedule routine (dev opts in, optional) · HK3 /code-review ultra thresholds
  (confirm at the Group F milestone review) · HK4 Go-era memory prune (dev-run rm, whenever).
- **bage PR #38 (v0.8.1-v0.8.4) OPEN on the `occurrence-purity` branch — dev merges when ready**
  (non-blocking; tags already resolve). Future bage lanes (ImportFact.conditional AF11; Group D
  persistent-LSP work) = same flow: branch → PR → merge-commit (NOT squash; tag pushes free).
- Luna e2e capstone needs codex SUBSCRIPTION auth live in the environment at Group F close
  (DL-41; auth.json seeding shipped W9-B).

## 4. FULL-DOGFOOD critical path (unchanged)

G7 → G14-C → V3b/G13 → G12 (+ §3.6 codex routing). G12 = THE proof.

## 5. MISSING REAL E2E (honest gaps, carried)

- G12 does not exist (Group D). Engine-literal live e2e (WG10) indirect. FE Playwright not at
  corpus scale (Group F). B5 funnel residual (WG8). AF1 fuzz unrun. No graph-op benchmarks.
- dogfood.db embeddings = 0 rows until E4 (Group F); vector search empty on dev corpus.
- XH2 py/ts/go golden POSITIVE rows SKIP-reported (module normalization partial — AF10);
  cfg-conditional imports emit Extracted pending bage ImportFact.conditional (AF11).
- Coverage floor last measured 2026-07-16 (`cargo xtask ci` 94.05%); re-run first thing or
  trust nightly coverage.yml (llvm-cov cache was cleaned — phantom -turso paths gone).

## 6. RUN IT (works today)

```bash
cd /Users/evanschultz/Developer/hylla/hylla/main
PATH="$HOME/.cargo/bin:$PATH" cargo run -p hylla-workflow --example kanban_demo -- /tmp/wf-settings.db
PATH="$HOME/.cargo/bin:$PATH" cargo run -p hylla-fe-api --features devserver --bin devserver -- \
  --db .hylla/dogfood.db --settings-db /tmp/wf-settings.db
cd app && pnpm dev   # graph.html · kanban.html · terax shell /
```

## 7. Gotchas that stay true (additions marked NEW)

- Homebrew rust shadows rustup → PATH-prefix `$HOME/.cargo/bin`.
- NEW: shell cwd resets to the BARE ROOT between some Bash calls — `cd main/` explicitly in
  every git command chain (two orch commits failed on this).
- NEW: full workspace nextest ≈ 7-10 min; under concurrent agent load tests time out (HK7
  class: hylla-harness spawn pair, hylla-cli lagom_compat serve probe) — PASS isolated; never
  accept an agent's "no flakes" without the run naming what fired.
- NEW: bage main is PR-protected (PR + required "check"); TAGS push directly and carry objects
  (cargo resolves a tag before its commit reaches main). bage lane flow: branch → PR →
  MERGE-commit (not squash — keeps the tagged sha on main history).
- NEW: root .gitignore `vendor/` swallowed a go fixture → LOCAL-green/CI-red (fresh checkout
  missed the file; the golden files==on-disk assert caught it). Fixed f6d4a60 w/ scoped
  negation. Lesson: fixture corpora with ignorable names (vendor/, target/, node_modules/)
  need `git status --short` eyeballing at commit; nested .gitignore inside a golden-enumerated
  corpus becomes an ORPHAN in the golden — put negations in the ROOT ignore file.
- NEW: `gh run watch` on "latest run" can grab a STALE run right after push — pin the run id
  AND verify conclusion against the pushed sha (`gh run list --json headSha,conclusion`).
- Wire-contract changes sweep workspace callers; workspace nextest before push, always.
- Parallel builders share ONE worktree: disjoint file sets in briefs; QA mid-wave can see
  sibling breakage (route to the owning unit, don't block).
- sol falsifier: no trailing `-`; may return no verdict → attack alone; graphify grounding
  keeps false BLOCKERs at zero; byte-verify EVERY sol finding; refuted → NIT + evidence.
- graphify MCP loads from session cwd (bare-root `.mcp.json` symlink exists); the graph goes
  stale against uncommitted work — falsifiers falling back to bytes is correct.
- `git commit` subject-line ONLY, no trailers (user CLAUDE.md overrides harness default).
- Memory (`~/.claude/projects/<encoded>/memory/`): tier rulings, codex auth + graphify rules,
  72h dep rule, Luna e2e ruling, CI killpg/Docker repro.
