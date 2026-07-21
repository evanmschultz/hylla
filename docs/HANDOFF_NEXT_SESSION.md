# HANDOFF — next session (2026-07-21 · PAUSED mid-WF-2 · D4+D5a COMMITTED · resume = §0a)

## 0a. PAUSE STATE 2026-07-21 — READ FIRST (supersedes §0b sequencing)

**COMMITTED + (to be) PUSHED**: WF-1 complete (`d2ab7b3`+`2ee44db`+`b6121cb`, CI green) ·
WF-2 partial: `f602962` (storage: D5a promote advances latest_version in same txn) +
`3f0e632` (mcp,settings: D4 write authority gate + TOFU trust target binding) + docs
commit after this. All gates green at commit: fmt · workspace clippy -D warnings · full
workspace nextest --all-features 1972/1972 unthrottled (§6b). Verify `git status -sb` +
`gh run list --json headSha,conclusion` (pin run to sha) on resume.

**WF-2 REMAINING (next session's first work, in order):**
1. **ORCH-only dep add**: hylla-mcp Cargo.toml → `gix` workspace-pinned 0.85.0,
   default-features=false, features = revision,status,sha1,**tree-editor,index**. gix
   commit-leg capability VERIFIED CAPABLE (DEPENDENCIES.md tail entry: commit_as headless
   w/ explicit SignatureRef — NEVER `commit()` (reads gitconfig); write_blob + edit_tree +
   index_from_tree; Options::isolated() does NOT block writes; full API sketch in that
   entry).
2. **D5b `hylla_gdd_commit`** (RISKY: opus build / fable falsify / sol HIGH / probe): G13/
   DL-60 fork-3, ratified DL-82: gix-commit-FIRST then promote_working (hash dependency);
   staging = session-touched paths only + typed dirty reject + allow_dirty; orphan-commit-
   after-promote-failure = typed error carrying hash + retry (write-once mapping =
   idempotence); signature from config fail-loud unset; registry row + WgS authority class
   + parity + generated docs; output surfaces PromoteReport verbatim (rows_promoted,
   residue_deleted, restamped_closes, other_working_bands — NO SILENT CAPS). D5a landed →
   head-band brick DEAD (post-promote next_working mints clean, test-locked).
3. **D-INT session-lifecycle lock**: one integration test crossing D4+D5 — bound spawn
   (authority+identity+trust) read→graph_edit create+edit→hylla_gdd_commit→SECOND session
   band N+2→second commit; time-travel reads at committed(N)/(N+1) intact; cross-artifact/
   no-identity/untrusted-target refusals mid-session + pre-commit; zero SessionBandMismatch.
4. Sol HIGH on the D5b/D-INT diff → §6b gates → commit → graphify refresh → push → CI.
   **Then**: WF-3 (task #3) · WF-6/7 unblock (Group F, no GDD touch) · WF-5 adapter build
   (codex #24135 FIXED on 0.144.6 — DL-83 lists the 4 adapter gates: MCP tool-exec approval
   policy, lazy tool_search, MCP cold-start timeout, auth.json spawn-time lifecycle).

**WHAT LANDED IN WF-2 SO FAR (committed; QA trail = DL-82/84):**
- **D4a**: `enforce_write_authority` (hylla-mcp authority_gate.rs) — pure gate, bound spawn
  must match (artifact_id,branch); hollow/absent identity = typed WriteIdentityRequired
  (`ShadowSessionIdentity::is_hollow`); unbound = pass-through.
- **D4b**: gate wired FIRST into all GDD write legs (4 file + 4 mode-2) AND shadow legs;
  enum-exhaustive no-wildcard leg tags (GraphEditLegTag/GraphMetaLegTag/GddWriteLeg::all —
  new leg = compile-loud, replaced the hand-list); zero-mutation-on-reject matrix tests.
  shadow_copy dest gate = namespace containment (pin.branch OR shadow/* allowed, else
  BranchMismatch; cross-shadow-session clobber = D7 residual, doc-noted).
- **D4c** (AF22/sol MAJOR-3 CLOSED): trusted_paths + nullable artifact_id (versioned
  migration, NFC/DL-14 preserved); TOFU = **reserve-CAS-BEFORE-write** (DL-84 amended
  DL-82: gate returns TofuPlan; reserve after validation before first durable write;
  CAS-loser typed-rejected PRE-mutation; every post-reserve failure path releases via
  settle_reservations, clobber-safe `SET artifact_id=NULL WHERE artifact_id=?ours`; crash
  residue = stale pin, recoverable via explicit trust_bind); corpus sentinel binding-EXEMPT;
  explicit trust_bind op.
- **D5a**: promote_working advances artifacts.latest_version to committed(N+1) inside the
  SAME IMMEDIATE txn (monotone band-CASE, last write before commit — atomicity by
  construction, honestly documented per DL-84 S4); SessionBandMismatch brick dead
  (MCP-layer test); contract cases both backends (double capability-skips LOUDLY —
  working-band-in-double = deliberate non-goal).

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

**CLOSEOUT AUDIT TRAIL (2026-07-20b/c sessions, DL-81):**
- 9-agent byte-audit of prior handoff: all done-claims done-right, all not-done absent;
  "14 gdd tests"=13; sol MAJOR-1 REFUTED (AF21).
- WF1-C1 (opus build / opus proof / fable falsify / sol HIGH): MAJOR-4 ArtifactRef::validate
  wired Node/Edge::validate; fable caught port-entry bypass → C2 covered promote_working/
  record_snapshot_version/upsert_artifact/advance_artifact_latest_version/delete_artifact/
  reconcile/abandon (both adapters + contract cases); fable caught K2 CAS-order lock loss →
  C3 restored veracity_write_backend_scope_precedes_cas case + EmptyBranch arm + ghost-loop
  clippy fix. C3 builder died on StructuredOutput cap — recovered from tree per §3b, gates
  re-run by orch.
- sol r2 (HIGH, 6 findings): S3 CONFIRMED (add_edge same-scope constraint documented,
  NodeNotFound names searched scope; per-endpoint = AF24) · S6 CONFIRMED (remove_edge tuple
  validated BEFORE storage read, single-sourced EdgeFamily::validate_relation_kind) · S4/S5
  hardening (Close arm require_artifact_scope + ArtifactRef::validate; trait-default
  reconcile validates) · S1 routed D4/G14-C (edge-relation-kind authority; scope.rs doc
  fixed) · S2 = ratified DL-70 r5 tradeoff (AF23 convergence question). Sol telemetry this
  wave: r1 4 MAJOR+fmt → 3 confirmed/1 refuted; r2 6 findings → 2 confirmed/3 partial-
  hardening/1 intentional. Byte-verify-every-sol-finding HELD both rounds.

**WHAT LANDED (committed):**
- **D2** (hylla-model AF8 + SnapshotWindow write-path + committedness). Fork resolved (b):
  `SnapshotWindow::validate()` wired into `ChangeSet::validate` (rides apply + apply_cas), pub
  fields kept, `close()` guard kept; NEW `ModelError::NegativeSnapshot`. AF8 = NODES-only in
  `NodeCore::validate` (`/`-boundary prefix vs scope; edges excluded by design, documented);
  `corpus_concept_namespace()` MOVED hylla-concept→hylla-model/src/scope.rs + `pub use`
  re-export (U2 preserved). Committedness single-sourced: `Snapshot::seq()`/`is_committed()`
  (one modulo), swept ~15 inline sites; `is_gdd_working_band` (apply.rs) LEFT (legacy-band-0).
  New port contract cases assert zero-write on both real-libsql + InMemory double.
- **D3** (4 mode-2 `hylla_graph_edit_*` legs + reingest rider). Rider DONE: reingest.rs 4 test
  sites `op.id()`→`op.identity()==WorkingSetOpIdentity::Node(..)` (import test-scoped).
  Legs routed (planned:true→false, registry.rs) + real `#[tool]` handlers in tools/gdd.rs
  (+1331): add_node→WorkingOpen (locator:None), add_edge→WorkingEdgeOpen, remove_edge→
  WorkingEdgeClose (mint-only; committed-edge = typed CommittedClose reject), update_metadata→
  content_hash Advance (dual-role CAS). `resolve_meta_scope` rides corpus sentinel (U2, never
  literal). Parity test (lib.rs:651) updated — ghost list = `[hylla_shadow_delete]` only.
  13 new gdd tests (audit-corrected — handoff said 14, byte-count = 13, all real);
  builder-run `-p hylla-mcp -p hylla-gdd` = 325 passed (1 pre-existing pdfium
  env-timeout, no D3 surface); hylla-gdd 66/66.

**GATES**: all green at commit time (see audit trail above). Fable credits REFILLED — fable
falsification ran all C2-C4 rounds; sol lens = load-bearing on RISKY units (never skip).

**SOL FINDING DISPOSITIONS (r1+r2, all closed/routed)**: MAJOR-4 FIXED (ArtifactRef class,
C1-C3) · MAJOR-3 → AF22/D4 (trust must bind resolved (artifact,branch), doc-comments landed) ·
MAJOR-2 → AF20 (endpoint TOCTOU, doc-comments landed) · MAJOR-1 REFUTED → AF21 · r2: S3 fixed
same-scope-documented (per-endpoint = AF24) · S6 fixed (tuple-validation-first) · S4/S5
hardened · S1 → D4 (edge-relation-kind authority) · S2 = AF23 (DL-70 r5 intentional).

## 0a-ROADMAP. FULL WORKFLOW PLAN + STOPPING POINTS (ratified this session)

~8 workflows. Group D = sequential critical chain (shared gdd.rs/storage bands); Groups E/F
have parallel lanes. RISKY units per DL-81: opus build / **fable** falsification + **sol HIGH
lens** + executed probe harness (sol MANDATORY). graphify refreshed after EVERY commit;
workspace `nextest --all-features` (UNTHROTTLED, §6b) before EVERY push; orchestrator-only git.

```toon
workflows[8]{wf,units,parallelism,tier,stop}:
  WF-1,"D2 ∥ D3 + fix rounds C1-C4","DONE 2026-07-20c","RISKY: opus/fable/sol","COMMITTED d2ab7b3+2ee44db; pushed; CI green"
  WF-2,"D4a/b/c + D5a DONE (f602962+3f0e632); REMAINING: gix dep add → D5b hylla_gdd_commit → D-INT lifecycle lock","sequential on gdd.rs","RISKY: opus/fable/sol HIGH/probe","PAUSED HERE 2026-07-21 — resume §0a steps 1-4"
  WF-3,"D6 residual (reads.rs:451 carve-out + AF17 adapter-clone) · L2 LSP/grammar refusal gate · D7/D8 worktree session · CR1-3 session stale-seq resume/abandon (bage WAL recover EXISTS)","D6/L2 serialize on gdd.rs; D7/D8/CR after","RISKY (concurrency): opus/sol/probe","push"
  WF-4,"G12a-d dogfood proof (agent w/ builtin Read/Edit/Write DENIED does read→edit→commit thru GDD MCP alone)","needs D3+D4+D5 + codex routing (WF-5)","milestone","MANDATORY STOP + MAJOR HANDOFF"
  WF-5,"Group E codex Option A (live #24135 on codex 0.144.6)","CONCURRENT w/ WF-1/2/3; feeds G12 codex routing","opus + sol consult","push"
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
- Luna e2e capstone needs codex SUBSCRIPTION auth live in the environment at Group F close
  (DL-41; auth.json seeding shipped W9-B).

## 4. FULL-DOGFOOD critical path

D3 → D4/G14-C → D5/G13 (hylla_gdd_commit) → G12 (+ codex routing). **G12 = THE proof**: an
agent with builtin Read/Edit/Write DENIED completes read→edit→commit through GDD MCP alone.

## 5. MISSING REAL E2E (honest gaps, carried)

- Full-repo structural self-ingest WORKS (DL-80: 179k nodes / 73k edges). Still missing: G12
  (Group D) · engine-literal live e2e (WG10) indirect · FE Playwright not at corpus scale
  (Group F) · B5 funnel residual (WG8) · AF1 fuzz unrun · no graph-op benchmarks.
- dogfood.db embeddings = 0 rows until E4 (Group F); vector search empty on dev corpus.
- XH2 py/ts/go golden POSITIVE rows SKIP-reported (module normalization partial — AF10);
  cfg-conditional imports emit Extracted pending bage ImportFact.conditional (AF11).
- Coverage floor last measured 2026-07-16 (`cargo xtask ci` 94.05%); re-run first thing or
  trust nightly coverage.yml.

## 6. RUN IT (works today)

```bash
cd /Users/evanschultz/Developer/hylla/hylla/main
# Full-repo self-ingest → dogfood corpus (DL-80; --allow-dirty when tree is dirty)
HYLLA_STORAGE__DB_PATH=.hylla/dogfood.db PATH="$HOME/.cargo/bin:$PATH" \
  cargo run -p hylla-cli -- --json ingest repo --artifact-id hylla --branch main .
PATH="$HOME/.cargo/bin:$PATH" cargo run -p hylla-workflow --example kanban_demo -- /tmp/wf-settings.db
PATH="$HOME/.cargo/bin:$PATH" cargo run -p hylla-fe-api --features devserver --bin devserver -- \
  --db .hylla/dogfood.db --settings-db /tmp/wf-settings.db  # binds 127.0.0.1:4952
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
