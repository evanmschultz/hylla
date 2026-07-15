# HANDOFF — next session (2026-07-14 late · Groups A DONE + B 6/8 units DONE · main = b668d5b + docs commit)

> THE resume doc. Method: Workflow-tool orchestration; adversarial pairs (proof ∥ sol/xhigh
> falsification: `git diff -- <scope> | codex exec -m gpt-5.6-sol -c model_reasoning_effort=xhigh
> -s read-only --skip-git-repo-check -C <repo> '<brief>'` — trailing `-` arg errors, omit it);
> **EVERY codex dispatch gets the graphify MCP for ITS branch** (mcp_servers.graphify in spawn
> CODEX_HOME config.toml → target worktree's fresh graphify-out/graph.json; dev rule 2026-07-14);
> orchestrator-only git; graphify-first; **workspace nextest before EVERY push**. Decisions =
> `docs/MVP_DECISIONS_LOG.md` (DL-1..43) · residuals = `docs/DEFERRED.md` WG1–WG10.

## 0. STANDING DIRECTIVES

- Ultracode to MVP feature-complete; stop only for serious architectural questions; log every
  decision; push per green group (DL-24).
- **Tiers (DL-42 locked)**: builders = opus; falsification = fable + sol/xhigh lens on RISKY
  units (storage/GDD/MCP contract/concurrency), opus + terra lens on routine; proof = opus;
  planning = fable. No sonnet/haiku except trivia. Planner tier recs advisory, orch ratifies.
- Codex auth = BYO-auth OR key (subscription auth.json seeding shipped, W9-B). MCPs always
  available to agents; user+orch decide which/how-much via lagom through hylla workflows.
- **DL-41 e2e enrichment (dev 2026-07-14)**: luna via SUBSCRIPTION auth, effort=low summaries /
  raised for concept mapping; opus/fable + orch verify Luna output quality (explicit checkpoint,
  SCORED RUBRIC + corpus manifest per DL-41 amendment). dogfood.db delete PRE-AUTHORIZED at e2e
  → fresh multi-commit multi-paper `hylla-dev.db`. OUR dev/tests embeddings = OpenAI via API,
  no Ollama; contributors BYO.
- **Dependency rule (dev 2026-07-14)**: latest stable AND >72h old; every new dep VERIFIED
  (release date, yanked flag, RUSTSEC advisory-db) + recorded in DEPENDENCIES.md with date;
  registry resolution alone ≠ verification. (HYLLA.md §2 amended; csv 1.4.0 = the worked example.)

## 1. STATE (measured at close, 2026-07-14 late)

- **Gates run this close**: `cargo nextest run --workspace` = **1572 passed / 12 skipped
  (env-gated) / 0 failed** · `cargo clippy --workspace --all-targets -- -D warnings` clean ·
  `cargo fmt --check` clean (all re-verified independently by QA agents AND orch).
  **NOT run this session**: `cargo xtask ci` (coverage floor), size gate (unbuilt Q3), gh CI
  post-push — check Actions after this push lands.
- **This session shipped 17 commits** (45563de..b668d5b + trailing docs commit): DL-41
  embeddings/tiering/skills governance (sol-QA'd, 25 findings folded) · Group A complete ·
  Group B 6/8 units complete. All build units adversarially QA'd (proof ∥ falsification, sol
  lens on risky); every closed finding fixed pre-commit.
- **QA telemetry this session**: falsification lens caught, pre-commit: W1b-1 untested v1-load
  gate · Wt1 GDD-legs dropping veracity + clippy fail · Wt3 snapshot-unit collapse (activation
  would die to floor in production — sol) · Wt4 dead production weights config + double-reinforce
  · Wt2c2a same-DOI silent last-write-wins + CAS race · K8 parallel-seeder EventId collision ·
  K7 tauri-transport poller wedge. Zero false-BLOCKER sol findings this session (graphify-MCP
  grounding per new rule).

## 2. GROUP STATUS (task list mirrors this)

- **Group A — DONE**: W1b-1 (typed persist/load validation gate, e8da82d) · W1b-2 (schemars
  schema gen, c03b36f) · FE5 kanban complete K1–K8 (8efcab9, b3e4b3b, 6a3197b, 9e7384c, 418d81e,
  810511d, 8946f60): devserver `GET /workflow_events` + tauri command + client seam (both
  transports, timeouts on BOTH legs) + board fold mirror + polling hook + board UI; Playwright
  green at 375/768/1280 vs live seeded stack; kanban.html entry, 250KB budget section.
- **Group B — 6/8 DONE, 2 REMAIN**:
  DONE: Wt1 veracity port (02a6e86) · Wt2a external_facts+doi_bindings (e6ee119) · Wt2b weights
  config (6b862ce) · Wt2c1 retraction clients/parsers, csv 1.4.0 (cc4e8c2) · Wt3 activation
  side-table w/ band-unit decay (71ec9e2) · Wt4 rerank blend `score·g(veracity)·r(activation)
  +UCB` wired into `hylla serve` via cascade-resolved WeightsConfig + exactly-once served-id
  reinforce (8ef9a6e) · Wt2c2a fix-1 deterministic same-DOI conflict resolution (b668d5b).
  REMAINING (the ONLY unfinished build work from this session):
  1. **Wt2c2c-r** — REWORK the veracity-intent CAS per DL-43's 4 falsifier MAJORs (committed
     71ec9e2 as groundwork, ZERO production callers, additive + workspace-green; MAJORs verbatim
     in DL-43: version_start-only token insufficient vs same-version in-place re-apply ·
     working-band exemption leak · multi-node batch drops sibling veracity · in-memory double
     not a faithful mirror). RISKY: fable falsification + sol lens.
  2. **Wt2c2a-wire** — swap retraction pipeline's plain read-modify-write apply() (KNOWN
     lost-update race, tolerated interim per DL-43) onto the reworked CAS; bounded retry.
  3. **Wt2c2b** — CLI half, NEVER BUILT: `--doi` on doc ingest (single-root fail-loud ruling),
     `hylla ingest retractions` subcommand, typed Report::Retraction (report.rs edits ratified).
- **Groups C–F — NOT STARTED** (dispatch order unchanged): C = Sk1 atomic debrief→skill rename →
  Track S S1–S4 · D = GDD critical path G7→G14-C→V3b/G13→G6/G9→**G12 dogfood proof**→CR1–3→WG1
  + DL-40 LSP hard gate + ../bage LSP-lifecycle · E = codex Option A (first unit: live #24135
  check — approval_policy=never + MCP non-interactive on 0.144.4) · F = wave-3/4: **Em1 embedding
  guard GATES E4** (DL-41), Em2–Em5, Hs1–Hs2 usage skills, E4, E6→E8, Playwright@scale, AF1
  fuzz, Q3 size gate + WG9 ruling, Q4, /code-review ultra → then the DL-41 Luna e2e phase.

## 3. WORKED PLANS ON DISK (reuse, don't replan)

Ratified unit specs with byte-verified seam facts sit in session scratchpad JSONs (planning run
wn0eho248: W1b/FE5/weights full decomposition; wave2_specs.json / wave3_specs.json extracts).
Scratchpad is session-scoped — if gone, the decomposition method + all rulings survive in
DL-42/DL-43 and this doc; Groups C–F were never planned in detail (fresh fable planners needed).

## 3b. THE ULTRACODE WAVE RECIPE (proven this session — 17 build commits, run it verbatim)

Per group: **plan → ratify → build waves → fix rounds → commit per unit → push per green group.**

1. **Plan**: ONE Workflow run, parallel `ta-rs-planning`/`ta-fe-planning` agents at model=fable,
   read-only, graphify-first, structured-output schema `{units[]{id,goal,files,acceptance,
   test_strategy,blocked_by,risk,tier_rec}, notes, unknowns}` + anti-stub/anti-fabrication
   clauses. Planner notes = byte-verified seam facts (file:line) — gold, pass them to builders.
2. **Ratify** (orch, between workflows — never inside one): resolve every `unknowns` fork
   explicitly, log the ruling; ratify tiers (builders=opus regardless of planner rec; fable is
   the FALSIFICATION escalation); do orch-only pre-actions (cargo add w/ 72h-rule verification,
   allowlist expansions).
3. **Build wave**: ONE Workflow per wave; units grouped by DISJOINT file sets run as parallel
   lanes (same-file units serialize IN the script via sequential awaits + green-gating:
   `if (!green(prev)) return` — a failed QA stops the lane's chain, never builds on red).
   Full unit specs travel via a scratchpad JSON the agents Read (id-keyed), not inline prompt
   bloat. Builder brief: rules block (git read-only, no manifest edits, disjoint files,
   telegraphic) + spec pointer + orch rulings + "scope explodes → status=blocked with reason".
4. **QA pair per unit, pipelined** (no cross-unit barrier): proof (opus, re-runs every gate
   itself, self-report non-authoritative) ∥ falsification (fable + sol/xhigh lens on RISKY,
   opus no-sol on routine). Sol invocation from the falsifier's own Bash with a seeded isolated
   CODEX_HOME carrying mcp_servers.graphify → this branch's graph.json; every sol finding
   BYTE-VERIFIED before adoption; refuted → NIT + refutation evidence.
5. **Fix round**: new Workflow; fixers get the findings file (extract QA findings to scratchpad
   JSON) + numbered fix list; each fixer pipes into an independent proof-verify agent. NITs are
   first-class — fix them. Honest builder blocks → ratify the re-split, don't force.
6. **Close**: orch runs workspace nextest itself (even though QA did), commits PER UNIT with
   selective staging (subject-only conventional commits; overlapping-file units share one
   truthful commit — plan file-disjointness to avoid), pushes per green group (DL-24), updates
   the decision log (planner-fork rulings + falsifier-forced design changes), refreshes handoff.
   Post-commit hook rebuilds graphify; verify mtime if paranoid.

Cost telemetry this session: planning ~260k subagent tokens/3 agents; build waves 0.9–2.0M
tokens each (10–24 agents); total ~6M subagent tokens for 15 units + 3 fix rounds. Falsification
caught 7 would-be-production bugs pre-commit (§1 list) — the pair is NOT optional overhead.
Known harness edge: a StructuredOutput retry-cap kill orphans a lane (K5) — recover by treating
the orphan's files as unverified draft (verify+finish unit), and Read the workflow journal.jsonl
before assuming an empty result means no work happened.

## 4. FULL-DOGFOOD critical path (unchanged)

Bridge + read-cage DONE and live-proven (W9/G14). Remaining: **G7 → G14-C → V3b/G13 → G12**
(~6–8 units) + W1b (now DONE) + §3.6 codex routing. G12 = THE proof (agent with builtin file
tools denied completes read→edit→commit through GDD MCP alone).

## 5. MISSING REAL E2E (honest gaps, carried + new)

- G12 does not exist (blocked on V3b/G13; Group D).
- Engine-literal live e2e (WG10) still indirect.
- FE Playwright ran vs kanban_demo-seeded settings.db (3 runs, ~40 events) — NOT at 64k/95k
  corpus scale; @scale = Group F.
- B5 funnel residual (WG8) stands.
- cargo-fuzz AF1 unrun; no graph-op runtime benchmarks (paper posture).
- **Wt2c2a's veracity write races concurrent ingest until Wt2c2c-r + wire land (DL-43).**
- Coverage floor not re-measured this session (nextest+clippy only); nightly coverage.yml will
  tell, or run `cargo xtask ci` first thing.
- dogfood.db node_embeddings = 0 rows (E4 unbuilt) — vector search returns nothing on the dev
  corpus until Group F; FTS/graph-nav/kanban surfaces are the testable ones today.

## 6. RUN IT (FE + dev db — works today)

```bash
# 1. backend: devserver on 127.0.0.1:4952 vs dogfood corpus + a seeded workflow-events db
cd /Users/evanschultz/Developer/hylla/hylla/main
PATH="$HOME/.cargo/bin:$PATH" cargo run -p hylla-workflow --example kanban_demo -- /tmp/wf-settings.db
PATH="$HOME/.cargo/bin:$PATH" cargo run -p hylla-fe-api --features devserver --bin devserver -- \
  --db .hylla/dogfood.db --settings-db /tmp/wf-settings.db

# 2. FE: vite on http://localhost:1420
cd app && pnpm dev
# graph page = /graph.html · KANBAN (new) = /kanban.html · terax shell = /
# desktop shell: cd app && pnpm tauri dev
```

Trust popup gates GDD/edit surfaces until repo trusted (settings.db). `.hylla/db.sqlite3` =
scratch; `dogfood.db` = 95k-node corpus (66% SlotAnchor; enrichment sparse: 27 expresses /
14 analogous-to; 0 embeddings — see §5).

## 7. Gotchas that stay true

- Builders misuse `blocked` for non-blocking notes — read it (this session: Wt2c2a fixer's block
  was REAL and correct; scope-budget self-blocks are GOOD, ratify the re-split).
- Wire-contract changes sweep workspace callers in-unit; workspace nextest before push, always.
- Parallel builders on one worktree: DISJOINT file sets enforced in briefs; same-file units
  SERIALIZE (Wt3/Wt2c2c overlap on traits.rs/contract.rs forced a shared commit — plan around).
- LSP diagnostics lag parallel-agent trees — trust `cargo check`, not the IDE stream.
- sol falsifier: trailing `-` arg errors (omit); a run may return no verdict → wrapper attacks
  alone. Sol under graphify-MCP grounding produced ZERO false BLOCKERs this session.
- Workflow-tool StructuredOutput retry-cap kills a chain stage (K5 wave-1) — treat orphaned
  builder output as unverified draft, re-verify + finish, don't rebuild blind.
- graphify MCP loads from session cwd: bare-root sessions need the `.mcp.json` symlink →
  main/.mcp.json (EXISTS since this session; agents symlink already existed).
- Homebrew rust shadows rustup → PATH-prefix `$HOME/.cargo/bin`.
- `git commit` style: subject-line ONLY, no body/trailers (user CLAUDE.md overrides harness
  trailer default — one violation early this session, 45563de carries a trailer; do not repeat).
- Memory (`~/.claude/projects/<encoded>/memory/MEMORY.md`): tier ruling, codex auth + graphify
  rules, 72h dep rule, Luna e2e ruling, CI process lessons.
