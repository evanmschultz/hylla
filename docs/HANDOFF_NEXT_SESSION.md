# HANDOFF — next session (2026-07-20b · Group D · main = c4f358c · tree DIRTY: WF-1 uncommitted · resume = §0a)

## 0a. WF-1 (D2+D3) SESSION STATE — READ FIRST (supersedes §0b sequencing)

**HEAD = c4f358c** (docs only). **Tree is DIRTY: WF-1 D2+D3 built but UNCOMMITTED** — 21 files,
+2126/-78. **DO NOT `git reset`/`checkout`/`stash`** — recover per §3b (work is in the tree).
`git diff --stat` files: hylla-model/{snapshot,node,edge,lib,scope}.rs · hylla-storage-libsql/
{advance,apply,reads,search}.rs · hylla-test-support/{src/contract.rs,tests/self_test.rs} ·
hylla-concept/{src/handlers/submit.rs,tests/handlers_libsql.rs} · hylla-fe-api/src/api.rs ·
hylla-gdd/src/reingest.rs · hylla-mcp/src/{lib,registry}.rs + tools/{gdd,concepts,ingest,shadow}.rs.

**WHAT LANDED (in-tree, not committed):**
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
  14 new gdd tests; builder-run `-p hylla-mcp -p hylla-gdd` = 325 passed (1 pre-existing pdfium
  env-timeout, no D3 surface); hylla-gdd 66/66.

**GATES (this session):**
- `cargo check --workspace --all-features` = **exit 0** (verified — compile green, no API break).
- **Authoritative `nextest --all-features` STILL OWED** — THROTTLE-BLOCKED (DL-80 bg-QoS): every
  foreground cargo run >~540s was moved to background by the tool → bg_nice → cascade of false
  90s TIMEOUTs (trivial tests like `most_specific_layer_wins` "timing out"). NO real test
  failures observed; the noise is 100% throttle. **NEXT SESSION: run the full suite unthrottled**
  (see §6b recipe) BEFORE trusting green.
- **`cargo fmt --all -- --check` = FAILS (exit 1)** — gdd.rs:31/37 (import order), :159 (error
  attr), :559 (method call). `cargo fmt --all` is step 1 before any commit.

**ADVERSARIAL COVERAGE (this session) — and a LESSON:**
- proof-QA (opus) PASS both D2+D3 (acceptance byte-verified).
- **fable OUT OF CREDITS** — both fable falsifiers died ("out of usage credits / Fable 5").
  Backfilled with **opus falsification** → PASS both (every hypothesis refuted w/ byte evidence).
- **sol xhigh lens (codex, USER ACCOUNT auth — not api_key) = THE value-add.** It caught what
  BOTH opus passes MISSED (fmt + MAJOR-1..4 below). **LESSON (load-bearing): the sol lens is
  NOT optional on RISKY GDD/storage/model units — opus-vs-opus adversarial has a blind spot sol
  fills. Never skip it.** Dev: fable credits exhausted → `/usage-credits` or keep falsification
  on opus+sol until refilled.

**SOL FINDINGS (byte-verified — MUST address before commit/push):**
- **NIT-fmt → FIX**: `cargo fmt --all` (above). Also opus-falsifier doc-NIT: node.rs AF8
  non-injectivity example STRING imprecise (property real, example wrong) — fix same pass.
- **MAJOR-4 ArtifactRef bypass → FIX (D2's OWN CLASS)**: artifact.rs:23-29 pub fields + derive
  Deserialize bypass `ArtifactRef::new`'s EmptyArtifactId/EmptyBranch guard (:45-49); AF8
  (node.rs:280) checks only the rendered prefix → `ArtifactRef{artifact_id:"",branch:"main"}`
  with id `@main/x` PASSES `Node::validate` + apply/apply_cas, persisting an empty-artifact-id
  foundation key. Fix-the-CLASS with the SnapshotWindow fix: add `ArtifactRef::validate()`
  (non-empty) + wire into the write path (Scope-level, called from NodeCore::validate AND
  Edge::validate); test empty-field struct-literal + serde REJECTED through apply() (both
  backends). This is the D2 mandate's blind spot — in-scope, small.
- **MAJOR-3 trust NOT target-binding → DEFER to D4/G14-C**: gdd.rs run_* (:1000/1065/1159/1246)
  trust-gate `params.repo_path` ONLY; `artifact_id`/`branch` resolved INDEPENDENTLY (:1001) —
  trust `/repos/A` + `artifact_id:"untrusted/B"` writes under B. Target-binding authority IS
  D4/G14-C's job; lagom pins `artifact_id` as a FIXED tool arg for internal agents (mitigates
  arbitrary-target in real deploy). Add honest doc-comment at the gate sites + a DEFERRED note;
  D4 must bind trust decision ↔ resolved (artifact,branch), not just repo_path.
- **MAJOR-1 update_metadata region_hash CAS window → DEFER (AF7(f), doc)**: gdd.rs:1266 located
  nodes anchor on `region_hash` only (substrate advance.rs:448 same); a concurrent
  same-`version_start` apply changing name/content/locator while KEEPING region_hash passes the
  CAS → silent clobber (makes documented AF7(f) window live). Mint-only MVP — add AF row + doc.
- **MAJOR-2 add_edge endpoint TOCTOU → DEFER (AF, doc)**: gdd.rs:1081 endpoints `get_node`-
  grounded OUTSIDE the EdgeOpen txn; edge-open gate queries only edge history (advance.rs:937),
  no endpoint FK (schema.rs:88) — concurrent `Close(B)` between grounding + EdgeOpen → dangling
  edge returned as success. Add AF row + doc; "absent endpoints always fail loud" is false under
  concurrency.

**NEXT-SESSION WF-1 CLOSEOUT SEQUENCE (do in order):**
1. `cargo fmt --all` (+ fix node.rs AF8 example-string doc NIT).
2. FIX MAJOR-4 (ArtifactRef write-path validate, fix-the-class) + locking test both backends.
3. Doc-comment MAJOR-1/2/3 as honest known-limitations at the cited sites; add DEFERRED rows
   AF7(f)-metadata-CAS, add-edge-endpoint-TOCTOU; route MAJOR-3 into the D4 brief.
4. Re-gate UNTHROTTLED (§6b): `cargo fmt --check` + `clippy --all-targets --all-features -D
   warnings` + full `nextest --all-features` green.
5. Commit D2 then D3 (selective-staged, conventional subject-only). Refresh graphify.
6. Push per green group; watch GitHub CI to green (pin run id vs pushed sha, both jobs).
7. Then WF-2 (D4 — and D4 ABSORBS MAJOR-3 target-binding).

## 0a-ROADMAP. FULL WORKFLOW PLAN + STOPPING POINTS (ratified this session)

~8 workflows. Group D = sequential critical chain (shared gdd.rs/storage bands); Groups E/F
have parallel lanes. RISKY storage/GDD/MCP-contract/concurrency/edge-fab units = opus build /
**fable** falsification + **sol xhigh lens** + executed probe harness (fable OOC → opus backfill
until refilled; sol is MANDATORY). graphify refreshed after EVERY commit; workspace
`nextest --all-features` (UNTHROTTLED, §6b) before EVERY push; orchestrator-only git.

```toon
workflows[8]{wf,units,parallelism,tier,stop}:
  WF-1,"D2 (AF8 window/scope) ∥ D3 (4 graph_edit legs + reingest rider)","D2/D3 disjoint files; build SERIALIZED (concurrent-cargo ban)","RISKY: opus build / opus-falsify(fable OOC) / sol","BUILT-uncommitted; sol fixes owed (§0a); push-per-green after fixes"
  WF-2,"D4 (G14-C write authority; ABSORBS sol MAJOR-3 target-binding) → D5 (hylla_gdd_commit + head-band unify prereq)","SEQUENTIAL (shared gdd.rs:697 band source)","RISKY: opus/sol/probe","push (GDD commit path live)"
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
- **Tiers (DL-42)**: builders=opus; falsification=fable + sol lens + probe harness on RISKY
  (storage/GDD/MCP contract/concurrency/edge-fabrication surfaces), opus on routine; proof=opus;
  planning=fable. No sonnet/haiku except trivia.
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
