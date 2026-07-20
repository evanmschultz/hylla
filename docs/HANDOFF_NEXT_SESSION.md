# HANDOFF — next session (2026-07-20 · Group D ~⅔ · main = 03239fe · CI GREEN · resume = §0b)

## 0b. GROUP-D RESUME STATE (supersedes §2/§3 sequencing below)

- **AUDIT 2026-07-20 (32-claim byte-verification, 8 verifiers, graphify-first)**: ALL done
  claims CONFIRMED+done-right; ALL not-done claims CONFIRMED absent. 0 mismatch, 0 done-but-
  wrong. cargo check --all-features = exit 0. File-ref drifts corrected below (D4/D5/L2 crate
  paths). CR1-3 reclassified PARTIAL. Stale running hylla MCP binary still exposes
  hylla_debrief_* wire names — SOURCE is clean (no_legacy_debrief_aliases test); rebuild binary.
- **STATE**: main `03239fe`, tree CLEAN, PUSHED, **CI GREEN both jobs**, graphify FRESH.
  First live full-repo self-ingest PASSES (DL-80): `hylla ingest repo .` → 179,128 nodes /
  72,896 edges, both Cargo.locks folded. Decisions log DL-1..80 = authoritative record.
- **NEXT = D3 ∥ D2, then serial D4→D8, L2, CR1-3, G12.** Group D is the GDD critical path;
  everything before it (Groups A/B/C, the working-band substrate D3s, D1 hardening, harness
  default-deny profiles, LSP registry) has LANDED. See §2/§3 for the unit specs.
  - **D3** = 4 mode-2 `hylla_graph_edit` MCP legs over the D3s substrate (add_node→Open,
    add_edge→EdgeOpen, remove_edge→EdgeClose, update_metadata→content_hash Advance);
    trust-gated, registry↔router parity, flip the 4 `planned:true` rows in
    hylla-mcp registry.rs:277-306. Corpus-scope metadata rides the corpus-SENTINEL
    ArtifactRef (DL-70 r5, U2 idiom in hylla-concept). **MANDATORY RIDER**: migrate
    hylla-gdd reingest.rs test helpers `op.id()`→`identity()` (reingest.rs:1877/1894/
    1964/1972 — panic on edge ops) BEFORE any fold carries edge ops.
  - **D2** = AF8 id↔scope coherence + window sanity — SnapshotWindow end<=start /
    negative / i64::MIN ends validated on the WRITE path (currently only close() guards;
    pub fields + Deserialize bypass it — DL-78 F1, DL-79 routed) + model-side committedness
    helper. hylla-model is LEAF — check all consumers compile.
  - **D4** = G14-C write authority (only a doc-comment stub today, hylla-mcp/src/
    authority.rs:162 — NOT hylla-gdd; ShadowSessionIdentity consumed nowhere, no write-handler
    reads AuthorityBinding.identity. The wired scope.rs check_write (G14-B kind-allowlist,
    gdd.rs:330/435/528/614) is a DIFFERENT gate — not the G14-C session-band authority).
  - **D5** = G13 `hylla_gdd_commit` MCP tool, gix-through-Hylla (DL-60 fork-3). PRE-REQ
    (DL-79 routed): unify the dual head-band source — promote never advances
    `artifacts.latest_version` but hylla-mcp/src/tools/gdd.rs:697 (artifact_head_band) reads
    that COLUMN → post-promote SessionBandMismatch brick (derived artifact_head_committed_band
    advances on promote, the column does NOT). Wire before the commit leg.
  - **D6** = shadow over working band. shadow.rs HEAD-unpinned laundering ALREADY FIXED
    (audit-refuted, committed-band copies) — D6 residual scope = reads.rs:451 blanket
    working-end carve-out (DL-79 routed) + AF17 adapter-clone concurrency.
  - **D7/D8** = worktree session + abandon/crash. **L2** = GDD LSP/grammar refusal gate
    (trust half SHIPPED, fails-closed, at hylla-mcp/src/tools/gdd.rs:815 trust_gate — NOT
    hylla-gdd, which has no gdd.rs; called on all leg entrypoints :341/433/524/611. LSP/
    grammar-missing refusal half UNBUILT — zero missing-grammar refusal path exists).
    **CR1-3** = crash recovery — PARTIAL: bage two-phase WAL recover() SHIPPED+tested
    (hylla-gdd coordinator.rs:150/407); GDD-SESSION stale-seq resume/abandon still UNBUILT
    (only ingest reconcile auto-cleans stranded working rows). **G12a-final/b/c/d** = THE
    dogfood proof (agent with
    builtin Read/Edit/Write DENIED completes read→edit→commit through GDD MCP alone).
- **DISCARDED (re-dispatch)**: wave-12 D3 ∥ D2 was mid-build, non-compiling (reingest.rs
  half-migrated), restored to HEAD, never committed. Rulings intact; briefs at
  `~/.claude/projects/-Users-evanschultz-Developer-hylla-hylla-main/eb1f0dca-203e-4d48-bc53-0921d4faa120/workflows/scripts/group-d-wave12-wf_a89edce9-570.js`.
- **bage**: v0.8.4 pinned + green. PR #39 (lsp-pool, B1) OPEN — dev merges (merge-commit,
  not squash). PR #38 (v0.8.1-v0.8.4) OPEN — non-blocking, tags resolve.
- **METHOD (keep it)**: RISKY storage/GDD units = opus build / fable falsification + sol
  xhigh lens + EXECUTED probe-harness. Probes out-catch static review every round;
  fix-the-CLASS (not the instance) ends each class in one structural close. E2E self-ingest
  catches what synthetic unit fixtures miss (DL-80) — keep it in the loop.
- **STANDING RULES from this session**: (DL-79a) local pre-push workspace gates MUST run
  `--all-features` — a feature-gated bin (devserver) broke CI while default-feature local
  gates stayed green. (DL-80) macOS zsh backgrounds nohup jobs at reduced QoS (bg_nice) —
  run the gate FOREGROUND or `taskpolicy -B -p <pid>`, else efficiency-core throttling
  manufactures false 90s timeouts. NEVER run concurrent `cargo nextest` invocations.

> THE resume doc. Method: Workflow-tool orchestration; adversarial pairs (proof ∥ falsification);
> **RISKY units get BOTH the sol/xhigh lens AND an executed probe harness** (path-dep bin crate in
> session scratchpad running REAL ingests/ops; sol recipe: `git diff -- <scope> | codex exec -m
> gpt-5.6-sol -c model_reasoning_effort=xhigh -s read-only --skip-git-repo-check -C <repo>
> '<brief>'`, no trailing `-`; seed isolated CODEX_HOME w/ mcp_servers.graphify → this worktree's
> graph.json); orchestrator-only git; graphify-first; **workspace nextest --all-features before
> EVERY push** (DL-79a; `--test-threads=4`). Decisions = `docs/MVP_DECISIONS_LOG.md` (DL-1..80) ·
> residuals = `docs/DEFERRED.md` (WG1-10, AF7-AF19, HK7, RM*, EG*). K5-class StructuredOutput
> retry-cap kills a fixer mid-run — ALWAYS recoverable: the work is in the tree, verify the
> draft + finish, never rebuild blind (§3b).

## 0. STANDING DIRECTIVES

- Ultracode to MVP feature-complete; stop only for serious architectural questions; log every
  decision; push per green group (DL-24). Dev consents live for the bage PR flow (PR #38/#39
  OPEN, dev merges — non-blocking, tags resolve).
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

## 2. GROUP STATUS (forward roadmap; current unit detail = §0b)

- **A, B, C — DONE + PUSHED** (DL-42..59). **D3s working-band substrate + D1 storage/harness
  hardening — DONE** (DL-60..80). **START HERE = Group D remainder (D3 ∥ D2 …), see §0b.**
- **bage** at v0.8.4 (tag pinned, hylla green). Bage-side ROADMAP owed for XH3 residual
  precision (AF15): TS §8d.1 scope binding, macro-expanded export facts, Python export-fact
  folding — honest documented known-gaps, NOT correctness blockers. PR #38/#39 open (dev merges).
- **E — codex Option A** (first unit: live #24135 check on 0.144.4).
- **F — wave-3/4**: Em1 embedding guard GATES E4 → E4 (fixes 0-embeddings + WG6) · Em2-Em5 ·
  Hs1-Hs2 usage skills · E6→E8 concepts · Playwright@scale · AF1 fuzz · Q3 size gate (≤36 MiB,
  DL-55) · Q4 · /code-review ultra.
- Then the **DL-41 Luna e2e capstone** (fresh hylla-dev.db, scored rubric, corpus manifest).

## 3a. RESIDUAL FOLLOW-UP UNITS (all non-blocking known-gaps; full text in DEFERRED.md)

AF7 versioning-hardening cluster — LANDED via D1 (71e6c27). Still open: AF8 (id↔scope
coherence → D2) · AF9 (tier-2 CFG dominance) · AF10 (non-Rust XH positive golden promotion) ·
AF11 (bage ImportFact.conditional) · AF12 (single-parse widening) · AF13 (check snapshot-pin
threading) · AF14 (check resource bounds + CLI registry) · AF15 (bage-side XH residual
precision) · AF16 (concurrent same-committed-band ingest TOCTOU) · AF17 (adapter Clone shares
one connection → D6) · AF18 (edge-owner column → G6/G9) · AF19 (lockfile-removal residue).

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

## 4. FULL-DOGFOOD critical path

D3 → D4/G14-C → D5/G13 (hylla_gdd_commit) → G12 (+ codex routing). **G12 = THE proof**: an
agent with builtin Read/Edit/Write DENIED completes read→edit→commit through GDD MCP alone.

## 5. MISSING REAL E2E (honest gaps, carried)

- Full-repo structural self-ingest WORKS (DL-80: 179k nodes / 73k edges). Still missing: G12
  (Group D) · engine-literal live e2e (WG10) indirect · FE Playwright not at corpus scale
  (Group F) · B5 funnel residual (WG8) · AF1 fuzz unrun · no graph-op benchmarks.
- dogfood.db embeddings = 0 rows until E4 (Group F); vector search empty on dev corpus.
- XH2 py/ts/go golden POSITIVE rows SKIP-reported (module normalization partial — AF10);
  cfg-conditional imports emit Extracted pending bage ImportFact.conditional (AF11).
- Coverage floor last measured 2026-07-16 (`cargo xtask ci` 94.05%); re-run first thing or
  trust nightly coverage.yml.

## 6. RUN IT (works today)

```bash
cd /Users/evanschultz/Developer/hylla/hylla/main
# Full-repo self-ingest → dogfood corpus (DL-80; --allow-dirty when tree is dirty)
HYLLA_STORAGE__DB_PATH=.hylla/dogfood.db PATH="$HOME/.cargo/bin:$PATH" \
  cargo run -p hylla-cli -- --json ingest repo --artifact-id hylla --branch main .
PATH="$HOME/.cargo/bin:$PATH" cargo run -p hylla-workflow --example kanban_demo -- /tmp/wf-settings.db
PATH="$HOME/.cargo/bin:$PATH" cargo run -p hylla-fe-api --features devserver --bin devserver -- \
  --db .hylla/dogfood.db --settings-db /tmp/wf-settings.db  # binds 127.0.0.1:4952
cd app && pnpm dev   # graph.html · kanban.html · terax shell /
```

## 7. Gotchas that stay true (additions marked NEW)

- Homebrew rust shadows rustup → PATH-prefix `$HOME/.cargo/bin`.
- NEW: shell cwd resets to the BARE ROOT between some Bash calls — `cd main/` explicitly in
  every git command chain (two orch commits failed on this).
- NEW: full workspace nextest ≈ 7-10 min; under concurrent agent load tests time out (HK7
  class) — PASS isolated; never accept an agent's "no flakes" without the run naming what fired.
- NEW (DL-80): macOS zsh backgrounds nohup jobs at reduced QoS (bg_nice) → efficiency-core
  throttling manufactures false 90s timeouts. Run the gate FOREGROUND or `taskpolicy -B -p
  <pid>` to unthrottle. `.config/nextest.toml` global-timeout = 20m — the all-features suite
  can exceed it under throttle; split by `--partition count:N/M` or run per-crate if it trips.
- NEW (DL-79a): local pre-push workspace gates MUST run `--all-features` — a feature-gated bin
  (devserver) compiled clean under default features locally but broke CI (--all-features).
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
