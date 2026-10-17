# HYLLA.md — the constitution

> **SLOW IS SMOOTH, AND SMOOTH IS FAST. WE NEED IT TO BE RIGHT.**
> "Slow" means METHODICAL AND DELIBERATE, never idle: find the cause before the fix, prove it by
> watching it fail, and land one verified piece at a time. Keep moving, in parallel where it is
> wise, because time matters — but a fast wrong step costs more than a careful right one.

> **TWO TIERS.** This file states every rule in brief and loads into every session. Full text, WHY
> and worked detail live in `docs/constitution/*.md` — same authority, NOT auto-loaded. Each section
> names its detail file and when to read it. **Where a line here is narrower than its detail file,
> the detail wins and this line is the defect.**

## Rule Zero — accessible, clear, and seen by the agent that built it (dev-ruled 2026-09-19)

1. **Write and lay out every surface so a dyslexic reader can act on it**: short, plain, scannable,
   one idea per line, more detail on request — never a wall of text first. Our default writing
   style is ASD-STE100, about 80%, not formal compliance (DL-623 item 3, DL-672). It never
   overrides a user's CLAUDE.md, AGENTS.md or agent files.
2. **Meet accessibility properly**: keyboard, focus order and visible focus, names and roles,
   contrast, motion, screen reader, target size; fixes land in FE component defaults. **Automated
   a11y checks are REQUIRED, and a check no gate RUNS is not one** — derive whether a tier runs from
   `.github/workflows/`, `xtask/src/ci_job.rs` and §2.1.
3. **No agent ships a surface it has not run and seen**: real app or simulator, used as a person
   would, judged on a11y AND design; screenshots are READ; a green suite is never acceptance (§3, §9).

Rule Zero supplements any rule that half-covers it and wins any conflict. Full text:
`docs/constitution/preamble.md`.

## Authority and precedence

- **THIS FILE IS THE OPERATIVE AUTHORITY** on how to execute — architecture, quality, safety,
  sequencing, dispatch and model policy. Another doc contradicting it on execution loses.
- **Records govern INTENT; this file governs EXECUTION.** Records in order: `docs/MVP_DECISIONS_LOG.md`
  (resolve by DL NUMBER, most recent wins), then `docs/PLATFORM_VISION.md`. **A clause in a record and
  absent here is a DEFECT HERE, never a repeal**; reversal needs a new dated ruling naming what it
  supersedes. A §1 edit summarizing a ruling cites the record by DL number or heading and is diffed
  clause by clause. **A document points at another by HEADING or a searchable phrase, never by line
  range**; locate a ruling by its text.
- `docs/PLATFORM_VISION.md` is NOT protected: it is a summary, and the decisions log wins (DL-449).
  `AGENTS.md` is deleted — never recreate it. `main/CLAUDE.md` points here; it also carries the
  temporary standing order and the brief contributor writing and chat rules (DL-672).
  **NOTHING STALE IS KEPT (DL-540)**: no finished plan, snapshot, old evidence or archive folder in
  the tree; git history is the archive. Evidence lives only while a live card or open lane links it.
- Read first: the board (the order of work, what is running, what waits on the developer) ·
  `docs/PLATFORM_VISION.md` · `docs/DEFERRED.md`. `docs/MVP_EXECUTION_PLAN.md` holds unit specs
  only, never order or status (DL-544 item 4). There is no handoff file (DL-447).
- **DEPENDENCY STATE IS THE MANIFESTS AND NOTHING ELSE**: `Cargo.toml` + `Cargo.lock`;
  `app/package.json` + `app/pnpm-workspace.yaml` + `app/pnpm-lock.yaml`. A held-back FE pin belongs
  in a pnpm catalog in that workspace file, beside its `WHY` (DL-323 item 1); whether the catalog
  exists is state — read the file. No prose pin ledger (DL-305); deviation rationale is a
  decisions-log entry beside a `WHY` at the pin.

## 1. What Hylla is

Local-first knowledge-graph workbench: ingest code/docs/papers → versioned graph (embedded stock
SQLite, DL-363), bottom-up grounded summaries, cross-domain concepts, grounded context to agents
over MCP; plus workflows, fusion, audit and a Tauri desktop app (terax fork). Users bring their own
harness and keys; Hylla builds NO LLM infrastructure.

**THIS SECTION IS NORMATIVE — WHAT HYLLA MUST BE, NOT A STATUS REPORT.** Non-conformance is a
defect to fix, never a repeal. **NEVER cite it as evidence something SHIPPED.** One fact, one file
(DL-203): intent = decisions log · state = git, the code graph and the board, never a prose file
(DL-447) · detail = `SPEC.md` · process = this file (cascade retired, DL-355). Where a line and its
DL disagree, the DL wins.
**Full text of every bullet: `docs/constitution/architecture.md` — read the bullet before touching
its subsystem.**

- **HYLLA HARDCODES NOTHING — IT ENFORCES DECLARATIONS AND FAILS LOUD. The first rule; all else is
  subordinate.**
  - Scope (DL-402): users declare prompts, workflows, harness/agent definitions and taxonomies.
    Graph construction, APIs and enforcement are Hylla's own and fixed; where a choice decides graph
    quality we pick the best answer, unless the developer ruled it declared (the community-detection
    edge weights stay declared, DL-402 item 4).
  - No workflow, fusion, review process, hook, isolation policy or taxonomy is compiled in. Hylla
    type-checks the declaration, runs it, ENFORCES that it happened, and HARD-FAILS passing the real
    error up. Our defaults ship as downloadable, user-editable DEFINITIONS (SPEC INV-001).
  - In scope, a compiled constant a user cannot override is a violation even when its value is right
    (DL-196, DL-197). The one ruled exception: a summary is ALWAYS embedded (DL-320 item 3).
  - **Calling an agent is JUST running a CLI command**: one declared `argv` with user-written
    placeholders; a new harness needing a definition, never a recompile, is the intent, not an MVP
    claim (DL-417).
  - **Isolation is NOT an exception**: per-agent settings/CLAUDE.md/MCP is the REQUIRED default
    definition. Users may keep a harness's built-in workflows.
  - **Lagom is dual-purpose AND cross-harness**: authority gating (narrow-only merge) plus
    user-definable settings translation between harnesses (DL-158; translation half unbuilt — derive
    from code). **MVP IS CLAUDE CODE ONLY, PROVEN (DL-417)**: no other harness is proven, supported
    or claimed before release; user-built translation for other harnesses is after MVP, and with it
    every hardcoded Claude Code conversion is removed. Conformance is state — derive it from the
    code.
- **CODE INGEST IS LSP-FIRST, LEVEL-BUILT, ROOT-RELATIVE, BRANCH-TRUE AND SUMMARY-EMBEDDED (DL-345,
  DL-346, DL-348 items 1-10). THESE ARE THE FOUNDATION**; everything in the corpus stands on them.
  The model is the developer's own 2023 fenec/python_parser work and his 2025 PLAN.md (`d726cd0f`),
  vocabulary from Code-Craft / HCGS (Sounthiraraj et al., Cisco, arXiv:2504.08975) — credit both
  wherever the model is described (DL-348). Read `docs/evidence/LSP_INGEST_ROOT_CAUSE_2026-09-17.md`
  before touching ingest.
  1. Cross-file edges, including `calls`, come from the LANGUAGE SERVER, with tree-sitter. A code
     language whose server is not on the system is NOT ingested: a typed error names the server and
     how to install it, and static resolution is NEVER a fallback. No-server code and non-code
     formats follow their own DECLARED rules (DL-348 item 1).
     - **WHAT HYLLA CANNOT PARSE, IT REFUSES — the whole ingest, loudly, before any write (DL-383
       item 3).** Never "ingest what fits", never a silent plain-text fallback.
     - The one way out is a DECLARED, opt-in, loud flag (DL-386): plain-text splitter, a
       weaker-result warning, every node labelled `plain-text` with splitter version and size.
       Structured files take declared routes (lock files = dependency data; `.jsonl` = one record
       per line). `.env` is never ingested. Parsing is not user-configurable; prompts are. A parsable
       kind with no prompt-set body is its own loud refusal. Every ingest names an artifact TYPE and
       a prompt set.
  2. **LEVEL MEANS DEPENDENCY LEVEL, never nesting**: level 0 relies on no code inside the artifact;
     level n is ALWAYS the artifact itself. Code nodes are language units, never file nodes;
     containers follow the language. A container's level is 1 + the highest below it, and **LEVELS
     NEVER SCHEDULE ANYTHING** (DL-351): a node summarises once its children and dependencies carry
     summaries, from their IMMEDIATE summaries plus its own raw content.
  3. A change re-summarises everything above it, up to the artifact, even where a node's own bytes
     did not change (DL-348 item 3). Interim until the summary checker design (DL-666 item 5,
     DL-667, DL-668) is ruled and built; current behaviour stays until then.
  4. Path ids are relative to the ARTIFACT root, never absolute (DL-348 item 4).
  5. Ingest reads ONE DECLARED branch, default `main`, never an unverified directory (DL-348 item 5).
  6. EMBEDDING UNITS ARE PER-LANGUAGE DECLARED RULES: function-level units embed content, containers
     only their summary, a summary always, statement-level nodes nothing (DL-348 item 6).
  7. CONTENT IS STORED ONCE; full raw content is reproducible from the graph (DL-348 item 7).
  8. Vector search is EXACT by default and never silently under-returns; approximate search is a
     declared, tested, benchmarked mode (DL-348 item 8).
  9. Every retrieval claim is benchmarked against known-good baselines, including a graphify
     head-to-head (DL-348 item 9).
  10. Foundation tests on a real sample artifact stay red until the behaviour exists; no one may mark
      them done or skip them (DL-348 item 10).
  11. Every agent uses Context7 as evidence (§8). **Only the developer defers or drops a ruled
      requirement, project-wide (DL-348 item 11)**; any other deferral is void.
- **Provider-not-decider core (SPEC INV-004)**: core crates supply grounded context; skills return
  graph-group + findings + `suggested_next` + UNKNOWNS, NEVER verdicts. The harness layer (workflow,
  runner, fusion, audit) is separate crates on top.
- **Skill = graph-pull/graph-nav primitive** (DL-45): `hylla_skill_run`/`hylla_skill_list`, crate
  `hylla-skill`, CLI `hylla skill`; no `debrief` aliases.
- **Concept mapping = cross-domain concept groups**: embeddings PREFILTER + LLM pairwise VERDICT,
  never slug-match, over enforced bottom-up summaries. Exact-sense identity by corpus `NodeId`;
  zero/one/many lookup NEVER guesses; CAS-guarded mutation; **partial per-scope refine lowering is
  FORBIDDEN**; per-model thresholds. Sequencing: DL-113/DL-117/DL-119 and the board (DL-447); no
  cross-artifact polysemy claim before E8.
- **Summary enforcement**: ready-NOW per-node feed (`hylla_enrichment_ready`,
  `hylla_enrichment_context`, `hylla_submit_summary`), child-completeness gate. **ALL summary and
  concept GENERATION, and doc-link edge work (DL-476), runs on the direct OpenAI-compatible API route, with Hylla's graph tools
  in-process and nothing else by default, as the RECOMMENDED route; Claude Code stays available and
  is the route for GDD (DL-478, amending DL-193 and DL-384 item 3); MCP sampling is neither
  default nor fast path (DL-193).** A declared summary checker replaces blanket re-summarising:
  it returns a verdict, a confidence and evidence; a summary is reused only on a confident "still
  valid"; the policy is fully configurable in MVP and the shipped default regenerates (DL-666 item
  5, DL-667, DL-668). Its design is owed on its card.
- **Storage = ONE trait, ONE adapter. RULED: stock SQLite only, the conversion complete before MVP
  (DL-363).** The engine in the tree today is what `Cargo.toml` says. Committed band writes only via
  `apply(ChangeSet)`, `apply_cas`, `promote_working`; everything else is a narrow typed op. The
  in-place GDD working band is NOT the settled design: DL-323 item 4 retires it inside the copy
  (DL-322, SPEC DES-160), keeping its CAS and validate-all-before-any-write contract.
  - Reads are cursor-drained by default; a `limit` is truncation and is ALWAYS REPORTED. No caller
    assumes one engine's FTS5 or free-transaction semantics (SPEC INV-030). Production corpus
    adapters MUST expose vectors; ingest rejects a vector-less adapter before mutation.
- **Versioning = REAL time-travel**: atomic window-closing `apply()`, typed temporal predicates,
  forward-only ingest. `Snapshot` (one local ingest or merge) ≠ `Version` (the project's semver
  release, bit-packed, fail-loud; many projects have none) ≠ git hash (the commit, compared by
  first-parent ordinal), joined by a persisted mapping (DL-496 item 2). **"AT VERSION X" OF CODE IS
  THE EARLIEST GIT HASH CARRYING X**; later hashes with X are drafts. A reconciliation tool keeps
  version, git-hash and snapshot windows true against bytes and git history (DL-496 item 3).
  `ArtifactRef{artifact_id,branch}` is mandatory; one db, branch filterable, never a copy per
  branch.
  - **A QUERY CARRYING NO VERSION, SNAPSHOT OR GIT INFORMATION RETURNS ONLY OPEN WINDOWS** — on
    every surface.
  - **A DELETED NODE'S EMBEDDING WINDOW CLOSES WITH IT**, in the same write, after the node legs, on
    every delete route; concept membership and path routing owe the pin too.
  - **OLD and REFUTED are DIFFERENT AXES** (DL-245): closed = hidden without a temporal query;
    refuted = open and demoted by RANK, so every serving path ranks. A branch is a line of
    development; identity is the `(artifact_id, branch)` pair (DL-257, DL-258).
  - **TWO IDs on EVERY node AND EVERY edge (DL-217)**: a shared path id plus a UUID per version range
    (`snapshot_start`/`snapshot_end`, DL-219). A node re-versions (new uuid) only when its own
    content changes (DL-666 item 1). An edge whose endpoint re-versions closes and reopens (DL-669
    item 2).
    Conformance is state — derive it from the tree.
- **Weighted graph**: `veracity` ≠ `confidence` ≠ `activation` (non-versioned side table, never via
  `apply()`); rerank blends all three + UCB. **Refutation FLAGS and BUBBLES along dependency edges;
  it NEVER force-recomputes**; which surfaces do it is state — read the code. Retraction sync
  writes a fixed three-value graded map, never a boolean; further grading is roadmap (RM28, RM29).
  No claim of corpus-scale veracity (DL-257).
- **GDD edit leg**: file-first two-phase dual write, region anchors, xxHash64 vs bage. Agents edit
  through Hylla's GDD tools, never built-in file tools.
  - **GDD IS FOR DEVELOPING ANYTHING**: MVP = code AND Markdown (a directory of Markdown is
    first-class); other bage formats ship with no correctness promise, limits stated; a gap is named
    roadmap, never a scope boundary (DL-258).
  - **GDD HAPPENS ON A COPY, NEVER ON LIVE STATE (DL-322, DL-474, DL-477, DL-489, DL-491)**: a
    database branch that links to its parent (copy-on-write) plus a git worktree; grouping is
    user-declared. GDD agents have NO file or git tools: the system edits files through bage,
    formats and lints, builds edges from the language server and tree-sitter, and writes a new node
    per edit; summaries come from another agent. Merge: user checks green → byte-verify structural
    ingest → fast-forward git merge through Hylla (conflicts loud, fixed with GDD) → enrichment of
    changed nodes, everything above them and their dependents (a dependant of a changed node
    re-summarises (DL-348 item 3); interim until the summary checker design (DL-666 item 5, DL-667,
    DL-668) is ruled and built) → promotion into the parent branch,
    replaced nodes' windows closing at merge → automatic cleanup. A GDD merge never re-ingests.
  - Today's shipped mechanism edits live state in place — a defect; DL-323 item 4 lists what is KEPT
    and what is REPLACED. **Contained-arm ambiguity returns a typed fail-loud error (SPEC INV-179)**;
    an unmapped git HEAD fails loud with zero mutation.
  - **Ingest MUST REFUSE on any GDD working rows** — zero mutation, no auto-clean (DL-234, DL-322);
    cleanup only under a recorded override (SPEC INV-077). A read failure refuses too. **Never use
    ingest as cleanup.**
- **Workflows**: a user-declared DAG (serde JSON in settings.db) + capability-scoped rquickjs hooks.
  **Primitives = `agent | parallel | pipeline | conditional | loop`**; a declarable non-agent command
  step is owed, its shape an open fork (DL-331 item 5). **`reduce` is a `HookKind`, not a `Node`.
  `judge` and `fusion` are shipped DEFINITIONS, not primitives.** Hook kinds, event names, kanban
  columns and the audit taxonomy are OPEN registries seeded by defaults (MAST), never compiled enums
  (DL-312). **Fusion = both paths, user-selectable** (PLATFORM_VISION). Per-agent contribution % is
  logged. **The FE is a viewer/editor, never a second workflow engine.**
  - **The engine owes the primitives; the definition owes the behaviour (DL-311):** (1) events with
    declared names, and every activation DURABLY RECORDS the id of the event that caused it,
    queryable — **ordering is not causality**; the engine holds no event→action table. (2)
    **SUSPEND/RESUME is MVP**: restart-safe, never re-runs a completed step, declared timeout,
    recipient and expiry action. (3) Per-step retry is definition data; exhaustion routes to a
    declared target.
- **Harness runner + universal isolation (SPEC INV-200)**: every agent Hylla launches runs in
  its own short-lived RunDir with its own settings.json and lagom-gated MCP — the REQUIRED default
  definition, test-proven to harden.
  - **Lagom's two halves take different tools (DL-197)**: (1) context minimality — a denylist is
    correct, only where a tool is truly removed from the advertised set, else fail loud; (2)
    authority gating — **deny-by-name is NOT a capability boundary**; the lagom seal plus pinned
    branch/snapshot args is.
  - Internal agents reach code only via gated GDD MCP, never a real-project `cwd`. GDD MCP and
    `hylla_gdd_commit` are the DEFAULT surfaces, not mandatory; users may declare others, which Hylla
    enforces and audits (DL-160). Dirty-tree ingest rejects unless `allow_dirty`. A RunDir is not
    confinement; the OS settings sandbox is.
  - **SECRETS: a declared env VALUE is REFUSED, never stored** (DL-164): key names persist, values
    come from the env at spawn; every write path rejects before serialization naming variables only,
    under a never-ignored CI lock. `argv` is stored as declared (DL-289). Parse boundaries outside
    `hylla-settings` are unaudited (DL-169). Env delivery of keys stands only until Valv ships;
    then a key Valv holds reaches only the outgoing call, through Valv (DL-624 item 8).
- **VALV IS MVP, AND HYLLA'S MVP WAITS ON IT (DL-621)**: a crate inside Hylla's process (DL-622);
  the only key holder, one copy per key, redaction by default (DL-624); biometric reveal and one
  audit record per model call (DL-626). Whether it is built is state: derive it from the code.
- **Agent tool-call audit (SPEC INV-213, INV-214)**: every spawned agent's full stream → `audit.db`,
  settable retention, queryable per workflow/agent/run; the rundir transcript promotes before GC.
- **Persistence split — FOUR databases**: corpus `hylla.db`, `settings.db`, `audit.db`, and
  `work.db` (the WORK graph — its own file so no corpus query can return a work node, DL-336, DL-348
  item 18). All under the platform `app_data_dir` via hylla-config; a corpus `storage.db_path`
  override never moves the other three. Dev = `-dev` suffix + `HYLLA_DATA_DIR`.
- **Crash recovery is universal; all three legs are REQUIRED**: GDD WAL resume/abandon; ingest
  keeps finished work and reruns only what failed (DL-481 item 4, DL-486 item 2); enrichment
  completion is a persisted node field, so a restart re-offers only unsummarized nodes. Whether a
  leg is met is state, proven by its restart test. A keyword grep is not a conformance oracle.
- **Prompts**: per node-TYPE × ACTION × PROFILE templates; **NO generic fallback, and a profile never
  falls back to another's body** (DL-253); coverage over user-declared kinds (DL-195). Untrusted
  content is fenced ⟪HYLLA_DATA⟫ in the template body, and rendering FAILS LOUD without the fence.
  This reduces injection; it does not close it.
- **SEVEN INVARIANTS**: NO SILENT CAPS · SEARCH-FIRST · AGENT-DRIVEN ENRICHMENT · PER-MODEL
  THRESHOLDS · GENERATED TOOL DOCS (SPEC INV-003, INV-124, INV-095, INV-116, INV-141, in that
  order) · **ENFORCE-THE-DECLARATION** · **EMBEDDINGS ALWAYS** (except a labelled structural-only
  ingest, DL-320 item 4).
- **EMBEDDINGS ARE SIZED SO SEARCH WORKS AND NOTHING IS LOST (DL-319, DL-320)**: split size is
  user-declared in characters (settings.db via Tauri AND MCP, global AND per ingest); a size the model
  cannot take fails loud, never clamps; an oversized unit splits into `_N` nodes that carry edges.
  - Code: a FUNCTION-LEVEL unit embeds its CONTENT, plus its summary once one exists; a CONTAINER
    (module, crate, package and above) embeds ONLY its summary; statement-level nodes nothing. What a
    container embeds in ENRICHMENT mode is UNRULED (DL-328 vs DL-348 item 6) — owed to the developer.
    STRUCTURAL mode embeds nothing and says so; a container missing a promised summary HARD-FAILS
    (DL-328). Non-code embeds content + summary. No eligible byte may be absent from every node.
- **Every row in every Hylla database carries a UUID**; code and content nodes also a path id
  (DL-321).
- **EMBEDDINGS REQUIRED is a GRAPH-VALIDITY invariant, not a provider policy (DL-161)**: users
  declare provider, model, dimension, guards and fallback; Hylla chooses NONE. A missing declaration
  on an embedding-enabled ingest is rejected before publication; oversized units split (DL-320 item
  2); code embeds by declared mode and the language's declared unit rule (DL-328, DL-348 item 6); an
  ingest with eligible content never publishes vector-less, unless the user declares a loud override
  that publishes it labelled limited (DL-625 item 4).
  - **VERIFY BY READING ROWS**, never a success report, never `sqlite3` `count(*)` on
    `node_embeddings` (DL-192, §11).
  - **WHEN EMBEDDINGS FAIL, THEY FAIL LOUDLY AND THE PROCESS STOPS** (dev-ruled 2026-09-10). A hang
    is the worst case: `BoundedEmbedder` proves timeout + connect_timeout, an untimed constructor is a
    defect, and tests use a SHORT timeout. Embedding work uses declared, bounded, cancellable
    concurrency; it backs off only on real pressure from the provider, the system or the language
    servers (DL-666 item 4, DL-669 item 1). `hylla serve` always starts, and a feature that needs
    embeddings refuses loudly when used (DL-627). Search keeps working on what succeeded and warns
    (DL-623 item 4). Fallback endpoints stay roadmap.
- **Embeddings guard (DL-41)**: per-model pre-flight token guard, a typed per-item over-cap outcome,
  offender isolated, fallback REPORTED; oversized CONTENT splits into `_N` (DL-319, DL-320), never a
  rejection-as-success (SPEC DES-120). Node-split and tiering keys: FE + orch MCP only. Hylla ships
  usage skills (agent protocol seeded into every RunDir, plus onboarding). No bundled embedding
  default.
- **Trust boundary (DL-1; DL-249 as amended by DL-250)**: (1) **MVP INGESTION RUNS CODE, ASSUMES
  TRUSTED INPUT, AND BUILDS NO TRUST MACHINERY** — every ingest surface SAYS "DO NOT INGEST UNTRUSTED
  CODE"; non-LSP ingest stays static (isolated gix, repo config denied). Per-artifact trust and
  sandboxing are roadmap (RM19/RM20/RM23). (2) **GDD/editing: TRUSTED repos only**, via the MVP trust
  popup; verify agents hunt exec vulns on ingest/static/PDF surfaces, not GDD. Hostile PDF: pure-Rust
  pre-parse gate; sandboxed worker is roadmap (RM22, SPEC DES-171). (3) **EVERYTHING THAT COULD
  CARRY MALWARE ASKS "DO YOU TRUST THIS SOURCE?" FIRST (DL-420)** — ingesting, and opening a file
  to view it: approve or deny, an expandable why, an invitation to help make it safe. Sandboxing
  stays roadmap; the prompt is the MVP answer, and it amends "no trust machinery" in (1).
- **Comms rigor**: outward claims are paper posture — only what is DONE, reproducible method and
  data, gaps acknowledged.
- **Vulnerability = cross-surface JOIN** of SARIF findings, never re-detection. Open quality
  questions live in `docs/DEFERRED.md`.

## 2. Stack + check commands

Rust stable, tokio, cargo workspace (crate per bounded domain) · embedded stock SQLite with FTS5
and vector search (RULED, DL-363; the engine in the tree is in `Cargo.toml`) · `bage` pinned to a
RELEASE TAG, never `@main` (`cargo xtask owned-pins` checks it) · pdfium · rmcp stdio MCP · clap
(`--json`) · FE = Tauri v2 + React 19 + TS (terax v0.8.5 hard fork in `app/`, Apache-2.0
attribution kept) · Playwright · rquickjs · `hylla-config` = sole env/config reader.

- **Every cargo build lands under the declared scratch root** — `cargo_target_guard.py` refuses
  otherwise: `CARGO_TARGET_DIR="$(python3 -B .claude/tools/reap.py root)/hylla-gate-lane-<lane>"`.
  Commands and the `cargo xtask ci` steps: `docs/constitution/gate.md`. Machine paths:
  `.hylla/MACHINE.md` (untracked).
- **EVERY DEPENDENCY IS PINNED EXACTLY, BY US, IN EVERY MANIFEST (DL-357)**: `=X.Y.Z` in Cargo,
  exact in `package.json` and any pnpm catalog. **A BARE VERSION STRING IS A RANGE, NOT A PIN.** This
  outranks "take the latest"; `cargo check --locked` proves nothing moved.
- **Moving a version: latest STABLE older than 72h** — for actions, toolchain, Node, pnpm and FE
  deps too; only a named security patch skips the wait. A green CI does not mean current.
- **WE OWN `lagom` AND `bage`: fix defects at the package, never work around them in Hylla
  (DL-307).** The 72h rule does not apply to them.
- **WE DO NOT OWN `terax`: check upstream before any fork fix, adopt selectively, contribute back**
  (RM41, DL-344).
- **NO STRONG-COPYLEFT (GPL/AGPL) IN THE SHIPPED BINARY, and no licence violation (DL-254). MPL-2.0
  IS PERMITTED (DL-308)**; minimising it is a preference, never a blocker. Prefer Rust; a non-Rust
  dep needs a written reason. Failing HARDCODES-NOTHING rejects a crate like a licence would.
  **New deps lean to MIT or Apache-2.0, credited; weak copyleft (MPL, EPL) is permitted and we never
  modify its files (DL-594); "inspiration" comes only from MIT (maybe Apache-2.0) sources and is
  credited too; every credit is kept current (DL-593).**
- **A NEW DEPENDENCY NEEDS THE DEVELOPER'S APPROVAL on a written justification (DL-382)**; moving an
  existing one within these rules does not. Only the orchestrator runs `cargo add`/`update`; a
  lane agent may add a workspace-internal `path` dep (DL-259). Never downgrade silently; record a
  deviation as a dated DL entry plus a `WHY` at the pin (DL-305). **NEVER assume a "latest"
  version** — verify release date, yank and RUSTSEC.

Before adding, moving or pinning anything, read `docs/constitution/dependencies.md`.

### 2.1 Pre-push gate recipe

**Before running the gate, read `docs/constitution/gate.md`** — the script, its blind surfaces, and
what hosted CI does and does not run.

- **A GATE TESTS ONLY WHAT CHANGED (DL-440)**: for a lane and for a push, only the tiers the changed
  files can affect run. A declared map from paths to tiers decides; an unknown path runs everything.
  A tier is skipped only by that map, and every skipped tier is named with its reason. A tier that
  reaches changed code through another layer still runs. A docs-only change runs no test tier; a
  front-end-only change runs no cargo tests.
- **THE MAP IS `cargo xtask gate-plan` (`xtask/src/gate_map.rs`)**: the recipe runs only the tiers
  it selects and names every skip. A docs-only change runs no test tier and may be pushed by itself
  (DL-440). A front-end-only change compiles no Rust and still runs the real-app and e2e tiers on
  main's shared build (DL-591 item 3).
- **A LOAD FLAKE IS RE-RUN ALONE, BY ID, TWICE, AND NAMED IN THE RESULT (DL-600 items 2-3, DL-602
  item 2)**: timeouts only; every flake becomes a card and is fixed, never a raised timeout. A
  lane's gate runs only its mapped e2e specs at desktop width; the full matrix runs once, in the
  push gate (DL-602 item 1). Whether the gate does this itself is state; until it does, whoever
  runs the gate does it (`gate.md`).
- **WORK LANDS ON MAIN THROUGH ONE PULL REQUEST PER BATCH, NEVER A DIRECT PUSH (DL-675)**: after
  `GATE_RESULT: PASS`, push the batch branch and open the pull request; CI on it runs only the jobs
  its changed paths need; it merges only when green. Until that flow is built, the DL-436 item 2
  route stands (`git push --no-verify` to main), each push named on card da64e06f. The pre-push
  hook's container run is retired (DL-440 item 3); hosted CI is the second check, watched.
- **THE LOCAL GATE IS LIGHT; THE PULL REQUEST'S CI RUNS THE HEAVY TIERS (DL-676)**: one change map
  for both. Locally: format, clippy and unit tests of changed crates, the changed area's front-end
  unit tests, typecheck. On the pull request: the same plus the macOS Tauri suites, the e2e matrix,
  foundation and security. Tests a lane's check already ran on its tree are not re-run. A lock
  change selects only crates whose resolved dependencies changed. Until it is built, today's gate
  stands.
- Quiet tree only: no agent building, no other Cargo process.
- `GATE_TARGET` is ONE standing path, reused, never `mktemp -d` (DL-167), exported to every Cargo
  step including `xtask`; `PATH` starts with `$HOME/.cargo/bin`.
- **`GATE_RESULT: PASS` with exit 0 is the ONLY pass.** Never `|| echo`, never pipe to `tail`;
  redirect to a log and read the token. Name every skipped tier.
- **Hosted CI and this gate overlap; neither contains the other.** CI does not run doctests,
  `owned-pins`, `xtask size`, `pnpm test:e2e`, the real-app files tier (`real-app-files`) or
  the `.claude/tools` suites (`tool-suites`, DL-533 item 5). **`doc-counts` and `doc-foundation` run only in
  `cargo xtask ci`** — neither this recipe nor hosted CI runs them.
- An enum variant added to a crate the devserver uses → `cargo check --workspace --all-targets
  --all-features`. A `pub` fe-api or devserver-startup change → run the Tauri and e2e steps.
- `step e2e` seeds `hylla-fixture/e2e-seed@main`, not the dogfood corpus; a spec needing a second
  artifact provisions its own, with a literal id and a truly unique version.

## 3. Quality bar — production-grade or it does not ship

Read `docs/constitution/quality.md` before judging a numeric target, planning acceptance, or G12.

- **Priority (DL-111)**: works end to end → correct, data-safe, secure → usable, finished → useful
  parallelism → THEN optimize. Numeric size/speed values are measured goals and tripwires, never
  capability vetoes; only a new developer ruling naming a safety reason makes one a blocker.
- **Correctness**: invariant-locking tests. Acceptance needs the real storage adapter, real bage,
  real-data fixtures, and real models where model behaviour is the subject.
  - **Tests follow each ecosystem's documented practice (DL-435).** Nothing Hylla builds is proven
    ONLY through a stand-in. A stand-in is for a thing outside Hylla, at the true boundary. Each
    stand-in has a tier against the real thing, and a gate RUNS it.
  - A test that cannot run reports SKIP, never PASS.
- **G12 fresh-dogfood acceptance**: a NEW empty data dir, never reused state; legacy-DB deletion only
  after the full identity preflight against `docs/fixtures/G12_LEGACY_DOGFOOD_DELETE.json`; prompts
  proven consumed; zero forbidden mutations.
- **Performance**: bounded concurrency, cursor-drained reads, no unbounded fire-and-forget.
- **Hardening**: capability-scoped hooks, fenced untrusted content, typed validation at every parse
  boundary, no secrets in config (`SECURITY.md`); QJS1 rejects quickjs-ng's `memory_bytes` crash band.
- **Size** is REPORTED on every gate run and never fails one (DL-401, DL-111). A dependency declared
  but unused, and two versions of one crate in one build, MUST each fail a gate unless a `WHY`
  records the reason (DL-401 item 2). Which gate runs each check is state: `ci_steps()` in
  `xtask/src/main.rs`.
- **SEEK THE SIMPLEST SOLUTION, AND TEST THE EDGE INSTEAD OF DESIGNING AROUND IT.** 1. The simple,
  obvious thing first, including an existing setting (DL-366). 2. Test it: watch the edge fire and
  escalate. 3. Only if it fails, bring the developer options with a recommendation — **never adopt
  the clever mechanism on your own.** A guarantee nobody has watched fail is not proven.
- **Architecture**: smallest concrete design; spec'd features get their full structure; traits only
  at real seams (≥2 impls); fail loud always.

## 4. How work is run

Workflow design is Claude Code's own best practice (DL-355, DL-368). What is ours:

- **EVERY WORKFLOW AGENT RUNS ON OPUS 5.5, EXCEPT A SIMPLE READ-ONLY TASK (DL-392)**: Sonnet only for
  a lookup, a count, or one known file; when unsure, Opus; effort per task; never haiku or luna. Set
  in the dispatch, never compiled.
- **WORK THAT CAN BE WRONG EXPENSIVELY GETS A VERIFY STAGE**: a separate agent mutates the guarded
  code and confirms the guard fires. Findings are claims; verify both directions; uncertain = "not
  proven".
- **A BOUNDED PASS SAYS WHAT IT DROPPED.**
- **EVERY LANE THAT TOUCHES A USER SURFACE RUNS AN ENTROPY AGENT IN ITS CHECK (DL-576)**: it
  abuses the real app or simulator the way careless people do, then checks the app relaunches with
  its data and old behaviour intact. Each failure becomes a reproducing test, then a fix. A sweep
  of the whole app runs before every release.
- **EVERY LANE MAPS WHAT IT CAN BREAK, WITH GRAPHIFY, BEFORE IT BUILDS AND AGAIN IN ITS CHECK (DL-628)**:
  every caller and consumer of what it changes, desktop and phone included. A payload that crosses a
  bounded transport gets a test at a realistic size against that bound.
- **A mutating agent works in its own lane and build dir** — never the live tree or another's lane.
- **AT MOST TWO RUST WORKFLOWS AT ONCE, AND TWO IS THE TARGET; UP TO THREE FRONT-END-ONLY ONES BESIDE
  THEM (DL-431).** A front-end-only lane closes with no cargo test, clippy or nextest, after a check
  that no Rust file changed; if one did, it is a Rust lane and takes the Rust gate. It still proves
  itself on a real Rust backend, the real app and a simulator, seen.
- **UNTIL MVP, SPEED FIRST (DL-436).** Each lane brings **every package it touches, whole,** up to
  DL-435 (DL-566): it replaces stand-ins for Hylla's own code with the real thing, and where a
  replaced test shows something was broken all along, it fixes that too. Its independent check
  refuses the lane if a stand-in for Hylla's own code is left in a touched package. Fixing all the
  tests is never one separate job that blocks feature work; once lanes stop finding bad tests, a
  research team sweeps for the rest and one cleanup lane finishes them. The orchestrator uses the board ONLY
  through the MCP; a workaround is reported to the developer.
- **EVERY AGENT TALKS TO THE DEVELOPER ON THE BOARD, NEVER IN CHAT.** A chat reply is 3-5 words
  plus the card's title and its column, and nothing else; ASD-STE100 style never replaces this. Anything needing him is a `waiting_on_human`
  card or a comment on one; never expect or wait for an answer in chat, since he is not watching it.
- **"WAITING ON YOU" HOLDS ONLY WHAT WAITS ON HIM (DL-561)**: the moment a card no longer needs his
  answer or action, move it to where its work is (Running, Ready, Backlog or Done); a card waiting
  on him stays until he answers. One short card per ask, titled `Q: <what>`, saying what it
  unblocks and what to reply, pointing to the detail card.
- **A NEW LANE OF ANY KIND STARTS ONLY WHILE THE 5-MINUTE LOAD IS UNDER ABOUT THREE PER CORE
  (DL-600 item 1).**
- **The orchestrator does not write production Rust or TS**; it plans, dispatches, verifies,
  commits, and writes governance, docs and config.
- **A fork the orchestrator can recommend on is the orchestrator's to rule**, recorded (DL-337 item
  10). **A fork touching the SCOPE of a ruled requirement is NEVER the orchestrator's to rule**
  (DL-348 item 11); silence is never consent.
- **KEEP WORK MOVING; NEVER BUILD ON AN ASSUMPTION (DL-496, DL-499).** A question only the
  developer can answer goes on the board AT ONCE; only the dependent part waits. If he is away or
  slow to answer, a short DELIBERATE stopgap may ship, but only as a CLEAR warning or error he
  cannot mistake for the real thing. Its card names the code, the question and the candidate
  fixes; re-prompt him; after his answer, finish and remove the stopgap. No silent stopgaps, no
  trash left behind.
- **NO AGENT WORKS AROUND TOOLING (DL-455).** A refused action is never redone another way: no
  script written to carry it, no other spelling, no other tool to the same effect. A refusal of
  honest work is a defect in the tooling: report the exact command and refusal, and the tool is
  fixed with a test. A refusal that is right changes what the agent does.
- **A DENIED ATTEMPT OUTSIDE THE ALLOWLIST STILL FAILS THE DISPATCH; a forbidden call that SUCCEEDED
  is an immediate stop and a security finding.**

## 6. Git — orchestrator-only (HARD RULE)

Read `docs/constitution/process.md` §6 before committing or auditing a delegate.

- The orchestrator is the SOLE actor for mutating git; subagents run read-only git, unconditionally.
- **PUSH IS STANDING-AUTHORIZED** behind `GATE_RESULT: PASS` on a quiet tree, with CI then pinned to
  that SHA and watched. Work reaches main through a pull request, never a direct push (DL-675,
  §2.1). Every
  other outward or destructive action asks.
- Commits: `type(scope): message`, subject line only, ≤~72 chars, lowercase except proper nouns and
  acronyms; doesn't fit = split.
- **A BRANCH IS TRASH THE MOMENT ITS WORK IS MERGED** — merge, then delete branch and worktree.
- `.githooks/pre-commit` (it runs `.githooks/commit_fmt_guard.py`, only where a clone installed
  the fail-loud shim in `CONTRIBUTING.md`, DL-544 item 2) and `.claude/hooks/subagent_gate.py` (refuses a subagent's git and gh
  writes on the exact list in `process.md` §6, no more) are conveniences, NOT boundaries (DL-288,
  DL-543). **The
  boundary is the delegate's returned report, checked against the EFFECT-LEVEL COMPARE**
  (`git status --short` and `git log --oneline -1` before and after each dispatch), **plus the
  independent check stage** (§4, DL-541). An unexplained change is a stop and a security finding.
- The bare root's `settings.json` is untracked; its hook wiring is re-added by hand.

## 7. Code understanding — GRAPHIFY-FIRST (HARD RULE)

- `graphify query`/`path`/`explain` to LOCATE, then read the real bytes; then rust-analyzer and
  `rg`. bage contract = `HYLLA_NODE_CONTRACT.md` at the PINNED tag, never `main`.
- Lane hooks rebuild a checkout's graph on every move of HEAD; before every dispatch, and on a
  stale refusal, run `lanegraph.py wait <checkout>`. Never `graphify hook install`.
- Graphify is TEMPORARY scaffolding for code, removed once Hylla dogfoods at parity (topological
  communities, DL-173). Records stay out of graphify and the corpus graph (SPEC INV-213, DL-336).
  Detail: `docs/constitution/process.md` §7.

## 8. Rust development rules

Full text: `docs/constitution/process.md` §8.

- Errors: `thiserror` in libraries, `anyhow` at bin edges; branch on typed variants, never
  string-match; never swallow (`let _ =` needs a why).
- Concurrency bounded and cancellable; outbound HTTP ALWAYS sets timeout + connect_timeout.
- Product behaviour lives in production modules, never only behind `cfg(test)`. Storage tests use
  the real storage adapter, real bage and real data; model semantics need a real model. Canonical
  embedding evidence: OpenRouter `openai/text-embedding-3-small`.
- **COMMENTS AND DOCSTRINGS SAY WHY, NEVER HOW, NEVER HISTORY** — no dates, rounds, DL narrative or
  prior versions; provenance goes to the decisions log and git. **The same rule governs every
  `.md`** (carve-outs: the decisions log; one load-bearing line). Old violations: RM24; new material
  conforms now.
- **LENGTH IS A DEFECT.** No silent caps anywhere.
- **DOCUMENTATION IS EVIDENCE, AND EVERY AGENT MUST USE CONTEXT7 FOR IT (DL-345 item 7)**, at the
  pinned version, cited. A probe outranks docs; bytes outrank both.

## 9. FE rules (Tauri + React + Playwright)

Read `docs/constitution/fe.md` before any FE, graph-view or Playwright work.

- Rule Zero binds all FE work; a Playwright run is necessary, not sufficient — screenshots are read.
- FE QA = Playwright against a REAL backend, never binding-less Vite; no pass without a recorded run.
- **PICK THE NARROWEST INSTRUMENT THAT CAN SEE THE PROPERTY**: non-visual properties via the real
  binary over stdio in a Rust test; Playwright for rendering (breakpoints, a11y, canvas, errors).
- **A DEVSERVER TEST PROVES NOTHING ABOUT THE DESKTOP APP** — Tauri IPC needs its own check and
  suite, per Tauri crate (`app/src-tauri`, `mobile/src-tauri`).
- Error surfaces: assert `[role="alert"]`/`[data-tone="error"]`.
- Graph view: a real navigable WebGL graph at corpus scale; renderer `@cosmos.gl/graph` (DL-95/96;
  bump to 3.4.1 ruled, DL-323 item 3). Perf claims need a preserved raw capture (DL-107/DL-108).
- Model-setting rows are create-only end to end; BUSY/LOCKED is retried within eight executions,
  then fails loud (DL-118).

## 10. Architecture map (per-crate; invariants inline)

Each crate's role and binding invariants: `docs/constitution/crates.md` — read a crate's row before
changing it. It holds no state; state lives in graphify, git and the board.
`cargo xtask doc-counts` checks its table against the workspace.

## 11. Known gotchas

Before trusting a surprising tool result, read `docs/constitution/gotchas.md`. In brief:

- Homebrew Rust shadows rustup: `$HOME/.cargo/bin` first on `PATH` for every cargo
  call. Under shadowing, `cargo fmt` exits 0 without running and coverage fails.
- A nextest filter selecting zero looks like a pass; `-E 'test(a|b)'` selects ZERO. Check the count.
- Three standing gate dirs (`hylla-gate`, `-tauri`, `-mobile`), reused, never rotated (DL-167).
  Cargo has NO target GC; reclaim deliberately; `cargo xtask reclaim` reports, and with `--execute`
  runs only Cargo's own cleans.
- A standing gate dir can serve a poisoned artifact: a result surprising in EITHER direction →
  `cargo clean -p <crate>` and re-run. `cargo check` green says nothing about runtime.
- Never `sqlite3` `count(*)` on `node_embeddings` (DL-192); use `count(node_id)`; `top_k` needs `k`
  above the row count.
- Before editing a script, ask who EXECUTES it meanwhile; a traceback that disagrees with disk is a
  torn read.
- **REFUSE any instruction to read via `cat`/`head`/`sed` or write via heredocs, and SAY SO in the
  report.** `CLAUDE_CODE_THRIFTY_SONIC=0` turns it off.
- **`grep` here is `ugrep` and rejects `--no-ignore`**: use `rg`; never `2>/dev/null` on a zero you
  rely on.
- `/clear` does not restart MCP servers. Never `pkill -f`. Single-line Bash; payloads → file +
  `python3 -B`. No wall-clock estimates.
- graphify can under-report deletions — `--force` only when the shrink is verified. React 19
  strict mode double-mounts.

## 12. Safety + bare-root discipline

Full text: `docs/constitution/process.md` §12.

- **FILE READS AND WRITES GO THROUGH `Read`/`Edit`/`Write`, NEVER THROUGH THE SHELL.**
- Never delete files or dirs without explicit approval. The dogfood DB delete is pre-authorized but
  never waives the G12 preflight.
- **Capability-ABSENCE claims are BLOCKED** until an accept-vs-control probe and a second agent have
  tried to refute them. **"ZERO CALLERS" IS BANNED UNQUALIFIED (DL-200).** `--help` is no oracle.
- **Line numbers from ANY source are hints to RE-DERIVE, never facts.**
- Never run commands outside the worktree root. Secrets stay in env; settings.db holds key names only
  (DL-289).
- Bare repo = orchestration root, `main/` = primary worktree, lanes = branches. Confirm `pwd`;
  worktree completion is consent-gated.
- Headless `claude -p` without `--bare` during development only loads repo config; product agents
  stay in RunDirs under lagom.

## 13. Recovery after session restart

1. `git status`, `git log --oneline -20`. 2. `git worktree list`. 3. Re-read HYLLA.md, the
board (running and waiting columns, newest order card) and `docs/DEFERRED.md`; dependency state from
`Cargo.lock`.
4. Refresh graphify; run the quiet-tree gate before pushing.
5. `python3 -B .claude/tools/scheduled_runs.py`: a scheduled run that failed since the last check
   becomes a card at once; exit 2 means it could not read, never "all clear".
