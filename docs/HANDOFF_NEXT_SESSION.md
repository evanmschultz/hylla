# HANDOFF — next session (2026-08-04 · local gate GREEN at a9fb7785 · 6 unpushed · resume = §0-NOW)

## 0-NOW. RESUME 2026-08-04 — LOCAL GATE GREEN, UNPUSHED; CASCADE REINSTATED

> **READ ORDER — DO NOT SKIP.** Everything below this §0-NOW block down to
> **"SESSION 2026-07-29/08-03 — THE DECISIVE FINDING"** is **HISTORICAL PUBLICATION EVIDENCE**
> from checkpoints through 2026-07-27. Those blocks say "is GREEN" about runs green AT THE TIME.
> They are NOT current status. **This block is.**

### CURRENT STATE (byte-verified 2026-08-04, this session)

- **`cargo xtask ci` = ALL GATES GREEN**, exit 0, run locally at `a9fb7785` with the §11
  Homebrew-shadow workaround applied (`PATH=~/.cargo/bin:$PATH`; Homebrew rustc 1.97.1 was
  shadowing rustup 1.97.0). Line coverage **93.20%** (floor 70%). Full CLI **37.55 MiB / 38 MiB**
  goal — **0.45 MiB headroom, tightening** (was 36.93). Slim sidecar SKIPPED pending Q4.
- **`main` is 6 commits ahead of `origin/main`, UNPUSHED.** Tree clean.
- **Hosted CI has NOT run on these commits.** Local green ≠ hosted green. Next session must push
  (with explicit developer consent) and watch the exact SHA.

### WHAT FIXED THE RED CI — and a correction to the prior handoff's framing

The prior §0-NOW named the cause correctly (`StorageAdapter` missing checkpoint forwarding) and
DL-140 did too. **This session's orchestrator initially contradicted both and was wrong**: it ran
`cargo check` + clippy, saw exit 0, and concluded the claim was stale. Those five methods have
**fail-loud trait DEFAULTS** (`crates/hylla-storage/src/traits.rs:1437/1451/1462/1475/1523`), so
the code compiles cleanly and fails at RUNTIME. Behavior was inferred from a compile-only signal.

**Lesson to carry: `cargo check` exit 0 says nothing about a trait-default runtime failure.
Run the tests.**

Two units landed, both scope-held, both byte-verified by the parent:

1. `6323571b` — 8 clippy sites cleared (`hylla-ingest` embedding/pipeline/report, `hylla-mcp`
   tools/ingest) with **zero `#[allow]` added**; variant sizes measured with
   `-Zprint-type-sizes` before choosing which field to box. Then the five checkpoint/epoch
   methods forwarded through **both** `StorageAdapter` (`tools/ingest.rs:121` — the prior
   handoff's `:106` was stale) and `CommittedOnlyReads` (`tools/skill.rs:152`).
   `hylla-mcp` 424/6 → **430/430**. `hylla-ingest` **310/310**.
2. Plain delegation was ruled CORRECT for all five on `CommittedOnlyReads` with evidence:
   `IngestCheckpoint` carries no node/edge rows, ingest never mints working bands, and the
   wrapper's filter lives entirely in `nodes`/`edges`, which stay overridden.

### CASCADE METHODOLOGY REINSTATED — DL-142…147

`docs/CASCADE_METHODOLOGY.md` is a **rewrite** of the Go-era doc deleted by `06b64cd8`
(2026-07-07). Deliberate reversal, developer-ruled. **Scope is load-bearing: cascade governs how
WE build Hylla. It never enters the product, the binary, or any user-facing enum.**
Corollary: **Hylla supplies ENFORCEMENT; the user supplies the TAXONOMY.**

- **DL-143** QA density = hybrid by risk tier. Pair at every planner node + a pair on any RISKY
  droplet; routine droplets gated by `cargo xtask ci` alone. Builder cap **1–2 blocks, ≤60 prod
  LOC** (tighter than the doc's 80).
- **DL-144** `cas_*` agents ship as agent files; `--bare` bundle isolation is a named unit needing
  a real-binary sentinel canary (the guarantee rests on a 2026-07-12 note against CLI 2.1.207;
  we run 2.1.221).
- **DL-145** tree state = built-in Tasks live + `docs/cascades/<name>.md` durable record.
- **DL-146** vocabulary = `structural_type` (universal) + `kind` (per-domain closed) + `lens` +
  `multiplicity`. `role` dropped as derivable. `probe`/`audit`/`retro` added so plan-QA can attack
  their ABSENCE.
- **DL-147** divergent (not "entropic") agents = research track, gated on four pre-registered
  control arms.

`docs/ARTICLES.md` maps 16 articles across 6 tracks, each with claim, preconditions, test
protocol, and falsification condition.

### TERMINOLOGY RULINGS (dev, 2026-08-05) — SPEC §4.20 is the authority

- **Topological community detection is an MVP FEATURE.** Recommended, ruled in, **NOT designed and
  NOT scheduled.** SPEC §4.20.3 lists six research+planning items that MUST complete before any
  design begins. Hylla today has no Louvain/Leiden/modularity/Infomap/SBM code at all.
- **`Community`/`get_community`/`hylla_community` are RENAMED** (`ConceptGroup` proposed; final
  name pending research). Clean break, no aliases, per DL-45. The name `community` is RESERVED
  for genuine topological detection.
- **`concept` is KEPT**, but its academic grounding still needs verification and a `/grill` pass —
  see the honesty warning immediately below.

### ⚠️ HONESTY WARNING — EVERY TERMINOLOGY CLAIM IN THESE DOCS IS UNVERIFIED TRAINING RECALL

The ISO 1087/704, W3C SKOS, WordNet/synset, entity-resolution, Formal-Concept-Analysis,
Newman–Girvan, Louvain, Leiden, Infomap, Karrer–Newman, Peixoto, and Fortunato–Barthélemy
references in SPEC §4.20 and `docs/ARTICLES.md` came from an LLM's training data. **NOT ONE was
looked up. NOT ONE has a verified primary source, clause number, or access date.** They are
research LEADS.

**Before any of it appears in a published article, a code comment, or a claim to a third party:
verify against the PRIMARY source, quote the actual text, record URL + access date.** A wrong ISO
clause number is a citation error that HYLLA.md §1's paper posture does not tolerate. Treat a
confident-sounding citation from a model as a hypothesis, not a fact.

---

## 0-NEXT. MANDATE FOR THE NEXT SESSION (dev-ruled 2026-08-05)

The next session is a **research + hardening + planning** session. It does NOT build product
features. Its deliverable is a repo whose docs are true and minimal, plus a cascade setup and a
handoff that a following session can execute against to reach MVP feature-complete.

### Phase 1 — Real research (no training recall)

1. Verify every terminology claim in SPEC §4.20 against primary sources. Correct SPEC and
   `docs/ARTICLES.md` where the training recall was wrong. Record URL + access date for each.
2. `/grill` the `concept` model itself: does Hylla's concept node, `expresses` edge, alias model,
   and `sense_id` actually match established practice, and does it do everything intended?
   Surface mismatches as findings, not reassurance.
3. Research the SPEC §4.20.3 items for topological community detection and turn them into a
   design proposal with stated tradeoffs. Do not choose an objective by popularity.

### Phase 2 — Doc hardening and TOKEN REDUCTION (measure before/after)

Current always-loaded cost ≈ 20,500 tok. The read-first set §13 mandates ≈ 71,700 tok.

1. **`docs/HANDOFF_NEXT_SESSION.md` is 133 KB / 1,716 lines and MUST SHRINK HARD.** Keep ONLY
   what the next session needs. Everything historical belongs in `git log` and
   `docs/MVP_DECISIONS_LOG.md` — a handoff that needs 133 KB has stopped being a handoff. Target
   ≤10 KB. Delete the historical publication-evidence blocks outright; they are already recorded
   in the decisions log.
2. **`HYLLA.md` is 45,377 ch, over the ~40,000 large-memory-file warning threshold.** Trim §9 and
   §1 status prose (commit SHAs, CI run IDs, millisecond measurements, test counts — that is a
   changelog, not a constitution) and §10's per-crate gotcha duplication. **Cut no rule.** Correct
   §10's `hylla-search` row, which says "community projections" and is now misleading.
   **Batch ALL HYLLA.md edits into ONE write** — editing an always-loaded memory file mid-session
   re-injects the entire file (~11.3k tok).
3. Sweep contradictions across `SPEC.md` / `HYLLA.md` / plan docs. Stale terms to hunt:
   `as_of_version` → `as_of` (8 files), `dgraph` (in
   `docs/REMEDIATION_AND_ENRICHMENT_PLAN.md`), `hylla-edit` (5 files, crate never existed),
   `turso` → `libsql` prose. Mark `docs/MVP_BUILD_PLAN.md`, `docs/WAVE2_PLAN.md`,
   `docs/GROUP_D_PLAN.md` superseded or delete — nothing references them.
4. `~/.claude/projects/-Users-evanschultz-Developer-hylla-hylla/memory/MEMORY.md` — 79 entries,
   ~30 self-labelled SUPERSEDED. Prune. Costs ~4,200 tok every session.
5. `docs/DEV.md` is a 72-byte title with no body. Resolve or delete.
6. **Report measured before/after token counts.** This phase is judged on numbers, not effort.

### Phase 3 — Cascade setup

1. `cas_*` agents in `main/.claude/agents/`, converting and REPLACING the nine `ta_*` personas.
   Per DL-143/146: builder cap **1–2 blocks, ≤60 prod LOC**; `kind` set is plan/build/probe/
   research/qa-proof/qa-falsification/audit/retro/closeout/human-verify; `role` axis is gone.
2. `/cascade` skill at `main/.claude/skills/cascade/SKILL.md`, **per-skill symlinked** from the
   bare root per the bare `CLAUDE.md` discipline block. Never duplicate.
3. Audit-recorder unit. `PreToolUse`/`PostToolUse` DO fire inside subagents carrying `agent_id`;
   current matchers (`Bash`, `Agent`) miss every internal call. **Do NOT simply widen the matcher
   to `.*`** — that fires a cold `python3` on every main-loop call and `agent_audit.py` injects
   `additionalContext` uncapped with O(n²) growth. Needs a separate lightweight recorder that
   writes to disk only when `agent_id` is present and injects nothing.
4. `Community` → `ConceptGroup` rename unit (code + MCP wire name + docs), scoped per SPEC §4.20.

### Phase 4 — Plan to MVP feature-complete, then hand off

Produce a plan a following session can `/cascade` straight through. Must include the fresh-DB G12
e2e with the dev-ruled model tiering: **smaller model + less thinking for block summaries; larger
model + more thinking for concept connections** (codex terra/sol preferred; sonnet/opus only if
those cannot serve the openai-compat adapter — verify, do not assume). **Embeddings via
OpenRouter/OpenAI.** Old dogfood DB is DELETED and rebuilt fresh per HYLLA.md §3's G12 preflight —
that preflight has exact identity/hash requirements and is not optional. Verify every artifact
type actually parses such that embeddings can happen; a silent parse gap invalidates the whole
run. The e2e must be designed to genuinely PROVE OR DISPROVE what has been built — findings that
could not come out negative are not findings.

### Standing constraints

- **Every governance/doc edit gets a Sol falsification pass before it is treated as done**
  (DL-140, HYLLA.md §5). Orchestrator doc output is NOT self-certifying; this session's
  orchestrator contradicted a correct handoff claim on a compile-only signal.
- Line numbers from ANY source — graph, handoff, dispatch brief — are hints to RE-DERIVE. Two
  dispatches on 2026-08-04 found real drift in otherwise-accurate briefings.
- Never push without explicit consent. Hosted CI has not run on the current commits.

**HISTORICAL — PARENT PRODUCT CHECKPOINT EVIDENCE (2026-07-27, superseded)**: full SHA
`940636236da5d3672bdc1f4a1736b12f91ffeedd` is pushed to `origin/main`; exact GitHub
Actions run 30240558977 is GREEN (lint 2m39s, nextest 9m55s). Its exact-SHA quiet local
gate passed env-guard, fmt, fresh-target all-target/all-feature Clippy, fresh-target
standalone nextest discovery/compile, six foreground partitions totaling 2,387 tests with
17 intentional skips, 91.31% line / 90.20% region coverage, the 36.94/38 MiB full-CLI
goal, and the complete frontend gate. This is the product checkpoint evidence; do not
transfer it to a later commit.

**PARENT DOCUMENTATION PUBLICATION EVIDENCE (BEFORE THIS AMENDMENT)**: full SHA
`ec0fb28d488a128e7f03436fb3d05ce8c38a7895` is pushed to `origin/main`; exact GitHub
Actions run 30241513697 is GREEN (lint 2m47s, nextest 10m07s). At that prior
documentation-publication verification, `HEAD == origin/main == ec0fb28d` and the worktree
was clean. This proves publication of that documentation closeout only. Any commit changing
this paragraph is a later documentation candidate: it may cite the parent evidence above,
but cannot cite or inherit its own future push/CI result.

**PUBLISHED GOVERNANCE/MCP AMENDMENT**: full SHA
`ecde969872f6d7a49697633ed5432a2c5ac53d97` is pushed to `origin/main`; exact GitHub
Actions run 30296772889 is GREEN. That checkpoint publishes the complete-agent-call audit
rule, distinct future orchestrator authority, stable bare-root researcher configuration,
and the Graphify 0.9.11 alignment recorded by DL-128..130. Its live researcher proof
exposed exactly ten lagom-sealed tools; normal and adversarial `reinforce=true` calls left
zero activation rows and unchanged corpus/settings database SHA-256 values. The current
E4C-1B0 product checkpoint is later, independently gated evidence and inherits none of that
SHA's product, local-gate, push, or CI status.

**PUBLISHED E4C-1B0 PRODUCT CHECKPOINT**: full SHA
`5c0bef94527d0c91a5325de3d47f247e33106891` is pushed to `origin/main`; exact GitHub
Actions run 30312882669 is GREEN (lint 1m37s, nextest 9m41s). Only
`crates/hylla-cli/src/cmd/common.rs` and `crates/hylla-cli/src/cmd/ingest.rs` contain
production changes; the approved third builder file, `serve.rs`, was byte-reviewed and
needed no edit. One shared CLI cascade now resolves `DataDirs` and the
`models.embed_content` dimension before opening the corpus; the dimension is configured
before fully-qualified `Storage::ensure_schema`, and both CLI corpus-opening call sites
use that authority. True known-key absence remains honestly vectorless and emits one
explicit diagnostic; partial/bare/invalid model entries fail as typed config errors.
Focused `hylla-cli` common tests pass 21/21, a fresh-target CLI build passes, and real CLI
probes prove `F32_BLOB(8)` creation, typed width-8-versus-16 reopen failure without rewrite,
and missing dimension failure before corpus file/directory creation. Built-in Sol HIGH
falsification and headless Opus 5 HIGH proof both return final PASS after corrections.
The exact-SHA quiet local gate passed env-guard, fmt, fresh-target all-target/all-feature
Clippy, fresh-target standalone nextest discovery/compile, and six serial foreground
partitions totaling 2,399 passed with 17 intentional skips. Coverage is 91.38% lines /
90.28% regions; the full CLI is 36.94/38 MiB; the slim-sidecar Q4-dependent check remains
an honest skip. JSON/MCP parity and health, researcher seal/activation/hash checks, and
Graphify diagnostics are green. The documentation closeout containing this record is a
later candidate: it cites the product evidence but claims no own future CI result.

**PUBLISHED FIRST-WAVE STATE**: the bounded wave is committed as
FE3c-C `16aefb58`, WFAUTH-1 `465009b3`, MCPR-1 `c3ab86c9`, and NCA-1 `cc62e715`.
Every unit is independently proof/falsification-reviewed and focused-green; Graphify was
refreshed after every commit. The grouped checkpoint is locally gated, pushed, and
exact-SHA CI-green through `94063623`. The later `ec0fb28d` documentation closeout is
separately published by the parent documentation evidence above; no later amendment
inherits either checkpoint's status.

**PUBLISHED FRONTEND-AUTHORITY CHECKPOINT THROUGH `b8d4d41c` (BYTE-AUDITED, LOCALLY
GATED, PUSHED, AND EXACT-SHA CI-GREEN)**:

- FEQ1 is implemented and committed. `ec0940ce` expands `format:check` to the app root;
  the bounded semantic/mechanical reconciliation through `dd5b9ba8`, the accessible slider
  correction `6abe6375`, and the final Theme consumer `e3e72635` close the prior
  `ThemesSection.tsx` warnings without blanket suppressions. The published checkpoint reports
  `lint ./src` = **412 files / zero diagnostics** and `format .` = **413 files / zero
  diagnostics**.
- The committed app filesystem/editor authority is bounded to the Tauri app surface.
  `d0b0a682` establishes exact, replay-safe filesystem-watch lease ownership;
  `c00a60b2` makes editor reads/writes SHA-256-versioned and conditionally published under
  app-owned process-local path/namespace fencing, while app create/rename/copy/delete
  preserve no-clobber and causal ordering. `1ee75427` adds the `fs2` dependency later
  consumed by the theme authority's cooperating cross-process advisory lock; it does not
  make ordinary app filesystem mutation locks cross-process. This does **not** claim GDD
  graph+disk crash atomicity, hostile external-writer exclusion, or completion of any
  original backend pending unit.
- `54004326` adds the strict frontend `WatchLeaseSession`; `3dbf07ed` integrates it into
  production `useFileTree` with listener-before-read ordering, root/workspace epoch fencing,
  bounded dirty follow-up reads, and coalesced read-required lease ownership. `17940028`
  closes the direct `FileExplorer`/DnD consumer with immutable workspace authority,
  same-root local↔WSL stale-drag rejection, composite-tree focus, and active-file
  resynchronization. Primitive, integration, and interaction tests are committed.
- `3f210543` + `5d14a8e` + `233b13bb` + `5ce725ab` establish the local Tauri custom-theme
  authority: immutable revision publications, fail-closed bounded migration/validation,
  cross-process advisory locking with identity checks, optimistic CAS, durable replay
  receipts, select/upsert/delete/repair mutations, and post-publication versioned events.
  `a42a5a83` replaces the legacy custom-theme client store/event write path with a strict
  replay-safe Tauri client. `47757227` proves exact receipt-backed delete/restore provenance,
  replay, append-only survivor, selection, and raw-record fidelity. `e3e72635` closes
  `ThemeProvider` and Settings consumers over that authority with monotonic stale-response
  handling, non-mutating refresh, queued select/import/delete/repair, and tested cross-window
  conflict handling. The
  Windows-specific no-follow identity and directory-namespace flush branches were
  byte-reviewed and statically covered only; no Windows target/runtime probe ran locally.
- `6abe6375` gives every slider thumb an exact accessible name/value-text contract and wires
  the Settings zoom/opacity/blur controls to human-readable values.
- `542e2b2` installs exact logo sources copied from the bare orchestration repository into
  `app/assets/brand/`, records their provenance, and derives the web/Tauri icon family.
  The developer commissioned the artwork; Hylla, Inc. owns it and authorizes its use in
  this repository and application. The commissioned artist's identity and any separate
  trademark registration/status are not recorded here; Apache-2.0 is not asserted as a
  public third-party artwork license.
- At the published boundary, Graphify was refreshed after every commit. Immediately after
  native MCP config commit `4b04686d`, it reported **14,789 nodes / 39,916 edges /
  630 communities**. The later local wave has its own current count below and does not
  inherit this historical graph snapshot.
- The published checkpoint is clean and committed. This closes the bounded
  Explorer/Theme/branding/FEQ1 checkpoint, not the remaining frontend graph-renderer lane
  or the MVP.

**SESSION 2026-07-29/08-03 — THE DECISIVE FINDING: BUILT, TESTED, NEVER WIRED (READ THIS FIRST).**
Four capabilities are implemented and green in isolation and are NOT REACHABLE IN PRODUCTION.
This — not unit count — is why hylla cannot be dogfooded yet. Per-unit QA cannot find it;
only cross-seam audit does.

1. **You cannot edit one line of hylla CODE through hylla today.** QA-confirmed twice:
   `SettingsDb::lsp_set` (`crates/hylla-settings/src/lsp.rs:63`) has ZERO production callers —
   every call site is under `#[cfg(test)]` (`lsp.rs:189-409`, `lib.rs:254`,
   `hylla-mcp/src/tools/gdd.rs:5751` beneath the `#[cfg(test)]` at `:5707`). There is no
   `hylla lsp` CLI subcommand and no devserver/Tauri write route. So `lsp_gate` fail-closes and
   every `edit_region`, `create_file`, and `move_file`-destination on a `.rs` file is REFUSED.
   **Important scope nuance:** non-code files ARE writable by design —
   `crates/hylla-mcp/src/tools/gdd.rs:3506-3515` and `:3539`
   (`if grammar_class(path) != GrammarClass::Code { return Ok(()); }`) deliberately exempt
   Markdown/Text/Json/Yaml/Toml/Xml/Makefile because "G12 dogfood depends on plain + config files
   being writable". So GDD is usable for docs/config TODAY and dead for code. The product
   thesis — agents editing CODE through hylla — is switched off with no switch to turn it on.
2. **Prompt templates are WRITE-ONLY with respect to generation.** Corrected 2026-08-03 after QA
   refuted an earlier overstatement: `crates/hylla-settings/src/prompt.rs` DOES have landed
   production CRUD surfaces — devserver `/prompt` (`crates/hylla-fe-api/src/bin/devserver.rs:526-527`,
   handlers `:937/:963/:984`) and Tauri `hylla_prompt_*` (`app/src-tauri/src/settings_cmds.rs:271-359`),
   with FE coverage in `app/tests/e2e/settings-prompts.spec.ts`. The true and narrower defect:
   **NO generation path ever READS a settings prompt template.** Separately, `hylla-llm`'s built-in
   registry is consumed outside its crate only by concept code
   (`hylla-concept/src/analogy/verdict.rs`), and `crates/hylla-mcp/src/tools/enrich.rs`'s
   `EnrichmentContextOutput` has NO prompt field at all — its `algo_provenance`/`algo_version` are
   agent free-text. So enrichment cannot produce grounded summaries even though the templates are
   editable end to end.
3. **The prompt registry is keyed on a vocabulary structural ingest never emits — ROOT CAUSE
   BYTE-VERIFIED 2026-08-03.** `crates/hylla-ingest/src/builder/code.rs:695` mints declaration
   kinds as `format!("code.{}", block.kind)` where `block.kind` is the RAW TREE-SITTER GRAMMAR
   KIND (`crates/hylla-ingest/src/parser.rs:102-103`). So ingest emits `code.function_item`,
   `code.struct_item`, `code.impl_item`. But `hylla-llm`'s `from_bage_kind`
   (`crates/hylla-llm/src/prompts/mod.rs:83-99`) expects a NORMALIZED taxonomy —
   `"function"`, `"struct"`, `"trait"` — so `function_item` matches nothing and returns
   `PromptError::UnknownNodeType`. `code.File` works ONLY because it is hardcoded at
   `builder/code.rs:651`. Every declaration in every supported language fails with
   `prompt-unregistered` EXCEPT Ruby's bare `method`/`class`/`module`, which coincidentally match
   `from_bage_kind`'s aliases (verified against `tree-sitter-ruby-0.23.1/src/node-types.json`).
   That per-language accident STRENGTHENS the root cause: a coincidence in one grammar is exactly
   why a mapping patch does not converge.
   **Why this is not a mapping patch:** grammar kinds are per-language and unbounded
   (`function_item` Rust, `function_declaration` Go, `function_definition` Python), so teaching
   `from_bage_kind` the grammar vocabulary does not converge. Meanwhile `builder/code.rs:345`
   shows TIER-2 sites ALREADY use a canonical `code.<Family>` taxonomy. The real defect is that
   tier-1 declarations never adopted that canonical taxonomy while the prompt registry was
   written against it. Normalizing tier-1 kinds touches NODE IDENTITY (`kind` is part of a
   node's structural identity), so this is a design unit, not a fix.
   PR1a is **BLOCKING** and its three files were REVERTED from the tree 2026-08-03
   (`hylla-llm/src/prompts/mod.rs`, `hylla-llm/src/lib.rs`, `hylla-mcp/src/tools/enrich.rs`).
   Tests passed while real data would fail — the exact green-tests/broken-product shape, because
   the fixtures fed the registry its own vocabulary instead of the producer's output.
4. **`hylla serve` with no authority tuple binds UNRESTRICTED** — STILL TRUE in the tree:
   `crates/hylla-cli/src/cmd/serve.rs:90-92` "With no tuple the binding is unrestricted (manual
   full-surface serving)". All narrowing comes from lagom arg-pins only.
   Second clause CORRECTED 2026-08-03: "request authority never reaches the upstream argv" was
   true at committed HEAD but is **already fixed by the uncommitted WFAUTH-2/3 in tree** —
   `crates/hylla-harness/src/workflow.rs:106-110` now documents per-request appending, the
   production call site is `workflow.rs:331` `materialize_authority_upstream(&scope, &route.upstream, session_id)`,
   `bind_gdd_identity` is at `:122`, and the implementation is `gate.rs:786` with
   `AuthorityShape::Pair` at `gate.rs:480/525/635`. Do NOT read `WFAUTH-2→WFAUTH-3` in the pending
   chain as un-started: it is written and NON-BLOCKING-reviewed, awaiting commit.

**CI IS RED AT `81da8226` — READ BEFORE ANYTHING ELSE (2026-08-04).** GitHub Actions run
30881203945 FAILED both jobs. Root cause, from the log:
`Ingest(ReadCheckpoint(IngestCheckpointUnsupported))` — five tests in
`crates/hylla-mcp/src/tools/ingest.rs` (`:572`, `:673`, `:748`, `:859`, `:952`) — a crate the push
DID touch (`enrich.rs`, via `ae4d9d58`/`38140839`/`e4ab1323`) in a FILE it never touched.
**ROOT CAUSE (corrected 2026-08-04 after a first, WRONG diagnosis — byte-verified):** the failing
tests build the REAL adapter (`ingest.rs:505`, `:816` `LibsqlStorage::open_in_memory()`). The
fail-loud default is hit by `crates/hylla-mcp/src/tools/ingest.rs:106`
`struct StorageAdapter(std::sync::Arc<dyn Storage>)` with `impl Storage for StorageAdapter` at
`:109` — a HAND-WRITTEN FORWARDING NEWTYPE that manually forwards ~30 trait methods and forwards
NONE of the four checkpoint methods (grep for all four in that file = 0 hits), so it inherits
`crates/hylla-storage/src/traits.rs:1437`/`:1451` `Err(StorageError::IngestCheckpointUnsupported)`.
**The earlier claim that `InMemoryStorage` caused this was FALSE** — `hylla-mcp` never references
it; it is defined only in `crates/hylla-test-support/tests/self_test.rs`. Deleting the double
would NOT fix CI.
**FIX:** forward the four checkpoint methods in `StorageAdapter` (or make the newtype delegate
generically). Do NOT "fix" this by letting the pipeline degrade when checkpoints are unsupported —
the fail-loud default is CORRECT and that would trade safety for green.
**SECOND, STILL-LATENT INSTANCE:** `crates/hylla-mcp/src/tools/skill.rs:153`
`impl Storage for CommittedOnlyReads<'_>` has the same gap (zero checkpoint forwarding) and is
PRODUCTION code. Fix both.
**CLIPPY — RETRIEVED (the earlier "unretrieved" note is superseded).** Five errors, ALL in
`hylla-ingest` (lib), UNRELATED to checkpoints — lint debt from `22908804`:
1. `clippy::collapsible_if` — `crates/hylla-ingest/src/embedding.rs:775:9`
2. `clippy::too_many_arguments` (9/7) — `crates/hylla-ingest/src/pipeline.rs:648:5` `ingest_inner`
3. `clippy::result_large_err` — `pipeline.rs:1266:10` (largest variant
   `IngestError::EmbeddingAfterReconcile`, `pipeline.rs:268-274`, ≥160 bytes)
4. `clippy::result_large_err` — `pipeline.rs:1280:10` (same variant)
5. `clippy::too_many_arguments` (8/7) — `crates/hylla-ingest/src/report.rs:700:1` `validate_completed`
The two CI failures do NOT share a cause.
This push had NO local gate (killed at exit 143 by developer instruction); a full local run
would have caught it. Do not repeat that.

**ARCHITECTURAL FINDING — HAND-WRITTEN `impl Storage for X` FORWARDERS ARE THE DUPLICATED-LOGIC
CLASS (dev-raised 2026-08-04; first diagnosis was WRONG, this is the corrected, byte-verified
version).** The developer asked whether "the double must mirror the port" means we hand-write the
same semantics twice instead of writing them once behind an interface. **The developer's instinct
was right; the orchestrator's first anchor was wrong.** Corrected facts:
- **`rg "impl Storage for" crates/` = 14 hand-written implementations.** Two are PRODUCTION
  forwarding newtypes: `hylla-mcp/src/tools/ingest.rs:109` (`StorageAdapter`, wraps
  `Arc<dyn Storage>`) and `hylla-mcp/src/tools/skill.rs:153` (`CommittedOnlyReads`). Neither
  forwards any of the four ICKPT checkpoint methods. The rest are test-side impls with the same
  gap (`hylla-enrich/tests/real_ingest_regression.rs:51`,
  `hylla-concept/tests/handlers_libsql.rs:446`, `hylla-checks/tests/support/mod.rs:62`,
  `hylla-fe-api/src/api.rs:489`, `hylla-ingest/src/retraction/apply.rs:1940`,
  `hylla-storage/src/traits.rs:2627`).
- **This is the real duplication:** every time the `Storage` trait grows, ~14 sites must be
  updated by hand, and any that are not silently inherit a fail-loud default. That is a manual
  mirror maintained by discipline rather than by the type system — exactly the shape the developer
  described. ICKPT is the receipt: four new methods, two production forwarders not updated, CI red.
- **CORRECTIONS to the earlier version of this block, all byte-verified:** `InMemoryStorage` is
  NOT in `contract.rs` (only two doc-comment mentions); it is defined solely in
  `hylla-test-support/tests/self_test.rs` (~2.8k lines, not ~10k). `contract.rs` is the shared
  `storage_contract_suite<S: Storage, F: Fn() -> Fut>` port spec, NOT the double. The claimed
  "cheating impl" in `self_test.rs` DOES NOT EXIST — `self_test.rs:9-11` states a COUNTERFACTUAL
  ("if this file's `InMemoryStorage` ever cheated…"), so there is nothing to preserve. Running the
  suite against libsql is NOT new work: `crates/hylla-storage-libsql/tests/contract.rs` ALREADY
  does it twice (`libsql_storage_passes_the_full_storage_contract_suite` and
  `…_with_a_configured_vector_dim`). And Nebula is NOT SPEC-planned — `docs/PLATFORM_VISION.md:89-92`
  says "NOT adding nebula now. SUPERSEDED by finding F: NO ACTION"; it is ROADMAP item 11, deferred
  in `docs/DEFERRED.md:21` (RM11).
- **`contract.rs` contains ZERO of the four checkpoint methods — the contract suite does not cover
  ICKPT at all.** So a "faithful double" would NOT have caught this failure, and deleting the
  double changes ICKPT coverage by exactly nothing. The suite's real live justification is that it
  is the executable port spec proving `hylla-storage-libsql` conforms.
**THE ACTUAL FIX DIRECTION (needs a developer ruling; do NOT execute unasked):** stop hand-writing
forwarders. Options to evaluate — (i) a blanket `impl<T: Deref<Target = dyn Storage>> Storage for T`
or a delegating macro so a wrapper cannot silently omit a method; (ii) make the four checkpoint
methods have NO default body, so every impl must decide explicitly and the compiler enforces it
(this converts a silent runtime failure into a build error, at the cost of touching all 14 sites
once); (iii) extend `storage_contract_suite` to cover the checkpoint surface so conformance is
tested rather than assumed. (ii) + (iii) together would have made this failure impossible.
Deleting `InMemoryStorage` is a SEPARATE, much smaller question (~2.8k lines) and is NOT the fix
for the CI failure.

**MODEL POLICY CHANGED — DL-140, dev-ruled 2026-08-04. Now in `HYLLA.md` §5, nowhere else.**
Planning = **Fable AND Sol HIGH, BOTH** (two lenses on every plan, not alternatives).
Falsification QA = **Sol** (HIGH on RISKY, LOW|MEDIUM routine). Proof QA = Opus. Builders = Opus.
Research and everything else = Opus. Sonnet/Haiku/Luna remain banned.
**Why:** this session used Sol exactly ONCE (lagom LGM-1) and ran everything after that on
Fable + Opus only — 8 fable + 17 opus dispatches, zero Sol. The cost was measured: two
consecutive OPUS QA passes over the same handoff, and round 2 refuted round 1 AND caught a FALSE
root cause round 1 had passed over. Acting on round 1 would have sent a session on a ~2,800-line
refactor that fixed nothing. **Opus-vs-Opus is not an independent lens.** Sol reaches via headless
`codex exec` with `-c mcp_servers.hylla_researcher.enabled=false` (HYLLA §7 makes Graphify the
agents' tool, not Hylla).
**GOVERNANCE CONSOLIDATED 2026-08-04:** `AGENTS.md` deleted by the developer (do not recreate);
`HYLLA.md` is the SINGLE authority for architecture, quality, safety, sequencing, model policy,
git, and audit; `CLAUDE.md` in the bare root and in `main/` are POINTERS carrying no independent
rules. A rule that lives in two files drifts in two files.

**MANDATORY SWEEP — FIND EVERY OTHER INSTANCE OF THE DUPLICATED-LOGIC CLASS (2026-08-04).**
The port double is ONE instance of a class, not an isolated bug. Before the next feature lands,
sweep the tree for the same shape and report findings with file:line — do not fix silently:
1. **Hand-written forwarders/wrappers over a port.** The VERIFIED instance is `Storage`: 14
   hand-written `impl Storage for …`, of which `hylla-mcp/src/tools/ingest.rs:109` and
   `hylla-mcp/src/tools/skill.rs:153` are PRODUCTION forwarding newtypes that silently inherited
   fail-loud defaults when the trait grew. Apply the same test to every other port — for each,
   run `rg "impl <Trait> for"` and ask: how many hand-written impls, and would adding a method
   with a default body silently break any of them? Ports to check: `Embedder`/`ChatModel`/
   `AnalogyJudge` (hylla-llm), `DocLoader`/`BlobStore` (hylla-doc/hylla-blob-fs), the parser port.
   Note the distinction that matters: a wrapper that FORWARDS is duplication; a genuinely
   different adapter is not.
2. **Semantics restated in more than one place.** Grep for the same INVARIANT enforced twice —
   CAS/ABA guards, forward-only window closing, scope/branch validation, digest canonicalisation,
   fail-loud refusal predicates. If two files independently decide the same rule, one is drift
   waiting to happen. `reject_applied_checkpoint`'s call-site list (13 sites across apply.rs,
   artifact.rs, vector.rs, mapping.rs, reconcile.rs, advance.rs, promote.rs) is a good place to
   start: is that a shared gate or seven copies of a policy?
3. **Vocabularies defined twice.** The PR1a defect IS this class: tier-1 kinds use raw grammar
   strings while tier-2 and the prompt registry use a canonical `code.<Family>` taxonomy. Find
   every other place two subsystems name the same concept differently — node kinds, edge
   families, scope keys, error tags, MCP wire names versus internal enum names.
4. **Test fixtures that model an assumed contract instead of the real producer's output.** Three
   byte-verified instances already: the tautological vector assertion, PDF tests that early-return
   PASS when Pdfium is absent, and PR1a's fixtures feeding the registry its own vocabulary. For
   every hand-built fixture, ask: does a PRODUCTION path actually emit this shape?
Deliverable: a findings list, severity-tagged per DL-139, appended to this handoff. This sweep is
higher value than any single pending unit — it is the class that produced four unwired subsystems
and a red CI, and per-unit QA structurally cannot see it.

**NIX — DECIDED 2026-08-04: KEEP.** `app/flake.nix` and `app/nix/package.nix` (100 lines total)
arrived with `2a8c5161 feat(app): vendor terax v0.8.5 as FE base`. Nothing in hylla depends on
them. The developer has ruled to KEEP them. Do not propose deleting them again.

**CODE-SIZE ACCOUNTING (measured 2026-08-04; the raw totals are misleading).** `rak .` reports
223,287 Rust lines and ~93k TS/TSX, which reads as enormous. Actual decomposition:
- Rust: **`223,287` tracked lines across 347 files** (`git ls-files -- '*.rs' | xargs wc -l`;
  `tokei` says 223,034 — small tool-to-tool variance, do not chase it). An earlier `223,634`
  figure in this file was an off-by-one-per-file counting artifact; the same artifact explains
  `7,540` vs `7,537` and `7,410`/`2,779` vs `7,409`/`2,778` elsewhere in these notes.
- **`92,110` (~41%) sit inside `#[cfg(test)]` blocks** (brace-matched, NOT first-attribute-to-EOF)
  + `21,399` in integration `tests/` dirs + ~`7,537` in `hylla-test-support`.
- Comments: `tokei` reports **43,440 (~19.5%)**. An earlier `54,672 (~24.5%)` figure in this file
  came from `rak` and could NOT be reproduced by tokei or by line-prefix counting (~45.8k) —
  treat ~43-46k / ~19-21% as the defensible range and name the tool when quoting it.
- Net production logic is therefore ROUGHLY **90-110k lines** — an estimate, not a measurement;
  nobody has subtracted comments-inside-test-blocks from the test total, so do not quote a
  narrower band than this without deriving it.
- TS/TSX is largely NOT written here: `2a8c5161` vendored terax v0.8.5 as **93,567 insertions
  across 630 files**.
Caution for whoever re-measures: a naive "first `#[cfg(test)]` to EOF" heuristic is WRONG — files
like `crates/hylla-mcp/src/tools/gdd.rs` carry `#[cfg(test)]` on interspersed helpers from line 81,
which inflates that file from a true 60.4% to a false 99.4%. Use brace matching.

**GRAPHIFY IS STALE (2026-08-04).** `graphify update .` REFUSED to overwrite: new extraction
15,732 nodes vs existing `graph.json` 16,256, suspecting missing chunk files. The shrink is
PLAUSIBLY legitimate (PR1a was reverted, removing symbols) but was NOT byte-verified, so
`--force` was deliberately not used per the standing rule (inspect the delta first; force only
when the shrink is expected AND verified). **Verify the 524-node delta before forcing.**

**OPEN QUESTIONS, SUSPICIONS, AND MUST-INVESTIGATE (2026-08-03). Each item is tagged
VERIFIED / SUSPECTED / UNKNOWN. Do not treat a SUSPECTED item as fact, and do not drop it.**

- **UNKNOWN — what deleted `AGENTS.md`.** Found deleted in the working tree 2026-08-03, restored
  via `git checkout --`. Last committed `010717b5`. No dispatch was authorized to touch it and no
  agent reported doing so. **Investigate:** grep the wave transcripts under
  `~/.claude/projects/<encoded-cwd>/<session>/subagents/**` for `AGENTS.md` writes/deletes. If an
  agent did it, that is a scope violation and the allowlist enforcement needs review. If nothing
  did, suspect an orchestrator-side command with broader effect than intended.
- **VERIFIED — this push had NO local gate.** The workspace `nextest` run was killed mid-flight
  (exit 143) at developer instruction; hosted CI is the ONLY gate for `81da8226`. This deviates
  from HYLLA §5's quiet-tree-gate-before-push. If CI is green it is genuine evidence for the test
  suite, but it does NOT cover the six-partition coverage floor, the size tripwire, or the
  frontend gate. **Run the full local gate before the next push.**
- **VERIFIED, CAUSE UNKNOWN — a 6-day-old orphaned MCP stack was holding the corpus DB open.**
  `lagom serve` → `hylla serve` (PIDs 46533/46535, PPID 46520) ran from 2026-07-28 10:25 until
  killed 2026-08-03 — through the frozen session and this entire session. A second stack
  (78733/78734/78735, incl. `graphify.serve`) was 53 minutes old, from this session's `codex exec`
  canaries. All five killed by exact PID. **SUSPECTED consequences to check:** (a) a long-lived
  reader on the corpus may have contributed to slow/contended local test runs — several gates this
  session ran 25-45 minutes; (b) any measurement taken while it ran may be suspect; (c) it is a
  LIVE instance of the lagom orphan class fixed in lagom 0.1.1 (`LGM-2`), running the OLD binary,
  so it could never reap itself. **Investigate:** whether hylla itself orphans MCP children, and
  whether anything else holds the corpus open across sessions.
- **VERIFIED — the sealed researcher reports 0 nodes.** The lagom-gated `hylla_researcher` MCP
  initializes and answers, but `hylla_graph_stats` returns a 0-node corpus. **UNKNOWN whether**
  this is a wrong DB path in `.codex/hylla-researcher.toml`, a genuinely empty corpus, or a
  scope/branch mismatch. This blocks using hylla to reason about hylla and must be resolved before
  G12 relies on the researcher for evidence.
- **VERIFIED, RULING PENDING — ICKPT needs TWO HYLLA amendments.** It adds `apply_ingest_candidate`
  and `finalize_ingest_candidate` as trait-level write entrypoints, where §1 enumerates
  `apply` + `apply_cas` + `promote_working` exhaustively; and it REPLACES the ratified structural-
  ingest crash-recovery model ("atomic apply + run journal → wipe+redo") with durable-checkpoint +
  idempotent replay — there are zero `journal` references left in `pipeline.rs`. Mitigations are
  real: `IngestCandidateApply.changes` IS a `ChangeSet`, and both legs reuse the existing apply
  machinery. Orchestrator recommendation was to RATIFY both; **no developer ruling has been given
  and the code is now COMMITTED and PUSHED ahead of that ruling.**
- **VERIFIED, UNRESOLVED — `L2`'s replacement vector assertion has no production-path falsifier.**
  The verifier rated it MAJOR: the new score bound's discriminating power is argued from the test's
  own query vector, not proven by suppressing a production write. The tautology it replaced is
  gone, but the new assertion's strength is unestablished.
- **VERIFIED, UNRESOLVED — `WFAUTH`'s `AuthorityShape::Pair` removes the fail-closed mint backstop
  for pair-shaped tools that are NOT WgS**, notably the PRIVILEGED `hylla_ingest`, which has no
  server-side `AuthorityBinding` gate at all. Currently mitigated ONLY because no shipped profile
  keeps it — that is a coincidence, not a control. **Investigate before any profile change.**
- **VERIFIED, PENDING — `ICKPT-M`** (migration backstop; `ALTER TABLE ADD COLUMN` can never install
  a table-level CHECK, so a pre-fix database keeps a permissive one forever) and **`SVCHK`**
  (`snapshot_versions` NULL-pairing has no CHECK; a naive one collides with the deliberate F8
  fail-loud handling of legacy rows — POLICY ruling required, orchestrator rec is keep F8).
- **SUSPECTED — the recurring defect class is "tests model an assumed contract, not the real
  producer's output."** Three byte-verified instances this session: the tautological vector
  assertion; PDF tests that early-return PASS when Pdfium is absent; and PR1a's fixtures feeding
  the prompt registry its own vocabulary instead of ingest's. **Investigate systematically** — this
  class is invisible to per-unit QA and is the most likely place further "green but broken"
  surfaces are hiding.
- **VERIFIED, DEFERRED (lagom, separate repo)** — `docs/RELEASING.md` still shows `v0.1.0` in its
  example commands; registry publishing to PyPI/npm/crates.io for 0.1.1 was deliberately NOT done
  (waiting for the coordinated hylla launch); `MCPID` (hylla's MCP server advertises itself as
  `rmcp` 2.1.0 because `hylla-mcp` never overrides `get_info`) remains open in THIS repo.

**ORDERED PATH TO DOGFOODING (from the GDD edit-leg audit; supersedes lane-order guessing).**
Do these before any further MVP-lane work:
1. **Expose LSP registration** (`hylla lsp set/list/remove`, or make the L2 gate config opt-in).
   Nothing else matters until this lands — everything downstream is untestable on real Rust.
2. **Add `hylla_gdd_read{node_id}`** returning region bytes + current `region_hash` (plus a
   whole-file variant). Without it "agents never use built-in file tools" is unimplementable and
   every edit is a blind rewrite.
3. **Add a parse floor** — reject an edit whose post-edit tree has ERROR nodes before commit, and
   stop `ScopeLost` from silently closing a node when the real cause is a syntax error.
4. **Mint new declarations in the fold** — emit `WorkingSetOp::Open` for post-edit blocks with no
   pre-edit row, or at minimum fail loud with the untracked count. Silent under-representation is
   the biggest threat to graph quality once editing starts.
5. **Non-destructive exit** for disk-landed/graph-rejected: a path-scoped `hylla_gdd_rederive`.
6. Wire `rename_changeset` into `move_file` (G10) · 7. `hylla_gdd_status` · 8. `G12b` regenerate
`packaging/lagom/gdd-editor.toml` from the live registry · 9. strengthen the concurrency lock
(disk-hash-vs-graph `file_raw_hash` equality, not XOR) · 10. reconcile GDD docs (strike the
`next_version` bug note; the 2026-07-12 "~35% built" verdict badly understates the tree).

**SEQUENCING RULING: dogfooding does NOT require MVP feature-complete.** The concept lane
(`E7b-2B`/`E7c`/`E8`), `FE3d`, `Q4`, `GPAR-PRE`, and `PR1b`/`PR1c` are NOT needed to use GDD.
A working dogfood loop is roughly 11 units (GDD items 1-5, `WFAUTH-2/3`, `G12b`, `NCA-2/3/4`,
`WF5C`) versus ~28 for full MVP feature-complete. Build the remaining lanes THROUGH hylla so the
rest of the roadmap becomes dogfood evidence instead of a separate G12 exercise.

**CURRENT STATE 2026-08-03 (measured, supersedes every earlier count in this file).** HEAD is
`b14ab9c0`; `origin/main` is `1c0897e6`; **19 commits unpushed**. Working tree: **30 modified +
4 untracked**, compiles clean (`cargo check --workspace --all-targets`, zero errors). The 4
untracked are `crates/hylla-ingest/src/code_only.rs`, `crates/hylla-ingest/src/pipeline/`,
`crates/hylla-storage-libsql/src/artifact_mutation.rs`,
`crates/hylla-storage-libsql/src/ingest_checkpoint.rs`.
**`AGENTS.md` IS DELETED, DELIBERATELY — RESOLVED 2026-08-04.** The orchestrator found it missing
on 2026-08-03, assumed a scope violation, and RESTORED it. That was WRONG: the DEVELOPER deleted
it, from both the bare root and `main/`, on purpose. It has now been deleted again and staged.
**Do not recreate it.** All Codex-runtime rules that lived there are folded into `HYLLA.md`, which
is now the SINGLE authority; `CLAUDE.md` (bare root and `main/`) is a pointer with no independent
rules. Lesson recorded: the orchestrator inferred a violation from an unexplained state change
instead of asking — check with the developer before "restoring" a deliberate removal.
**`uv.toml` was DELETED 2026-08-03** on a developer-approved recommendation (untracked, sole
content `offline = true`, referenced nowhere, a latent offline-forcing trap for any `uv` command
run from `main/`). Any earlier paragraph in this file saying it was "left in place pending a
ruling" is superseded.

**UNCOMMITTED WORK IN TREE.** ICKPT plus this
session's four units. Review status: `L1` artifact-lock escape NON-BLOCKING (explicit
`abandon_ingest_candidate`; byte-verified inverse; refuses `Finalized` to protect forward-only;
a not-actually-dead ingest fails loud rather than resurrecting) · `L2` vector-test replacement
NON-BLOCKING with a MAJOR (the new score bound has no production-path falsifier) · `WFAUTH-2/3`
NON-BLOCKING with a MAJOR (`AuthorityShape::Pair` removes the fail-closed mint backstop for
pair-shaped NON-WgS tools, notably privileged `hylla_ingest`, which has no server-side
`AuthorityBinding` gate; mitigated only because no shipped profile keeps it) · `PR1a` **BLOCKING**
per finding 3 — do not commit PR1a's `hylla-llm`/`enrich.rs` changes without the vocabulary fix.

**LAGOM 0.1.1 RELEASED (separate repo, DONE).** Six defects fixed and gated: `tools/list`
projection bypass (id-representation, downstream-controlled), no-timeouts/orphaned children,
name-variant forwarding past a `drop` policy, silently-ungated policy, `validate_only`+`Teardown`,
and preflight JSON-RPC error replies replacing an opaque EOF. Pushed `dc6c447..5c7ac1a`; tags
`v0.1.1` + `go/v0.1.1`; `just ci` 202 passed/0 failed/1 ignored; parity 18 cases/3 faces/zero drift.
**Privacy:** the committed wasm blob leaked the developer's macOS username 71× as panic-location
metadata; fixed via `--remap-path-prefix` with a build-time tripwire, verified zero in the
proxy-served `go/v0.1.1` artifact. The published `go/v0.1.0` copy is IMMUTABLE on
proxy.golang.org and cannot be recalled — accepted knowingly (no users yet).

**GOVERNANCE ADDED THIS SESSION:** DL-137 (lagom review + DL-136 corrections), DL-138 (Fable owns
planning and plan-proof QA; plan QA MUST byte-verify every cited path — a dispatch shipped two
fabricated paths), DL-139 (refuter verdicts are severity-gated `BLOCKING`/`NON-BLOCKING`; a
14-agent wave returned 8/8 REFUTED while severity triage found only 6 MAJOR, 5 of them prose).

**SESSION FREEZE + RECOVERY 2026-07-29 (DL-133..136; READ FIRST).** The 2026-07-28 session
froze mid-unit. *(HISTORICAL SNAPSHOT — the figures in this paragraph describe 2026-07-29
recovery time, NOT the current tree. Current state is the measured block above: HEAD `b14ab9c0`,
19 unpushed. Seven commits landed after `bbb21d26`: `010717b5`, `e3b22688`, `16c78e2b`,
`007c500b`, `0bb17211`, `34a2407a`, `b14ab9c0`.)*
State on recovery: `bbb21d26` was HEAD with **twelve commits past the last
pushed/CI-green checkpoint `5c0bef94`** (E4C-1B0F `b3018ba1`, E4C-1B1E `4b42a187..ae4d9d58`,
E4C-1B1R `8acb6350..bbb21d26`) — none gated, pushed, CI-verified, or documented. On top of
that sits a large **uncommitted, unreviewed** working tree registered as `ICKPT` in
MVP_EXECUTION_PLAN §0-A. Do NOT commit `ICKPT` wholesale; only `ICKPT-CHK` is reviewed.

- **`ICKPT-CHK` is fixed and green.** The freeze point was a red test:
  `schema::tests::ingest_checkpoint_schema_rejects_invalid_digest_state_and_payload_cardinality`.
  Root cause was a three-valued-logic trap — SQLite ACCEPTS a CHECK that evaluates to NULL, so
  the `publication_mapping_*` OR-chain silently accepted violating rows. Fixed with explicit
  `IS NOT NULL` guards; 374/374 confirmed by builder, Sol HIGH, and orchestrator independently.
  Follow-ups `ICKPT-M` (migration backstop, currently victimless — the table is in NO commit)
  and `SVCHK` (snapshot_versions pairing, needs a POLICY ruling) are registered.
- **Agent audit was silently dead and is now repaired (`010717b5`, DL-134).** `SubagentStop`
  does not fire for Workflow children, and a bare-root session loads NO hooks at all (no
  `.claude/settings.json` there) — so neither `agent_audit.py` nor `subagent_gate.py` ran, with
  no `.toon` AND no error line. "No audit file" was indistinguishable from "clean run". Audit
  delivery is now **sweep-first**: run
  `python3 -B main/.claude/hooks/agent_audit.py --sweep <transcriptDir>` after EVERY Workflow;
  it exits 1 when a target yields no transcript. A false-negative `graphify_first` verdict
  (CLI graphify was not recognized) was fixed in the same commit.
- **Model policy (DL-133): Opus is the ONLY Claude tier** — builders, planning, proof QA,
  falsification, closeout, research. Fable retired as a dispatch tier; risk rides on EFFORT.
  Sol stays the sole cross-family lens. The 2026-07-27 uncommitted `AGENTS.md` flip to
  sol/terra builders was reverted; the separate wave-batching ruling was kept.
- **Sol lens is live from Claude orchestration.** `AGENTS.md`'s "never headless `codex exec`"
  is **Codex-runtime-scoped only** and does NOT bind Claude Code (dev ruling 2026-07-29).
  Shape: `codex exec --model gpt-5.6-sol -c model_reasoning_effort=high
  -c mcp_servers.hylla_researcher.enabled=false --sandbox read-only --skip-git-repo-check
  --json`. Two infra blockers were fixed/found getting there: the pinned `UV_CACHE_DIR`
  lacked `mcp==1.28.1` under `--offline` so graphify MCP could not start for Codex (cache
  warmed); and **lagom fails Codex's initialize in every sandbox mode** despite answering a
  manual initialize correctly — recorded as a lagom-side finding (we own lagom). Researcher
  MCP is not needed for QA anyway: HYLLA §7 makes Graphify the agents' tool, never Hylla.
- Untracked `main/uv.toml` (sole content `offline = true`) was left by the frozen session,
  undocumented and referenced nowhere. It did NOT cause the graphify-MCP breakage — that was
  the explicit `--offline` in the Codex graphify args plus an unwarmed pinned `.uv-cache`, and
  `uv.toml` is redundant with that flag. It IS a latent diagnostic trap: it silently forces
  offline for ANY `uv` command run from `main/`, so a manual reproduction from `main/` can
  behave differently from one run elsewhere. **RESOLVED 2026-08-03: deleted on a
  developer-approved recommendation. The file no longer exists; do not go looking for it.**

The audited pending product chain is now
`ICKPT review slices→ICKPT-M` ∥
`E7b-2B1→E7b-2B2→E7c` ∥
`FE3d` ∥ `WFAUTH-2→WFAUTH-3→G12b` ∥
`NCA-2→NCA-3→NCA-4` ∥ `GPAR-PRE` ∥
`EM2B→E4C-1B2` ∥ `Q4` ∥
`PR1a→(PR1b ∥ PR1c)` ∥ `Em5C` ∥ `Em5K` ∥ `WF5C` ∥ `E8`. FEQ1 and the bounded frontend-authority
checkpoint are complete and published. **Hylla is not frontend-complete or
MVP-feature-complete.** The first bounded builder wave is published and exact-SHA
CI-green; do not dispatch the next wave until the developer resumes after this required
handback. `E4C-1B0` was unblocked by WFAUTH-1 and is now independently published and
exact-SHA CI-green through `5c0bef94` / run 30312882669.
E4C split integration remains after EM2B, E7c remains serial after E7b-2B, and FE3d remains
serial after FE3c-C. Later waves do not inherit the first wave's green evidence. After
every listed prerequisite is green, **WF-4 G12 dogfood
is the mandatory stop + major handoff**; do not advance beyond it.

**DL-124 PRE-DISPATCH FINDINGS (BYTE-VERIFIED; DO NOT PAPER OVER):**

- E4 cannot start as an ingest-only edit. Libsql vector dimension must be configured before
  `ensure_schema`, while the shared opener currently creates the schema before production
  model resolution. `E4C-1B0` owns one config-aware bootstrap/reopen authority shared by
  ingest and serve/search. `E4C-1B1E` then owns explicit embedding and enrichment
  eligibility: locatorless/contentless `registry.SlotAnchor` bookkeeping nodes must not enter
  either workstream, but legitimate contentless document roots remain bottom-up
  summarizable. Target-ineligible summary submissions must fail loud. `E4C-1B1R` then owns
  vector-or-persisted-reject plus typed fallback events; split stays `E4C-1B2` after EM2B.
  E4C-1B0's final plan intentionally excludes three separately registered follow-ups:
  `E4C-1B0F` applies dimension-first opening to the Tauri/devserver corpus openers;
  `Em5C` lands the general settings.db-aware consumer cascade instead of inventing one in
  the CLI; and `Em5K` adds typed prefix/key presence so empty or unknown-only
  `models.embed_content` tables cannot masquerade as true absence. These are explicit
  pending units, not claims supplied by the B0 candidate.
- Storage-backed refine still has only the pure exact-ID compiler. The approved atomic
  multi-scope transaction is split into `E7b-2B1` storage primitive and `E7b-2B2`
  handler/lowering, followed serially by E7c MCP/inventory/authority funnels.
- The current cross-artifact link path remains caller-authored and slug-reconstructing,
  constructs an authless OpenAI-compatible client directly, omits `check_write`, and has no
  standing trigger. E8 must close all of those boundaries; neither concept-done markers nor
  hand-authored concept cards are end-to-end evidence.
- `.epub` currently routes into the PDF-only loader; no EPUB fixture or persisted
  paper/book/ebook kind exists. Two ordinary PDF tests return early as PASS when Pdfium is
  absent. PR1b owns real routing/kind/prompt proof and must make missing Pdfium an honest
  opt-in/skip or provision it in CI before hosted green is cited as PDF evidence.
- The previous restarted Codex task exposed no Hylla MCP tools because it was rooted at
  `/Users/evanschultz/Documents/hylla`, not this repository; Codex cannot hot-load project
  MCP config after task creation. The local bare orchestration root
  `/Users/evanschultz/Developer/hylla/hylla` now owns canonical operational configs for both
  clients: `.codex/config.toml` registers required `hylla_researcher` plus Graphify, and a
  real `.mcp.json` replaces the former symlink/direct broad Hylla route with the same
  lagom-sealed researcher plus Graphify. Both anchor to the stable `main/` release,
  Graphify graph, and isolated `.hylla/codex-researcher` state so parallel implementation
  worktrees do not redefine research authority. `codex mcp list` from the bare root lists
  both servers enabled; an unsandboxed `claude mcp list` connects to both; live
  `lagom validate` is grounded; the researcher activation table remains zero rows with
  unchanged SHA-256
  `5fdcd59e7d387139a2df5058beff5cc52c0240a3d2303ccf1c666c8180ac2755`.
  MCPR-1 still pins and hides `hylla_search.reinforce=false`. This task proved parent
  discovery, adversarial replacement/zero activation, and functional built-in inheritance;
  complete built-in tool-stream auditing remains unproved because the task started without
  Codex lifecycle hooks. The live registry contains 36 committed names: 35 routed tools plus
  planned-only `hylla_shadow_delete`. The ten-tool researcher stays sealed. A distinct
  full-authority `hylla_orchestrator` profile may become native only in a fresh Codex task
  after NCA-2/3/4, WFAUTH-2/3, registry-derived G12b, and WF5C prove durable call auditing,
  exact authority/inventory, forbidden-path absence, and deterministic canaries; literal
  all-36 exposure additionally waits for `hylla_shadow_delete` to become routed. WF5C's
  generated-profile acceptance canary remains pending.
- The current lagom GDD-editor route remains fail-closed and unusable. WFAUTH-1 is landed
  locally: `hylla serve` now binds exact session/shadow identity and rejects partial/hollow
  authority before config/storage startup. Workflow spawning still does not materialize request authority
  into upstream argv, pair-shaped WgS schemas fail the triple overlay compiler, and
  `packaging/lagom/gdd-editor.toml` omits live edit/commit/resume/abandon tools. Repair
  serially through WFAUTH-1/2/3 and a registry-derived G12b inventory lock.
- The developer's current agent-role ruling still forbids headless `codex exec` and
  user-owned Codex threads, but permits headless Claude Code Opus 5 only in the exact
  planning-QA/build/proof-QA roles recorded by `AGENTS.md` and DL-128. For these
  Codex-orchestrated MVP-development calls only, use `-p` without `--bare` so repository
  instructions/settings/hooks load; retain exact built-in tools, CLI deny rules,
  `dontAsk`, strict bare-root MCP config, exact `--add-dir`, and durable verbose
  `stream-json` audit. This does not change Hylla product agents' harness-RunDir +
  lagom-pinned isolation, and it does not restore headless transcript normalization as
  WF5C/G12 acceptance: native MCP call/result durability is feasible at
  `HyllaServer::call_tool`, independently of client: persist run + pending call before
  dispatch, finish the row after the exact router result, and leave crashes visibly
  running/pending. Server-side audit cannot prove absence of Codex built-in shell/file/git;
  the generated Codex profile/tool inventory and read-only canary remain separate mandatory
  evidence. NCA-1 is landed locally with no DDL: exact Running/Pending sentinels,
  crash-visible reopen, transactional gapless sequence allocation, single-winner
  finalization, malformed-state rejection, and legacy orphan-promotion compatibility.
  Continue serially with NCA-2 central interceptor,
  NCA-3 serve identity/stdio lifecycle, and NCA-4 loud stale-session reporting. The existing
  audit schema can represent pending intent; no new DDL is required.
- **Complete agent-call audit is now a hard acceptance invariant:** for built-in Codex,
  headless/CLI agents, and every Hylla-MCP-spawned agent/workflow including GDD, the
  orchestrator must reconcile the entire chronological call/result stream with exact
  availability/permission/file allowlists, requested work, claimed edits/tests/probes, real
  bytes/diffs, and forbidden tools. Missing/truncated/unparseable/unobservable streams fail
  closed. The completed Opus plan review yielded five byte-verified governance findings but,
  because it was not captured as `stream-json`, remains advisory under this newer rule.
  A first fully streamed Opus HIGH proof launch verified the hardened built-in inventory was
  exactly `Glob,Grep,Read` with no Bash/Edit/Write/Agent tool, then failed before model
  execution because the Codex sandbox could not read the macOS Keychain. Its JSONL records
  zero model/tool work and is excluded. The same Claude Code 2.1.216 binary outside the
  sandbox reports the existing `claude.ai` Max login healthy and `doctor` clean. The
  unsandboxed streamed rerun completed with six successful `Read` calls and no forbidden
  tools, but zero Graphify calls violated Graphify-first; its PASS is rejected and must be
  re-dispatched, not treated as proof. A second rerun made Graphify its first call and
  otherwise read only in-scope bytes, but attempted denied `mcp__graphify__get_community`
  and `mcp__graphify__graph_stats` calls outside the exact allowlist. Its PASS is also
  rejected: an unallowlisted attempt fails even when enforcement prevents execution. A
  third rerun first emitted nonexistent unprefixed `query_graph`, then retried the allowed
  `mcp__graphify__query_graph`, while its final PASS falsely claimed the first call was exact.
  That verdict is rejected for both an unallowlisted attempt and claim/stream mismatch; the
  alias confusion is an MCP/CLI ergonomics finding. The accepted rerun accounts for
  asynchronous MCP discovery: mandatory HYLLA §5-7/§12 bootstrap only, then exact prefixed
  Graphify as the first substantive architecture call. Its complete stream has 12 allowed
  calls, zero tool errors, zero permission denials, zero Hylla calls, zero unallowlisted
  attempts, and a byte-verified unit-A PASS whose chronological self-audit matches JSONL.
  The first unit-B proof byte-verified its content but performed target-file review with zero
  Graphify calls after asynchronous discovery lag; its own advisory caveat is honest and the
  verdict is rejected. The accepted unit-B rerun uses only the mandatory HYLLA bootstrap
  plus a non-substantive graph-file existence probe before exact prefixed Graphify becomes
  the first substantive architecture call. Its complete stream has ten allowed successful
  calls, zero tool errors, zero permission denials, zero Hylla calls, zero unallowlisted
  attempts, and a byte-verified unit-B PASS whose chronological self-audit matches JSONL.
  After that evidence was recorded, the developer authorized one narrow exception for this
  already-running task because it cannot be restarted: the final built-in Sol HIGH verdict
  may be accepted from the visible collaboration result without lifecycle-hook proof. This
  exception does not claim complete Sol call-stream observability, does not weaken the
  allowlist or byte-verification duties, and expires when this governance/MCP checkpoint
  stops. The next fresh task and every later task must enforce the hook-backed fail-closed
  rule before dispatch.
- Researcher MCP `tools/list` ergonomics baseline through the real sealed lagom route is
  ten tools, 11,836 serialized bytes, approximately 2,959 tokens at the explicitly rough
  four-bytes/token estimator. Largest definitions are `hylla_search` 2,166 bytes (~542),
  `hylla_god_nodes` 1,794 (~449), and `hylla_graph_nav` 1,469 (~368); repeated
  artifact/branch/version authority prose is the principal visible duplication. Future
  researcher/GDD/workflow/orchestrator profiles must log exact schema bytes/token estimate,
  per-tool outliers, hidden-pin clarity, unused-tool ratio, retries/errors, result bytes,
  and avoidable round trips without injecting raw streams into the orchestrator context.
- Claude Code 2.1.220's headless MCP schemas are deferred: putting MCP names in
  `--tools`/`--allowedTools` does not make them immediately callable. One batched
  `ToolSearch` must load the exact Graphify/researcher tools; after that, the accepted
  canary made exactly one discovery call, one Graphify query, and one
  `hylla_search @LATEST` call, with three matched results and no errors. There is no
  exposed `WaitForMcpServers` tool. Batching discovery avoids three extra round trips and
  keeps full schemas out of initial model context; omitting discovery produces a confusing
  zero-MCP surface. The first builder dispatch is rejected even though its six shell reads
  were harmless: exposing Bash let commands outside the exact dispatch contract execute
  despite command-pattern restrictions. Accepted edit dispatches therefore removed Bash
  from the tool surface entirely.
- The accepted E4C-1B0 headless streams are mechanically complete and retained under the
  ignored `.claude/headless-audits/` directory: final plan QA 39/39 calls/results with
  zero errors; builder 37/37, compile correction 9/9, formatter correction 6/6, and final
  correction 18/18 with zero errors; final proof 24/24 with one allowed wrong-path Grep
  error that was recovered. Raw streams, not inaccurate builder self-counts, controlled
  acceptance. The final proof loaded and used both requested MCP tools (zero unused);
  the broader first proof loaded four and used two (50% unused), showing why exact
  projections matter. The accepted raw headless streams total several megabytes, so they
  remain durable artifacts rather than parent-context payload. Built-in Sol's full session
  transcript and lifecycle hook rows reconcile 66/66 function calls/results across initial
  falsification plus the follow-up; every shell call was read-only and allowlisted, and
  both turns used exact Graphify/researcher discovery. No accepted delegate attempted Git,
  web, Agent, unallowlisted mutation, or an out-of-scope file edit.
- Graphify runtime and Codex skill are now both 0.9.11; an executed bounded query emits no
  mismatch warning. After `cc62e715`, graph integrity is 14,836 nodes / 40,141 valid edges,
  zero missing/dangling/exact-duplicate edges, and three retained self-loops. The 27
  zero-node JSON files are Graphify's intentional arbitrary-data noise-control policy, not
  an extraction failure.
- Full Graphify product parity is **not** yet proven. Stats, shortest path, bounded-result god
  nodes, community membership, FTS cursor pagination, and authority pinning are landed.
  Remaining GPAR slices are: concept summaries instead of slugs; a raw graph-nav work bound;
  wired token budgets; post-E4 production query embeddings plus deterministic hybrid merge;
  and later edge-bearing BFS/DFS shape. A tracked blind same-source/same-fresh-corpus
  `G12-GPAR-PROOF` runs inside the mandatory G12 stop after that workflow creates and
  ingests the fresh corpus; it is not a prerequisite to G12. The 2026-07-07 bake-off is
  historical evidence only.
- No current continuous real-model run proves ingest → summaries → concepts → atomic refine
  → exact cross-artifact links over the mixed code/paper/ebook corpus. G12 must prove the
  MCP/agent call trail and final graph; an extraction-done marker alone is insufficient.

**HISTORICAL BASELINE**: the GDD remediation and audited handoff through `08e7145` are CLEAN, PUSHED,
Graphify-refreshed, and exact GitHub Actions run 30140582072 is GREEN (lint 2m32s, test
10m09s). The preceding optimization-priority policy commit `4bfce56` had exact run
30138230310 **RED**, not green:
2,294/2,295 tests passed and
`hylla-mcp::tools::gdd::tests::tools_gdd_delete_racing_edit_never_diverges` failed with
`file_present=true node_open=false`.
Byte-level diagnosis found a real same-`HyllaServer`-instance race: while both legs held the
shared artifact GDD guard, edit could land disk bytes under bage's exclusive per-file commit
lock, release that lock, and then lose its graph CAS to delete's close. Delete's final hash
recheck then refused the unlink, leaving a present file behind a closed node.

The bounded correction is code commit `4a482b6`: `DeleteFile` takes the existing
per-`(artifact_id, branch)` GDD RwLock exclusively for its whole graph-close→unlink body;
edit/create/move retain shared guards, so edit↔edit conflict semantics and
different-artifact parallelism remain. The scope is deliberately one `HyllaServer` instance
and its clones. Canonical path aliases, independently constructed servers,
external/cross-process writers, and crash-atomic
graph+filesystem dual writes are **not** claimed fixed; they are routed as AF34/DL-112.
Two independent Sol HIGH byte reviews and an arbitration pass approved this bounded fix.
The affected package passes 411/411, including a deterministic delete-waits-behind-shared-
guard test and the retained scheduler race; an authoritative 200-run stress loop of the
race test also passed before the deterministic test was added.

The post-fix quiet-tree gate is GREEN: env-guard, fmt, workspace all-target/all-feature
clippy, clean-target standalone `--no-run`, all six foreground partitions
(411 + 398 + 384 + 375 + 368 + 360 = **2,296 passed**, 17 intentional skips), **95.47%
line coverage**, and full-CLI **36.77 MiB / 38 MiB goal**; the slim-sidecar measurement
remains an honest Q4-pending SKIP. A managed-sandbox attempt at partition 1 denied loopback
binds and was discarded; the unchanged authoritative rerun with local integration-test
permissions passed 411/411. The handoff-publication/audit correction through `08e7145`
reached `origin/main`; exact replacement run 30140582072 passed. The prior
`214e43e..7f93648` batch attribution was false: several listed units landed before `214e43e`;
use DL-89..114 plus `git log` for exact unit commits. The FE3b stack through `2463d39`
is CLEAN, PUSHED, Graphify-refreshed, and CI GREEN in run 30134865586 (lint + nextest);
its current evidence and the subsequent priority ruling are recorded below. Gate discipline
(keep): run the §0-GATE **6-partition**
`--all-features` gate FOREGROUND on a QUIET tree only — concurrent-builder gates false-timeout
(DL-80 class, seen 3× this session).

The earlier DL-113/DL-114 docs-only checkpoint is the six commits from `b566577` through
`e33a2bf`, pushed to `origin/main`. Exact GitHub Actions run 30145271790 is GREEN
(lint 3m37s, nextest 9m35s) at full SHA
`e33a2bfa59290c0eab1038dc4d8f414939c4d183`. It reconciles DL-113, establishes DL-114,
locks the exact legacy-deletion identity, and records 19 active rows including split
PR1a/b/c and WF5C.
Two independent Sol HIGH reviews converged PASS against code and live dogfood bytes.
Its authoritative quiet gate used rustup-first PATH (`cargo`/`rustc` 1.97.0): env-guard,
fmt, clean-target all-target/all-feature clippy, a second brand-new-target standalone
all-feature `--no-run`, and six foreground partitions
(411 + 398 + 384 + 375 + 368 + 360 = **2,296 passed**, 17 intentional skips). Coverage is
**94.74% regions / 95.47% lines**; full CLI is **36.77 MiB / 38 MiB goal** and slim sidecar
is the expected honest Q4-pending SKIP.

The later AF32/QJS1 bounded checkpoint is pushed/CI-green: AF32 core `09cab6d`, AF32-B
handler race evidence `b7e4876`, and QJS1 `73d5b1b`. Parent evidence is GREEN:
AF32 storage 7/7, storage-double self-test 7/7, real-libsql handler 11/11; QJS1 focused 1/1
and full `hylla-workflow` 211/211 with one intentional skip; affected all-target/all-feature
clippy and fmt pass. Graphify was refreshed after every commit and reports 13,826 nodes /
36,701 edges. The quiet workspace gate is GREEN under rustup-first PATH: env-guard, fmt,
workspace all-target/all-feature clippy, clean-target standalone `--no-run`, six foreground
partitions 414 + 399 + 385 + 378 + 370 + 362 = **2,308 passed** with 17 intentional skips,
**94.75% regions / 95.47% lines** coverage, and full CLI **36.77 MiB / 38 MiB goal**.
The slim sidecar remains the honest Q4-pending SKIP. The first env-guard invocation was a
sandbox-only denial opening the existing Cargo lock and is excluded; the unchanged
authoritative invocation with repository build access passed before all other gate legs.
Checkpoint `0c25dc1` is pushed to `origin/main`; exact GitHub Actions run 30148178750 is
GREEN at full SHA `0c25dc10a4c8a379a22ae8cecb59d32f8e3aa786` (lint 3m06s, nextest
9m36s).

Two local non-results are explicitly excluded. Codex's updated shell placed Homebrew Rust
1.97.1 before rustup; that run exposed the mismatch when coverage could not see rustup's
installed `llvm-tools-preview`, so the full compiler/test gate was repeated under the
documented rustup-first PATH. Separately, default-target clippy slept at 0% CPU in the known
saturated `target/debug/deps` cache; it was cancelled and passed from a new target. A
mistakenly overlapped first discovery compile was also cancelled and discarded before the
authoritative sequential clean-target run. No excluded result contributes to the green claim.

**LOCAL GATE FINDING HK8/DL-100 (NOT PAPERED OVER)**: standalone
`cargo nextest run --workspace --all-features --no-run` compiled successfully, then its
`target/debug/deps/hylla-* --list --format terse` discovery children did not exit. A live
one-second macOS sample observed the main thread at `_dyld_start` before Rust/Hylla startup.
`stat` pinned `target/debug/deps` at `nlink=65535`, `size_bytes=28390560`. A fresh-target A/B
then ran the exact command with
`CARGO_TARGET_DIR=/private/tmp/hylla-nextest-norun-dl100`: compile finished in 1m55s,
discovery completed, exit 0. Classification = old target-directory/cache state, not a code-test
failure; the standalone sub-gate is GREEN through the clean target. The old target was not
deleted. Reuse the verified clean target for subsequent gates; never delete/rotate the old cache
without approval and never waive terminal `--no-run`.

**LANDED + PUSHED + CI-GREEN (exact commits in DL-89..97 / git log)**: Em4a-e model-settings surface (config
DTO→MCP orch-only tools w/ AuthorityClass::Sm→tauri+devserver seam→client→panel) · E4a dim-as-
parameter (capability-activation, EMBEDDING_DIM killed) · E4b WG6 embedding windows + port
upsert w/ node-existence guard · E6 concept extract-ready feed + summary home + done marker
(serialized convergence; AF32 is the simultaneous-MISS residual) ·
E7a refine core (RefineOp compile→pure plan + ConceptAlias + alias-aware resolve) · TOPK-ORD
(pre-existing top_k ORDER-BY-distance + real-score bug FIXED) · FE2a-c slim graph_view wire
projection · FE2D allowCors repair · FE2e/f async build + FA2-defer/LOD (the prior session
reported material mount improvement but preserved no raw perf capture) · Q3 size regression
tripwire with current 38MiB goal
(DL-90) · AF1 SARIF fuzz · HsWire skill seed seam · MOD1 NodeCore
Default. Authority hardening: Wm/WgS/Sm funnels + enforce_write_band_ceiling + shadow-branch gate
and inventory locks. Decisions DL-83..102. Residuals AF29-33. Before the DL-97 outage, Sol HIGH
ran every risky batch with byte-verified convergence rounds; E4C-0's documented Opus+probe
exception is recorded below.

**TWO DEV FORKS RULED (DL-95/96)**:
- **Renderer = cosmos GPU**: the prior session reported sigma.js missing §9's 2s camera bar at
  65k, but preserved no raw capture; FE3b therefore re-measured against the live devserver's
  exact 65,275-declaration view. SWAP to
  `@cosmos.gl/graph@3.3.0` (MIT; not the deprecated `@cosmograph/cosmos`;
  `@cosmograph/react` wrapper CC-BY-NC RULED OUT → imperative). Deck FE3a→FE3d (DL-96).
  The dependency, FE3a projection, and DL-108 FE3b measurement are pushed and CI-green; all
  six exact samples passed the then-required `<2s` bar. DL-110/DL-111 now classify exact
  speed/size thresholds as measured goals and regression telemetry, not MVP acceptance,
  merge, or capability vetoes.
- **NodeCore field-growth = Default** (MOD1 landed). E4C-0's exhaustive-literal sweep also
  landed; a4ac5ad added 114 field lines. The earlier 138 figure was a planning-time occurrence
  estimate, not the final diff count.

**LANDED + PUSHED 2026-07-23**: E4C-0 (embedding_rejected field +
storage plumbing + graft-carryforward defense + 114-added-literal sweep — 7d15cc9 logic + a4ac5ad
sweep; opus-falsifier PROBE caught the graft gap: stale structural apply_cas reverted a
concurrently-set true, fixed to graft the flag forward unconditionally like enrichment,
294/294) · FE3a cosmos
projection layer (54f9789 — toCosmos.ts, verified against installed 3.3.0 .d.ts, size-0 fold =
0 dropped, 7/7 vitest) · @cosmos.gl/graph@3.3.0 dep added (91f4cc8, DEPENDENCIES.md).

**CURRENT AGENT POLICY (DL-128 — READ BEFORE DISPATCH; SUPERSEDES DL-98/99 FOR CODEX
ORCHESTRATION)**: `AGENTS.md` is the exact authority. The parent orchestrator or built-in Sol
HIGH plans; headless Claude Code `-p` Opus 5 HIGH independently QAs every complete plan before
builder dispatch; headless Opus 5 LOW builds from exact file allowlists with no Git mutation
and plain-text output; built-in Sol HIGH falsifies every build; headless Opus 5 HIGH performs
independent proof QA. The orchestrator alone mutates Git and byte-verifies every finding.
Terra remains limited to simple bounded low-risk chores. Never use headless `codex exec`,
Fable, Sonnet, Haiku, Luna, OpenRouter, persona-schema workflows, or external
structured-output builders. Headless Claude receives explicit minimal tools/config and does
not inherit the parent Codex MCP. Historical recipes below are non-executable.

**APPROVED POLICY RECONCILIATION (DL-113 — READ BEFORE DISPATCH):**

- Dependency downgrade is an explicit evidence-backed exception, never a silent response to
  incompatibility: exact pin, reproduced failure/security evidence, alternatives, advisory/
  yank status, and revisit trigger go in `docs/DEPENDENCIES.md`.
- Semantic acceptance uses the real adapter/backend/model. Faithful shared-contract doubles,
  deterministic fault injection, protocol fixtures, and observation recorders are supporting
  evidence only. Required product primitives are production-available, never test-only.
  Explicit developer/CI harnesses may exercise them; product ingest/merge/edit still never
  runs consumer tests.
- The former one-node-per-slug behavior was bounded pre-CS1. **CS1 is now pushed/CI-green
  through E2 under DL-116/DL-117 at checkpoint `8a9c4d9`, run 30156346487:** it
  establishes stable sense identity, exact aliases and
  `expresses`, deterministic ambiguity, exact-ID pure refine, and the MCP selection/output
  contract before E7b/E7c. Exact-ID analogy/link conversion remains E8 and still gates that
  cross-artifact polysemous claim. The landed contract is:
  exact corpus `NodeId` is authoritative; `NodeCore.name` remains the immutable slug; existing
  `__corpus__@concepts/<slug>` IDs are grandfathered; explicit additional homonyms use opaque
  IDs derived from caller-stable UUIDv4 mint keys; zero/one/many slug lookup returns typed,
  deterministically ordered candidates and never guesses; landed aliases, `expresses`, and
  pure refine operations target exact IDs;
  no DDL, duplicate identity field, concept table, or eager row rewrite is added.
- QJS1 must fail-loud reject UB5's proven quickjs-ng `memory_bytes` host-crash band before
  G12 until an audited upstream fix closes it. BYO-LSP remains unchanged.
- DL-114 makes fresh-from-zero dogfood mandatory. PR1 is split now, not at dispatch:
  PR1a owns M0 effective-prompt authority/provenance and non-concept production wiring; PR1b
  owns persisted paper/book/ebook kind plus real PDF/EPUB routing; PR1c waits for PR1a
  (its CS1 prerequisite is now satisfied) and owns sense-safe concept prompts. Immediately
  before G12, identity-verify deletion of the
  separately named legacy dogfood file against a reviewed manifest, protect FE3b, and
  allocate a dedicated `HYLLA_DATA_DIR` whose corpus/settings/blobs/audit/GDD-WAL state is
  empty. Force MCP ingest to the fresh resolved blob root. Never clone/migrate any old state.
- **SUPERSEDED BY DL-124 NCA/WF5C OWNERSHIP:** the pre-DL124 plan assigned Codex JSONL
  normalization to WF5C. Native Codex acceptance no longer uses that headless transcript.
  NCA exclusively owns transport-neutral server-side MCP run/call persistence and stale
  reporting. WF5C owns the generated native profile/tool inventory, forbidden built-in
  absence proof, deterministic canary, and evidence composition before G12; it does not
  depend on the model attempting nonexistent tools.

**HISTORICAL CS1 CHECKPOINT (2026-07-25; PUSHED + EXACT-SHA CI GREEN)**:
Policy publication commit `4bfce56` reached `origin/main`, but its exact run 30138230310
failed only the GDD delete/edit race named in **HISTORICAL BASELINE** above. Do not call that run flaky:
the failing `file_present=true node_open=false` state was reachable under the old lock
topology. Commit `4a482b6` closes the bounded same-instance-and-clones race and is locally
gate-green. Audited handoff correction `08e7145` and exact replacement run 30140582072 are
pushed/green. The DL-113/DL-114 documentation checkpoint through `e33a2bf` is pushed,
Graphify-refreshed, quiet-gate green, and exact-SHA CI-green in run 30145271790 as recorded
above. AF32 and QJS1 are pushed/CI-green under DL-115. CS1 A0/A1/B/C/D/E2 was
committed as `4450953`, `ae489cf`, `5ad22d3`, `e261710`, `b388c45`, `f443161`, and
`e848422`. It implements exact graph-native sense identity, cursor-drained zero/one/many
resolution, batch-preflighted exact submit retaining AF32 CAS, exact aliases/`expresses`,
exact-ID pure refine, and strict MCP Auto/Exact/New selection with canonical `sense_id`
outcomes. Focused evidence is green: concept unit 84/84, real-libsql handler 30/30, MCP
concepts 29/29, registry 19/19, strict affected clippy, and independent Sol HIGH proof +
falsification including executed precedence and whole-batch probes. The E2 review found and
closed one real gate-order defect: band derivation/ceiling now precedes selection/source
conversion, with collision tests proving zero writes. Graphify was refreshed after every
commit; exact live counts are intentionally not frozen here because the required documentation
refresh itself changes the indexed graph. The quiet §0-GATE is GREEN under rustup-first PATH:
env-guard, fmt, workspace all-target/all-feature clippy, clean-target standalone all-feature
`--no-run`, six serial foreground partitions
420 + 405 + 391 + 385 + 377 + 371 = **2,349 passed** with 17 intentional skips,
**94.81% line coverage**, and full CLI **36.88 MiB / 38 MiB goal**. The slim sidecar remains
the expected honest Q4-pending SKIP. One restricted-sandbox partition-4 attempt failed only
because two loopback fixture servers received `PermissionDenied` at bind; the unchanged
authoritative rerun with local integration-test permissions passed 385/385 and is the result
counted above. Checkpoint `8a9c4d9` is pushed to `origin/main`; exact GitHub Actions run
30156346487 is GREEN at full SHA `8a9c4d97265bbf0e852fe8fbfa986feac130b97e`
(lint 3m23s, nextest 11m24s).

**FIRST POST-CS1 CHECKPOINT (PUSHED; EXACT-SHA CI GREEN)**:

- `de8b732` lands E7b-1's exact `ConceptMutation` CAS substrate in four files. It
  transactionally gates exact live canonical targets/lineage, deterministic alias
  inventories, global live `expresses` membership, paired alias transitions, same-batch
  retirement targets, and typed zero-write drift. Independent proof/falsification found and
  closed unpaired alias retarget, same-start history rewrite, and same-mutation alias-cycle
  holes. Real-libsql full unit is 292/292; contract/self-test/lifecycle suites pass.
  At this checkpoint E7b was not complete: `handlers/submit.rs` still used plain `apply` for
  production `expresses`; the later second checkpoint below closes that submit path, but not
  storage-backed refine.
- `03f53db` lands FE3c-A selection-neighborhood styling: selected + immediate neighbors stay
  legible, unrelated points/links dim, incident links emphasize, hidden wins over selection,
  hidden focus clears, and style/fold refresh never uploads seed positions. The DEV seam uses
  Cosmos 3.3.0's public sampled visible-point map, then trusts only the real mouse hover
  winner and rechecks its semantic predicate. Full app Vitest is 53 files / 435 passed /
  3 skipped; typecheck, scoped Biome, and 7,126-module production build pass. Exact
  65,275-node selection and same-node fold/expand functionality pass with diagnostic
  `--timeout=90000` (50.7s and ~1.1m). The unchanged 30s cold interaction run misses before
  assertions and remains explicit load/test telemetry under DL-111, not a hidden pass.
  At this checkpoint FE3c-B accessible fold UX and FE3c-C search-origin highlight lock
  remained serial before FE3d; the second checkpoint below closes FE3c-B only.
- `91f6001` closes a real Em4 race discovered by falsification and completes Em4f.
  New model-setting rows use atomic insert-if-absent; edit remains explicit upsert. Tauri and
  HTTP preserve create-only intent and typed 409/no-write conflict; the UI's stale-list check
  is UX-only. Em4f always Cargo-builds current source, owns a per-worker real devserver,
  ephemeral port and on-disk settings DB, proves same-DB restart, native CORS, validation,
  stale-list conflict, keyboard/responsive behavior, actual backend loss, exact child stop,
  port absence, and cleanup. The full mobile/tablet/desktop matrix is **18/18** live.

Graphify was explicitly refreshed after all three code commits. At that first post-CS1
checkpoint, no E4C-1/E7b-2/E7c/FE3c-B/FE3c-C/FE3d/EM2B/Q4/PR1a/PR1b/PR1c/WF5C/E8
unit had started.

The exact combined quiet gate at `9a955ab` is GREEN under rustup-first PATH: env-guard;
fmt; workspace all-target/all-feature Clippy; brand-new-target standalone all-feature
`--no-run`; all six foreground partitions
(422 + 407 + 393 + 386 + 378 + 372 = **2,358 passed**, 17 intentional skips);
**91.10% line coverage**; and full CLI **36.93 MiB / 38 MiB goal**. The slim sidecar remains
the honest Q4-pending SKIP. Full app Vitest is 53 files / 435 passed / 3 skipped; typecheck
passes; Biome lint exits 0 with 112 configured warnings; the production build transforms
7,126 modules; and the real-backend Em4f matrix passes 18/18. The default-target Clippy
attempt is excluded: four unchanged Rust children sat at 0% CPU for more than six minutes
in the already documented saturated cache. The unchanged clean-target rerun completed in
39.40s. A sandbox-only Vite temp-cache write denial is also excluded; the unchanged
authorized unit rerun passed. No excluded result contributes to the green claim.

The documentation reconciliation was committed through `9618523`, and the complete
checkpoint was pushed to `origin/main` at full SHA
`961852306bf33e5247f9024d51f894eac7a30a8e`. Exact GitHub Actions run 30161306333 is
GREEN: lint (env-guard · fmt · clippy) completed in 3m47s and nextest completed in 10m01s.
The fresh runner spent 7m53s compiling the test binaries and 30s executing them; this was
normal compilation, not a billing/quota failure or stalled discovery.

The developer approved DL-107's isolated evidence-path recommendation. Commit `b8d73ce`
routes canonical output to ignored `.hylla/fe3b-evidence` while preserving every runner,
fixture, renderer, movement, and strict `<2000ms` guard. At clean `b8d73ce`, a fresh copy of
`fe3b-e4c0-schema30-v1` produced three headed hardware-rendered pairs / six camera samples.
The guard remains useful regression telemetry; DL-111 governs any future miss and forbids
treating that number alone as an automatic stop or MVP veto:

- repeat 0: wheel 31.0ms; drag 28.2ms;
- repeat 1: wheel 33.6ms; drag 37.4ms;
- repeat 2: wheel 33.8ms; drag 28.4ms.

Every measurement is `phase=complete`, user-driven, camera-moving, and strictly `<2000ms`.
The raw graph head is 179,128 nodes / 72,896 edges; declaration, summary, rendered, HUD,
and Cosmos runtime counts are exactly 65,275. Rendering is hardware ANGLE Metal on Apple
M2 Max; Cosmos is exact 3.3.0 / `a8c437…cbaf`. The isolated DB stayed 283,066,368 bytes at
SHA `c452637f571235357050cb167d71722f5a82fd0e9a0de1ffcbff55c1bb2be4c0`,
with stable open device/inode and no WAL/journal/SHM sidecars.

Durable evidence is complete: 28 files = `.last-run.json`, six primary measurement JSONs,
six attached JSON copies, six primary screenshots, six attached screenshot copies, and
three traces. Independent Sol HIGH proof and falsification audited the JSON invariants,
trace endings, screenshot classes, and an independent
`.hylla/fe3b-evidence-b8d73ce` snapshot; both trees contain 28 files and `diff -qr` is
clean. The canonical source fixture remains exact at `c452637…be4c0`.

Affected locks ran headed against a separate canonical copy seeded through the real
`--seed-fixture` ingest path; the canonical measurement evidence and DB were not reused or
mutated. The audit corrected mobile artifact-picker interception, mobile single/double-click
discrimination, and a stale fixed-page pagination assertion at `9c53a28`. The final headed
one-worker affected run passed 37 and intentionally skipped 23, with zero failures; it
excludes only the completed canonical camera test. Typecheck, focused Vitest, and the
7,126-module production build pass. FE3b is GREEN, pushed, and CI-green under DL-108/109;
FE3c was unblocked at that checkpoint; DL-118 now lands FE3c-A pushed/CI-green.

Two unrelated app-gate defects found during the audit were repaired separately: `1d6cdb4`
lazy-loads the Prompts editor so CodeMirror is not eager in the settings entry; `0da9bbf`
preserves Vitest's default exclusions while excluding Playwright E2E specs. Full app unit
results are 53 files / 424 passed / 3 skipped; eager-budget is 2/2; live Prompt settings is
15/15 across mobile/tablet/desktop. At that earlier checkpoint this did not complete Em4f;
DL-118 now completes Em4f pushed/CI-green with its own 18/18 live matrix. Whole-tree
`pnpm run format:check` still reports pre-existing Biome drift in unrelated app files; do
not claim that check green until reconciled. When run locally, the nested app workflow's
blocking commands pass through lint (114 configured warnings, exit 0), typecheck, 53-file
Vitest, and build. GitHub Actions does not load `app/.github/workflows/ci.yml`; the root
push/PR `ci` workflow invokes none of those app commands, while the root release workflow
builds the app on tag/manual dispatch. No root workflow runs `pnpm size`, so root push-CI
green must not imply an FE/app gate. The total-client size result is 1.68MB gzipped,
123.11kB above its pre-Cosmos 1.56MB goal. This is telemetry, not an FE3b, MVP, or merge
blocker. FE3d removes Sigma because Cosmos supersedes it, then measures the actual delta and
explicitly rebaselines the goal under DL-111.
The advisory compiler-health command crashes before source analysis only under local
Node 26.5.0 (`yargs` CJS/ESM); nested CI pins Node 24 and marks it continue-on-error.
Advisory knip also reports the pre-existing vendored-app inventory, including the
FE3d-pending Sigma packages.

The quiet-tree Rust checkpoint gate is now green. Env-guard and fmt passed. The saturated
default `target/debug/deps` reproduced HK8 before clippy could finish; its sleeping
`clippy-driver` children were stopped without deleting the cache. The exact all-target,
all-feature clippy command passed against the already-audited clean target, and standalone
nextest `--no-run` completed in 2.55s there. All six foreground partitions passed
411 + 398 + 383 + 375 + 368 + 360 = **2,295**, with the suite's 17 intentional skips.
Coverage passed at **94.73%** lines. Full CLI size measured **36.77 MiB / 38 MiB**
(1.23 MiB headroom against the current goal); the ≤22 MiB slim-sidecar measurement remains
an honest Q4-pending SKIP.
The first coverage invocation did not instrument code because Homebrew Rust 1.97.1 shadows
the rustup proxy and therefore could not discover rustup's installed `llvm-tools-preview`.
Putting `/Users/evanschultz/.cargo/bin` first selected the repository toolchain's matched
rustc/LLVM pair and the exact coverage gate passed.
The FE3b stack through `2463d39` is pushed and fresh-runner CI-green in run 30134865586.
The parent DL-110 reconciliation is pushed at `d66cdf2` and CI-green in run 30135757136.
DL-111 was published through `4bfce56`, whose run 30138230310 exposed the real GDD race;
DL-112 and the correction are recorded above. Verify this handoff's own publication from
`git status`, `HEAD`, `origin/main`, Graphify, and the pinned replacement run because a
commit cannot prospectively name itself.

**HISTORICAL DL-103..107 STOP CHAIN (resolved by DL-108; retained for provenance; its
speed/size stop policy is superseded by DL-110/DL-111)**:
FE3b production and test
bytes are committed locally at `a66cd3e` and static/adversarial checks pass. The original
exact-fixture stop was resolved by DL-104. DL-106's runner self-fail was then resolved by the
developer-approved single config-backed repeat authority at `021c960`. The work
was split by file reality into FE3b-A (three production files), FE3b-B1
(three navigation/scale specs plus the locked package command), and FE3b-B2 (durable
graph/search specs; its correction round also added only the narrow data-only point-position
seam). The exact measurement command forces a fresh Vite process, one headed desktop worker,
zero retries, and three repeated pairs; each pair measures wheel and drag on distinct cold
pages. It rejects dirty source, wrong raw/declaration/HUD/Cosmos counts, a non-identical DB,
a listener that does not hold the hashed DB device/inode open, DB bytes changing or non-empty
WAL/journal sidecars across either action, mismatched page/request backend, a non-exact
installed Cosmos runtime, software rendering, missing evidence, a non-moving camera, or any
painted-frame duration `>=2000ms`. The isolated DB copy began at the ruled
283,066,368-byte SHA-256
`c2a517a3d05f621bc74a35cbf5fd714a6ade77c560bd22b32335913ee99fc839`; starting the real
devserver migrated `nodes` by adding E4C-0's
`embedding_rejected INTEGER NOT NULL DEFAULT 0`, advanced `schema_version` 29→30, and changed
the main-file SHA to `c452637f571235357050cb167d71722f5a82fd0e9a0de1ffcbff55c1bb2be4c0`
at the same byte size. No browser or camera sample ran in that stopped attempt. The developer
has now ruled the versioned post-E4C-0 fixture `fe3b-e4c0-schema30-v1` authoritative (DL-104).
Its ignored local binary is `.hylla/dogfood-fe3b-e4c0.db`; its tracked manifest is
`docs/fixtures/FE3B_E4C0_FIXTURE.json`. Two independent migrations produced the same
283,066,368-byte SHA-256
`c452637f571235357050cb167d71722f5a82fd0e9a0de1ffcbff55c1bb2be4c0`;
a second normal startup was byte-idempotent, and live API audit returned raw head 179,128
plus declaration view 65,275/65,275. Do not call FE3b green until a newly authorized
canonical run's six live samples and affected live Playwright locks pass. A subsequent fresh
Vite 8.0.16 preflight
byte-reproduced another real blocker before measurement: package-field resolution selected
`gl-bench@1.0.42`'s UMD `browser` file, which has no default ESM export required by Cosmos.
DL-105's one-file exact alias selects the same package's shipped `gl-bench.module.js`.
Independent Sol HIGH review passed forced fresh optimization through the real graph module
chain, TypeScript, and a 7,126-module production build; the verified Cosmos 3.3.0 dist hash
and all measurement bytes are unchanged. Those bytes plus the manifest-bound harness/docs
are locally committed at `a84165c` and `083b497`; Graphify was refreshed after each.

The first authorized reattempt ran the exact package command at clean `083b497`.
Playwright scheduled three instances with repeat indices 0/1/2, but all three stopped at
`runner-precondition`: the harness required worker-visible `testInfo.project.repeatEach === 3`,
while Playwright 1.61.1 applies the CLI `--repeat-each=3` override only later to scheduler
state and leaves that public project field at its configured default `1`. Every evidence
record has the correct committed manifest, fixture hash, listener PID/open inode, one worker,
zero retries, headed browser, and null input/baseline/final/probe fields. Trace audit confirms
no navigation, exact-view load, wheel, drag, probe arm, or camera timing occurred. This is a
harness self-fail, not a renderer performance result; FE3b remains unmeasured. The isolated
DB still hashes
`c452637f571235357050cb167d71722f5a82fd0e9a0de1ffcbff55c1bb2be4c0`,
has no WAL/journal/SHM sidecars, and both backend/Vite listeners are stopped.

The developer approved that recommendation. `021c960` makes canonical `repeatEach: 3`
config-backed, removes the redundant CLI flag, and retains the worker-visible guard.
Independent Sol HIGH proof/falsification passed. A new fresh-copy run at clean `021c960`
then exited 0 with three paired tests / six camera samples:
repeat 0 wheel 49.600ms + drag 37.800ms; repeat 1 wheel 33.700ms + drag 28.500ms;
repeat 2 wheel 32.800ms + drag 29.500ms. Every captured JSON was `phase=complete`,
user-driven, camera-moving, and strict `<2000ms`; raw head was 179,128 and
declaration/summary/rendered/HUD/runtime counts were all 65,275; hardware was ANGLE Metal on
Apple M2 Max; Cosmos was exact 3.3.0 / `a8c437…cbaf`; clean HEAD/manifest, backend origin,
PID 35711/open device+inode, DB `c452637…be4c0`, sidecars, and pre/post bytes all passed;
retries/errors/attachment errors were zero.

The performance evidence therefore passed, but durable artifact verification did not. Before
the two Sol HIGH auditors completed all trace/screenshot inspection, the orchestrator
launched the affected non-camera Playwright suite. Playwright cleared its default
`app/test-results` output at startup, deleting all six primary JSONs plus six attached JSON
copies, all six primary screenshots plus six attached screenshot copies, and three trace
archives. The auditors had captured all six JSON contents and timings, and had confirmed that
the trace/screenshot set existed, but could not finish the complete file/trace hash audit.
The affected suite was stopped immediately; its first test timed out and the remainder was
interrupted/skipped, so it is not an affected-lock result.
Both backend and orphaned Vite listeners are stopped. The isolated DB remains byte-canonical
with no WAL/journal/SHM sidecars. Do not call FE3b green from the captured aggregate alone.

**HISTORICAL BLOCKED ACTION (resolved by DL-108; numeric speed veto superseded by DL-111)**: developer had to rule DL-107's evidence-retention remediation and
authorize any new canonical run. Recommended remediation: in canonical mode, configure
Playwright `outputDir` to an ignored path outside `app/test-results` (for example
`../.hylla/fe3b-evidence`), retain every existing measurement gate, and complete independent
JSON/trace/screenshot audit before launching affected locks. Alternative: accept the captured
six-JSON aggregate without retained trace/screenshot audit; not recommended. Do not edit,
retry, or dispatch FE3c before the ruling. The then-used `<2000ms` guard is retained as
regression telemetry, with future misses governed by DL-111.

**SECOND POST-CS1 CHECKPOINT (PUSHED; EXACT-SHA CI GREEN)**:

- `d9a007c` + `dd15911` land E4C-1A's typed provider authority and one-pass full
  algorithm-model/provider resolution. URLs are parsed/typed; provider, wire-model, auth, and
  environment-variable names are validated; `HYLLA_*` key names are rejected; secret values
  are not read, serialized, or echoed. The complete provenance-bearing `ModelEntry` survives
  the join. This is **not E4C-1 completion**: production content eligibility, embed guard,
  vector upsert, over-cap `embedding_rejected` persistence, and the 0-embeddings dogfood fix
  remain.
- `d6d178e` lands E7b-2A. Production non-empty `expresses` writes now re-read exact live
  lineage plus the cursor-drained corpus alias inventory immediately before
  `ConceptMutation` CAS. A real two-handle libsql race proves exactly one submit/prune winner,
  typed `CasDrift` for the loser, and only live+member or retired+zero-member durable states.
  Empty membership edge batches skip the membership CAS; initialization may still write a
  missing/blank canonical sense. This is **not E7b completion**: pure `RefineIntent` drops
  stored artifact scope/window material, while `ChangeSet` is single-scope. Partial per-scope
  lowering could move memberships and then fail corpus retirement.
- `bc9dcdd` reconciles the `Storage` trait contract so it no longer falsely describes
  production concept submission as a plain-`apply` caller; it makes no refine-completion
  claim.
- `65e3ef6` + `f09b5c4` land FE3c-B. `GraphPage` owns one fold state, with mutually exclusive
  native keyboard controls in the mobile inspector and `md`+ canvas. Mobile, exact-768
  tablet, and desktop real-backend locks passed; selection, folded-root visibility, Cosmos
  renderer identity/index/GPU position, and HUD counts remain stable through collapse/expand.
  The DEV renderer identity is HMR-durable and absent from production output. Falsification
  found and fixed a pre-existing malformed-cycle defect that could hide a root through its
  own A→B→A traversal; single- and multi-root cycle tests now lock the intended behavior.
- `4a7820e` corrects one MCP test-module fixture family exposed by E4C-1A's canonical
  algorithm-id gate: algorithm keys/ids are `embed_model`, while hyphenated wire-model and
  threshold-model names remain unchanged. The original partition failure now passes 1/1;
  focused concepts pass 29/29 and full `hylla-mcp` library passes 420/420. No production
  behavior was weakened.
- `3d67756` closes a real Em4f storage-contention defect exposed only under the full
  partition load. Two independent settings handles could race before SQLite reached the
  unchanged atomic `INSERT ... ON CONFLICT DO NOTHING`, and the loser could receive
  `SQLITE_BUSY` instead of the typed no-write collision result. The one-file correction
  retries only non-negative SQLite BUSY/LOCKED primary-code families, for at most eight
  executions and seven bounded cooperative waits; unrelated errors and a persistently held
  lock still fail loud. A causally forced real-lock test proves that the committed holder's
  value wins and the retry returns `false`; the retained collision test separately compares
  the complete pre-existing row, including its timestamp. Focused probes, all 85
  `hylla-settings` tests, and bounded concurrent stress pass. The previously
  pushed/CI-green Em4f UI/backend surface remains complete; this correction is included in
  the pushed/CI-green checkpoint named above.

Every RISKY slice was split at plan time to four production files or fewer and received
independent proof/falsification plus executable probes. Graphify was refreshed after every
commit. No E4C-1 production embed stage, E7b storage-backed refine, E7c, FE3c-C, FE3d, EM2B,
Q4, PR1a/b/c, WF5C, E8, or G12 implementation is claimed.

The quiet-gate attempts so far are explicit non-green diagnostics, not acceptance evidence.
Default-target Clippy and then default-target partition 1 reproduced HK8 with sleeping 0%-CPU
compiler children and were stopped without deleting the saturated cache; unchanged fresh-
target Clippy and standalone all-feature `--no-run` passed. Fresh-target partition 1 then
found the invalid `embed-model` algorithm fixture above (423/424); `4a7820e` closes it.
After that correction, the restarted partition 1 passed 424/424. Partition 2 then
reproduced `simultaneous_creates_have_one_exact_durable_winner` failing with a real
`SqliteFailure(5, "database is locked")` twice under full load (407/408), while its isolated
run passed. `3d67756` closes that scheduler-dependent defect, which required the complete
gate to restart from env-guard and run all six partitions before push.

That authoritative restart is GREEN at audited documentation SHA `6fd9200`: rustup-first
env-guard and fmt; clean-target workspace all-target/all-feature Clippy; clean-target
standalone all-feature `--no-run` with terminal discovery; six serial foreground partitions
425 + 408 + 396 + 389 + 381 + 375 = **2,374 passed** with 17 intentional skips; **90.12%
region / 91.19% line coverage**; and full CLI **36.94 MiB / 38 MiB goal** with the
slim-sidecar measurement still an honest Q4-pending SKIP. App typecheck passes; full Vitest
is 53 files / 438 passed / 3 skipped; configured Biome lint exits 0 with 109 warnings; and
the production build transforms 7,126 modules. Current src-scoped app `format:check` remains the
documented pre-existing non-green drift and is not claimed. The final gate-evidence
documentation commit received the same quiet gate before push.

Checkpoint `8641299dd1c4f593a7e06ea065b19ddb2b094a0f` is pushed to `origin/main`.
Exact GitHub Actions run 30171933212 is GREEN: lint completed in 3m34s and nextest in
10m00s. The later handoff-publication commit could not prospectively name itself; DL-120 now
records its external verification at `d84660b8d8d9f62a0a64f7a5812d0209a4a2f432` and exact
GREEN run 30172616201.

**ARCHITECTURE RULINGS APPROVED 2026-07-25 (DL-120; BUILD STILL PENDING)**:

- **EM2B/E4 split provenance.** Add an optional typed persisted `SplitState` so split
  origin/index, exhaustion, and token facts travel with time-travel node reads. Deliver the
  NodeCore/schema/apply/read/literal migration as separate ≤4-file slices; no relational
  side-record substitute. This architecture is approved but **not implemented**.
- **E7b refine atomicity.** One current `ChangeSet` cannot mix artifact memberships and
  corpus alias/retirement writes. Add a typed multi-scope concept transaction intent/shape
  that validates and commits the whole refine plan atomically. Partial per-scope lowering is
  forbidden. This architecture is approved but **not implemented**.

**NEXT PRODUCT DISPATCH AFTER THIS CHECKPOINT IS PUBLISHED (DL-122)**: E4C-1B (ingest
embed stage — the 0-embeddings fix, consumes E4C-0's field for reject persistence; see the
plan-time blockers immediately below) ·
E7b-2B→E7c (after the multi-scope ruling: atomic storage-backed refine handler, then MCP,
authority funnels, and wm-lock update) ·
FE3c-C→FE3d (search-origin highlight lock, then serial Sigma
retirement on GraphCanvas; FE3b's exact-65,275 live measurement passed under DL-108;
DL-110/DL-111 preserve the evidence but supersede prospective immutable speed/size gates) ·
EM2B (split op) · Q4
(cli feature matrix) · PR1a
(M0 effective-prompt authority/provenance + non-concept wiring) → (PR1b
(persisted paper/book/ebook kind + real PDF/EPUB routing) ∥ PR1c
(sense-safe concept prompt/wiring over landed CS1)); every RISKY slice is ≤4 files before
dispatch ·
NCA-1→NCA-4 (native server-side MCP run/call durability) ·
WF5C (generated native profile/tool-inventory pin + forbidden built-in absence proof +
deterministic canary/evidence composition; RISKY, ≤4 files; before G12) ·
E8 (cross-artifact; after pending E7c; E6/CS1/R7/provider authority landed; serialize
behind E4C-1/Q4 on `hylla-cli/src/cmd/ingest.rs`).
FEQ1 and the bounded Explorer/Theme consumer closeout have left the product-dispatch list:
they are committed, locally gated, pushed, and exact-SHA CI-green in the published
frontend-authority checkpoint through `b8d4d41c`/run 30230251487.
AF32 and QJS1 are complete under DL-115 and have left the pending execution lanes;
their checkpoint publication is exact-SHA CI-green at `0c25dc1`/run 30148178750.
AF32's submit-vs-zero-member-prune finding is now closed by E7b-2A's retained real
two-handle race lock; storage-backed refine remains separate.

**PLAN-TIME RULINGS (approved 2026-07-24; DL-101)**:
- **E4C-1 provider + eligibility.** `hylla-config` owns typed
  `[providers.<provider>] {base_url, auth_mode, key_env_var}` resolution for
  `models.<algo_id>.model = "<provider>/<wire-model>"`; secret values resolve only at the
  adapter boundary and never persist/serialize/debug. Every eligible content-bearing node
  exits vector-or-over-cap-reject; contentless structural/stub nodes are explicitly
  ineligible/countable and receive neither fabricated vectors nor false reject flags.
- **E4C-1 is not independent of all EM2B work.** `split_prose` is the pure boundary primitive
  for minting ordered sibling graph nodes, not temporary HTTP request chunking; the vector
  port has no fragment-vector reduction contract. The `split` policy therefore waits for the
  ChangeSet-producing EM2B structural core. EM2B planning must name that ≤4-file core before
  either split-policy builder starts.
- **AF32 CAS surface.** Extend the existing `apply_cas` intent set with generic
  `InitializeContent` covering physical MISS and legacy trim-blank content. Do not add a
  fourth write primitive or concept-local SQL bypass; simultaneous-MISS + simultaneous-blank
  probes use independent libsql handles.
- **FE3b split amendment.** FE3b-A replaces Sigma in `GraphCanvas` and removes Sigma context
  from `GraphPage`/`SearchPane` (three production files). The first three-file test inventory
  missed two active collected suites; byte review therefore split the test migration into
  FE3b-B1 (`graph-canvas`, `graph-nav-breakpoints`, `graph-scale`) and FE3b-B2 (`graph`,
  `search`) rather than exceeding the RISKY file cap. A hidden
  Sigma or `__hyllaSigma` compatibility adapter is forbidden because it invalidates the
  Cosmos proof. FE3d retains dependency removal + measured size re-baselining; it no longer
  owns a seam migration that FE3b requires to be green.

**EXECUTION STRUCTURE**: after publication of the current local candidate and explicit
closeout of its two remaining frontend consumer slices, the original mostly parallel lanes
remain =
`E4C-1B` ∥ `E7b-2B→E7c` ∥ `FE3c-C→FE3d` ∥ `EM2B` ∥ `Q4` ∥
`PR1a→(PR1b ∥ PR1c)` ∥ `WF5C` ∥ `E8`;
E4C-1B may land through reject-capable wiring, while its split-policy integration waits for
the approved EM2B structural core.
Within-lane arrows are strict serial dependencies. E7b-2A's production submit race is closed;
E7b-2B implements the approved atomic multi-scope refine shape before E7c. E8 waits for E7c and its other
cross-artifact prerequisites, not unrelated lanes; QJS1's landed rejection remains a pre-G12
safety invariant; G12 waits
for every lane plus E8. Serialize only
integration collisions discovered during file-real planning
(known likely fences: E4C-1/Q4 CLI+Cargo; E7c/EM2B MCP registry).
Every RISKY unit that adds
a NodeCore field or touches more than four files splits before builder dispatch.
Then **WF-4 G12 dogfood = MANDATORY STOP + MAJOR HANDOFF** (all above green).
G12 PRE-FLIGHT/RESET is part of that stop workflow, not an earlier destructive action:

1. Audit PR1a/b/c production prompt call paths and pin effective source/body hashes +
   versions, deterministic settings seeds, model/provider IDs, graph provenance, and expected
   outputs.
2. Generate/verify the reproducible disposable real Git fixture repo from a predetermined
   recipe pinning file bytes/modes, parent topology, object format, author/committer
   identities, timestamps/timezones, branch refs, and generator version/seed. Assert all
   expected hashes. Pin ordered clean checkouts/ingests for each branch/commit, snapshot
   bands, ordinals/raw hashes, and the GDD successor parent/hash plus reingest/query parity.
3. Hash and inventory every raw paper/book/ebook source with DOI/revision/edition and expected
   ingest/version facts, persisted document kind, and real PDF/EPUB route.
4. Quiesce every process and connection touching Hylla state. Match the separately named
   legacy dogfood file against `docs/fixtures/G12_LEGACY_DOGFOOD_DELETE.json`: canonical +
   `lstat` identity,
   regular-file type, device/inode, link count 1, exact bytes, and SHA-256. Reject
   broad/root/home/workspace/tracked, symlinked, hard-linked, mismatched, or protected
   targets and compare physical identity with `.hylla/dogfood-fe3b-e4c0.db`. Delete only the
   exact matched file and separately identity-verified sidecars. Missing/mismatch means stop.
5. Allocate a new dedicated `HYLLA_DATA_DIR`, explicitly configure `gdd.wal_dir` beneath it,
   and manifest the resolved root/corpus/settings/blobs/audit/WAL paths and provenance.
   Require empty fresh state for every surface, point MCP ingest `blob_root` to the exact
   resolved blob directory, seed only declared settings, and create the current schema. Do
   not copy old graph rows, settings, blobs, audit rows, or WAL.
6. Ingest the complete manifest and verify empty-state evidence, counts,
   version↔git-hash/source, prompt/settings/model, and graph provenance. Pin the generated
   Codex profile/tool inventory and prove shell/exec/raw-Git absent; require NCA's native
   server-side run/call lifecycle green, then run WF5C's deterministic canary/evidence
   composition; require zero forbidden successful mutations and the complete successful
   GDD-MCP-only read→edit→commit stream in `audit.db`.

Anything after G12, including the historical WF-8/Luna plan, is outside current authorization
and must be re-ruled; do not run Luna or any post-G12 unit in either runtime.

**NEW OUT-OF-LANE FINDING (AF33; not folded into FE3b)**: seven collected non-graph
Playwright suites still re-serve backend responses through legacy `allowCors`
`route.fetch()+fulfill` helpers even though native devserver CORS is global. That can mask a
future product CORS regression. Remove them in separately reviewed ≤4-file splits; retain only
intentional fault injection. FE3b's graph, scale, and search paths themselves use native CORS.

**METHOD LESSONS (2026-07-23, keep)**: (1) NEVER run the workspace gate concurrent with an
active builder wave — false global-timeout every time; gate only on a quiet tree. (2) RISKY
units with NodeCore-field-adds or >4 files: SPLIT at PLAN time (E4C/E7 over-scoped → 2 lost
build cycles; planners' own decks flagged the file counts). (3) adversarial falsifiers keep
finding the SAME class one function up (Wm bypass, shadow leg, Split self-ref) — force the
repo-wide sweep + inventory-lock, don't patch the instance. (4) graphify doc-consolidation
shrink-guard trips on DL-log re-extract → verify the shrink against bytes, then use
`graphify update . --force` only when expected. (5) HK8 isolated a pre-Rust loader stall to
the old target state via a fresh-target exit-0 A/B; compile/partitions/CI alone were not a
substitute for terminal local `--no-run`.

## 0-GATE. CURRENT QUIET-TREE PRE-PUSH GATE

Product SHA `5c0bef94527d0c91a5325de3d47f247e33106891` completed the full gate GREEN
under rustup-first PATH. Env-guard and fmt passed. Authoritative all-target/all-feature
Clippy with `-D warnings` used fresh
`CARGO_TARGET_DIR=/private/tmp/hylla-clippy-e4c-1b0.A6ebda` and passed. Standalone
all-feature nextest `--no-run` used the separate fresh target
`/private/tmp/hylla-nextest-e4c-1b0.RnDmpT`, completed discovery, and exited 0. Six
foreground serial partitions against that compiled target passed
**429 + 412 + 400 + 394 + 385 + 379 = 2,399 tests** with **17 intentional skips** and
zero failures. The first partition's initial sandboxed attempt failed three loopback-bind
tests solely because the sandbox denied local port binding; the unchanged exact partition
passed outside the sandbox and is the authoritative result. Coverage repeated all 2,399
passes and measured **90.28% regions / 91.38% lines**. Full CLI measured **36.94 MiB /
38 MiB goal**; slim-sidecar measurement remains an honest Q4-pending SKIP.

No frontend source, dependency, fixture, or build configuration changed, so no frontend
gate is affected. Affected JSON/MCP gates passed: JSON parsing, bare/main `.mcp.json` byte
parity, root/main MCP health, live-upstream lagom validation, the exact-ten-tool researcher
seal, zero activation after normal and adversarial-text searches, unchanged corpus/settings
database hashes, and Graphify refresh/diagnostics.

Developer ruling 2026-07-27 supersedes documentation-only checkpoint repetition: bounded
units now accumulate into a coherent, materially useful code wave. Each RISKY unit retains
its focused tests, executed probe, complete delegate-call audit, independent lenses, bounded
commit, and post-code-commit Graphify refresh. Run the complete sequence below once on the
final combined code+documentation tree, then push and pin GitHub Actions to that exact wave
SHA. A documentation-only change waits for the next code wave and does not trigger full
Rust/hosted CI by itself.

Run only after all builders/reviewers are idle and no other Cargo process is active:

1. Run `cargo xtask env-guard` and `cargo fmt --all -- --check`. Run Clippy only with an
   explicit fresh or already verified clean target, never the saturated default:
   `CARGO_TARGET_DIR=/private/tmp/hylla-clippy-e4c-1b0.A6ebda cargo clippy
   --all-targets --all-features --workspace -- -D warnings` for this checkpoint.
2. Run standalone discovery with a second explicit fresh/verified clean target:
   `CARGO_TARGET_DIR=/private/tmp/hylla-nextest-e4c-1b0.RnDmpT cargo nextest run
   --workspace --all-features --no-run`, and require terminal exit 0. Allocate a new
   `mktemp -d` target if either recorded directory is unavailable; do not silently fall
   back to the HK8-saturated default.
3. Foreground, serially for N=1..6, reusing the clean compiled nextest target:
   `CARGO_TARGET_DIR=/private/tmp/hylla-nextest-e4c-1b0.RnDmpT cargo nextest run
   --workspace --all-features --partition count:N/6 --test-threads=8 --no-fail-fast`
4. `cargo xtask coverage` and `cargo xtask size`; a reported SKIP is not a false pass.
5. Run any affected non-Rust gates. The orchestrator
   commits, runs `graphify update .` after every commit, refreshes this handoff after every
   workflow, then pushes and pins CI. Use `git add -N` on exact untracked files before any
   diff review; subagents never stage.

---

# ARCHIVE — NON-EXECUTABLE SESSION HISTORY BELOW

> Everything below this marker records earlier sessions. Old START HERE/STANDING DIRECTIVES,
> model tiers, headless commands, workflow sequencing, and Luna plans MUST NOT be executed
> directly. Current authority is HYLLA.md + the active runtime file (`AGENTS.md` or
> `CLAUDE.md`) + §0-NOW/§0-GATE above + DL-98..128. Every archived numeric speed/size veto
> is superseded by DL-110/DL-111; archived measurements remain evidence.

# HANDOFF — next session (2026-07-21c · MAJOR · WF-2/3/5 COMPLETE + WF-6 partial · §0a below = HISTORICAL)

## 0a. MAJOR HANDOFF 2026-07-21c — READ FIRST (supersedes prior §0a)

**COMPLETE + PUSHED, CI pinned to HEAD** (verify `git status -sb` clean + `gh run list
--json headSha,conclusion` on resume): WF-2 (D5b/D5c/D-INT/serve/TOFU-v6, DL-85..87) ·
WF-5 (codex adapter, DL-83) · **WF-3** (this batch): `c266366` storage (D6
committed-successor carve-out reads+search twins, ordinary arm = committed end-stamps
only; working_band_state incl close-only rows) + `d4b1e6b` mcp/settings/cli (DropGuard
RAII, L2 GrammarClass lsp_gate, hylla_gdd_commit… hylla_gdd_abandon + gdd_sessions v7
registry generation-token clears, CR StaleWorkingBand resume|abandon, canonical-path
lsp classification, blank-identity=hollow) + `55c4b70` AF residuals. Full rulings +
sol record (10→9C/1 artifact) = DL-88.

**WF-6 PARTIAL (committed)**: `4a4743c` Em1 guard primitive + Hs1/Hs2 skill CONTENT
(spawn-filtered prose, codex tool_search directive) + Em5 SPEC sweep · `8d411f7`
tiktoken-rs 0.12.0 pin (DEPENDENCIES.md verified entry) · `efdb85f` Em3 models.<algo>
config family (require_max_input_tokens fail-loud primitive, margin key) + cl100k
TokenCounter + hylla-doc split_prose primitive (all crate-gated green).

**GATES at this push**: fmt · workspace clippy --all-features -D warnings · workspace
nextest --all-features **2121/2121** unthrottled (6 partitions §6b). Sol lens ran on
every batch; every finding byte-verified; convergence loops closed (DL-87, DL-88).

**NEXT SESSION (dispatch order; repeat audit→plan→consensus FIRST):**
1. **WF-6c re-split deck** (blocked-with-rulings remainder, all rulings ratified DL-88):
   - Em1w-b consumer wiring: FallbackEvent(node,field,model,tokens,cap,policy,outcome,
     run_id) + §6.3.2 phase matrix (resummarize≤2→terminal / split|reject) + wire
     hylla-concept prefilter.rs:158 (sole live embed caller) through guard_embed w/
     GuardConfig-from-Em3 (ModelEntry.require_max_input_tokens + margin_tokens).
   - E4a/b/c: kill EMBEDDING_DIM=8 — dim = PARAMETER through Storage port (storage never
     deps config; caller resolves from Em3); libsql vector/schema; ingest batch-embed at
     structural-exit through the guard; WG6 version cols. Live test env-gated OpenAI.
   - Em2-b: atomic branch-pinned split ChangeSet over split_prose (original closes,
     fragments = siblings with typed persisted `SplitState` origin/index/exhaustion/token facts
     recorded ONCE); FE+orch surface
     only (DL-41 — reserved from gated agent MCP).
   - HsWire (ruling = data-passing): spawn-orchestration caller renders skills_content +
     hands opaque seed file to hylla-harness (extra_seed_files seam; harness NEVER deps
     hylla-mcp); per-harness dest-path convention in adapters; Hs2 install op + store in
     hylla-settings.
2. **WF-7** (parallel lanes): E6-E8 concepts · FE Playwright@scale (live backend URL into
   FE spawns) · AF1 fuzz · Q3 size gate ≤36MiB (measure tiktoken +1.7MiB) · Q4 feature
   matrix · Em4 FE/orch settings surface.
3. **WF-4 G12 dogfood = MANDATORY STOP + MAJOR HANDOFF** (agent w/ builtin Read/Edit/Write
   DENIED does read→edit→commit through GDD MCP alone; consumes WF-5 codex routing; D-core
   prerequisites ALL landed).
4. WF-8 Luna capstone = FINAL (needs codex subscription auth live).

**Method lessons this session (keep)**: builders=plain-text (K5) · byte-verify every sol
finding (r1 precision was 12/12 non-refuted once artifacts excluded) · `git add -N`
untracked files BEFORE piping sol diffs (F1 artifact class) · fix-the-class rounds
converge (WF-2 r1:12→r4:0) · scope allowlists must match unit file-reality or builders
correctly BLOCK (two re-split rounds cost a session-third) · rulings-inline-in-brief
unblocks builders without stopping the wave.

**Dev-facing (non-blocking)**: #15451 guard relax = pending ruling · stray
`scratchpad_contract.diff` at repo root + scratchpad probe dirs (rm denied to orch/agents)
— dev deletes · HK2/HK3/HK4 standing · bage PR #38/#39 still open, dev merges.

**METHOD NOTES (session-proven, keep):**
- 3 builders died on the K5 StructuredOutput retry cap — ALWAYS recoverable per §3b (work
  in tree; verify draft + finish; orch re-runs gates). MITIGATION: give BUILDERS plain-text
  output (no schema); keep schemas for QA/verifiers only.
- Stale rust-analyzer diagnostics repeatedly cried wolf (E0599/E0277/dead_code on green
  tree) — trust cargo, not the IDE stream.
- Sol HIGH caught 1 BLOCKER + 4 MAJOR that fable+opus passes missed (r1) and fable caught
  what sol missed (shadow dest hole, hollow identity) — BOTH lenses stay mandatory on RISKY.
- codex auth.json in scratch CODEX_HOME goes STALE (token rotation) → 401; re-copy
  ~/.codex/auth.json fresh before every sol run.

## 0a-ROADMAP. FULL WORKFLOW PLAN + STOPPING POINTS (ratified 2026-07-21)

~8 workflows. Group D = sequential critical chain (shared gdd.rs/storage bands); Groups E/F
have parallel lanes. RISKY units per DL-81: opus build / **fable** falsification + **sol HIGH
lens** + executed probe harness (sol MANDATORY). graphify refreshed after EVERY commit;
workspace `nextest --all-features` (UNTHROTTLED, §6b) before EVERY push; orchestrator-only git.

```toon
workflows[8]{wf,units,parallelism,tier,stop}:
  WF-1,"D2 ∥ D3 + fix rounds C1-C4","DONE 2026-07-20c","RISKY: opus/fable/sol","COMMITTED d2ab7b3+2ee44db; pushed; CI green"
  WF-2,"COMPLETE 2026-07-21b: gix pin · D5b · D5c hashless · D-INT · serve wiring · F2 refcount · sol r1-r4 converged (DL-85..87)","done","RISKY: opus/fable/sol HIGH/probe","COMMITTED 97a8e4f..f508a26; pushed; CI pinned"
  WF-3,"COMPLETE 2026-07-21c: D6 carve-out · L2 lsp_gate · DropGuard · D7/D8 abandon+registry · CR resume/abandon (DL-88; AF17 deferred)","done","RISKY: opus/fable/sol HIGH/probe","COMMITTED c266366..55c4b70; pushed; CI pinned"
  WF-6,"PARTIAL 2026-07-21c: Em3/Em1-core/Em5/split-primitive/Hs-content shipped (4a4743c,8d411f7,efdb85f); WF-6c re-split deck = §0a item 1","re-split deck sequential-ish; see §0a","mixed","push per green batch"
  WF-4,"G12a-d dogfood proof (agent w/ builtin Read/Edit/Write DENIED does read→edit→commit thru GDD MCP alone)","needs D3+D4+D5 + codex routing (WF-5)","milestone","MANDATORY STOP + MAJOR HANDOFF"
  WF-5,"COMPLETE 2026-07-21b: codex adapter DL-83 4 gates (auto-permit, startup_timeout, auth reap; tool_search prompting → Hs1)","done","opus + sol LOW","COMMITTED b58938f; pushed"
  WF-6,"Group F embeddings lane: Em1→E4 (fixes 0-embeddings+WG6)→Em2-5 · Hs1-2 usage skills","parallel w/ WF-7 once D-core (WF-1/2) green","opus","push"
  WF-7,"Group F: E6-E8 concepts ∥ FE Playwright@scale ∥ AF1 fuzz ∥ Q3 size gate(≤36MiB) ∥ Q4","4-5 parallel lanes","mixed","push"
  WF-8,"DL-41 Luna e2e capstone (fresh hylla-dev.db, scored rubric, corpus manifest)","needs codex SUBSCRIPTION auth live","fable/opus review","FINAL HANDOFF (MVP feature-complete)"
sequencing:
  critical_chain,"WF-1 → WF-2 → WF-3 → WF-4 (Group D)"
  concurrent,"WF-5 (codex) runs alongside WF-1/2/3; consumed at WF-4"
  after_Dcore,"WF-6 + WF-7 (Group F) start once WF-1/2 green; do NOT touch GDD leg"
  last,"WF-8 capstone"
stopping_points[3]{when,why}:
  after_Dcore_WF1_WF2,"D3/D2 + GDD commit path green — natural checkpoint"
  after_G12_WF4,"THE full-dogfood milestone — mandatory stop + major handoff"
  MVP_complete_WF8,"feature-complete — final handoff"
handoff_refresh,"REFRESH THIS DOC after EVERY workflow (max recoverability); mandatory stops above"
```

## 0b. GROUP-D UNIT DETAIL (file-anchored specs; sequencing = §0a-ROADMAP)

- **AUDIT 2026-07-20 (32-claim byte-verification, 8 verifiers, graphify-first)**: ALL done
  claims CONFIRMED+done-right; ALL not-done claims CONFIRMED absent. 0 mismatch, 0 done-but-
  wrong. cargo check --all-features = exit 0. File-ref drifts corrected below (D4/D5/L2 crate
  paths). CR1-3 reclassified PARTIAL. Stale running hylla MCP binary still exposes
  hylla_debrief_* wire names — SOURCE is clean (no_legacy_debrief_aliases test); rebuild binary.
- **STATE**: main `03239fe`, tree CLEAN, PUSHED, **CI GREEN both jobs**, graphify FRESH.
  First live full-repo self-ingest PASSES (DL-80): `hylla ingest repo .` → 179,128 nodes /
  72,896 edges, both Cargo.locks folded. Decisions log DL-1..80 = authoritative record.
- **NEXT = D3 ∥ D2, then serial D4→D8, L2, CR1-3, G12.** Group D is the GDD critical path;
  everything before it (Groups A/B/C, the working-band substrate D3s, D1 hardening, harness
  default-deny profiles, LSP registry) has LANDED. See §2/§3 for the unit specs.
  - **D3** = 4 mode-2 `hylla_graph_edit` MCP legs over the D3s substrate (add_node→Open,
    add_edge→EdgeOpen, remove_edge→EdgeClose, update_metadata→content_hash Advance);
    trust-gated, registry↔router parity, flip the 4 `planned:true` rows in
    hylla-mcp registry.rs:277-306. Corpus-scope metadata rides the corpus-SENTINEL
    ArtifactRef (DL-70 r5, U2 idiom in hylla-concept). **MANDATORY RIDER**: migrate
    hylla-gdd reingest.rs test helpers `op.id()`→`identity()` (reingest.rs:1877/1894/
    1964/1972 — panic on edge ops) BEFORE any fold carries edge ops.
  - **D2** = AF8 id↔scope coherence + window sanity — SnapshotWindow end<=start /
    negative / i64::MIN ends validated on the WRITE path (currently only close() guards;
    pub fields + Deserialize bypass it — DL-78 F1, DL-79 routed) + model-side committedness
    helper. hylla-model is LEAF — check all consumers compile.
  - **D4** = G14-C write authority (only a doc-comment stub today, hylla-mcp/src/
    authority.rs:162 — NOT hylla-gdd; ShadowSessionIdentity consumed nowhere, no write-handler
    reads AuthorityBinding.identity. The wired scope.rs check_write (G14-B kind-allowlist,
    gdd.rs:330/435/528/614) is a DIFFERENT gate — not the G14-C session-band authority).
  - **D5** = G13 `hylla_gdd_commit` MCP tool, gix-through-Hylla (DL-60 fork-3). PRE-REQ
    (DL-79 routed): unify the dual head-band source — promote never advances
    `artifacts.latest_version` but hylla-mcp/src/tools/gdd.rs:697 (artifact_head_band) reads
    that COLUMN → post-promote SessionBandMismatch brick (derived artifact_head_committed_band
    advances on promote, the column does NOT). Wire before the commit leg.
  - **D6** = shadow over working band. shadow.rs HEAD-unpinned laundering ALREADY FIXED
    (audit-refuted, committed-band copies) — D6 residual scope = reads.rs:451 blanket
    working-end carve-out (DL-79 routed) + AF17 adapter-clone concurrency.
  - **D7/D8** = worktree session + abandon/crash. **L2** = GDD LSP/grammar refusal gate
    (trust half SHIPPED, fails-closed, at hylla-mcp/src/tools/gdd.rs:815 trust_gate — NOT
    hylla-gdd, which has no gdd.rs; called on all leg entrypoints :341/433/524/611. LSP/
    grammar-missing refusal half UNBUILT — zero missing-grammar refusal path exists).
    **CR1-3** = crash recovery — PARTIAL: bage two-phase WAL recover() SHIPPED+tested
    (hylla-gdd coordinator.rs:150/407); GDD-SESSION stale-seq resume/abandon still UNBUILT
    (only ingest reconcile auto-cleans stranded working rows). **G12a-final/b/c/d** = THE
    dogfood proof (agent with
    builtin Read/Edit/Write DENIED completes read→edit→commit through GDD MCP alone).
- **DISCARDED (re-dispatch)**: wave-12 D3 ∥ D2 was mid-build, non-compiling (reingest.rs
  half-migrated), restored to HEAD, never committed. Rulings intact; briefs at
  `~/.claude/projects/-Users-evanschultz-Developer-hylla-hylla-main/eb1f0dca-203e-4d48-bc53-0921d4faa120/workflows/scripts/group-d-wave12-wf_a89edce9-570.js`.
- **bage**: v0.8.4 pinned + green. PR #39 (lsp-pool, B1) OPEN — dev merges (merge-commit,
  not squash). PR #38 (v0.8.1-v0.8.4) OPEN — non-blocking, tags resolve.
- **METHOD (keep it)**: RISKY storage/GDD units = opus build / fable falsification + sol
  xhigh lens + EXECUTED probe-harness. Probes out-catch static review every round;
  fix-the-CLASS (not the instance) ends each class in one structural close. E2E self-ingest
  catches what synthetic unit fixtures miss (DL-80) — keep it in the loop.
- **STANDING RULES from this session**: (DL-79a) local pre-push workspace gates MUST run
  `--all-features` — a feature-gated bin (devserver) broke CI while default-feature local
  gates stayed green. (DL-80) macOS zsh backgrounds nohup jobs at reduced QoS (bg_nice) —
  run the gate FOREGROUND or `taskpolicy -B -p <pid>`, else efficiency-core throttling
  manufactures false 90s timeouts. NEVER run concurrent `cargo nextest` invocations.

> THE resume doc. Method: Workflow-tool orchestration; adversarial pairs (proof ∥ falsification);
> **RISKY units get BOTH the sol/xhigh lens AND an executed probe harness** (path-dep bin crate in
> session scratchpad running REAL ingests/ops; sol recipe: `git diff -- <scope> | codex exec -m
> gpt-5.6-sol -c model_reasoning_effort=xhigh -s read-only --skip-git-repo-check -C <repo>
> '<brief>'`, no trailing `-`; seed isolated CODEX_HOME w/ mcp_servers.graphify → this worktree's
> graph.json); orchestrator-only git; graphify-first; **workspace nextest --all-features before
> EVERY push** (DL-79a; `--test-threads=4`). Decisions = `docs/MVP_DECISIONS_LOG.md` (DL-1..80) ·
> residuals = `docs/DEFERRED.md` (WG1-10, AF7-AF19, HK7, RM*, EG*). K5-class StructuredOutput
> retry-cap kills a fixer mid-run — ALWAYS recoverable: the work is in the tree, verify the
> draft + finish, never rebuild blind (§3b).

## 0. STANDING DIRECTIVES

- Ultracode to MVP feature-complete; stop only for serious architectural questions; log every
  decision; push per green group (DL-24). Dev consents live for the bage PR flow (PR #38/#39
  OPEN, dev merges — non-blocking, tags resolve).
- **Tiers (DL-81, 2026-07-20 — supersedes DL-42; full tables in HYLLA.md §5)**: builders=opus;
  falsification RISKY = fable + sol HIGH lens + probe harness; routine = opus + sol LOW lens;
  review/consult = terra HIGH (opus when small); proof=opus; planning=fable. NEVER sonnet/
  haiku/luna — no exceptions. Internal-agent tiers: summaries=terra|opus LOW; concepts/dedup/
  ingest/e2e = terra|opus HIGH|XHIGH by size.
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

## 2. GROUP STATUS (forward roadmap; current unit detail = §0b)

- **A, B, C — DONE + PUSHED** (DL-42..59). **D3s working-band substrate + D1 storage/harness
  hardening — DONE** (DL-60..80). **START HERE = Group D remainder (D3 ∥ D2 …), see §0b.**
- **bage** at v0.8.4 (tag pinned, hylla green). Bage-side ROADMAP owed for XH3 residual
  precision (AF15): TS §8d.1 scope binding, macro-expanded export facts, Python export-fact
  folding — honest documented known-gaps, NOT correctness blockers. PR #38/#39 open (dev merges).
- **E — codex Option A** (first unit: live #24135 check on 0.144.4).
- **F — wave-3/4**: Em1 embedding guard GATES E4 → E4 (fixes 0-embeddings + WG6) · Em2-Em5 ·
  Hs1-Hs2 usage skills · E6→E8 concepts · Playwright@scale · AF1 fuzz · Q3 size gate (≤36 MiB,
  DL-55) · Q4 · /code-review ultra.
- Then the **DL-41 Luna e2e capstone** (fresh hylla-dev.db, scored rubric, corpus manifest).

## 3a. RESIDUAL FOLLOW-UP UNITS (all non-blocking known-gaps; full text in DEFERRED.md)

AF7 versioning-hardening cluster — LANDED via D1 (71e6c27). Still open: AF8 (id↔scope
coherence → D2) · AF9 (tier-2 CFG dominance) · AF10 (non-Rust XH positive golden promotion) ·
AF11 (bage ImportFact.conditional) · AF12 (single-parse widening) · AF13 (check snapshot-pin
threading) · AF14 (check resource bounds + CLI registry) · AF15 (bage-side XH residual
precision) · AF16 (concurrent same-committed-band ingest TOCTOU) · AF17 (adapter Clone shares
one connection → D6) · AF18 (edge-owner column → G6/G9) · AF19 (lockfile-removal residue).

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
- **bage PR #38 (v0.8.1-v0.8.4) OPEN on the `occurrence-purity` branch — dev merges when ready**
  (non-blocking; tags already resolve). Future bage lanes (ImportFact.conditional AF11; Group D
  persistent-LSP work) = same flow: branch → PR → merge-commit (NOT squash; tag pushes free).
- The historical Luna e2e capstone is superseded by DL-114. Current G12 uses the Codex
  adapter/profile only, with its exact route, denial policy, model/provider, and audit
  evidence pinned; do not run Luna.

## 4. FULL-DOGFOOD critical path

The current §0-NOW pending lanes, including PR1a/b/c, WF5C, and E8, converge before G12;
landed QJS1 remains a required safety invariant.
**G12 = THE proof**: pinned generated Codex profile/tool inventory proves forbidden
write/edit/shell/raw-Git authority absent, the deterministic canary proves read-only
enforcement, and the agent completes read→edit→commit through GDD MCP alone with the complete
MCP stream durable in `audit.db`. G12 is the mandatory stop + major handoff.

## 5. MISSING REAL E2E (honest gaps, carried)

- Full-repo structural self-ingest WORKS (DL-80: 179k nodes / 73k edges). Still missing: G12
  (Group D) · engine-literal live e2e (WG10) indirect · FE Playwright not at corpus scale
  (Group F) · B5 funnel residual (WG8) · AF1 fuzz unrun · no graph-op benchmarks.
- The locked legacy `.hylla/dogfood.db` has zero embeddings. E4C-1 is in progress: provider
  authority is local, but the production embed/reject stage still owns the 0-embeddings fix.
  Do not mutate that legacy file before its identity-verified G12 deletion.
- XH2 py/ts/go golden POSITIVE rows SKIP-reported (module normalization partial — AF10);
  cfg-conditional imports emit Extracted pending bage ImportFact.conditional (AF11).
- Coverage at the FE3b quiet-tree checkpoint is 94.73%; the six foreground partitions are
  2,295 passed / 17 intentional skips and full CLI size is 36.77 MiB / 38 MiB. The stack
  through `2463d39` is pushed and CI-green in run 30134865586. This document records
  DL-110's policy-only reconciliation; verify its own publication from Git.

## 6. RUN IT (works today)

```bash
cd /Users/evanschultz/Developer/hylla/hylla/main
# The former `.hylla/dogfood.db` self-ingest command is intentionally removed: running it
# would invalidate the locked G12 deletion identity. Use an isolated scratch data root for
# experiments; never point a write path at either locked dogfood file.
PATH="$HOME/.cargo/bin:$PATH" cargo run -p hylla-workflow --example kanban_demo -- /tmp/wf-settings.db
PATH="$HOME/.cargo/bin:$PATH" cargo run -p hylla-fe-api --features devserver --bin devserver -- \
  --db .hylla/dogfood-fe3b-e4c0.db --settings-db /tmp/wf-settings.db  # current schema; DL-104
cd app && pnpm dev   # graph.html · kanban.html · terax shell /
```

## 6b. UNTHROTTLED NEXTEST RECIPE (DL-80 — proven-painful 2026-07-20b)

The harness foreground Bash cap (~600s) MOVES any longer cargo run to background → macOS
`bg_nice` reduced-QoS → cascade of FALSE 90s TIMEOUTs (trivial tests "time out"). `taskpolicy -B
-p <pid>` AFTER backgrounding does NOT rescue already-niced test-binary children. To get a REAL
green:

1. **Decouple compile from exec** (compile can't false-timeout): `PATH="$HOME/.cargo/bin:$PATH"
   cargo nextest run --workspace --all-features --no-run` — let it finish (background OK, it only
   gets slow, never false-fails).
2. **Execution-only in partitions that FIT under the foreground cap**, EACH run FOREGROUND:
   `cargo nextest run --workspace --all-features --partition count:N/4 --test-threads=8
   --no-fail-fast` for N=1..4. `--no-fail-fast` is REQUIRED (else one throttle-timeout aborts the
   whole partition, skipping the rest — seen this session: "447 not run due to test failure").
3. Alternative: run FULLY foreground on an unloaded machine, or `taskpolicy -B cargo …` from the
   START (before any test binary spawns), never after.
4. NEVER background the EXEC phase; NEVER run concurrent cargo (two nextest = mutual throttle).

Genuinely-slow real-infra tests (NOT throttle — expect real seconds): harness
workflow_spawn_live (spawns real agents), gdd coordinator (real bage), enrich real_ingest,
ingest xfile (real corpora parse), checks tier2_pairing_fast, hylla-concept analogy (LLM seam,
env-gated). The 90s SIGTERM kills come from `.config/nextest.toml` slow-timeout terminate-after —
raise it via a scratch `--config-file` if a legit test needs >90s unthrottled.

## 7. Gotchas that stay true (additions marked NEW)

- Homebrew rust shadows rustup → PATH-prefix `$HOME/.cargo/bin`.
- NEW: shell cwd resets to the BARE ROOT between some Bash calls — `cd main/` explicitly in
  every git command chain (two orch commits failed on this).
- NEW: full workspace nextest ≈ 7-10 min; under concurrent agent load tests time out (HK7
  class) — PASS isolated; never accept an agent's "no flakes" without the run naming what fired.
- NEW (DL-80): macOS zsh backgrounds nohup jobs at reduced QoS (bg_nice) → efficiency-core
  throttling manufactures false 90s timeouts. Run the gate FOREGROUND or `taskpolicy -B -p
  <pid>` to unthrottle. `.config/nextest.toml` global-timeout = 20m — the all-features suite
  can exceed it under throttle; split by `--partition count:N/M` or run per-crate if it trips.
- NEW (DL-79a): local pre-push workspace gates MUST run `--all-features` — a feature-gated bin
  (devserver) compiled clean under default features locally but broke CI (--all-features).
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
