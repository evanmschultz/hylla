# HANDOFF — next session (2026-07-18 · Groups A+B DONE+PUSHED · Group C ~85% — remaining: XH3, S3b, S4, XD1 · main = XH2 close + docs)

> THE resume doc. Method: Workflow-tool orchestration; adversarial pairs (proof ∥ falsification);
> **RISKY units get BOTH the sol/xhigh lens AND an executed probe harness** (path-dep bin crate in
> session scratchpad running REAL ingests/ops — probe harnesses out-caught static review every
> XH2/XB2 round; sol recipe: `git diff -- <scope> | codex exec -m gpt-5.6-sol -c
> model_reasoning_effort=xhigh -s read-only --skip-git-repo-check -C <repo> '<brief>'`, no
> trailing `-`; seed isolated CODEX_HOME w/ mcp_servers.graphify → this worktree's graph.json);
> orchestrator-only git; graphify-first; **workspace nextest before EVERY push**. Decisions =
> `docs/MVP_DECISIONS_LOG.md` (DL-1..54) · residuals = `docs/DEFERRED.md` (WG*, AF7-AF12, HK7).

## 0. STANDING DIRECTIVES

- Ultracode to MVP feature-complete; stop only for serious architectural questions; log every
  decision; push per green group (DL-24). Dev consents live for: bage PR flow (PR #37 merged).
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

- Gates at close: `cargo nextest run --workspace` ~1703 passed / 15 skipped (env-gated) / 0
  failed · clippy --workspace --all-targets -D warnings clean · fmt clean. gh CI: orch watched
  the final push green before stopping — if resuming after a NEW failure, the Docker
  rust:1-bookworm repro method (CI2) applies.
- **Group B (DONE, pushed)**: retraction stack race-free on the veracity CAS — CLI d9d43f2 ·
  CAS 7932a63 (5 QA rounds, per-node anchors + 7-guard stack) · wire 0efd978 (head-aware bands,
  verb-aware idempotency, feed-poisoning hardening). 2 BLOCKERs + 9 MAJORs runtime-proven
  killed pre-commit.
- **bage v0.8.0 SHIPPED + MERGED** (PR #37, 65 checks green; commit 9ddbc22 on main): tier-2
  sites (§8b, AST-kind call shapes) · import/export facts (§8c, nested use-tree recursion) ·
  scope/binding resolution (§8d + §8d.1 terminal audit table, poison backstop, deny-by-default).
  13 adversarial rounds total. hylla pins tag v0.8.0 (7d2d576).
- **Group C landed**: Sk1 atomic skill rename (1b3b840 — wire hylla_skill_*, crate hylla-skill,
  clean break) · X0 fixtures+goldens (d9d35d0) · S2a content (ca79f13) · S2c policy (5da03ac) ·
  S2b tier-2 emission (8d253cf) · XH1 resolver (b89a07a) · S3a checks (a1d0e24) · EA1 e2e
  assert (58923db) · XH2 cross-file edges (final commit at close — SIX adversarial rounds,
  DL-54 carries the full history + fixed-point design).
- Graphify: post-commit hook rebuilds; verify mtime before dispatching planners.

## 2. GROUP STATUS

- **A, B — DONE** (see DL-42..52).
- **C — remaining 4 units** (specs inlined §3 — session planner decks are gone, these survive):
  XH3 (decl-level references, RISKY) → S3b (skill check-packs) → S4 (dep-nav slice) → XD1
  (SPEC amendment, last). XH3 blocked_by XB2(done)+XH2(done); S3b blocked_by S3a(done)+Sk1(done);
  S4 blocked_by S3b. Then: Group C push + graphify refresh + prune Wave-0-scheduled block in
  DEFERRED.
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

## 3. GROUP C REMAINING — UNIT SPECS (inlined; DL-45 ratifications stand)

- **XH3 — decl-level reference resolution (RISKY: never-guess)**. Files: hylla-ingest
  builder/code.rs + resolve/ extension + tests. Using bage extract_scopes (§8d — read §8d.1
  KNOWN-GAP rows; XB1 `self` leaf = the module bound by source_specifier), resolve identifier
  uses inside decl bodies to imported symbols → decl→decl edges with NEW relation_kind verb
  `references` (DL-45 ruling; §2.10 edge_family unit NOT a blocker). Local-first, shadowing
  respected; Undecidable/LSP-only classes (dynamic dispatch, vendoring, namespace pkgs,
  conditional) → Ambiguous-tier or no edge, NEVER guessed. Acceptance: X0 adversarial goldens
  incl. FORBIDDEN-edge asserts; shadowed-local emits NO cross-file edge; same-name-two-files
  lands per import graph never name-global. Falsification-first goldens. REUSE XH2's decl-index
  role table + member-suffix guards (they exist precisely so XH3 cannot fabricate).
- **S3b — skill check-pack composition (RISKY: MCP contract)**. Files: hylla-skill
  {skilldef.rs,lib.rs}, hylla-mcp {registry.rs,lib.rs,view.rs}. SkillDef (BFS-only today:
  name/scope_key/edge_kinds/bound) gains optional `checks: Vec<String>` naming GraphCheck
  registry entries (S3a rule_ids, e.g. tier2/resource-acquire-without-release); SkillResult
  carries the findings alongside group + suggested_next — NEVER verdicts. Unknown check name =
  typed fail-loud SkillDefError. Registry↔router U5 parity + generated docs green; skill
  without checks byte-identical (back-compat). Token-bounded output.
- **S4 — dep-nav slice (routine)**. Files: hylla-deps {manifest.rs,join.rs,nav.rs(new)},
  hylla-skill builtin fixture. Within-corpus ONLY (RM9 clone stays deferred): depends_on edges
  between lockfile-declared deps + gh_actions join via CrossSurfaceFinding; built-in skill
  (edge_kinds=["depends_on"], bound=N user-set, truncation REPORTED). ConfidenceTier on every
  edge.
- **XD1 — SPEC §1.1.11 amendment (docs-only, LAST)**. Static-resolution tier contract +
  AMBIGUOUS classes list matching SHIPPED XH2/XH3 behavior (paper posture — include the
  DL-54/AF10 known-gap enumeration + the XH2 fixed-point design: deny-by-default candidacy,
  conservative spans, explicit wrappers, guarded hops); MVP_EXECUTION_PLAN gains Xf track rows
  marked landed. QA cross-checks every claim vs file:line.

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
- bage PR-merge consent needed per future bage lane (ImportFact.conditional AF11; Group D
  persistent-LSP work) — same flow as PR #37 (branch → PR → merge-commit; tag pushes free).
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
