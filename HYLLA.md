# HYLLA.md — the constitution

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
> against it. `docs/PLATFORM_VISION.md:200-202` is PROTECTED — do not edit.
>
> `AGENTS.md` was DELETED 2026-08-04 (developer decision); do not recreate it. `CLAUDE.md` in
> both bare root and `main/` = POINTER to this file, carries no independent rules. Any other
> document contradicting this one on EXECUTION loses.
> Read-first set: `docs/HANDOFF.md` **§0-STOP FIRST** (the 2026-08-09 sweep mandate — it SUSPENDS
> §0-NOW's dispatch instructions until the claim re-verification is signed off), then §0-NOW
> (pending-chain sequencing, read as PROPOSED not ACTIVE while §0-STOP stands) ·
> `docs/MVP_EXECUTION_PLAN.md` (unit specs/tracks; wave framing superseded by handoff groups) ·
> `docs/PLATFORM_VISION.md` (ratified rulings) · `docs/DEFERRED.md` (everything postponed +
> why) · `docs/DEPENDENCIES.md` (verified pins).
> `docs/archive/` is HISTORICAL — never cite it as current state (DL-203).

## 1. What Hylla is

Local-first knowledge-graph workbench: ingest code/docs/papers → versioned graph (embedded
libsql), enrich bottom-up w/ grounded summaries, map cross-domain concepts, serve grounded
context to AI agents over MCP; + agent-orchestration layer (workflows, fusion, audit) + Tauri
desktop app (terax fork). Users BYO harness (Claude Code, Codex, omp, …) + API keys; Hylla
builds NO LLM infrastructure.

Decided, load-bearing every wave:

- **HYLLA HARDCODES NOTHING — IT ENFORCES DECLARATIONS AND FAILS LOUD. This is the first rule;
  everything below is subordinate to it.**
  **⚠ GOVERNING CONTRACT — THE CURRENT IMPLEMENTATION DOES NOT YET CONFORM.** This states what
  Hylla MUST be, not what it is. Still compiled in today and each a pending defect: closed
  `HarnessKind` (`adapters/mod.rs`) · split `prefix/cmd/headless_cmd/args` (`profile.rs`) ·
  default-profile CONSTRUCTORS rather than files (`defaults.rs`) · closed `Node` enum with
  `deny_unknown_fields` carrying `Judge`/`Fusion` (`hylla-workflow/def.rs`) · closed `HookKind`
  (`hooks.rs:71-77`, three variants) · closed 14-value MAST `FailureMode` (`audit_agent.rs:92`).
  **FURTHER COMPILED POLICY, added 2026-08-09 — the list above was NARROWER than the record
  (DL-196), and per this file's own header that makes THIS FILE the defect:**
  · a SECOND compiled default-profile constructor set at `hylla-settings/src/harness.rs:382
  default_profiles()` (seeded `:249`), distinct from the `defaults.rs` one already named
  · **`HookLimits` sandbox caps are unreachable by declaration** (`hylla-workflow/hooks.rs:124-131`
  — 8 MiB / 256 KiB / 5M ops / 1 MiB / 1 s): the struct derives no `Serialize`/`Deserialize`,
  `def.rs` never mentions it, and `engine.rs:1084` hardcodes `HookLimits::default()`, so the
  `hooks.rs:95-97` docstring "callers tune per workflow" is FALSE
  · **paper-chunk bounds unreachable by declaration** (`hylla-ingest/src/builder/chunk.rs:59-67`,
  500/1000 chars): hylla-config has ZERO `doc.chunk.*` keys and `DocLoadBuilder::with_params`
  (`docload.rs:113`) has zero production callers
  · **PDF gate caps resolve and are then discarded**: `hylla-config::resolve_pdf_gate_caps` has zero
  production callers and the sole real call site `hylla-doc/src/loader.rs:165` passes
  `PdfGateCaps::default()` — a user's declared cap is silently replaced by the compiled constant
  · `DEFAULT_DENY_TOOLS` in both adapters (DL-197)
  · **`MAX_NESTING = 3` (`hylla-workflow/src/validate.rs:20`) REJECTS a user-declared workflow**
  four levels deep, with no config key, no serde field and no override — a compiled limit on what a
  user may DECLARE, which is the first rule's exact prohibition
  · `hylla-audit` retention: `DEFAULT_RETENTION_DAYS = 30` is caller-supplied with no hylla-config
  key, so §1's "settable retention window" is settable only by an API with no production caller
  · per-model thresholds reach `ThresholdTable::from_toml` ONLY as a raw `thresholds_toml` string
  over the MCP wire (`hylla-mcp/src/tools/concepts.rs:391,769`) — no file layer, no env layer, no
  provenance, so hylla-config is not the sole config reader on that path.
  **`fusion/mod.rs:49 DEFAULT_EVIDENCE_BYTES` — serde-derivability is NOT reachability.**
  `FusionConfig` derives `Serialize`/`Deserialize` with `#[serde(default)]`, so the value is
  *representable* in a definition — but NO definition asset exists and `fusion::fuse` has zero
  production callers, so nothing ever loads a user-supplied `FusionConfig`. It is unreachable by
  declaration today, exactly like the three above. Truncation being LOGGED is the only thing that
  keeps it out of the silent-coercion class.
  **Cite this bullet as the contract to build toward; NEVER as evidence of shipped behaviour.**
  No workflow, no fusion, no review process, no hook, no
  isolation policy, no taxonomy MAY be compiled in. **Users DECLARE; Hylla type-checks the declaration,
  runs it, ENFORCES that what was declared actually happened — and HARD-FAILS passing the real
  error UP, never hiding or papering over it.** Our own defaults ship as **downloadable,
  user-editable DEFINITIONS**, never as compiled-in behaviour. The analogy is a type-safe language:
  do nearly anything, but be told when you broke your OWN stated intention, or when something
  silent happened. This is SPEC §1.1.4 *primitives-not-policy* generalized from agent kinds to
  workflow/fusion/hook/isolation/taxonomy kinds.
  **Calling an agent is JUST running a CLI command.** ONE `argv` list the user declares, with
  user-written placeholders Hylla substitutes (run dir, settings path, MCP config). Harnesses change
  fast, so nothing about them is compiled in — a new harness needs a definition, never a recompile.
  **Isolation is NOT an exception**: per-agent settings/CLAUDE.md/MCP is our shipped DEFAULT
  workflow, tested to prove it hardens. Users run agents wherever they want; the shared-context
  problem only arises when agents share a directory. If a user wants a harness's built-in workflows,
  they keep them — THEY decide. Our defaults strip that bloat from spawned-agent context, and we
  suggest the same to anyone running Hylla with their own orchestrator.
  **Lagom is dual-purpose AND cross-harness**: authority gating (narrow-only merge) plus per-agent
  settings/instruction TRANSLATION between harnesses (Claude Code ↔ Codex ↔ any grouping), with the
  translations themselves user-definable. The gating half exists; **the translation half is not
  built** and is a named unit.

- **Provider-not-decider CORE (SPEC §1.1.20, amended 2026-07-12).** Core crates supply grounded
  graph context; skills return graph-group + findings + `suggested_next` + UNKNOWNS — NEVER
  verdicts. HARNESS LAYER (workflow engine, harness runner, fusion, audit) = separate crates ON
  TOP; provider purity = core-crate-boundary invariant, not repo-wide ban.
- **Skill = graph-pull/graph-nav primitive** (ratified 2026-07-13 DL-45; old "debrief" coinage
  DROPPED, clean break, no aliases). Wire `hylla_skill_run`/`hylla_skill_list`, crate
  `hylla-skill`, types `SkillDef`/`SkillResult`, CLI `hylla skill`. Skills traverse static graph
  (tier-1 + tier-2 nodes, §6.2) to surface state + prevent-before-it-happens findings (e.g.
  resource opened, never released) — never verdicts.
- **Concept mapping = cross-domain concept groups**: embeddings PREFILTER + LLM pairwise VERDICT
  (both, never slug-match) over ENFORCED bottom-up summaries grounded in ALL containment
  children. Graph-native exact sense identity (CS1): exact corpus `NodeId` authoritative;
  immutable slug = human/path key; legacy slug-derived IDs grandfathered; caller-stable UUIDv4
  keys mint retry-safe opaque homonyms; zero/one/many lookup NEVER guesses; aliases, `expresses`,
  pure-refine plans target exact senses; MCP Auto/Exact/New returns canonical `sense_id`.
  Exact-ID `ConceptMutation` CAS substrate (E7b-1) = global membership/alias inventory +
  same-transaction retirement guards; production submit membership routes through fresh-anchor
  CAS (E7b-2A). E7b-2B owns atomic storage-backed refine lowering via developer-approved typed
  multi-scope concept transaction — partial per-scope lowering FORBIDDEN. E7c owns MCP. E8 owns
  the still slug-reconstructing analogy prefilter/verdict/link path; cross-artifact polysemous
  correctness may NOT be claimed until E8 lands. Per-model thresholds, never universal constants.
- **Summary enforcement**: `hylla_enrichment_context` + `hylla_submit_summary` +
  `hylla_enrichment_ready` (ready-NOW per-node feed, never level batches), containment-scoped
  child-completeness gate. Enrichment agent-driven by default (§1.1.24).
  **MCP SAMPLING DESCRIBES NOTHING — corrected 2026-08-09 per DL-193.** The former "MCP sampling =
  optional fast path only" implied a shipped alternate path; `rg 'sampling|create_message|
  CreateMessageRequest' --type rust crates/` returns **empty, repo-wide**. DL-193 rules that ALL
  summary and concept GENERATION runs as spawned harness agents (OAuth) and that `ChatModel` is NOT
  the generation path — so sampling is neither the default NOR a shipped fast path.
- **Storage = ONE trait, ONE adapter: embedded libsql.** Single atomic `apply(ChangeSet)`.
  **COMMITTED-BAND write entrypoints** = `apply` + `apply_cas` (typed guarded intents, incl. exact
  concept mutation CAS) + `promote_working` (GDD-commit atomic promotion primitive — re-stamp closes
  + open committed + delete working residue in ONE txn; Track V unit V3), with **ChangeSet the only
  general committed-band write unit**.
  **THE GDD WORKING BAND HAS ITS OWN SET, and this list is not exhaustive of the trait:** `Storage`
  ships **19 mutating methods**, and `advance_working` / `advance_working_set` write `nodes`/`edges`
  rows DIRECTLY (`advance.rs:654,737,1144,1197`) via a SECOND general write unit,
  `Vec<WorkingSetOp>` (`traits.rs:765,1998`), with its own validate-all-before-any-write + CAS
  contract (`traits.rs:1969-1976`). That is deliberate — working rows are UPDATEd in place per the
  GDD bullet — but any claim of "three entrypoints, one write unit" is false. The remaining mutators
  (`upsert_artifact`, `delete_artifact`, the ingest-candidate trio, `advance_artifact_latest_version`,
  `record_snapshot_version`, `record_external_facts`, `record_doi_binding`, `record_activation`,
  `reconcile_working_band`, `abandon_working_band`, `VectorIndex::apply_embedding_outcomes`) are
  narrow typed operations, not general write units.
  **Reads cursor-drained by default — EXCEPT `search`**, which has neither a caller `limit` nor a
  cursor (`SearchQuery`, `hylla-model/src/search_types.rs:44-69`) and is capped at
  `DEFAULT_SEARCH_LIMIT = 20` (`hylla-storage-libsql/src/search.rs:110`). Truncation IS reported, so
  NO-SILENT-CAPS holds, but hit 21 is structurally unreachable. Explicit `limit` = only truncation,
  always reported. Search tools =
  thin projections over storage search capability. Nebula seam guard: no caller assumes
  libsql-FTS5/free-transaction semantics. **Production corpus adapters MUST expose vector
  capability** (EMBEDDINGS REQUIRED, below): a vector-less adapter may satisfy the ABSTRACT storage
  seam, but ingest REJECTS it before mutation — the old "tolerate vector-less adapters" phrasing is
  superseded and applied only to the seam, never to a shipped corpus.
- **Versioning = REAL time-travel** — **WITH TWO MEASURED CARVE-OUTS THAT MUST BE STATED HERE
  (added 2026-08-09; their absence from §1 was itself a defect).**
  **(a) VECTOR SEARCH IS HEAD-ONLY.** `top_k` (`hylla-storage/src/traits.rs:2338`) takes no temporal
  predicate; vector time-travel is ABSENT. §10's `hylla-storage` cell admitted this and §1 did not.
  **(b) DELETION DETECTION IS BROKEN, AND FOR DOCUMENTS EVICTION NEVER WORKS AT ALL.**
  A vanished file's nodes+edges stay `version_end IS NULL` at HEAD forever and the CLI exits 0
  (DL-198): `pipeline.rs:1027 evict_file_paths.push(path)` sits INSIDE the `FileWork::Built` arm, so
  an unwalked file is never listed. **WORSE, executed-probe 2026-08-09:** `apply.rs:1615`'s predicate
  is `AND file_path = ?4`, `file_path` derives from `node.core.locator` (`apply.rs:2961`), and EVERY
  doc node is minted `locator: None` BY DESIGN (`builder/docload.rs:205` `doc.Doc`, `:230` `doc.Page`,
  `builder/chunk.rs:316` `doc.Chunk`; SPEC §6.6 `Position == nil`) — so eviction matches ZERO rows
  for 100% of doc nodes **even when the file IS walked and IS correctly listed**. Measured: replacing
  a 110-page PDF with a 27-page one left 171 nodes + 87 edges stranded open; the graph reports the
  27-page PDF as 110 pages at HEAD. Deletion needs a file to vanish; **re-chunk strands on every
  ordinary content edit.** Until both are fixed, "REAL time-travel" describes the DESIGN, and any
  HEAD query over a corpus that has ever seen a delete or an edit is UNSOUND.
  Mechanism, as designed: window-closing in atomic `apply()`, typed temporal
  predicates (snapshot =/&lt;=/&gt;=/&lt;/&gt;, version ranges, git-hash-range→ordinal; `as_of` = sugar —
  was `as_of_version`), forward-only ingest, identity-triple upserts, persistent slug registry +
  rename alias edges. **Three-tier temporal model (ratified 2026-07-13)**: `Snapshot` =
  ingest-count i64 (old code `Version` renamed) ≠ `Version` = release identity i64 (semver
  bit-pack `major<<42|minor<<21|patch`, fail-loud overflow, prerelease = label only; git-hash →
  first-parent ordinal per (artifact,branch), raw hash kept as provenance, fail-loud shallow
  clone) + persisted snapshot↔version mapping table. Branches: `ArtifactRef{artifact_id,branch}`
  mandatory non-empty; ONE db, branch = filterable — NEVER artifact-copy-per-branch.
- **Weighted graph (ratified 2026-07-12)**: `veracity` (durable external fact, DOI-keyed
  retraction sources, via `apply()`) ≠ `confidence` (provenance trust) ≠ `activation` (usage
  reinforce/decay, NON-versioned side-table, never through `apply()`). Rerank blends all three +
  UCB exploration bonus. TrustRank propagation = eval-gated (DEFERRED.md EG1).
- **GDD edit leg ships in slice one**: file-first two-phase dual-write coordinator,
  region-anchored edits, xxHash64 anchor contract vs bage. **Product goal: agents edit through
  Hylla's bage-based GDD tools, never their built-in file tools.** GDD working states = scaled
  i64 snapshots (`N*SCALE+seq`, SCALE~10^6; committed = integer×SCALE); working rows UPDATEd in
  place (no per-edit history); CAS/ABA = advancing seq + region_hash; promotion =
  `hylla_gdd_commit` MCP tool (MVP — git commit runs THROUGH Hylla; **GDD promotion records
  git-hash PROVENANCE ONLY — the INGEST path records the `GitOrdinal` release stamp**, and an
  explicit `--release-version` records `SemverBitpack` instead; pre-session rows close at
  (N+1)×SCALE, working residue deleted, ONE atomic apply); abandon = delete working rows + git
  restore; **PROACTIVE external-commit detection = roadmap (RM16); REACTIVE commit-leg detection
  SHIPS** (`GddToolError::UnmappedGitHead`, zero-mutation, test-locked) subject to documented
  orphan/external-HEAD residuals; ingest = reconcile path (stranded working rows → fail-loud
  report + auto-clean). Per-edit integer minting =
  superseded BUG (gdd.rs next_version); Phase A interim until G6/G9: live-graph edit leg,
  contained-arm ambiguity = typed fail-loud error.
- **Workflows**: declarative **USER-DECLARED**-typed DAG skeleton (serde JSON, settings.db,
  FE-renderable, auto-triggers user-declared agent types) + rquickjs-sandboxed JS hooks
  (capability-scoped: injected hylla ops only; ops/memory/timeout caps). **Node PRIMITIVES**:
  `agent | parallel | pipeline | conditional | loop`. **`reduce` IS NOT AND HAS NEVER BEEN A `Node`
  VARIANT** (corrected 2026-08-08 — this list previously claimed it): `def.rs` ships SEVEN variants,
  test-locked by `schema_node_kind_enumerates_seven_variants`, and `Reduce` exists only as a
  `HookKind`. **`judge` and `fusion` are NOT
  primitives** — they MUST become shipped workflow DEFINITIONS composed from those primitives,
  exactly as a user composes their own, so that adding a composite needs no recompile.
  **⚠ THAT IS THE TARGET, NOT THE STATE — corrected 2026-08-09.** Today they ARE compiled variants:
  `hylla-workflow/def.rs:114 Judge {`, `:122 Fusion {`, matched at `engine.rs:960/964`, with ZERO
  definition assets anywhere in `packaging/` or `hylla-settings`. DL-196 refuted this claim where
  §10 stated it; the §10 row was corrected and THIS sentence — the source of the claim — was left
  standing. Both now say the same thing.
  **Hook kinds MUST likewise be an OPEN registry supplied by the definition, and are NOT one today:**
  `hylla-workflow/hooks.rs:71-77` ships `pub enum HookKind { Predicate, FanOut, Reduce }` — closed,
  three variants, consistent with the pending-defect list above and NOT with the former "OPEN
  registry" wording.
  **Fusion = both paths user-selectable (naive judge-compose + bage unit-level); full
  customizability, lock-in nothing — users can design their own fusion/judge compositions**
  (`docs/PLATFORM_VISION.md:200-202`). Per-agent contribution % logged (generic audit substrate,
  independent of whether anyone fuses). End-of-workflow audit agent classifies against the
  DECLARED failure taxonomy; MAST is our default taxonomy and MUST ship as a user-replaceable
  DEFINITION — **it does not today**: `audit_agent.rs:92 pub enum FailureMode` is a compiled
  14-value enum with no definition asset (corrected 2026-08-09; the former "ships as … definition"
  was present-tense false and contradicted the pending-defect list above).
  **The FE is a viewer/editor over definitions — never a second workflow engine.**
- **Harness runner + universal agent isolation (ratified; SPEC §1.1.30, §14.1)**: EVERY agent
  Hylla launches — workflow, fusion, judge, AND hylla-internal enrichment/summary +
  concept-mapping — runs in its OWN short-lived isolated tmp dir w/ own settings.json + own
  lagom-gated MCP config — **our shipped DEFAULT workflow definition, which we test to prove it
  hardens.** Users declare otherwise if they want; Hylla enforces whatever was declared.
  **NOT YET TRUE, do not cite as evidence:** zero parent inheritance. The adapter routes generated
  settings/MCP + a RunDir cwd, but `--settings` loads ADDITIONAL settings so omitted keys still
  inherit. Unproven until the isolation canary is green. **Lagom = DUAL purpose**: context minimality
  (everything the agent needs) AND authority gating (structurally nothing more, READS included);
  minting policies right IS the authority model — policies pin branch + snapshot/version bounds
  as fixed tool args → agents structurally cannot read OR write other branches. Internal agents
  reach code ONLY via gated GDD MCP — never a real-project `cwd` (`cwd` = RunDir-relative only;
  cwd-escape designed out); **agent tool authority — CORRECTED 2026-08-09 by DL-197; the previous
  wording ("a tight ALLOWLIST, never a denylist") was WRONG and forbade a shipped behaviour the
  developer explicitly requires.** Lagom is DUAL purpose and the two halves take different tools:
  **(1) CONTEXT MINIMALITY — a DENYLIST is CORRECT, WANTED, and SHIPPED.** Keeping builtin file and
  shell tools out of an agent's advertised tool set keeps them out of its CONTEXT WINDOW, which is
  the point. **EXACT SHIPPED CONTENTS, re-derived 2026-08-09 — do not paraphrase them:**
  `adapters/claude.rs:38` `DEFAULT_DENY_TOOLS: [&str; 5] = ["Bash", "Read", "Edit", "Write",
  "NotebookEdit"]`, stamped at `:88`; `adapters/omp.rs:60` `[&str; 12]` = `bash, edit, write,
  ast_edit, memory_edit, eval, browser, task, generate_image, github, debug, checkpoint`.
  **`workflow` is in NEITHER list.** An earlier version of this paragraph enumerated it as denied —
  that was WRONG: `workflow` was the developer's MOTIVATING EXAMPLE of a tool worth keeping out of a
  harness agent's context, and the example was mistaken for shipped state. It remains a wanted
  addition, not a shipped one.
  **AND THE CONTEXT-MINIMALITY PROPERTY DOES NOT HOLD ON omp** (`adapters/omp.rs:52-58`): omp's
  denied tools **STAY ADVERTISED** to the model and fail closed at the approval gate, so on that
  adapter the denylist buys authority-gating-by-refusal and buys NOTHING for context. Only the
  claude adapter actually removes them from the advertised set.
  **(2) AUTHORITY GATING — deny-by-name is NOT a capability boundary (measured bypass). That finding
  STANDS and is NOT repealed.** The boundary is the lagom seal plus pinned-argument policy; a
  denylist must never be presented as it.
  **⚠ STILL A PENDING DEFECT (DL-196/DL-197): the deny defaults are COMPILED CONSTANTS.**
  `git ls-tree -r | rg '(workflow|definitions)'` finds no definition asset. Wanted behaviour does not
  excuse a compiled-in policy — it must ship as a user-editable DEFINITION.
  Hylla enforces whatever the user declared, failing loud when it cannot. Per-adapter reality: omp
  has NO structural tool-removal surface — its denied tools STAY ADVERTISED and fail closed at the
  approval gate (`adapters/omp.rs:52-54`), so a removal declaration is unenforceable there and MUST
  fail loud rather than pretend. Default profile: GDD MCP =
  only file surface, `hylla_gdd_commit` = only commit surface — **a shipped DEFAULT declaration, NOT
  mandatory policy: users MAY declare other file/git surfaces and Hylla enforces + audits exactly
  what they declared (DL-160)**; dirty-git-tree ingest = typed
  reject default + explicit `allow_dirty`. ONLY the orchestrating consumer harness runs from
  project cwd — that is the CONSUMER's declaration, not Hylla policy. Enforcement-by-construction =
  the authority model. **CURRENT ISOLATION STATE, stated precisely:** orphan reap is structural; a
  RunDir supplies a cwd but is NOT filesystem confinement (`..` and absolute paths escape it, and
  the claude/codex adapters accept an arbitrary declared cwd through `resolve_cwd`). Real
  confinement needs the settings sandbox (`denyRead`/`denyWrite`, OS-enforced, currently unused).
  Config non-inherit is not established. Declaration = `argv[]` (user-written placeholders) + env · cwd · config-seed ·
  output-mode · timeout · api, persisted in settings.db. **SECRETS — FIXED 2026-08-08, D2-α; the
  former "CURRENT DEFECT" wording is SUPERSEDED.** `hylla-settings` once serialized the WHOLE `env`
  map to a plaintext `env` column, so an arbitrary env VALUE landed on disk — PROVEN, sentinel read
  at byte 16243 (`docs/evidence/D2A_SECRET_BASELINE.txt`). Now, in order: **(1) no NEW value can be
  written** — `reject_env_values` (`crates/hylla-settings/src/harness.rs`) fails loud on BOTH write
  paths BEFORE serialization, naming the offending VARIABLES only, never their values (`aa601c19`);
  **(2) the read projection never surfaces one** — `PROFILE_COLUMNS` omits the column and
  `row_to_profile` synthesizes an empty map, index contract locked by a test proven to fail under a
  deliberate column swap (independently re-executed by QA); **(3) the column is DROPPED at
  `SCHEMA_VERSION = 10`** — env var NAMES harvested to `migration.v10.env_dropped` (`d6066eea`,
  idempotent merge, never values), `secure_delete=ON` (`43e43358`), guarded `DROP COLUMN env`
  (`2f1d2edc`), truncating checkpoint (`6191e7fb`), version bump + write-path column lists
  (`d7ccf25a`).
  **Erase measured in the SHIPPED journal mode** (`delete`, not the WAL the first probe forced):
  `docs/evidence/D2A_V10_DELETE_MODE.txt` — with a 100 KB overflow-page fixture the sentinel is
  absent at scan points **2, 3, and 4**; point 1 is the PRE-DROP baseline and MUST read `found=true`
  or the probe would be vacuous. The `secure_delete=OFF` control leg stayed RED at all four, so the
  negative is meaningful. `secure_delete=ON` is the load-bearing element; the checkpoint is a no-op
  in DELETE mode kept for forward-safety if WAL is ever enabled.
  **SCOPE OF THE ERASE CLAIM — do not overstate it.** `secure_delete=ON` zeroes pages freed AFTER
  the pragma is set. Pages already on the freelist from pre-v10 `UPDATE`s of a profile's `env` are
  NOT reached by `DROP COLUMN`, and no `VACUUM` runs. The probe fixture was a single raw INSERT;
  page_size variation, much larger legacy DBs, and `secure_delete=FAST` are UNMEASURED (the evidence
  file lists these gaps itself). **The proven claim is: the column is gone and the probed value's
  pages were zeroed — NOT that every byte any prior version ever wrote is unrecoverable.**
  **CI-LOCKED (was a d4 FAIL, now closed):** `crates/hylla-settings/tests/secret_on_disk.rs` is a
  PERMANENT gate, never `#[ignore]`d — case (A) fresh-v10 refusal and case (B) real v9-file upgrade,
  both file-backed, both grepping all four artifacts unconditionally with `journal_mode` asserted
  alongside, a 100 KB overflow-page fixture, and a per-run-nonce positive control that the marker row
  cannot satisfy. Red-ability proven by execution against a forced-v9 tree.
  **THE MARKER ROW IS USER-WRITABLE — a bounded residual, stated because it is real (Sol S2).**
  `settings` permits any key/value, so `migration.v10.env_dropped` may pre-exist with user-authored
  content, and a pre-existing STRING is byte-indistinguishable from a harvested variable name, so the
  merge preserves it. A malformed marker can no longer abort the migration or leak through a
  deserializer diagnostic (d3.15) — but Hylla does NOT guess whether a string "looks like a secret";
  that heuristic is exactly the compiled-in policy the first rule forbids. Bounding facts: the value
  was already in that row before migration, Hylla neither put it there nor moves it, and it is not
  the dropped `env` column, so no `secure_delete` claim regresses. **NAMED FOLLOW-UP, not done:** have
  `setting_set` REJECT writes to reserved `migration.*` keys — declaration enforcement, not a guess.
  **STILL TRUE, do not read this as blanket safety:** a declared env VALUE is REFUSED, not stored —
  callers must supply values at spawn time. **Deserializers remain an exfiltration surface** and
  parse boundaries outside this crate are UNAUDITED (DL-169). Embeddings = own openai-compat
  adapter (user-configured); everything customizable.
- **Agent tool-call audit (ratified; SPEC §1.1.31, §14.5)**: every hylla-spawned agent's full
  tool-call stream → durable `audit.db` (third db, distinct from corpus + settings), settable
  retention window, queryable per workflow/agent/run; ground truth for honesty checks. Rundir
  transcript promotes to audit.db on completion before GC.
- **Persistence split (ratified)**: corpus `hylla.db` + separate `settings.db` (settings,
  harness tuples, prompt templates, workflow defs) in platform `app_data_dir`, resolved through
  hylla-config (sole path authority); dev mode = `-dev` suffix via `cfg!(debug_assertions)` +
  `HYLLA_DATA_DIR` escape hatch.
- **Crash recovery universal (ratified 2026-07-13)**: GDD sessions = WAL + stale-seq detect →
  resume/abandon; structural ingest = atomic apply + run journal → wipe+redo; enrichment =
  per-node durable completion → ready feed re-emits ONLY incomplete nodes on restart (never
  re-spend tokens on done summaries).
  **⚠ THE ENRICHMENT LEG IS A CONTRACT, NOT SHIPPED — corrected 2026-08-09; do NOT cite it as
  evidence.** The former text claimed "+ crash-recovery test locks this" and no such test exists:
  `rg -ni 'crash|restart|resume|recover' crates/hylla-enrich/` → **ZERO hits, whole crate**; the
  sole test file is `tests/real_ingest_regression.rs`; and `rg -n 'durable|persist'
  crates/hylla-enrich/src/*.rs` → zero, so there is no per-node completion store to recover FROM.
  The GDD-WAL and ingest-run-journal legs above ARE real; only this one is owed. A named lock that
  does not exist is the highest-risk claim class (CASCADE_METHODOLOGY §11.2).
- **Prompts fully customizable**: per node-TYPE × ACTION registered templates (NO generic
  fallback — missing type = fail-loud), editable FE + orch MCP, persisted in settings.db;
  untrusted content fenced ⟪HYLLA_DATA⟫ (helper in hylla-llm).
- **SEVEN INVARIANTS**: NO SILENT CAPS · SEARCH-FIRST · AGENT-DRIVEN ENRICHMENT default ·
  PER-MODEL THRESHOLDS · GENERATED TOOL DOCS (SPEC §1.1.22–26) · **ENFORCE-THE-DECLARATION** —
  Hylla hardcodes no workflow/fusion/review/hook/isolation/taxonomy policy; it enforces what the
  user declared and hard-fails, surfacing the real error, when it cannot — · **EMBEDDINGS ALWAYS**
  (dev-ruled 2026-08-08, below).
- **EMBEDDINGS REQUIRED is a GRAPH-VALIDITY invariant, NOT a hardcoded provider/model/workflow
  policy (dev-ruled 2026-08-08, DL-161).** The distinction is load-bearing and must stay explicit,
  because the first bullet makes HARDCODES-NOTHING supreme. Every production corpus adapter MUST
  expose vector capability. **Users declare provider, model, dimension, guards, and fallback; Hylla
  chooses NONE of them.** A MISSING declaration is invalid input and every ingest surface rejects it
  BEFORE publication. Every ELIGIBLE content node exits with an embedding, or with the persisted,
  REPORTED rejection §6.3.2 permits; an ingest containing eligible content MUST HARD-FAIL rather
  than publish a wholly vector-less result. **Contentless nodes and zero-eligible ingests may
  legitimately produce zero embedding rows** — the invariant is about eligible content, never a raw
  row count. This SUPERSEDES the CLI's absent-config vector-less SUCCESS behaviour.
  **WHY:** vector search IS the differentiator — graphify (probed at 0.9.32: token-seeded BFS/DFS
  query, no embedding/vector backend) cannot do vector search at all, so parity is the FLOOR and
  embeddings are how we pass it; and the embeddings PREFILTER is load-bearing for concept mapping
  (SPEC §4.3.2 = prefilter AND LLM verdict, never slug-match alone).
  **CURRENT STATE, do not cite as shipped:** exactly ONE production `with_content_embedding` call
  exists (`hylla-cli/src/cmd/ingest.rs:191`). CONFIGURED CLI ingest embeds — proven. **CLI ingest
  with NO embedding declaration still returns vector-less SUCCESS**, and MCP + `hylla-fe-api`/
  Tauri/devserver never attach a runtime at all and return success DTOs that OMIT the vector-less
  receipt. Named blocker.
  *Falsifiable: an ingest containing ELIGIBLE content nodes that publishes with no embedding and no
  reported rejection; a surface accepting a missing embedding declaration; Hylla selecting a
  provider, model, or dimension the user did not declare.*
  **VERIFY BY READING ROWS, never a success report. Do NOT use the external `sqlite3` binary's
  `count(*)`/`count(rowid)` on `node_embeddings` — use `count(node_id)` or enumerate.**
  **THE BAN STANDS; the ABSOLUTE that justified it was REFUTED (DL-192, corrected 2026-08-09).**
  The former wording said both "report 0 on a fully populated table" unconditionally. Measured: the
  answer is ANALYZE-STATE DEPENDENT — before `ANALYZE`, `count(*)` = 0; after
  `ANALYZE; PRAGMA optimize;`, `count(*)` = 2 on the same rows, with identical
  `EXPLAIN QUERY PLAN` text. So `count(*)` is not reliably zero and not reliably right — it is
  unpredictable, which is why it is banned rather than merely "known to read 0".
  DL-192 additionally mandates: prefer `top_k` with `k` strictly GREATER than the expected row
  count (a `k=1` probe proves nothing about totals), and remember `top_k` is HEAD-only
  (`traits.rs:2338`), so it cannot verify historical windows at all.
- **Embeddings guard + tiering + usage skills (ratified 2026-07-14, DL-41)**: per-model
  `max_input_tokens` pre-flight guard, typed per-item InputTooLong, batch isolates offender,
  reported (never silent) resummarize|split|reject fallback (SPEC §6.3.2); node-split op user+
  orch-decidable, FE + orch MCP only (§6.10); per-algo model + reasoning-effort tiering keys
  editable FE + orch MCP, gated agent MCP config-mutation-free (§7.7/§5.4); Hylla ships harness
  usage skills — agent-protocol skill seeded into every spawned RunDir + user onboarding skill,
  tool docs from generated registry (§6.14). **OUR dev/tests embeddings = an OpenAI embedding model
  reached via OpenRouter** (`providers.openrouter` + `models.embed_content =
  "openrouter/openai/text-embedding-3-small"`, 1536-dim) — PROVEN end-to-end on the CLI ingest path
  2026-08-08; OpenAI-direct remains an equivalent route. Contributors BYO (no bundled default,
  fail-loud unset).
- **Trust boundary (ratified 2026-07-13, amended same day)**: TWO surfaces, distinct rules.
  (1) **Ingestion** — MAY target untrusted sources (deps, third-party repos, arbitrary PDFs):
  git clone + STATIC ANALYSIS ONLY, NEVER runs code and NEVER runs code-executing git ops (no
  `git status`-class ops on untrusted; ingest git reader = pure-Rust gix `Options::isolated()`,
  no subprocess — F2 REVERSED; untrusted content always fenced ⟪HYLLA_DATA⟫). (2) **GDD/editing**
  — TRUSTED (dev-owned/actively-worked) repos ONLY, NEVER untrusted; gated by MVP **trust popup**
  (VS Code/Claude Code-style "do you trust this?"; dirs+repos persisted in settings.db; GDD/edit
  tools refuse on untrusted). On trusted repos git status/LSP/format (bage GDD-IDE tools) =
  legitimate wanted features. QA discipline: falsifiers do NOT hunt untrusted-repo exec vulns on
  GDD paths (trusted by definition); they DO hunt them on ingest/static-analysis/PDF surfaces.
  pdfium hostile-PDF class: pure-Rust pre-parse gate (MVP wave-2) + subprocess+OS-sandbox worker
  (roadmap RM22 — wasm-first AMENDED OUT, premise false; SPEC §12.24).
- **Comms/metrics rigor (ratified 2026-07-13)**: all outward docs/claims = paper posture — only
  what we've DONE, reproducible methodology (record method + data for every published metric),
  acknowledged gaps, no grand claims; GDD harness-drift caveat stated where relevant.
- **Vulnerability = cross-surface JOIN** of SARIF findings (OSV-Scanner/govulncheck/zizmor/
  hadolint/Trivy), not re-detection.
- Open quality questions tracked in `docs/DEFERRED.md` — deferred ≠ forgotten.

## 2. Stack + check commands

Rust stable latest edition · tokio · cargo workspace (crate-per-bounded-domain, root glob
members) · embedded libsql (FTS5 + native ANN) · `hylla-io/bage` tree-sitter parsing, **pinned
`tag = "v0.8.4"` (`Cargo.toml:43`) — NOT `@main`; corrected 2026-08-09, and §7's bage-contract
pointer carries the same stale `@main`** ·
pdfium-render + bundled pdfium · rmcp stdio MCP · clap CLI (`--json`) · **FE = Tauri v2 +
React 19 + TS (terax v0.8.5 hard-fork in `app/`, Apache-2.0 attribution kept; xterm.js,
CodeMirror 6, Tailwind v4, shadcn, Zustand)** · Playwright e2e · rquickjs workflow hooks ·
ONE `hylla-config` crate = sole reader of env/config (fail-loud, provenance-tracked cascade).

```bash
cargo xtask ci      # merge gate: fmt + clippy -D warnings + nextest + 70% coverage floor
                    #   (NOT hard — degrades to a REPORTED SKIP when cargo-llvm-cov is absent,
                    #    xtask/src/main.rs:132-141; the former "(hard)" was false. Nightly
                    #    .github/workflows/coverage.yml IS blocking where it runs.)
                    #   + storage contract suite + measured size regression tripwire
cargo check --locked -q          # quick sanity
cargo nextest run -p <crate>     # focused tests
```

**Dependency policy:** latest STABLE of every dep **that is >72h old** = default (younger =
supply-chain/fresh-regression window → take previous stable, note pending bump). If latest is
buggy, incompatible w/ required functionality, or less safe: prefer root-cause repair or a
narrowly verified patch; evidence-backed temporary downgrade allowed ONLY by explicit
developer/orchestrator ruling. NEVER downgrade silently. Record exact pin, observed
failure/security evidence, rejected alternatives, advisory/yank status, and a dated or
event-based re-evaluation trigger in `docs/DEPENDENCIES.md`. `[patch]`/git-rev = verified
vulnerability fixes/forks only. Audit before each wave. Orch may `cargo add`/`update`; agents
NEVER (surface to orch). **NEVER assume a "latest" version** — verify the concrete artifact
(release date, yanked flag, RUSTSEC advisory-db) + record verification + date; registry
resolution alone ≠ verification.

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
  immutable MVP or fixed-value merge vetoes. Current measured goals: full CLI ≤38 MiB (dev-ruled
  2026-07-22, DL-90 — was ≤36 DL-55), slim sidecar ≤22 MiB (re-baseline at Q4); JS bundle keeps
  measured size-limit goals — bumping/rebaselining them for justified graph capability is
  AUTHORIZED. Honest floor ~20 MiB (libsql-ffi + rustls + tree-sitter — deliberate); no vanity
  chasing.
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
  not in a runtime file.**

```toon
roles[7]{role,model,notes}:
  planning,"opus HIGH thinking AND sol HIGH — BOTH, always","FABLE IS RETIRED (DL-148, 2026-08-05). Every plan gets an Opus decomposition AND an independent Sol HIGH review before any builder is dispatched; two lenses, not alternatives. Plan-proof QA byte-verifies every cited path/symbol/line — a dispatch shipped two fabricated paths on 2026-07-29"
  qa-falsification,"sol — HIGH on RISKY, MEDIUM routine","SOL OWNS FALSIFICATION, via headless codex exec. Never run falsification on the same family as the builder"
  qa-falsification-FALLBACK,"opus","ONLY when codex exec is unavailable (exit 143 / CODEX_EXHAUSTED). Fallback is the BUILT-IN Agent tool = subscription billing; NEVER claude -p or ANTHROPIC_API_KEY. Using opus as the primary falsification lens on a RISKY unit violates this policy and MUST be declared in the verdict's first line"
  qa-proof,opus,"proof/verification QA stays Opus"
  builder,"opus LOW thinking","DL-152 (2026-08-07) SUPERSEDES DL-148's sonnet carve-out. Sonnet's OUTPUT was fine; its SELF-MEASUREMENT was not (~30 prod LOC claimed vs 36 actual), and measured sizing is the ENTIRE basis on which a smaller model was authorized — circular. The builder NO LONGER authors the authoritative size: planner sets it, plan-QA and build-QA re-derive it. Builder still MUST STOP and report BLOCKED-OVERSIZE rather than build past DL-143 budget (>=3 symbols / >100 prod LOC hard, >60 needs written justification / >3 prod files); an oversize droplet reaching a builder is a PLANNER/plan-QA defect and the flag is the point"
  research,opus,"version checks, docs lookup, multi-source comparisons"
  everything-else,opus,"closeout, synthesis, milestone review, doc QA, audits"
BANNED[1]: "NEVER haiku or luna. Fable retired 2026-08-05. No sonnet carve-out remains (DL-152)"
```

  **Vary THINKING LEVEL, not model family, to match task weight (DL-148).** Opus is the floor
  everywhere; reach for more or less reasoning effort rather than a weaker model.

  **BEFORE writing off a model, exhaust FLAGS, SETTINGS, and PROMPT STRUCTURE (dev-ruled
  2026-08-07).** A review phase that concludes "this model can't do the job" without first
  searching the configuration space has proven nothing — and DL-152 is the cautionary case: it
  bundled a process fix (stop letting builders self-measure) with a model swap, and the process fix
  alone may have sufficed. This matters most for FUSION, where writing off a model wrongly discards
  a whole arm of a comparison. Any published claim that a model underperforms MUST show the
  flag/setting/prompt space was searched first, or it is unfalsifiable.

  **WHY BOTH LENSES, WHY SOL OWNS FALSIFICATION:** same-family review has a PROVEN blind spot —
  measured 2026-08-04, round 2 of two consecutive Opus QA passes over one handoff refuted round 1
  AND found a FALSE root cause round 1 passed over, which would have sent a session on a
  2,800-line refactor that fixed nothing. Opus-vs-Opus is NOT an independent lens. Sol reaches
  via headless `codex exec`; disable researcher MCP for QA spawns
  (`-c mcp_servers.hylla_researcher.enabled=false`) — HYLLA §7 makes Graphify the agents' tool.
- Before any RISKY dispatch confirm BOTH lenses live: the Opus planner runs, Sol authenticates from
  a fresh `~/.codex/auth.json`. NEVER resume a RISKY chain without Sol.
- **Orchestrator NEVER writes production Rust/TS.** Plans, routes, dispatches, audits agent
  output against real files/diffs/test output, transitions state, commits. Writes ONLY
  governance/docs, config, task records.
- **Work tracking = the active runtime's native task/plan tools.**
- For the §0-NOW pending chain, batch bounded units into coherent, materially useful product
  waves. Each RISKY unit keeps its own ≤4-production-file cap, focused tests, executed probe,
  complete delegate-call audit, independent lenses, bounded commit; Graphify refreshes after
  each code commit. Run ONE full quiet-tree gate, ONE documentation refresh, ONE push, ONE
  exact-SHA hosted CI watch at the end of the coherent code wave. Documentation-only
  reconciliation rides with the next code wave and NEVER triggers a full Rust/hosted-CI cycle by
  itself. Stop earlier ONLY for: design fork docs cannot resolve · hard blocker ·
  destructive/outward action outside the approved flow · QA verdict needing human ruling. WF-4
  G12 = mandatory stop + major handoff; NEVER auto-advance past it.
- Adversarial review = parallel pair (proof ∥ falsification) after EVERY dispatch. Self-reported
  "pass" is not authoritative: parent verifies real bytes, diffs, named test/probe output;
  missing required edits/tests = did not happen → re-dispatch. Zero graphify-first calls =
  process violation. Builders return plain text; do NOT give them output schemas (K5).
- **ORCHESTRATOR DOC OUTPUT GETS THE SAME ADVERSARIAL QA AS A BUILDER DIFF (HARD, 2026-08-03).**
  Orchestrator's own writing to `docs/HANDOFF.md` §0-NOW, `HYLLA.md`, `CLAUDE.md`,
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
- RISKY units require BOTH independent lenses (Opus plan + Sol HIGH falsification) + an executed
  probe. Byte-verify every external-lens finding before acting. Split at PLAN time if the unit
  adds a NodeCore field or touches more than four files.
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
`.claude/hooks/subagent_gate.py`, persona allowlists, spawn clauses, and the orchestrator's
complete tool-call stream audit.
Never push without explicit request. Commit format: conventional `type(scope): message`,
subject-line ONLY, ≤~72 chars, lowercase except proper nouns/acronyms; doesn't fit = split.

## 7. Code understanding — GRAPHIFY-FIRST (HARD RULE)

`graphify-out/graph.json` = repo knowledge graph, MANDATORY first stop. Installed graphify is
**0.9.32** (corrected 2026-08-09; the former "0.9.11" was the SKILL version, which `graphify
--version` reports separately as a skew warning). Use `graphify query "<question>"`,
`graphify path`, or `graphify explain` to LOCATE,
then read real bytes — graph augments, never replaces bytes. Next: live Rust via rust-analyzer
LSP + `rg`/Read; external semantics via primary pinned-version docs; bage node contract =
`HYLLA_NODE_CONTRACT.md` in the bage repo at the PINNED TAG `v0.8.4` (`Cargo.toml:43`) — read the
contract at the tag we build against, never at `main`. Prefer `rg` (add `--no-ignore` for ignored targets).

**Freshness:** orch runs `graphify update .` (a) after EVERY commit, (b) before dispatching any
wave when tracked files are newer than graph.json. The graph is file-backed and consumers
re-read it after update.
Hylla = the PRODUCT — never the agents' code-understanding tool.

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
- Docstrings MANDATORY, dense (rustdoc; TSDoc in app/): telegraphic, why > what. Missing OR
  verbose-narrative = QA finding.
- No silent caps anywhere. Reference lookups (Context7/docs.rs) before unfamiliar APIs and
  after any failure. Idiomatic naming/module layout/import grouping.

## 9. FE rules (Tauri + React + Playwright)

- FE QA = Playwright vs REAL backend (never binding-less standalone Vite — silent false-PASS).
  Orch passes live-backend URL into FE spawns. Verdict ≠ pass without recorded Playwright run.
- Error surfaces: assert `[role="alert"]`/`[data-tone="error"]`, not just console.
- Graph view = a PROPER navigable knowledge-graph rendering (WebGL-grade, D2): fast layout +
  pan/zoom/select/expand nav at real corpus scale (thousands of nodes), NEVER empty/fixture
  states; research real React/WebGL graph stacks FIRST + pick best — right deps > small bundle
  (size-limit bump authorized); NEVER port the old Solid renderer. **Renderer RULED =
  `@cosmos.gl/graph@3.3.0` GPU (DL-95/96).** Speed/size numbers here = DL-110/DL-111 measured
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

Cells carry crate-SPECIFIC gotchas only; §1/§3/§8 rules are not restated here.

```toon
crates[27]{crate,role,invariants_gotchas}:
  hylla-runtime,"the wiring layer: settings row → spawnable harness profile; ADMISSION + RUN belong here","⚠ ADDED 2026-08-09 — this table declared crates[24] and OMITTED this crate entirely (DL-196), while it is the sole intended assembly layer joining settings+harness+workflow+audit. STATE: routes::to_harness_profile (routes.rs:52) is real and has ZERO PRODUCTION callers — the unqualified 'ZERO callers' was FALSE and is corrected 2026-08-09: its own tests call it at routes.rs:142-256. Bare absence claims are the §11.2 class; always say PRODUCTION; `pub mod admission {}` and `pub mod run {}` (lib.rs:30,44) are EMPTY BRACES; lib.rs:35-36 self-documents 'the named D2.5 gap: engine and spawner both exist, nothing maps between them'. hylla-runtime has ZERO reverse dependencies, which is why the whole OAuth/isolation/lagom leg below it is orphaned (DL-193). Plan of record: docs/cascades/d2-5.md"
  hylla-model,"NodeCore/Edge/ChangeSet/SnapshotWindow/search types (leaf, no hylla deps)","Edge.kind = relation identity today (§2.10 edge_family/relation_kind unit pending); ChangeSet validate-all-before-any-write, single scope; VersionWindow→SnapshotWindow rename LANDED (corrected 2026-08-09 — `rg VersionWindow crates/ app/src-tauri/src` = ZERO; 75 files on SnapshotWindow); windows half-open, end=None=HEAD, forward-only per (artifact,branch)"
  hylla-config,"SOLE env/config reader; layered cascade (defaults < TOML < env)","fail-loud, provenance-tracked; db paths resolve HERE (storage.db_path; §1 persistence ruling)"
  hylla-storage,"Storage trait (port)","Option<VectorIndex> capability probe; opaque Cursor; adapter-blended search(); typed temporal predicates on node/edge streams (snapshot/version/ordinal comparisons; as_of = sugar — was as_of_version; search/vector/path = HEAD-only today)"
  hylla-storage-libsql,"the ONE adapter (renamed from -turso, unit N1)","FTS5 vtable + triggers; native ANN (dim from config per R3 — was hardcoded 8); bound params + fts5_phrase quote-doubling = injection-safe; contract suite must stay green"
  hylla-ingest,"structural ingest: surfaces (gh_actions/dockerfile/lockfile), pipeline/runner, tier-2 emission, cross-file import edges (resolve/ + link_imports), retraction pipeline","whole_file_locator single-sourced (U1); E2 = bounded JoinSet parallelism, single-writer apply; forward-only reject typed; run journal → wipe+redo; XH2 fixed point (DL-54): decl-index candidacy DENY-by-default allowlist, spans conservative-by-default (SpanOnly), Transparent wrappers explicit, member-suffix guard on direct AND re-export-hop paths, whole-module imports = file-edge only — false-Extracted decl binds designed out; known-gaps AF10-AF12"
  hylla-doc,"lossless doc ingestion: BlobStore CONSUMER (trait = hylla-storage, fs impl = hylla-blob-fs — this cell formerly claimed OWNERSHIP while the hylla-blob-fs row said 'split out of hylla-doc'; corrected 2026-08-09), pdfium page render + per-page text, pure-Rust pre-parse PDF gate (gate.rs), node-split (split.rs)","pdfium = OnceCell global, separate 6.8MiB dylib; gate.rs runs on raw bytes before the document is handed to pdfium (loader.rs:160-165), so a hostile PDF is never PARSED — but the pdfium library is already bound by then (bind_at:143, Pdfium::bind_to_library:145 run at loader construction), so the gate does NOT prevent global initialisation. ⚠ PAPER CHUNKING IS NOT IN THIS CRATE — it is hylla-ingest/src/builder/chunk.rs (`rg chunk crates/hylla-doc/src/` = ZERO). ⚠ EVERY doc node is minted `locator: None` (docload.rs:205/:230, chunk.rs:316, SPEC §6.6) — see §1 versioning carve-out (b): this makes evict_file_paths a TOTAL no-op for the doc corpus"
  hylla-enrich,"ready-NOW per-node feed, child-completeness gate, eligibility policy","ready.rs per-unit dep-set predicate — level NEVER consulted; ineligible-counts-satisfied deadlock guard; R5: frontier widens to {contains,imports}. ⚠ PER-NODE DURABLE COMPLETION IS A CONTRACT, NOT SHIPPED HERE (corrected 2026-08-09): `rg 'durable|persist' crates/hylla-enrich/src/*.rs` = ZERO and `rg -ni 'crash|restart|resume|recover' crates/hylla-enrich/` = ZERO — see §1 crash-recovery bullet. ⚠ R5 is HALF-DELIVERED: the frontier WAITS on `imports` deps (handlers/ready.rs:125) but EnrichmentContext (context.rs:332-344) then hands the agent containment children ONLY — pure cost, no benefit"
  hylla-concept,"concept extract/refine/cross-artifact, analogy prefilter+verdict","exact-sense identity + CAS lane per §1 concept mapping (CS1 · E7b-1 · E7b-2A landed; E7b-2B typed atomic multi-scope txn precedes E7c MCP; E8 owns slug-reconstructing analogy/link conversion); corpus sentinel single-sourced (U2)"
  hylla-llm,"Embedder/ChatModel/AnalogyJudge traits + openai-compat adapter; fence + prompt registry (E1)","client MUST set timeouts (Q5); auth = {auth_mode,key_env_var,base_url}; fence_untrusted() clause-before-fence ⟪HYLLA_DATA⟫; per-type templates, NO generic fallback"
  hylla-search,"FTS/vector/CONCEPT-GROUP projections, batched-BFS shortest_path, rerank","RENAME LANDED 2026-08-09 (DL-173, dev-ratified): analytics/concept_group.rs ships ConceptGroup/get_concept_group/get_concept_group_bounded, MCP wire hylla_concept_group — clean break, ZERO aliases, all four wire sites converged (tools/analytics.rs name+check_tool, registry.rs wire_name, packaging/lagom/researcher.toml). It was a MISNOMER (SPEC §4.20): membership is a concept plus its expresses-members, decided by embeddings prefilter + LLM verdict, and members may share NO edges — the opposite of a topology-only community. Name 'community' stays RESERVED for genuine topological detection, which STILL DOES NOT EXIST — zero Louvain/Leiden/modularity/Infomap/SBM code anywhere (re-verified docs/evidence/CGRENAME_BASELINE.txt). Unit B (Infomap, DL-173 R2) is the parity work; the rename alone does NOT satisfy graphify parity. SearchHit.score adapter-defined; weighted rerank (veracity·trust·activation+UCB) lands here. Activation: this crate owns the DECAY/BLEND SEMANTICS only (activation.rs ships one item, `decayed()` :75) — the TABLE and its reads/writes live in hylla-storage-libsql/src/activation.rs behind Storage::record_activation:1722 / activations:1749, and never via apply(). ⚠ TWO DIVERGENT PRODUCTION SEARCH PATHS, no shared contract: MCP calls search_weighted with BlendWeights and records activation (hylla-mcp/src/tools/search.rs:340,348,377); fe-api/Tauri/devserver call plain search (hylla-fe-api/src/api.rs:343) with NO veracity gating, NO activation decay, NO UCB, NO reinforcement — so a retracted node (veracity 0.0) is suppressed in MCP and SURFACED in the FE. ⚠ apply_token_budget (rank.rs:267), documented as the NO-SILENT-CAPS enforcer, has zero production callers"
  hylla-findings,"SARIF ingest","serde-typed; validate() before use; AF1 fuzz harness + named corpus + stable smoke landed; sustained campaign = future evidence"
  hylla-checks,"graph checks (zizmor fixture = real 1.26.1 capture) + tier-2 pairing checks (S3a)","GraphCheck impls: resource acquire/release pairing, lock balance, spawn hygiene — containment-presence only (CFG = AF9), findings-never-verdicts, RAII FP honesty in reasons[]"
  hylla-deps,"dependency graph surfaces","cross-surface JOIN posture"
  hylla-gdd,"GDD edit leg (whole leg lives here — NO separate hylla-edit crate): two-phase dual-write coordinator, region anchors","xxHash64 anchor contract vs bage; rollback swallow has why-comment; G0 inventory scopes completion; ⚠ THE 'gdd.rs next_version' CITATION IS DANGLING (corrected 2026-08-09): there is no gdd.rs in this crate (src = coordinator/lib/reingest/rename/resolve.rs) and `next_version` in reingest.rs:246,295,402 is a caller-supplied PARAMETER, not a mint. Real working-snapshot minting is hylla-mcp/src/tools/gdd.rs:1024-1025. Whether the per-edit-mint BUG itself is fixed is UNVERIFIED — only the pointer was falsified; re-derive before rewording. Phase A interim until G6/G9: live-graph leg, typed contained-arm error, PROBE4 fixed, PROBE5 un-ignored per F2"
  hylla-mcp,"rmcp stdio server, tool registry, skills, generated docs","registry↔router bidirectional parity (U5); wire names hylla_skill_*; hylla_gdd_commit = sole commit surface (MVP, Phase A); view.rs let _ writeln needs why-comments (Q6)"
  hylla-cli,"clap bin `hylla`, typed Report seam, --json","⚠ ALL THREE FORMER CLAIMS WERE STALE, corrected 2026-08-09. Corpus db resolves through hylla-config resolve_data_dirs → platform app_data_dir (`io.hylla.app`, `-dev` leaf in debug), NEVER cwd — cmd/common.rs:38-55 ships only `gdd.wal_dir` and its docstring says 'never the caller's cwd'; explicit `storage.db_path` still wins verbatim (data_dir.rs:191); legacy `./.hylla/db.sqlite3` survives ONLY as a migration SOURCE (cmd/data.rs:33-35) — probe-confirmed, an isolated-HYLLA_DATA_DIR run resolved to the data root. NO cargo features exist (Cargo.toml has no [features] block; the llm/doc/serve/gdd matrix was never built). Unix-timestamp default snapshot is GONE, not pending — cmd/ingest.rs:176 next_committed_snapshot()"
  hylla-fe-api,"FE contract crate","U7: sync ingest_start (fake-async deleted); storage adapter dep belongs in devserver bin ONLY (task #8); typed FeError (U8)"
  hylla-test-support,"real-data fixtures, shared harnesses, storage port contract suite + InMemoryStorage port double","acceptance semantics stay real-adapter (§3); double stays a FAITHFUL port mirror through the shared contract suite (DL-43 M4)"
  hylla-settings,"settings.db: settings, harness profiles, prompt templates, workflow defs, trusted_paths, event_log, sessions, LSP server registry (lsp.rs), skills","migrate.rs SCHEMA_VERSION = 11 (migrate.rs:33) — v10 DROPped the plaintext `env` column, v11 REBUILT harness_profiles onto ONE `argv` column (DDL_V11 migrate.rs:344); §1's secrets bullet says 'DROPPED at SCHEMA_VERSION = 10' which is historically true and NOT current. ⚠ `PROFILE_COLUMNS` omits `env` and row_to_profile synthesizes `env: BTreeMap::new()` (harness.rs:364) — intended for secret safety, but it also means every settings.db-sourced profile has an EMPTY env, so api-key spawns cannot resolve their key (see §1 isolation bullet; D2-γ owed). ⚠ SECOND compiled default-profile constructor set at harness.rs:382 default_profiles(), seeded :249 — distinct from hylla-harness/defaults.rs. trust.rs trust_set/revoke/list/check (NFC + case-fold per DL-14; runs on the `focaccia` crate, whose pin is recorded only in DEPENDENCIES.md's unverified LEDGER GAP inventory — no advisory sweep, no re-evaluation trigger)"
  hylla-harness,"harness runner: declared `argv[]` + env/cwd/config-seed/output-mode/timeout/api declaration, isolated RunDir spawns, lagom gate","isolation contract per §1/§14.1; orphan reap = libc::killpg (CI2)"
  hylla-workflow,"DAG engine (primitives: agent|parallel|pipeline|conditional|loop — NOT reduce; §1's 2026-08-08 correction applies here too, def.rs ships SEVEN Node variants and Reduce is a HookKind only) + rquickjs hooks + kanban events. ⚠ CORRECTED 2026-08-09 (DL-196): this cell previously read 'judge/fusion/MAST = shipped DEFINITIONS, not compiled kinds'. FALSE — they ARE compiled: def.rs:114 Judge{, def.rs:122 Fusion{, engine.rs:960/964 Node::Judge/Node::Fusion match arms, audit_agent.rs:92 pub enum FailureMode; and rg over packaging + hylla-settings for json/toml/yaml finds ZERO definition assets. §1's pending-defect bullet ADMITS this; this row DENIED it — same file, opposite claims. Making them real definitions is OWED.","the ENGINE has ZERO production callers — no assembly site. ⚠ 'no CLI subcommand' was FALSE and is DELETED (DL-196): hylla-cli/src/cmd/mod.rs:85 Workflow{, :101 Run(WorkflowArgs), :143-153 dispatch. The subcommand EXISTS; it is a definition LOOKUP that never executes. NOT the same as 'no production code exists': hylla-harness/src/workflow.rs:224 WorkflowAgentSpawner (impl AgentSpawner :257) is a COMPLETE production spawner with zero CALLERS, and probe D2.5-P1 composed Engine+spawner end-to-end with ZERO prod LOC changed (DL-171). The gap is route resolution + admission; engine never calls fusion::fuse; HookKind::Reduce has no engine call site; HookLimits 8MiB default; QJS1 must fail-loud reject UB5's proven quickjs host-crash band until audited upstream closure; schemars schema = generated artifact only, serde+validate() = runtime gate (DL-42)"
  hylla-audit,"audit.db store: agent tool-call streams, per workflow/agent/run query","third db; retention default 30d settable, 'forever' allowed (OQ7); rundir transcript promotes on completion before GC"
  hylla-blob-fs,"content-addressed BlobStore filesystem impl","split out of hylla-doc; lossless doc bytes"
  hylla-skill,"graph-pull/graph-nav primitive (Sk1 rename landed)","wire names hylla_skill_run/hylla_skill_list; types SkillDef (skilldef.rs:56) / SkillResult (lib.rs:177) — both correct. ⚠ BUILTIN_SKILLS is NOT in this crate (corrected 2026-08-09): it is hylla-mcp/src/tools/skill.rs:469, contra SPEC.md:2381 which places it here. §10 describes REALITY, so §10 was the defect; contract per §1 skill bullet"
  xtask,"gate runner: ci, size (Q3), reclaim (report-only gate-dir sizing, §11), env-guard (denies std::env::var outside hylla-config)","never silently skip measurement/review; explicit measured rebaseline follows DL-111. ⚠ THE 70% COVERAGE FLOOR IS NOT HARD (DL-196, still true 2026-08-09): main.rs:132-141 — when cargo-llvm-cov is absent it prints a notice, runs the tests, and returns Ok(()). It is a REPORTED SKIP by design, but §2 advertises the floor as '(hard)' and that word is wrong on any machine without the tool"
  app/,"terax fork (Tauri v2 + React 19), excluded from workspace","hylla crates consumed as path deps from src-tauri; keep LICENSE+attribution; size-limit regression goals stay subject to DL-111"
```

Active sequencing = `docs/HANDOFF.md` §0-NOW; unit specs/tracks =
`docs/MVP_EXECUTION_PLAN.md`.

## 11. Known gotchas

- Homebrew `rust` shadows rustup → `xtask ci` fails "llvm-tools-preview not found"; check
  `which -a rustc cargo`. Seen even w/ `llvm-tools-preview` installed + intact. **The VERSION-SKEW
  half of this note is now STALE (re-measured 2026-08-09): both toolchains report `1.97.1
  (8bab26f4f 2026-07-14)`. The PATH-shadowing failure mode SURVIVES and is the real hazard — a
  matched version does not mean a matched toolchain, because llvm-tools ships per-installation.**
  Workaround: put `/Users/evanschultz/.cargo/bin` first
  so rustc, llvm-cov, llvm-profdata come from ONE matched rustup toolchain.
- Local nextest discovery/loader stall = old target-directory state (HK8/DL-100). Signature:
  `target/debug/deps` at `nlink=65535`, `size_bytes=28390560`; `hylla-* --list` children stuck
  at macOS `_dyld_start` after compilation. Fix: run against the ONE STABLE gate target dir
  `/private/tmp/hylla-gate` — **REUSED, never `mktemp -d` (DL-167)**. The old "brand-new
  `CARGO_TARGET_DIR`" wording is SUPERSEDED: taken literally it produced **166 orphaned dirs / 91 GB
  by 2026-08-08**, filling the volume to 291 MiB and breaking `git` mid-commit. Cargo never GCs a
  target dir (rust-lang/cargo#13136, open), so only a human reclaims them; reuse is safe because
  `.cargo-lock` blocks concurrent Cargo rather than corrupting state. Mint a throwaway dir ONLY to
  diagnose an HK8 recurrence, and delete it that session. NEVER delete/rotate the old
  `<workspace>/target` cache without explicit approval.
- **THE GATE DIRS ARE STANDING AND REUSED — there are exactly TWO, and churning them recreates DL-167
  inverted.** `/private/tmp/hylla-gate` (workspace) and `/private/tmp/hylla-gate-tauri` (the `app/`
  gate — needed because `app/` is workspace-EXCLUDED, DL-168). **Never `mktemp -d`; never rotate
  these.** Mint a third ONLY to diagnose an HK8 recurrence, and delete it that session.
  **Measured 2026-08-09: ~80 GiB across NINE `hylla-*` gate dirs; after reclaim, ~58 GB across the
  TWO standing dirs** — DL-167 traded unbounded COUNT for unbounded SIZE and nothing watched the size.
  **Re-derive with `cargo xtask reclaim`; do not expect these figures to hold.**
  **WHERE THE BYTES ACTUALLY ARE — research-verified 2026-08-09, and the naive read is WRONG.**
  `CARGO_INCREMENTAL=0` was worth ~22 GB and is APPLIED (gate `incremental/` now measures 0 B);
  Cargo already defaults it off when `CI` is set (`config.md:639-651`), so it is load-bearing LOCALLY
  only. **That lever is now SPENT — the remaining three are different:**
  1. **`[profile.test] opt-level = 1` (root `Cargo.toml`) DUPLICATES THE ENTIRE DEPENDENCY ARTIFACT
     SET.** `cargo test` selects the `test` profile and it "applies to all Cargo targets"
     (`profiles.md:399-420`) — there is no dependency carve-out. Executed probe: one dep built twice
     under different hashes, `debug/deps` **2.24×**. **So `debug/deps` is NOT near-floor — roughly 30%
     is duplication.** **DO NOT delete it without measuring WALL-CLOCK first**: it exists to make the
     suite fast, and the trade is disk-vs-time.
  2. **`CARGO_PROFILE_TEST_DEBUG=0` in the gate** (applied, `docs/HANDOFF.md` §6). On macOS
     `split-debuginfo` is unpacked, so workspace DWARF lives in `.o` files — measured 3.55 GiB across
     52,565 `.o` files, ALL workspace crates. **`CARGO_PROFILE_DEV_DEBUG=0` is a NO-OP here** and must
     not be added: `[profile.dev.package."*"] debug = false` is precedence rank 2, the env var rank 4
     (`profiles.md:473-481`), so the manifest override WINS.
  3. **Coverage writes a THIRD artifact tree** (`llvm-cov-target`) and `.profraw` on every run,
     because instrumented tests always execute.
  **What IS floor:** 185 test executables averaging ~19.9 MiB, each statically linking libsql-ffi,
  21 tree-sitter grammars, pdfium and rustls. **Steady state ~20-25 GB, NOT single digits.**
  **NO ECOSYSTEM ANSWER IS BEING MISSED:** ripgrep, rust-lang/cargo and tokio ship no local build
  tuning at all; rustc-dev-guide's own advice is to "check the size of the build directory from time
  to time" — i.e. exactly what `cargo xtask reclaim` does. Cargo has NO target GC, stable or unstable:
  even `-Zgc`/`cargo clean gc` is global-cache-only (`unstable.md:1654`), and #13136 is still open.
  `cargo xtask reclaim` now REPORTS gate-dir sizes; it is report-only BY DESIGN and deletes nothing,
  because scratch holds §5 acceptance evidence (Sol transcripts, probe stdout) until promoted into
  `docs/evidence/`. **An over-broad reaper costs evidence, silently, which is worse than costing disk.**
  Reclaim deliberately: `cargo llvm-cov clean --workspace` (reclaimed 6.2 GB on 2026-08-09),
  `cargo clean --doc`, `cargo clean --profile <unused>`, and delete finished ONE-OFF gate dirs.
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
- `pkill -f` kills other sessions — track exact PIDs. Single-line Bash only (multi-line params
  trigger prompts; payloads → file + execute). No wall-clock estimates — work-volume metrics
  only.

## 12. Safety + bare-root discipline

- Never delete files/dirs without explicit approval (bulk deletes: ask "deleting X, confirm?").
- Never run commands outside the project worktree root. Never push without explicit request.
- Secrets out of config — env overrides; key NAMES persist in settings.db, values stay in env.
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
3. Re-read HYLLA.md + `docs/HANDOFF.md` §0-NOW +
`docs/MVP_EXECUTION_PLAN.md` + `docs/DEFERRED.md` + `docs/DEPENDENCIES.md`.
4. Refresh Graphify, then run the appropriate quiet-tree gate before pushing.
