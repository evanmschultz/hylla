> **HISTORICAL — NOT AUTHORITATIVE — DO NOT CITE.** Archived 2026-08-09 (DL-203) for provenance
> only. Nothing here is current state. Authorities: `SPEC.md` (normative) ·
> `docs/MVP_DECISIONS_LOG.md` (ratified intent) · `docs/HANDOFF.md` (current state) ·
> `docs/CASCADE_METHODOLOGY.md` (process).

# Remediation + Enrichment Implementation Plan (2026-07-12)

> Historical unit-spec source, partially landed. Built from the Go-era-carryover audit +
> enrichment-parallelism gap analysis. `docs/HANDOFF.md` §0-NOW and
> `docs/MVP_EXECUTION_PLAN.md` §0-A supersede every completion, sequencing, wave, and model-tier
> statement below. Tier columns record the 2026-07-12 process and are not executable runtime
> policy; use `HYLLA.md`, the sole operative authority for every runtime.
>
> Active enrichment/concept status: E4a/E4b/E4C-0 and E6 LANDED; E4C-1 IN PROGRESS
> (typed provider authority/model join pushed/CI-green; production embed/reject stage pending).
> E7a LANDED;
> AF32 LANDED pushed/CI-green under DL-115; CS1 A-E2 pushed/CI-green under DL-117
> (2,349 tests, 94.81% line coverage, 36.88/38 MiB full CLI; `8a9c4d9`, run 30156346487);
> E7b-1 LANDED PUSHED/CI-GREEN (`de8b732`; checkpoint `9618523`, run 30161306333);
> E7b-2A production submit CAS pushed/CI-green; storage-backed E7b-2B refine → E7c pending.
> E8 PENDING after E7c and its
> cross-artifact prerequisites. Parallel peers and final order are
> `E4C-1B` ∥ `E7b-2B→E7c` ∥ `FE3c-C→FE3d` ∥ `EM2B` ∥ `Q4` ∥
> `PR1a→(PR1b ∥ PR1c)` ∥ `WF5C` ∥ `FEQ1`. QJS1 is also pushed/CI-green under DL-115
> at `0c25dc1`, run 30148178750. E1's registry/fence landed, but registry
> presence is not production wiring: PR1a adds effective-prompt authority/provenance and
> non-concept paths; PR1b adds persisted paper/book/ebook kind plus real PDF/EPUB routing;
> PR1c now waits only for PR1a and adds sense-safe concept prompt paths over landed CS1. All
> must precede fresh G12 model calls.
> E4C-1 reject-capable wiring may proceed under DL-101; its split-policy integration waits for
> the approved ChangeSet-producing EM2B structural core. DL-120 approves optional typed
> persisted `SplitState` for split provenance and a typed atomic multi-scope concept transaction
> for refine; both implementations remain pending and partial per-scope refine is forbidden. E8 starts
> when E7c and its named prerequisites are green; G12 waits for every lane plus E8 and is the
> mandatory stop + major handoff. FE3b's live exact-65,275 camera measurement passed under
> DL-108 (six samples 28.2–37.4ms; 28/28 durable artifacts), and its quiet Rust gate is
> green under DL-109. Checkpoint `2463d39` is pushed/CI-green. DL-110/DL-111 supersede
> prospective immutable speed/size wording: exact values are measured goals and regression
> telemetry subject to explicit review/rebaseline, never MVP acceptance, merge, or capability
> vetoes over functionality/correctness/security/UX/useful parallelism.
> FE3c-A is pushed/CI-green at `03f53db`; Em4f is pushed/CI-green at `91f6001` with 18/18
> mobile/tablet/desktop live acceptance and atomic create-only model-setting semantics.
> `3d67756` closes a full-load SQLite BUSY/LOCKED loser path with a bounded retry around
> that same atomic insert; its 85/85 settings suite and causal real-lock stress evidence pass,
> and the current checkpoint quiet gate is green at 2,374 tests / 17 intentional skips,
> 91.19% line coverage, and 36.94/38 MiB full-CLI telemetry. Checkpoint `8641299` is pushed
> and exact-SHA CI-green in run 30171933212 (lint 3m34s, nextest 10m00s). The audited
> publication is pushed through `d84660b8d8d9f62a0a64f7a5812d0209a4a2f432`; exact-SHA
> run 30172616201 is GREEN (lint 2m44s, nextest 10m09s).
> The combined quiet gate is green at 2,358 tests / 17 intentional skips,
> 91.10% line coverage, and 36.93/38 MiB full-CLI telemetry; checkpoint `9618523` is
> pushed and exact-SHA CI-green in run 30161306333 (lint 3m47s, nextest 10m01s).

## 0. Already DONE this session (no unit needed)

- DGraph + testcontainers purge (repo-wide, committed, `cargo xtask ci` green 580/580, 94.3%).
- `docs/legacy-reference/` deleted post-audit; all citations fixed.
- U6: `hylla-gdd/src/drift.rs` deleted + fallout fixed (proof-QA pass, 31/31 green).
- Zizmor fixture = genuine zizmor 1.26.1 capture over current ci.yml (7 real findings,
  provenance claim true again). NOTE: proof-QA re-verify pending (wave script bug) — fold into
  next wave's gate.
- SPEC: parallel-enrichment ruling folded (§6.3.2, §6.3.3, §6.6.7, §4.11.1, §7.1 strengthened,
  tool pair→trio); §1.1.22–§1.1.26 invariants added (were CLAUDE.md-only — drift killed).

## Track A — Go-era remediation (audit findings, 13 confirmed / 0 high)

Verdict was: clean break substantially achieved; remediation net-NEGATIVE LOC.

| Unit | Goal | Scope | Acceptance (gate) | Size | Tier | blocked_by |
|------|------|-------|-------------------|------|------|-----------|
| U1 | single-source `whole_file_locator` (3 byte-identical copies of NEVER-DRIFT xxHash64 derivation) | hylla-ingest/src/surfaces/{gh_actions,dockerfile,lockfile,locator(new)}.rs | `rg 'fn whole_file_locator'` → 1 hit; surface tests green; hash values unchanged | S | sonnet | — |
| U2 | ONE corpus-concept sentinel constructor (prod `__corpus__@concepts/` vs fixtures' swapped `concepts@corpus/` — drift live) | hylla-concept submit.rs (export const+fn), hylla-search community.rs:110, hylla-mcp analytics.rs:568 (+dep edges — orch wires) | `rg 'ArtifactRef::new\("(__corpus__\|concepts\|corpus)"'` → 1 hit; fixtures mint prod shape | S | sonnet build / opus proof | — |
| U3 | promote enrichment blob → queryable columns (`enrichment_status`, `review_due`, `review_pass`); make enrichment.rs docstring true | hylla-storage-libsql schema.rs/apply/reads, hylla-model enrichment.rs (doc) | SQL `WHERE enrichment_status=?` provable; lossless round-trip; contract suite green | M | opus + fable fals (storage invariant) | — |
| U4 | FE surfaces truncation + cursor (§1.1.22 at the UI) | app/src/views/Search.tsx, app/src/api/types.ts (+client) | Playwright vs live devserver: >20 seeded nodes → truncation affordance + page-2 fetch | M | opus (Playwright mandatory) | — |
| U5 | registry↔router parity, gdd category (RULED: spec-check each of the 5 ghost names → SPEC-planned ⇒ keep marked `planned`/non-callable, else delete; add `hylla_graph_edit`; bidirectional parity test) | hylla-mcp registry.rs, lib.rs parity test, generate_docs | parity test bidirectional green; tools/list + docs show graph_edit, zero ghosts callable | M | opus + fable fals (MCP contract) | — |
| U7 | fe-api ingest **RULED (b)**: delete fake-async — sync `ingest_start` returns `IngestSummary` directly; run-map/`IngestStatus::{Queued,Running}`/SSE-poll machinery deleted; trait doc made true | hylla-fe-api api.rs, dto.rs, devserver SSE route | `rg 'Queued\|next_run_id' hylla-fe-api` → 0; FE ingest flow green via Playwright | M | opus | — |
| U8 | typed FeError surface (kill stringize-to-Backend(io::Error); typed Ingest/NonForwardReingest variants; per-file skip reasons on IngestSummary; malformed node-id → 400 not IngestRunNotFound) | hylla-fe-api api.rs/dto.rs/devserver (+hylla-ingest SkipReason variant) | forward-only reject = typed 409/400; skip path+cause asserted; malformed-id 400 | M | opus | U7 |
| U9 | community e2e actually runs (kill perma-`test.skip`; seed real concept via submit path) | app/tests/e2e/graph.spec.ts, e2e seed fixture | Playwright shows test EXECUTED + passing vs live backend | S | opus (Playwright) | U2 |

## Track B — Enrichment parallelism (gap closure vs ENRICHMENT_PARALLELISM.md)

**Already conformant (verified, no work):** scheduler IS per-node ready-NOW (`ready.rs:90`
per-unit dep-set predicate, level never consulted for dispatch; multi-root independence tested
vs real libsql; SCC collapse; ineligible-counts-satisfied deadlock guard; child-completeness gate
single-sourced; `hylla_enrichment_ready` recomputes live — never a level batch). The
"dep-leveled batch" problem was DOC LANGUAGE, now fixed in SPEC/plan. Analogy
prefilter+verdict+per-model thresholds conformant.

| Unit | Ruling pt | Goal | Scope sketch | Size | blocked_by |
|------|-----------|------|--------------|------|-----------|
| E1 | §4.1b/§4.2 | LANDED registry/fence only: registered templates for code block kinds, paper levels, concept phases, embed-input + analogy-judge; shared `fence_untrusted()`; no generic fallback. DL-114 audit: only analogy-judge has a production consumer, no doc/book/ebook kind exists, EPUB reaches a PDF-only loader, every document becomes `doc.Doc`, and concept-extract prompt text remains pre-CS1 slug language. M0 precedence remains settings row over built-in. PR1a owns effective resolution `{body, source, version/body_hash}`, model/provider + graph provenance, and non-concept wiring; PR1b owns persisted paper/book/ebook kind and real PDF/EPUB routing; PR1c follows PR1a and owns sense-safe concepts over landed CS1. | hylla-llm prompts/traits, settings prompt store, ingest/doc routing, enrichment/concept consumers | M | **PR1a→(PR1b ∥ PR1c) before G12; each RISKY slice ≤4 files** |
| E2 | §2.1 | structural phase hyper-parallel: bounded JoinSet over files (today: file-serial for-loop, rayon declared-never-used), single-writer apply, cancellation, deterministic report | hylla-ingest pipeline.rs/runner.rs | M | — |
| E3 | §2.2 | ready-frontier gates on deps too, not just containment: widen to {contains, imports} (ImportTarget stubs = ineligible ⇒ satisfied, no deadlock) | hylla-enrich handlers/ready.rs, context.rs, policy.rs | S | ruling R5 (edge-kind set / sequencing vs §6.7 dep table) |
| E4 | §2.1/§6.3.2 | embeddings on content AT NODE CREATION: Storage port embedding write, kill EMBEDDING_DIM=8 placeholder (per-model dim via config), batch-embed at ingest structural-exit | hylla-storage traits.rs, hylla-storage-libsql vector/schema, hylla-ingest pipeline | L | **Task #1 provider ruling** + R2 (code embed input) + R3 (dim/table shape) |
| E5 | §3 | paper chunk nodes: deterministic paragraph-aligned chunker (500–1000 chars, neighbor overlap), `doc.Chunk` nodes, ids `artifact/file/page/chunk-n` (section segment inserted when section detection lands) | hylla-ingest builder/chunk.rs (new), docload.rs | M | R4 (chunk-param ownership) |
| E6 | §2.3 | concept EXTRACT phase (agent-driven, §1.1.24): durable concept-summary home; `hylla_concept_extract_ready` feed (artifacts whose frontier is empty); search-first convergence (FTS now, vector after E4) | hylla-model, hylla-storage-libsql, hylla-concept handlers, hylla-mcp | L | R6 (summary home); E4 for vector half |
| E7 | §2.4 | REFINEMENT phase: per-concept examine w/ members → merge/split/repoint/prune as ChangeSets, concept→concept edges. E7a's pure core was converted by CS1-D to exact-ID typed refs/plans. E7b-1 lands the pushed/CI-green guarded exact-ID CAS substrate; E7b-2A routes production submit through a pushed/CI-green fresh-anchor CAS and proves the real submit-vs-prune race. E7b-2B still owns atomic storage-backed refine lowering after the multi-scope transaction ruling; E7c owns MCP, authority funnels, and inventory lock. | hylla-concept refine.rs (landed exact-ID pure core) + handlers + MCP tools | L | E6, E1; **AF32+CS1+E7b-1+E7b-2A satisfied, E7b-2B/E7c pending** |
| E8 | §2.5 | CROSS-ARTIFACT standing pass: corpus-wide, auto third-party-dep concept nodes from shared ImportTarget/lockfile nodes (≥2 artifacts), end-of-ingest hook + schedulable trigger, config surface; current analogy `link.rs` still reconstructs endpoints from slugs, so E8 owns exact-ID prefilter/verdict/link conversion before a polysemous cross-artifact claim | hylla-concept cross_artifact.rs (new), trigger plumbing, hylla-config keys | L | E6/E7, landed CS1, R7 (cadence/host), Task #1 |

## Track N — libsql-only naming (dev ruling 2026-07-12)

| Unit | Goal | Scope | Acceptance | Size | blocked_by |
|------|------|-------|-----------|------|-----------|
| N1 (EXECUTED 2026-07-12, c5f8b98) | rename `hylla-storage-turso` → `hylla-storage-libsql`; `TursoStorage`→`LibsqlStorage`, `TursoError`→`LibsqlError` | `git mv` crate dir (root Cargo.toml glob — no member edit) + package name + 12 dependent manifests (11 crates + app/src-tauri, path+key) + ~55 import/symbol sites + ~40 docstrings + test names (`turso_storage_passes_...`→`libsql_...`, `SharedTurso`, `TursoAdapter`) + doc crate-literal citations flip to plain `hylla-storage-libsql` | `rg -i turso` → 0 repo-wide (excl. Cargo.lock regen); `cargo xtask ci` green | M (mechanical, wide) | — (dispatch first in Wave R1; orch does the `git mv`) |

## Track C — GDD fully working pre-MVP (dev ruling 2026-07-12)

U5 fixes the registry surface; "fully working" needs more than hygiene:

| Unit | Goal | Size | blocked_by |
|------|------|------|-----------|
| G0 | **GDD gap inventory** (planning unit, fable): SPEC GDD surface (§6.7.6 two-phase dual-write coordinator, region-anchored edits, xxHash64 anchor contract vs bage, mode-2/shadow surfaces behind the 5 registry ghosts) vs current hylla-gdd/hylla-mcp implementation → dependency-leveled build units w/ acceptance | M | — (first) |
| G1..Gn | emitted by G0 | ? | G0 |

## Open rulings — ALL RESOLVED (Wave 0, 2026-07-12; dev delegated R2–R5 settle-from-recs)

- **R1 RESOLVED**: thinking/summary agents = external harnesses headless (claude/codex/omp,
  generic tuple); embeddings = own openai-compat adapter w/ auth ({auth_mode, key_env_var,
  base_url}), user-configured in FE → settings.db. Auth unit folds into E4 + persistence lane.
- **R2 RESOLVED**: code-node embed input = name+signature+slice COMPOSITE, computed from
  locator-sliced bytes at ingest, NOT persisted into NodeCore.content (files stay source of
  truth; no storage growth; pages keep persisting content as today).
- **R3 RESOLVED**: per-model dim from config at schema-ensure; ONE embeddings table per corpus
  w/ dim + model-id recorded in meta; model switch = fail-loud mismatch + explicit re-embed
  command (§1.1.25-conformant).
- **R4 RESOLVED**: chunk params = hylla-config keys (defaults 500–1000 chars paragraph-aligned,
  neighbor overlap); boundary driver MVP = paragraph heuristic; §7.3 DM-LLM stays dormant.
- **R5 RESOLVED**: widen ready-frontier to {contains, imports} NOW (ImportTarget stubs
  ineligible⇒satisfied — no deadlock); revisit when §6.7 dep-membership lands.
- **R6 RESOLVED**: concept-summary durable home = settings-independent; folded into E6 design
  under persistence split (corpus data → hylla.db; see PLATFORM_VISION ruling). Concrete column
  choice at E6 planning w/ storage owner.
- **R7 RESOLVED**: cross-artifact = end-of-ingest hook + schedulable trigger via workflow engine
  (`cross_artifact.trigger = ingest|schedule|both` config keys) — engine is in-product now
  (tillsyn merge), no external cron needed.
- **R8 RESOLVED**: fence = ⟪HYLLA_DATA⟫/⟪/HYLLA_DATA⟫ verbatim; helper home hylla-llm.
- **R9 RESOLVED**: §7.2 worker pool DEFERRED (DEFERRED.md RD1).

### Original ruling texts (R1–R9) — retained for context

1. **R1 / Task #1 (standing blocker): LLM provider.** OpenRouter vs Ollama-only default for
   Embedder + judge. `openai_compat` has ZERO api-key support today — any hosted provider forces
   an auth unit first. Blocks E4, E8.
2. **R2: code-node embedding input.** (i) persist source slice into `NodeCore.content` at ingest
   (simple, storage growth) vs (ii) embed from locator-sliced bytes, don't persist vs
   (iii) name+signature+slice composite. Pages already persist content.
3. **R3: embedding dim/table shape.** Per-model dim from config at schema-ensure (one table per
   corpus) vs dim-tagged rows vs table-per-model. Interacts w/ §1.1.25.
4. **R4: chunking params ownership.** Hardcoded (500–1000, overlap-N) vs `hylla-config` keys.
   Boundary driver MVP: paragraph heuristic (rec) vs dormant §7.3 DM-LLM.
5. **R5: ready-frontier dep edge kinds.** {contains} today vs {contains, imports} now
   (near-no-op) vs wait for §6.7 dep-membership + decl-level dep edges (real change). Sequencing.
6. **R6: concept-summary durable home.** `NodeCore.content` on concept node vs `Enrichment.summary`
   reuse vs new column. Blocks E6→E7→E8 chain.
7. **R7: cross-artifact cadence + host.** External schedule (cron/launchd → CLI) + end-of-ingest
   hook only, vs in-process background task while MCP server lives. Config keys
   (`cross_artifact.trigger = ingest|schedule|both`).
8. **R8: fence tokens.** Adopt ⟪HYLLA_DATA⟫/⟪/HYLLA_DATA⟫ verbatim (rec) or dev alternative;
   helper home hylla-llm (rec) vs per-crate.
9. **R9: §7.2 server-driven fast-path worker pool.** Build alongside agent-driven default, or
   defer until MCP-sampling fast path lands (rec: defer; agent-driven path conformant without it).

## Historical wave proposal (NON-EXECUTABLE; superseded by active overlay above)

- **Pre-wave**: dev rules R1–R9 (R1 highest-leverage; R5/R8 have safe defaults).
- **Wave R1**: U1 ∥ U2 ∥ U3(fable-fals) ∥ U5(fable-fals) ∥ E1 ∥ E2 ∥ G0 — all disjoint.
- **Wave R2**: U7 ∥ U4 ∥ E3 ∥ E5 ∥ U9(post-U2) + G-units from G0.
- **Wave R3**: U8(post-U7) ∥ E4(post-R1/R2/R3 rulings).
- **Wave R4**: E6 → E7 → E8 (chain; E6 can co-run with Wave R3 given R6).
- Current checkpoints use the active handoff's quiet-tree gate + Graphify refresh + the active
  runtime file's adversarial-review policy.
