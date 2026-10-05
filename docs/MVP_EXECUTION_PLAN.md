# MVP EXECUTION PLAN — unit specs + tracks

> Drafted 2026-07-12. Its wave framing is SUPERSEDED by `docs/evidence/QUEUE_2026-09-23.md` (the
> order of work) and `docs/evidence/MVP_OWED_MAP_2026-09-21.md` (the measured owed map); this
> document remains authoritative for unit specifications/tracks S/Sk/Em/Hs/V/Q/G. Its own status
> words are from July and are not state — re-derive from git before acting on any row.

> Integrates `docs/PLATFORM_VISION.md` (items 1–8 = MVP scope; 9–13 roadmap-excluded); the
> track A U1–U9 / B E1–E8 / N N1 / C GDD framing originated in a now-archived plan
> (`docs/archive/REMEDIATION_AND_ENRICHMENT_PLAN.md`, HISTORICAL — provenance only). Method
> current: runtime-specific orchestration from `HYLLA.md` (sole authority; `CLAUDE.md` is a pointer) (Claude
> Code), adversarial QA pairs, orchestrator-only Git, Graphify-first, quiet-tree gate +
> Graphify refresh every checkpoint. Status and sequencing below are overridden by §0-A.

## 0-A. Active completion/sequencing overlay (2026-07-27; DL-98..132; E4C-1B0 published)

This overlay is the execution authority inside this unit-spec document. Older wave prose below
is retained as design history and must not be used to infer current completion.

**Precondition for any Hylla dogfood ingest (DL-494 item 1):** ingest is first proven on the fixture
repos and shipped in the stable app, so the developer can see and navigate their graphs; then
graphify parity on the fixtures; then a structural + embeddings-only ingest of Hylla. Measurement
ingests in scratch data folders are allowed and are not dogfooding.

```toon
active_units[36]{unit,status,dependency_or_gate}:
  MCPID,PENDING,"DL-137: crates/hylla-mcp never overrides rmcp's default get_info/server_info (rmcp handler/server.rs:389-391 returns ServerInfo::default(), name/version from CARGO_CRATE_NAME/CARGO_PKG_VERSION), so Hylla's MCP server advertises itself to EVERY client as `rmcp` 2.1.0 instead of `hylla`. Byte-confirmed: no get_info/server_info/ServerInfo in hylla-mcp/src. Small bounded fix; affects client-visible identity and any harness/telemetry keyed on serverInfo. Not protocol-version related — 2025-11-25 is rmcp LATEST in both 2.1.0 and 2.2.0"
  ICKPT,LANDED,"the durable two-transaction ingest checkpoint + atomic publication protocol is COMMITTED and tracked: crates/hylla-storage-sqlite/src/ingest_checkpoint.rs (3872L) and artifact_mutation.rs (728L), crates/hylla-ingest/src/pipeline/checkpoint_digest.rs and src/code_only.rs, plus edits across hylla-storage traits/error, libsql apply/schema/vector/mapping/artifact/advance/reconcile/promote, hylla-ingest pipeline/report, hylla-fe-api api.rs and the test-support contract. eb44af3f and 57645002 land the superseded-checkpoint refusal and its abandon remedy per DL-240; 0d926b0c makes three tautological oracles able to fail. ICKPT-CHK's NULL-propagating CHECK fix is included; ICKPT-M remains the open migration backstop. The <=4-production-file cap this row once invoked is REPEALED by DL-241 and DL-242 - one seam and one oracle is the unit, and counts are telemetry"
  ICKPT-CHK,LANDED_LOCAL_REVIEWED,"the ONLY reviewed slice. schema.rs publication_mapping_* CHECK was NULL-propagating: SQLite accepts a CHECK evaluating to NULL, so `NULL IN (...)`/`NULL = x`/`NULL >= 0` made violating rows silently ACCEPTED. Fixed by an explicit IS NOT NULL guard before every nullable comparand (FALSE AND NULL = FALSE), closing the failing test plus three further silently-accepted shapes. Opus builder + Sol HIGH falsification + orchestrator byte-verification; 374/374 confirmed three ways incl. contract suite. Class sweep found no other unenforced CHECK"
  ICKPT-M,PENDING,"migration backstop for the ICKPT-CHK class. ALTER TABLE ADD COLUMN (schema.rs:451-458) can never install a table-level CHECK and SQLite cannot add one to an existing table, so a database created with the permissive CHECK keeps it forever; the ingest_checkpoint.rs checkpoint read hydrates before replacement, so ONE malformed row is persistent artifact-level ingest denial. The ingest_checkpoints table IS in the current schema (schema.rs `CREATE TABLE IF NOT EXISTS ingest_checkpoints`), so which databases can carry the pre-fix CHECK must be re-derived from schema history before calling this victimless; G12 starts from empty current-schema DBs. Required before this table ships in any form that must tolerate pre-fix databases; needs a table-rebuild migration = own RISKY unit with crash-safety analysis"
  SVCHK,PENDING,"schema.rs:127-136 snapshot_versions declares NULL-paired version/scheme in the module doc but carries NO CHECK enforcing it. NOT the 3VL class (no CHECK exists to evaluate NULL) — an absent constraint. Deliberately unfixed: ensure_snapshot_version_scheme_column intentionally leaves legacy rows version-with-NULL-scheme so mapping hydration fails loud (F8). Adding a naive CHECK is a POLICY change and needs a developer ruling, not builder discretion"
  E4C-1,IN_PROGRESS,"d9a007c+dd15911 land typed provider authority + one-pass full model/provider resolution with provenance and no secret read; E4C-1B0 is published and exact-SHA CI-green at 5c0bef94/run 30312882669: one CLI cascade resolves data dirs plus models.embed_content width before shared schema creation/reopen, with wrong-width and missing-dimension probes; E4C-1B1E fixes explicit embedding/enrichment eligibility without excluding contentless doc roots; E4C-1B1R lands reject-capable production embed/events; split integration remains E4C-1B2 after EM2B"
  E4C-1B0F,PENDING,"bounded follow-up for the remaining Tauri and devserver corpus openers: resolve the same model width before Storage::ensure_schema and preserve each surface's existing path/settings authority; no provider/auth/network work; required before those surfaces can claim vector-capable E4C bootstrap"
  Em5C,PENDING,"general settings-aware consumer cascade: define and wire the ruled defaults<TOML<settings.db<env precedence for model consumers without letting E4C-1B0 invent a private settings overlay; preserve provenance and fail-loud shadowing; separately capped because the settings consumer substrate is not landed"
  Em5K,PENDING,"hylla-config prefix/key-enumeration or equivalent typed presence API so an empty or unknown-only models.embed_content table cannot be mistaken for true absence; fail loud on unknown model leaves; required before full model-config acceptance, separately capped from the two-file E4C-1B0 bootstrap"
  AF32,LANDED_PUSHED_CI_GREEN,"09cab6d+b7e4876: InitializeContent CAS + independent-libsql simultaneous MISS/blank handler proof; 0c25dc1/run 30148178750 green"
  CS1,LANDED_PUSHED_CI_GREEN,"4450953..e848422 / DL-116..117: exact corpus NodeId identity; immutable NodeCore.name slug; grandfathered legacy IDs; caller-stable UUIDv4 opaque homonyms; typed zero/one/many resolver; batch-preflighted exact submit; exact alias/expresses and pure refine; strict MCP Auto/Exact/New + canonical sense_id + structured atomic ambiguity; no DDL/row rewrite; exact-ID analogy/link remains E8; quiet gate green at 2,349 tests + 94.81% line coverage + 36.88/38 MiB; 8a9c4d9/run 30156346487 green"
  E7a,LANDED,"pure refine core + ConceptAlias + alias-aware resolve, converted by CS1-D to exact-ID typed inputs/plans; storage lowering remains E7b"
  E7b,IN_PROGRESS,"E7b-1 de8b732 lands exact ConceptMutation CAS substrate; d6d178e routes production expresses through fresh-anchor CAS and proves real two-handle submit-vs-prune exclusion; DL-120 approves a typed atomic multi-scope concept transaction; E7b-2B1 storage primitive then E7b-2B2 handler/lowering remain"
  E7c,PENDING,"strictly after E7b; wm inventory lock + authority funnels"
  FE3a,LANDED,"cosmos projection + verified @cosmos.gl/graph@3.3.0 pin"
  FE3b,LANDED_PUSHED_CI_GREEN,"DL-108/109: isolated durable output; six exact live samples 28.2–37.4ms at 65,275; 28/28 evidence files independently audited; headed affected locks 37 passed / 23 intentional skips; quiet Rust gate 2,295 + 94.73% + 36.77/38 MiB; 2463d39/run 30134865586 green"
  FE3c,LANDED_PUSHED_CI_GREEN,"FE3c-A/B landed previously; FE3c-C 16aefb58 locks canonical hylla@main 65,275/72,896 identity, exact NodeId/index + selected/neighborhood/link RGBA, camera focus, bounded continuation/drained/empty/error search behavior; live search.spec 12/12 across mobile/exact-768/desktop; canonical DB hash unchanged; 94063623/run 30240558977 green"
  FE3d,PENDING,"strictly after FE3c; remove Sigma because Cosmos supersedes it, then measure the actual size delta + explicitly rebaseline the goal (test seam moved to FE3b-B so FE3b can be green)"
  EM2B,PENDING,"atomic branch-pinned split ChangeSet"
  Q4,PENDING,"CLI feature matrix + slim-sidecar rebaseline"
  Em4f,LANDED_PUSHED_CI_GREEN,"91f6001: atomic create-only setting path + explicit edit upsert; self-built per-worker real devserver/on-disk DB/restart/CORS/teardown lock; 18/18 mobile/tablet/desktop live; 3d67756 adds bounded SQLite BUSY/LOCKED retry around the same atomic insert after a full-load race; 85/85 + causal lock/stress; checkpoint 8641299/run 30171933212 green"
  PR1a,PENDING,"DL-114: M0 effective-prompt authority/provenance + non-concept code/document/paper production wiring; RISKY, <=4 files"
  PR1b,PENDING,"strictly after PR1a: persisted paper/book/ebook kind + real PDF/EPUB routing and prompt selection; current EPUB incorrectly routes to the PDF-only loader and two ordinary PDF tests return early as PASS when Pdfium is absent; RISKY slices, <=4 files each"
  PR1c,PENDING,"strictly after PR1a; CS1 prerequisite satisfied: sense-safe concept taxonomy/wiring/provenance; RISKY, <=4 files"
  WF5C,PENDING,"NOT MVP AS WRITTEN (DL-417: MVP is Claude Code only): every item in this cell is Codex work and none is owed before G12; the Claude allowlist floor the lane/harness row assigns to WF5C is the only part still owed — generated native Codex profile/tool-inventory pin + forbidden built-in shell/file/git absence proof + deterministic canary/evidence composition; NCA exclusively owns durable server-side MCP run/call lifecycle; headless codex is forbidden; RISKY slices, <=4 files; before G12"
  FEQ1,LANDED_PUSHED_CI_GREEN,"ec0940ce..dd5b9ba8 establish app-root format coverage plus bounded semantic/mechanical repair; 6abe6375 and e3e72635 close accessible slider/Theme consumer findings; lint ./src = 412 files / zero diagnostics and format . = 413 / zero drift; b8d4d41/run 30230251487 green"
  APP_FS_AUTH,LANDED_PUSHED_CI_GREEN,"d0b0a682+c00a60b2: bounded Tauri filesystem-watch lease authority and SHA-versioned editor/file mutation causality under process-local app locks; no ordinary mutation cross-process, GDD graph+disk crash-atomic, or hostile-external-writer claim; b8d4d41/run 30230251487 green"
  APP_EXPLORER_AUTH,LANDED_PUSHED_CI_GREEN,"54004326+3dbf07ed+17940028 land replay-safe frontend watch session, production useFileTree barrier/read/lease integration, and direct FileExplorer/DnD interaction authority with committed tests; b8d4d41/run 30230251487 green"
  APP_THEME_AUTH,LANDED_PUSHED_CI_GREEN,"3f210543..a42a5a83 land durable Tauri authority and strict replay-safe client; 47757227 proves exact delete/restore provenance; e3e72635 closes monotonic ThemeProvider plus queued Settings select/import/delete/repair consumers; Windows-specific durability branches remain static-only locally; b8d4d41/run 30230251487 green"
  APP_BRAND,LANDED_PUSHED_CI_GREEN,"542e2b2 installs exact bare-repository-sourced SVGs commissioned by the developer and owned by Hylla, Inc. under app/assets/brand and derives active web/Tauri icons with provenance; repository/app use is owner-authorized; commissioned artist identity and separate trademark registration/status are unrecorded; b8d4d41/run 30230251487 green"
  QJS1,LANDED_PUSHED_CI_GREEN,"73d5b1b: fail-loud rejects inclusive 1,970,000..=2,040,000 before runtime/allocation; 0c25dc1/run 30148178750 green; retain until audited upstream closure"
  E8,PENDING,"after pending E7c; E6/CS1/R7 workflow hosting/provider authority landed; serialize behind E4C-1/Q4 on hylla-cli/src/cmd/ingest.rs; current link path remains caller-authored, slug-reconstructing, authless, without check_write, and has no standing trigger; E8 owns exact-ID/provider-authorized prefilter/verdict/link conversion plus write funnel"
  WFAUTH,IN_PROGRESS,"WFAUTH-1 465009b3 is pushed/CI-green: serve binds exact session/shadow identity and fails partial/hollow authority before startup; WFAUTH-2 upstream argv materialization → WFAUTH-3 pair-shaped pinning → G12b projection parity remain; 94063623/run 30240558977 green"
  NCA,IN_PROGRESS,"NCA-1 cc62e715 is pushed/CI-green: no-DDL durable Running/Pending lifecycle, BEGIN IMMEDIATE gapless sequence allocation, exact finalization, typed malformed-state rejection, orphan-promotion compatibility; NCA-2 interceptor → NCA-3 serve/stdio lifecycle → NCA-4 stale-session reporting remain; 94063623/run 30240558977 green"
  MCPR,LANDED_PUSHED_CI_GREEN,"MCPR-1 c3ab86c9 pins and hides hylla_search.reinforce=false for the researcher while preserving production default-on behavior; source tests 18/18 and live configured release lagom validation/adversarial pin/zero-activation probes pass; 94063623/run 30240558977 green"
  GPAR,IN_PROGRESS,"stats/shortest-path/god-nodes/concept-group membership/FTS cursor are landed; GPAR-PRE owns real concept-group summaries, raw graph-nav work bound, token-budget contract, post-E4 production hybrid query/blend, and later nav shape; G12-GPAR-PROOF runs inside the mandatory G12 stop on its fresh corpus, never as a prerequisite to creating that corpus"
```

Checkpoint publication note: policy commit `4bfce56` is pushed, but its run 30138230310
failed the real GDD delete/edit race recorded in DL-112. Bounded correction `4a482b6` and
handoff audit correction `08e7145` are pushed; exact replacement run 30140582072 is green
(lint 2m32s, test 10m09s). AF32 and QJS1 are pushed/CI-green under DL-115 at `0c25dc1`;
exact run 30148178750 passed lint in 3m06s and nextest in 9m36s.
CS1's quiet gate is green: env-guard, fmt, all-target/all-feature clippy,
clean-target standalone all-feature `--no-run`, six serial foreground partitions totaling
2,349 passing tests with 17 intentional skips, 94.81% line coverage, and 36.88/38 MiB
full-CLI size; slim sidecar remains the honest Q4-pending SKIP. Checkpoint `8a9c4d9` is
pushed and exact-SHA CI-green in run 30156346487 (lint 3m23s, nextest 11m24s).
The first post-CS1 implementation checkpoint is pushed at full SHA
`961852306bf33e5247f9024d51f894eac7a30a8e`; exact run 30161306333 is green
(lint 3m47s, nextest 10m01s). Its local quiet gate covered 2,358 passing tests / 17
intentional skips, 91.10% line coverage, 36.93/38 MiB full-CLI telemetry, full app
unit/type/lint/build, and the 18/18 real-backend Em4f viewport matrix.
AF34 retains the unclaimed cross-process/path-alias/crash-atomicity redesign.

Publication boundary after DL-123: full SHA
`b8d4d41c7bc48c81a767dc9056f0ba15aec4df4b` is pushed to `origin/main`; exact GitHub
Actions run 30230251487 is GREEN (lint 2m40s, nextest 10m10s). `HEAD == origin/main` and
the worktree was clean at verification. Its quiet gate passed env-guard, fmt,
all-target/all-feature workspace clippy, fresh-target standalone all-feature nextest
discovery, and six serial partitions totaling 2,374 tests. Coverage measured 94.81%
regions / 95.47% lines; full CLI measured 36.94/38 MiB and the slim sidecar remained the
honest Q4-pending SKIP. Frontend passed 64 files / 652 tests + 3 intentional skips,
typecheck, 412-file zero-diagnostic lint, 413-file zero-drift format, and production build.
Startup goals passed; total client JS measured 1.70 MB gzip, 144.38 kB above the 1.56 MB
goal, with Sigma removal/remeasurement still owned by FE3d. Numeric size/speed values
remain goals under HYLLA.md §3/DL-111. Graphify was refreshed after every checkpoint
commit. After first-wave NCA-1 commit `cc62e715`, it reports 14,836 nodes / 40,141 valid
edges / 629 communities, zero missing/dangling/exact-duplicate edges, and three retained
self-loops. This governance reconciliation requires its own post-commit Graphify refresh;
the grouped checkpoint still requires a quiet gate, push, and exact-SHA hosted-CI proof.

Current product lanes after the DL-125 first-wave local checkpoint:
`E4C-1B0→E4C-1B1E→E4C-1B1R` ∥ `E7b-2B1→E7b-2B2→E7c` ∥
`FE3d` ∥ `WFAUTH-2→WFAUTH-3→G12b` ∥
`NCA-2→NCA-3→NCA-4` ∥ `GPAR-PRE` ∥
`EM2B→E4C-1B2` ∥ `Q4` ∥
`PR1a→(PR1b ∥ PR1c)` ∥ `WF5C` ∥ `E8`;
FEQ1 and the bounded Explorer/Theme/branding authority checkpoint are pushed and exact-SHA
CI-green through `b8d4d41`. FE3c-C, WFAUTH-1, NCA-1, and MCPR-1 are published and
exact-SHA CI-green through `94063623`/run 30240558977. FE3d and the
other listed product lanes remain, so neither frontend completion nor MVP completion is
claimed. Do not dispatch the next wave until the developer resumes after this required
handback. Later waves do not inherit green status.
E4C-1B reject-capable production wiring cannot precede the config-aware vector-schema
bootstrap or the explicit eligibility correction; its split-policy integration waits for
the approved ChangeSet-producing EM2B structural core: a typed optional persisted
`SplitState` carried with node time-travel reads. The architecture is ruled; implementation
still requires separately capped NodeCore/schema/apply/read/literal migrations.
STALE: this paragraph describes developing Hylla under a Codex orchestrator, a route no longer used.
The developer's built-in-subagents-only ruling supersedes the former headless `codex exec`
WF5C/G12 route. Native development MCP is configured through trusted `.codex/config.toml`
and becomes visible only after a Codex restart/new task; the running task cannot hot-load it.
Native calls must be audited at the Hylla MCP server boundary so root and inherited built-in
subagents produce durable rows without pretending the headless adapter was exercised.
NCA-1's no-DDL live audit lifecycle is locally landed. The remaining capped chain is NCA-2
central `call_tool` interceptor, NCA-3 serve identity/stdio-EOF lifecycle, then NCA-4 loud
stale-session reporting; the existing schema carries pending intent, so no new DDL is
required.
Graphify package and installed-skill versions: read them from `graphify --version`, which warns on
skew (HYLLA.md §7); `graphify install` closes a skew. Product parity remains pending
the explicit GPAR slices and a same-source, same-fresh-corpus bake-off at G12.
E8 starts after pending E7c; its other named prerequisites—E6, CS1, R7 workflow hosting,
and provider authority—are landed. It does not wait for unrelated lanes, but its
`hylla-cli/src/cmd/ingest.rs` file ownership serializes behind E4C-1/Q4. E7b-2A's
production submit guard is pushed/CI-green; E7b-2B
must not lower partial per-scope refine writes. DL-120 approves the typed multi-scope concept
transaction shape; its bounded implementation and proof remain.
QJS1's pushed implementation satisfies its pre-G12 safety
prerequisite. Known
integration fences are E4C-1/Q4/E8 (`hylla-cli/src/cmd/ingest.rs` + CLI/Cargo) and E7c/EM2B
(MCP registry); PR1a precedes both PR1b and PR1c, while PR1c shares concept surfaces with E7.
Every slice requires file-real planning before
concurrent dispatch.
Every RISKY unit splits at plan time when no single observable serves its whole acceptance array (DL-241/DL-242); file and symbol counts are reported telemetry, never a split trigger.
After all pending lanes, PR1a/b/c, WF5C, and E8 are green—and landed QJS1 remains enforced—
G12 identity-verifies and deletes the
separately named legacy dogfood file, protects the FE3b fixture, then allocates a dedicated
fresh `HYLLA_DATA_DIR` with empty corpus/settings/blobs/audit/GDD-WAL state and explicit MCP
blob root. It reingests the reproducibly generated, hash-asserted real Git history + raw mixed
document corpus. **WF-4 G12 dogfood = mandatory stop + major handoff**.

## 0. Rulings ledger

RESOLVED this session: React-19 terax hard-fork (SolidJS dropped) · tillsyn merges as harness
layer (SPEC §1.1.20 amended: provider purity = CORE-crate invariant) · settings.db relational ·
omp = omp.sh (example harness; generic tuple; after MVP, DL-417) · fusion BOTH paths user-selectable ·
**R1 (biggest lever) RESOLVED**: thinking/summary = external harnesses headless; embeddings = own
openai-compat adapter, user-configured (terax has zero embeddings — verified). **Amended
(DL-478, DL-491 item 5):** summaries default to the direct OpenAI-compatible API route; Claude Code
stays available and is the GDD route.

ALSO RATIFIED 2026-07-12 (same session): workflow format = hybrid DAG + rquickjs JS hooks
(RUSTSEC sweep before pin) · terax = vendor snapshot into `app/` w/ LICENSE+attribution, local
upstream remote for cherry-picks; **current `app/` deletion APPROVED** · weighted graph = layers
1+3 in MVP, TrustRank propagation eval-gated · D data-dir rec · C 10-field tuple · R8 fence
⟪HYLLA_DATA⟫ · R9 defer stands · R6 → settings.db · R7 → workflow engine.

Pre-wave rulings resolved (R1–R9, e4615f2). RATIFIED 2026-07-12/13: versioning/GDD rulings
R-A–R-K (snapshot/version split, scaled GDD working snapshots, hylla_gdd_commit, typed query
predicates, branch model, lagom pinning, enforcement, crash recovery, roadmap adds, CLI
timestamp-default killed) — executed as Track V units below.

## 1. Workflow definition format (RATIFIED)

**Hybrid**: declarative typed DAG skeleton (serde JSON, stored in settings.db, statically
validated, renderable in FE graph/kanban, auto-triggers typed agents) + sandboxed **JS hooks via
rquickjs** (no-JIT QuickJS, rquickjs 0.12.1) at extension points: conditional predicates, dynamic
fan-out producers, custom fusion/judge reducers. Hook capability model = inject-only host fns
(spawn/query/judge/persist) — no fs/net/env ambient authority; ops/memory/timeout caps.
Why rquickjs over deno_core: small binary + fast builds in Tauri (V8 = heavy), no-JIT = smaller
attack surface; JS = max LLM-authoring reliability (kills Starlark option). deno_core = fallback
if TS-first/throughput ever dominates; wasmtime = fallback if guest-lang-agnostic required.
(rquickjs 0.12.1 pinned with advisory sweep, c3bd2c6.)

## 2. Worktree lanes

Bare root + sibling worktrees; `main/` = integration target. Orchestrator = sole git actor; lane
merges to main consent-gated per Bare-Root discipline. Branch = lane name.

```toon
lanes[7]{lane,surface,units,depends_on}:
  lane/core-remediation,"existing crates (mcp,fe-api,registry,enrich,zizmor…)","U1 U2 U3 U5 E1 E2 G0 then U7 U4 E3 E5 U9 G-units; then V1–V7 versioning redesign (PRE-MERGE, wave-1 close); ArtifactRef{artifact_id,branch} mandatory non-empty (one db, branch as filterable — NEVER artifact-copy-per-branch); graph/GDD tools expose branch+snapshot/version filter params uniformly for lagom pinning",main-after-wave-0
  lane/fe-terax,"app/ (terax snapshot) + FE TS only","vendor v0.8.5 snapshot; strip terax-app-specific; wire src-tauri→hylla path-deps; boot vs real backend; then panes: graph/search/artifact/settings-UI/kanban",wave-0(app-deletion consent)
  lane/persistence,"hylla-config + NEW hylla-settings","app_data_dir cascade; settings.db schema (settings, harness tuples, prompt templates, workflow defs); dev/prod -dev suffix + HYLLA_DATA_DIR; Tauri open_in_memory→persistent; migration for .hylla/",wave-0
  lane/harness,"NEW hylla-harness (+lagom gate)","MVP = Claude Code only; every codex and omp item in this row is AFTER MVP (DL-417). 10-field tuple; headless spawn (claude -p — NOT --bare, which forces API-key auth and would break the OAuth default; DL-155 / codex exec+CODEX_HOME / omp profile); tmp-dir isolation defeating MCP inherit; per-run MCP seed; output_mode parsers; lagom MintRecord gatekeeper; claude+codex+omp default profiles; lagom policies pin branch + snapshot/version bounds as FIXED tool args per spawn (agents structurally cannot read OR write other branches); default hylla-agent profiles ALLOWLIST-floor per DL-156 (NOT yet implemented — adapters/claude.rs still emits permissions.deny, omp has no removal surface at all; WF5C is the implementing unit): exact built-in allowlist excluding shell/exec/direct-file tools + sealed server-side MCP projection. Per DL-157/DL-160 this is the SHIPPED DEFAULT declaration (GDD MCP as its only file surface, hylla_gdd_commit as its only commit surface); user-authored workflows MAY explicitly declare other file/git surfaces and Hylla enforces and audits the exact declaration, never silently widening or substituting it",persistence(schema)
  lane/workflow-engine,"NEW hylla-workflow (+fusion, audit) + NEW audit.db store","DAG serde schema; rquickjs hook runtime (caps, injected ops); engine (resume, typed-agent triggers); kanban event stream; fusion naive path; bage unit-fusion (eval-gated flag); contribution-% log; MAST-style audit agent; tool-call audit persistence (§14.5): rundir transcript→audit.db on completion, config retention window + GC, per-workflow/agent/run query surface (§1.1.31); ALL hylla-internal agents (enrichment/summary + concept-mapping) spawn via hylla-harness isolated rundirs (§1.1.30) — wire that spawn path here + in enrich/concept integration",harness+persistence
  lane/weights,"hylla-model hylla-storage-sqlite hylla-search hylla-ingest","veracity f32 on NodeCore+Edge via apply(); Crossref-RW/OpenAlex retraction ingest; trust TrustRank side-table (incremental); activation side-table (non-versioned, hylla-search-owned); rerank score·g·h·r + UCB; per-model thresholds",wave-0(N1 + edge_family unit ordering)
  lane/gdd-e2e,"gdd/edit crates + tests/ + xtask","GDD leg completion (G-units after G0); Playwright suites vs live backend @ dogfood scale; harness smoke e2e (env-gated); xtask e2e target; NO-builtin-file-tools enforcement test (agents use GDD tools only)",core-remediation(G0)
```

### Track F — the founding ingest model (DL-345, DL-346, DL-348 items 1-10)

Credit: the developer's own 2023 fenec/python_parser work and his 2025 PLAN.md (`d726cd0f`), given
its vocabulary by Code-Craft / HCGS (Sounthiraraj et al., Cisco, arXiv:2504.08975). Unit table (one
seam, one oracle each), serializers and open questions:
`docs/evidence/INGEST_FOUNDATION_PLAN_2026-09-18.md`. Every oracle is a test in
`crates/hylla-foundation`, red until built; `cargo xtask foundation` fails unless the failures are
exactly `KNOWN_RED.txt`, and that list only shrinks (DL-348 item 10). Only the developer defers or
drops a unit's scope (DL-348 item 11). Each unit meets its DL clause, never a narrower one:
edges from the language server, a missing server refusing that language (item 1); level =
dependency level, artifact always the top, container rule OPEN (item 2); every dependant
re-summarised up to the artifact (item 3); artifact-root-relative ids (item 4); one declared branch
(item 5); per-language embedding units — functions embed content, containers only a summary
(item 6); content stored once and reproducible (item 7); exact search by default (item 8);
benchmarks against known-good baselines including graphify (item 9). U-DOC's check is
`cargo xtask doc-foundation`, run inside `cargo xtask ci`.

### Track S — static-analysis substrate (REQUIRED per SPEC §6.7.8/§6.2; unit definitions historical, landed status below)

The declaration-level graph EXISTS today (bage outline → node per declaration block, system-created
`contains`/import edges — NOT LLM-authored; polyglot via tree-sitter). MISSING = the tier-2
resource-site layer that makes prevention-by-graph-nav possible ("memory opened at X, used at
Y, never released"). This is unbuilt-REQUIRED, not new scope.

```toon
s_units[4]{id,unit,detail}:
  S1,"bage tier-2 node contract","extend hylla-io/bage (OURS) node contract to emit sub-declaration resource/lifecycle/concurrency sites as tier-2 blocks: Allocation, ResourceAcquisition, ResourceRelease, EarlyReturn, Panic/Throw, Defer/Finally, Spawn, lock/unlock (§6.2 MVP set); opt-in per language adapter; declaration-level floor unchanged"
  S2,"tier-2 ingest emission","hylla-ingest persists tier-2 nodes with contains parent-child + content-duplication invariant (§6.2); tier-2 = summary_required=false (§1.2.4.4 — NO LLM summary on sub-symbol nodes; summaries stay on tier-1 functions/methods/classes); edge sourcing per SPEC INV-063: tree-sitter within a unit, the LANGUAGE SERVER for every cross-file code edge with static resolution NEVER a fallback (DL-348 item 1), LLM only across the code-to-non-code boundary — structural edges NEVER LLM"
  S3,"§6.12 static checks","graph-nav analyzers over tier-2: resource open/close pairing (missing ResourceRelease), lock/unlock balance, concurrency; findings surfaced via skills (§6.13), never verdicts"
  S4,"drill-down deps (RM9 slice)","traverse open-source dep graph N layers (workflows, lockfiles) so a poisoned dep surface is navigable → dev pivots/pins the dep"
```

STATUS 2026-07-18: S1 LANDED (bage v0.8.0 tier2_sites §8b) · S2 LANDED as S2a/S2b/S2c
(content ca79f13, emission 8d253cf, enrichment-ineligibility 5da03ac) · S3 = S3a LANDED
(a1d0e24, hylla-checks tier2_pairing; presence-only, CFG → DEFERRED AF9) + S3b LANDED
(1ea4417, skill check-pack composition + registry port) · S4 LANDED (35e0875 within-corpus
dep graph; DL-59 194f425 surface subsystem production-wired). Track Xf (DL-45, cross-file
edges) COMPLETE: X0/XB1/XB2 LANDED (bage occurrence/scope facts §8b-§8d) · XH1 LANDED
(b89a07a, static module-path resolver — Resolution::Resolved|External|Ambiguous,
resolve/mod.rs) · XH2 LANDED (1e43c7a, cross-file import edges — DL-54 fixed-point
deny-by-default candidacy + conservative spans + member-suffix guards, link_imports
code.rs:1486; residuals AF10-AF12) · XH3 LANDED (14ca8f5, decl→decl references with the
resolve_decl_target target-binding uniqueness chokepoint code.rs:1284; residuals AF15) ·
XD1 LANDED (this unit — SPEC §1.1.11 + §6.7.8 amendment: static-resolution fallback tier
done properly, paper posture, AMBIGUOUS classes = golden known_gaps + AF10-AF15). DL-348 item 1
rules static resolution is NEVER a fallback for a code language, and Track F unit U9 DELETED it:
`resolve/mod.rs`, `link_imports` and `resolve_decl_target` are gone, a cross-file code edge comes
only from `crates/hylla-ingest/src/lsp/`, and the AF10/AF11/AF15 residuals refining that resolver
are VOID — no unit is owed against them. A walked language with no server and no declaration saying
it needs none is NAMED in `IngestReport::unserved_languages`.

### Track Sk — skill rename (RATIFIED 2026-07-13 DL-45; back to standard language) — LANDED

```toon
sk_units[1]{id,unit,detail,status}:
  Sk1,"skill rename sweep (ATOMIC docs+code)","crate hylla-skill; wire names hylla_skill_run/hylla_skill_list; SkillDef/SkillResult; SPEC §6.13/§6.14 + all normative docs swept; registry↔router parity green; clean break — no aliases","LANDED"
```

### Track Em — embedding guard + tiering surfaces (RATIFIED 2026-07-14, DL-41; SPEC §6.3.2/§6.10/§7.7 amendments; Em1 gates E4)

```toon
em_units[5]{id,unit,detail}:
  Em1,"embedding input-cap guard (GATES E4)","per-model max_input_tokens + tokenizer config keys (per-model-thresholds pattern, fail-loud unset/unknown model); effective_cap = cap − configurable margin; Embedder port → index-preserving per-item result (typed InputTooLong slot, siblings embed); provider-error classification: item-attributable → offending slot, aggregate/batch-limit → deterministic chunking + sibling retry; phase matrix (summary: resummarize target effective_cap, bounded attempts default 2, terminal reject; content: SPLIT into `_N` nodes with no eligible byte lost, resummarize INVALID, and a declared-model capacity failure is LOUD — never a rejection-only successful ingest, per DL-319/DL-320 and SPEC DES-120); typed fallback event (node, field, model, tokens, cap, policy, outcome, run id) in run report; embedding_rejected queryable flag = terminal per run; acceptance: tokenizer-mismatch, stale-cap, whole-batch-reject, aggregate-limit, every fallback × both vector fields covered by always-on tests + env-gated OpenAI integration test"
  Em2,"node-split operation (SPEC DES-120, DL-319/DL-320)","split size = the USER-DECLARED CHARACTER size (settings.db, Tauri AND MCP, global AND per ingest), never clamped or derived; ingest splits AT NODE PARSING so chunks are nodes and edges attach to them; oversized units of EVERY kind, code included, become new `_N` nodes under the parent's path id with no eligible byte lost; meaningful boundaries preferred (code syntactic, prose paragraph→sentence→clause); code embeds by the language's declared unit rule (DL-348 item 6): a function-level unit embeds its content plus its summary once one exists, a container embeds ONLY its summary, statement-level nodes embed nothing, structural mode embeds nothing (DL-328); a size the declared model cannot take fails LOUD; an explicit split of an already-persisted node = ONE atomic branch-pinned ChangeSet via apply(): original window closes, fragments = `_N` siblings under original's parent with typed persisted SplitState origin/index provenance, no new edge kind; CAS conflicts standard; explicit split-node op on FE node inspector + trusted orch surface — RESERVED from gated agent MCP by DL-41 capability ruling (graph_edit agent surface unaffected)"
  Em3,"tiering + effort config family","models.<algo_id> scalar→TABLE migration: .model/.reasoning_effort(low|medium|high|xhigh|max normalized, adapter-mapped, typed unsupported-effort error)/.max_input_tokens/.tokenizer/.fallback_policy; bare scalar = structured migrate error, no silent coercion; settings-change invalidation: model/cap/policy edits invalidate affected vectors + schedule re-embed/re-split, mixed-dimension index = defect"
  Em4,"FE + orch-surface customization","settings UI panes for Em3 keys (model, effort, caps, split policy per algo); SPEC §5 amendment unit: define trusted orch surface (transport + authn, non-agent-reachable, §5.4 agent exclusion intact) then orch tools for these keys + prompt templates; until it lands FE = only mutation surface; negative test: gated agent MCP cannot mutate any Em3 key; Playwright vs live backend per FE rules"
  Em5,"Ollama-default supersession sweep","SPEC §4.3/§6.3/§6.3.1 Go-era 'Ollama default' wording → 'supported openai-compat option, no implicit default, §7.7 fail-loud'; docs-only, pairs with Em3"
```

### Track Hs — harness usage skills (RATIFIED 2026-07-14, DL-41; SPEC §6.14)

```toon
hs_units[2]{id,unit,detail}:
  Hs1,"agent usage skill + RunDir seeding","Agent-Skill wrapper teaching Hylla protocol (search-first, scoped-query-then-drill, enrichment trio/ready feed, GDD on a declared paired copy only → fast-forward merge → the copy branch's graph promoted, never re-ingested (DL-474, DL-491; SPEC DES-160), with current in-place limitations labelled, skills, temporal predicates, provider-not-decider); SPAWN-FILTERED render from lagom-gated visible registry (never names a tool absent from that spawn's tools/list); per-harness destination matrix (claude skills dir; AFTER MVP, DL-417: CODEX_HOME instruction surface / omp profile) in §14.1 spawn contract + discovery test per harness; explicit consumer emit/install op (concrete command/API, idempotent update + removal) shared w/ §6.13 wrapper emission; content = protected generated blocks (byte-parity w/ registry, CI-checked) + editable prose; canonical store settings.db, RunDir copies = projections"
  Hs2,"user onboarding skill","teaches human workflow: FULL ingest by default = structure + embeddings + summaries on the direct OpenAI-compatible API route by default (Claude Code stays available and is the GDD route; DL-478, DL-491 item 5), with the narrower modes as explicit choices (DL-296, DL-320; in the enrichment mode a function-level code unit embeds its content, DL-328 and DL-348 item 6, while what a container embeds there is an open developer ruling) → concept-map → navigate → paired-copy GDD → workflows + customization surfaces (tiering, caps, character split size, prompts); installed via Hs1 emit op (discovery acceptance test); settings.db canonical, editable FE + orch surface, not compiled-in"
```

### Track V — versioning redesign Phase A (RATIFIED 2026-07-12/13; lane/core-remediation, PRE-MERGE wave-1 close)

```toon
v_units[7]{id,unit,detail}:
  V1,"snapshot/version rename + version axis","code Version(i64)→Snapshot repo-wide; NEW Version = release identity i64: semver bit-pack major<<42|minor<<21|patch fail-loud overflow, prerelease label-only; git-hash→first-parent commit ordinal per (artifact,branch), raw hash kept as provenance, fail-loud on shallow clone; persisted snapshot↔version mapping table"
  V2,"GDD scaled-i64 working states (LANDED; NOT the GDD design target)","the shipped in-place working band: working = N*SCALE+seq (SCALE~10^6), committed = integer*SCALE, working rows UPDATEd in place, CAS/ABA on advancing working seq + region_hash. GDD is re-planned against SPEC DES-160 (DL-322: edits on a paired copy only); DL-323 item 4 ruled this machinery OUT of the copy (KEEP-PART): the band lifecycle and promote_working publication are replaced by ordinary versioned close/insert, while bage anchor parity, the file-first coordinator (only with its cleanup and partial-write reporting corrected), reingest classification and CAS validation are kept and extracted"
  V3,"hylla_gdd_commit MCP tool (LANDED; NOT the GDD merge target)","the shipped promotion: git commit THROUGH Hylla recording git-hash PROVENANCE only (never an ordinal — SPEC INV-178), pre-session rows close at (N+1)*SCALE, working residue deleted, ONE atomic apply; abandon = delete working rows + git restore. The DL-322 target replaces this completion path (DL-474, DL-477, DL-489, DL-491): user checks green, a byte-verify structural ingest of the copy, a fast-forward git merge through Hylla (fail loud on conflict or a moved target), enrichment of only what changed, what sits above it and its dependents (DL-474 item 2), then promotion of the copy branch with replaced rows' windows closing at merge; a GDD merge never re-ingests; the declared copy-history retention applies (SPEC INV-177, DES-160)"
  V4,"typed query predicates","as_of_version→comparison predicates (snapshot =/<=/>=/</>, version ranges, git-hash-range→ordinal range); as_of = sugar; consumer scenario: time-travel deps context (query dep version project actually uses, replaces context7-style lookups)"
  V5,"contained-arm ambiguity","contained-arm ambiguity = typed fail-loud error (SPEC INV-179). GDD edits act only on the paired copy (DL-322); a live-graph edit leg is a conformance defect, not an interim design"
  V6,"CLI snapshot default","ingest-count semantics; snapshots are never wall-clock (SPEC INV-041)"
  V7,"ingest reconcile + dirty-tree guard","NOT CONFORMANT — the shipped pipeline still calls the destructive reconcile_working_band before candidate work (DL-322 interim guard owed). Target: working rows → fail-loud REFUSAL, read-and-report only, NO auto-clean (DL-234, SPEC INV-077); cleanup only under an explicit recorded override committing inside the candidate-apply txn; dirty-git-tree ingest = typed reject default + explicit allow_dirty override; external-commit DETECTION = roadmap only"
```

Conflict management: workspace `Cargo.toml` is glob (new crates = no member edits); hylla-model
touched by lane/weights + edge_family + V1 ArtifactRef/Snapshot rename (sequence: V1 lands at
wave-1 close pre-merge; weights rebases onto merged main); SPEC.md/docs = orch-only on
main; lanes rebase onto main after each wave merge.

## 3. Wave order

- **Wave 0 (main, orch + small units):** remaining rulings w/ dev · SPEC amendments (§1.1.20
  harness-layer, veracity §2-Δ, workflow-format §, data-dirs/settings §, harness §) · N1 rename ·
  edge_family/relation_kind implementation unit (spec'd §2.10, code = Edge.kind today) · E-fixes
  (hylla-fe-api prod storage-adapter dep → devserver bin; bin [features] carving; EMBEDDING_DIM=8 →
  configurable per R3) · **Track Q wave-0 units (audit 2026-07-12)** · spawn worktrees.

### Track Q — quality/refactor (audit-sourced 2026-07-12; full reports in workflow journal)

Audit verdict: tree unusually clean — zero prod unsafe, FTS injection-safe (bound params +
FTS5 quote-doubling), panic discipline invariant-guarded, no god files, no dead code
blocks/allow(dead_code), no unnecessary shared-mutable-state. Findings are surgical:

```toon
q_units[6]{id,unit,wave,detail}:
  Q1,"dead deps removal",0,"cargo remove: petgraph(hylla-search) rayon(hylla-ingest) uuid(hylla-model) camino(test-support); async-trait→[dev-dependencies](test-support); verify xtask ci"
  Q2,"[profile.release] tuning",0,"NONE exists today; bin=41.8MiB stock+unstripped(60k syms,~6MiB free). Add strip=symbols lto=thin codegen-units=1 panic=abort(release only); keep opt-level=3 (fast>small)"
  Q3,"xtask size regression tripwire",1,"LANDED (DL-90; priority clarified DL-110/DL-111): build release and measure after nextest; a miss forces explicit review/rebaseline but never vetoes required capability or MVP acceptance; size goals are owned by HYLLA.md §3 (DL-314) and the comparator is xtask/src/size.rs, pdfium dylib external; honest bundled-SQLite+rustls floor, no vanity"
  Q4,"feature matrix",1,"features llm(reqwest/rustls/aws-lc) doc(image/pdfium-render) serve(rmcp) gdd; default=all; payoff = purpose-built slim Tauri sidecar (storage+fe-api), NOT the CLI; compile-time: reqwest ring provider or llm-gate kills aws-lc-sys cmake hog"
  Q5,"hylla-llm reqwest timeout",1,"openai_compat.rs:33 Client::new() = NO timeout → hung Ollama stalls enrichment/concept forever. builder().timeout+connect_timeout config-driven fail-loud; pair w/ CancellationToken when CLI serve seam lands"
  Q6,"single-impl trait triage",1,"NodeLocatorResolver/EnrichmentStore/ScopeProvider/EligibilityPolicy/GraphCheck all 1-impl-0-doubles; verify vs SPEC seam list; collapse non-seams (prime suspect: EnrichmentStore duplicating Storage); + why-comments mcp/view.rs:45-49 let _ writeln"
```

Q1/Q2 DONE wave-0 (4c5ee6a, 5dc4bdf). Q3 LANDED (DL-90); Q4 remains PENDING per §0-A.
The historical Q5/Q6 wave assignment does not override §0-A. Fuzzing hostile SARIF/PDF +
rust-analyzer pub-item dead-code sweep + cargo-bloat
snapshot → DEFERRED.md (tracked, scheduled with gdd-e2e lane).

### Track G — governance adoption (RATIFIED 2026-07-12; terax patterns, verified from bytes)

```toon
g_units[3]{id,unit,wave,detail}:
  GV1,"HYLLA.md full inversion",0,"LANDED then amended DL-98/99: HYLLA.md = shared architecture/quality/safety constitution; HYLLA.md owns runtime policy for every harness; CLAUDE.md owns restored Claude Workflow/persona + DL-81 tiers; active runtime file wins only for runtime mechanics"
  GV2,"community files",0,"CONTRIBUTING.md (alignment>volume, discuss-first, one-PR-one-change, invariant-locking test for core changes, AI-code-must-be-read, branch prefixes, heavy-dep justification) + SECURITY.md (contact-address-TBD placeholder, 3-field report, in/out-scope: workspace+src-tauri+MCP, honest can't-promise: agents-run-with-your-perms + providers-see-data) + CODE_OF_CONDUCT.md (short covenant + ladder). KEEP stricter divergences: 70% coverage floor, dense-docstring mandate"
  GV3,"CI hygiene",1,"cargo-machete advisory job (would've auto-caught Q1); keep terax .size-limit.json and Q3 Rust size values as measured goals/regression telemetry, not MVP, merge, or capability vetoes (DL-110/DL-111). Root hosted CI does not currently invoke the nested app size workflow; do not claim otherwise. win+mac platform matrix w/ nextest retries; dependabot + PR/issue templates + CODEOWNERS; SKIP coderabbit (own review machinery). Correctness/security/lint block; audit/dead-code advise"
```
- **Wave 1 — BUILT on lanes; close-out remaining:** V1–V7 versioning redesign on
  lane/core-remediation → core recommit clean (660cf68 provisional) → consolidated 4-lane merge
  to main (order core→persistence→harness→fe-terax, CONSENT-GATED; root Cargo.toml unions lane
  deps: dirs 6.0.0, tokio-util 0.7.18, url 2.5.8, lagom-core git-tag v0.1.0; fix U7 app-shell
  IngestRunId/IngestStatus break at fork swap) → GV3 CI hygiene.
- **Wave 2 (5 lanes parallel):** core-remediation R2-wave ∥ workflow-engine ∥ weights ∥ fe-terax
  panes ∥ gdd-e2e G-units ∥ crash-recovery units (ratified): GDD session WAL + stale-seq detect
  → resume/abandon (gdd-e2e lane); structural-ingest run journal → on crash keep finished work, rerun only what failed (DL-481 item 4, DL-486 item 2) (weights
  lane, owns hylla-ingest); enrichment per-node durable completion → ready feed re-emits ONLY
  incomplete nodes on restart, never re-spend tokens on done summaries, + crash-recovery test
  locking it (core-remediation lane).
- **Wave 3:** Em1 embedding guard → E4 embeddings-at-creation (own adapter; Em1 gates it) ∥
  Em2–Em4 split + tiering/customization surfaces ∥ Hs1–Hs2 usage skills ∥ E6→E7→E8 concept
  phases ∥ integration merges to main. OUR dev/e2e embeddings = OpenRouter-hosted
  `openai/text-embedding-3-small` (measured 2026-08-08); OpenAI-direct equivalent (DL-41);
  contributors BYO — tests stay env-gated opt-in real-API.
- **Wave 4 (single lane, main):** full e2e hardening — Playwright @ real corpus scale, harness
  smoke matrix, fusion eval harness, coverage floor, milestone `/code-review ultra`.

Every merge to main: the `HYLLA.md` §11 pre-push gate green + Graphify refresh + the active runtime's audit
artifacts reviewed.

### Unit PARSE-REFUSE + TYPE-ARG (DL-383 item 3; SPEC INV-218) — MVP, owed

- **Parse-or-refuse:** the ingest router today routes unrecognized extensions to `Lang::Text`
  (`crates/hylla-ingest/src/router.rs`, "unrecognized extensions silently fall back"). That
  fallback is REMOVED. Before any write, every non-ignored file must have a supported parse route
  (grammar, plus its language server for code). Otherwise a typed, whole-ingest refusal: a missing
  server names it and says install and retry; an unsupported format names the file and format and
  asks for an issue. This covers CLI, MCP, fe-api and the app.
- **Required `--type`** (an open registry seeded with code, docs/markdown, paper and ebook, editable)
  and a **required prompt set** declared for that type. A set on the wrong type is refused. The app
  pre-fills the field visibly from the user's saved per-type choice.
- **The prompt coverage refusal** (DL-378 gate) names uncovered kinds; the fix is declaring rules
  or a per-call ignore list beyond `.gitignore`.
- **Proof:** three-host tests. An unsupported file (e.g. `.jl`) refuses with zero writes. A missing
  server names it. A wrong-type prompt set refuses. A per-call ignore makes the same call pass.
  Mutating the fallback back in fails the tests.

## 4. E2E / battle-testing strategy

- FE: Playwright vs REAL Tauri backend (never bindingless Vite), real dogfood corpus (thousands
  of nodes), error-surface assertions (`[role="alert"]`), graph view at scale.
- Harness: env-gated real spawns (claude headless smoke in isolated tmp roots) asserting
  isolation (no parent MCP leak) + output parsing. AFTER MVP (DL-417): the codex headless smoke
  and the omp auto-inherit regression test.
- Workflow engine: golden DAG runs + resume-replay determinism tests; rquickjs hook cap tests
  (fs/net/env denied, timeout/memory trip).
- Fusion: blind eval, naive-vs-bage-fusion precision@budget before bage path promotes.
- Storage: contract suite stays; weights = real-SQLite tests incl. snapshot/version comparison
  predicates (`as_of` sugar) untouched by activation writes.
- G12 corpus: no cloned/migrated state. Identity-verify the separately named legacy dogfood
  file and exact sidecars against the reviewed deletion manifest; never infer deletion from
  an arbitrary corpus override and never delete/reuse the FE3b fixture. Allocate a dedicated
  `HYLLA_DATA_DIR`; manifest and require empty corpus/settings/blobs/audit/GDD-WAL state and
  force MCP ingest to the exact fresh blob root. Generate a reproducible real Git repo from a
  recipe pinning bytes/modes, topology, object format, identities, timestamps/timezones,
  refs, generator version/seed, predetermined hashes, and ordered clean checkout/ingest
  expectations; ingest raw hashed paper/book/ebook sources through PR1b's real kind/format
  routing with DOI/revision/edition labels; pin settings, effective prompt
  source/body/hash/version, models, and graph/output provenance after PR1a/b/c prove real
  production call paths.
- Crash recovery: kill-mid-run tests for GDD sessions (WAL resume/abandon), ingest (keep finished
  work, rerun only what failed; DL-481 item 4, DL-486 item 2), enrichment (incomplete-only re-emit) — universal per ruling.
- GDD invariant: e2e proving agents complete edit tasks with GDD tools ONLY (builtin file tools
  gated).

## 5. Not in MVP

Roadmap 9–13 (drill-down, sharding — indexing redesign documented as future cross-cutting,
nebula adapter, concept refinement loop, mobile). Nebula seam = one guard only (no
SQLite-FTS5/transaction assumptions in callers). Ratified roadmap adds (DEFERRED.md RM14–16):
fuller semver-ordering algorithm (community input invited) · back-in-time ingest of older
versions writ large · optional `hylla gdd install-hooks`
pre-commit guard (defense-in-depth).

External-commit reconcile is MVP, not roadmap (DL-496 item 3): a reconciliation tool sweeps an
existing artifact's version, git-hash and snapshot windows against the real bytes and git history
and corrects them, on every new ingest of an existing artifact, on pull-request review and on
demand, prompting the user with what changed.
