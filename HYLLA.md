# HYLLA.md — the constitution

> ## RULE ZERO — ACCESSIBLE, CLEAR, AND SEEN BY THE AGENT THAT BUILT IT (dev-ruled 2026-09-19)
>
> **1. WRITE AND LAY OUT EVERY SURFACE SO A DYSLEXIC READER CAN ACT ON IT.** Every word, button,
> action, warning, error, empty state and layout is SHORT, PLAIN and SCANNABLE, with MORE DETAIL
> AVAILABLE ON REQUEST — never a wall of text first. One idea per line. Verbosity is noise, and noise
> is an accessibility failure.
>
> **2. MEET ACCESSIBILITY PROPERLY, NOT JUST THE DYSLEXIA LENS.** Keyboard reachability, focus order
> and visible focus, accessible names and roles, contrast, motion, screen-reader output, target size.
> Research current best practice and apply it; fixes land in the FE components so the DEFAULTS are
> right rather than each screen re-deciding. **Automated accessibility checks are REQUIRED, and a
> check that no gate RUNS is not one** — an a11y tier reached by neither hosted CI nor the pre-push
> gate enforces nothing, however good its assertions. Whether a given tier runs is state: derive it
> from `.github/workflows/`, `xtask/src/ci_job.rs` and §2.1, never from this file.
>
> **3. NO AGENT SHIPS A SURFACE IT HAS NOT RUN AND SEEN.** Planner, builder, reviewer and every
> workflow step: run the real app, or a simulator running the real thing, use it as a person would,
> and judge it on accessibility AND ordinary good design — wording, density, hierarchy, whether the
> next action is obvious. Screenshots are READ, not merely captured. A green suite is never acceptance
> for a surface (§3, §9).
>
> Where a rule below only half-covers this, this one supplements it; where one conflicts, this one
> wins.
> *Falsifiable: a shipped surface whose first screen cannot be acted on without reading a paragraph;
> UI work accepted with no executed run and no screenshot the agent actually read; an accessibility
> requirement asserted with no automated check behind it.*

> Loaded as common project memory from workspace root by any harness. **THIS FILE IS THE OPERATIVE
> AUTHORITY** for architecture, quality, safety, sequencing, AND dispatch/model policy: where it and
> another doc conflict on HOW TO EXECUTE, this file wins.
>
> **PRECEDENCE — INTENT vs EXECUTION.** This file SUMMARIZES ratified rulings, and a summary can
> lose a clause. **The ratification record governs INTENT; this file governs EXECUTION.** Records,
> in order: `docs/MVP_DECISIONS_LOG.md` (dated rulings, most recent wins) then
> `docs/PLATFORM_VISION.md`. **If this file is NARROWER than the record it summarizes, the record
> wins and THIS file is what must be corrected. A clause present in a record and absent here is a
> DEFECT HERE, never a repeal — reversal requires a new dated ruling naming what it supersedes.**
> Any §1 edit summarizing a ruling cites the record's `file:line` and is diffed clause-by-clause
> against it. `docs/PLATFORM_VISION.md:200-204` is PROTECTED — do not edit. Line identities drift:
> locate the persistence, omp and fusion rulings by their text before citing any of them.
>
> `AGENTS.md` was DELETED 2026-08-04 (developer decision); do not recreate it. `CLAUDE.md` in
> both bare root and `main/` = POINTER to this file, carries no independent rules. Any other
> document contradicting this one on EXECUTION loses.
> Read-first set: `docs/HANDOFF.md` **§0-START FIRST** — the ONLY handoff file, and the sole source of
> pending-chain sequencing. §0-STOP and §0-NOW are GONE; any block below §0-START still naming them is
> stale and does not gate anything ·
> `docs/MVP_EXECUTION_PLAN.md` (unit specs/tracks; wave framing superseded by handoff groups) ·
> `docs/PLATFORM_VISION.md` (ratified rulings) · `docs/DEFERRED.md` (everything postponed +
> why).
> **DEPENDENCY STATE IS THE MANIFESTS AND NOTHING ELSE: `Cargo.toml` + `Cargo.lock` for Cargo, and
> `app/package.json` + the catalog in `app/pnpm-workspace.yaml` + `app/pnpm-lock.yaml` for the FE tree
> (DL-323 item 1 — a held-back FE pin lives in the catalog, where a `WHY` comment can sit beside the
> version that JSON cannot carry).** Do not create a prose pin
> ledger (DL-305): a pin in prose is state in prose and drifts from the manifest — a catalog is a
> MANIFEST, not prose. Deviation rationale — observed
> failure, rejected alternatives, advisory/yank status, re-evaluation trigger — lives in
> `docs/MVP_DECISIONS_LOG.md`, beside a `WHY` comment at the pin itself. Never re-create a successor.
> `docs/archive/` is HISTORICAL — never cite it as current state (DL-203).

## 1. What Hylla is

Local-first knowledge-graph workbench: ingest code/docs/papers → versioned graph (embedded
libsql), enrich bottom-up w/ grounded summaries, map cross-domain concepts, serve grounded
context to AI agents over MCP; + agent-orchestration layer (workflows, fusion, audit) + Tauri
desktop app (terax fork). Users BYO harness (Claude Code, Codex, omp, …) + API keys; Hylla
builds NO LLM infrastructure.

> **THIS SECTION IS NORMATIVE ARCHITECTURE — WHAT HYLLA MUST BE. IT IS NOT A STATUS REPORT.**
> Where the implementation does not yet conform, that is a defect tracked in `docs/HANDOFF.md`,
> never a repeal. **NEVER cite this section as evidence that something is SHIPPED.**
> Per DL-203, a fact lives in exactly ONE file: ratified intent = `docs/MVP_DECISIONS_LOG.md`
> (resolve by DL NUMBER) · current state = `docs/HANDOFF.md` · normative detail = `SPEC.md` ·
> process = `docs/CASCADE_METHODOLOGY.md`. This section STOPS SUMMARIZING RULINGS: it states the
> invariant and cites the DL. When a summary here and its DL entry disagree, **the DL entry wins
> and this file is the defect.**

Decided, load-bearing every wave:

- **HYLLA HARDCODES NOTHING — IT ENFORCES DECLARATIONS AND FAILS LOUD. This is the first rule;
  everything below is subordinate to it.**
  No workflow, no fusion, no review process, no hook, no isolation policy, no taxonomy MAY be
  compiled in. **Users DECLARE; Hylla type-checks the declaration, runs it, ENFORCES that what was
  declared actually happened — and HARD-FAILS passing the real error UP, never hiding or papering
  over it.** Our own defaults ship as **downloadable, user-editable DEFINITIONS**, never as
  compiled-in behaviour. The analogy is a type-safe language: do nearly anything, but be told when
  you broke your OWN stated intention, or when something silent happened. This is SPEC §1.1.4
  *primitives-not-policy* generalized from agent kinds to workflow/fusion/hook/isolation/taxonomy
  kinds. A compiled constant that a user cannot override by declaration is a violation of this
  rule even when its VALUE is the one we want (DL-196, DL-197). **The only exceptions are ones the
  developer has ruled fixed, each named where it lives** — today: a summary is ALWAYS embedded
  (DL-320 item 3, below).
  **Calling an agent is JUST running a CLI command.** ONE `argv` list the user declares, with
  user-written placeholders Hylla substitutes (run dir, settings path, MCP config). Harnesses change
  fast, so nothing about them is compiled in — a new harness needs a definition, never a recompile.
  **Isolation is NOT an exception**: per-agent settings/CLAUDE.md/MCP is the REQUIRED default
  workflow definition. Users run agents wherever they want; the shared-context
  problem only arises when agents share a directory. If a user wants a harness's built-in workflows,
  they keep them — THEY decide. Our defaults strip that bloat from spawned-agent context.
  **Lagom is dual-purpose AND cross-harness**: authority gating (narrow-only merge) plus per-agent
  settings/instruction TRANSLATION between harnesses (Claude Code ↔ Codex ↔ any grouping), with the
  translations themselves user-definable (DL-158 — the translation half is unbuilt; HANDOFF carries no entry, so derive its state from the code).
  *The open conformance defects against this rule are inventoried in `docs/HANDOFF.md`, except the
  translation half above, whose state is derived from the code.*
- **CODE INGEST IS LSP-FIRST, LEVEL-BUILT, ROOT-RELATIVE, BRANCH-TRUE AND SUMMARY-EMBEDDED (DL-345,
  DL-346, DL-348 items 1-10). THESE ARE THE FOUNDATION; EVERYTHING ELSE IN THE CORPUS STANDS ON
  THEM.** The model is the developer's own 2023 fenec/python_parser work and his 2025 PLAN.md
  (`d726cd0f`), given its vocabulary by Code-Craft / HCGS (Sounthiraraj et al., Cisco,
  arXiv:2504.08975) — credit both wherever the model is described (DL-348). Read
  `docs/evidence/LSP_INGEST_ROOT_CAUSE_2026-09-17.md` before touching ingest.
  (1) Cross-file edges, including `calls`, come from the LANGUAGE SERVER, with tree-sitter. **A code
  language whose server is not on the system is NOT ingested**: the typed error reaches the user
  naming the server and how to install it, and static resolution is NEVER a fallback. Code with no
  language server, and non-code formats (ebooks, PDF, docx), follow their own DECLARED rules (DL-348
  item 1). (2) **LEVEL MEANS DEPENDENCY LEVEL, never nesting**: level 0 relies on no code defined
  inside the artifact (stdlib and third-party do not count), and level n is ALWAYS the artifact
  itself — the same for code, papers and ebooks. Code nodes are language units, never file nodes;
  containers above the file are built as the language defines them (a Go package is a directory).
  **A CONTAINER'S LEVEL IS 1 + THE HIGHEST LEVEL BELOW IT** — modules, packages, directories, and
  above them branch and artifact — and **LEVELS NEVER SCHEDULE ANYTHING** (DL-351, answering DL-348
  item 2). A node summarises the moment its children and dependencies carry summaries, so a level-15
  node may run while a level-4 node is still going; the only ordering is "start at level 0 and
  proceed as each node is unblocked". A summary's context is the summaries of its IMMEDIATE children
  and dependencies plus its own raw content — never the whole chain below it.
  (3) **A change re-summarises everything above it**: a node whose dependency changed gets a new
  summary even when its own bytes did not, all the way up to the artifact (DL-348 item 3).
  (4) Path ids are relative to the ARTIFACT root — a code base, a paper or an ebook — never absolute
  (DL-348 item 4). (5) Ingest reads ONE DECLARED branch, default `main`, never an unverified
  directory (DL-348 item 5). (6) **EMBEDDING UNITS ARE PER-LANGUAGE DECLARED RULES**: function-level
  units embed their CONTENT, containers (modules, crates, packages and above) embed ONLY their
  summary, a summary is always embedded, and statement-level nodes are graph-only (DL-348 item 6).
  (7) **CONTENT IS STORED ONCE**: a higher node holds a specific edge to the content below it, and the
  full raw content is reproducible from the graph alone (DL-348 item 7). (8) Vector search is EXACT
  by default and never silently under-returns; the approximate index is a declared, tested,
  benchmarked mode for large corpora (DL-348 item 8). (9) Every retrieval claim is benchmarked
  against known-good baselines, including a graphify head-to-head (DL-348 item 9). (10) Foundation
  tests on a real sample artifact stay red until the founding behaviour exists, and no one may mark
  them done or skip them (DL-348 item 10). (11) Every agent uses Context7 as evidence (§8).
  **Only the developer defers or drops a ruled requirement, project-wide (DL-348 item 11);** an
  orchestrator or planner deferral is void. *Falsifiable: the clauses of DL-345, DL-346 and DL-348
  items 1-10.*
- **Provider-not-decider CORE (SPEC §1.1.20, amended 2026-07-12).** Core crates supply grounded
  graph context; skills return graph-group + findings + `suggested_next` + UNKNOWNS — NEVER
  verdicts. HARNESS LAYER (workflow engine, harness runner, fusion, audit) = separate crates ON
  TOP; provider purity = core-crate-boundary invariant, not repo-wide ban.
- **Skill = graph-pull/graph-nav primitive** (DL-45; no `debrief` aliases). Wire `hylla_skill_run`/`hylla_skill_list`, crate `hylla-skill`, types
  `SkillDef`/`SkillResult`, CLI `hylla skill`. Skills traverse the static graph (tier-1 + tier-2
  nodes, §6.2) to surface state + prevent-before-it-happens findings — never verdicts.
- **Concept mapping = cross-domain concept groups**: embeddings PREFILTER + LLM pairwise VERDICT
  (both, never slug-match) over ENFORCED bottom-up summaries grounded in ALL containment
  children. Graph-native exact sense identity: exact corpus `NodeId` authoritative; immutable slug
  = human/path key; legacy slug-derived IDs grandfathered; caller-stable UUIDv4 keys mint
  retry-safe opaque homonyms; zero/one/many lookup NEVER guesses; aliases, `expresses`, pure-refine
  plans target exact senses; MCP Auto/Exact/New returns canonical `sense_id`. Exact-ID
  `ConceptMutation` CAS substrate = global membership/alias inventory + same-transaction retirement
  guards. Atomic storage-backed refine lowering runs as a typed multi-scope concept transaction —
  **partial per-scope lowering is FORBIDDEN**. Per-model thresholds, never universal constants.
  *Unit sequencing (CS1, E7b, E7c, E8) lives in `docs/MVP_EXECUTION_PLAN.md` under DL-113, DL-117
  and DL-119 — including fresh-anchor production CAS, E7c's MCP ownership, and the bar that
  cross-artifact polysemous correctness may NOT be claimed until E8 lands; status in HANDOFF.*
- **Summary enforcement**: `hylla_enrichment_context` + `hylla_submit_summary` +
  `hylla_enrichment_ready` (ready-NOW per-node feed, never level batches), containment-scoped
  child-completeness gate. Enrichment agent-driven by default (§1.1.24). **ALL summary and concept
  GENERATION MUST run as spawned harness agents; `ChatModel` MUST NOT be the generation path, and
  MCP sampling is neither the default nor a fast path (DL-193).** Conformance state: HANDOFF §1.
- **Storage = ONE trait, ONE adapter: embedded libsql.** Two bands, each with its own general
  write unit. **COMMITTED band:** `apply(ChangeSet)` — the only general committed-band write unit —
  plus `apply_cas` (typed guarded intents, incl. exact concept mutation CAS) and `promote_working`
  (GDD-commit atomic promotion: re-stamp closes + open committed + delete working residue in ONE
  txn). **GDD WORKING band — the CURRENT in-place mechanism, NOT the settled GDD design:**
  `advance_working` / `advance_working_set` take `Vec<WorkingSetOp>` and UPDATE working rows in
  place, with their own validate-all-before-any-write + CAS contract, and carry no per-edit history.
  GDD storage MUST serve the paired-copy model (DL-322, SPEC DES-160), and **DL-323 item 4 RULED that
  this band does NOT survive inside the copy: the edit clock becomes ordinary versioned close/insert on
  the copy, and `promote_working` is retired as GDD publication.** Its CAS validation and
  validate-all-before-any-write contract are KEPT and extracted; legacy decoding stays until migration
  completes. Everything else on the trait is a NARROW TYPED operation, never a general
  write unit.
  **Reads cursor-drained by default.** Explicit `limit` = truncation only, and truncation is ALWAYS
  REPORTED. Search tools = thin projections over storage search capability. Nebula seam guard: no
  caller assumes libsql-FTS5/free-transaction semantics. **Production corpus adapters MUST expose
  vector capability** (EMBEDDINGS REQUIRED, below): a vector-less adapter may satisfy the ABSTRACT
  storage seam, but ingest REJECTS it before mutation.
- **Versioning = REAL time-travel.** Window-closing in atomic `apply()`, typed temporal predicates
  (snapshot =/≤/≥/</>, version ranges, git-hash-range→ordinal; `as_of` = sugar), forward-only
  ingest, identity-triple upserts, persistent slug registry + rename alias edges.
  **Three-tier temporal model**: `Snapshot` = ingest-count i64 ≠ `Version` = release identity i64
  (semver bit-pack `major<<42|minor<<21|patch`, fail-loud overflow, prerelease = label only;
  git-hash → first-parent ordinal per (artifact,branch), raw hash kept as provenance, fail-loud
  shallow clone) + a persisted snapshot↔version mapping table. Branches:
  `ArtifactRef{artifact_id,branch}` mandatory non-empty; ONE db, branch = filterable — NEVER
  artifact-copy-per-branch.
  **A QUERY CARRYING NO VERSION, SNAPSHOT OR GIT INFORMATION RETURNS ONLY OPEN WINDOWS.** Absence of
  temporal information IS the request for latest: no separate factual-query call, no extra field, no
  parameter to add. Every surface OWES it — MCP, CLI, fe-api, and anything built on them.
  **A DELETED NODE'S EMBEDDING WINDOW CLOSES WITH IT.** Retirement MUST be part of the write and MUST
  be ordered after the node legs, on EVERY route that can delete — a vector index that outlives its
  node is a BUG against this rule, never an exception to it. The same obligation binds every projection that can
  return a node reached indirectly: concept-group membership and path routing OWE the pin exactly as
  node reads do.
  **OLD and REFUTED are DIFFERENT AXES**: a closed window is temporal and does not appear without an
  explicit temporal query, while a refuted node that still exists has an OPEN window and APPEARS,
  suppressed by RANK — which obliges every serving path to RANK, since a path that skips the blend
  can neither exclude nor demote a retracted node (DL-245). **A branch is a LINE OF DEVELOPMENT, not a source-control concept** —
  a book author runs parallel drafts of a chapter on branches, both real, neither a mistake — so the
  same-thing key is the `(artifact_id, branch)` PAIR (DL-257, DL-258).
  **TWO IDs on EVERY node AND EVERY edge (DL-217)**: a deterministic path-derived id, navigable and
  SHARED across versions of the same logical thing; plus a UUID unique to that version/snapshot RANGE,
  bound to its start and end. **REQUIRED, not a convenience** — when `a.b` consumes `y.z` and `y.z`
  changes, the edge CLOSES and a new edge opens, and **`a.b` becomes a NEW version with a NEW uuid
  even though its own source bytes did not change**, because its summary accumulates from its children
  and dependencies. A path id cannot express that: two versions of `a.b` share it by design. Window
  bounds are spelled `snapshot_start`/`snapshot_end` (DL-219).
  **This paragraph is the REQUIREMENT. Whether a given path conforms is state — derive it from the
  tree before relying on any temporal query, never from this file.**
- **Weighted graph**: `veracity` (durable external fact, DOI-keyed retraction sources, via
  `apply()`) ≠ `confidence` (provenance trust) ≠ `activation` (usage reinforce/decay, NON-versioned
  side-table, never through `apply()`). Rerank blends all three + a UCB exploration bonus.
  TrustRank propagation = eval-gated (`docs/DEFERRED.md` EG1).
  **Refutation FLAGS and BUBBLES; it NEVER force-recomputes.** A refuted node and its outgoing edges
  are marked, and the mark propagates TRANSITIVELY along ACTUAL dependency edges toward dependants —
  bounded by dependency, never by topological proximity. A dependant receives a review flag and a
  credibility reduction, never an automatic rewrite. **⚠ THE PROPAGATION IS DESIGN, NOT SHIPPED
  BEHAVIOUR: no production writer sets `Enrichment.review_due`, nothing propagates, and the column is
  unindexed. Conformance lives in `docs/HANDOFF.md`, never here.** What DOES ship: `veracity` as a
  range-validated float in 0..1 on nodes and edges, and a retraction sync (`hylla ingest retractions`,
  Crossref/OpenAlex/Retraction-Watch) writing a FIXED THREE-VALUE map over retraction kinds — already
  graded, not a boolean, and not to be simplified into one. Grading BEYOND that fixed map, declaration
  of its constants, and a community-legitimacy mechanism for who may refute are roadmap
  (`docs/DEFERRED.md` RM28, RM29). **Hylla claims no corpus-scale determination of scientific veracity
  and no literature-scale lookup** (DL-257).
- **GDD edit leg ships in slice one**: file-first two-phase dual-write coordinator,
  region-anchored edits, xxHash64 anchor contract vs bage. **Product goal: agents edit through
  Hylla's bage-based GDD tools, never their built-in file tools.**
  **GDD IS FOR DEVELOPING ANYTHING — it is NOT a code feature that tolerates documents.** Development
  means iterating on a body of work: prose, notes, papers, books, research and creative work are in
  scope on the same terms as code. **MVP scope is code AND Markdown, with a DIRECTORY of many Markdown
  files a first-class case rather than a special one.** Beyond those two, Hylla builds only what bage
  actually parses and ships it WITHOUT a correctness promise — limits are found by execution and
  STATED, never promised away. Format conversion (docx, epub, PDF) is roadmap (`docs/DEFERRED.md`
  RM30). The standard: Hylla and GDD work as well for non-coding work as for code, and any shortfall
  is a named roadmap gap, never a scope boundary to defend (DL-258).
  **GDD HAPPENS ON A COPY, NEVER ON LIVE STATE (DL-322, SPEC DES-160).** A GDD workspace is a new
  branch of the artifact holding a copy of its graph, PAIRED with the files — a git worktree on a
  matching branch in a temp dir for code, a temp dir of copies for non-code. **Agents act ONLY on the
  copy.** What shares a copy is the USER'S DECLARED grouping, never a compiled workflow concept. Merge
  is FILES FIRST: git merges and fails loud on conflict, then ingest of the merged commit updates the
  live graph, carrying over a summary by path id + content hash ONLY where neither the node nor
  anything it depends on changed — a dependant of a changed node re-summarises (DL-348 item 3); non-code merge fails
  loud if an original changed since the copy. Copy history retention is a DECLARED, DOCUMENTED setting.
  **⚠ THE MECHANISM BELOW IS WHAT SHIPS TODAY AND IT EDITS IN PLACE ON LIVE STATE — the defect DL-322
  corrects. DL-323 item 4 RULED which parts survive: KEEP-PART. KEPT — bage integration and the
  xxHash64 anchor parity, locator conversion, the file-first coordinator with read-back verification
  **kept only ON CONDITION its cleanup and partial-write reporting are corrected, including the
  `applied_landed_disk` docstring that promises no disk change where bage can land bytes and then
  fail clearing its WAL**,
  reingest's range/containment classification and its typed contained-arm error, the atomic rename
  ChangeSet, and node/edge CAS validation. REPLACED — the scaled-snapshot edit clock, in-place working
  writes, the band projection, `promote_working` as publication, the live restore/reopen/wipe
  lifecycle, band-keyed session and path inference, and the shadow graph merge. Read the paragraph
  below as SHIPPED STATE, never as the design.** GDD working states = scaled
  i64 snapshots (`N*SCALE+seq`, SCALE~10^6; committed = integer×SCALE); working rows UPDATEd in
  place; CAS/ABA = advancing seq + region_hash; promotion = `hylla_gdd_commit` MCP tool (git commit
  runs THROUGH Hylla; **GDD promotion records git-hash PROVENANCE ONLY — the INGEST path records
  the `GitOrdinal` release stamp**, and an explicit `--release-version` records `SemverBitpack`
  instead; pre-session rows close at (N+1)×SCALE, working residue deleted, ONE atomic apply);
  abandon = delete working rows + git restore; an unmapped git HEAD MUST fail loud with ZERO
  mutation (`GddToolError::UnmappedGitHead`), subject to documented orphan/external-HEAD residuals;
  PROACTIVE external-commit detection is roadmap RM16. **Contained-arm ambiguity MUST return a
  typed fail-loud error, never a silent close** (SPEC INV-179).
  **REQUIRED: ingest MUST REFUSE on any GDD working rows** — fail-loud report,
  zero mutation, NO auto-clean (DL-234, reaffirmed by DL-322 until the copy ships); cleanup only
  under an explicit recorded override, committing inside the candidate-apply transaction (SPEC
  INV-077). **A read failure REFUSES too**: an unreadable band read as "no session" restores the
  destructive sweep through the back door. **Never use ingest as cleanup.** Conformance is state —
  derive it from `docs/HANDOFF.md` and the code, never from this file.
- **Workflows**: declarative **USER-DECLARED**-typed DAG skeleton (serde JSON, settings.db,
  FE-renderable, auto-triggers user-declared agent types) + rquickjs-sandboxed JS hooks
  (capability-scoped: injected hylla ops only; ops/memory/timeout caps). **Node PRIMITIVES**:
  `agent | parallel | pipeline | conditional | loop`. **Workflows OWE a declarable NON-AGENT COMMAND
  step — cleanup and similar — whose shape (a sixth primitive or a declared harness kind) is an open
  developer fork (DL-331 item 5).** **`reduce` is NOT a `Node` variant** — it
  exists only as a `HookKind`. **`judge` and `fusion` are NOT primitives**: they MUST become shipped
  workflow DEFINITIONS composed from those primitives, exactly as a user composes their own, so that
  adding a composite needs no recompile. **Hook kinds MUST likewise be an OPEN registry supplied by
  the definition.** The failure taxonomy an end-of-workflow audit agent classifies against MUST be
  the DECLARED one; MAST is our default taxonomy and MUST ship as a user-replaceable DEFINITION.
  **Fusion = both paths user-selectable (naive judge-compose + bage unit-level); full
  customizability, lock-in nothing — users can design their own fusion/judge compositions**
  (`docs/PLATFORM_VISION.md` RULINGS, "fusion = BOTH paths"). Per-agent contribution % logged (generic audit substrate,
  independent of whether anyone fuses). **The FE is a viewer/editor over definitions — never a
  second workflow engine.**
  **AUTONOMY PRIMITIVES — THE ENGINE OWES THESE; THE DEFINITION OWES THE BEHAVIOUR (DL-311).** The
  split is the whole rule: **a primitive no document assigns to the engine is a GAP, not a freedom**,
  and a behaviour the engine knows is a §1 violation however right its value. **(1) EVENTS.** The
  engine PUBLISHES typed run events whose NAMES come from the declaration, a definition-supplied
  SUBSCRIBER matches them, and **every activation DURABLY RECORDS THE EVENT ID THAT CAUSED IT, with
  that join QUERYABLE. ORDERING IS NOT CAUSALITY** — an output-driven loop reproduces "event preceded
  activation" exactly, so only the recorded id can tell the two apart, and only it can answer *why did
  this run* for anyone but us. The engine holds NO event→action table and knows no process concept:
  not "QA failure", not "planner", not "replan". **(2) SUSPEND/RESUME, MVP not roadmap.** Durable
  continuation state, a resume surface, and a timeout whose value, recipient AND expiry action are all
  DECLARED. A restart MUST NOT lose a suspended run; a resumed run MUST NOT re-execute a completed
  step; an unanswered escalation is bounded by the declared timeout. Those failure modes are the
  ENGINE's because they hold for every declaration. **A human-in-the-loop engine that cannot WAIT is
  not one.** **(3) Per-step retry is definition DATA, and exhaustion routes to a DECLARED target.**
  **Event names, kanban columns and the audit failure taxonomy are OPEN REGISTRIES seeded by shipped
  default definitions, never compiled enums (DL-312 supersedes DL-10 OQ5/OQ6 on closure only — the
  researched content survives as seed rows).** An undeclared name is refused LOUDLY, which is stronger
  than a closed list because it also refuses what a closed list never anticipated.
- **Harness runner + universal agent isolation (SPEC §1.1.30, §14.1)**: EVERY agent Hylla launches —
  workflow, fusion, judge, AND hylla-internal enrichment/summary + concept-mapping — runs in its OWN
  short-lived isolated tmp dir w/ own settings.json + own lagom-gated MCP config — **the REQUIRED
  default workflow definition, which MUST be test-proven to harden.** Users declare otherwise if
  they want; Hylla enforces whatever was declared.
  **Lagom = DUAL purpose, and the two halves take DIFFERENT tools — do not conflate them (DL-197):**
  **(1) CONTEXT MINIMALITY — a DENYLIST is CORRECT and WANTED here.** Keeping builtin file and
  shell tools out of an agent's ADVERTISED tool set keeps them out of its CONTEXT WINDOW, which is
  the point. This property holds only where the adapter can actually remove a tool from the
  advertised set; where a harness merely refuses denied tools at an approval gate, the denial buys
  authority-gating-by-refusal and buys NOTHING for context, and Hylla MUST fail loud rather than
  pretend a removal declaration was honoured.
  **(2) AUTHORITY GATING — deny-by-name is NOT a capability boundary (measured bypass).** The
  boundary is the lagom seal plus pinned-argument policy: policies pin branch + snapshot/version
  bounds as fixed tool args, so agents structurally cannot read OR write other branches. Minting
  policies right IS the authority model. A denylist must NEVER be presented as it.
  Internal agents reach code ONLY via gated GDD MCP — never a real-project `cwd` (`cwd` =
  RunDir-relative only; cwd-escape designed out). Default profile: GDD MCP = only file surface,
  `hylla_gdd_commit` = only commit surface — **the DEFAULT declaration, NOT mandatory policy:
  users MAY declare other file/git surfaces and Hylla enforces + audits exactly what they declared
  (DL-160)**; dirty-git-tree ingest = typed reject default + explicit `allow_dirty`. ONLY the
  orchestrating consumer harness runs from project cwd — that is the CONSUMER's declaration, not
  Hylla policy. Enforcement-by-construction = the authority model. Real filesystem confinement
  requires the settings sandbox (`denyRead`/`denyWrite`, OS-enforced); a RunDir supplies a cwd and
  is NOT confinement on its own. Declaration = `argv[]` (user-written placeholders) + env · cwd ·
  config-seed · output-mode · timeout · api, persisted in settings.db.
  **SECRETS: a declared env VALUE MUST be REFUSED, never stored.** Key NAMES persist in settings.db;
  values are supplied at spawn time from the environment. **This is an ENV-MAP rule: `argv` is stored
  AS DECLARED and never content-screened, because an env value has somewhere better to live and an
  `argv` value does not (DL-289).** Every write path MUST reject before
  serialization, naming the offending VARIABLES only, and the refusal MUST carry a permanent
  never-`#[ignore]`d on-disk CI lock. **Deserializers remain an exfiltration surface and parse
  boundaries outside `hylla-settings` are UNAUDITED (DL-169).** Provenance: DL-164. Erase scope,
  conformance and the bounded residuals: derive from the code; `docs/HANDOFF.md` carries no entry.
  Embeddings = own openai-compat adapter (user-configured); everything customizable.
- **Agent tool-call audit (SPEC §1.1.31, §14.5)**: every hylla-spawned agent's full tool-call stream
  → durable `audit.db` (its own db, distinct from corpus, settings and work), settable retention window,
  queryable per workflow/agent/run; ground truth for honesty checks. Rundir transcript promotes to
  audit.db on completion before GC.
- **Persistence split — FOUR databases**: corpus `hylla.db` + separate `settings.db` (settings,
  harness tuples, prompt templates, workflow defs) + `audit.db` (agent tool-call streams, below) +
  `work.db` (the WORK graph: runs, cards, comments, questions, answers, outcomes — its own file so no
  corpus query can return a work node, DL-336, DL-348 item 18), all in platform `app_data_dir`,
  resolved through hylla-config (sole path authority; `settings.db`, `audit.db` and `work.db` always
  under the data root, never moved by a corpus `storage.db_path` override); dev mode = `-dev` suffix
  via `cfg!(debug_assertions)` + `HYLLA_DATA_DIR` escape hatch.
- **Crash recovery universal**: GDD sessions = WAL + stale-seq detect → resume/abandon; structural
  ingest = atomic apply + run journal → wipe+redo; enrichment = per-node durable completion → ready
  feed re-emits ONLY incomplete nodes on restart (never re-spend tokens on done summaries).
  **All three legs are REQUIRED contracts. All three are MET, each with an executed restart proof;
  conformance per leg is derived from the code and each leg's restart proof; `docs/HANDOFF.md` carries no entry.** Enrichment's completion is a PERSISTED NODE
  FIELD, not a side store: the ready predicate reads `node.enrichment` from the committed band, so a
  restart re-offers only unsummarized nodes. **A keyword grep is not a conformance oracle in either
  direction** — do not argue this leg's state from the presence OR absence of `durable`/`resume`.
- **Prompts fully customizable**: per node-TYPE × ACTION × **PROFILE** registered templates (NO
  generic fallback — missing type = fail-loud; a profile NEVER silently falls back to another
  profile's body), editable FE + orch MCP, persisted in settings.db. A PROFILE is a user-named set
  chosen at ingest — `math-books`, `chem-epub`, `rust-project` — with no fixed vocabulary (DL-253).
  Node-type coverage is defined over the USER-DECLARED semantic kinds (DL-195), never a compiled
  enum. Untrusted content fenced ⟪HYLLA_DATA⟫: the fence lives IN the template body where an editor
  will see it, carrying a short WHY, and the render path FAILS LOUD if a custom template
  interpolates untrusted content without it — editable and improvable, never loseable by omission.
  This reduces the injection surface; it does not close it, and nothing here claims otherwise.
- **SEVEN INVARIANTS**: NO SILENT CAPS · SEARCH-FIRST · AGENT-DRIVEN ENRICHMENT default ·
  PER-MODEL THRESHOLDS · GENERATED TOOL DOCS (SPEC §1.1.22–26) · **ENFORCE-THE-DECLARATION** —
  Hylla hardcodes no workflow/fusion/review/hook/isolation/taxonomy policy; it enforces what the
  user declared and hard-fails, surfacing the real error, when it cannot — · **EMBEDDINGS ALWAYS**
  (outside an explicitly declared, LABELLED structural-only ingest — DL-320 item 4; a summary is
  embedded whenever one exists).
- **EMBEDDINGS ARE SIZED SO SEARCH WORKS AND NOTHING IS LOST (DL-319, DL-320).** Content splits by a
  USER-DECLARED size in CHARACTERS, set in settings.db through BOTH Tauri and MCP, globally AND per
  ingest — never a compiled limit. A size the embedding model cannot take is a LOUD failure, never a
  clamp. An oversized unit splits into NEW nodes carrying the same deterministic path id enumerated
  `_N`; the split size IS node parsing size, so edges attach to those nodes. **WHAT CODE EMBEDS FOLLOWS
  THE LANGUAGE'S DECLARED UNIT RULE (DL-348 item 6): a FUNCTION-LEVEL unit embeds its CONTENT, and its
  SUMMARY once one exists; a CONTAINER (module, crate, package and above) embeds ONLY its summary;
  statement-level nodes embed nothing. In ENRICHMENT mode (no summaries by declaration) a function-level
  unit embeds its content; what a CONTAINER embeds in that mode is UNRULED — DL-328 says its own
  content, DL-348 item 6 says only a summary — and is owed to the developer, never settled by an
  implementer. STRUCTURAL mode embeds nothing and says so (DL-328). A container
  reaching the embedding path in a mode that promised it a summary, and carrying none, HARD-FAILS
  naming the node — never degrades, never generates a summary inside ingest (DL-328). NON-CODE content
  embeds each chunk's CONTENT AND its SUMMARY when one exists. A SUMMARY IS ALWAYS EMBEDDED — a
  deliberate, developer-ruled fixed rule.** No eligible byte may be absent from
  every node. **Structural-only ingest is an MVP mode only when honestly LABELLED**: nodes and artifact
  metadata state that embeddings and summaries are absent, and docs and tool docstrings say so.
- **EVERY ROW IN EVERY HYLLA DATABASE CARRIES A UUID; code and content nodes also carry a deterministic
  path id (DL-321, widening DL-217).**
- **EMBEDDINGS REQUIRED is a GRAPH-VALIDITY invariant, NOT a hardcoded provider/model/workflow
  policy (DL-161).** The distinction is load-bearing and must stay explicit, because the first rule
  makes HARDCODES-NOTHING supreme. Every production corpus adapter MUST expose vector capability.
  **Users declare provider, model, dimension, guards, and fallback; Hylla chooses NONE of them.** On
  every EMBEDDING-ENABLED ingest a MISSING declaration is invalid input, rejected BEFORE publication;
  an explicitly declared structural-only ingest instead MUST label its nodes and artifact metadata as
  carrying no embeddings and no summaries (DL-320 item 4). Outside that labelled mode, an oversized
  unit SPLITS losslessly into `_N` nodes rather than being rejected (DL-320 item 2), code embeds by
  declared mode and the language's declared unit rule (DL-328, DL-348 item 6) and non-code chunks embed content and their summary when one exists (DL-319), and an embedding-enabled ingest
  containing eligible content MUST HARD-FAIL rather than publish a wholly vector-less result.
  **Contentless nodes and zero-eligible ingests may legitimately produce zero embedding rows** — the
  invariant is about eligible content, never a raw row count.
  **WHY:** vector search IS the differentiator — graphify cannot do vector search at all, so parity
  is the FLOOR and embeddings are how we pass it; and the embeddings PREFILTER is load-bearing for
  concept mapping (SPEC §4.3.2 = prefilter AND LLM verdict, never slug-match alone).
  *Falsifiable: an embedding-enabled ingest containing ELIGIBLE content that publishes a node with
  no embedding; an embedding-enabled surface accepting a missing embedding declaration; a
  structural-only graph whose nodes or artifact metadata do not state the absence of embeddings and
  summaries; Hylla selecting a provider, model, or dimension the user did not declare.*
  **VERIFY BY READING ROWS, never a success report** — and never with the external `sqlite3`
  binary's `count(*)` on `node_embeddings` (DL-192; §11 records the measured hazard and the exact
  probe rule, including that `k` MUST exceed the expected row count).
  **WHEN EMBEDDINGS FAIL, THEY FAIL LOUDLY AND THE PROCESS STOPS (dev-ruled 2026-09-10).** There is no
  "continue without", no silent degrade, and no quiet retry forever. Embeddings come from an
  openai-compat HTTP endpoint the USER declares, however near or far that endpoint is, so a provider
  that hangs or errors is an ordinary condition and must surface as one. **A HANG IS A SILENT FAILURE
  AND IS THEREFORE THE WORST CASE**, which is why `BoundedEmbedder` is a TYPE-LEVEL PROOF that
  `timeout` + `connect_timeout` were set: an embedder that cannot be constructed untimed cannot hang
  unbounded. **Any hole in that proof — a constructor that skips the timeout, however feature-gated —
  is a defect against this rule, not a convenience.** A test that wants speed takes a SHORT timeout,
  never no timeout.
  **BOUNDED BACKOFF, USER-DECLARED LIMITS, AND ORDERED FALLBACK ENDPOINTS ARE ROADMAP, NOT MVP**
  (`docs/DEFERRED.md`): a declared retry ceiling, and a declared secondary/tertiary endpoint to try
  when the first is exhausted. Those are the user's choices to declare, exactly like the provider and
  model. **Failing loudly NOW is what makes that future safe to add** — a system that already stops at
  the boundary can grow a declared backoff in front of the stop, whereas one that degrades quietly has
  nowhere to put it. *Falsifiable: an embedding failure that does not stop the process; an
  `Embedder` reachable in any build without a timeout bound.*
- **Embeddings guard + tiering + usage skills (DL-41)**: per-model `max_input_tokens` pre-flight
  guard, typed per-item InputTooLong, batch isolates offender, reported (never silent) fallback —
  for CONTENT the answer is SPLIT into `_N` nodes (DL-319, DL-320), and rejecting or aborting an
  oversized content unit is a defect, never a successful outcome; a model-capacity failure is loud
  (SPEC DES-120); node-split op user+orch-decidable, FE + orch MCP
  only (§6.10); per-algo model + reasoning-effort tiering keys editable FE + orch MCP, gated agent
  MCP config-mutation-free (§7.7/§5.4); Hylla MUST ship harness usage skills — agent-protocol skill
  seeded into every spawned RunDir + user onboarding skill, tool docs from generated registry
  (§6.14). Contributors BYO embeddings (no bundled default, fail-loud unset); the dev/test route we
  actually use is recorded in `docs/HANDOFF.md`, not here.
- **Trust boundary (DL-1; ingestion arm DL-249 as amended by DL-250)**: TWO surfaces, distinct rules.
  (1) **Ingestion** — **MVP INGESTION RUNS CODE, ASSUMES ITS INPUT IS TRUSTED, AND BUILDS NO TRUST
  MACHINERY (DL-250, superseding DL-249's never-execute clause).** LSP-assisted ingest is MVP and
  REQUIRED: language servers are how cross-file EDGE CORRECTNESS is achieved, and they execute code —
  rust-analyzer `build.rs`/proc-macros, tsserver plugins, gopls toolchain paths.
  **THE MVP CONTROL IS A WARNING, NOT A GATE, so it must reach the point of use: every ingest tool
  definition and CLI surface SAYS "DO NOT INGEST UNTRUSTED CODE."**
  The axis is EXECUTION, never visibility: reading bytes does not run them, so **file visibility is
  not the hazard; code EXECUTION is.** Non-LSP ingest remains static — no subprocess, no
  code-executing git ops; ingest git reader = pure-Rust gix `Options::isolated()` +
  `filter_config_section` denying repo-local config, so filter drivers are structurally dead rather
  than merely unused. Untrusted content always fenced ⟪HYLLA_DATA⟫.
  **PER-ARTIFACT TRUST STATE — each artifact carrying its own trusted flag — plus sandbox isolation
  are ROADMAP (RM20/RM19/RM23), and together they are what REPLACES the assumption**, making it safe
  to ingest code you do not own. **No ingest-side trust gate is built at MVP, and its absence is
  CORRECT rather than a defect.** (2) **GDD/editing**
  — TRUSTED (dev-owned/actively-worked) repos ONLY, NEVER untrusted; gated by the MVP **trust
  popup** (VS Code/Claude Code-style "do you trust this?"; dirs+repos persisted in settings.db;
  GDD/edit tools refuse on untrusted). On trusted repos git status/LSP/format (bage GDD-IDE tools) =
  legitimate wanted features. QA discipline: falsifiers do NOT hunt untrusted-repo exec vulns on
  GDD paths (trusted by definition); they DO hunt them on ingest/static-analysis/PDF surfaces.
  pdfium hostile-PDF class: pure-Rust pre-parse gate + subprocess+OS-sandbox worker (roadmap RM22;
  SPEC §12.24).
- **Comms/metrics rigor**: all outward docs/claims = paper posture — only what we've DONE,
  reproducible methodology (record method + data for every published metric), acknowledged gaps, no
  grand claims; GDD harness-drift caveat stated where relevant.
- **Vulnerability = cross-surface JOIN** of SARIF findings (OSV-Scanner/govulncheck/zizmor/
  hadolint/Trivy), not re-detection.
- Open quality questions tracked in `docs/DEFERRED.md` — deferred ≠ forgotten.

## 2. Stack + check commands

Rust stable latest edition · tokio · cargo workspace (crate-per-bounded-domain, root glob
members) · embedded libsql (FTS5 + native ANN) · `hylla-io/bage` tree-sitter parsing, **pinned
to a RELEASE TAG, never `@main`** — `cargo xtask owned-pins` fails the pre-push gate when that pin
lags its newest upstream release, so the tag itself is machine-checked and is not restated here ·
pdfium-render + bundled pdfium · rmcp stdio MCP · clap CLI (`--json`) · **FE = Tauri v2 +
React 19 + TS (terax v0.8.5 hard-fork in `app/`, Apache-2.0 attribution kept; xterm.js,
CodeMirror 6, Tailwind v4, shadcn, Zustand)** · Playwright e2e · rquickjs workflow hooks ·
ONE `hylla-config` crate = sole reader of env/config (fail-loud, provenance-tracked cascade).

```bash
cargo xtask ci      # merge gate, in the order xtask/src/main.rs:74-102 runs them:
                    #   env-guard · test-doubles-guard · doc-counts · doc-foundation · fmt --check ·
                    #   clippy -D warnings ·
                    #   test + coverage (70% floor) · doctests · size regression tripwire
                    #   Coverage floor is NOT hard — degrades to a REPORTED SKIP when
                    #   cargo-llvm-cov is absent, xtask/src/main.rs:157-164. Nightly
                    #   .github/workflows/coverage.yml IS blocking where it runs.
cargo check --locked -q          # quick sanity
cargo nextest run -p <crate>     # focused tests
```

**Dependency policy:** latest STABLE of every dep **that is >72h old** = default (younger =
supply-chain/fresh-regression window → take previous stable, note pending bump).

**THE 72h RULE BINDS EVERY PINNED THING, NOT JUST CARGO DEPS (dev-ruled 2026-09-10).** It governs
**GitHub Actions versions, the Rust toolchain, Node, pnpm, and the FE dependency tree** exactly as it
governs `Cargo.toml`. The bar is the same in both directions: **never OLDER than we have a reason for,
and never YOUNGER than 72 hours** — the only exception being an explicit security patch we need, which
is taken immediately and recorded with its advisory. A forced runtime upgrade — hosted CI running
Node-20 actions on Node 24 — is the platform telling us a pin has rotted, and a deprecation warning
that nobody owns becomes a broken build on somebody else's schedule.
**A GREEN CI DOES NOT MEAN CURRENT.** Annotations are not failures, so staleness accumulates silently
behind a passing run — read the annotations, not just the conclusion. The developer's own machine is
in scope too: a toolchain that drifts from CI produces failures that reproduce nowhere.
*Falsifiable: a pinned action, toolchain or FE dependency more than one stable release behind with no
`WHY` recording the reason; a bump taken inside the 72h window that is not a named security patch.*
**WE OWN `lagom` AND `bage`, SO A DEFECT IN EITHER IS FIXED AT THE PACKAGE, NEVER WORKED AROUND IN
HYLLA (DL-307).** No papering over, no local shim, no Hylla-side guard compensating for a bug
upstream — the fix lands in the package, gets its own tests and its own green CI there, is released,
and Hylla then bumps to it. **These are packages we are OPEN SOURCING**, so a workaround here is a
defect we ship to every other consumer while hiding it from ourselves. **The 72h freshness rule does
NOT apply to `lagom` or `bage`** — we control those releases and can verify them directly; it binds
every THIRD-PARTY dependency as written above. A Hylla-side workaround for an owned-package defect
is a §2 violation of the same weight as a licence violation.

**WE DO NOT OWN `terax`, SO THE RULE INVERTS: READ UPSTREAM FIRST, AND CONTRIBUTE BACK WHERE THE
WORK OVERLAPS (dev-ruled 2026-09-17).** `app/` is a hard fork of terax v0.8.5 and upstream keeps
moving. **Before building a fix or a nicety in the forked tree, CHECK UPSTREAM FOR IT** — measured
the first hour of dogfooding: no thin font weight, no size 11, a copy shortcut that plays the system
error sound. Shell polish of exactly that kind is what an actively maintained terminal fixes, and
re-solving it here spends our time and diverges the fork further. **Read their tree FREQUENTLY, not
once**, and adopt SELECTIVELY per change — a blanket merge reverts our own overrides (branding,
data-dir resolution, the Hylla graph and kanban surfaces, capability wiring), which is why
`docs/DEFERRED.md` RM41 exists. **WHERE A FIX IS THEIRS AS MUCH AS OURS, WE SEND IT UPSTREAM.** They
open-sourced work good enough to build on; contributing back is the standing expectation, not a
favour, and it keeps the delta we carry small. Credit and thanks live where DL-344 puts them.
*Falsifiable: a forked-tree fix landed without checking upstream for it; a fix of general value kept
private; a blanket upstream merge that reverts a Hylla override.*

**PREFER RUST, AND TWO LICENCE LIMITS ARE HARD (DL-252's sibling, DL-254):** no licence violation,
and **NO STRONG-COPYLEFT DEPENDENCY IN THE SHIPPED BINARY** — GPL-2.0/3.0 and AGPL crates are
rejected on that ground alone, and this has already rejected four real candidates.
**MPL-2.0 IS PERMITTED, AND THE DISTINCTION IS THE WHOLE POINT (DL-308).** Strong copyleft would
dictate HYLLA'S OWN LICENCE; MPL-2.0 is FILE-level and obliges publishing changes to THAT library's
own files only, so it cannot reach our code and cannot stop Hylla being Apache-2.0. **A reader who
treats "no copyleft" as covering MPL and removes a working dependency has misread this line.**
**Hylla is Apache-2.0 END TO END and MINIMISING MPL IS A STANDING PREFERENCE, never a blocker:**
prefer a permissive equivalent when one exists and the swap is cheap, and say so in the pin's `WHY`.
No MPL dependency is a defect, nothing is removed on licence grounds alone, and no wave is ever held
for one. The Rust preference breaks ties and
obliges a written justification for a non-Rust dep; it is NOT a ban, and it does not touch the
shipped non-Rust set (`libsql-ffi`, bundled `pdfium`, the tree-sitter C grammars), which stays
correct. Where an off-the-shelf crate fails HARDCODES-NOTHING — a compiled constant a user cannot
override by declaration — that is a rejection reason of the same weight as licence. If latest is
buggy, incompatible w/ required functionality, or less safe: prefer root-cause repair or a
narrowly verified patch; evidence-backed temporary downgrade allowed ONLY by explicit
developer/orchestrator ruling. NEVER downgrade silently. Record exact pin, observed
failure/security evidence, rejected alternatives, advisory/yank status, and a dated or
event-based re-evaluation trigger as a dated entry in `docs/MVP_DECISIONS_LOG.md` (DL-305), beside a
`WHY` comment at the pin in the manifest so it cannot drift from the version it explains.
`[patch]`/git-rev = verified
vulnerability fixes/forks only. Audit before each wave. Orch may `cargo add`/`update`; agents
NEVER (surface to orch). **THAT LAST CLAUSE IS ABOUT ACQUIRING AN EXTERNAL DEP AND DOES NOT REACH A
WORKSPACE-INTERNAL `path` DEPENDENCY between crates already in this workspace, which a builder MAY
add inside a droplet whose `paths` names the manifest (DL-259)** — no version, no registry, no
licence question, no ledger row, so none of the policy above has anything to grip on. A manifest edit
is still a build-ORDERING event and still needs its `blocked_by`. **NEVER assume a "latest" version** — verify the concrete artifact
(release date, yanked flag, RUSTSEC advisory-db) + record verification + date; registry
resolution alone ≠ verification.

### 2.1 Pre-push gate recipe

Run only when all builders/reviewers are idle and no other Cargo process is active. Bounded units
accumulate into ONE coherent code wave; run this once on the final combined tree, then push and pin
CI to that exact SHA. **Documentation-only changes ride with the next code wave.**

**`GATE_TARGET` must be exported ONCE and carried by EVERY Cargo-invoking step, including `xtask`** —
`xtask/src/size.rs:91-98` falls back to `<workspace>/target` when `CARGO_TARGET_DIR` is unset, so an
unexported step silently measures the HK8-saturated default. Prefix `PATH` so rustc/llvm-cov/
llvm-profdata come from ONE matched rustup toolchain (§11). **`GATE_TARGET` is ONE STANDING PATH,
REUSED — never `mktemp -d` (DL-167, §11).** Reclaim the coverage dir explicitly with
`cargo llvm-cov clean --workspace`; cargo-llvm-cov cleans only pre-run and never reclaims after itself.

**⚠ THE GATE MUST FAIL LOUD. `GATE_RESULT: PASS` with exit 0 is the ONLY pass.** Never end a step
`|| echo`, and never pipe the gate to `tail` — both swallow the failure and report a false green.

**`cargo xtask --help` DOES NOT WORK** — `xtask/src/main.rs:38` is a hand-rolled
`std::env::args().nth(1)` match with no clap. Valid tasks: `ci`, `fmt`, `lint`, `test`, `coverage`, `doctests`, `doc-counts`,
`doc-foundation` (HYLLA/SPEC/plan carry DL-348's clauses and its credit, and none of the wording it
superseded; `xtask/src/doc_foundation.rs`), `size`, `env-guard`, `test-doubles-guard` (no production dependency edge may enable the
`test-doubles` feature; `xtask/src/test_doubles_guard.rs`), `reclaim`.

```bash
set -o pipefail
export PATH="/Users/evanschultz/.cargo/bin:$PATH"
# The declared, initialised scratch root (DL-350 item 1); refuses loudly when undeclared.
GATE_ROOT="$(python3 -B .claude/skills/cascade/reap.py root)" || exit 1
export GATE_TARGET="$GATE_ROOT/hylla-gate"   # STANDING + REUSED. Never mktemp -d — DL-167.
# CARGO_INCREMENTAL=0: a gate dir runs full-workspace suites where almost nothing is reused, so
# incremental is pure cache cost here. Worth ~22 GB; see §11.
export CARGO_INCREMENTAL=0
# TEST_DEBUG only. CARGO_PROFILE_DEV_DEBUG is a NO-OP here — the manifest's
# [profile.dev.package."*"] override outranks the env var (§11). COST: a failing gate gives a
# symbol-only backtrace; re-run without this var, or in the workspace target/, to debug.
export CARGO_PROFILE_TEST_DEBUG=0
mkdir -p "$GATE_TARGET"; echo "GATE_TARGET=$GATE_TARGET CARGO_INCREMENTAL=$CARGO_INCREMENTAL CARGO_PROFILE_TEST_DEBUG=$CARGO_PROFILE_TEST_DEBUG"
GATE_FAILURES=""
step() { echo "=== $1 ==="; shift; "$@" || GATE_FAILURES="$GATE_FAILURES\n  FAILED: $*"; }

# FIRST, because it is seconds and it decides whether the rest is worth spending. NETWORK-BOUND
# (`git ls-remote`), which is why it is a PRE-PUSH step and NOT in `cargo xtask ci` — offline there
# would turn an infrastructure condition into a merge block. It FAILS CLOSED: an unreachable remote,
# an unparseable tag, a `rev`/branch pin, or an empty owned set are all UNKNOWN, and unknown is not
# a pass.
step owned-pins env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask owned-pins
step env-guard env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask env-guard
step test-doubles-guard env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask test-doubles-guard
step fmt       cargo fmt --all -- --check
step clippy    env CARGO_TARGET_DIR="$GATE_TARGET" cargo clippy --all-targets --all-features --workspace -- -D warnings
step discovery env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run --workspace --all-features --no-run

for N in 1 2 3 4 5 6; do
  step "partition $N/6" env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run \
    --workspace --all-features --partition "count:$N/6" --test-threads=8 --no-fail-fast
done

# NEXTEST DOES NOT RUN DOCTESTS, so a `compile_fail` seal proving an API cannot be
# misused from outside the crate never executes in the partitions above. Doctests
# compile as EXTERNAL crates, which is exactly why they are the right instrument
# for a seam lock and exactly why they are invisible here without this step.
step doctests env CARGO_TARGET_DIR="$GATE_TARGET" cargo test --doc --workspace
step coverage env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask coverage
step size     env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask size
# The partitions above skip crates/hylla-foundation (nextest default-filter): it is red BY DESIGN
# until the founding behaviours exist (DL-348 item 10). This step is its gate — a listed test that
# passes, or an unlisted one that fails, is red. Needs the declared language servers on PATH.
step foundation env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask foundation

# THE TWO BLIND SURFACES — inside the run, so a failure reaches the verdict.
# Set GATE_BLIND_SURFACES=0 to skip, and NAME the skip; they are slow and a
# Rust-only change does not need them.
if [ "${GATE_BLIND_SURFACES:-1}" = 1 ]; then
  # `check` COMPILES test targets and never RUNS them: a green check over a red
  # suite is measured, so the run is what counts here.
  step tauri-check env CARGO_TARGET_DIR="$GATE_ROOT/hylla-gate-tauri" cargo check \
    --manifest-path app/src-tauri/Cargo.toml --all-targets
  step tauri-test  env CARGO_TARGET_DIR="$GATE_ROOT/hylla-gate-tauri" cargo nextest run \
    --manifest-path app/src-tauri/Cargo.toml --no-fail-fast
  # The src project has no runtime consumer, so it is checked here by name (DL-335);
  # `test:e2e` below checks only the e2e project.
  step fe-types env -C app node_modules/.bin/tsc --noEmit -p tsconfig.json
  step e2e   env -C app pnpm test:e2e
else
  echo "SKIPPED TIER: tauri + e2e (GATE_BLIND_SURFACES=0)"
fi

if [ -n "$GATE_FAILURES" ]; then
  printf 'GATE_RESULT: FAIL%b\n' "$GATE_FAILURES"; false
else
  echo "GATE_RESULT: PASS"
fi
```

**A PER-CRATE COMMAND IS BLIND TO THE DEVSERVER BIN, AND THAT HAS BROKEN THE BUILD TWICE.**
`crates/hylla-fe-api/Cargo.toml:47-49` gates it `required-features = ["devserver"]`, so
`cargo check -p hylla-fe-api --all-targets` compiles CLEAN without it and
`cargo nextest run -p hylla-fe-api` runs 45 tests while skipping all 18 of its own. Only
`--all-features` builds it: 63 tests. It also holds the workspace's ONLY exhaustive `match` over
`SettingsError` (`devserver.rs:623`) — every other reference is rustdoc or a single-arm test. So a
droplet adding a `SettingsError` variant validates `-p hylla-settings`, sees green, and lands E0004
on whoever next runs `--all-features`. **Any droplet adding an enum variant to a crate the devserver
consumes MUST run `cargo check --workspace --all-targets --all-features` before reporting green.**

**THE WORKSPACE GATE IS BLIND TO TWO FURTHER SURFACES, AND BOTH HAVE SHIPPED BREAKS BEHIND A GREEN RUN.**
`app/src-tauri` is EXCLUDED from the workspace (`Cargo.toml:5`), and Playwright is not a Cargo
target at all. A `LiveFeApi::new` arity change breaks the first; a devserver that refuses to start
without a declaration breaks the second — and `--workspace --all-features` reports neither.
**Any change to a `pub` fe-api signature, or to devserver startup, MUST run both `GATE_BLIND_SURFACES`
steps before it is called green.**

**`step e2e` SUPPLIES ITS OWN BACKEND — NOT ITS OWN CORPUS.** `test:e2e` is `playwright test`, and
`playwright.config.ts`'s `webServer` starts THREE processes — an embeddings fixture, the Rust
devserver on `:4952`, and Vite on `:1420` — so the tier RUNS with no operator setup
(`app/playwright.config.ts`, `webServer`). **What it seeds is the committed standalone crate
`fixtures/e2e-seed` as `hylla-fixture/e2e-seed@main` (`--seed-fixture`, no `--db`), plus the concept
groups `fixtures/e2e-seed-concepts.json` declares (`--seed-concepts`) — NOT the dogfood `hylla@main`
corpus.** Standalone is the requirement: ingest is language-server-first and the server reads a COPY
of the ingest root alone, so a workspace member would seed a copy whose manifest inherits keys no
workspace supplies (`seed_fixture_repo`, `crates/hylla-fe-api/src/bin/devserver.rs`).
`search.spec.ts` and `graph-scale.spec.ts` measure against `hylla@main` and therefore
SKIP, naming the absent scope and what is served (`skipUnlessDogfoodCorpus`,
`app/tests/e2e/corpus-scope.ts`), unless the devserver is run with `--db` on the DL-104 fixture
(`docs/fixtures/FE3B_E4C0_FIXTURE.json`) and reused. **Those two specs guard nothing in a default
run; a green `step e2e` is not evidence for FE2 search or FE3b scale.** An unreachable or erroring
backend THROWS there rather than skipping — a dead backend must never launder into a pass.
**THE SEED IS ONE ARTIFACT, AND THE CORPUS IS SHARED AND MUTABLE — a spec that needs a second
artifact MUST PROVISION ITS OWN.** `devserver.rs` mints exactly `hylla-fixture/e2e-seed@main`;
every further artifact is a SIDE EFFECT of a spec POSTing `/ingest`. Five do:
`graph-data.spec.ts`, `graph.spec.ts`, `artifacts.spec.ts`, `trust.spec.ts`, `trust-gate.spec.ts` —
the last two through the product's own ingest launcher. Under `fullyParallel` an assertion about ANOTHER spec's artifact
is decided by scheduling, which is intermittent and viewport-independent, and it failed a gate that
otherwise passed every step. **Three rules follow, all measured.** A spec needing a second artifact
POSTs its own with a LITERAL id, so "no other spec reads it" is searchable. It PINS its starting
scope with `?artifact_id=&branch=`, because `useGraphData` otherwise picks the LARGEST artifact by
`node_count` and the default moves as the corpus grows. And it ingests a target measurably SMALLER
than the fixture, so it cannot capture that default — **and the version must be genuinely unique:
`Date.now() % 100_000` REPEATS EVERY 100 SECONDS and a re-mapped snapshot fails
`select_release_candidate` → `mapping_conflict` (`crates/hylla-fe-api/src/api.rs`).** The devserver seeds through the real ingest path BEFORE it
binds, so the fixture must already answer and Vite must not be waited on first, or a devserver build
stall reads as a Vite timeout. §9's "never a binding-less standalone Vite" is the hazard this
ordering exists to prevent.
**The HOW lives in `app/tests/e2e/README.md`** — the declaration leaves, the `--seed-fixture` line,
and why startup REFUSES without `models.embed_content`. Hylla ships no default embedding route (first
rule), so the devserver cannot start undeclared and no compiled fallback may be added to make it.

**⚠ HOSTED CI AND THIS GATE OVERLAP BUT NEITHER CONTAINS THE OTHER, SO A GREEN CI CONFIRMS ONLY WHAT IT RUNS.** Re-derived
from `.github/workflows/{ci,coverage}.yml` and `xtask/src/ci_job.rs`. **Every hosted job keeps only
runner setup plus ONE call to `cargo xtask ci-job <job>`**; the checks live in that entry point, and
`ci-job lint` fails on drift between the YAML and the entry points (`xtask/src/workflow_drift.rs`).
`ci.yml` runs `changes` (the PR path-filter selector, `ci-job select`; filters live in `ci_job.rs`
only), `lint`, `test`, `frontend-static` (Linux) and `tauri-suites` (macOS). `coverage.yml` runs
`coverage` nightly and on dispatch, blocking where it runs.
- `lint`: workflow drift, case collisions, env-guard, test-doubles-guard, `cargo fmt --all -- --check`,
  `cargo clippy --all-targets --all-features --workspace -- -D warnings`, and the cascade
  `reap_test.py` + `worktrees_test.py`.
- `test`: `cargo nextest run --locked --all-features --workspace --no-run`, the same run excluding
  `hylla-foundation` with `--no-fail-fast`, then the foundation known-red ratchet; the language servers
  come from `.github/actions/language-servers`.
- `tauri-suites`: nextest build then run for `mobile/src-tauri` and `app/src-tauri`. A PR skips it only
  when EVERY changed path is on `TAURI_UNAFFECTED`; a push to `main` always runs it.
- `frontend-static`: `tsc --noEmit -p tsconfig.json`, `tsc --noEmit -p tsconfig.e2e.json` and
  `biome lint ./src ./tests`, all from `app/node_modules/.bin` — **never through a `pnpm` script,
  because the script indirection has masked an exit status and this job's whole value is that a
  non-zero status reaches the workflow conclusion.** The `src` project is there because nothing else
  reaches it: `test:e2e` checks only the e2e project, so a `src` module no spec imports is
  type-checked by no other step (DL-335).
- `coverage`: instrumented nextest run, lcov report, `--fail-under-lines 70`.
**The same entry points run locally:** `cargo xtask ci-job <job>` · `all` (every per-push job) ·
`changed [--base <rev>]` (only the jobs whose path filters match) · `list`. The verdict is the
`CI_JOB_RESULT` token; missing prerequisites refuse before anything runs, and a macOS job on another
host is a NAMED SKIP. The tracked `.githooks/pre-push` runs `ci-job pre-push` — the selected jobs on a
clean checkout of the pushed commit, plus the Linux jobs in `act` for Linux-only changes — once
`cargo xtask install-hooks` enables it per clone; `git push --no-verify` skips it, hosted CI does not.
The former `cascade-records` tier is GONE: `docs/cascades/` is no longer version controlled, so a
checkout has zero record directories and the job failed on its own zero-directories guard — a tier
that could only prove nothing. Record checking runs LOCALLY, where the records live, via
`check_nodes.py` and the commit-time hook. That tooling is TEMPORARY BY INTENT and goes away when
Hylla's own workflows and kanban carry the work; do not reinstate a CI tier for it.
**IT STILL DOES NOT RUN doctests, `doc-counts`, `doc-foundation`, `owned-pins`, `xtask size`, or
`pnpm test:e2e`, and coverage runs only nightly.** A `compile_fail` seam lock, a size regression and
every RUNTIME FE contract remain invisible to it. **Never treat a green CI as evidence for anything
outside that list — the local `GATE_RESULT: PASS` is the only thing that covers them.**
**AND THE LINT TIER IS WEAKER THAN ITS NAME IN TWO SEPARATE WAYS, BOTH MEASURED.**
**(1) `biome` EXITS 0 ON WARNINGS.** `app/tests/e2e/kanban.spec.ts` already emits a warn-level
`style/noNonNullAssertion` at HEAD, so the job is green today and catches **error-level rules ONLY**.
`--error-on-warnings` is deliberately NOT set: it would go red immediately and diverge from
`app/package.json`'s `lint` script, which the CI step matches byte for byte. **A rule the ban depends
on is therefore promoted to `error` BY NAME** — `suspicious/noExplicitAny` and `suspicious/noTsIgnore`
both are (DL-335); a rule left at `warn` enforces nothing.
**(2) `vcs.useIgnoreFile` STILL SUBTRACTS GITIGNORED FILES FROM "`./src ./tests`".** `app/biome.json`'s
`files.includes` carries NO directory exclusion — `src/components/ui/**` and
`src/components/ai-elements/**` are linted like everything else, because an error-level rule aimed
away from the only file that violates it checks ZERO files and reports green (DL-335). Vendored
shadcn and ai-elements files are therefore in scope; a violation in one is fixed by a typed wrapper
in `modules/` or a reasoned `@ts-expect-error`, never by a hand-edit a regeneration discards.
**⚠ `biome` OVER `tests/` WAS NEVER PART OF THIS GATE, so do not describe CI as duplicating it.** The
§2.1 recipe's FE steps are `fe-types` (`tsc --noEmit -p tsconfig.json` over the application source)
and `step e2e env -C app pnpm test:e2e`, and `test:e2e` is
`tsc --noEmit -p tsconfig.e2e.json && playwright test` — **no biome anywhere.** So the lint half was
enforced by NEITHER root CI nor this gate until `frontend-static` landed; only the tsc half was ever
covered here. **Do not read a green `frontend-static` as "the frontend lints clean".**

**NEVER READ THE GATE'S STATUS THROUGH A PIPELINE OR A TRAILING `echo`. Redirect to a log and read
the `GATE_RESULT` token out of it** — the token is the verdict. **A wrapper ending
`; echo "gate exit=$?"` reports exit 0 over a FAILING gate**, because the shell's status is the
echo's. Push is standing-authorized behind a passing gate, so that reads as permission to push
over red. Put NOTHING after the script in the command list. Note `set -o pipefail` above protects
a pipeline INSIDE this script; it does NOT protect `bash gate.sh | tail`, because the pipefail
setting belongs to the shell that owns the pipeline, and there the outer shell owns it.

**A reported SKIP is not a false pass — but it is not a pass either; name every skipped tier.** Then:
affected non-Rust gates; orchestrator commits and runs `graphify update .` after every commit;
refreshes `docs/HANDOFF.md`; then pushes (explicit consent) and pins CI to the exact SHA. The
ORCHESTRATOR may `git add -N` untracked files before diff review — **subagents never stage** (§6).

Sandbox note: loopback-bind tests fail under sandbox solely because local port binding is denied —
rerun that partition outside the sandbox for the authoritative result.

## 3. Quality bar — production-grade or it does not ship

Every change judged against ALL of these, not just "it works":

**Product-priority + optimization rule (DL-111; shared single source):** make intended
functionality work end to end; make it correct, data-safe, secure; make it usable, visually
sound, professionally finished; preserve useful bounded parallelism; THEN optimize exact
latency, frame rate, artifact size. Performance stays first-class: this rule does NOT excuse
avoidable slowness, waste, unbounded work, or serial designs. Numeric binary/bundle-size,
startup/load, camera/paint, FPS values = measured goals + regression telemetry, **not**
immutable MVP needs, fixed-value merge/capability vetoes, or automatic `FINDING+STOP` triggers.
Existing tripwire commands MAY hold a checkpoint red until the miss is reviewed and either
corrected or explicitly rebaselined; they do NOT make the old number permanent. Honest measured
rebaseline is valid when justified by required functionality, correctness, security, UX, or
useful parallelism. Marginal Cosmos load/render misses acceptable at MVP under that process.
NEVER delete capability, weaken correctness/security, degrade UX, or serialize useful work
merely to hit an optimization number. Only a NEW, specific developer ruling may make a numeric
threshold an immutable blocker, and that ruling MUST name the correctness, safety, or
reliability reason. Other files may record targets + evidence but may NOT override this
paragraph.

- **Correctness**: invariant-locking tests for core subsystems (storage apply/versioning, GDD
  anchors, MCP contract, enrichment gates, concept registry). Acceptance + semantic claims
  require real libsql, real bage, real-data fixtures, and real configured models where model
  behavior is the subject. Supporting tests may use faithful port doubles locked by the shared
  contract suite, deterministic fault injection, protocol fixture servers, observation-only
  recorders; NONE may be sole evidence for real-adapter/model semantics. Env-gated tiers report
  SKIP, never false PASS.
- **G12 fresh-dogfood acceptance**: mandatory G12 milestone allocates a NEW dedicated
  `HYLLA_DATA_DIR`, starts w/ empty current-schema corpus/settings/audit DBs, empty blob store,
  empty explicitly-configured GDD WAL dir — never migrated, copied, or reused prior
  dogfood/FE3b state. Manifest resolved root, corpus, settings, blobs, audit, GDD WAL,
  provenance; force MCP ingest `blob_root` to that exact blob dir; seed only manifest-declared
  settings. Deleting the separately named legacy dogfood DB = distinct preflight: quiesce every
  process/connection touching Hylla state; require exact canonical/`lstat` identity,
  regular-file type, device/inode, link count, byte size, SHA-256 all matching a reviewed
  deletion manifest before removing that file + separately verified sidecars. NEVER infer a
  deletion target from a generic corpus override; NEVER delete the versioned FE3b fixture.
  Current exact authority = `docs/fixtures/G12_LEGACY_DOGFOOD_DELETE.json`. Rebuild from raw
  sources using (a) reproducible disposable real Git fixture whose recipe predetermines file
  bytes/modes, parent topology, object format, identities, timestamps/timezones, refs, generator
  version/seed, ordered clean checkouts/ingests, asserted hashes; (b) raw versioned
  papers/books/ebooks w/ source hashes, DOI/edition labels, document-kind/format routing,
  expected ingest facts. PR1a/b/c must FIRST prove every required
  code/document/paper/book/ebook/concept prompt is current, sense-safe where applicable, and
  consumed by a production call path — registry presence alone ≠ acceptance. Persist settings
  seeds, effective prompt source/body hash/version, model/provider IDs, output provenance in the
  G12 evidence manifest. NCA-2/3/4 must FIRST make every native Hylla MCP call/result lifecycle
  durable at the server boundary; WF5C then locks the generated profile/inventory + composes
  denial + canary + durable-row evidence. Applies to direct GDD AND every other Hylla
  workflow/agent path. Pinned inventory proves shell/exec/raw-Git surfaces absent; deterministic
  canary proves read-only sandbox enforcement; acceptance requires ZERO forbidden successful
  mutations + the complete successful GDD-MCP call stream.
- **Performance + parallelism**: bounded concurrency (limiter/JoinSet), cursor-drained reads, no
  unbounded fire-and-forget; pursue responsive behavior + preserve useful parallelism, applying
  the DL-111 product-priority rule to exact numeric targets.
- **Hardening**: reduced attack surface; capability-scoped sandbox for hooks; fenced untrusted
  content; typed input validation at every parse boundary (SARIF/PDF/MCP/config); no secrets in
  config (env overrides); see `SECURITY.md`. Known host-crash bands = safety constraints, not
  optimization targets: QJS1 must fail-loud reject quickjs-ng's proven `memory_bytes` crash band
  until an audited upstream fix removes it.
- **Size**: small-ish fast binary as a CONSEQUENCE of good YAGNI code — never a gate blocking
  needed capability (dev-ruled 2026-07-13, clarified by DL-110/DL-111). Q3 + client checks =
  measurement tripwires that may hold a checkpoint red pending explicit review/rebaseline, not
  immutable MVP or fixed-value merge vetoes. Current measured goals: full CLI ≤45 MiB (dev-ruled
  2026-09-09, DL-314), slim sidecar ≤22 MiB (re-baseline at Q4); JS bundle keeps
  measured size-limit goals — bumping/rebaselining them for justified graph capability is
  AUTHORIZED. Honest floor ~20 MiB (libsql-ffi + rustls + tree-sitter — deliberate); no vanity
  chasing.
- **SEEK THE SIMPLEST SOLUTION, AND TEST THE EDGE INSTEAD OF DESIGNING AROUND IT (dev-ruled
  2026-09-10).** Before proposing a mechanism, ask: **would the simple thing work, and is the real
  answer a TEST rather than a design?** Most "we must make this unreachable" instincts are a missing
  test wearing a costume. Example: a test hatch that builds an embedder with NO timeout needs a SHORT
  timeout plus a test that watches it fire and escalate — not a documented gap, a seam redesign, or
  a narrowed feature.
  **WHAT "TEST THE EDGE" MEANS HERE, because it is the operative half:** test the NORMAL path, the
  EDGE, and the PRACTICAL edge cases — for a bounded embedder that means watching the backoff run,
  watching a timeout actually TRIGGER, and watching that failure ESCALATE TO THE TOP and fail loud.
  **A guarantee nobody has watched fail is not a proven guarantee**, however good the type signature
  is; a type stops the bad state being CONSTRUCTED, and only an executed test shows what happens when
  the world produces it anyway. *Falsifiable: a timeout or refusal path with no test that observes it
  firing end to end; a design proposed where a test would have settled the question.*
- **Architecture**: smallest concrete design; YAGNI restrains speculation, NOT the spec —
  fully-planned spec'd features get their designed structure completely; traits-as-ports ONLY at
  real seams (≥2 impls existing or SPEC-planned: storage, LLM, parser); fail-loud ALWAYS (no
  silent precedence/shadowing/default-coercion); always lean clean + consistent end-states.

## 4. Comms protocol (HARD RULE — all agents, both directions)

Extremely concise; sacrifice grammar for concision. Hyper-technical, maximum information
density: `file:line`, symbols, exact commands, verdict tokens. Applies to every spawn prompt AND
every report/verdict/closing comment. No filler, no restating, no hedging.

## 5. Coordination model — common invariants

- **MODEL POLICY (DL-140, dev-ruled 2026-08-04). This is the ONLY model policy; it lives here,
  not in a runtime file.** `.claude/skills/cascade/routing.py` is its dispatch form and
  `routing_test.py` fails when the primaries, every family's normal and big planner ids, the planning
  fallback's pinned id, the builder fallback's model name and effort, or the big planner's effort cell
  drift from the rows below (other cells are not locked by it); per-call overrides (`CASCADE_ROUTE`, `--route`,
  `CASCADE_CODEX_EXHAUSTED=1`) change a dispatch, never this policy (DL-329).

```toon
roles[10]{role,model,notes}:
  planning,"claude-opus-5 — MEDIUM, HIGH for a big-plan candidate (cascade root, or objective past the measured 70th percentile) or a RISKY record, XHIGH for both. BIG plans — every cascade root plus the candidates the orchestrator names, within a declared share of planner launches (CASCADE_FABLE_SHARE, default 20%) — run claude-fable-5-1 MEDIUM, HIGH on RISKY, headless in a RunDir ONLY. With CASCADE_PLANNER_FAMILY=openai: gpt-5.6-sol tiered the same, gpt-6-astra only for a big AND risky plan (DL-333)","FABLE IS EXPENSIVE AND RARE (DL-333) and is never reached through the built-in Agent tool; its brief states the code is our own project, and a refusal-classifier flag ends the turn as a refusal rather than silently re-running on an older Opus. Every plan gets a decomposition AND both plan-QA lenses — falsification Sol (MEDIUM routine, HIGH on RISKY), proof Opus — before any builder is dispatched; family is fixed by ROLE, never by the planner's family (DL-332). Plan-proof QA byte-verifies every cited path/symbol/line — a dispatch shipped two fabricated paths on 2026-07-29"
  planning-FALLBACK,"claude-opus-5 at the planner's tier effort on a supervisor retry, at the Fable run's effort when the CLI itself falls back — pinned id, never an alias; a run that lands on ANY undeclared model, Opus 4.8 included, STOPS the supervisor for the developer (DL-331)","A plan from the fallback is MARKED on its record (PLANNER-FALLBACK) and its plan-QA lenses run at XHIGH with a line-by-line re-derivation brief (DL-330). Fable is launched with `--fallback-model claude-opus-5`, so the CLI's own fallback is also marked this way (DL-331). A supervised fallback passes `claude-opus-5` by id; a manual Agent-tool dispatch has no persona file to read a model alias from — `.claude/agents/` was DELETED with the cascade personas — so its model is confirmed Opus 5 before its plan is accepted. Taken when a big or openai-family planner run fails or is refused (one retry), when codex exec is unavailable for the openai family (exit 143 / CODEX_EXHAUSTED), or when the CLI itself falls Fable back. Opus planning is NOT a violation — it is the documented second choice"
  qa-falsification,"OpenAI via codex exec — sol HIGH on RISKY, MEDIUM routine — BOTH PHASES, plan-QA and build-QA alike","**FALSIFICATION IS OPENAI AND PROOF IS ANTHROPIC. THAT IS THE WHOLE RULE (dev-ruled 2026-09-12), AND IT DOES NOT CHANGE WITH PHASE OR WITH WHO BUILT THE DROPLET.** The FAMILY IS FIXED BY ROLE, never by avoiding a collision with the author. **THERE IS NO CROSS-FAMILY REQUIREMENT BETWEEN THE BUILDER AND ITS FALSIFIER, AND THERE NEVER WAS ONE THE DEVELOPER WANTED.** Sol falsifying a droplet Sol built is CORRECT and is the default. What DL-140 actually measured stays true as a CAUTION and not a routing rule: a same-family lens can share the author's blind spot, so the verdict's first line still names the lens family AND the author's, making the pairing visible to a reader who wants to weigh it. A USER may declare family separation for their own workflow — that is a declaration Hylla enforces, exactly like any other, and it is what the fusion discussion was an example of. It is not OUR policy"
  qa-falsification-FALLBACK,"opus","ONLY when codex exec is unavailable (exit 143 / CODEX_EXHAUSTED). `supervise.py` launches it headless in a RunDir; a manual dispatch uses the built-in Agent tool. A headless `claude -p` run is ALSO subscription-billed, because the `/login` OAuth credential is what it uses, and Anthropic documents NO plan restriction on `-p` — `claude setup-token` exists precisely to give scripted runs a subscription-backed credential. THE HAZARD IS NEVER `-p` ITSELF; IT IS A CREDENTIAL OUTRANKING THE LOGIN, AND UNDER `-p` IT DOES SO WITH NO PROMPT. The documented precedence puts `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY`, `apiKeyHelper` and the Bedrock/Vertex/Foundry switches ABOVE the `/login` credential, which ranks LAST, and the docs state that in non-interactive mode the key is always used when present — no approval gate, silently on API billing. So spawn every `-p` through `env -u ANTHROPIC_API_KEY -u ANTHROPIC_AUTH_TOKEN`. AND NEVER PASS `--bare`: bare mode never reads OAuth credentials or the system keychain and REQUIRES an API key, so adding it to speed a dispatch up silently moves that dispatch onto API billing or breaks it — §12's carve-out permitting `-p` WITHOUT `--bare` is therefore load-bearing for BILLING, not only for config loading. `total_cost_usd` appears under BOTH billing modes and is a client-side LIST-PRICE estimate that can differ from the actual bill, so it is NOT an oracle for which credential was used; the oracle is `/status`, which is interactive-only and unavailable under `-p`. Opus falsification is ONLY this fallback (DL-332), reached through `routing.py`, and MUST be declared on the verdict's first line, naming lens and author families"
  qa-proof,opus,"proof/verification QA stays Opus"
  builder,"gpt-5.6-sol via codex exec — MEDIUM routine, HIGH on RISKY or complex","DL-318. A CODEX BUILDER WRITES THROUGH `apply_patch` AND NOTHING ELSE: it holds no Edit, and apply_patch fails loud on a context mismatch exactly as Edit does, while `sed -i`/`tee`/heredoc succeed SILENTLY having matched nothing. Render its brief with `--persona builder --codex`. The builder-FALLBACK row below is taken when codex exec is unavailable, declared on line 1 of the report. The SELF-MEASUREMENT and BLOCKED rules in that row bind EVERY builder, whichever model"
  builder-FALLBACK,"opus LOW routine, MEDIUM on RISKY","The DECLARED builder fallback (DL-318). Rules binding every builder: the builder NEVER authors the authoritative size (DL-152 — a builder's self-measurement is not evidence): planner sets it, plan-QA and build-QA re-derive it. DL-241/DL-242 REPEAL the numeric BLOCKED-OVERSIZE stop — counts are reported telemetry, never a veto. A droplet is ONE SEAM WITH ONE ORACLE plus its GUARDS; a guard can only say NO, and a clause carrying its own falsifier is a second oracle, so it splits. 'One coherent concern' remains NOT an exception — a planner may not LABEL its way past decomposition. Past the old DL-143 figures the planner OWES a written reviewability argument and plan-QA attacks THAT, never the number. The builder STILL STOPS and reports BLOCKED (DL-242): acceptance no single observable serves, acceptance an INERT change satisfies, an oracle that is a suite rather than a named assertion, or a droplet that cannot build and lint clean alone. Such a droplet reaching a builder is a PLANNER/plan-QA defect and the flag is the point"
  research,opus,"version checks, docs lookup, multi-source comparisons"
  everything-else,opus,"closeout, synthesis, milestone review, doc QA, audits"
BANNED[1]: "NEVER haiku or luna, including as the CLI's background helper model (pinned away per run, DL-330). Fable is retired for every role EXCEPT big-plan planning (DL-148 as amended by DL-330 and DL-333). No sonnet carve-out (DL-152)"
```

  **The model for each role is the table above; within a role, vary THINKING LEVEL / effort to match
  task weight rather than reaching for a weaker model (DL-148).**

  **BEFORE writing off a model, exhaust FLAGS, SETTINGS, and PROMPT STRUCTURE (dev-ruled
  2026-08-07).** A review phase that concludes "this model can't do the job" without first
  searching the configuration space has proven nothing — and DL-152 is the cautionary case: it
  bundled a process fix (stop letting builders self-measure) with a model swap, and the process fix
  alone may have sufficed. This matters most for FUSION, where writing off a model wrongly discards
  a whole arm of a comparison. Any published claim that a model underperforms MUST show the
  flag/setting/prompt space was searched first, or it is unfalsifiable.

  **WHY TWO LENSES, AND WHY FAMILY IS FIXED BY ROLE (dev-ruled 2026-09-12):** the pair is
  asymmetric BY CONSTRUCTION — proof asks "is the claim supported?", falsification asks "can it be
  false?" — and that asymmetry, not model provenance, is what makes the pair worth running.
  **FALSIFICATION IS OPENAI, PROOF IS ANTHROPIC, IN BOTH PHASES, AND THE AUTHOR'S FAMILY DOES NOT
  RE-ROUTE EITHER.** DL-140's same-family blind spot is REAL and stays a caution a reader can weigh —
  the verdict's first line names both families for exactly that — but it is never a routing rule (DL-332).
  Astra and Sol reach via headless `codex exec`; disable researcher MCP for QA spawns
  (`-c mcp_servers.hylla_researcher.enabled=false`) — HYLLA §7 makes Graphify the agents' tool.
- Before any RISKY dispatch confirm the planner and lenses the role table selects are live: `codex
  exec` authenticates from a fresh `~/.codex/auth.json` (Sol; astra and Sol planners only under `CASCADE_PLANNER_FAMILY=openai`). If it is unavailable, take the
  declared Opus fallback and DECLARE it on line 1. A same-family pair is NOT a violation — family is
  fixed by ROLE (falsification OpenAI, proof Anthropic) — but the fallback still gets declared,
  because a reader weighing a verdict is owed the family that produced it.
- **Orchestrator NEVER writes production Rust/TS.** Plans, routes, dispatches, audits agent
  output against real files/diffs/test output, transitions state, commits. Writes ONLY
  governance/docs, config, task records.
- **Work tracking = the active runtime's native task/plan tools.**
- For §0-START's PENDING WORK chain, batch bounded units into coherent, materially useful product
  waves. Each RISKY unit keeps its own single-oracle bar (DL-241), focused tests, executed probe,
  complete delegate-call audit, independent lenses, bounded commit; Graphify refreshes after
  each code commit. Run ONE full quiet-tree gate, ONE documentation refresh, ONE push, ONE
  exact-SHA hosted CI watch at the end of the coherent code wave. Documentation-only
  reconciliation rides with the next code wave and NEVER triggers a full Rust/hosted-CI cycle by
  itself. Stop earlier ONLY for: design fork docs cannot resolve · hard blocker ·
  destructive/outward action outside the approved flow · QA verdict needing human ruling. WF-4
  G12 = mandatory stop + major handoff; NEVER auto-advance past it. **A fork the orchestrator can
  state a recommendation on is the ORCHESTRATOR'S to rule, marked on the record; it reaches the
  developer only when options exist and no recommendation does (DL-337 item 10). A fork touching the
  SCOPE of a ruled requirement is NEVER the orchestrator's to rule: orchestrator and planners choose
  the ORDER of work, never the scope, and silence is never consent (DL-348 item 11).**
- Adversarial review = parallel pair (proof ∥ falsification) after EVERY dispatch. Self-reported
  "pass" is not authoritative: parent verifies real bytes, diffs, named test/probe output;
  missing required edits/tests = did not happen → re-dispatch. Zero graphify-first calls =
  process violation. Builders return plain text; do NOT give them output schemas (K5).
- **BOTH QA LENSES RUN FALSIFIER MUTATIONS, IN ANY FAMILY, AND NEVER ON THE LIVE TREE (DL-329,
  superseding DL-291's no-mutation clause; `docs/CASCADE_METHODOLOGY.md` §6.3 OWNS the mechanics).**
  Each lens is issued its own isolated copy — a filesystem clone without `.git`, resynced from the
  live tree before each job and deleted when the run ends (DL-331) — and breaks, runs and restores
  there. A lens never edits the live repository. With no copy issued, a mutation is reported OWED, never
  reasoned and called verified.
- **ORCHESTRATOR DOC OUTPUT GETS THE SAME ADVERSARIAL QA AS A BUILDER DIFF (HARD, 2026-08-03).**
  Orchestrator's own writing to `docs/HANDOFF.md` §0-START, `HYLLA.md`, `CLAUDE.md`,
  `docs/MVP_DECISIONS_LOG.md` is NOT self-certifying. Before a handoff or governance edit is
  treated as done, dispatch a read-only QA pass that byte-verifies every factual claim, every
  cited path/symbol/line/SHA, every count, every status word against real bytes + real `git`
  state — and separately hunts CONTRADICTIONS with older blocks still present in the same file.
  Verdicts severity-gated per DL-139. WHY load-bearing: one such pass returned BLOCKING w/ seven
  byte-verified errors in the orchestrator's own text — incl. a flatly false "zero callers" claim
  about a live surface, a stale tree inventory, a paragraph describing an already-deleted file,
  and a deliberate developer action described as unexplained. A resume doc is acted on WITHOUT
  re-derivation, so a false claim in it is more dangerous than a missing one. The handoff is a
  deliverable, not a memo.
- **ORCHESTRATOR FULL TOOL-CALL AUDIT (HARD RULE):** before accepting ANY delegated result, the
  orchestrator audits EVERY chronological tool call + result made by the delegate — built-in
  runtime subagents, CLI/headless agents, Hylla-MCP-spawned agents, direct GDD, every other
  Hylla workflow. Reconcile the actual stream against the dispatch's exact
  available/allowed/denied tools, file scope, requested work, claimed edits/tests/probes, real
  bytes/diffs, error/retry outcomes. Prove the required work happened, each claim has evidence,
  no extra work happened, and no forbidden or unallowlisted tool was even ATTEMPTED. A denied
  attempt outside the allowlist still FAILS the dispatch; a forbidden successful call = immediate
  stop + security finding. Agent summaries + self-reported `Tools Used` sections = claims to
  check, NEVER the audit source. A missing, truncated, unparseable, unobservable, or unmatched
  call/result stream FAILS CLOSED: the verdict supplies no acceptance evidence and the workflow
  stops or is re-dispatched through an auditable profile.
- Audit evidence is runtime-specific; the invariant is not. Headless streams stay durable JSONL
  outside model context, mechanically reduced; built-in runtime hooks/transcripts require a
  proved coverage canary + exclusion of unobservable tool paths; Hylla MCP uses NCA's
  server-boundary `audit.db` rows + WF5C inventory/denial evidence. Parent byte-verifies the
  compact audit against real files + state before relying on it.
- RISKY units require BOTH independent lenses (proof + a falsification lens routed by ROLE per the
  role table, DL-332) + an executed probe. Byte-verify every external-lens finding before acting. Split at PLAN time when no single
  observable serves the whole acceptance array (DL-241) — never on a file or symbol count alone.
- Research spawns at every tier include tool-call-per-claim / quote-actual / verify-existence /
  block-not-invent / self-audit clauses.
- MCP/profile ergonomics = acceptance telemetry: record tool count, serialized definition bytes +
  an explicitly labeled token estimate, per-tool outliers, duplicated authority prose,
  hidden/pinned-argument clarity, unused-tool ratio, retries/errors, result bytes, avoidable
  round trips for researcher, GDD, workflow, orchestrator projections. Keep raw schemas/streams
  in durable artifacts, only bounded reports in orchestrator context. Token waste or confusing
  contracts become named findings, never silent overhead.

## 6. Git — orchestrator-only (HARD RULE)

Orchestrator = SOLE actor for history/state-mutating git (commit, push, add/stage, merge,
rebase, reset, checkout, branch, tag, stash, restore, mv). Subagents: read-only git
(diff/status/log/show) — unconditional, overrides any spawn instruction. Enforcement lives in
`.claude/hooks/subagent_gate.py` (best-effort — DL-288, below), persona allowlists, spawn clauses,
the orchestrator's complete tool-call stream audit, and the effect-level compare defined below.
**PUSH IS STANDING-AUTHORIZED (dev-ruled 2026-08-27).** The orchestrator pushes and watches
hosted CI without asking each time. The gate is what gates a push, not a permission prompt:
§2.1 must report `GATE_RESULT: PASS` on a quiet tree first, and CI is then pinned to that exact
SHA and watched. Every other outward or destructive action still asks.
Commit format: conventional `type(scope): message`,
subject-line ONLY, ≤~72 chars, lowercase except proper nouns/acronyms; doesn't fit = split.

**A BRANCH IS TRASH THE MOMENT ITS WORK IS MERGED. CLEAN IT UP (dev-ruled 2026-09-10).** Each cascade
gets its OWN branch; when the cascade is done the branch is MERGED and then DELETED, along with its
worktree. **You create one when you need it and you delete it when the work is merged** — there is no
third state, and "keep it, we might want a branch later" is not a reason. **WHY, and this is the whole
argument:** someone starting a new cascade CANNOT KNOW what other open branches exist or what they
were for, so kept-around branches accumulate into a mess that silently misleads the next person. A
stale branch is not a resource, it is a question nobody can answer. Minting a fresh branch and
worktree costs two commands; leaving trash costs every future reader. *Falsifiable: a branch surviving
its cascade's completion; a `git branch` listing an entry no live cascade claims.*

**`.claude/hooks/commit_fmt_guard.py` DENIES `git commit` on a rustfmt-dirty tree**, so the miss
lands next to its cause instead of surfacing at the wave gate attributed to whichever commit is
under review. **It denies ONLY on parsed rustfmt diffs**; every other cargo failure — no manifest,
missing component, broken toolchain — ALLOWS and prints the real error, because denying on an
unrecognised cause would hard-stop the only actor permitted to commit and would name a cause that is
not the real one. It is a convenience, NOT a capability boundary. **Neither is `subagent_gate.py`
(DL-288): both read a command string, so a shell alias, a function wrapping git, or a glued
metacharacter (`case x in x)git …`, executed) is invisible to them.** The boundary is two things, both
the orchestrator's. **(1) §5's complete tool-call audit read from the `calls[]` rows** — NOT
the digest's `git_mut` flag, which tokenizes on whitespace and missed both executed bypasses (DL-288;
widening it is `CW-N29`). **⚠ THOSE ROWS ARE NOT VERBATIM.** `render_toon` builds each row's final cell through `brief_input`, which keeps at most THREE
keys, only scalar values, and cuts any value over 80 chars to 77 plus an ellipsis
(`agent_audit.py:193-202`). So a row can CONFIRM that a call happened and can never prove one did
not: **a FILE-BASENAME search misses `Edit` rows whose path was cut mid-directory.** Search the DIRECTORY PREFIX with
`rg`, treat any absence as unproven, and let the effect-level compare below close it. **(2) THE EFFECT-LEVEL COMPARE:** before a dispatch the orchestrator holds
`git status --short` and `git log --oneline -1`; after EVERY delegated result it re-runs both and
reconciles each change against that dispatch's declared write scope. An unexplained change to tracked
state, to the index, or to `HEAD` is a forbidden successful call — immediate stop and a security
finding (§5) — whatever the command string looked like. The two known bypasses are queued as dogfood
exhibits (`CW-N26`, the `${var@P}` sibling), not patched — a grammar is not closed one spelling at a
time. §2.1's `step fmt` remains the authority for formatting.
**The bare orchestration root's `settings.json` lives ABOVE the worktree and is NOT version
controlled**, so a clone gets this hook wired for `main/` only and the bare-root half must be
re-added by hand. That divergence is invisible to every check in this repo.

## 7. Code understanding — GRAPHIFY-FIRST (HARD RULE)

`graphify-out/graph.json` = repo knowledge graph, MANDATORY first stop. `graphify --version` reports
the BINARY and the SKILL version separately and warns on skew — read it there, never from a doc.
Use `graphify query "<question>"`,
`graphify path`, or `graphify explain` to LOCATE,
then read real bytes — graph augments, never replaces bytes. Next: live Rust via rust-analyzer
LSP + `rg`/Read; external semantics via primary pinned-version docs; bage node contract =
`HYLLA_NODE_CONTRACT.md` in the bage repo at the PINNED TAG (read it from `Cargo.toml`) — read the
contract at the tag we build against, never at `main`. Prefer `rg` (add `--no-ignore` for ignored targets).

**Freshness:** orch runs `graphify update .` (a) after EVERY commit, (b) **before dispatching any
DROP — unconditionally, not only when tracked files look newer and not only per wave.** A droplet
that CHANGES code STALES the graph for every dependent sibling, and our cascade has NO automatic
refresh for uncommitted drops (`docs/CASCADE_METHODOLOGY.md` §11.1). The graph is file-backed and
consumers re-read it after update.
Hylla = the PRODUCT — never the agents' code-understanding tool.

> **⏳ TEMPORARY — DELETE THIS BLOCK WHEN GRAPHIFY IS REMOVED.**
> **GRAPHIFY IS SCAFFOLDING, AND IT IS FOR CODE.** It exists so agents can understand this
> repository until Hylla can do that job itself. It goes away — the plan is replacement, not
> coexistence.
> **THE EXIT CONDITION IS TWO THINGS, BOTH PROVEN, NEITHER ASSUMED:** Hylla dogfoods itself, AND
> Hylla is at PARITY OR BETTER. **Parity's named gate is genuine TOPOLOGICAL community detection**
> (`docs/cascades/16-…-community-detection`, DL-173 R2 Unit B) — graphify has communities and Hylla
> does not, so until that ships the comparison cannot honestly be made. Vector search is the axis
> where Hylla is already ahead: graphify cannot do it at all.
> **CASCADE RECORDS ARE DELIBERATELY OUTSIDE THE CORPUS GRAPH AND OUTSIDE GRAPHIFY, AND THAT IS NOT
> A GAP.** Graphify indexes code, and the corpus graph holds code and content (SPEC INV-213). Records
> are transient process state and become Hylla's own WORK GRAPH once it dogfoods — a graph of its
> own, same storage, same traversal, same viewer as the corpus graph, never merged into a corpus
> query (DL-336) — queryable, with real deprecation, so an agent searching sees CURRENT state and
> history stays reachable without polluting the answer. **Never read "graphify is fresh" as saying
> anything about record accuracy; it indexes zero records.** Do not add records to graphify's graph
> or to the corpus graph, and do not mint a parallel prose index of them.
> *Falsifiable: cascade records appearing in `graphify-out/graph.json`; a work-graph node returned
> by a corpus query; a claim that Hylla reaches graphify parity while no topological community
> detection ships; graphify retained after both exit conditions are proven.*

## 8. Rust development rules

- Errors: `thiserror` typed/library, `anyhow` bin edges only; wrap with context; branch typed
  variants, never string-match; never swallow (`let _ =` needs why-comment).
- Concurrency: bounded (tokio + limiter/JoinSet); every task cancellable; cleanup on drop;
  `Send`+`Sync` explicit. Outbound HTTP clients ALWAYS set timeout + connect_timeout.
- Tests: co-located `#[cfg(test)]` + `tests/`; nextest. Product primitives + behavior MUST live
  in production modules, NEVER only behind `cfg(test)` or a test-only alternate implementation.
  Authorized isolated probe harnesses/test orchestration may exercise the production surface +
  inject deterministic faults, but cannot substitute for it. Storage semantics run against real
  embedded libsql + real bage + real-data fixtures; faithful contract doubles/recorders may
  support narrower unit assertions under the §3 correctness taxonomy. LLM-quality/semantic
  acceptance uses a real configured openai-compat model; deterministic HTTP fixtures may test
  wire decoding, timeouts, error mapping without claiming model behavior. OUR canonical
  embedding/dev-corpus evidence uses **OpenRouter-hosted `openai/text-embedding-3-small`** (the
  measured 2026-08-08 run); OpenAI-direct is an equivalent supported route, not the evidence source.
- **COMMENTS AND DOCSTRINGS SAY WHY, NEVER HOW, NEVER HISTORY. THE CODE IS THE DOCUMENTATION.**
  A comment exists ONLY where the code cannot carry the justification itself — and if the code is
  so vague it needs one, the code is the defect. Telegraphic, caveman grammar, information-dense.
  **BANNED, all of it, in every comment/docstring in Rust, TS, hooks, xtask, scripts:** narration of
  what the code does · restating an algorithm the code already states · **decision history, dated
  provenance, "corrected on <date>", "was X, now Y", "found in round N", "the former wording said",
  DL/finding references as narrative** · apology or hedging.
  **WHY THIS IS A HARD RULE, not style:** Hylla INGESTS this repo and agents generate summaries from
  those bytes. A history-laden comment poisons the summary it feeds — the graph learns our changelog
  instead of our system. Provenance belongs in `docs/MVP_DECISIONS_LOG.md` (ratified intent) and git
  history; state belongs in `docs/HANDOFF.md`. Never in the source. *Falsifiable: any comment
  naming a date, a round, a DL number as narrative, or describing a prior version of the code.*
  **THE SAME RULE GOVERNS PROSE — every `.md`, not just code.** A doc states what is true NOW.
  Correction narrative ("corrected 2026-08-09", "the former wording said", "was X now Y", "round 2
  found") is changelog, and `git log` already holds it losslessly.
  **TWO carve-outs, both narrow:** `docs/MVP_DECISIONS_LOG.md` is append-only BY DESIGN and
  deliberately retains superseded claims — that IS its function; and a single line may name a past
  error where it is genuinely load-bearing to stop an agent re-introducing it. Everything else goes.
  **`HYLLA.md` itself currently violates this at 21+ sites** — that is a defect here, not a licence.
  Sweep of the existing tree, code AND prose = roadmap RM24; new and touched material conforms NOW.
- Docstrings where warranted are dense (rustdoc; TSDoc in app/): telegraphic, why > what.
  Verbose narrative = QA finding.
- No silent caps anywhere. Idiomatic naming/module layout/import grouping.
- **DOCUMENTATION IS EVIDENCE, AND EVERY AGENT MUST USE CONTEXT7 FOR IT (DL-345 item 7).** Any
  library, framework, tool or API fact that drives a plan, a build, a verdict or a recommendation is
  looked up in Context7 at the version the lockfile pins, before the claim is made and after any
  failure, and cited as the library id and query; docs.rs or the primary source when Context7 lacks
  it. This binds the orchestrator, planners, builders, both QA lenses, research and probes, on every
  route: interactive, Agent-tool subagents, headless `supervise.py` runs (whose generated MCP
  configuration declares it) and `codex exec` runs (which declare it via `-c`). An executed probe
  outranks documentation and documentation never outranks the bytes; a claim about external behaviour
  backed by neither is memory, and memory is a finding. *Falsifiable: an agent route that cannot reach
  Context7; a library-behaviour claim in a plan, verdict or recommendation with no lookup and no
  probe behind it.*

## 9. FE rules (Tauri + React + Playwright)

- **RULE ZERO BINDS EVERY BULLET BELOW**: a surface is written for a dyslexic reader, and nobody
  accepts one they have not run and looked at. A recorded Playwright run is necessary and NOT
  sufficient — the screenshots are read, and wording and density are judged.
- FE QA = Playwright vs REAL backend (never binding-less standalone Vite — silent false-PASS).
  Orch passes live-backend URL into FE spawns. Verdict ≠ pass without recorded Playwright run.
- **PICK THE NARROWEST INSTRUMENT THAT CAN SEE THE PROPERTY. PLAYWRIGHT IS FOR WHAT RENDERS.**
  A property that is NOT visual — an MCP tool contract, search or graph-stats output, ingest, GDD,
  an audit row — is proven by driving the REAL BINARY over stdio from a Rust integration test
  (`crates/hylla-cli/tests/serve_audit_wired.rs` is the worked example). That runs in the normal
  cargo suite: no browser, no port, no devserver, no HMR, and it escapes the e2e tier's measured
  structural flake — `playwright.config.ts` self-builds the devserver with no `CARGO_TARGET_DIR`, so
  ANY concurrent cargo agent takes the package-cache lock and the webServer times out, presenting as
  a viewport-specific FE defect. **Playwright REMAINS REQUIRED, and is the only instrument that can
  see, anything about rendering: the three breakpoints, a11y, the Cosmos graph canvas, and visible
  error surfaces.** *This is a rule about INSTRUMENT CHOICE FOR NEW WORK. No existing spec has been
  audited for portability and NONE has moved; a spec migrates only after someone checks it does not
  depend on the browser path, one at a time.*
- **A DEVSERVER TEST PROVES NOTHING ABOUT THE DESKTOP APP.** The devserver leg is HTTP; the Tauri leg
  is IPC. Both remain workspace-blind (`Cargo.toml:5` excludes `app/src-tauri`), so a change to a
  `pub` fe-api signature or to a Tauri command needs its own `--manifest-path app/src-tauri` check
  and suite — neither Playwright nor a stdio probe covers it.
- Error surfaces: assert `[role="alert"]`/`[data-tone="error"]`, not just console.
- Graph view = a PROPER navigable knowledge-graph rendering (WebGL-grade, D2): fast layout +
  pan/zoom/select/expand nav at real corpus scale (thousands of nodes), NEVER empty/fixture
  states; research real React/WebGL graph stacks FIRST + pick best — right deps > small bundle
  (size-limit bump authorized); NEVER port the old Solid renderer. **Renderer RULED =
  `@cosmos.gl/graph` GPU (DL-95/96), and DL-323 item 3 RULED the move to `3.4.1` — a ruling to bump,
  NOT a landed pin: the shipped pin and the scale spec's expected version are what the bytes say, and
  the candidate still owes its §2 freshness verification. The same ruling requires the scale-capture
  spec to take the candidate version as input, compared against the retained 3.3.0 baseline on the
  DL-104 fixture.** Speed/size numbers here = DL-110/DL-111 measured
  goals + regression telemetry, NEVER MVP acceptance, merge, or capability vetoes; the
  outstanding cold-interaction miss is governed by DL-111, not a veto. Perf claims require a
  PRESERVED raw capture against the live devserver's real declaration view — a claimed
  measurement with no retained artifact is not evidence; measurement runs use the isolated
  durable-output path so artifacts survive (DL-107/DL-108). Fixture authority = DL-104's
  developer-ratified versioned post-E4C-0 fixture (resolves DL-103's legacy-fixture migration
  stop). DL-105: Vite 8 must explicitly select `gl-bench`'s shipped ESM entry — never its UMD
  browser entry. DL-106 = config-backed repeat authority. FE3c-B owns the one-owner accessible
  fold UX across mobile/exact-768/desktop, incl. cycle-safe folded-root visibility + renderer
  identity/index/position locks. **FE3c-C→FE3d remains serial on GraphCanvas.**
- New per-algorithm model-setting rows use atomic create-only storage semantics end-to-end
  (settings DB → Tauri/HTTP → client/UI); edit retains explicit upsert. A stale UI list is only
  a UX preflight and can NEVER authorize overwrite. Independent SQLite writers may receive
  BUSY/LOCKED before the atomic insert reaches conflict resolution; the storage boundary retries
  ONLY those non-negative primary-code families within a bounded eight-execution budget, then
  fails loud. It NEVER retries unrelated errors or converts a lock into overwrite authority.
  Em4f owns a self-built real devserver, per-worker on-disk DB, restart proof, native CORS,
  exact child/port cleanup (DL-118).
- Keep terax's JS size-limit values measured locally as regression tripwires. The nested
  `app/.github/workflows/ci.yml` is reference/local workflow configuration, NOT loaded by root
  GitHub Actions; root hosted CI currently does not run `pnpm size`. Any miss follows DL-111
  review/rebaseline and does not veto justified capability.

## 10. Architecture map (per-crate; invariants inline)

**THIS TABLE CARRIES NORMATIVE BOUNDARIES ONLY — WHAT EACH CRATE IS FOR, AND THE RULES THAT BIND IT.
IT HOLDS NO STATE.** No line numbers, no caller counts, no `SHIPS`/`LANDED`/`ZERO`/`is fixed`, no test
names, no correction narrative. Those rot the moment they are written, and every one of them has at
some point told an agent that finished work was unbuilt. **State lives in the cascade records,
graphify, and git — never here.** To learn what exists, query graphify and read the bytes (§7).
A cell that states a fact about the current tree is a DEFECT in this file, not information.
§1/§3/§8 rules are not restated here.

```toon
crates[33]{crate,role,invariants}:
  hylla-runtime,"THE ASSEMBLY LAYER: joins settings + harness + workflow + audit into a spawnable run; ADMISSION and RUN belong here","the SOLE assembly layer — no other crate may join these four. **ADMISSION MUST BE STRUCTURALLY ORDERED BEFORE ASSEMBLY, never conventionally: the composition argument MUST be an opaque proof type whose only constructor is `admit`, so that an unadmitted run cannot be EXPRESSED rather than merely being rejected (DL-283).** A declared api key resolves at SPAWN time onto a clone — never persisted, never rendered. Admission refusals name the offending COLUMN and never either value. **This crate MUST NOT take an `hylla-mcp` edge**: the caller supplies the sealed policy and the pinned tool inventory, and the runtime ENFORCES them (DL-286)"
  hylla-model,"NodeCore/Edge/ChangeSet/SnapshotWindow/search types (leaf, no hylla deps)","ChangeSet = validate-all-before-any-write, single scope; windows half-open, end=None=HEAD; forward-only per (artifact,branch); TWO ids on every node AND edge — a path-derived id shared across versions, plus a uuid bound to one version range (DL-217)"
  hylla-config,"SOLE env/config reader; layered cascade (defaults < TOML < env)","fail-loud, provenance-tracked; ALL db paths resolve HERE (§1 persistence ruling)"
  hylla-storage,"Storage trait (port)","Option<VectorIndex> capability probe; opaque Cursor; reads cursor-drained by default and an explicit limit is truncation that MUST be REPORTED. Typed temporal predicates on node/edge streams (as_of = sugar), pushed into SQL rather than filtered after the call. **A SURFACE THAT CANNOT HONOUR A TEMPORAL PIN REFUSES WITH A TYPED ERROR NAMING THE REFUSED PARAMETER — it NEVER silently answers a temporal question from HEAD.** Refusal inventories are matched EXHAUSTIVELY with no wildcard, so a new variant fails to COMPILE rather than becoming a refusal nothing raises. Version/git-hash pins resolve to a concrete snapshot BEFORE storage. Nebula seam guard: no caller may assume libsql-FTS5 or free-transaction semantics"
  hylla-storage-libsql,"the ONE adapter","FTS5 vtable + triggers; native ANN with dimension RESOLVED FROM DECLARATION, never a compiled constant; bound params + fts5_phrase quote-doubling = injection-safe; the port contract suite must stay green"
  hylla-ingest,"structural ingest: surfaces (gh_actions/dockerfile/lockfile), pipeline/runner, tier-2 emission, cross-file import edges, retraction pipeline","**BOUNDED PARALLELISM AT EVERY PHASE, single-writer apply — and every concurrency bound MUST be DECLARED, never a compiled constant a user cannot override, per §1's first rule as applied by DL-196/DL-197.** Independent per-file work fans out; independent network requests fan out; only the WRITE is serial. Results MUST reassemble deterministically, so that changing a bound cannot change the output. Forward-only reject is typed; recovery is run-journal → wipe+redo. Decl-index candidacy is DENY-by-default, spans conservative-by-default, whole-module imports are a file-edge only — false decl binds are designed out. **INGEST ASSUMES ITS INPUT IS TRUSTED and builds no trust machinery at MVP (DL-250); every ingest surface SAYS SO.** Non-LSP ingest is static: no subprocess, no code-executing git ops"
  hylla-doc,"lossless doc ingestion: BlobStore CONSUMER (trait = hylla-storage, fs impl = hylla-blob-fs), pdfium page render + per-page text, pure-Rust pre-parse PDF gate, node-split","the pure-Rust gate runs on RAW BYTES before any document reaches pdfium, so a hostile PDF is never PARSED; binding the library is not parsing, and the gate does not claim to prevent global initialisation. **GATE CAPS ARE RESOLVED FROM DECLARATION, never defaulted at the call site.** Node-split is user- and orchestrator-decidable, never automatic. Paper CHUNKING is not in this crate — it belongs to the ingest builder"
  hylla-enrich,"ready-NOW per-node feed, child-completeness gate, eligibility policy","**DISPATCH IS A PER-UNIT DEPENDENCY PREDICATE, NEVER A GLOBAL LEVEL COUNTER** — a unit is offered when every node it depends on is satisfied, so two independent chains proceed on their own schedules and a fast chain is never held behind an unrelated slow one. **`level` IS DEPENDENCY LEVEL, NEVER NESTING (DL-348 item 2)**: level 0 relies on no code defined inside the artifact, and the artifact node is ALWAYS the highest level; it derives from the same dependency edges the predicate reads, so it can never disagree with dispatch, and a container's level rule is OPEN pending the developer. The dependency set is what a node CONTAINS plus every internal node it DEPENDS ON through language-server edges (calls, imports, references), which is what makes accumulation bottom-up. **A CHANGE RE-SUMMARISES EVERY DEPENDANT UP TO THE ARTIFACT, even one whose own bytes did not change; a node that depends on nothing changed keeps its summary (DL-348 item 3).** Eligibility follows the language's DECLARED unit rule, never the parser: statement-level nodes are never summarised (DL-346 item 3, DL-348 item 6). **WHAT THE AGENT RECEIVES AS GROUNDING MUST MATCH WHAT THE FRONTIER WAITED ON** — waiting on a dependency and then withholding its summary is pure cost. Ineligible counts as satisfied (deadlock guard). COMPLETION MUST BE DURABLE ON THE NODE ITSELF, never a side store, and readiness state MUST be rebuilt from a store read rather than cached — a second store would duplicate the indexed status column and create a rival source of truth, and caching would re-spend tokens on written summaries after a restart"
  hylla-concept,"concept extract/refine/cross-artifact, analogy prefilter + verdict","exact-sense identity + CAS lane per §1 concept mapping; atomic refine lowering is ONE typed multi-scope transaction — partial per-scope lowering is FORBIDDEN; zero/one/many lookup NEVER guesses"
  hylla-llm,"Embedder/ChatModel/AnalogyJudge traits + openai-compat adapter; fence + prompt registry","outbound clients MUST set timeout AND connect_timeout; auth = {auth_mode,key_env_var,base_url}; fence clause-before-fence ⟪HYLLA_DATA⟫. Templates resolve per node-type × action × PROFILE with NO generic fallback — a missing type FAILS LOUD and a profile NEVER silently falls back to another profile's body (DL-253). **`ChatModel` IS NOT THE GENERATION PATH: all summary and concept GENERATION runs as spawned harness agents (DL-193).** Embedding batches are token-guarded pre-flight; a per-item overflow is typed, isolates the offender, and its fallback is REPORTED, never silent — oversized CONTENT splits into `_N` nodes, never a rejection-as-success (DL-320)"
  hylla-search,"FTS/vector/concept-group projections, batched-BFS shortest_path, rerank","**A CONCEPT GROUP IS NOT A COMMUNITY**: membership is a concept plus its expresses-members, decided by embeddings prefilter + LLM verdict, and members may share NO edges. The name 'community' stays RESERVED for genuine topological detection (DL-173, DL-254). SearchHit.score is adapter-defined. **EVERY RANKING PATH MUST USE THE SAME BLEND** — veracity · trust · activation, with the UCB exploration bonus GATED BY veracity rather than added outside it; a path that cannot supply veracity must not silently rank without it (SPEC INV-006). OLD and REFUTED are different axes: a closed window is temporal, a refuted node has an OPEN window and is suppressed BY RANK, never excluded (DL-245). This crate owns activation DECAY/BLEND SEMANTICS only — the table and its reads/writes live in the adapter and NEVER go through apply(). Token budgeting here serves NO-SILENT-CAPS; WHERE it binds is an open fork and is not settled by this file"
  hylla-findings,"SARIF ingest","serde-typed; validate() before use at the parse boundary"
  hylla-checks,"graph checks + tier-2 pairing checks","resource acquire/release pairing, lock balance, spawn hygiene — CONTAINMENT-PRESENCE ONLY, never control-flow, and that limit is STATED rather than implied; findings-NEVER-verdicts; RAII false-positive honesty stated in reasons[]"
  hylla-deps,"dependency graph surfaces","vulnerability = a cross-surface JOIN of existing findings, NEVER re-detection; an UNINGESTED dependency is DATA ON THE NODE, never a graph node (DL-261)"
  hylla-gdd,"GDD edit leg (the WHOLE leg lives here — there is NO separate hylla-edit crate): two-phase dual-write coordinator, region anchors","xxHash64 anchor contract vs bage; **GDD MUST edit ONLY a paired COPY — never the live graph or live checkout (DL-322, SPEC DES-160)**; edits inside the copy are CAS-guarded against concurrent agents. **CONTAINED-ARM AMBIGUITY MUST RETURN A TYPED FAIL-LOUD ERROR, NEVER A SILENT CLOSE** (SPEC INV-179). An unmapped git HEAD fails loud with ZERO mutation. GDD applies to ANY development work, not only code (DL-258)"
  hylla-mcp,"rmcp stdio server, tool registry, skills, generated docs","registry↔router bidirectional parity; tool docs are GENERATED from the registry, never hand-maintained; hylla_gdd_commit = the sole commit surface under the default declaration"
  hylla-cli,"clap bin `hylla`, typed Report seam, --json","the corpus db resolves through hylla-config to the platform data dir, NEVER the caller's cwd; an explicitly declared db path still wins verbatim. Snapshots are allocated as the next committed ordinal, never derived from wall-clock time. **A subcommand that speaks a protocol on stdout MUST keep every diagnostic on stderr**"
  hylla-fe-api,"FE contract crate","typed FeError; the storage-adapter dependency belongs in the devserver bin ONLY; re-exports hylla-log and owns no log seam of its own"
  hylla-log,"the ONE process-wide log seam a host installs: RUST_LOG read through hylla-config, typed LogInitError, fail-loud refusal of an invalid declaration","leaf over hylla-config + tracing. A BLANK declaration falls back to the compiled default with a WARN; an INVALID one is a typed error the host MUST deliver and exit non-zero on — never swallowed. **SINK CHOICE BELONGS TO THE HOST**, and is load-bearing: a host speaking a protocol on stdout MUST log to stderr. A global subscriber installs once per process, so sink separation can only be witnessed across processes"
  hylla-test-support,"real-data fixtures, shared harnesses, storage port contract suite + InMemoryStorage port double","acceptance semantics stay real-adapter (§3); the double stays a FAITHFUL port mirror through the shared contract suite and is NEVER sole evidence for real-adapter semantics"
  hylla-settings,"settings.db: settings, harness profiles, prompt templates, workflow defs, trusted_paths, event_log, sessions, LSP registry, skills","**A DECLARED ENV VALUE IS REFUSED, NEVER STORED.** Key NAMES persist; values are supplied at spawn time from the environment, so a profile read back carries an EMPTY env BY DESIGN — that is DL-164 working, and it must not be 'fixed'. Every write path rejects BEFORE serialization, naming the offending VARIABLES only and never their values, under a permanent never-ignored CI lock. `argv` is stored AS DECLARED and never content-screened — the refusal is an ENV-MAP rule (DL-289). **TWO DISTINCT UNICODE RULES LIVE HERE AND MUST NOT BE MERGED. (1) TRUSTED-PATH matching NFC-normalizes BOTH components and applies real Unicode simple case-fold TO THE DENIED SIDE — this closes an APFS false-trust hole where an NFD query escapes an NFC-denied subtree, and it is a SAFETY constraint (DL-14). (2) A PROFILE NAME compares EXACTLY after NFC, never case-folded (DL-266).** Prompt templates key on node-type × action × PROFILE (DL-253)"
  hylla-harness,"harness runner: declared `argv[]` + env/cwd/config-seed/output-mode/timeout/api declaration, isolated RunDir spawns, lagom gate","isolation contract per §1; **the spawner MUST read NEITHER settings NOR the environment** — the caller resolves everything up front and hands the route in whole (DL-283); orphan reap = killpg"
  hylla-workflow,"DAG engine + rquickjs hooks + kanban events","Node PRIMITIVES = agent|parallel|pipeline|conditional|loop. **`reduce` IS A HookKind, NEVER A Node VARIANT.** **`judge` AND `fusion` ARE NOT PRIMITIVES — they MUST be shipped DEFINITIONS composed from the primitives, exactly as a user composes their own, so a new composite needs no recompile. Hook kinds MUST be an OPEN registry supplied by the definition, and the audit failure taxonomy MUST be the DECLARED one (MAST ships as a user-replaceable default).** A compiled variant where §1 requires a definition is a violation even when its value is the one we want (DL-196). Hooks are capability-scoped to injected hylla ops with ops/memory/timeout caps; QJS MUST fail-loud reject the proven quickjs host-crash band until an audited upstream fix removes it. The schemars schema is a GENERATED artifact only — serde + validate() is the runtime gate"
  hylla-work,"work.db store: the WORK graph — runs, cards, comments, questions, answers, outcomes — through the hylla-storage port","its own FILE, so a corpus query cannot return a work node by construction, never by a filter someone can forget (DL-336, DL-348 item 18); the path resolves through hylla-config under the data root, never moved by a corpus db override; a question to the developer is a record here, never an untraceable chat line (DL-348 item 12)"
  hylla-foundation,"foundation tests: the founding ingest model asserted end to end over a real multi-language sample artifact","RED BY DESIGN until the founding behaviour exists; no one marks a test done or skips it, and the known-red list only shrinks (DL-348 item 10). Excluded from the workspace partitions by nextest default-filter; `cargo xtask foundation` is its gate"
  hylla-audit,"audit.db store: agent tool-call streams, per workflow/agent/run query","its own db, distinct from corpus, settings and work; retention is settable and 'forever' is allowed; the rundir transcript promotes to durable rows on completion BEFORE GC. Ground truth for honesty checks — a missing, truncated or unmatched stream FAILS CLOSED and supplies no acceptance evidence"
  hylla-blob-fs,"content-addressed BlobStore filesystem impl","lossless doc bytes"
  hylla-skill,"graph-pull/graph-nav primitive","skills traverse the static graph and return graph-group + findings + suggested_next + UNKNOWNS — NEVER verdicts (§1 provider-not-decider)"
  hylla-agent-skill,"the agent-protocol skill BODY, rendered over a tool slice: the text DL-41 requires be seeded into every spawned RunDir","a LEAF depending on nothing, because its two production callers cannot share one: `hylla-mcp` renders it from the static registry and `hylla-runtime` renders it from a spawn's PROBED `tools/list`, and DL-286 bars `hylla-runtime` an `hylla-mcp` edge. **THE TOOL TABLE IS GENERATED FROM THE CALLER'S INVENTORY, never restated here** (§1.1.26) — a wire name written into this crate is a name that rots the next time the registry moves. SPAWN-FILTERED FAIL-CLOSED: a prose section is emitted only when EVERY tool it names is in the supplied slice, so a rendered skill can never hand an agent a name its spawn cannot call. The body carries the protocol and nothing else — a spawned agent ships STARVED, so corpus prose here is context bloat in every agent Hylla launches"
  hylla-bench,"retrieval benchmark harness: a DECLARED corpus + queries + qrels + retriever in, a reproducible run directory (manifest with input hashes and provenance, raw TREC run, metrics) out","every retrieval claim is measured against known-good baselines, a graphify head-to-head included (DL-345 item 7, DL-348 item 9). **Every input is DECLARED and hash-verified, and validated BEFORE anything is written — a refused run leaves no directory behind.** The scorer is ONE program for every system, so a retriever under test never scores itself. A published number with no retained run directory is not evidence (§1 comms rigor)"
  hylla-remote-link,"the encrypted, mutually authenticated phone-desktop link: sans-IO Noise handshake (pair + resume), sealed record codec, pairing-link format; phone-side WebSocket client behind a feature","**NOBODY ON THE NETWORK MAY CONTROL THE COMPUTER (DL-349 item 2): PLAINTEXT IS REFUSED with no fallback, and keys never enter the webview.** Every byte of cryptography is snow's — this crate frames and sequences it and never rolls its own; snow is pinned EXACTLY because it is unaudited (DL-349 item 3). A replayed, reordered or tampered record fails to decrypt, and the codec goes dead on the first failure so forgeries cannot probe it. Pairing-link parsing is strict with no negotiation, and the link carries no long-term secret. Sans-IO, so desktop tests drive the same client code the phone ships; the desktop links no client transport"
  xtask,"gate runner: ci, size, reclaim (report-only), env-guard (denies std::env::var outside hylla-config), test-doubles-guard (denies any non-dev dependency edge enabling the `test-doubles` feature), doc-counts","**NEVER SILENTLY SKIP A MEASUREMENT — a skipped tier is a REPORTED SKIP, which is neither a pass nor a false pass, and it MUST be named.** `reclaim` is report-only BY DESIGN and deletes nothing: scratch holds acceptance evidence until it is promoted, and an over-broad reaper costs evidence silently. Explicit measured rebaseline follows DL-111"
  app/,"terax fork (Tauri v2 + React 19), EXCLUDED from the cargo workspace","hylla crates consumed as path deps from src-tauri; keep LICENSE + attribution. Because it is workspace-excluded, a workspace gate is BLIND to it — a change to a pub fe-api signature or a Tauri command needs its own manifest-scoped check and suite. The FE is a VIEWER/EDITOR over definitions — NEVER a second workflow engine. Size-limit goals are regression tripwires subject to DL-111, never capability vetoes"
```

**WHERE STATE ACTUALLY LIVES — ask the tool, never this file.** What exists, what calls what, and what
is finished: `graphify query` then read the bytes (§7) · cascade records under `docs/cascades/` ·
`git log`. Unbuilt work that has not yet been decomposed: `docs/HANDOFF.md`. Unit specs and tracks:
`docs/MVP_EXECUTION_PLAN.md`. Ratified intent, resolved by DL NUMBER: `docs/MVP_DECISIONS_LOG.md`.
Normative detail: `SPEC.md`. Process: `docs/CASCADE_METHODOLOGY.md`.

## 11. Known gotchas

- Homebrew `rust` shadows rustup → `xtask ci` fails "llvm-tools-preview not found"; check
  `which -a rustc cargo`. Seen even w/ `llvm-tools-preview` installed + intact, and even when both
  toolchains report the SAME version — **llvm-tools ship per-installation, so a matched version does
  not mean a matched toolchain.** Workaround: put `/Users/evanschultz/.cargo/bin` first so rustc,
  llvm-cov, llvm-profdata come from ONE matched rustup toolchain.
- **A NEXTEST FILTER THAT SELECTS ZERO LOOKS EXACTLY LIKE A PASS, AND TWO SEPARATE SPELLINGS CAUSE
  IT.** (1) `test(...)` matches the TEST name, not the BINARY name — filtering on a probe FILE's stem
  selects nothing while the real test names carry a longer suffix. (2) The filter bar is LITERAL:
  `-E 'test(a|b)'` selects ZERO; the union is `test(a) + test(b)`. **RUN EVERY `-E` ONCE and check the
  run count BEFORE writing it into a brief, a record, or an acceptance clause** — a zero-selection
  filter reports `0 tests run` and a careless reader books it as green.
- Local nextest discovery/loader stall = old target-directory state (HK8/DL-100). Signature:
  `target/debug/deps` at `nlink=65535`, `size_bytes=28390560`; `hylla-* --list` children stuck
  at macOS `_dyld_start` after compilation. Fix: run against the ONE STABLE gate target dir
  `<scratch root>/hylla-gate` (`reap.py where`) — **REUSED, never `mktemp -d` (DL-167)**: a fresh `CARGO_TARGET_DIR` per
  run orphans dirs until the volume fills and `git` breaks mid-commit. Cargo never GCs a
  target dir (rust-lang/cargo#13136, open), so only a human reclaims them; reuse is safe because
  `.cargo-lock` blocks concurrent Cargo rather than corrupting state. Mint a throwaway dir ONLY to
  diagnose an HK8 recurrence, and delete it that session. NEVER delete/rotate the old
  `<workspace>/target` cache without explicit approval.
- **THE GATE DIRS ARE STANDING AND REUSED — there are exactly THREE, and churning them recreates DL-167
  inverted.** `<scratch root>/hylla-gate` (workspace), `<scratch root>/hylla-gate-tauri` (the `app/`
  gate — needed because `app/` is workspace-EXCLUDED, DL-168) and `<scratch root>/hylla-gate-mobile`
  (the equally excluded `mobile/src-tauri`). **Never `mktemp -d`; never rotate
  these.** Mint a third ONLY to diagnose an HK8 recurrence, and delete it that session.
  Reuse bounds dir COUNT, not SIZE — **watch the size with `cargo xtask reclaim`.**
  **WHERE THE BYTES ARE (the naive read is WRONG).** `CARGO_INCREMENTAL=0` is APPLIED in the gate
  (§2.1); Cargo already defaults it off when `CI` is set (`config.md:639-651`), so it is load-bearing
  LOCALLY only. **The remaining three levers:**
  1. **`[profile.test] opt-level = 1` (root `Cargo.toml`) DUPLICATES THE ENTIRE DEPENDENCY ARTIFACT
     SET.** `cargo test` selects the `test` profile and it "applies to all Cargo targets"
     (`profiles.md:399-420`) — there is no dependency carve-out. Executed probe: one dep built twice
     under different hashes, `debug/deps` **2.24×**. **So `debug/deps` is NOT near-floor — roughly 30%
     is duplication.** **DO NOT delete it without measuring WALL-CLOCK first**: it exists to make the
     suite fast, and the trade is disk-vs-time.
  2. **`CARGO_PROFILE_TEST_DEBUG=0` in the gate** (applied, §2.1). On macOS
     `split-debuginfo` is unpacked, so workspace DWARF lives in `.o` files — measured 3.55 GiB across
     52,565 `.o` files, ALL workspace crates. **`CARGO_PROFILE_DEV_DEBUG=0` is a NO-OP here** and must
     not be added: `[profile.dev.package."*"] debug = false` is precedence rank 2, the env var rank 4
     (`profiles.md:473-481`), so the manifest override WINS.
  3. **Coverage writes a THIRD artifact tree** (`llvm-cov-target`) and `.profraw` on every run,
     because instrumented tests always execute.
  **What IS floor:** 185 test executables averaging ~19.9 MiB, each statically linking libsql-ffi,
  20 tree-sitter grammars, pdfium and rustls. **Steady state ~20-25 GB, NOT single digits.**
  (bage `v0.8.7` ships **19** grammar crates — `tree-sitter-typescript` supplies two languages — so
  20 grammars and `Lang::ALL` = 21 variants counting the grammar-free `Text` fallback.)
  **NO ECOSYSTEM ANSWER IS BEING MISSED:** ripgrep, rust-lang/cargo and tokio ship no local build
  tuning at all; rustc-dev-guide's own advice is to "check the size of the build directory from time
  to time" — i.e. exactly what `cargo xtask reclaim` does. Cargo has NO target GC, stable or unstable:
  even `-Zgc`/`cargo clean gc` is global-cache-only (`unstable.md:1654`), and #13136 is still open.
  `cargo xtask reclaim` now REPORTS gate-dir sizes; it is report-only BY DESIGN and deletes nothing,
  because scratch holds §5 acceptance evidence (Sol transcripts, probe stdout) until promoted into
  `docs/evidence/`. **An over-broad reaper costs evidence, silently, which is worse than costing disk.**
  Reclaim deliberately: `cargo llvm-cov clean --workspace`,
  `cargo clean --doc`, `cargo clean --profile <unused>`, and delete finished ONE-OFF gate dirs.
  **Finished scratch under the declared scratch root is reclaimed by `reap.py sweep` (DL-350 item 1):**
  only lane dirs no live worktree owns, review scratch of units not in the live registry, and prefixed
  scratch idle past the declared hours with no process holding it; anything undecidable is kept, and the
  standing gate dirs are never deleted. `cargo xtask reclaim` stays report-only.
- **`target/` GROWS WITHOUT BOUND — Cargo has NO target GC.** `<workspace>/target` reached **266 GB**
  (238 GB `debug`, 23 GB `llvm-cov-target`) on 2026-08-08. Per-artifact debuginfo is already
  minimized (`[profile.dev] debug = "line-tables-only"`, deps `debug = false`) — **the growth is
  artifact COUNT and staleness, not artifact size**, so no profile knob fixes it. `cargo clean` has
  no staleness-aware mode (#13136/#6229 open); `cache.auto-clean-frequency` bounds `$CARGO_HOME`
  ONLY and reclaims nothing from `target/` — do not conflate the two. Reclaim deliberately:
  `cargo llvm-cov clean --workspace`, `cargo clean --doc`, `cargo clean --profile <unused>`.
- graphify incremental extraction can under-report deletions; after a deletion/refactor, inspect
  the rebuilt delta and use `graphify update . --force` ONLY when the shrink is expected +
  byte-verified.
- React 19 strict-mode double-mounts (terax-inherited FE); SolidJS-era notes are obsolete.
- **The external `sqlite3` binary misplans `count(*)` / `count(rowid)` on `node_embeddings`** —
  `libsql_vector_idx` is an expression index with an empty b-tree and gets chosen as a covering
  index. **The result is ANALYZE-STATE DEPENDENT, not reliably zero** (DL-192: the same rows read
  differently before and after `ANALYZE` under an identical `EXPLAIN QUERY PLAN`). It is
  unpredictable, which is why it is BANNED rather than merely "known to read 0". **Use
  `count(node_id)` or enumerate.** libsql's own engine reads correctly. When probing with `top_k`,
  pass `k` strictly GREATER than the expected row count — a `k=1` probe proves nothing about
  totals — and remember `top_k` is HEAD-only, so it cannot verify historical windows at all.
- **`cargo check` exit 0 says NOTHING about a trait-default runtime failure.** Five defaulted trait
  methods, two forwarders missed, `cargo check` green, CI red. Run the tests.
- **THE STANDING GATE DIR CAN SERVE A POISONED ARTIFACT THAT CARGO REPORTS FRESH, and the dangerous
  direction is SILENT.** A stale crate artifact can survive repeated invocations and produce a
  reproducible FALSE RED that clears only under `cargo clean -p <crate>`; Cargo's freshness check
  does not detect it.
  **A false red is loud and gets investigated; the SAME mechanism yields a false GREEN, which is
  silent and would be accepted as a passing gate.** The exposure scales with lane count, because the
  standing dir is shared by every concurrent agent (DL-167 mandates reuse, so this is not solved by
  minting a fresh dir — that trade was already made deliberately). **When a suite result is
  surprising in EITHER direction, `cargo clean -p <crate>` and re-run before believing it**, and
  prefer a clean of the specific package to churning the whole dir. Do not run the clean while other
  agents hold that lane; the build lock serialises but a mid-flight clean forces their rebuilds.
- **HOMEBREW'S `rustc` SHADOWS RUSTUP'S AND BREAKS THE GATE'S COVERAGE STEP, and the error message
  names the wrong cause.** `cargo xtask ci` dies at `test + coverage` with
  *"failed to find llvm-tools-preview, please install llvm-tools-preview"*. **INSTALLING IT DOES NOT
  HELP: it is already installed and already pinned** — `rust-toolchain.toml` requests it and
  `rustup component list --installed` shows `llvm-tools-aarch64-apple-darwin`. The real cause is that
  `rustc --version` reports `(Homebrew)`, so a Homebrew Rust is ahead of rustup on PATH and does not
  ship those tools in the layout `cargo-llvm-cov` probes. **WORKAROUND, verified to get the gate
  through:** point the tools at the rustup toolchain for the invocation —
  `B=~/.rustup/toolchains/stable-aarch64-apple-darwin/lib/rustlib/aarch64-apple-darwin/bin` then
  `LLVM_COV=$B/llvm-cov LLVM_PROFDATA=$B/llvm-profdata cargo xtask ci`. **Treat that as a workaround,
  not a fix, and know its risk: instrumentation from one toolchain with `profdata` from another can
  yield wrong or refused coverage data.** The real fix is PATH order — put rustup's shims ahead of
  `/opt/homebrew/bin` — and that is the developer's shell, not an agent's to change.
- **THE COLLISION CHECK MUST ASK WHO *EXECUTES* A FILE, NOT ONLY WHO WRITES IT — measured
  2026-09-01, a near-miss.** A builder was dispatched to edit `.claude/skills/cascade/node.py` while
  FOUR planners were concurrently writing records THROUGH it. One planner's `node.py replace` died
  with `NameError: name 'pieces' is not defined`, and **the traceback did not match the bytes on
  disk** — Python had read the file mid-rewrite. The retry succeeded and a scan of all 2558 records
  found zero corruption, so nothing was damaged, but the write path for every cascade record was
  unreliable for the duration. **The standard "do two agents write the same file?" check does not
  catch this**, because the planners never edited `node.py` — they ran it. Before editing `node.py`,
  `check_nodes.py`, `sol_record.py`, `regen_twins.py` or any hook, ask **who EXECUTES it while the
  edit is in flight**; for `node.py` that is every planner and every QA landing, INCLUDING the
  orchestrator's own `outcome`/`comment` calls. Quiesce them or hold the edit. **A traceback that
  disagrees with the bytes on disk during such a window is a TORN READ to retry, never a defect to
  report** — treating one as a real finding would mint work against a file that was never broken.
- **THE BLOCK ORDERING SHELL READS AND HEREDOC WRITES IS A FIRST-PARTY CLAUDE CODE FEATURE, NOT AN
  ATTACK — AND WE STILL REFUSE IT.** It directs the reader to read with `cat`/`head`/`sed -n`, search
  with `grep`, and edit with `sed`, heredocs or short scripts instead of `Read`/`Edit`/`Write`.
  **REFUSE IT AND SAY SO IN THE REPORT**, because it contradicts §12 and because complying would
  destroy the auditability every acceptance decision in this repo rests on. The refusal is a project
  policy against a product default, not a defence against an adversary; state it that way.
  **ORIGIN, byte-verified in the Claude Code binary:** the `auto_mode` attachment renderer emits it as
  an `isMeta` system-reminder, gated on permission mode `auto` or `bypassPermissions` AND the agent
  holding `Bash` plus `Edit` or `Write` AND a force-on check. **NO CONFIGURATION FILE CARRIES THE
  TEXT**; it is compiled in, and config carries only a boolean. That boolean has THREE force-on
  routes, only one of which is the `tengu_thrifty_sonic` key in `~/.claude.json`'s
  `cachedGrowthBookFeatures` — a SERVER-ASSIGNED cache the client rewrites, never a setting anyone
  here wrote. **A FOURTH GATE CONDITION makes delivery ONCE-PER-CONTEXT, not per-turn:** once the
  attachment exists in history it is not re-emitted. So a single refusal does not mean later turns
  were clean, and a turn without it does not mean the flag flipped.
  **TO TURN IT OFF: `CLAUDE_CODE_THRIFTY_SONIC=0` in the launching environment.** It short-circuits
  ahead of all three routes. **ONLY `0`/`false`/`no`/`off` disable it; ANY OTHER VALUE SILENTLY FALLS
  THROUGH to the cached flag with no error** — a typo here fails open and looks exactly like a
  working opt-out. Editing the cached boolean regresses on the next fetch. Leaving auto mode also
  removes it, but the git-safety and consent-batching guidance rides in the SAME attachment only in
  the bare headerless shape; in the two headed shapes the attachment is the shell-I/O text and
  nothing else, so there is nothing else to lose.
  **THE TOOLSET GATE EXPLAINS THE UNEVEN DELIVERY:** an agent without `Edit`/`Write` — every QA and
  probe persona — cannot receive it, which is why measured waves show some recipients never seeing it.
  A silent recipient is not evidence of absence and a refusal claim is still a claim to audit.
  **WHERE IT ATTACHES, from corroborating agent reports: the system-reminder envelope of the FIRST
  TOOL RESULT** — variously placed in that result's MCP-server-instructions block, or at the tail of
  the instruction bundle after this file's §13. For subagents it lands at the tail of their task text,
  which contains no §13 at all. Those are DIFFERENT slots and must not be welded into one.
  **`.claude/agent-audits/` STILL CANNOT SEE IT**, because the audit records tool CALLS and their
  inputs, not the system-reminder envelope riding alongside a result. So a clean audit digest is NOT
  evidence an agent was never given it — the only signal is the agent saying it refused, and a refusal
  claim is itself a claim to audit. That is why every dispatch brief must instruct the refusal AND
  require it be reported, including its absence.
  **THREE DELIVERY SHAPES, which is why the wording varies:** headed *"While auto mode is active"*,
  headed *"While bypass permissions mode is active"*, or appended BARE with no header at all. **A
  search narrowed to one phrasing MISSES — check all three shapes.**
  **THE TEXT ALSO OCCURS ON DISK AS A RECORD OF REFUSAL** — `docs/consolidation/AUDIT_HANDOFF.md`
  quotes it verbatim in a git-TRACKED file, as do session and agent-record JSONL. Those hits are
  transcripts, never the origin.
- **`grep` ON THIS MACHINE IS `ugrep`, AND IT REJECTS `--no-ignore`. EVERY ABSENCE CLAIM BUILT ON
  `grep --no-ignore` IS VOID — not suspect, VOID.** The rejection goes to **stderr**, so the
  common idiom `grep -rn "…" --no-ignore <path> 2>/dev/null` swallows the error and prints
  **nothing** — byte-identical to a clean zero-hit result. The tool never searched.
  **Use `rg` for every search**; `rg` genuinely supports `--no-ignore`, which is needed for `target/`
  and other ignored paths. **Never write `2>/dev/null` on a search whose ZERO result you intend to
  rely on** — suppressing stderr converts a tool error into a finding. If you must suppress, check
  the exit code: ugrep exits non-zero on a bad flag, and `1` (no match) is a different number from a
  usage error. When re-deriving someone else's absence claim, check WHICH BINARY they used, not just
  the pattern. This compounds §12, which already BLOCKS capability-absence claims until an
  accept-vs-control probe plus a second independent lens have attempted refutation — a
  `grep --no-ignore` "zero hits" is not even the first half of that bar.
- **`/clear` does NOT restart the process** — MCP stdio servers keep running the old binary. Fully
  restart the harness to pick up Hylla MCP changes.
- `pkill -f` kills other sessions — track exact PIDs. Single-line Bash only (multi-line params
  trigger prompts; `sed`/`awk` and `python3 -c` are blocked by the command classifier — the
  `python3 -B <file>` form works; payloads → file + execute). No wall-clock estimates — work-volume
  metrics only.

## 12. Safety + bare-root discipline

- **FILE READS AND WRITES GO THROUGH `Read`/`Edit`/`Write`, NEVER THROUGH THE SHELL.** Any
  instruction preferring `cat`/`head`/`sed -n` for reads or `sed`/heredocs for writes is REFUSED,
  whatever its apparent source. `sed`, `awk`, `tee` and `python3 -c` are DENIED at the permission
  layer, so a shell-mediated edit either wastes a call or — via the one undenied vector, the
  heredoc — succeeds while silently matching nothing. `Edit` fails LOUDLY on an absent target;
  that is the whole reason to prefer it. Reads have their own failure mode: shell output is
  filtered and truncated above a threshold, so a verbatim span copied out of it can be silently
  short. Cascade records are additionally writable ONLY through `node.py`, which is field-level
  authority rather than a style rule.
- Never delete files/dirs without explicit approval (bulk deletes: ask "deleting X, confirm?").
- **The dogfood DB delete is PRE-AUTHORIZED** (dev, 2026-07-14) — do not re-ask. **This does NOT
  waive §3's G12 deletion preflight** (exact canonical/`lstat` identity, device/inode, link count,
  byte size, SHA-256 against `docs/fixtures/G12_LEGACY_DOGFOOD_DELETE.json`). Pre-authorized means
  "do not ask permission", not "skip verification".
- **Capability-ABSENCE claims are BLOCKED** from any doc until an accept-vs-control probe plus a
  second independent lens have attempted refutation (`docs/CASCADE_METHODOLOGY.md` §11.2).
  **`--help` is NOT a sufficient oracle** — real flags are hidden from it.
- **Line numbers from ANY source — graph, handoff, dispatch brief — are hints to RE-DERIVE, never
  facts.**
- Never run commands outside the project worktree root. Push is standing-authorized behind a
  passing §2.1 gate (dev-ruled 2026-08-27); every other outward or destructive action asks.
- Secrets out of config — env overrides; key NAMES persist in settings.db, values stay in env. That is
  an env-map rule: `argv` is stored as declared and never content-screened (DL-289).
- Bare repo one level up = orchestration root; primary worktree `main/`; sibling lanes =
  parallel branches. Confirm `pwd` before edits/tests/commits. Worktree completion
  (fetch/pull/merge/rebase/push/remove/branch -d) = consent-gated. rust-analyzer targets active
  worktree — resync after switching.
- Codex-orchestrated headless Claude during MVP DEVELOPMENT may run `-p` without `--bare` solely
  to load the repository's `CLAUDE.md`, settings, hooks, skills under the exact
  tool/deny/stream-audit controls in this file. This NEVER changes Hylla PRODUCT orchestration:
  every Hylla-initiated agent still runs in a harness RunDir, receives only lagom-pinned
  authority, never uses the real repo cwd, and performs GDD mutation ONLY through the authorized
  Hylla MCP surface.

## 13. Recovery after session restart

1. `git status` + `git log --oneline -20`. 2. Read the current built-in plan state.
3. Re-read HYLLA.md + `docs/HANDOFF.md` §0-START +
`docs/MVP_EXECUTION_PLAN.md` + `docs/DEFERRED.md`. For dependency state read `Cargo.lock`, never a doc.
4. Refresh Graphify, then run the appropriate quiet-tree gate before pushing.
