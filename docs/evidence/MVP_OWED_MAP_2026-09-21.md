# MVP owed map (measured at `22f99dd2`, 2026-09-21)

> Verbatim report of the read-only MVP planning pass. It is the dispatch path the killed
> workflows were following. Status of each unit is state: re-derive from git before dispatch.

## MVP owed list: verified against the code at `22f99dd2`, with parallel waves

**What I did.** Read-only; nothing edited, built or committed. I read HYLLA.md, HANDOFF, KNOWN_RED, the execution plan, DEFERRED, FOLLOWUPS and DL-345 to DL-357. I checked the code myself and through four read-only explore agents, and spot-checked their key file:line claims against the bytes.
- Every "evidence" line below is MEASURED (I read the code) unless it says INFERRED.
- HEAD is `22f99dd2`. Since I started, main gained only a docs-only handoff commit.

**HANDOFF is stale in six places. Do not plan from these:**
- **TS formatting IS gated.** `xtask/src/ci_job.rs:379` runs `biome format .` inside frontend-static (`99353f76`). HANDOFF §5 says it is gated nowhere.
- **The pdfium-render app lock is fixed** (`b61d95f2`).
- **E4C-1B0F is DONE.** Tauri (`app/src-tauri/src/hylla.rs:717-722`) and the devserver (`devserver.rs:383-391`) both set the embedding width before `ensure_schema`.
- **DL-356 item 3 is resolved as option A.** `crates/hylla-foundation/tests/tsconfig.rs:1-9` locks the documented limitation.
- **NCA-2 (the MCP call-audit interceptor) is DONE.** `crates/hylla-mcp/src/lib.rs:1048-1093`, wired at `crates/hylla-cli/src/cmd/serve.rs:338`.
- **Hs2 (the onboarding skill) ships as `hylla skill install`** (`crates/hylla-cli/src/cmd/skill.rs:235-330`).

**Tooling lanes in flight** (not MVP product, but they collide with product units):
- `work/agentresources` and `work/scratchguardrail` each carry one commit written against the DELETED `.claude/skills/cascade/*` paths. Both also edit `xtask/src/ci_job.rs`.
- `wt-portharden` is uncommitted and holds `cargo_target_guard.py`, which is still not on main.
- These need porting to `.claude/tools/` and landing before any unit that edits `ci_job.rs`.

---

## 1. The owed list, ranked by what it unblocks

### A. Orchestration through Hylla's kanban over MCP (the near-term goal)

**K-a · Work-graph model for orchestrator cards (M)**
- **What:** cards that are not tied to a workflow run, a title field, moving a card between declared columns, a card-to-branch/lane edge, and answering a question with no gate open.
- **Evidence:**
  - The only card writer is `WorkProjection::move_card` (`crates/hylla-runtime/src/work_projection.rs:324-360`), and it always adds a `step_of` edge.
  - A card has only `body`, which holds the column name (`:341-355`).
  - `WORK_BRANCH = "main"` (`crates/hylla-work/src/lib.rs:27`) is the only branch anywhere in the work model.
- **Files:** `crates/hylla-work/src/lib.rs` plus its tests.
- **Proving observable:** a real-libsql test creates a free-standing card, moves it through two declared columns, links it to `work/<job>`, and answers its question with no gate open. `history` shows all four.
- **OWED to `hylla-storage`, found by K-a's review and left deliberately unbuilt there:** a batch that mints a shared node has no in-transaction create-if-absent for a NON-GATED batch node. Two cards racing onto one new branch land one open branch node and lose nothing, but a band above a rival's freshly committed row CLOSES and REOPENS it — a spurious second version, identical body, new uuid, measured in 6 of 10 runs. That is an unguarded versioned overwrite of a node the anchor map does not name, which is the `VeracityWrite` caller obligation G7 (`crates/hylla-storage/src/traits.rs:217-226`). The storage port already has the right shape in `ConceptMint` (`traits.rs:268-273`), but it is `ConceptMutation`-only and cross-scope. The deviation is recorded in the code and pinned by a test; the fix is a port change and a unit of its own.

**K-b · Orchestrator MCP card tools (M)**
- **What:** `card_create`, `card_move`, a filtered `board_get`, orchestrator-authored comment/ask/outcome, and a lane-link tool.
- **Evidence:**
  - An unpinned serve gets `NotPinned` (`crates/hylla-mcp/src/tools/card.rs:342`), so the orchestrator can write nothing.
  - `BoardGetParams` takes only `limit` (`card.rs:178-185`).
  - `rg 'card_create|card_move|move_card'` hits only `work_projection.rs`.
- **Files:** `crates/hylla-mcp/src/tools/card.rs`, `crates/hylla-mcp/src/registry.rs`, `crates/hylla-cli/tests/serve_card_tools.rs`.
- **Proving observable:** a stdio test against the real `hylla serve` binary. The orchestrator creates a card, comments, asks and moves it, and reads it back through `hylla_board_get`. A pinned step agent is still refused on any other card.
- **Carried forward from K-a's review:** two rival column registries exist — `crates/hylla-settings/src/migrate.rs` and `hylla-work`'s `DeclaredColumns::new` — and their validation does not match. Nothing bridges them today. K-b is where a card first reaches a declared column through a real surface, so K-b reconciles them or retires one.

**K-c · Orchestrator lagom projection plus a CLI that mints a pinned policy for a hand-launched session (M)**
- **Evidence:**
  - `rg -i orchestrat packaging/lagom` returns zero; the README (`packaging/lagom/README.md:16-20`) lists only researcher, enrichment and gdd-editor.
  - `mint_gate` (`crates/hylla-harness/src/gate.rs:491`) has no CLI caller.
  - `.mcp.json` wires only the researcher.
- **Files:** `packaging/lagom/orchestrator.toml`, `packaging/lagom/README.md`, a new `crates/hylla-cli/src/cmd/<policy>.rs`, `crates/hylla-cli/src/cmd/mod.rs`, `.mcp.json.example`.
- **Proving observable:** a Claude Code session using the minted config can call the board and card tools, and is refused on GDD writes and on another branch. Shown by a stdio test plus the audit.db rows.

**K-g · A gate that opens writes a `work.question`; resuming writes a `work.answer` (S-M)**
- **Evidence:**
  - `rg -i question` over `crates/hylla-runtime/src` and `crates/hylla-workflow/src/engine.rs` returns zero.
  - `rg 'WorkNodeKind::Answer' crates/hylla-runtime/src` exits 1. The only answer writer is `crates/hylla-fe-api/src/card_answer.rs:181-191`.
- **Files:** `crates/hylla-runtime/src/work_projection.rs`, `crates/hylla-runtime/src/lib.rs` (the resume path).
- **Proving observable:** a runtime test in which a gated run produces a question node, and `hylla_workflow_resume` produces an answer node joined to it.

**K-d · Desktop and devserver routes for create, comment, move and gate-free answer (M)**
- **Evidence:**
  - `card_answer.rs:173-174` and `:241-265` refuse with `GateNotWaiting`.
  - `crates/hylla-fe-api/src/work_board.rs:250-259` returns a Corrupt error for any card without `step_of`.
  - `rg 'kanbanComment|card_comment|moveCard|kanbanCardCreate'` exits 1.
- **Files:**
  - `crates/hylla-fe-api/src/{card_answer.rs,work_board.rs,dto.rs,router.rs}`
  - `app/src-tauri/src/{hylla.rs,settings_cmds.rs,lib.rs}`
  - `app/src-tauri/src/modules/remote/rpc/cmd_hylla.rs`
- **Proving observable:** Rust tests on both legs (HTTP and Tauri), plus the manifest-scoped `app/src-tauri` suite.

**K-e · Desktop kanban UI to create, comment, move and answer (M, UI)**
- **Evidence:** `KanbanCardDetail.tsx:171-196` shows the answer form only for gate questions. There is no create, comment or move control.
- **Files:** `app/src/lib/hylla/{client.ts,types.ts}`, `app/src/features/kanban/*`, `app/tests/e2e/kanban.spec.ts`.
- **Proving observable:** the real desktop app, driven through the wdio tier. Screenshots are read at three widths, and a keyboard-only pass is done.

**K-f · Dogfood proof (S, acceptance run rather than code)**
- One orchestrator and the developer exchange a question and answer over the board.
- Every call appears in audit.db.
- Depends on K-b, K-c, K-e, K-g and M2.

### B. Agent isolation and audit (needed before orchestration is trustworthy)

**M1 · The MCP server names itself `hylla` (S)**
- **Evidence:** zero hits for `get_info|ServerInfo` in `crates/hylla-mcp/src`. The macro at `crates/hylla-mcp/src/lib.rs:1035` has no `name=`, so the server advertises as `rmcp`.
- **Files:** `crates/hylla-mcp/src/lib.rs`.
- **Proving observable:** a stdio `initialize` response carries `serverInfo.name == "hylla"`.

**M2 · NCA-3/4: stdio EOF closes the live run, stale runs are reported, serve identity is bound (M)**
- **Evidence:**
  - `AuditDb::finish_live_run` (`crates/hylla-audit/src/lib.rs:375`) has test callers only.
  - `serve_stdio` (`crates/hylla-mcp/src/lib.rs:1142-1151`) only awaits.
  - The live run takes `agent_id` from the client's own claimed name (`lib.rs:946-978`).
- **Files:** `crates/hylla-mcp/src/lib.rs`, `crates/hylla-cli/src/cmd/serve.rs`, `crates/hylla-audit/src/lib.rs`.
- **Proving observable:** a real-binary test. Close stdin and the run row is finished. Kill -9 the process and the next stale query reports it.

**H1 · Allowlist floor in the Claude adapter (DL-156/DL-353, part of WF5C) (S-M)**
- **Evidence:** `crates/hylla-harness/src/adapters/claude.rs:89-101` emits only `permissions.deny` and says so in its own comment. There is no `dontAsk` and no `--allowed-tools`.
- **Files:** `crates/hylla-harness/src/adapters/claude.rs` plus its tests.
- **Proving observable:** the spawned argv carries `--permission-mode dontAsk` and `--allowed-tools` equal to the route's pinned tools. An env-gated real spawn shows `Bash` refused.

**H2 · DL-353 route scopes: per run, per corpus and global, from both the app and MCP (L, split into two)**
- **Evidence:** `agent_routes` is keyed on `agent_type` only (`crates/hylla-settings/src/routes.rs:22-32`). There is no scope column, so only the global scope exists today.
- **H2a (backend):** `crates/hylla-settings/src/{routes.rs,migrate.rs}`, `crates/hylla-runtime/src/routes.rs`, `crates/hylla-mcp/src/tools/admin_routes.rs`. Observable: a run-scoped route beats corpus, which beats global, and each wins on a real spawn.
- **H2b (app, UI):** `app/src-tauri/src/settings_cmds.rs`, `app/src/settings/sections/AgentsSection.tsx`. Observable: screenshots of setting a per-corpus route.

**W4 · The audit agent gets a production caller (M)**
- **Evidence:** `AuditReport` and `FailureTaxonomy` have zero hits outside `crates/hylla-workflow/src/audit_agent.rs` and `lib.rs`.
- **Files:** `crates/hylla-runtime/src/lib.rs`, `crates/hylla-cli/src/cmd/workflow.rs`, or a shipped definition (see Q7).
- **Proving observable:** a finished run yields an audit report classified against the declared `mast.json`. An invented failure mode is refused end to end.

### C. Ingest foundation (KNOWN_RED plus the ruled embedding rules)

**I1 · U14g: a GDD edit marks dependants stale (M)**
- **Evidence:**
  - `KNOWN_RED.txt:6` lists it.
  - `review_due = true` is set only by `mark_refuted` (`crates/hylla-ingest/src/refutation.rs:185-199`), which has test callers only.
  - `crates/hylla-gdd/src/reingest.rs:20-24` carries enrichment across unchanged, and a test asserts it (`:1485-1497`).
- **Files:** `crates/hylla-gdd/src/reingest.rs`. It may need `crates/hylla-mcp/src/tools/gdd.rs`; `refutation::dependants_of` is reused, not edited.
- **Proving observable:** `gdd::gdd_edit_to_callee_marks_callers_stale` goes green and its KNOWN_RED line is struck.

**I2 · U6: ingest reads the declared branch, not the checkout (S; blocked on Q1)**
- **Evidence:**
  - `crates/hylla-ingest/src/pipeline.rs:997-1006` refuses with `CheckoutDiffersFromBranch` whatever `allow_dirty` says.
  - Ingest already reads the branch's blobs (`crates/hylla-ingest/src/source.rs:361-383`, `walker.rs:118-133`), and the LSP workspace is built from them (`lsp/workspace.rs:80`).
- **Files:** `crates/hylla-ingest/src/pipeline.rs` plus the tests in `source.rs` (around `:622-631`).
- **Proving observable:** `branch::ingest_reads_declared_branch_objects_not_worktree` goes green and its line is struck.

**I3 · Node splitting (DL-319/DL-320): the mechanism exists and production never uses it (L, split into three)**
- **Evidence:**
  - `with_split_size` (`crates/hylla-ingest/src/pipeline.rs:680`) is called only in `crates/hylla-ingest/tests/split_ingest.rs:108`.
  - `resolve_split_max_chars` has test callers only.
  - The `split` policy returns `SplitDeferred` and aborts the ingest (`crates/hylla-ingest/src/embedding.rs:760, 831`).
  - The declared size exists only as a TOML key (`crates/hylla-config/src/split_size.rs:30`). It is not in settings.db, Tauri or MCP.
- **I3a:** the embedding path splits instead of deferring (`crates/hylla-ingest/src/{embedding.rs,report.rs,split.rs}`). Observable: an oversized fixture publishes `_N` nodes, each with a vector, and loses no eligible byte.
- **I3b:** declared size in settings.db, global and per ingest, through MCP and Tauri (`hylla-settings`, `crates/hylla-mcp/src/tools/{settings.rs,ingest.rs}`, `crates/hylla-cli/src/cmd/ingest.rs`, `crates/hylla-fe-api/src/{api.rs,dto.rs}`, `app/src-tauri`). Observable: the MCP and Tauri set-then-ingest tests honour it.
- **I3c (UI):** a split-size settings panel. Observable: screenshots.

**I4 · Declared ingest concurrency (S-M)**
- **Evidence:** `default_concurrency()` falls back to `available_parallelism()` or 4 (`crates/hylla-ingest/src/pipeline.rs:93-97`) and is hardcoded at `:751, :784, :815, :851`.
- **Files:** `pipeline.rs`, `hylla-config`, and the CLI, MCP and fe-api ingest constructors.
- **Proving observable:** bounds 1 and N produce byte-identical graphs, and a bound nobody declared is refused.

**I5 · Ingest modes (DL-296, DL-320 item 4) (M+M)**
- **Evidence:**
  - FULL, the ruled default, is refused up front with `EnrichmentUnavailable` (`crates/hylla-cli/src/cmd/ingest.rs:200-215`, `crates/hylla-mcp/src/tools/ingest.rs:940`).
  - Structural mode refuses embeddable content rather than labelling it.
  - There is zero mode marker on nodes or artifacts.
- **I5a (structural label):** `hylla-model`, `crates/hylla-storage-libsql/src/schema.rs`, `pipeline.rs`, CLI and MCP `ingest.rs`. Observable: a structural ingest publishes, and its node and artifact metadata state that embeddings and summaries are absent.
- **I5b (FULL mode):** chains the declared enrich workflow after the ingest commits (see Q11). Observable: one FULL ingest of the fixture ends with every eligible node summarised and embedded.

**I7 · EPUB routes to the PDF-only loader (M-L; scope question Q10)**
- **Evidence:** `DOC_ONLY_EXTENSIONS = ["pdf","epub"]` (`crates/hylla-ingest/src/router.rs:22`). The only `DocLoader` is Pdfium (`crates/hylla-doc/src/loader.rs:124-188`).
- **Files:** `crates/hylla-ingest/src/{router.rs,runner.rs}`, a new loader in `hylla-doc`, and loader wiring (`crates/hylla-mcp/src/tools/ingest.rs:1104` plus the CLI and fe-api). A new dependency is the orchestrator's to acquire.
- **Proving observable:** a real EPUB fixture ingests into chapter/section nodes with declared prompts.

**ICKPT-M · Rebuild migration for a permissive CHECK (M, risky)**
- **Evidence:** the columns are added with `ALTER` only (`crates/hylla-storage-libsql/src/schema.rs:454-480`). There is no rebuild anywhere.
- **Files:** `schema.rs` plus its tests.
- **Proving observable:** a database created with the pre-fix CHECK is rebuilt, and a malformed row is refused afterwards. A kill in the middle of the rebuild leaves the table intact.

**U · A uuid on every row (DL-321) (L, split into three)**
- **Evidence:**
  - settings.db: 14 tables lack a uuid (`crates/hylla-settings/src/migrate.rs`: `settings` :92, `harness_profiles`, `prompt_templates`, `workflow_defs` :123, `trusted_paths` :141, `workflow_events` :162, `lsp_servers`, `gdd_sessions`, `usage_skills`, `agent_routes`, `summary_granularity`, `prompt_groups`, `workflow_composites`, `artifact_roots`).
  - audit.db: no table has one.
  - corpus: zero `uuid` hits in `crates/hylla-storage-libsql/src`.
- **U-settings:** `migrate.rs` v31. **U-audit:** the audit migration. **U-corpus:** `schema.rs` plus the apply and read paths; work.db rides on the corpus adapter.
- **Proving observable:** a per-database test enumerates `sqlite_master` and asserts every table has a non-null uuid on every row.

### D. Concept mapping and search

**C1 · E8a: the link path uses exact sense ids (M)**
- **Evidence:** `ordered_ids` rebuilds legacy slug ids (`crates/hylla-concept/src/handlers/link.rs:214-226`), so an analogy edge can never reach a homonym sense.
- **Files:** `crates/hylla-concept/src/handlers/link.rs`, `crates/hylla-concept/src/analogy/prefilter.rs`, the caller in `crates/hylla-mcp/src/tools/concepts.rs`.
- **Proving observable:** a real-libsql test links two homonym senses by uuid.

**C2 · Concept verdict runs as a spawned harness agent (DL-193, DL-351 item 3, DL-353 item 4) (L)**
- **Evidence:** `hylla_link_corpus` builds `ChatAnalogyJudge` over an OpenAI-compatible `ChatModel` (`crates/hylla-mcp/src/tools/concepts.rs:958-968`). There is no concept workflow definition; only `enrich.json` and `plan-build-review.json` ship.
- **Files:** a new `crates/hylla-workflow/definitions/workflows/<concept>.json`, its prompts, seeding, `concepts.rs`, `crates/hylla-concept/src/analogy/verdict.rs`.
- **Proving observable:** a verdict row whose audit run is a harness spawn on the declared route. No chat endpoint is contacted.

**C3 · E7c: refine tool plus lowering wiring (M; scope question Q5)**
- **Evidence:** `hylla_concept::lower` and `apply_concept_refine` have test callers only. There is no refine tool, and the pinned view refuses it (`crates/hylla-mcp/src/tools/skill.rs:2128`).
- **Files:** `crates/hylla-mcp/src/tools/concepts.rs`, `crates/hylla-mcp/src/registry.rs` (a Wm lock entry), `crates/hylla-mcp/src/authority_gate.rs`.
- **Proving observable:** a stdio refine lands whole across scopes. An injected mid-way fault leaves zero partial scopes.

**S1 · Vector search ranks through the blend (M)**
- **Evidence:** the MCP vector leg (`crates/hylla-mcp/src/tools/search.rs:520`) and the fe-api vector leg (`crates/hylla-fe-api/src/api.rs:722`) call raw `vector_search` with no blend, so a refuted node ranks on cosine distance alone.
- **Files:** `crates/hylla-search/src/vector.rs`, `crates/hylla-mcp/src/tools/search.rs`, `crates/hylla-fe-api/src/api.rs`.
- **Proving observable:** a refuted node is demoted below an equal-distance clean node on both surfaces.

**S2 · Concept-group reads honour the pin (S)**
- **Evidence:** the concept `NodeQuery` is unpinned (`crates/hylla-search/src/analytics/concept_group.rs:125-129`), and fe-api calls the unbounded `get_concept_group` (`api.rs:953`).
- **Files:** those two files.
- **Proving observable:** a concept retired after the pin is absent from a pinned read.

**S3 · MCP accepts a query with no pin (M)**
- **Evidence:** `version_pin` is a required string (`crates/hylla-mcp/src/tools/search.rs:379`). HYLLA §1 says absence of temporal information IS the request for latest, on every surface.
- **Files:** `crates/hylla-mcp/src/tools/search.rs`, `crates/hylla-mcp/src/authority_gate.rs`.
- **Proving observable:** a stdio query with no pin returns open windows only, and a pinned lagom policy still overrides it.

**S4 · Topological community detection, the graphify-parity gate (L, split into two)**
- **Evidence:** the only hit for `louvain|leiden|modularity` is the disclaimer at `crates/hylla-search/src/analytics/concept_group.rs:31`.
- **S4a:** `crates/hylla-search/src/analytics/community.rs` plus `mod.rs`. Observable: deterministic communities on a planted-partition fixture, with a stated modularity.
- **S4b:** an MCP tool (`registry.rs`) plus the bench head-to-head against graphify.

### E. Workflows

**W1 · Devserver and Tauri resolve shipped composites (S)**
- **Evidence:** plain `WorkflowDefinition::load` at `crates/hylla-fe-api/src/router.rs:1641` and `app/src-tauri/src/settings_cmds.rs:824`.
- **Files:** those two.
- **Proving observable:** a stored definition referencing `judge` reads back on both legs.

**W2 · Composites become declarations instead of a compiled list (M)**
- **Evidence:** `SHIPPED_COMPOSITES` is `include_str!` at `crates/hylla-workflow/src/def.rs:520-523`.
- **Files:** `crates/hylla-workflow/src/{def.rs,lib.rs}` plus seeding. The `workflow_composites` table already exists.
- **Proving observable:** a composite inserted into settings.db resolves with no rebuild.

**W3 · Per-step retry, and exhaustion routes to a declared target (DL-311 (3)) (M)**
- **Evidence:** `retry` has zero hits in `def.rs`. `RetryPolicy` is run-wide (`crates/hylla-workflow/src/engine.rs:128-157`), and exhaustion simply fails the step (`:2183-2198`).
- **Files:** `crates/hylla-workflow/src/{def.rs,engine.rs,event.rs}` plus a schema bump.
- **Proving observable:** a step exhausts its declared retries and routes to the declared node, with a `step_retrying` event per attempt.

### F. GDD on a copy (DL-322)

**G0 · Design and plan for the paired copy (read-only planner) → G1..n builds (L overall)**
- **Evidence:**
  - No copy code exists; the only `temp_dir` use is the WAL (`crates/hylla-mcp/src/lib.rs:544`).
  - Edits land in place through `advance_working_set` and `promote_working` (`crates/hylla-mcp/src/tools/gdd.rs:2676…4652`).
  - Abandon writes the live tree directly (`gdd.rs:5847`).
  - The trust gate is DONE (`gdd.rs:3794`, called before every mutating leg).
- **Files:** `hylla-gdd`, `crates/hylla-mcp/src/tools/gdd.rs`, `crates/hylla-storage-libsql/src/{advance.rs,promote.rs}`.
- **Proving observable:** an edit session leaves the live checkout and live graph byte-identical until the merge; the merge is git first, then ingest of the merged commit.

### G. Frontend, accessibility and pins

**F1 · Accessibility checks actually run (Rule Zero 2) (split into two)**
- **Evidence:**
  - `app/tests/e2e/a11y.spec.ts` (axe) runs only in the skippable local `step e2e`. `ci_job.rs:354-379` runs no Playwright.
  - Eight a11y rules sit at `warn` in `app/biome.json:47-55`, and biome exits 0 on warnings, so they enforce nothing.
- **F1a (S-M, UI):** promote those rules to `error` and fix the violations (`app/biome.json`, `app/src/**`). Observable: `biome lint .` fails on a planted violation; screenshots after the fixes.
- **F1b (M):** a hosted job that runs the axe spec against the real devserver (`xtask/src/ci_job.rs`, `.github/workflows/ci.yml`). Observable: a planted contrast bug turns the job red.

**F2 · The desktop shows unserved languages (DL-356 item 2) (S, UI)**
- **Evidence:** `unserved_languages` appears only in `app/src/lib/hylla/types.ts:334`; no component renders it.
- **Files:** `app/src/features/graph/IngestLauncher.tsx` (INFERRED location).
- **Proving observable:** the real app ingesting a Ruby fixture names the language and its file count; screenshot read.

**F3 · Cosmos 3.4.1 bump (DL-323 item 3) (M, orchestrator does the bump)**
- **Evidence:** `app/package.json:63` is `3.3.0`.
- **Files:** the package manifests plus the scale spec, which takes the version as input.
- **Proving observable:** the DL-104 fixture capture compared against the retained 3.3.0 baseline.

**P1 · CI action pins (S, orchestrator verifies the versions)**
- **Evidence:** `.github/workflows/ci.yml:256` has `pnpm/action-setup@v4` and `ci.yml:261` has `actions/setup-node@v4`. Both run on the deprecated Node 20.
- **Files:** `.github/workflows/{ci.yml,release.yml}`.
- **Proving observable:** a pinned-SHA CI run with no Node-20 annotation.

### Lower priority

- **Q4 (M):** feature matrix and slim sidecar. Evidence: `xtask/src/size.rs:14, 38` still reports a SKIP, and `hylla-cli` has no `[features]`.
- **B4 (M):** speed and size at matched recall.
- **Hs2 via MCP/Tauri (S):** onboarding install exists as a CLI op only.

**MCP-STRICT (M) · every wire type refuses a field it ignores, every error conversion is exhaustive.**
Found by C1's review, measured across `crates/hylla-mcp/src`, and NOT c1's to fix — it spans files
several lanes hold.
- **25 `Deserialize` types carry no `deny_unknown_fields`**, so a misspelled key decodes clean and is
  dropped. Named by probe: `ingest.rs IngestParams`, `gdd.rs GddCommitParams`, `gdd.rs GraphEditParams`,
  `enrich.rs SubmitSummaryParams`, `settings.rs SettingsModelSetParams`, `shadow.rs ShadowMergeParams`,
  `audit.rs AuditQueryRunParams`, `authority.rs VersionPin`, `authority.rs VersionRange`, and every
  gdd edit-leg param. **Two are MUTATING surfaces — `hylla_ingest` and `hylla_gdd_commit` — where a
  misspelled parameter is a silently dropped write intent.**
- **Six sibling error conversions swallow a variant** the way `concepts.rs` did before c1 fixed it:
  `search.rs:112`, `enrich.rs:162`, `ingest.rs:363`, `shadow.rs:137`, `skill.rs:147` send caller
  faults as untagged `internal_error`; `card.rs:153` has the INVERSE hazard, shipping a genuinely
  internal fault as the caller's. Measured disagreement today: `ZeroBound` is `invalid_params` +
  `invalid-bound` from `hylla_link_corpus` and an opaque internal from `hylla_search`.
- **Proving observable:** a decode probe with a positive control over every param type, and a
  compile probe per conversion — a new variant must fail to COMPILE, not fall through.

---

## 2. Parallel waves

**How ordering is decided.**
- Every unit runs in its own lane (`worktrees.py create`) with its own build dir.
- The rule "never mutate a crate while another agent runs its suite" applies per tree, so separate lanes do not trip it.
- The serializers named below are shared files (plus Q-rulings and the in-flight tooling lanes); each is stated as `unit ← what it waits on (the file or ruling)`.

**Wave 1: 19 units, all file-disjoint**
- K-a (`crates/hylla-work/src/lib.rs`)
- K-c (`packaging/lagom/*`, new CLI cmd file, `crates/hylla-cli/src/cmd/mod.rs`)
- M1 (`crates/hylla-mcp/src/lib.rs`)
- H1 (`crates/hylla-harness/src/adapters/claude.rs`)
- W1 (`crates/hylla-fe-api/src/router.rs`, `app/src-tauri/src/settings_cmds.rs`)
- W2 (`crates/hylla-workflow/src/{def.rs,lib.rs}`, definitions)
- I1 (`crates/hylla-gdd/src/reingest.rs`)
- I3a (`crates/hylla-ingest/src/{embedding.rs,split.rs,report.rs}`)
- ICKPT-M (`crates/hylla-storage-libsql/src/schema.rs`)
- U-settings (`crates/hylla-settings/src/migrate.rs`)
- U-audit (`crates/hylla-audit/src/migrate.rs`)
- S1 (`crates/hylla-search/src/vector.rs`, `crates/hylla-mcp/src/tools/search.rs`, `crates/hylla-fe-api/src/api.rs`)
- S4a (`crates/hylla-search/src/analytics/community.rs` plus `mod.rs`)
- C1 (`crates/hylla-concept/src/handlers/link.rs`, `analogy/prefilter.rs`, `crates/hylla-mcp/src/tools/concepts.rs`)
- F1a (`app/biome.json`, `app/src/**` fixes). Kanban files are excluded here so K-e does not collide later.
- G0 (read-only planner)
- P1 (`.github/workflows/*`)
- I7, only once Q10 is ruled (`crates/hylla-ingest/src/{router.rs,runner.rs}`, `hylla-doc`)
- F3, orchestrator bump plus the scale spec (`app/package.json`, graph e2e)

**Wave 2**
- K-b ← K-a (the model) and M1 (both are `hylla-mcp`; different files, but K-b's stdio test needs the server identity)
- K-g ← K-a
- K-d ← K-a, W1 (`router.rs`, `settings_cmds.rs`)
- M2 ← M1 (`crates/hylla-mcp/src/lib.rs`)
- W3 ← W2 (`def.rs`)
- I2 ← Q1, I3a (`pipeline.rs`)
- S2 ← S1 (`api.rs`)
- C2 ← C1 (`concepts.rs`)
- H2a ← U-settings (`migrate.rs`)
- U-corpus ← ICKPT-M (`schema.rs`)
- F2 ← F1a (FE files)
- F1b ← P1 (`ci.yml`) and the tooling lanes landing (`ci_job.rs`)

**Wave 3**
- K-e ← K-d
- W4 ← K-g (`crates/hylla-runtime/src/lib.rs`) and Q7
- S3 ← S1 (`crates/hylla-mcp/src/tools/search.rs`)
- S4b ← K-b (`registry.rs`) and S4a
- C3 ← C2 (`concepts.rs`), K-b (`registry.rs`) and Q5. This puts C3 after S4b, because S4b also edits `registry.rs`.
- I3b ← S2 (`api.rs`), K-d (Tauri files) and I2
- H2b ← H2a, K-d (`settings_cmds.rs`)
- I5a ← U-corpus (`schema.rs`), I2 (`pipeline.rs`)
- G1..n ← G0, I1 (`crates/hylla-mcp/src/tools/gdd.rs`)

**Wave 4**
- K-f ← K-b, K-c, K-e, K-g, M2
- I4 ← I3b (constructors), I5a (`pipeline.rs`)
- I5b ← I4 and Q11
- I3c ← I3b
- Q4 and B4 are last, because Q4 feature-gates every CLI file.

**Other constraints that bind the waves:**
- `crates/hylla-mcp/src/registry.rs` order: K-b → S4b → C3.
- `crates/hylla-fe-api/src/api.rs` order: S1 → S2 → I3b.
- `crates/hylla-ingest/src/pipeline.rs` order: I3a (if it touches `:1452`) → I2 → I5a → I4.
- The foundation ratchet refuses above load 48. Do not run the gate while a wave builds the phone app.

---

## 3. Questions for the developer

1. **U6 / Q3 status is contradictory.**
   - `KNOWN_RED.txt:5` says "Q3 ruling pending", while HANDOFF §6 says Q3 is superseded by your per-branch ruling.
   - Options: (a) drop the checkout-divergence refusal, since ingest already reads the branch's blobs and builds the LSP workspace from them; (b) keep refusing.
   - **Recommendation:** (a).
2. **DL-331 item 5: the non-agent command step.**
   - Options: a sixth Node primitive, which breaks INV-209; or a declared harness kind whose argv is the command and which has no model.
   - **Recommendation:** the declared harness kind. It keeps five primitives and reuses the isolation and audit that already exist.
3. **What a container embeds in ENRICHMENT mode.**
   - DL-328 says its own content; DL-348 item 6 says only its summary, and there is none in this mode.
   - Options: embed nothing and label it; embed the content anyway; refuse the mode for containers.
   - **Recommendation:** embed nothing and label it. After DL-351 item 4 a container holds no bytes of its own, so "its own content" is ill-defined.
4. **Who appears in the unserved-language report (DL-356/DL-348).**
   - Today languages declared `requires_server:false` are exempt, and text and doc routes are not counted (`crates/hylla-ingest/src/pipeline.rs:2005-2029`).
   - **Recommendation:** keep the declaration-driven exemption, and make the desktop show the report (F2).
5. **RM32 / DL-260 defers the Extract, Refine and CrossJudge consumers, yet HANDOFF lists refine lowering as unwired MVP work (E7c).**
   - Is the refine tool (C3) MVP?
   - **Recommendation:** ask for your explicit word. Until then C3 stays queued and unstarted; it is not dropped.
6. **The search blend leaves out trust/confidence ("OQ3", `crates/hylla-search/src/rank.rs:207-212`), while HYLLA and INV-006 say veracity × trust × activation.**
   - **Recommendation:** add trust as a declared weight, seeded at 1.0.
7. **How the audit agent is invoked (W4).**
   - Options: a compiled post-run spawn; or a step in a shipped, declared workflow definition.
   - **Recommendation:** the declared step, per HYLLA's first rule.
8. **A workflow definition viewer/editor in the desktop app.**
   - The Tauri `workflow_upsert/list/get` commands have no frontend caller, and `RunWorkflowDialog` takes a free-text id.
   - Your note says to redesign workflows with you first. Is this MVP, and when?
9. **Pinning the toolchain and actions.**
   - `rust-toolchain.toml` says `channel = "stable"`, jobs use `dtolnay/rust-toolchain@stable`, and actions are pinned to major tags.
   - The §2 72h rule binds all of these; DL-357's wording covers manifests only.
   - **Recommendation:** pin the toolchain to an exact version and actions to full SHAs.
10. **EPUB in MVP.**
    - Options: build a real EPUB loader (ebooks are named in DL-348 items 1-2); or refuse EPUB with a typed error.
    - **Recommendation:** build the loader. Refusing it narrows scope, which only you can do.
11. **FULL ingest shape.**
    - Options: run harness summaries inside ingest; or have ingest commit, then run the declared enrich workflow.
    - **Recommendation:** ingest then enrich, since levels never schedule work.
12. **An MCP query with no pin.**
    - Make `version_pin` optional, with absence meaning open windows, while lagom policies still pin?
    - **Recommendation:** yes.
13. **Your earlier open questions, restated:**
    - LSP in the enrichment route's deny set, and whether defaults split by role.
    - Q6: language-server trust binding.
    - Process fork (A)/(B).
    - Safeguards 1 and 3-7.
    - Founding requirements M1-M6.
    - Triage rulings for cascades 31-62.

