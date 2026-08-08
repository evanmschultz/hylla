# HANDOFF (2026-08-07 · intent restored, Session A complete · resume = START HERE, then §0-NOW)

## START HERE — RESTORE INTENT, THEN CASCADE TO MVP FEATURE-COMPLETE

**THE ONE RULE THAT GOVERNS EVERYTHING BELOW (HYLLA.md §1, first bullet):**
**Hylla hardcodes NOTHING. Users DECLARE; Hylla type-checks, runs, ENFORCES that what was declared
actually happened, and HARD-FAILS surfacing the real error.** Defaults ship as downloadable,
user-editable DEFINITIONS. Calling an agent is just running a CLI command — ONE `argv` list with
user-written placeholders. Isolation, fusion, review taxonomies, hooks: all DEFAULTS we ship and
test, never compiled-in policy.

**⚠ THAT IS THE GOVERNING CONTRACT, NOT CURRENT BEHAVIOUR. The implementation does NOT conform**,
and the gap IS the work below. Still compiled in: closed `HarnessKind`, split
`prefix/cmd/headless_cmd/args`, default-profile constructors, a closed `Node` enum with
`deny_unknown_fields` carrying `Judge`/`Fusion`, closed `HookKind`, closed 14-value MAST.

**If a unit you are about to build would compile in a workflow, fusion, review taxonomy, hook kind,
tool policy, or isolation posture — STOP. It is wrong.** Both plan personas carry an interim guard;
remove it only once the code conforms, NOT merely because the docs now do.

### D1 — DONE (`c7f451bd`). Docs now state the contract; code does not follow it yet.

`HYLLA.md` §1, `SPEC.md` §1.1.30/§14.1/§14.2, and the decisions log all state the contract and
flag the implementation as nonconforming. **Remaining doc debt, small:** `SPEC.md` §6.14 still
enumerates a closed three-harness destination matrix. (The invariant count is now **SEVEN** —
ENFORCE-THE-DECLARATION plus **EMBEDDINGS ALWAYS**, dev-ruled 2026-08-08; reconcile any doc still
saying five or six.) **The real work is now D2.**

### EMBEDDINGS — dev-ruled 2026-08-08, and it is an INVARIANT

**Every Hylla graph HAS embeddings. There is no acceptable vector-less corpus.** Ingest from ANY
surface must embed and must HARD-FAIL when it cannot; an ingest that quietly succeeds without
embedding is a DEFECT. This SUPERSEDES the CLI's shipped absent-config behaviour (missing
`models.embed_content` ⇒ proceed vector-less). WHY: graphify does NO embeddings and therefore cannot
do vector search at all — parity is the FLOOR, embeddings are how we pass it — and the embeddings
prefilter is load-bearing for concept mapping (SPEC §4.3.2).

**MEASURED STATE:** `hylla ingest` (CLI) embeds — PROVEN end-to-end against real OpenRouter
(`"embedded": 8`, 8 `node_embeddings` rows, every vector 6144 B = 1536×f32, production `top_k`
returning 5 hits with the exact-match node ranked #1). **MCP ingest and Tauri/devserver ingest do NOT
embed and still report SUCCESS** — only `hylla-cli/src/cmd/ingest.rs:191` attaches the runtime. That
is a NAMED BLOCKER for the demos, which run as workflows over MCP.

**⚠ NEVER verify embeddings with the external `sqlite3` binary's `count(*)` or `count(rowid)` on
`node_embeddings` — both report 0 on a FULLY POPULATED table** (the `libsql_vector_idx` expression
index has an empty b-tree by design and the planner picks it as a covering index). Use
`count(node_id)`, enumerate rows, or count `node_embeddings_vec_idx_shadow`. This nearly produced a
published "embeddings failed" conclusion. libsql's own engine reads it correctly; production vector
search is ALIVE and `vector.rs` now counts an explicit column so a future planner flip cannot make
every search silently return "no results".

- **§14.2 node kinds** — the single highest-leverage line in the repo. Currently
  `agent|parallel|pipeline|judge|fusion|conditional|loop` in a `#[serde(deny_unknown_fields)]` enum
  (`crates/hylla-workflow/src/def.rs`). **Primitives are `agent|parallel|pipeline|conditional|loop|
  reduce`; `judge` and `fusion` become shipped DEFINITIONS composed from them.** A user cannot
  declare a node kind today — that is where "the user supplies the taxonomy" dies.
- **§14.1 MANDATORY SPAWN PATH → MANDATORY ENFORCEMENT PATH.** Isolation is the shipped default
  declaration, enforced and fail-loud; not an immutable invariant. Same for **§1.1.30**.
- **§14.1 harness primitives** — stop enumerating a closed harness set; isolation primitives are
  declared per harness definition. Also stale: it still names `--bare`, removed from defaults.
- **Ground it on SPEC §1.1.4 `primitives-not-policy`**, which already ratifies this for agent kinds.
  You are generalizing an existing rule, not inventing one.
- **Record the missing half of lagom**: authority gating exists (`gate.rs`); **per-agent
  settings/instruction TRANSLATION between harnesses does not exist at all** (zero occurrences).
  User-definable translations, so an unforeseen harness works from day one.

### D2 — code, in leverage order. `blocked_by: D1`.

Migrations are pre-MVP noise (DL-158): **no populated DB exists, so changing a schema is free.**
Wipe every Hylla DB before e2e. Nothing here is a risky migration.

1. **Collapse `prefix|cmd|headless_cmd|args` into ONE `argv: Vec<String>`** with declared
   placeholders. Kills the two-incompatible-`HarnessProfile` bug in the same stroke: today
   `hylla_settings` uses `prefix: String` as a table key while `hylla_harness` uses
   `prefix: Vec<String>` as an argv wrapper, so **every shipped default profile row is
   un-spawnable by construction.** The settings row needs its own `name` column.
2. **Stop persisting `env`.** `crates/hylla-settings/src/harness.rs` serializes `profile.env` into
   an `env` column; a user key lands on disk in plaintext. `hylla_harness` gets this right with
   `#[serde(skip)]`. The guard test destructures `env: _` and asserts only on column names — rewrite
   it to write a real key and grep the DB file.
3. **Ship defaults as FILES, not constructors** (`defaults.rs` returns literal structs). **CORRECTED
   2026-08-08 — an earlier version of this item was FALSE and would have sent a builder down the
   wrong path:** `packaging/lagom/*.toml` are tool-AUTHORITY projections (`default-presence`,
   `[tools.X] presence`) with no `argv`/`cmd`/`timeout_ms`/`api` field — they are NOT
   harness-profile/default-definition files, so "move `defaults.rs` into those TOMLs" is not the
   unit. Defaults-as-definitions needs a NEW definition format. Separately: `lagom_config::load` has
   ZERO Rust call sites, though the projections are NOT "loaded by nothing" — repo-local
   `.mcp.json:9` and `.codex/config.toml:10` already load `researcher.toml` via the external lagom
   CLI. What is missing is any PRODUCTION workflow assembly loading a role TOML and handing its
   `Policy` to `WorkflowAgentSpawner`, so workflow-spawn containment remains UNPROVED.
4. **Typed refusal for silently discarded declarations.** The spawn path sets `profile.cwd = None`
   and overwrites `mcp_seed`/`config_dir`. The fail-loud variant already exists for omp and is
   unused on the main path. **A silently overridden declaration is the exact opposite of the
   product.**
5. **ONE production entry point for `hylla-workflow`.** `hylla-harness` and `hylla-workflow` have
   **ZERO production callers** — nothing outside those two crates depends on either. Until one
   exists, every enforcement claim in both crates is unfalsifiable and no dogfood evidence about
   them means anything.
6. **Wire `hylla.log`** — the only observation verb the hook sandbox grants is a no-op.

### D3 — parallel, NOT blocked by D1/D2

File-disjoint from both crates; their dogfood evidence is real today because the GDD loop is the
consumer-driven path where Hylla spawns nothing.

**F1 droplets B+C** (droplet A landed — check `Edge::validate` before planning) · **GDD 1-5, 6, 7,
9, 10** (start with unit 1 as a PROBE) · **`Community`→`ConceptGroup`** (~148 sites/21 files;
wire-breaking for FE) · **hardening** (`subagent_gate.py` wrapper-builtin bypass; recorder redaction
+ retention) · **NCA-2/3/4** (the durable audit substrate — nothing can be enforced without it).

> **⚠ COLLISION unchanged:** GDD ∩ rename both edit `crates/hylla-mcp/{registry.rs,lib.rs}`. U5
> requires registry↔router parity, so a lost update is a silent contract break. `blocked_by` on
> whichever runs second, or split the registry edits into a shared shallow leaf.

### D4 — genuinely blocked on D2

**WF5C · the isolation canary · G12b's profile-parity claim · G12's "every other Hylla workflow/
agent path" clause.** Running WF5C today would validate a profile shape the settings row cannot
produce — a false PASS of the "fixtures model an assumed contract" class. Then **PR1a** (BLOCKING,
touches node identity) → **G12** (mandatory stop).

### Rewrite these units before building them (they would compile in an opinion)

`HA1` (drop "non-overridable" — ship the allowlist as a profile definition) · `HA2` (say WHERE the
sandbox policy lives) · `HA3` (`--safe-mode` goes in the definition; the unit's deliverable is
proving suppression took effect) · `WF5C` (forbidden set read from the definition) ·
`MVP_EXECUTION_PLAN` lane/harness + lane/workflow-engine rows · `WAVE2_PLAN` W7 (two named
algorithms with acceptance criteria — the case that started the drift) · W8/MAST (a closed 14-value
enum; ship `mast.json` instead) · `EG2` framing · `PR1a` (state that settings.db is prompt
authority, the in-code registry a seed). **KILL as scoped: `WG4`** — it deepens the compiled-in
fusion path; re-open against the reducer substrate after W7 is demoted.

### MVP ACCEPTANCE = 3 e2e demos + pipeline model policy (DL-159 — full spec there)

MVP feature-complete = D2 units done AND three demos run e2e through REAL Hylla workflows on REAL
data, graded by the research bar (strongest candidate → verify hard → reproducibility package →
confidence label; a rigorous negative is valid). Every pipeline is a WORKFLOW, never compiled in.

- **CODE demo:** Python lib → transitive dependency closure to LEVEL 0 → REAL unreported vuln,
  confirmed by static + DYNAMIC + RUNTIME (multi-agent consensus is a prefilter, not confirmation).
- **PAPERS demo:** 15-20 papers (~50-60% math) → concept nodes → fusion workflow finds a NOVEL
  connection (not in any reference), confirmed by multiple models, worthy of a paper.
- **GRAPHIFY PARITY** and better (rename Community→ConceptGroup first).

**Pipeline models:** embeddings = OpenAI model via openai-compat Embedder HTTP (OpenRouter
`OPENROUTER_API_KEY` if it serves `/embeddings`, else OpenAI direct — same model; if NEITHER, STOP
and ask — the ONLY cost/infra stop). Summaries = terra medium via harness spawn (codex exec →
claude code fallback). Concepts/fusion = opus/sol dynamic via harness spawn. **All thinking = harness
OAUTH, never an API key** — delivered by the workflow SPAWNING the harness (the D2 crux), not the
ChatModel adapter. Track every call (model/thinking/prompt-hash/provider/corpus-hash/seed/command/
provenance) → audit.db. Prompts FIRST per node-type × action; wipe+re-ingest freely (DL-158).
**NO BUDGET CEILING** (thinking is OAuth; embeddings the only paid call).

### Open rulings

**STILL OPEN: R2** (density vs flow objective — re-weigh against DL-149's imports-weighted edge set,
do not inherit the pre-ruling draft) · **R3** · plus the **six ConceptExtension/community identifier
names** (`SPEC.md:1237-1239` reserves them for a developer ratification).

**RULED 2026-08-08 by DL-160 — do NOT re-ask:** `hylla_gdd_commit`-as-sole-commit-surface is a
shipped **DEFAULT**, not a data-safety invariant (DL-158 §4 grants override; no silent-corruption
path exists, though named residuals do) · `hylla-workflow`'s production entry point is a **shared
wiring crate with `hylla workflow run` as the FIRST caller**, MCP second (G12 does NOT require MCP
triggering) · **R4** · argv collapses to ONE `argv: Vec<String>` with a new `name` PK · the canonical
`HarnessProfile` lives in `hylla-settings`.

**Do NOT start community detection.** R1 is ruled (DL-149); R2/R3/R4 are open and none of it is
needed to dogfood. **Note `Community` is a MISNOMER** (HYLLA.md §10) — it computes a concept plus
its `expresses` members, with no Louvain/Leiden/modularity code anywhere. A graphify-parity
benchmark before the rename would compare two different things and produce a number that looks
meaningful and is not.

### Standing constraints

- **Every governance/doc edit gets a Sol falsification pass before it is done.** This caught
  BLOCKING errors in orchestrator doc output three sessions running — including a vendor-gap
  article asking for a capability that already ships. Never a formality.
- **Capability-ABSENCE claims are BLOCKED** from any doc until an accept-vs-control probe plus a
  second independent lens have tried to refute them (`docs/CASCADE_METHODOLOGY.md` §11.2).
  `--help` is NOT a sufficient oracle for the Claude CLI — real flags are hidden from it.
- **Refresh graphify BEFORE dispatching any drop**, not only after commits (§11.1). Measured: zero
  agents have ever called graphify last, and the graph only rebuilds on commit.
- **Docs state CURRENT TRUTH ONLY.** No superseded-banner archaeology, no correction narratives —
  that is context bloat. The decisions log carries dated rulings; everything else states what IS.
- Line numbers from ANY source are hints to RE-DERIVE.
- Never push without explicit consent. Never bulk-delete without explicit consent.

---

> Prior handoff (when this file was still named `HANDOFF_NEXT_SESSION.md`):
> `git show 6a599c3f:docs/HANDOFF_NEXT_SESSION.md`. **The file was renamed to `docs/HANDOFF.md` on
> 2026-08-05** — `git log --follow docs/HANDOFF.md` crosses the rename.
> History lives in `git log` and
> `docs/MVP_DECISIONS_LOG.md`, not here. **Everything below is CURRENT and ACTIONABLE.** If a block
> stops being actionable, DELETE it rather than marking it historical. This file was cut from
> 143 KB on 2026-08-05 — do not let it regrow.

## 0-NOW. CURRENT STATE

- **Re-derive the unpushed count** with `git rev-list --count origin/main..HEAD`; never quote one
  from prose. **Hosted CI is GREEN as of 2026-08-08** — latest `ci` run SUCCESS at `8b2f77d9`
  (= `origin/main`), latest `coverage` SUCCESS at `449b3fcb`. Re-derive with `gh run list`, never
  from this line.
- **Last VERIFIED full gate: `cargo xtask ci` exit 0** — 2607/2607 tests, coverage 94.81%, full CLI
  37.59/38 MiB, slim sidecar SKIPPED pending Q4, Homebrew-shadow PATH workaround applied. Re-run
  rather than trusting any number written here.
- **Session A is COMPLETE**: CI greened and pushed · docs reconciled · the A3 cascade machinery
  test ran end to end and shipped the `Edge::validate` self-loop guard (`8cb2a9a3`). Its findings
  are folded into `docs/CASCADE_METHODOLOGY.md` §11.1/§11.2 and the `cas_*` personas.
- **The audit recorder is fixed and verified** — labelled Pre/Post inputs, tail-aware truncation,
  oversize records keep input + hash, and a `SubagentStop` pass stamps unresolved calls explicitly
  (a denied call is no longer indistinguishable from a recording gap).
- Graphify: re-measure with `graphify update .`; treat any node/edge/community figure in prose as
  stale. It rebuilds on commit only — refresh BEFORE dispatching a drop (§11.1).

### What this session did (2026-08-05, research + hardening + planning)

**Phase 1 — research done. THE FINDINGS NOW LIVE IN `SPEC.md` §4.20.2 / §4.20.3 / §4.20.3a**, with
verbatim quotes, DOIs, URLs, and 2026-08-05 access dates. Read them there; they are not restated
here. What you need to know to ACT:
- The research **refuted** parts of the spec rather than confirming them: three naming candidates
  were wrong, "the resolution limit is known and contested" was false, and several citations were
  mis-routed. All corrected in place.
- **`cross-artifact concept alignment` is RECOMMENDED but NOT RATIFIED** — naming is dev-ruled
  (§4.20.1 precedent). Needs a ruling before it enters code or an article.
- **`SPEC.md` §4.20.3a carries four OPEN DEVELOPER RULINGS, R1–R4. R1 is BLOCKING** and outranks
  the objective choice: decide WHICH EDGE SET before choosing an algorithm, because modularity/CPM
  over a containment tree is **near-tautological** — it re-derives the hierarchy Hylla already
  stores. (An earlier draft called it "degenerate" and said a tree "induces no flow"; both are
  FALSE and were refuted by counterexample. See SPEC §4.20.3 item 2.)
- Recommended default, with reasoning from cited failure modes: **Leiden + CPM implemented directly
  on `petgraph` 0.8.3.** No Rust crate implements SBM inference at all.
- **Nothing here has been probed on the real graph.** The cost claim is extrapolated from a
  3.2M-node published measurement. Probe before any number enters a doc.

**Phase 1 also grilled the concept model. Verdict: REFUTED — findings in §3.** The identity core is
genuinely sound (120/120 `hylla-concept` tests pass). The refutation is at the edges, and **F1 is a
live deterministic silent-graph-corruption bug**, not a design question.

**Phase 2 — doc hardening.**
- `MEMORY.md` pruned 78 → 52 entries, **16,930 → 11,155 ch (−5,775 ch, ≈ −1,830 tok/session)**.
  **Then the whole memory layer was wiped at the developer's instruction** — all 53 files plus the
  index, archive deleted, unrecoverable. See §0-NEXT item 5 for the two rules rescued from it.
- `HYLLA.md` trimmed; §10's `hylla-search` row corrected per SPEC §4.20.4 (now reads
  "FTS/vector/CONCEPT-GROUP projections"). **Trim measured 45,377 → 42,130 BYTES (`wc -c`), −7.2%**
  — bytes, not characters (`wc -m`: 45,116 → 41,858). **DL-148's model-policy rewrite then grew it
  back up again**; net change this session is roughly −2,100 bytes. Re-measure, do not
  quote.
  **The ~36,000 target was NOT met, and the byte evidence says it is unreachable under "cut no
  rule" — treat that target as RETIRED, not outstanding.** Stripping every SHA, run ID, ms value,
  test count, coverage %, and past-build size yields only ~1,900 ch (verified: `grep -c` for all
  15 such tokens now returns 0). What remains is rules and crate-specific gotchas end to end.
  Spot-verified surviving: cosmos.gl ruling, never-port-Solid, DL-111 (×8), `[role="alert"]`, the
  eight-execution BUSY/LOCKED budget, `pnpm size`, FE3c-C serialization, NO SILENT CAPS, the G12
  deletion-manifest fixture, Sol-owns-falsification, audit fail-closed. One intentional drop:
  **DL-109**, which appeared only as a past-gate result; its governing rule lives in §5.
- `MVP_BUILD_PLAN.md` / `WAVE2_PLAN.md` / `GROUP_D_PLAN.md` marked **SUPERSEDED, retained**.
- `docs/DEV.md` did not exist — the prior handoff's item 4 was already resolved.

**Phase 3 — cascade setup.** 13 `cas_*` agents written; `/cascade` skill at
`main/.claude/skills/cascade/SKILL.md`, per-skill symlinked from the bare root; audit recorder
built and wired into both settings files with verified JSON and non-hook key parity.

### ⚠️ THE PRIOR HANDOFF'S OWN CLAIMS WERE PARTLY FALSE — verify before acting on any doc

Its Phase 2.2 stale-term list did not survive byte-verification. Recording this because it is the
second consecutive session in which orchestrator doc output failed its own QA (HYLLA.md §5).

- **`turso` — ZERO stale uses.** All 5 hits are correct: `DEPENDENCIES.md:43-45` names the REAL
  `turso` crate (ex-Limbo, a different product), and the others are deliberate rename history.
- **`dgraph` — ONE hit** (`REMEDIATION_AND_ENRICHMENT_PLAN.md:51`), and it RECORDS the DGraph
  purge. The 5 app/ hits are false positives (`buildGraphChunked`, `loadGraph`).
- **`as_of_version` — 12 files, not 8**, and nearly all are deliberate rename-history doc comments
  in `hylla-model/src/query.rs`. Only ONE genuinely stale use:
  `crates/hylla-ingest/tests/builder_code.rs:245`, an assertion message string.
- **`hylla-edit` — the claim "nothing references them" is FALSE for the plan docs.**
  `MVP_BUILD_PLAN.md` is cited by name from **13 production source files plus one test file**
  (`rg -l MVP_BUILD_PLAN --glob '!target' --glob '!docs/**' --glob '!*.md'` → 14, of which
  `crates/hylla-ingest/tests/builder_code.rs` is the test); `WAVE2_PLAN.md` from
  `hylla-workflow/src/audit_agent.rs`; `GROUP_D_PLAN.md` from `hylla-mcp/src/tools/gdd.rs`.
  **Deleting them would have orphaned 16 code citations.** They were marked superseded instead.
  Genuinely stale `hylla-edit` refs remain at `docs/WAVE2_PLAN.md:71` (W7) and `docs/GDD_GAP_INVENTORY.md:52`
  (the latter says HYLLA.md needs a fix that has already landed).

---

## 0-NEXT. MANDATE FOR THE NEXT SESSION

### 1. Finish what this session did not

- **`HYLLA.md` is over the ~40,000 warning threshold — but do NOT re-run a
  generic "trim" on it.** That was tried and the measurement above shows the non-normative text is
  exhausted. Closing the remaining ~2,100 ch requires a DEVELOPER RULING on which rules may move
  out of the always-loaded file (e.g. relocating §10's TOON to a pointer-loaded doc, or splitting
  §3's G12 preflight into `docs/`). **Do not let an agent decide that by cutting.**
- **Sol falsification: DONE, three passes, all BLOCKING, all folded in** (DL-140, HYLLA.md §5).
  SPEC §4.20.2/§4.20.3/§4.20.3a, HYLLA.md, this file, and the 13 `cas_*` agents were all written
  by the orchestrator and are NOT self-certifying. Codex 0.146.1 is installed and
  `~/.codex/auth.json` is present. Disable the researcher MCP for QA spawns.
- **Both consent-gated deletions were APPROVED AND EXECUTED on 2026-08-05. Nothing is pending —
  do NOT re-ask.** (a) The nine `ta-*.md` personas are deleted; `find .claude/agents -name 'ta-*.md'`
  → 0, `cas_*` → 13. They are recoverable from git history. (b) The memory layer was wiped
  ENTIRELY at the developer's instruction — not just the 25 superseded files but all 53 plus the
  index. `~/.claude/projects/-Users-evanschultz-Developer-hylla-hylla/memory/` is empty and the
  archive tarball was deleted by the developer, so **none of it is recoverable.** Two rules that
  lived only there are recorded in §0-NEXT item 5 below.
- Fix `crates/hylla-ingest/tests/builder_code.rs:245` (`as_of_version` → `as_of` in the message)
  with the next code wave.

### 2. Hosted CI is GREEN — the former "CI is RED" block is RESOLVED and was deleted

**Re-measured 2026-08-08 via `gh run list`: the latest `ci` run CONCLUDED SUCCESS at
`8b2f77d9` (= current `origin/main`), and the latest `coverage` run concluded success at
`449b3fcb`.** The 2026-08-05 coverage failure (five `hylla-mcp tools::ingest::tests::*` failures from
the `StorageAdapter` checkpoint-forwarding bug) is GONE: its fix reached origin, and green runs after
it confirm the diagnosis was correct.

**Standing rule, since this block was stale for days:** re-derive CI state with
`gh run list --limit 5 --json conclusion,headSha,name` before acting on ANY claim about it, and pin
verification to an exact SHA after each push. Never quote a CI verdict from prose.

### 3. F1 — fix via cascade, IN PARALLEL (dev-ruled 2026-08-05)

§3's **F1 is a live silent-corruption bug**, not a design question. The developer ruled it be fixed
**in parallel** via `/cascade` — not serialized ahead of other work.

**Staging, so this does not conflict with START HERE:** droplet A (the self-loop guard) is pulled
forward into **Session A3** as the cascade machinery test. **Session C's F1 branch is then droplets
B and C only.** Check `Edge::validate` for the guard before planning; if A3 did not land it, C
carries all three.

**F1 parallelizes cleanly against the other branches.** It touches
`crates/hylla-concept/src/handlers/link.rs` and `crates/hylla-model/src/edge.rs`, which the GDD and
rename branches do not. **But note the GDD ∩ rename collision on
`crates/hylla-mcp/src/{registry.rs,lib.rs}` documented in START HERE — those two are NOT mutually
free, and that pair needs a `blocked_by` or a shared shallow leaf.** F1 vs either of them is free.

**Recommended shape** — droplet A is the cheap piece and closes the **self-loop class only**; the
slug-collapse and dangling-endpoint arms need B and C:
- droplet A: self-loop guard in `Edge::validate`. **Likely TWO production symbols** (a new
  `EdgeError` variant + the `validate` arm) — see START HERE A3 for the full contract question,
  including the fact that `expresses`/`analogous-to` are relation kinds, not edge families.
  **⚠ SEQUENCING — droplet A is ALSO the Session-A3 cascade machinery test (see START HERE).**
  It is deliberately the same unit, not a duplicate. If A3 landed it, **Session C's F1 branch is
  droplets B and C ONLY** — do not re-plan A. If A3 did not land it (cascade defect, or A3 was
  skipped), Session C's F1 branch carries all three. **Check `Edge::validate` for the guard before
  planning this branch.**
- droplet B: stop `handlers/link.rs` collapsing homonyms through the slug `HashMap`; carry exact
  sense ids instead
- droplet C: regression test using two opaque `{mode:"new"}` homonym senses — the current 3
  `link_corpus` tests use none, which is why this survived
- **RISKY: yes** — it writes graph edges. Needs proof ∥ Sol falsification plus an executed probe.

#### 3 (cont.) — the remaining concept findings still need a ruling

§3's **F1 is a live silent-corruption bug**, not a design question. It needs a build unit.

### 4. Then plan to MVP feature-complete, and run G12

**A VERIFIED CONSTRAINT THAT CHANGES THE PLAN — do not re-litigate it, it was checked with bytes:**
the mandate preferred "codex terra/sol" for G12's model tiering. **They cannot serve.**
`crates/hylla-llm/src/openai_compat.rs:1` is the ONLY adapter and speaks HTTP `reqwest` against
`/v1/chat/completions` + `/v1/embeddings`. `codex --help` exposes no openai-compat server —
`mcp-server` is stdio MCP; `app-server`/`exec-server` are experimental Codex-specific protocols.
**There is no subprocess/CLI `ChatModel` adapter.** So either:
- **(a) use an openai-compat provider (OpenRouter/OpenAI) for BOTH tiers** — recommended, no new
  code; or
- **(b) build a subprocess `ChatModel` adapter** — a real, spec'd unit, not a G12 side quest.

Model tiering itself stands as dev-ruled: **smaller model + less thinking for block summaries;
larger model + more thinking for concept connections.** Embeddings via OpenRouter/OpenAI; OUR
canonical embedding evidence uses the OpenAI API (DL-41).

G12 requirements that are NOT optional (HYLLA.md §3): fresh `HYLLA_DATA_DIR`, empty
current-schema corpus/settings/audit DBs, empty blob store, empty explicitly-configured GDD WAL
dir — never migrated or reused. Manifest every resolved path. Deleting the legacy dogfood DB is a
SEPARATE preflight requiring exact canonical/`lstat` identity, device/inode, link count, byte size,
and SHA-256 match against `docs/fixtures/G12_LEGACY_DOGFOOD_DELETE.json`. **Never infer the
deletion target from a generic corpus override; never delete the versioned FE3b fixture.**
**PR1a is BLOCKING** (§1.3). **Verify every artifact type actually parses** — a silent parse gap
invalidates the run. **The e2e MUST be able to come out NEGATIVE.** Findings that could not
disprove anything are not findings.

### 5. Two rules that lived ONLY in the wiped memory layer — now recorded here

The memory layer was deleted entirely on 2026-08-05 and is unrecoverable. Everything in it was
either already in `HYLLA.md`/this file or genuinely dead, **except these two:**

- **Codex-failure fallback is the BUILT-IN Agent tool, never the API.** On `codex exec` failure
  (exit 143 / `CODEX_EXHAUSTED`), re-dispatch the SAME role via the Agent tool — subscription
  billing. **NEVER `claude -p`, never `ANTHROPIC_API_KEY`.** Note this is a DIFFERENT case from
  HYLLA.md §12's carve-out, which permits headless `claude -p` for codex-ORCHESTRATED MVP dev
  under stated controls. Now encoded in DL-148 and the falsification personas.
- **The dogfood DB delete is PRE-AUTHORIZED** (dev, 2026-07-14) — wiping it for a fresh
  multi-commit/multi-paper corpus was approved in advance. **This does NOT waive HYLLA.md §3's G12
  deletion preflight**, which still requires exact canonical/`lstat` identity, device/inode, link
  count, byte size, and SHA-256 match against `docs/fixtures/G12_LEGACY_DOGFOOD_DELETE.json`.
  Pre-authorized means "do not re-ask for permission", not "skip the verification".

### 6. NEW UNITS opened 2026-08-07 — harness authority + isolation

All four came out of a research + adversarial pass whose first draft was BLOCKING. **None is
implemented; do not read the governing DLs as descriptions of current behaviour.**

- **HA1 — replace the deny set with the DL-156 allowlist floor.** `adapters/claude.rs` emits
  `permissions.deny` from `DEFAULT_DENY_TOOLS`; DL-156 requires a non-overridable exact built-in
  allowlist + a SEALED SERVER-SIDE MCP projection (note: `--strict-mcp-config` pins server CONFIGS,
  NOT the tools a server advertises — it is not an MCP-tool allowlist). `profile.rs::validate()`
  performs no capability check, so nothing structurally prevents widening today. **WF5C is the
  implementing/proving unit.** Per-adapter caveat: `adapters/omp.rs` has NO structural
  tool-removal surface ("these tools STAY ADVERTISED") — the floor is UNENFORCEABLE on omp until
  upstream provides one. Record it; do not pretend otherwise.
- **HA2 — ADOPT the settings sandbox.** `sandbox.filesystem.denyRead`/`denyWrite` are OS-enforced
  and ship today; Hylla uses NEITHER (`grep denyRead|denyWrite crates/hylla-harness/` → nothing).
  Canary evidence: the `Monitor` denylist bypass returned `cat: ./secret.txt: Operation not
  permitted` under sandbox, and the secret without it. A RunDir supplies cwd, NOT confinement —
  `..` and absolute paths escape it. This was wrongly written up as an upstream gap; it is OURS.
- **HA3 — replace `--bare`'s suppression without breaking OAuth.** `--bare` is out of the shipped
  defaults (DL-155) because it forces API-key auth, but its settings/hooks/plugin suppression went
  with it. **`--safe-mode` is the leading candidate** — documented as disabling
  CLAUDE.md/skills/plugins/hooks/MCP while "auth, model selection, built-in tools, and permissions
  work normally." Its composition with explicitly injected settings/MCP/plugins is UNVERIFIED.
  Do NOT use `--setting-sources ""` in a shipped default: the empty-string form is undocumented.
- **HA4 — the F2/F5 real-binary isolation canary.** "No parent inheritance" is NEITHER implemented
  NOR proven: the adapter appends only `--settings --mcp-config --strict-mcp-config`, and
  `--settings` is ADDITIONAL settings, so omitted keys still inherit. The canary must inject
  sentinels into every context source and assert absence in the spawned process's real payload.
  Gates ARTICLES.md F2 and F5.

### Standing constraints
- Every governance/doc edit gets a Sol falsification pass before it is done (DL-140, §5).
  **This has now caught BLOCKING errors in orchestrator doc output three sessions running** —
  most recently three CRITICAL false claims, including a vendor-gap ask for a capability that
  already ships. Treat it as load-bearing, never a formality.
- **Capability-ABSENCE claims are BLOCKED from any doc** until an accept-vs-control probe plus a
  second independent lens have attempted refutation (`docs/CASCADE_METHODOLOGY.md` §11.2).
  `--help` is NOT a sufficient oracle for the Claude CLI — real flags are hidden from it.
- **Refresh graphify BEFORE dispatching any drop/wave**, not only after commits
  (`docs/CASCADE_METHODOLOGY.md` §11.1). Measured in A3: 12/17 agents called graphify first,
  ZERO called it last, and the graph only rebuilds on commit — so within a wave agents query a
  graph predating all uncommitted work.
- Line numbers from ANY source — graph, handoff, dispatch brief — are hints to RE-DERIVE.
- Never push without explicit consent. Never bulk-delete without explicit consent.

---

## 1. THE DECISIVE FINDING — BUILT, TESTED, NEVER WIRED

Four capabilities are implemented, green in isolation, and NOT REACHABLE IN PRODUCTION. **This —
not unit count — is why Hylla cannot be dogfooded.** Per-unit QA cannot see it; only cross-seam
audit does.

1. **You cannot edit one line of Hylla CODE through Hylla.** `SettingsDb::lsp_set`
   (`crates/hylla-settings/src/lsp.rs:63`) has ZERO production callers — every call site is under
   `#[cfg(test)]`. No `hylla lsp` CLI subcommand, no devserver/Tauri write route. So `lsp_gate`
   fail-closes and every `edit_region`/`create_file`/`move_file` on a `.rs` file is REFUSED.
   **Nuance:** non-code files ARE writable by design (`hylla-mcp/src/tools/gdd.rs:3506-3515`,
   `:3539` exempt Markdown/Text/Json/Yaml/Toml/Xml/Makefile so G12 can write plain+config files).
   GDD works for docs TODAY and is dead for code. The product thesis is switched off with no switch.
2. **Prompt templates are WRITE-ONLY w.r.t. generation.** CRUD surfaces exist (devserver `/prompt`,
   Tauri `hylla_prompt_*`, FE e2e coverage). The real defect is narrower: **NO generation path ever
   READS a settings prompt template.** `hylla-llm`'s registry is consumed outside its crate only by
   `hylla-concept/src/analogy/verdict.rs`, and `hylla-mcp/src/tools/enrich.rs`'s
   `EnrichmentContextOutput` has NO prompt field. Enrichment cannot produce grounded summaries.
3. **The prompt registry is keyed on a vocabulary structural ingest never emits.**
   `hylla-ingest/src/builder/code.rs:695` mints `format!("code.{}", block.kind)` where `block.kind`
   is the RAW TREE-SITTER GRAMMAR KIND — `code.function_item`, `code.struct_item`. But
   `from_bage_kind` (`hylla-llm/src/prompts/mod.rs:83-99`) expects a NORMALIZED taxonomy
   (`"function"`, `"struct"`). Every declaration in every language fails `prompt-unregistered`
   EXCEPT Ruby's bare `method`/`class`/`module`, which coincidentally match. **Not a mapping
   patch:** grammar kinds are per-language and unbounded. `builder/code.rs:345` shows TIER-2
   already uses canonical `code.<Family>`; tier-1 never adopted it. Normalizing tier-1 kinds
   touches NODE IDENTITY, so this is a design unit. **PR1a is BLOCKING**; its three files were
   REVERTED 2026-08-03 — tests passed while real data would fail, because fixtures fed the registry
   its own vocabulary.
4. **`hylla serve` with no authority tuple binds UNRESTRICTED** —
   `crates/hylla-cli/src/cmd/serve.rs:90-92`. All narrowing comes from lagom arg-pins only.

## 2. DUPLICATED-LOGIC CLASS — hand-written `impl Storage for X` forwarders

`rg "impl Storage for" crates/` = **14 hand-written implementations.** Two are PRODUCTION
forwarding newtypes (`tools/ingest.rs`, `tools/skill.rs`); the rest are test-side with the same
gap. **Every time the `Storage` trait grows, ~14 sites must be updated by hand, and any missed one
silently inherits a fail-loud default.** A manual mirror maintained by discipline, not by the type
system. ICKPT is the receipt: five new methods, two production forwarders not updated, CI red.

`contract.rs` contains ZERO checkpoint methods — the contract suite does not cover ICKPT, so a
"faithful double" would NOT have caught this. `InMemoryStorage` lives solely in
`hylla-test-support/tests/self_test.rs` (~2.8k lines); deleting it is a SEPARATE, smaller question
and is NOT the fix.

**FIX DIRECTION — needs a developer ruling, do NOT execute unasked:** (i) a blanket
`impl<T: Deref<Target = dyn Storage>> Storage for T` or a delegating macro so a wrapper cannot
silently omit a method; (ii) give the checkpoint methods NO default body so every impl must decide
explicitly and the compiler enforces it; (iii) extend `storage_contract_suite` to cover the
checkpoint surface. **(ii) + (iii) together would have made this failure impossible.**

### MANDATORY SWEEP — find every other instance of the class

Report findings with `file:line`, severity-tagged per DL-139. Do not fix silently.

1. **Hand-written forwarders over a port.** For each port run `rg "impl <Trait> for"`: how many
   hand-written impls, and would adding a defaulted method silently break any? Check
   `Embedder`/`ChatModel`/`AnalogyJudge`, `DocLoader`/`BlobStore`, the parser port. A wrapper that
   FORWARDS is duplication; a genuinely different adapter is not.
2. **Semantics restated in more than one place.** CAS/ABA guards, forward-only window closing,
   scope/branch validation, digest canonicalisation, fail-loud refusal predicates.
   `reject_applied_checkpoint`'s 13 call sites are a good start: shared gate, or seven copies?
3. **Vocabularies defined twice.** PR1a IS this class. Find every other place two subsystems name
   the same concept differently — node kinds, edge families, scope keys, error tags, MCP wire names
   vs internal enums. **§3's F1 is a newly confirmed instance.**
4. **Fixtures modelling an assumed contract instead of the real producer's output.** Verified
   instances: the tautological vector assertion, PDF tests early-returning PASS when Pdfium is
   absent, PR1a's fixtures. For every hand-built fixture: does a PRODUCTION path emit this shape?

**This sweep is higher value than any single pending unit.**

## 3. CONCEPT MODEL — grill findings (byte-verified 2026-08-05, all line numbers re-derived)

`cargo nextest run -p hylla-concept` = **120 passed, 3 skipped.** The identity core survived a
genuine attempt to break it. These are the edges.

### BLOCKING

- **F1 — E8 slug-collapse silently writes a self-loop / dangling `analogous-to` edge.** VERIFIED,
  with a deterministic repro needing no LLM for the ID collapse.
  **Path corrected 2026-08-05: the file is `crates/hylla-concept/src/handlers/link.rs`, NOT
  `analogy/link.rs`** — the original grill report's path did not exist and was propagated here
  unchecked. Re-derive before acting. `handlers/link.rs:117` builds
  `by_slug: HashMap<&str,&Concept>` — **last-wins on duplicate slug**; `link.rs:213-225`
  `ordered_ids()` reconstructs a LEGACY `__corpus__@concepts/<slug>` id via
  `ConceptSlug::from_raw`, so opaque `sense/<uuid>` senses are structurally unreachable. Submit two
  `{mode:"new"}` homonyms with slug `closure` in different domains, then `hylla_link_corpus` with
  both → the judge compares sense B against itself → an edge with `from == to ==
  __corpus__@concepts/closure`, **a node id neither sense owns and which may not exist.** Nothing
  rejects it: no self-loop guard (`rg "from == .*to|self_loop"` → empty), no write-side endpoint
  existence (`storage-libsql/src/apply.rs:1799-1801` says so verbatim), `Edge::validate` silent.
  Zero test coverage — the 3 `link_corpus` tests use no opaque ids. Falsifies SPEC:228 clause (c).
- **F2 — no production path creates a concept alias.** `concept_sense_alias_node` has only
  `#[cfg(test)]` callers. `refine.rs` is **1,339 lines / 26 fns with zero consumers workspace-wide**
  — `RefineOp::compile` produces `Vec<RefineIntent>` that nothing executes. The alias feature is a
  planner plus a 14-variant validator defending a state no shipped code can produce.

### MAJOR

- **F3 — `Community.summary` returns the SLUG because of a factually false docstring.**
  `hylla-search/src/analytics/community.rs:36-45` claims submit "only persists
  id/scope/kind/name"; `hylla-concept/src/mint.rs:147` persists
  `content: Some(concept.summary...)` and a passing test proves it. Every `hylla_community` and FE
  `GraphView` response ships the slug while the real grounded summary sits unread.
- **F4 — agent-produced `expresses` edges are stamped `human-curated`.** `submit.rs:556`
  (`algo_provenance`), with `submit.rs:557`'s
  `confidence: 1.0`, on an agent-facing MCP tool. SPEC:663 defines
  `algo_provenance_allowlist=[human-curated]` as the filter for consumers that trust only
  human-curated edges. **That filter is defeated** — it returns every LLM-extracted edge.
- **F5 — `hylla_link_corpus` writes corpus edges with no authority resolution.** `run_link_corpus`
  has `check_tool` but no `resolve_authority`, unlike `run_community` and
  `run_concept_extract_ready`. Inputs pass through `ConceptSlug::from_raw`, which does not
  validate. With F1's missing endpoint guard, an agent can mint edges between arbitrary
  non-existent node ids.
- **F6 — docstring contradicts implementation.** `hylla-model/src/edge.rs:182-183` asserts
  endpoints "are validated for existence at the storage layer"; `apply.rs:1799-1801` states the
  opposite verbatim.
- **F7/F8 — pre-DL-116 contract still asserted in docs.** `hylla-concept/src/slug.rs:9-12,19-21`
  ("ONE-global-physical-node-per-slug", "the exclusive cross-artifact join key") and
  `hylla-mcp/src/tools/analytics.rs:392`. Contradicts `sense.rs:3-5` and SPEC:228.

### MINOR
F9 `Concept.domain` is never persisted (cross-domain analogy depends on the caller re-supplying it)
· F10 `link.rs:242-246` `stream.next()` silent pick-first · F11 `has_physical_history` full-corpus
scan per call · F12 `Registry::load` materializes the whole registry per resolve — **up to 3× per
batch item, not 4×** (`resolve.rs:176,210` load once each; `submit.rs:337-369` uses at most two,
CAS-drift recovery at `submit.rs:669-675` adds one) · F13 `expresses` node_ids not deduplicated · F14 empty summaries silently degrade the
ambiguity payload · F15 YAGNI: `refine.rs` is inert weight.

### `Community` → `ConceptGroup` rename inventory (ready to become a build unit)
**≈148 in-scope sites across 21 files, plus 1 file rename** (`analytics/community.rs` →
`concept_group.rs`): 52 Rust · 63 MCP (incl. wire name `hylla_community`, and `communities:` /
`include_communities` which are **wire-breaking** for FE) · **0 CLI** (proven: `rg -i communit
crates/hylla-cli/` → exit 1) · 16 FE/TS · 1 packaging (`packaging/lagom/researcher.toml:53`) ·
~16 docs. **MUST NOT be renamed** (30 code + 11 doc sites): open-source/user "community" prose,
the `mlx-community/…` HuggingFace org name, and the graph spike's `generateGraph.ts`/`GraphSpike.tsx`
synthetic clusters — that is the CORRECT network-science usage. **graphify's own `get_community` is
a DIFFERENT PRODUCT and out of scope.**

## 4. OTHER OPEN QUESTIONS — tagged VERIFIED / SUSPECTED. Do not treat SUSPECTED as fact.

- **VERIFIED, CAUSE UNKNOWN — a 6-day-old orphaned MCP stack held the corpus DB open.**
  `lagom serve` → `hylla serve` ran 2026-07-28 → 2026-08-03: a live instance of the lagom orphan
  class fixed in 0.1.1 (LGM-2), running the OLD binary, so it could never reap itself.
  Measurements taken while it ran may be suspect. **Investigate:** does Hylla itself orphan MCP
  children, and does anything else hold the corpus open across sessions?
- **RESOLVED 2026-08-05 — the sealed researcher's 0 nodes is NOT a bug. The DB is simply empty.**
  Probed with the real binary, real config, and a real MCP call. `lsof -p` on the live server shows
  fd 6 = `main/.hylla/codex-researcher/hylla.db` — the intended path. All 15 tables have 0 rows;
  `artifacts=0` and `ingest_checkpoints=0` prove **ingest has never run against this root.**
  Refuted: wrong path, scope/branch filter, `-dev` release-vs-debug split
  (`hylla-config/src/data_dir.rs:156,222-227` — explicit `data_dir`/`HYLLA_DATA_DIR` is used
  verbatim), lagom arg pins (`packaging/lagom/researcher.toml` pins only
  `hylla_search.args.reinforce`), and schema mismatch. **Control: the same binary + same tool +
  same `hylla`/`main` triple against a copy of `dogfood-fe3b-e4c0.db` returns 179,128 nodes.**
  **FIX: just ingest into that root** —
  `HYLLA_DATA_DIR=<repo>/main/.hylla/codex-researcher hylla ingest repo …` for
  `artifact_id=hylla, branch=main`. Nothing else is broken.
- **NEW, VERIFIED, FAIL-LOUD VIOLATION (latent) — an absent corpus is SILENTLY AUTO-CREATED empty.**
  `.codex/hylla-researcher.toml:4` sets `data_dir = ".hylla/codex-researcher"` — **relative and
  cwd-resolved.** Proven: running the same binary with the same absolute config from a different
  cwd materialized a brand-new empty corpus there instead of failing. Both current launchers
  compensate by accident (`.mcp.json` via `HYLLA_DATA_DIR`, `.codex/config.toml:35` via `cwd`), so
  it is latent, not active — but it would silently reproduce this exact zero-node symptom for any
  client launched elsewhere, and it contradicts §3's fail-loud bar. **Fix: absolute `data_dir`, and
  a fail-loud distinction at serve startup between "corpus absent" and "corpus present but
  empty".** Also note `docs/MVP_DECISIONS_LOG.md:3361`'s claim that `.codex/config.toml` uses
  "absolute anchors" is true for binary/profile/config args but NOT for the data root.
- **UNEXPLAINED — a recorded SHA-256 does not match.** `docs/MVP_DECISIONS_LOG.md:3374-3375` says
  the isolated researcher corpus "remains byte-identical at `5fdcd59e…`". Measured 2026-08-05:
  corpus `4364df1a…`, settings `7d37c79f…`. Neither matches. Stale record, or a different file —
  not chased.
- **CAUTION on the "15,808 nodes" figure.** That is **graphify's** graph (`graphify-out/graph.json`,
  whose edge key is `links`, not `edges` — reading `edges` yields nothing, which is NOT the same as
  the graph having no edges), NOT a Hylla corpus. The populated Hylla corpora are
  `dogfood-fe3b-e4c0.db` / `dogfood.db` at ~182,801 nodes. Do not compare the two as if they
  measured the same thing — this handoff did exactly that before being corrected.
- **VERIFIED, RULING PENDING — ICKPT needs TWO HYLLA amendments.** It adds
  `apply_ingest_candidate` and `finalize_ingest_candidate` as trait-level write entrypoints where
  §1 enumerates `apply` + `apply_cas` + `promote_working` exhaustively; and it REPLACES the ratified
  structural-ingest crash-recovery model ("atomic apply + run journal → wipe+redo") with
  durable-checkpoint + idempotent replay — zero `journal` references remain in `pipeline.rs`.
  **No developer ruling given; the code is COMMITTED and PUSHED ahead of it.**
- **VERIFIED, UNRESOLVED — `L2`'s replacement vector assertion has no production-path falsifier.**
  MAJOR: the score bound's discriminating power is argued from the test's own query vector.
- **VERIFIED, UNRESOLVED — `WFAUTH`'s `AuthorityShape::Pair` removes the fail-closed mint backstop
  for pair-shaped tools that are NOT WgS**, notably the PRIVILEGED `hylla_ingest`. Mitigated ONLY
  because no shipped profile keeps it — a coincidence, not a control.
- **VERIFIED, PENDING — `ICKPT-M`** (`ALTER TABLE ADD COLUMN` can never install a table-level CHECK,
  so a pre-fix DB keeps a permissive one forever) and **`SVCHK`** (`snapshot_versions` NULL-pairing
  has no CHECK; a naive one collides with F8's deliberate fail-loud handling of legacy rows —
  POLICY ruling required, orchestrator rec is keep F8).
- **VERIFIED — `MCPID`:** Hylla's MCP server advertises itself as `rmcp` 2.1.0 because `hylla-mcp`
  never overrides `get_info`.
- **VERIFIED, NEW 2026-08-05, SECURITY — the subagent git gate is trivially bypassable.**
  `.claude/hooks/subagent_gate.py:95-104` inspects only the FIRST executable basename in a shell
  segment, so `git commit` is denied but **`command git commit` passes with exit 0 and no
  denial**. All 13 `cas_*` personas carry `Bash`, so `docs/CASCADE_METHODOLOGY.md:265-267`'s claim
  that "tools allowlists enforce role separation" is FALSE for git. The orchestrator-only-git rule
  (HYLLA.md §6) currently rests on persona prose plus the tool-call audit, not on the gate.
  **Fix the gate to resolve wrapper builtins (`command`, `builtin`, `env`, `nohup`, `xargs`,
  `sh -c`) before matching.** Not fixed this session — it is code, and this was a docs session.
- **VERIFIED, NEW 2026-08-05 — the new `agent_record` sink stores tool payloads UNREDACTED.**
  Mode is now `0600` and ids are path-sanitized, but inputs/responses may contain credentials or
  document contents and are written verbatim to `.claude/agent-records/`. **Add redaction and a
  retention/GC policy before this is relied on**, and keep the dir out of any archive that leaves
  the machine. Append atomicity is best-effort only (no lock/fsync; `PIPE_BUF` does not govern
  regular-file appends), so a malformed line is a RECORDING GAP and must fail closed, never be
  read as evidence of what an agent did.
- **VERIFIED — the agent audit hook has a two-mode failure the error log does not distinguish.**
  **These two counters are LIVE and move every time an agent runs — they were observed going
  93→97→99→101 and 168→173 within a single session. Re-measure; never treat the printed figure as
  current.** At one 2026-08-05 snapshot `agent_audit_errors.log` held 93 `transcript_unresolved`
  lines while **168 `.toon` audits DO
  exist** in `main/.claude/agent-audits/` — the hook succeeds at `SubagentStop` and fails the
  benign `PostToolUse` race, because for BACKGROUND agents the Agent tool returns before the
  transcript file is written. A REAL miss is currently indistinguishable from that race. The new
  `agent_record.sh`/`.py` recorder is the per-call stream; `agent_audit.py` remains the
  end-of-run summary. They are complementary, not alternatives.
- **SUSPECTED — the recurring defect class is "tests model an assumed contract, not the real
  producer's output."** See §2 item 4. Invisible to per-unit QA.

## 5. ORDERED PATH TO DOGFOODING

1. **Expose LSP registration** (`hylla lsp set/list/remove`, or make the L2 gate config opt-in).
   Nothing else matters until this lands — everything downstream is untestable on real Rust.
2. **Add `hylla_gdd_read{node_id}`** returning region bytes + current `region_hash` (plus a
   whole-file variant). Without it "agents never use built-in file tools" is unimplementable and
   every edit is a blind rewrite.
3. **Add a parse floor** — reject an edit whose post-edit tree has ERROR nodes before commit; stop
   `ScopeLost` from silently closing a node when the real cause is a syntax error.
4. **Mint new declarations in the fold** — emit `WorkingSetOp::Open` for post-edit blocks with no
   pre-edit row, or at minimum fail loud with the untracked count.
5. **Non-destructive exit** for disk-landed/graph-rejected: a path-scoped `hylla_gdd_rederive`.
6. Wire `rename_changeset` into `move_file` (G10) · 7. `hylla_gdd_status` · 8. **G12b — see the
   ⚠ box in START HERE: its numbered POSITION here is disputed. It is a derived artifact that goes
   stale whenever units 2, 5, or 7 register a tool; recommendation is to model it as a `confluence`
   blocked_by all three, plus a gate drift check. Pending a developer ruling.** G12b regenerates
   `packaging/lagom/gdd-editor.toml` from the live registry · 9. strengthen the concurrency lock
   (disk-hash-vs-graph `file_raw_hash` equality, not XOR) · 10. reconcile GDD docs.

**SEQUENCING RULING: dogfooding does NOT require MVP feature-complete.** The concept lane
(`E7b-2B`/`E7c`/`E8`), `FE3d`, `Q4`, `GPAR-PRE`, `PR1b`/`PR1c` are NOT needed to use GDD. A working
dogfood loop is ~11 units (GDD 1-5, `WFAUTH-2/3`, `G12b`, `NCA-2/3/4`, `WF5C`) vs ~28 for full MVP.
**Build the remaining lanes THROUGH Hylla** so the rest of the roadmap becomes dogfood evidence.

## 6. PRE-PUSH GATE RECIPE

Run only when all builders/reviewers are idle and no other Cargo process is active. Bounded units
accumulate into one coherent code wave; run this once on the final combined tree, then push and pin
CI to that exact SHA. Documentation-only changes ride with the next code wave.

**Copy-pasteable. `GATE_TARGET` must be exported ONCE and then carried by EVERY Cargo-invoking
step — including the `xtask` steps.** `xtask/src/size.rs` falls back to `<workspace>/target` when
`CARGO_TARGET_DIR` is unset, and `xtask/src/main.rs` launches coverage with whatever it inherits, so
an unexported step silently measures the HK8-saturated default — the exact failure this recipe
exists to prevent. Prefix PATH so rustc/llvm-cov/llvm-profdata come from ONE rustup toolchain (§7).

**⚠ THE GATE MUST FAIL LOUD. An earlier version of this block ended `|| echo "PARTITION $N FAILED"`,
which SWALLOWS the failure: when it was executed literally, partition 6 failed, `cargo xtask
coverage` exited 100, and the whole block still returned exit 0.** A fresh agent would have read
that as green and pushed a red tree. The block below records every failure and exits non-zero.
**`GATE_RESULT: PASS` with exit 0 is the ONLY pass. Anything else is a red gate — do not push.**
(`cargo fmt` is the one command with no `CARGO_TARGET_DIR`: it neither builds nor reads a target
dir. Every Cargo command that COMPILES carries it.)

```bash
set -o pipefail
export PATH="/Users/evanschultz/.cargo/bin:$PATH"
export GATE_TARGET="$(mktemp -d)"
echo "GATE_TARGET=$GATE_TARGET"          # record it; every compiling step below needs it
GATE_FAILURES=""
step() { echo "=== $1 ==="; shift; "$@" || GATE_FAILURES="$GATE_FAILURES\n  FAILED: $*"; }

# 1. env + format + clippy
step env-guard env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask env-guard
step fmt       cargo fmt --all -- --check
step clippy    env CARGO_TARGET_DIR="$GATE_TARGET" cargo clippy --all-targets --all-features --workspace -- -D warnings

# 2. standalone discovery — must exit 0, never fall back to the saturated default target
step discovery env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run --workspace --all-features --no-run

# 3. six partitions, FOREGROUND and SERIAL, reusing the same compiled target
for N in 1 2 3 4 5 6; do
  step "partition $N/6" env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run \
    --workspace --all-features --partition "count:$N/6" --test-threads=8 --no-fail-fast
done

# 4. coverage + size — these MUST also carry the target dir
step coverage env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask coverage
step size     env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask size

if [ -n "$GATE_FAILURES" ]; then
  printf 'GATE_RESULT: FAIL%b\n' "$GATE_FAILURES"; false
else
  echo "GATE_RESULT: PASS"
fi
```

**A reported SKIP is not a false pass — but it is not a pass either; name every skipped tier.**
Then: affected non-Rust gates; orchestrator commits and runs `graphify update .` after every
commit; refreshes this handoff; then pushes (explicit consent) and pins CI to the exact SHA.
The ORCHESTRATOR may `git add -N` untracked files before diff review — **subagents never stage**
(HYLLA.md §6).

Sandbox note: loopback-bind tests fail under sandbox solely because local port binding is denied —
rerun the exact partition outside the sandbox for the authoritative result.

## 7. GOTCHAS THAT STAY TRUE

- **Homebrew rust shadows rustup** → `xtask ci` fails "llvm-tools-preview not found". Check
  `which -a rustc cargo`; prefix `PATH=/Users/evanschultz/.cargo/bin:$PATH`.
- **HK8/DL-100 nextest stall** is a saturated-target-dir problem, not a test problem. Use a fresh
  `CARGO_TARGET_DIR`; never delete/rotate the old cache without explicit approval.
- **`cargo check` exit 0 says NOTHING about a trait-default runtime failure.** Run the tests. This
  cost a session a wrong diagnosis on 2026-08-04.
- **Graphify incremental extraction can under-report deletions.** Inspect the rebuilt delta and use
  `--force` only when the shrink is expected and byte-verified.
- **`/clear` does NOT restart the process** — MCP stdio servers keep running the old binary. Fully
  restart `claude` to pick up Hylla MCP changes. Settings files DO appear to hot-reload.
- **`pkill -f` kills other sessions** — track exact PIDs. Single-line Bash only. No wall-clock
  estimates; work-volume metrics only.
- **`python3` inline (`python3 -c`) is blocked by this environment's command classifier.** Use a
  script file, or `jq`, or dedicated tools.
