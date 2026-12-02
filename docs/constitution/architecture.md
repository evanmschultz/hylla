# Constitution detail — §1 what Hylla is (full text)

> Detail tier of the constitution, same authority.
> "this file" and "this section" below mean the constitution and its §1. Read the matching bullet
> before working on the subsystem it names.

Local-first knowledge-graph workbench: ingest code/docs/papers → versioned graph (embedded stock SQLite), enrich bottom-up w/ grounded summaries, map cross-domain concepts, serve grounded
context to AI agents over MCP; + agent-orchestration layer (workflows, fusion, audit) + Tauri
desktop app (terax fork). Users BYO harness + API keys; Hylla builds NO LLM infrastructure.
MVP supports Claude Code only (below).

> **THIS SECTION IS NORMATIVE ARCHITECTURE — WHAT HYLLA MUST BE. IT IS NOT A STATUS REPORT.**
> Where the implementation does not yet conform, that is a defect to fix, never a repeal.
> **NEVER cite this section as evidence that something is SHIPPED.**
> By the developer's ruling, a fact lives in exactly ONE file: ratified intent = the developer's answers on the board
> (the developer's latest answer on the board wins) · current state = git, the code graph and the board, never a prose file
> · process = THIS FILE (cascade is RETIRED and its docs > deleted). Never read conformance from this file: derive it from the code.
> This section STOPS SUMMARIZING RULINGS: it states the
> invariant and cites the DL. When a summary here and its DL entry disagree, **the DL entry wins
> and this file is the defect.**

Decided and load-bearing:

- **HYLLA HARDCODES NOTHING — IT ENFORCES DECLARATIONS AND FAILS LOUD. This is the first rule;
  everything below is subordinate to it.**
  **SCOPE: users declare prompts, workflows, harness/agent definitions and their
  taxonomies. Graph construction, the APIs and how declarations are ENFORCED are Hylla's own and
  fixed — where a choice decides graph quality we pick the best answer, never a user setting,  unless the developer ruled it declared: the community-detection edge weights stay declared.**
  No workflow, no fusion, no review process, no hook, no isolation policy, no taxonomy MAY be
  compiled in. **Users DECLARE; Hylla type-checks the declaration, runs it, ENFORCES that what was
  declared actually happened — and HARD-FAILS passing the real error UP, never hiding or papering
  over it.** Our own defaults ship as **downloadable, user-editable DEFINITIONS**, never as
  compiled-in behaviour. The analogy is a type-safe language: do nearly anything, but be told when
  you broke your OWN stated intention, or when something silent happened. This is SPEC INV-001.
  Within that scope, a compiled constant a user cannot override by declaration is a
  violation even when its VALUE is the one we want; inside it, the only exceptions
  are ones the developer has ruled fixed — today: a summary is ALWAYS embedded (below).
  **Calling an agent is JUST running a CLI command.** ONE `argv` list the user declares, with
  user-written placeholders Hylla substitutes (run dir, settings path, MCP config). Harnesses change
  fast, so nothing about them is compiled in — a new harness needs a definition, never a recompile.
  That is the intent, not an MVP deliverable or claim.
  **Isolation is NOT an exception**: per-agent settings/CLAUDE.md/MCP is the REQUIRED default
  workflow definition. Users run agents wherever they want; the shared-context
  problem only arises when agents share a directory. If a user wants a harness's built-in workflows,
  they keep them — THEY decide. Our defaults strip that bloat from spawned-agent context.
  **Lagom is dual-purpose AND cross-harness**: authority gating (narrow-only merge) plus per-agent
  settings/instruction TRANSLATION between harnesses (Claude Code ↔ Codex ↔ any grouping), with the
  translations themselves user-definable (the state of the translation half is derived from
  the code).
  **MVP IS CLAUDE CODE ONLY, PROVEN.** Codex and omp are out of MVP: no other harness is
  proven, supported or claimed before release. Hylla MUST ship no Codex or omp profile or deny  set, and their adapter code stays unused until the translation work decides what replaces it; whether the seeds are gone is state: read `crates/hylla-settings/seed/`. A compiled Claude Code conversion exists today. After
  MVP, users build the translation between harnesses themselves, and every hardcoded Claude Code
  conversion is removed. Until then, Claude Code's settings live in the shipped, user-editable
  default definition, never in a compiled rule that refuses a user's own settings. The direct,
  harness-free agent loop for workflows is after MVP.
  *Conformance to this rule is state: derive it from the code, never from this file.*
- **CODE INGEST IS LSP-FIRST, LEVEL-BUILT, ROOT-RELATIVE, BRANCH-TRUE AND SUMMARY-EMBEDDED (DL-345,
  DL-346, DL-348 items 1-10). THESE ARE THE FOUNDATION; EVERYTHING ELSE IN THE CORPUS STANDS ON
  THEM.** The model is the developer's own 2023 fenec/python_parser work and his 2025 PLAN.md
  (`d726cd0f`), given its vocabulary by Code-Craft / HCGS (Sounthiraraj et al., Cisco,
  arXiv:2504.08975) — credit both wherever the model is described. Read
  the developer's founding-ingest rulings on the board before touching ingest.
  (1) Cross-file edges, including `calls`, come from the LANGUAGE SERVER, with tree-sitter. **A code
  language whose server is not on the system is NOT ingested**: the typed error reaches the user
  naming the server and how to install it, and static resolution is NEVER a fallback. Code with no
  language server, and non-code formats (ebooks, PDF, docx), follow their own DECLARED rules. **A TEXT FILE HYLLA HAS NO PARSER FOR IS SPLIT AS PLAIN TEXT, AND THE REPORT NAMES IT**
  (the developer's ruling, board card "Common files 1", `869761ed-1257-4d50-8d89-094682600f8a`). The
  generic plain-text splitter cuts it at blank lines first, then at line breaks, inside the declared
  size, with zero overlap. The ingest report warns that the result is weaker and names every such
  file, and every such node is labelled `plain-text` with the splitter version and size. Nothing is
  silent. A switch on the call refuses such a file instead. **WHAT HYLLA STILL CANNOT TAKE REFUSES
  THE WHOLE INGEST, LOUDLY, BEFORE ANY WRITE:** code in a language the settings do not declare, code
  whose language server is missing (the refusal says which to install and to try again), and an
  EPUB or PDF with no reader bound. A file that is not text (not UTF-8) is not read, and the report
  names it. A private key, a certificate or a credential store is never read under any setting, and
  the report names it. It is known by its name on every route, and by its content only on the
  plain-text route, by a key on any line of the whole file. Files with a real structure get
  a real route, chosen by declared file rules and never by a model: lock files are dependency data,
  `.jsonl` splits one record per line. `.env` is never ingested. Beyond that, parsing is not user-configurable; prompts are — a parsable kind with no
  prompt-set body is a separate loud refusal the user fixes by declaring rules or ignoring files.
  Every ingest names an artifact TYPE and a prompt set, both required. (2) **LEVEL MEANS DEPENDENCY LEVEL, never nesting**: level 0 relies on no code defined
  inside the artifact (stdlib and third-party do not count), and level n is ALWAYS the artifact
  itself — the same for code, papers and ebooks. Code nodes are language units. **Whether a file gets
  a node follows the language:** a Python file is a module and gets one; a Go file does
  not, and its package (the containing directory) does; a Rust file gets one only where it is imported
  as a container. Containers are built as the language defines them.
  **A CONTAINER'S LEVEL IS 1 + THE HIGHEST LEVEL BELOW IT** — modules, packages, directories, and
  above them branch and artifact — and **LEVELS NEVER SCHEDULE ANYTHING**. A node summarises the moment its children and dependencies carry summaries, so a level-15
  node may run while a level-4 node is still going; the only ordering is "start at level 0 and
  proceed as each node is unblocked". A summary's context is the summaries of its IMMEDIATE children
  and dependencies plus its own raw content — never the whole chain below it.
  (3) **A change re-summarises everything above it**: a node whose dependency changed gets a new
  summary even when its own bytes did not, all the way up to the artifact. This is
  interim until the summary checker design is ruled and built. The
  checker will return a verdict, a confidence and evidence; a summary is reused only on a confident
  "still valid"; the policy is fully configurable in MVP and the shipped default regenerates. The
  current behaviour stays until then.  (4) Path ids are relative to the ARTIFACT root — a code base, a paper or an ebook — never absolute.
  (5) Ingest reads ONE DECLARED branch, default `main`, never an unverified
  directory. (6) **EMBEDDING UNITS ARE PER-LANGUAGE DECLARED RULES**: function-level
  units embed their CONTENT, containers (modules, crates, packages and above) embed ONLY their
  summary, a summary is always embedded, and statement-level nodes are graph-only.
  (7) **CONTENT IS STORED ONCE**: a higher node holds a specific edge to the content below it, and the
  full raw content is reproducible from the graph alone. (8) Vector search is EXACT
  by default and never silently under-returns; the approximate index is a declared, tested,
  benchmarked mode for large corpora. (9) Every retrieval claim is benchmarked
  against known-good baselines, including a graphify head-to-head (DL-348 item 9). (10) Foundation
  tests on a real sample artifact stay red until the founding behaviour exists, and no one may mark
  them done or skip them (DL-348 item 10). (11) Every agent uses Context7 as evidence (§8).
  **Only the developer defers or drops a ruled requirement, project-wide (DL-348 item 11);** any
  other deferral is void. *Broken if: any of clauses (1)-(10)
  above is not met.*
- **Provider-not-decider CORE (SPEC INV-004).** Core crates supply grounded
  graph context; skills return graph-group + findings + `suggested_next` + UNKNOWNS — NEVER
  verdicts. HARNESS LAYER (workflow engine, harness runner, fusion, audit) = separate crates ON
  TOP; provider purity = core-crate-boundary invariant, not repo-wide ban.
- **Skill = graph-pull/graph-nav primitive** (no `debrief` aliases). Wire `hylla_skill_run`/`hylla_skill_list`, crate `hylla-skill`, types
  `SkillDef`/`SkillResult`, CLI `hylla skill`. Skills traverse the static graph (tier-1 + tier-2
  nodes) to surface state + prevent-before-it-happens findings — never verdicts.
- **Concept mapping = cross-domain concept groups**: embeddings PREFILTER + LLM pairwise VERDICT
  (both, never slug-match) over ENFORCED bottom-up summaries grounded in ALL containment
  children. Graph-native exact sense identity: exact corpus `NodeId` authoritative; immutable slug
  = human/path key; legacy slug-derived IDs grandfathered; caller-stable UUIDv4 keys mint
  retry-safe opaque homonyms; zero/one/many lookup NEVER guesses; aliases, `expresses`, pure-refine
  plans target exact senses; MCP Auto/Exact/New returns canonical `sense_id`. Exact-ID
  `ConceptMutation` CAS substrate = global membership/alias inventory + same-transaction retirement
  guards. Atomic storage-backed refine lowering runs as a typed multi-scope concept transaction —
  **partial per-scope lowering is FORBIDDEN**. Per-model thresholds, never universal constants.
  *Unit sequencing (CS1, E7b, E7c, E8) is ruled by the developer, and its order of
  work is the board — including fresh-anchor production CAS, E7c's MCP ownership, and the bar that
  cross-artifact polysemous correctness may NOT be claimed until E8 lands.*
- **Summary enforcement**: `hylla_enrichment_context` + `hylla_submit_summary` +
  `hylla_enrichment_ready` (ready-NOW per-node feed, never level batches), containment-scoped
  child-completeness gate. Enrichment agent-driven by default (SPEC INV-095). **ALL summary and concept
  GENERATION, and doc-link edge work, runs on the direct OpenAI-compatible API route, with
  Hylla's graph tools in-process and nothing else by default, as the RECOMMENDED route. Claude Code
  stays available and is the route for GDD. MCP sampling
  is neither the default nor a fast path.** A declared summary checker replaces blanket
  re-summarising; its design is owed on its card. Conformance is
  state: derive it from the code.
- **Storage = ONE trait, ONE adapter. RULED: stock SQLite only.** Every Hylla database —
  corpus, settings, audit, work — runs on stock SQLite, and the conversion is complete before MVP:
  no libsql or Turso crate, type, name, SQL function or index kind remains. Everything the adapter
  does survives the move with the same port contract suite green: FTS5, exact and approximate
  vector search, temporal windows, CAS, validate-all-before-any-write apply, crash recovery. What
  replaces the libsql vector index is a planning decision, recorded with its licence, pin and
  evidence. **The engine in the tree today is state: read `Cargo.toml`.** Two bands, each with its own general
  write unit. **COMMITTED band:** `apply(ChangeSet)` — the only general committed-band write unit —
  plus `apply_cas` (typed guarded intents, incl. exact concept mutation CAS) and `promote_working`
  (GDD-commit atomic promotion: re-stamp closes + open committed + delete working residue in ONE
  txn). **GDD WORKING band — the CURRENT in-place mechanism, NOT the settled GDD design:**
  `advance_working` / `advance_working_set` take `Vec<WorkingSetOp>` and UPDATE working rows in
  place, with their own validate-all-before-any-write + CAS contract, and carry no per-edit history.
  GDD storage MUST serve the paired-copy model, and **the developer RULED that
  this band does NOT survive inside the copy: the edit clock becomes ordinary versioned close/insert on
  the copy, and `promote_working` is retired as GDD publication.** Its CAS validation and
  validate-all-before-any-write contract are KEPT and extracted; legacy decoding stays until migration
  completes. Everything else on the trait is a NARROW TYPED operation, never a general
  write unit.
  **Reads cursor-drained by default.** Explicit `limit` = truncation only, and truncation is ALWAYS
  REPORTED. Search tools = thin projections over storage search capability. Nebula seam guard: no
  caller assumes one engine's FTS5 or free-transaction semantics (SPEC INV-030). **Production corpus adapters MUST expose
  vector capability** (EMBEDDINGS REQUIRED, below): a vector-less adapter may satisfy the ABSTRACT
  storage seam, but ingest REJECTS it before mutation.
- **Versioning = REAL time-travel.** Window-closing in atomic `apply()`, typed temporal predicates
  (snapshot =/≤/≥/</>, version ranges, git-hash-range→ordinal; `as_of` = sugar), forward-only
  ingest, identity-triple upserts, persistent slug registry + rename alias edges.
  **Three-tier temporal model**: `Snapshot` = ingest-count i64 ≠ `Version` = release identity i64
  (semver decimal number `major*10^15 + minor*10^9 + patch`, limits major 9222, minor 999999, patch 999999999, fail-loud overflow, prerelease = label only;
  git-hash → first-parent ordinal per (artifact,branch), raw hash kept as provenance, fail-loud
  shallow clone). **Version, git and snapshot are three separate axes, each with its own top-level
  integer start and end on every node and edge; a mapping table alone does not meet this.** Final column names wait until the options are ruled. Branches:
  `ArtifactRef{artifact_id,branch}` mandatory non-empty; ONE db, branch = filterable — NEVER
  artifact-copy-per-branch.
  **`Snapshot`, `Version` and git hash are three different things:** a `Snapshot`
  is one local ingest or merge; a `Version` is the project's semver release, and many projects have
  none; a git hash is the commit, compared by first-parent ordinal. **Each is its own axis with its
  own top-level integer start and end on every node and edge, for fast `<`, `<=`, `>`, `>=`, `=`
  lookup, and an open end is effectively infinity.** A lookup table is not the design.
  **"AT VERSION X" OF CODE IS THE EARLIEST GIT HASH CARRYING X**; later hashes with X are drafts. A
  reconciliation tool keeps the version, git-hash and snapshot windows true against the bytes and
  git history.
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
  can neither exclude nor demote a retracted node. **A branch is a LINE OF DEVELOPMENT, not a source-control concept** —
  a book author runs parallel drafts of a chapter on branches, both real, neither a mistake — so the
  same-thing key is the `(artifact_id, branch)` PAIR.
  **TWO IDs on EVERY node AND EVERY edge**: a deterministic path-derived id, navigable and
  SHARED across versions of the same logical thing; plus a UUID unique to that version/snapshot RANGE,
  bound to its start and end. **REQUIRED, not a convenience** — **a node re-versions (new uuid)
  only when its own content changes.** When `a.b` consumes `y.z` and `y.z`
  re-versions, the edge between them CLOSES and a new edge opens; `a.b` keeps its
  version. A path id cannot express that: two versions of the edge share it by design. How a kept
  summary is tied to changed dependency context is designed on the summary card. Each
  row carries a version pair, a git pair and a snapshot pair (superseding the earlier single
  pair); final column names wait until the options are ruled.
  **This paragraph is the REQUIREMENT. Whether a given path conforms is state — derive it from the
  tree before relying on any temporal query, never from this file.**
- **Weighted graph**: `veracity` (durable external fact, DOI-keyed retraction sources, via
  `apply()`) ≠ `confidence` (provenance trust) ≠ `activation` (usage reinforce/decay, NON-versioned
  side-table, never through `apply()`). Rerank blends all three + a UCB exploration bonus.
  TrustRank propagation = eval-gated (`docs/DEFERRED.md` EG1).
  **Refutation FLAGS and BUBBLES; it NEVER force-recomputes.** A refuted node and its outgoing edges
  are marked, and the mark propagates TRANSITIVELY along ACTUAL dependency edges toward dependants —
  bounded by dependency, never by topological proximity. A dependant receives a review flag and a
  credibility reduction, never an automatic rewrite. **Which surfaces flag and bubble is state:
  derive it from `crates/hylla-ingest/src/refutation.rs` and its callers, never from this file.**
  `veracity` is a range-validated float in 0..1 on nodes and edges, and the retraction sync
  (Crossref/OpenAlex/Retraction-Watch) writes a FIXED THREE-VALUE map over retraction kinds —
  graded, not a boolean, and not to be simplified into one. Grading BEYOND that fixed map, declaration
  of its constants, and a community-legitimacy mechanism for who may refute are roadmap
  (`docs/DEFERRED.md` RM28, RM29). **Hylla claims no corpus-scale determination of scientific veracity
  and no literature-scale lookup**.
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
  is a named roadmap gap, never a scope boundary to defend.
  **GDD HAPPENS ON A COPY, NEVER ON LIVE STATE.** A GDD workspace is a new
  branch of the artifact holding a copy of its graph, PAIRED with the files — a git worktree on a
  matching branch in a temp dir for code, a temp dir of copies for non-code. **Agents act ONLY on the
  copy.** What shares a copy is the USER'S DECLARED grouping, never a compiled workflow concept.
  The database branch links to its parent, copy-on-write. **GDD
  agents have NO file or git tools**: the system edits files through bage, formats and lints them,
  builds edges from the language server and tree-sitter, and writes a new node per edit; summaries
  come from another agent.
  **Merge:** the user checks green → byte-verify structural ingest
  → fast-forward git merge through Hylla (conflicts loud, fixed with GDD) → enrichment of changed
  nodes, everything above them and their dependents (a dependant of a changed node re-summarises
  (DL-348 item 3); interim until the summary checker design is ruled
  and built) → promotion into the parent branch, replaced nodes' windows closing at merge →
  automatic cleanup. **A GDD merge never re-ingests.** Non-code merge fails loud if an original
  changed since the copy. Copy history retention is a DECLARED, DOCUMENTED setting.
  **⚠ THE MECHANISM BELOW IS WHAT SHIPS TODAY AND IT EDITS IN PLACE ON LIVE STATE — the defect the GDD-on-a-copy rule
  corrects. The developer RULED which parts survive: KEEP-PART. KEPT — bage integration and the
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
  the `GitOrdinal` release stamp**, and an explicit `--release-version` records `SemverDecimal`
  instead; pre-session rows close at (N+1)×SCALE, working residue deleted, ONE atomic apply);
  abandon = delete working rows + git restore; an unmapped git HEAD MUST fail loud with ZERO
  mutation (`GddToolError::UnmappedGitHead`), subject to documented orphan/external-HEAD residuals;
  PROACTIVE external-commit detection is roadmap RM16. **Contained-arm ambiguity MUST return a
  typed fail-loud error, never a silent close** (SPEC INV-179).
  **REQUIRED: ingest MUST REFUSE on any GDD working rows** — fail-loud report,
  zero mutation, NO auto-clean (reaffirmed until the copy ships); cleanup only
  under an explicit recorded override, committing inside the candidate-apply transaction (SPEC
  INV-077). **A read failure REFUSES too**: an unreadable band read as "no session" restores the
  destructive sweep through the back door. **Never use ingest as cleanup.** Conformance is state —
  derive it from the code, never from this file.
- **Workflows**: declarative **USER-DECLARED**-typed DAG skeleton (serde JSON, settings.db,
  FE-renderable, auto-triggers user-declared agent types) + rquickjs-sandboxed JS hooks
  (capability-scoped: injected hylla ops only; ops/memory/timeout caps). **Node PRIMITIVES**:
  `agent | parallel | pipeline | conditional | loop`. **Workflows OWE a declarable NON-AGENT COMMAND
  step — cleanup and similar — whose shape (a sixth primitive or a declared harness kind) is an open
  developer fork.** **`reduce` is NOT a `Node` variant** — it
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
  **AUTONOMY PRIMITIVES — THE ENGINE OWES THESE; THE DEFINITION OWES THE BEHAVIOUR.** The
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
  default definitions, never compiled enums (this supersedes the earlier closed-list ruling on closure only — the
  researched content survives as seed rows).** An undeclared name is refused LOUDLY, which is stronger
  than a closed list because it also refuses what a closed list never anticipated.
- **Harness runner + universal agent isolation (SPEC INV-200)**: EVERY agent Hylla launches —
  workflow, fusion, judge, AND hylla-internal enrichment/summary + concept-mapping — runs in its OWN
  short-lived isolated tmp dir w/ own settings.json + own lagom-gated MCP config — **the REQUIRED
  default workflow definition, which MUST be test-proven to harden.** Users declare otherwise if
  they want; Hylla enforces whatever was declared.
  **Lagom = DUAL purpose, and the two halves take DIFFERENT tools — do not conflate them:**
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
  users MAY declare other file/git surfaces and Hylla enforces + audits exactly what they declared**;
  ingest refuses uncommitted changes except Hylla-ignored files, before any write; `allow_dirty`
  is retired on every surface. ONLY the
  orchestrating consumer harness runs from project cwd — that is the CONSUMER's declaration, not
  Hylla policy. Enforcement-by-construction = the authority model. Real filesystem confinement
  requires the settings sandbox (`denyRead`/`denyWrite`, OS-enforced); a RunDir supplies a cwd and
  is NOT confinement on its own. Declaration = `argv[]` (user-written placeholders) + env · cwd ·
  config-seed · output-mode · timeout · api, persisted in settings.db.
  **SECRETS: a declared env VALUE MUST be REFUSED, never stored.** Key NAMES persist in settings.db;
  values are supplied at spawn time from the environment. **This is an ENV-MAP rule: `argv` is stored
  AS DECLARED and never content-screened, because an env value has somewhere better to live and an
  `argv` value does not.** Every write path MUST reject before
  serialization, naming the offending VARIABLES only, and the refusal MUST carry a permanent
  never-`#[ignore]`d on-disk CI lock. **Deserializers remain an exfiltration surface and parse
  boundaries outside `hylla-settings` are UNAUDITED.** Erase scope,
  conformance and the bounded residuals: derive from the code. **Env delivery of keys stands only
  until Valv ships:** then a key Valv holds reaches only the outgoing call, through
  Valv, and env delivery applies only to keys Valv does not hold.
- **VALV IS MVP, AND HYLLA'S MVP WAITS ON IT.** Valv is security, safety and traffic
  logging for audit; it is not a router. It is a crate inside Hylla's process, never
  a separate process. It is the only key holder: each key is stored once, agents see only a
  key's name and description, known keys are redacted from outgoing calls by default, and it is not
  a network or tool gate. Seeing an unredacted value takes biometrics, and each model call
  gets one audit record. Whether it is built is state: derive it from the code.
  Embeddings = own openai-compat adapter (user-configured); everything customizable.
- **Agent tool-call audit (SPEC INV-213, INV-214)**: every hylla-spawned agent's full tool-call stream
  → durable `audit.db` (its own db, distinct from corpus, settings and work), settable retention window,
  queryable per workflow/agent/run; ground truth for honesty checks. Rundir transcript promotes to
  audit.db on completion before GC.
- **Persistence split — FOUR databases**: corpus `hylla.db` + separate `settings.db` (settings,
  harness tuples, prompt templates, workflow defs) + `audit.db` (agent tool-call streams, below) +
  `work.db` (the WORK graph: runs, cards, comments, questions, answers, outcomes — its own file so no corpus query can return a work node), all in platform `app_data_dir`,
  resolved through hylla-config (sole path authority; `settings.db`, `audit.db` and `work.db` always
  under the data root, never moved by a corpus `storage.db_path` override); dev mode = `-dev` suffix
  via `cfg!(debug_assertions)` + `HYLLA_DATA_DIR` escape hatch.
- **Crash recovery universal**: GDD sessions = WAL + stale-seq detect → resume/abandon; structural
  ingest = batched writes + run journal → keep finished work, rerun only what failed; enrichment = per-node durable completion → ready
  feed re-emits ONLY incomplete nodes on restart (never re-spend tokens on done summaries).
  **All three legs are REQUIRED contracts; conformance per leg is derived from the code and each
  leg's executed restart proof.** Enrichment's completion is a PERSISTED NODE
  FIELD, not a side store: the ready predicate reads `node.enrichment` from the committed band, so a
  restart re-offers only unsummarized nodes. **A keyword grep is not a conformance oracle in either
  direction** — do not argue this leg's state from the presence OR absence of `durable`/`resume`.
- **Prompts fully customizable**: per node-TYPE × ACTION × **PROFILE** registered templates (NO
  generic fallback — missing type = fail-loud; a profile NEVER silently falls back to another
  profile's body), editable FE + orch MCP, persisted in settings.db. A PROFILE is a user-named set
  chosen at ingest — `math-books`, `chem-epub`, `rust-project` — with no fixed vocabulary.
  Node-type coverage is defined over the USER-DECLARED semantic kinds, never a compiled
  enum. Untrusted content fenced ⟪HYLLA_DATA⟫: the fence lives IN the template body where an editor
  will see it, carrying a short WHY, and the render path FAILS LOUD if a custom template
  interpolates untrusted content without it — editable and improvable, never loseable by omission.
  This reduces the injection surface; it does not close it, and nothing here claims otherwise.
- **SEVEN INVARIANTS**: NO SILENT CAPS · SEARCH-FIRST · AGENT-DRIVEN ENRICHMENT default ·
  PER-MODEL THRESHOLDS · GENERATED TOOL DOCS (SPEC INV-003, INV-124, INV-095, INV-116, INV-141, in
  that order) · **ENFORCE-THE-DECLARATION** —
  Hylla hardcodes no workflow/fusion/review/hook/isolation/taxonomy policy; it enforces what the
  user declared and hard-fails, surfacing the real error, when it cannot — · **EMBEDDINGS ALWAYS**
  (outside an explicitly declared, LABELLED structural-only ingest; a summary is
  embedded whenever one exists; the embedding runs after the write, never before it answers, and
  the item is keyword-only and loudly "embedding pending" until it lands).
- **EMBEDDINGS ARE SIZED SO SEARCH WORKS AND NOTHING IS LOST.** Content splits by a
  USER-DECLARED size in CHARACTERS, set in settings.db through BOTH Tauri and MCP, globally AND per
  ingest — never a compiled limit. A size the embedding model cannot take is a LOUD failure, never a
  clamp. An oversized unit splits into NEW nodes carrying the same deterministic path id enumerated
  `_N`; the split size IS node parsing size, so edges attach to those nodes. **WHAT CODE EMBEDS FOLLOWS
  THE LANGUAGE'S DECLARED UNIT RULE: a FUNCTION-LEVEL unit embeds its CONTENT, and its
  SUMMARY once one exists; a CONTAINER (module, crate, package and above) embeds ONLY its summary;
  statement-level nodes embed nothing. In ENRICHMENT mode (no summaries by declaration) a function-level
  unit embeds its content; a CONTAINER with no summary yet publishes its structure now, with no vector
  and a loud "summary pending" status, and never embeds its children's raw text.
  STRUCTURAL mode embeds nothing and says so. A container
  reaching the embedding path in a mode that promised it a summary, and carrying none, HARD-FAILS
  naming the node — never degrades, never generates a summary inside ingest. NON-CODE content
  embeds each chunk's CONTENT AND its SUMMARY when one exists. A SUMMARY IS ALWAYS EMBEDDED — a
  deliberate, developer-ruled fixed rule.** No eligible byte may be absent from
  every node. **Structural-only ingest is an MVP mode only when honestly LABELLED**: nodes and artifact
  metadata state that embeddings and summaries are absent, and docs and tool docstrings say so.
- **EVERY ROW IN EVERY HYLLA DATABASE CARRIES A UUID; code and content nodes also carry a deterministic
  path id.**
- **EMBEDDINGS REQUIRED is a GRAPH-VALIDITY invariant, NOT a hardcoded provider/model/workflow
  policy.** The distinction is load-bearing and must stay explicit, because the first rule
  makes HARDCODES-NOTHING supreme. Every production corpus adapter MUST expose vector capability.
  **Users declare provider, model, dimension, guards, and fallback; Hylla chooses NONE of them.** On
  every EMBEDDING-ENABLED ingest a MISSING declaration is invalid input, rejected BEFORE publication;
  an explicitly declared structural-only ingest instead MUST label its nodes and artifact metadata as
  carrying no embeddings and no summaries. Outside that labelled mode, an oversized
  unit SPLITS losslessly into `_N` nodes rather than being rejected, code embeds by
  declared mode and the language's declared unit rule (DL-328, DL-348 item 6) and non-code chunks embed content and their summary when one exists, and an embedding-enabled ingest
  containing eligible content MUST HARD-FAIL rather than publish a wholly vector-less result. **The
  one exception is a declared, loud user override (amending the hard-fail rule):** it publishes
  the ingest labelled limited, and every search on it says so. Without that override, the hard-fail rule stands.
  **Contentless nodes and zero-eligible ingests may legitimately produce zero embedding rows** — the
  invariant is about eligible content, never a raw row count.
  **WHY:** vector search IS the differentiator — graphify cannot do vector search at all, so parity
  is the FLOOR and embeddings are how we pass it; and the embeddings PREFILTER is load-bearing for
  concept mapping (SPEC INV-122: prefilter AND LLM verdict, never slug-match alone).
  *Broken if: an embedding-enabled ingest containing ELIGIBLE content that publishes a node with
  no embedding, unless a declared override published it labelled limited; a limited
  ingest that is unlabelled, or a search on it that does not say so; an embedding-enabled surface accepting a missing embedding declaration; a
  structural-only graph whose nodes or artifact metadata do not state the absence of embeddings and
  summaries; Hylla selecting a provider, model, or dimension the user did not declare.*
  **VERIFY BY READING ROWS, never a success report** — and never with the external `sqlite3`
  binary's `count(*)` on `node_embeddings` (the measured hazard and the exact probe rule: `k` MUST exceed the expected row count).
  **WHEN EMBEDDINGS FAIL, THEY FAIL LOUDLY AND THE PROCESS STOPS (dev-ruled 2026-09-10).** There is no
  "continue without", no silent degrade, and no quiet retry forever. Embeddings come from an
  openai-compat HTTP endpoint the USER declares, however near or far that endpoint is, so a provider
  that hangs or errors is an ordinary condition and must surface as one. **A HANG IS A SILENT FAILURE
  AND IS THEREFORE THE WORST CASE**, which is why `BoundedEmbedder` is a TYPE-LEVEL PROOF that
  `timeout` + `connect_timeout` were set: an embedder that cannot be constructed untimed cannot hang
  unbounded. **Any hole in that proof — a constructor that skips the timeout, however feature-gated —
  is a defect against this rule, not a convenience.** A test that wants speed takes a SHORT timeout,
  never no timeout.
  **EMBEDDING WORK USES DECLARED, BOUNDED, CANCELLABLE CONCURRENCY.**
  Content embeddings start as soon as structural ingest succeeds, limited only by the provider. Work
  backs off only on real pressure from the provider, the system (file handles, timeouts) or the
  language servers. No default number or back-off algorithm is ruled; both are declarations.
  **`hylla serve` always starts**; a feature that needs embeddings refuses loudly, with the typed
  error, when it is used. **Search keeps working** on what succeeded (keyword matches and
  the embeddings that did succeed) and warns plainly about what it cannot cover.
  **ORDERED FALLBACK ENDPOINTS ARE ROADMAP, NOT MVP** (`docs/DEFERRED.md`): a declared secondary or
  tertiary endpoint to try when the first is exhausted is the user's choice to declare, like the
  provider and model. Failing loudly is what makes that safe to add: a system that stops at the
  boundary can grow a declared fallback in front of the stop. *Broken if: an embedding failure that
  does not stop the process; an `Embedder` reachable in any build without a timeout bound; embedding
  work that is unbounded or cannot be cancelled; the server failing to start for a missing embedding
  declaration.*
- **Embeddings guard + tiering + usage skills**: per-model `max_input_tokens` pre-flight
  guard, a typed per-item over-cap outcome, batch isolates offender, reported (never silent) fallback —
  for CONTENT the answer is SPLIT into `_N` nodes, and rejecting or aborting an
  oversized content unit is a defect, never a successful outcome; a model-capacity failure is loud
  (SPEC DES-120); node-split op user+orch-decidable, FE + orch MCP
  only (SPEC INV-085); per-algo model + reasoning-effort tiering keys editable FE + orch MCP, gated agent
  MCP config-mutation-free (SPEC INV-144); Hylla MUST ship harness usage skills — agent-protocol skill
  seeded into every spawned RunDir + user onboarding skill, tool docs from generated registry
  (SPEC DES-151, INV-141). Contributors BYO embeddings (no bundled default, fail-loud unset).
- **Trust boundary**: TWO surfaces, distinct rules.
  (1) **Ingestion** — **MVP INGESTION RUNS CODE, ASSUMES ITS INPUT IS TRUSTED, AND BUILDS NO TRUST
  MACHINERY (superseding the earlier never-execute clause).** LSP-assisted ingest is MVP and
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
  legitimate wanted features. Verify-stage discipline: agents do NOT hunt untrusted-repo exec vulns on
  GDD paths (trusted by definition); they DO hunt them on ingest/static-analysis/PDF surfaces.
  pdfium hostile-PDF class: a pure-Rust pre-parse gate is MVP; only the subprocess+OS-sandbox
  worker is roadmap (RM22; SPEC DES-171).
  (3) **EVERYTHING THAT COULD CARRY MALWARE ASKS "DO YOU TRUST THIS SOURCE?" FIRST** —
  ingesting, and opening a file to view it: approve or deny, an expandable why, and an invitation to
  help make it safe. Sandboxing stays roadmap; the prompt is the MVP answer, and it amends "no trust
  machinery" and "no ingest-side trust gate" in (1).
- **Comms/metrics rigor**: all outward docs/claims = paper posture — only what we've DONE,
  reproducible methodology (record method + data for every published metric), acknowledged gaps, no
  grand claims; GDD harness-drift caveat stated where relevant.
- **Vulnerability = cross-surface JOIN** of SARIF findings (OSV-Scanner/govulncheck/zizmor/
  hadolint/Trivy), not re-detection.
- Open quality questions tracked in `docs/DEFERRED.md` — deferred ≠ forgotten.
