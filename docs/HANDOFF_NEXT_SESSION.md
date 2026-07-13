# HANDOFF — next session (rewritten 2026-07-13, MERGE DONE + wave-2 groups 1-3 landed, dev STOP for decisions)

> THE resume doc. Method (HYLLA.md HARD RULES): Workflow-tool orchestration, adversarial QA
> pairs (proof ∥ fable-falsification), orchestrator-only git, graphify-first, isolated-agent +
> audit rulings, tool-stream honesty audit before trusting any verdict. FULL decision trail =
> `docs/MVP_DECISIONS_LOG.md` (DL-1..DL-23); wave-2 unit decks = `docs/WAVE2_PLAN.md`.

## 0b. STOP CONTEXT + MVP COMPLETION ESTIMATE (2026-07-13)

Dev said "decisions are coming soon; stop, make a handoff so another agent can finish; first tell
me how far from MVP feature complete." STOPPED at a CLEAN, GREEN checkpoint: main integration
`cargo xtask ci` GREEN (93.92% coverage, all gates), tree clean, everything committed, NOT pushed.

**HONEST completion picture — the FOUNDATION is done; the FEATURE SURFACE is substantially
remaining.** DONE + adversarially-verified: the entire versioning/storage/GDD-edit core (Track V),
the 4-lane merge, persistence (settings.db + app_data_dir), harness (isolated runner + lagom),
config, the trust popup's backend (T1 substrate + T2 MCP gate + T3 CLI prompt), the PDF pre-parse
gate + its config keys, and the workflow-engine FOUNDATION (W1 DAG contract + W2 audit.db store).
This is the hard, invariant-critical, silent-corruption-prone backend — solid.

REMAINING for MVP feature-complete (the user-facing product value), roughly by size:
- **Workflow ENGINE (biggest gap)** — the executor/runtime is UNBUILT: rquickjs sandboxed hooks
  (deck W2-hooks), W3 engine (run/resume/replay-determinism, typed-agent triggers, kanban event
  stream), W4 fusion (naive judge-compose), W6 per-agent contribution%, W7 MAST audit agent, W9
  spawn wiring (OQ8 resolved DL-10). W1b (workflow_defs settings.db persistence + schemars) too.
- **FE (entire user surface, only the sigma.js SPIKE exists)** — T4 Tauri trust dialog, FE1 real
  WebGL GraphView (wire sigma.js spike to graph_view/graph_head — DL-8/DL-13 de-risked, lazy
  chunk), FE2 search pane, FE3 artifact pane, FE4 settings-UI (harness tuple + prompt templates),
  FE5 kanban. All Playwright-vs-real-backend.
- **Weights (Lane C)** — Wt1 veracity (hylla-model+storage, PORT change → serialize) · Wt2
  retraction ingest (OQ1 resolved: fetch-at-use, don't bundle) · Wt3 activation side-table · Wt4
  rerank blend+UCB · Wt5 TrustRank (EG1 eval-gated, behind flag).
- **GDD G-units (Lane D)** — ~35% (Track V landed the edit leg + promote_working); remaining
  G6 shadow-COW, G9 WAL crash-recovery, G13=V3b hylla_gdd_commit MCP tool (task #10), G12 e2e
  no-builtin-file-tools enforcement, others per docs/GDD_GAP_INVENTORY.md.
- **Track S static substrate (Lane E)** — S1-S4, UNBUILT; S1 = bage cross-repo (tier-2 node
  contract). "The point of Hylla for code" — dev leaned in-MVP wave-2.
- **Sk1 rename** (debrief→skill, atomic, wide — run FIRST of the MCP-name-touching work).
- **Crash-recovery CR1-CR3** (partial: V7 reconcile ≈ CR2 ingest-journal side).
- **Wave-3**: E4 embeddings-at-creation (own adapter), E6→E7→E8 concept phases.
- **Wave-4**: e2e hardening — Playwright@scale, fusion blind eval, cargo-fuzz SARIF/PDF, GV3 CI
  hygiene, `/code-review ultra` milestone.
- **Small follow-ups**: task #12 (wire hylla-doc gate to config caps), P1b already in P1a.

Rough judgment (NOT a precise %): the backend foundation is ~done; the product feature surface
(FE + workflow execution + weights + static-substrate + enrichment/concept) is perhaps a QUARTER
built. Feature-complete is still a substantial multi-lane effort — the workflow engine and the
entire FE are each large. But every landed piece is rock-solid and the invariant-critical core
(where silent corruption would be worst) is behind us.

## 0. WHERE WE ARE + THE STANDING DIRECTIVE

**Standing directive (dev, 2026-07-13, escalated):** "ultracode this to MVP feature complete.
ONLY stop for serious architectural or concept questions. get this shit done." + "merge ALL
branches too." Autonomous race-to-feature-complete; log every decision, review with dev at
MVP-complete. (Supersedes the earlier "methodical, don't over-parallelize, joint battle-test"
pacing — dev explicitly re-authorized full-speed autonomous + the merge.)

**DONE this session (all committed on `main`, all adversarially proof+fable-falsification green):**
- **Track V COMPLETE** (versioning core): L2 (working-band GDD: single/batch/Close/Open advance
  primitives, CLI+MCP+fe-api ingest committed-band, all GDD legs off apply()), L3 (promote_working,
  typed temporal predicates + MCP-layer version/hash range resolution, reconcile + dirty-tree guard
  + systemic apply() working-band reject), homogeneous version encoding (semver-bitpack XOR NULL),
  canonical-semver fail-loud. lane-core `xtask ci` green 93.93%.
- **4-LANE MERGE COMPLETE + INTEGRATION-CI GREEN** (94.06% coverage, 989 tests, all gates):
  `117b16c` core → `4ba99b0` persistence (CLI app_data_dir + Track V woven) → `bdc1fdf` harness
  (dep-union) → `bdb5a62` fe-terax (terax fork app swap + U7 src-tauri reconcile, on-disk
  persistence preserved) → `acc7296` env-guard terax-scope fix. Old Solid FE removed. Graph
  refreshed on merged main (9837 nodes, local/gitignored).
- Trust popup SUBSTRATE (T1, on lane-persistence pre-merge `fec418c`, now merged): trusted_paths
  table + NFC/case-fold trust_check, root reject, 38/38 tests, 3 falsification rounds.
- Doc rulings DL-1..DL-22 + WAVE2_PLAN committed.

**DEV FLAGS (review at MVP-complete — non-blocking, logged):** DL-22 (git-ordinal ingest records
version=NULL for a homogeneous comparable column vs a discriminator-column design = RM14 territory
— confirm or ask for discriminator) · DL-18/BC1 (deferred ~60-file band-consistency sweep of
additive node types) · DL-19 (I over-specified a sub-SCALE guard; builder correctly refused —
band-0 is legit create-before-ingest).

**WAVE-2 LANDED SINCE MERGE (all committed on main, integration-ci green after each group):**
- group1: `63008c6` F1 fe-api graph_head growth-poll seam (across the Storage port — DL-23
  lesson: it broke 5 implementors first, then completed); `4a5b2cd` T2 MCP GDD trust gate
  (canonicalize-first, refuses untrusted/unknown/denied with zero writes, closes symlink escape).
- group2: `28f6d04` P1a PDF structural pre-parse gate (caps + pdfid warnings, fuzz-hardened,
  pdfium never binds on reject); `5c5baa6` T3 CLI trust subcommand + prompt primitive; `ced6a78`
  W1 workflow DAG contract (typed def + validator + step-key selectors + JCS hash).
- group3: `667677d` W2 hylla-audit crate (audit.db third db: promote/query/retention-gc, no
  clock/random in-crate); `67d9c36` P2 hylla-config pdf_gate cap keys (provenance, fail-loud).

**RESUME METHOD (for the finishing agent):** dispatch wave-2 in SMALL DISJOINT-CRATE GROUPS via
the Workflow tool, proof ∥ fable-falsification per unit, commit on green, run `cargo xtask ci`
after each group. **DL-23 HARD RULE: units that change a PORT trait (Storage/LLM/parser) or a leaf
model type (hylla-model NodeCore/Edge) run SERIAL and MUST update every implementor (compiler-
enumerated, real impls not `todo!()` — a zeros-default is a silent-wrong cap).** Only disjoint
non-port crates parallelize in one worktree; else use isolation:worktree. Suggested next order:
(1) FE lane — the dogfood long pole (FE1 GraphView wiring the sigma.js spike @ lane-fe-terax
`79f6f6c` to graph_head/graph_view; needs a live devserver for Playwright) + T4 trust dialog;
(2) workflow engine — rquickjs hooks → W3 executor → W4 fusion → W7 audit agent (uses W2's
audit.db) → W9 spawn; (3) weights Wt1 (SERIAL, PORT change) → Wt3/Wt4; (4) Sk1 rename (atomic,
FIRST of MCP-name work); (5) Track S S1 (bage cross-repo) → S2-S4; (6) GDD G-units + V3b; (7)
wave-4 e2e hardening.

**DEFERRED tasks:** #10 V3b hylla_gdd_commit MCP tool (promote_working landed, needs Storage handle
on HyllaServer) · #11 W1b (workflow_defs settings.db persistence + schemars) · #12 wire hylla-doc
gate to config caps + W2 NIT fixes. Push NOT done (consent-gated — main is the whole session ahead
of origin).

## 1. SESSION RULINGS — ALL of them (nothing forgotten). Each has a memory entry.

- **D1 Convergence order.** Merge to green main FIRST; methodical MVP close-out from main after;
  joint e2e battle-test last. Don't over-parallelize past the merge. [[dogfood-first-directive]]
- **D2 Graph rendering.** NEVER port the old Solid graph UI (it was bad). Build a PROPER,
  beautiful, visually navigable **WebGL-grade knowledge-graph** at real corpus scale (thousands of
  nodes). Evaluate real React/WebGL graph stacks; a plan that ports GraphCanvas.tsx/layout.ts is
  wrong on arrival. [[graph-rendering-ruling]]
- **D3 Dogfood-first.** Finish a fully WORKING app first; refine/harden AFTER (ideally by
  dogfooding Hylla on itself). Merge ambiguities = make the most reasonable call toward working +
  NOTE it + save a memory, NEVER block. Docs-vs-plan CONTRADICTIONS = ASK dev. graphify = the
  capability benchmark to meet/beat. [[dogfood-first-directive]]
- **D4 No grand claims / scientific rigor.** All outward docs/marketing/comms = paper posture:
  only what we've DONE, reproducible methodology, acknowledged gaps, open collaboration. GDD
  harness-drift caveat (as Claude Code etc. change, the methodology may break; harnesses should/may
  adopt it). **ALWAYS record methodology + data** for TRUE, reproducible metrics — core to GDD's
  point; wire a method+data record artifact into e2e/battle-test workflows. Full docs-overpromise
  audit = DEFERRED open question (revisit near release). PENDING doc task: comms-principles +
  reproducible-metrics clause into HYLLA.md + CONTRIBUTING.md (task #9).
  [[no-grand-claims-scientific-rigor]]
- **D5 Trust boundary — STATIC ANALYSIS ONLY.** Hylla NEVER executes ingested/untrusted code
  (trusted or not) at MVP. TRUSTED = the user's OWN repo (GDD/ingest — their code/config/machine).
  UNTRUSTED = deps/arbitrary repos → static-READ only, behind a trust-approval gate (dev+orch,
  user MUST approve). Trust gate solves the INTENDED-EXECUTION class (git config helpers/hooks/
  filters, build scripts) but NOT the MEMORY-UNSAFE-PARSER class (pdfium). Running code for
  sandbox/red-team = ROADMAP (RM19). [[trust-boundary-static-analysis]]
- **D6 Hylla = a GDD IDE for LLMs.** bage's LSP-spawn + formatter-spawn + lang-vetting are CORE
  FEATURES Hylla MUST call (diagnostics/hover/defn/refs/completion/rename + formatting) — NOT
  attack surface to strip. Safe because they run on TRUSTED code ONLY, gated by EXPLICIT trust
  marking (dev+orch). The gate ENABLES tooling on trusted code; you never GDD an untrusted repo.
  (This RETRACTS the earlier "Hylla never calls bage exec" framing.)
  [[trust-boundary-static-analysis]] [[bage-gdd-ide-gap]]
- **D7 git-config-exec RCE — RESOLVED via gitoxide (Option A).** The old subprocess `git status`
  honored a hostile repo-local `.git/config` `core.fsmonitor` / `.gitattributes` filter → arbitrary
  code exec on an untrusted repo. FIXED by swapping `hylla-ingest/src/git.rs` to pure-Rust `gix`
  (`Options::isolated()` + repo-local-config rejection → NEVER shells out to a config helper; kills
  the whole class by construction). **This REVERSES flag ruling F2** (see §5). Falsifier-proven
  (fsmonitor/hooks/pager/filter attacks = zero markers; correctness held on octopus/criss-cross/
  detached/packed-refs/shallow/bare/submodule). **gix binary cost MEASURED = ~19 KiB** (miniz_oxide
  16.2K + gix_filter 2.5K + gix_odb 92B; all other ~46 gix crates dead-code-eliminated). The +79
  Cargo.lock crates are a BUILD-TIME/supply-chain cost, NOT binary size. [[git-config-exec-finding]]
- **D8 Roadmap adds (committed) + SPEC codification.** DEFERRED.md RM19 (code-exec sandbox/
  red-team) · RM20 (trust-gate feature) · RM21 (untrusted-repo safe reader) · RM22 (native-parser
  sandbox). **SPEC §12.24** codifies pdfium→WASM under wasmtime (NO Docker per dev pref; fallback =
  subprocess+OS-sandbox), with the PROOF obligation: hostile-PDF corpus all contained +
  `cargo-fuzz` N-million-iters zero-escape, corpus-hash+seeds+iters recorded. Keep pdfium fidelity
  (PDF parsing matters to the org). [[git-config-exec-finding]] [[trust-boundary-static-analysis]]
- **D9 Contradiction fixes committed on main.** C1: the 4 `ta-fe-*` personas retargeted
  SolidJS→React 19 terax fork (`80c9cde`). C2: `release.yml` tauri paths `ui/`→`app/` (`b9b842b`).
- **D10 bage GDD-IDE capability gap (evidence-audited).** bage HAS: syntax-diagnostics, outline/
  document-symbols, semantic rename, pull-diagnostics, full-file format+lint gate, region anchors
  (xxHash64 byte-identical), WAL/atomic, 20 grammars. bage MISSING (must-have for the IDE-for-LLMs
  vision, bage-side upstream adds — we own bage): hover/type-info, go-to-definition + find-
  references, PERSISTENT LSP lifecycle (today spawns+kills per call), range-formatting; plus a
  Hylla-side type-check/build-vet gate (trusted-only). The plan's GDD leg under-specs the LSP
  read-side; SPEC should add that contract. [[bage-gdd-ide-gap]]
- **D11 bage UNKNOWN (surface to dev).** bage Session COMMITS syntactically-broken code (no
  parse-floor at the EDIT leg, unlike create_file). Reingest side is fail-safe (ScopeLost→CLOSE,
  never phantom-refresh — no Hylla corruption), but whether the edit leg should parse-gate is a
  bage-policy question. We own bage. [[bage-gdd-ide-gap]]

## 2. Track V L1 — CLOSED (lane/core-remediation, clean @ `c6c6edd`)

Dependency-leveled: V1a → L1(V1b∥V1c∥V1d∥V5) → **L2(V2∥V6) → L3(V3∥V4∥V7)** → recommit → merge.
**L1 is done + committed + independently gate-verified (414 tests pass on the L1 crates, clippy
clean; orch re-ran the gates, and audited the tool streams — probe tests exist by name, no
`#[ignore]`, no stub asserts, `git.rs` has ZERO subprocess / 35 `gix::` uses).**

```toon
l1_commits[6]{sha,unit,what}:
  8ea4f44,V1a,"Version→Snapshot rename + scaled band constructors (prior session, verified)"
  f2fbeb4,V1b,"semver-bitpack release Version + snapshot promote negative-band lock (112/112)"
  fc8ef04,V1d,"write-once snapshot↔version mapping table + storage contract lock (F4)"
  3f5bf85,ripple,"mcp StorageAdapter delegates the two new snapshot-version trait methods"
  2c4b2e0,V1c,"git subprocess → gitoxide; no code exec by construction (D7, F2 REVERSED); proof+fable-falsify PASS"
  c6c6edd,V5,"reingest closes deleted/kind-changed/ambiguous edit targets loud-safe; proof+21-probe-fable-falsify PASS"
```

L2/L3 = NOT started. V2 = GDD scaled working states (hylla-gdd; F1 SCALE, F5 working-band). V6 =
CLI snapshot default (kill unix-timestamp → ingest-count; F9 `--release-version`/`--release-label`;
F11 allow_dirty no mapping row). V3 = `hylla_gdd_commit` MCP tool (F6 promote_working, F7 repo_root
tool param). V4 = typed query predicates (F12 range→snapshot resolution at MCP layer). V7 = ingest
reconcile + dirty-tree guard.

## 3. Worktrees (`git worktree list` — VERIFIED present 2026-07-13)

```toon
worktrees[6]{path,branch,head,state}:
  ~/Developer/hylla/hylla/,"(bare)","—","orchestration root, no working tree"
  ~/Developer/hylla/hylla/main/,main,"1543e89","this session's doc/ruling commits; DIRTY only = this handoff + DISCUSSIONS.md (untracked). ahead of origin (unpushed, consent-gated)"
  ~/Developer/hylla/hylla/lane-core/,lane/core-remediation,"c6c6edd","CLEAN; Track V L1 DONE + verified; L2/L3 pending"
  ~/Developer/hylla/hylla/lane-persistence/,lane/persistence,"7987920","COMPLETE, clean (xtask ci green 92.33% last orch-verified prior session — RE-VERIFY before merge)"
  ~/Developer/hylla/hylla/lane-harness/,lane/harness,"9a78f30","COMPLETE, clean (93.02% prior — RE-VERIFY before merge)"
  ~/Developer/hylla/hylla/lane-fe-terax/,lane/fe-terax,"b2c3507","terax vendor+wire green; panes + WebGL graph render (D2) pending"
```

`main` this session: `80c9cde` (fe personas React19), `b9b842b` (release.yml app/ paths), `a08f2ca`
(roadmap RM19-22), `f909ee0` (RM22 concretize), `1543e89` (SPEC §12.24 pdfium-WASM). `DISCUSSIONS.md`
(untracked) holds the full investigation findings + the C1-C8 contradiction list.

## 4. Immediate next actions (in order) — STOP-BEFORE-MERGE

1. **Track V L2** workflow: V2 (hylla-gdd scaled working states) ∥ V6 (hylla-cli snapshot default),
   each with proof + fable-falsification. Commit on green.
2. **Track V L3** workflow: V3 (`hylla_gdd_commit`) ∥ V4 (typed predicates) ∥ V7 (reconcile+dirty
   guard). V3 falsification = fable (MCP/storage contract RISKY). Commit on green.
3. **lane-core close (task #7):** full `cargo xtask ci` (PATH="$HOME/.cargo/bin:$PATH"; 70% floor +
   contract suite + size budget — note gix ~19KiB is within budget) → clean tree → `/graphify .
   --update` lane-core.
4. **STOP → HANDOFF → dev go.** (Per D1: no merge without a handoff + dev consent.)
5. **4-lane merge (task #8):** core→persistence→harness→fe-terax. Merge TODOs: root Cargo.toml
   dep-union — **now also `gix = 0.85.0` (default-features=false, features=[revision,status,sha1])
   in hylla-ingest** — plus dirs 6.0.0, tokio-util 0.7.18, url 2.5.8, lagom-core git-tag v0.1.0,
   hylla-concept dev-dep of hylla-search; **swap old Solid `app/` for the fe-terax fork**; U7
   app-shell fix (deleted IngestRunId/IngestStatus + `Version`→`Snapshot`). Integration `xtask ci`
   green on main → push (authorized AFTER merge green, per prior `eaf824a` ruling).
6. Then methodical MVP close-out from main + joint e2e battle-test.

Live TaskList: #5 L2, #6 L3, #7 lane-core close, #8 merge, #9 comms-clause doc, #10
gix-facade-size-hygiene (OPTIONAL, ~19KiB — not merge-blocking).

## 5. Flag rulings F1–F13 (durable; **F2 REVERSED — see D7**)

F1 SCALE = `1_000_000` (pub const in hylla-model; working seq 1..SCALE fail-loud; committed band
N ≤ i64::MAX/SCALE). **F2 ~~git = std::process::Command subprocess + env_clear~~ REVERSED
2026-07-13 (D7): git = pure-Rust `gix` (gitoxide), NO subprocess — `Options::isolated()` +
repo-local-config rejection; the never-run-untrusted-code invariant is structural. The old
subprocess/env_clear approach is superseded (committed `2c4b2e0`).** F3 ordinal converter home =
hylla-ingest/src/git.rs (NOT hylla-config). F4 mapping table `snapshot_versions(artifact_id,branch,
snapshot PK; version INTEGER NULL, label TEXT NULL, git_hash TEXT NULL)`, re-record same key =
typed reject. F5 Phase A working-band on live rows (no G6 shadow): first edit CLOSES committed row
at working(N,1) + inserts ONE working row; hylla_gdd_commit re-stamps to (N+1)*SCALE;
abandon/ingest-reconcile deletes working rows + RE-OPENS pre-session windows. F6
`Storage::promote_working` = ratified third write entrypoint (ChangeSet stays only GENERAL write
unit). F7 hylla_gdd_commit repo_root = explicit lagom-pinnable TOOL PARAM. F8 NO migration of
existing dev dbs (re-ingest; pre-MVP). F9 CLI `--version`→`--release-version`/`--release-label`.
F10 concept CONCEPT_VERSION/ANALOGY_VERSION → Snapshot::committed(1). F11 allow_dirty ingest writes
NO mapping row. F12 version/git-hash-range→snapshot-bounds resolution at MCP layer (storage stays
snapshot-domain). F13 contained-arm discriminator = full-chain equality when container set fully
tracked; subsequence only for genuine partial ingest (V5 shipped this + ambiguity fail-loud +
delete-detection).

## 6. bage items (we OWN bage — fix upstream, don't work around)

- **GDD-IDE gap (D10):** upstream adds — hover, go-to-def, find-refs, persistent/pooled LSP
  lifecycle, range-format. Hylla-side: type-check/build-vet gate (trusted-only, harness-adjacent).
- **Parse-floor-at-edit-leg (D11):** decide whether bage Session should reject
  syntactically-broken commits (reingest already fail-safe).
- **Track S tier-2 node contract (Sk-adjacent, prior ruling):** extend bage node contract with
  resource-site nodes (Allocation/ResourceAcquisition/Release/Spawn/lock).
- Optional bage `[features]` gate for lsp/format = hygiene for OTHER parser-only consumers; Hylla
  itself WANTS them on (D6).

## 7. Docs need updating / known contradictions

- **PENDING doc batch (orch, doc-only):** (a) comms-principles + reproducible-metrics clause →
  HYLLA.md + CONTRIBUTING.md (task #9); (b) codify the STATIC-ANALYSIS-ONLY / never-run-untrusted-
  code invariant + trust boundary + GDD-IDE-for-LLMs into SPEC §1.1.x + HYLLA.md §1; (c) record the
  F2 reversal in SPEC/HYLLA.md.
- **Sk1 not executed:** SPEC (§6.13/§7) + code still say `debrief`/`hylla_debrief_*`; atomic
  rename sweep pending. NOTE: `main/HYLLA.md` already says "Skill = graph-pull/graph-nav primitive"
  but LANE HYLLA.md/SPEC copies are PRE-RULING (still "debrief") — C6, resolves at merge.
- **Track S unbuilt:** tier-2 static substrate spec'd (§6.2/§6.7.8), not in code; dev leans in-MVP
  wave-2 (it's "the point of Hylla for code").
- **Stale Go-era SPEC residue:** `SPEC.md §~2108-2111` (Wails/Astro-Solid/Capacitor/mobile/
  Tillsyn-as-app) + `SPEC.md:1474` `go-pdfium` (we use pdfium-render/Rust) — cleanup pass.
- **Fabricated contacts:** `‹CONTACT-ADDRESS-TBD›` in SECURITY.md/CODE_OF_CONDUCT.md — dev sets real
  routable addresses before any public release.
- **`docs/RUST_REWRITE_EVALUATION.md`** = archival Go-era eval; leave its quotes as historical.

## 8. Open questions for dev

OQ8 (consumer-driven vs hylla-driven enrichment spawn — reconcile at workflow-engine planning) ·
Track S MVP-timing confirm · real contact addresses · bage parse-floor-at-edit-leg (D11) decision ·
whether to start a PARALLEL fe-terax graph-rendering orch now (D2 is the dogfood long pole; zero
conflict with Track V's crates) or hold to converge-first · gix-facade size hygiene (task #10,
~19KiB — likely skip).

## 9. Prior-session context (committed history — DO NOT redo)

Versioning/GDD rulings R-A..R-K (three-tier temporal model: Snapshot=ingest-count scaled i64,
Version=release identity i64, hylla_gdd_commit promotion, typed predicates, ArtifactRef+lagom
pinning, universal crash recovery) — `979924f`/`eaf824a`/`ab9e9df`/`475a2b0`/`19fdf3d`. debrief→
skill RENAME ratified (Sk1 sweep pending) + Track S added — `3492eff`. "security"-as-product
framing purged (KEPT SECURITY.md/CONTRIBUTING.md convention files) + fabricated contacts →
placeholders — `00f60b8`. OQ7 audit.db retention = 30d default (settable). 4-lane merge
PRE-AUTHORIZED contingent on Track V recommit + all-green integration ci; push after merge green.

## 10. Env / process notes

- Homebrew rust shadows rustup → `xtask ci` "llvm-tools-preview not found"; prefix `PATH="$HOME/
  .cargo/bin:$PATH"`. · Bare-root persona registry needs `.claude/agents` symlink (exists). · RTK
  proxy masks tokens in shell grep output — verify exact bytes via Read/Python. · Subagent
  StructuredOutput stub failures — check for placeholder values + re-dispatch. · ALWAYS audit the
  tool-call stream before trusting a verdict (orch re-ran gates this session — 414 pass). · Single-
  line Bash only; no wall-clock estimates. · Ephemeral (GONE next session): scratchpad + task-output
  files. Durable = committed code + docs + git log + memory + workflow journals under
  `~/.claude/projects/<enc>/subagents/workflows/`.
- Unpushed: main ahead of origin; 4 lane branches unmerged. Push consent = after merge green.
