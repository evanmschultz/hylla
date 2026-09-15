# HANDOFF — current state only

> **THIS FILE HOLDS ONLY WHAT NOTHING ELSE HOLDS.** State that is derivable lives where it is derived:
> what exists and what calls what → `graphify query` then read the bytes (HYLLA.md §7) · what is
> planned, in flight or graded → the cascade records under `docs/cascades/` · what landed → `git log`.
> Ratified intent resolves by DL NUMBER in `docs/MVP_DECISIONS_LOG.md`; normative detail is `SPEC.md`;
> process is `docs/CASCADE_METHODOLOGY.md`; execution authority is `HYLLA.md`.
>
> **A fact copied into this file starts rotting the moment it is written**, and a stale copy tells
> agents that finished work is unbuilt. If you find yourself adding a status, a count, a line number
> or a test name here, it belongs in a record or in the code, not here.

## 0-START — READ FIRST

### What this session established, that no record carries

**THE CASCADE TOOLING HAD THREE DEFECTS THAT MANUFACTURED FALSE STATE.** All three are fixed with
firing tests, but anything you read from before 2026-09-10 may carry their effects:

1. **`supersede` rewrote history.** It repointed the `blocked_by` of nodes that were already
   `complete` onto a successor created later. Five droplets in cascade 38 that finished on 09-08/09-09
   behind a COMPLETE seal were made to look like a DL-212 barrier breach by a seal supersession on
   09-10. Both an orchestrator and a proof lens believed the tree over the timestamps. It also
   repointed QA twins off their own targets, closing a three-node cycle. **A terminal node's blocker
   chain is history, not scheduling** — that is the rule both fixes encode.
2. **`check_nodes.py` was unrunnable on large cascades** — 716,044 `scandir` calls in one
   un-memoized bare-basename walk, 130s on cascade 44, past the 120s ceiling a lens gave it. A gate
   that does not finish is a SILENT SKIP. Now ~4-24s.
3. **`brief.py` rendered the LENS's read-only clause to PLANNERS**, citing methodology §4.6 for a
   rule §4.6 does not state. §4.6 forbids a planner authoring its own QA NODES and nothing more. This
   is why planners returned prose and the orchestrator retyped it — an ungraded transcription layer
   in the opposite direction from the one `brief.py` exists to prevent.

**PLANNERS CREATE THEIR OWN RECORDS; THE ORCHESTRATOR NEVER TRANSCRIBES.** Twins now mint inside
`node.py create`, so a node and its two lenses are created by one call or by none. `node.py` must be
invoked by ABSOLUTE PATH — the relative spelling is refused by the gate, and a planner that hits that
denial reads it as "planners may not write records" and hands back an unapplied repair.

**MODEL POLICY lives in HYLLA.md §5 and nowhere else** (DL-306, DL-318, DL-329–DL-332). Read the role
table there before any dispatch.

**RECONCILE BEFORE ANY BUILDER WAVE.** Seven droplets dispatched in one session came back "already
built at HEAD". The deciding instrument is `git log -S '<symbol the acceptance requires>' -- <path>`,
not `reconcile.py`, which flags scope-touching commits and says so in its own docstring.

### STOP BEFORE YOU RESTART WORK — this is an instruction, not advice

**DO NOT resume dispatching on picking this file up.** The developer's standing requirement: work
out what is true, then STOP AND DISCUSS WITH HIM before any cascade restarts. The sequence he asked
for, in order:

1. **Derive state from the RECORDS and the DOCS, never from prose summaries** — including this file,
   which is a pointer, not an authority.
2. **Use AGENTS with graphify to CONFIRM** what the records claim, because a record's own objective is
   a claim and this session shipped three wrong answers by relaying claims as facts.
3. **Then talk to the developer** and agree that the plan is right before anything is dispatched.

**WHY THIS IS HERE.** Three times in one session the orchestrator escalated something to the developer
that was not real — a test-surface "vulnerability" that overstated its own boundary, an authority
escape that lagom already closes, and a node called STALE that was live. Each came from the same
habit: repeating a record's or an agent's claim without re-deriving it. A wrong escalation spends the
developer's attention on a decision that does not exist.

### CASCADES 00-30 ARE CLOSED (dev-ruled 2026-09-11) — do not revive, cite or re-audit them

Every open record in `docs/cascades/00-*` through `30-*` (1,084 records) is `status: failed` with
`outcome.verdict: "closed-by-developer"` and a `closed.prior_status` stamp. They were planned under a
cascade process since found contrary to the developer's design; their open and failed nodes reflect
that process, not missing work, and reviving them risks bringing back superseded premises or redoing
shipped work. **The developer holds the intent.** A closed node owns nothing. Three RULED obligations
lost their only record in the closure and need FRESH nodes built from the rulings below, never revived
from the old records: the `MD-4` short-`Duration` fix, the `EV-CASDRIFT`/`MD-27y` typed-error split,
and TOPOLOGICAL community detection (HYLLA §7's graphify-parity gate, formerly cascade 16).
Cascades 31-43 are held by the developer except 37, 38, 39 and 41, which are in triage on the
developer's ruling recorded on each root (PG, DG-v2, HD, GI); earlier close-or-keep audits:
`docs/evidence/OLD_CASCADE_AUDIT_G31*_2026-09-11.md`.

### CONCURRENT CASCADES MUST MERGE CLEAN (dev-ruled 2026-09-11) — `docs/CASCADE_METHODOLOGY.md` §2.1b

Each cascade builds in its own worktree, which is worthless if the branches conflict at merge. No seal
passes until `cross_cascade.py` over every live cascade is clean or each overlap is disposed as MERGE
ORDER, CEDED SEAM or FOLD. **Measured 2026-09-11: the live set carried 1,011 unordered cross-cascade
same-file droplet pairs and zero within-cascade pairs; 44 and 45 share 21 files, most of
`hylla-workflow`; `hylla-cli/src/cmd/workflow.rs` and `hylla-runtime/src/lib.rs` are touched by nearly
every live cascade.** That disposition is owed before any of them seals.

### Open decisions — the developer's, not the orchestrator's

None of the 2026-09-10 rulings below is re-opened; do not re-open one without a NEW dated ruling
naming what it supersedes.

### Rulings made this session

- **EV-3m — LAGOM ALREADY SOLVES THIS; it is not an open defect (dev-ruled 2026-09-10).** The
  orchestrator escalated it twice and framed it wrongly both times — first as a policy debate about
  reviewing work in progress, then as an unbounded authority escape. **Neither is the situation.**
  HYLLA §1 already states the boundary: *"the lagom seal plus pinned-argument policy: policies pin
  branch + snapshot/version bounds as FIXED TOOL ARGS, so agents structurally cannot read OR write
  other branches. Minting policies right IS the authority model."* The orchestrator and the user stand
  up a lagom-gated MCP where the agent cannot reach any other view of the graph; with the agent's
  settings minted correctly the arithmetic escape is not reachable, because the agent never supplies
  the pin at all. **The developer's point, recorded because it generalises:** this was a failure to
  look at our own tools and our own stated intent before escalating. Before raising any
  authority-boundary concern, check what lagom's pinned arguments already make unreachable.
  *Residual, and it is a policy-minting duty rather than a code defect:* the guarantee holds only
  where the shipped default policies actually pin the snapshot/branch args. That is worth CONFIRMING
  against the shipped default declaration — not worth a droplet against `VersionPin`'s parser. The
  roadmap "look in" capability stays WANTED and is the DECLARED case.
- **MD-27y / EV-CASDRIFT — DISTINCT ERROR TYPES AND/OR MESSAGE FIELDS ARE REQUIRED (dev-ruled
  2026-09-10).** One ruling, both nodes, because the verification pass proved they are the same defect
  family. **The reason is FLEXIBILITY, not tidiness:** the user and the orchestrator must be able to
  handle each case as they see fit, and **user-defined workflows require multiple distinguishable
  outcomes** to route on. A single shared error with prose inside collapses cases a declaration needs
  to tell apart, which is the same shape as compiling policy in. The developer also noted a
  simplification worth pursuing first: **Hylla should not save or merge unless git does, or unless
  something explicit does** — tightening that closes part of the gap, though not all of it.
- **`MD-4` — EMBEDDINGS FAIL LOUDLY; THE UNTIMED HOLE IS CLOSED, NOT DOCUMENTED AWAY (dev-ruled
  2026-09-10).** The orchestrator recommended stating an honest narrower guarantee and moving on. **The
  developer rejected that outright as diametrically opposed to fail-loud**, and he was right: the
  timeout exists so a hung provider surfaces instead of hanging, so an untimed embedder is a SILENT
  FAILURE — the worst case, not a soft edge. The rule now lives in HYLLA §1 beside EMBEDDINGS REQUIRED.
  **The fix is smaller than any option the orchestrator offered:** `BoundedEmbedder` is already a
  TYPE-LEVEL PROOF that `timeout` + `connect_timeout` were set (`crates/hylla-llm/src/bounded.rs:1-25`,
  ctor crate-private ON PURPOSE). `from_untimed_for_tests` (`:44`) punches a hole in that proof. Tests
  do not need NO timeout, they need a SHORT one — so the hatch takes a `Duration` and the proof becomes
  absolute, with no feature hole to reason about. **Bounded backoff with a user-declared ceiling and
  ordered fallback endpoints is ROADMAP** (`docs/DEFERRED.md`), and failing loudly now is precisely
  what makes that safe to add later: a system that stops at the boundary can grow a declared backoff
  in FRONT of the stop; one that degrades quietly has nowhere to put it.
- **BRANCH HYGIENE — a merged branch is TRASH and gets deleted (dev-ruled 2026-09-10).** Now in
  HYLLA §6. Each cascade gets its own branch; when it is done, MERGE then DELETE the branch and its
  worktree. The orchestrator recommended keeping the lanes "in case we want parallel work" and that
  reasoning was refused: **someone starting a new cascade cannot know what other open branches exist
  or what they were for**, so kept branches accumulate into a mess that misleads the next reader —
  which is exactly what the surviving `lane-a/b/c` did in this session. Minting a fresh branch costs
  two commands.
- **DL-316** — only SUBSTANCE blocks a seal; a record-shape gap is MAJOR, never BLOCKING.
- **DL-318, DL-329–DL-332** — the model policy (HYLLA.md §5); DL-332 supersedes DL-317.

### The premise audit, and why the first number was wrong

Cascades 09/17/29 were audited against ratified intent, then RE-AUDITED after the first brief was
found defective: it never told the auditors what 44-48 are currently building, so they could not see
that live work already covers old droplets. **89 escalations became 4.** Cascade 09 went 52 → 0, with
48 STALE — including the whole `TG-F27`-`TG-F33` family demanding universal closure over interpreters
and shell constructs, which contradicts DL-288's best-effort parser and the standing ruling that gate
bypasses are QUEUED DOGFOOD EXHIBITS rather than patched one spelling at a time.

**The lesson is about briefs, not auditors:** an agent judging old work needs to know what is being
built now, or it will escalate work that is already owned.

### THREE CLAIMS THE ORCHESTRATOR ASSERTED WITHOUT PROOF — now independently checked

Evidence: `docs/evidence/THREE_CLAIM_VERIFICATION_2026-09-10.md`. **Two of the three were wrong.**
The orchestrator had relayed a record's own prose and an audit's verdict as established fact.

1. **`MD-4` — PARTLY. "Structurally impossible to ship" is FALSE and must not be said again.**
   The default-build separation DOES hold and no declared production edge turns the feature on. But
   enabling the public LLM feature exposes `BoundedEmbedder::from_untimed_for_tests`
   (`crates/hylla-llm/src/bounded.rs:43`), whose body wraps any supplied embedder **without imposing a
   timeout**, and the runtime accepts that wrapper (`crates/hylla-ingest/src/embedding.rs:559`). That
   is a real build-time escape from the claimed timeout-construction guarantee. It is NOT evidence
   that a user can toggle it in a built application, nor that the shipped CLI uses it — release
   exposure was not empirically established, and cargo was deliberately not run.
   **Disposition: keep the supporting tests; do NOT close MD-4 on "structurally unreachable."** The
   fork this verification left open is CLOSED by the `MD-4` ruling above: the hatch takes a short
   `Duration` and the guarantee becomes absolute. This entry governs over
   `docs/evidence/MD_4_RULING_WITHDRAWN.md`. **The code is unchanged** — `from_untimed_for_tests` still takes no `Duration`
   (`crates/hylla-llm/src/bounded.rs`) — and the `MD-4` record was closed with cascade 17, so the ruled
   fix has NO owner yet (see "CASCADES 00-30 ARE CLOSED").
2. **`EV-CASDRIFT` — the DEFECT is live; the NODE is closed.** All three mis-scoped `CasDrift`
   producers remain in `crates/hylla-storage-libsql/src/` (`apply.rs`, `vector.rs`, `advance.rs`), and
   the variant still carries only `id` plus prose `detail`, so callers cannot tell an overlap refusal
   from a genuine compare-and-set drift without string-matching. Same defect family as `MD-27y`; the
   ruling above governs both. Both records were closed with cascades 17 and 29, so the ruling needs a
   fresh owner. Evidence: `docs/evidence/VERIFY_CLAIMS_2026-09-11.md`.
3. **Lanes — PARTLY.** Branch measurements confirmed; no unique commits and no retained-reflog
   commits outside main. `lane-a`'s one untracked test matches the committed evidence copy EXACTLY.
   That proves the one discovered file is preserved — it does NOT prove no other byte was lost, since
   expired/unreachable history and ignored lane artifacts were outside the check. The test is absent
   from main's runnable suite, which is correct while WA-0 is blocked on `DG-2d`.

## 1. WHAT MVP STILL OWES — the intent, and where it actually lives

**The cascade records do NOT yet track all of this, which is the reason this section exists.** Several
of these are half-covered by a live cascade and half not, and some have no record at all. Read the
authorities, not this list — it is a map of where to look, and every line of it is a claim to check.

The MVP bar is **Hylla dogfooding itself**, and the named parity gate is genuine TOPOLOGICAL community
detection (HYLLA §7's graphify exit condition), because graphify has communities and Hylla does not.

- **Prompt template functionality** — per node-TYPE × ACTION × PROFILE, no generic fallback, editable
  in the FE and through orch MCP, persisted in settings.db (HYLLA §1 *Prompts fully customizable*,
  DL-253). Cascade `47-summary-fidelity` touches the shipped BODIES; the SEEDING path is a known gap —
  `SF`'s own `unknowns` records that nothing seeds compiled defaults into `prompt_templates`.
- **Ingestion, and PARALLELISM within it** — bounded parallelism at EVERY phase with a single-writer
  apply, and **every concurrency bound DECLARED rather than compiled** (HYLLA §10 `hylla-ingest`).
  Independent per-file work and independent network requests fan out; only the WRITE is serial;
  results must reassemble deterministically so changing a bound cannot change the output.
- **Summaries / enrichment** — agent-driven by default, ready-NOW per-node feed, containment-scoped
  child-completeness gate, durable per-node completion (HYLLA §1 *Summary enforcement*, §10
  `hylla-enrich`). Generation MUST run as spawned harness agents (DL-193/DL-300). Cascade
  `46-harness-generation` owns the routing; `47` owns what the summary SAYS.
- **Concept node mapping** — embeddings PREFILTER plus LLM pairwise VERDICT over enforced bottom-up
  summaries, exact-sense identity, atomic multi-scope refine lowering with partial per-scope lowering
  FORBIDDEN. Unit sequencing is in `docs/MVP_EXECUTION_PLAN.md` under DL-113/DL-117/DL-119, and
  cross-artifact polysemous correctness may NOT be claimed until E8 lands.
- **GDD** — edits on a PAIRED COPY only, never live state; user-declared grouping; files-first merge
  then ingest of the merged commit; declared copy-history retention (DL-322 — the normative home is
  SPEC DES-160, INV-177, INV-181). DL-323 item 4 RULED the band lifecycle out of the copy and the
  edit-safety primitives in (KEEP-PART, on the investigation at
  `docs/evidence/GDD_WORKING_BAND_KEEP_OR_REPLACE_2026-09-11.md`). **Until the copy ships, ingest MUST refuse on
  working rows (DL-234); the shipped pipeline still DELETES them** (`reconcile_working_band`, called from
  `crates/hylla-ingest/src/pipeline.rs`) — never re-ingest an artifact with an open GDD session. Derive
  current conformance from the code. **GDD is for developing ANYTHING, not code that tolerates
  documents** (DL-258): prose, papers and books are in scope on the same terms, with a DIRECTORY of
  Markdown a first-class case.
- **Embeddings, chunking and ingest modes** — three ingest modes with FULL the default (DL-296);
  labelled structural-only kept in MVP (DL-320 item 4); a user-declared CHARACTER split size, global
  and per ingest, through Tauri AND MCP; oversized units split into `_N` nodes; code embeds by
  declared mode — its summary in full mode, its content in enrichment mode (DL-328); every summary is
  embedded (DL-319, DL-320). Normative home: SPEC
  DES-120, INV-110, INV-111. Derive what the code does today from the code.
- **A uuid on every row of every Hylla database** — corpus, settings and audit — plus deterministic
  path ids on code and content (DL-321; normative home SPEC DES-100).
- **Community detection** — TOPOLOGICAL detection, DL-173 R2 Unit B. Its former cascade (16) was
  closed on 2026-09-11 with 00-30, so it has NO live owner. Until it ships, the graphify-parity
  comparison cannot honestly be made.
- **A declarable NON-AGENT command step in workflows** — cleanup and similar commands a user sets in
  their own workflow (DL-331 item 5). No definition can declare one today, SPEC INV-209 locks the node
  primitives at five, and the design (sixth primitive vs declared harness kind, gating, audit) is an
  open developer fork. No record owns it.
- **Everything deferred on purpose** — `docs/DEFERRED.md`. Deferred is not forgotten, and it is the
  first place to check before minting work that looks new.

## 2. Repository and worktree state

**`git branch` shows `main` alone and `git worktree list` shows the bare root plus `main`.** The
former `lane-a`, `lane-b`, `lane-c` were DELETED 2026-09-10 under the HYLLA §6 rule, with the
developer's consent. Before removal each was confirmed 0 commits ahead of main
(`docs/evidence/THREE_CLAIM_VERIFICATION_2026-09-10.md`), no stashes, no retained-reflog commits
outside main, and `lane-a`'s single untracked file was diffed byte-identical against
`docs/evidence/WA0_workflow_autonomy_start.rs.txt`. The one discovered untracked file was preserved;
that check did not cover expired history or ignored artifacts.

**THE CHECK THAT MATTERED, for whoever deletes the next one:** `rev-list` does NOT see untracked
files. `lane-a` had one and a `rev-list`-only check would have destroyed it.

**WHEN YOU MINT A FRESH BRANCH AND WORKTREE for a cascade:** build its graph from inside it
(`graphify update .`) and set `GRAPHIFY_GRAPH_JSON` in its gitignored `.claude/settings.local.json` to
its OWN `graphify-out/graph.json`. Without that, its agents answer questions about a different tree —
`.mcp.json` falls back to main's graph, and `${CLAUDE_PROJECT_DIR}` does NOT help because it stays at
the directory the session started in.

`main` carries the work. The former `lane-a` untracked file,
`crates/hylla-cli/tests/workflow_autonomy_start.rs`, survives ONLY as
`docs/evidence/WA0_workflow_autonomy_start.rs.txt`; it is WA-0's build, blocked on cascade 38's
`DG-2d` supplying a production `SpawnInputs` producer, and is absent from main's runnable suite.

The `post-commit` hook rebuilds the COMMITTING worktree's graph.

**Cascade records are gitignored** (`.gitignore:119`). Cascade state and git state are independent: a
half-finished cascade cannot make a push unsafe, because none of that state is pushed.

## 3. What is actively being built

Read the cascade roots for detail; this is the map only.

**CROSS-CASCADE MERGE ORDER (recorded on `HC-SEAL-v3` and `WA-SEAL-v4`, methodology §2.1b):**
`46 -> 44 -> 45 -> 48`; `47` and `50` after `44`; `50` after `45`, and after `48` for the CK-B2 files
on `CE-D-SEED`, `CE-D-UI-GLOBAL`, `CE-D-TAURI-GLOBAL` and `CE-D-TAURI-GLOBAL-REJECT`. A later cascade branches from
`main` only after the earlier one merges and re-derives its shared-file anchors first. Seal state is
read from each cascade's seal record, never from this list.

- **`46-harness-generation` (`HG2-v2`)** — summary and concept generation route through the harness and
  the user declares the route. First in the merge order; builders dispatch.
- **`44-hardcode-conformance` (`HC`)** — close the HYLLA §1 violations: composites (declared results,
  DL-326), the MAST taxonomy, hook kinds, events, kanban columns as user-editable DEFINITIONS. Seal
  held until cascade 46 merges.
- **`45-workflow-autonomy` (`WA-v2`)** — events, the causal activation join, suspend/resume, retry,
  response authority on wait nodes (DL-327). Builders held by the merge order and by cascade 38's DG-2d.
- **`47-summary-fidelity` (`SF`)** — prompts direct the agent to derive behaviour from CODE, not from
  docstrings; a `DocsFidelity` field makes a lying docstring queryable.
- **`48-composite-key` (`CK`)** — NUL-safe reads, an NFC-then-exact typed key, a DDL-shape guard.
  Re-planned against cascade 44's real callers after 44 merges.
- **`50-chunk-embed` (`CE-v2`)** — declared chunk size, `_N` nodes, embedding by declared mode (DL-328).
- **`51-pin-bumps` (`PB`)** — pins current under the 72h rule by bumping and running the real gate
  (DL-325, DL-327); replaces the retired cascade 49.
- **New 2026-09-14 from the ownership audit, planning:** `52-lsp-ingest` (`LI`, DL-250), `53-node-ids`
  (`NI`, DL-217/DL-321), `54-community-detection` (`CD`), `55-concept-refine` (`CR`, E7b/E7c/E8),
  `56-search-and-ruled-defects` (`SD`).
- **In triage on the developer's ruling:** `37-prompt-groups` (`PG`), `38-dogfood-assembly` (`DG-v2`),
  `39-harness-declaration` (`HD`), `41-gdd-isolation` (`GI`, re-scoped to DL-322's paired copy). The
  rest of 31–43 are held by the developer.

**THE HIGHEST-VALUE OPEN DEFECT, byte-verified twice:** `HC-1` shipped a **capability regression**.
Before `80923418`, `{"kind":"judge",…}` was declarable over HTTP and IPC. At HEAD neither `judge` nor
`composite` is: `load_declared` has exactly one production caller (the CLI), while the devserver and
the Tauri command still call plain `load`, and `Node` carries `deny_unknown_fields` over five
variants. Separately `SHIPPED_COMPOSITES` is two `include_str!` calls with no production `insert_json`
caller, so adding a composite still requires a recompile — DL-196 RELOCATED, not removed. Full
write-up: `docs/evidence/HC1_CAPABILITY_REGRESSION.md`, re-confirmed 2026-09-11 in
`docs/evidence/VERIFY_CLAIMS_2026-09-11.md` (a `judge` kind is rejected by `Node`'s five-variant
tagged vocabulary, not by `deny_unknown_fields`). `HC-R3`'s acceptance names both. **Two separate
process defects sit here, and they must not be conflated:** (1) `HC-R3-2` was BUILT (`784060bb`)
before either `HC-R3` plan-QA lens had reported — a real DL-212 breach; (2) `HC-SEAL`'s edges onto
`HC-R3`'s twins were ADDED AFTER the seal completed — history rewritten, not a seal lifted through
failed blockers. `HC-R3`'s round-1 plan was refuted by both lenses; a round-2 repair and fresh r2
twins followed on 2026-09-11. Read `check_nodes.py` on cascade 44 before treating either as settled.

## 4. OWED NOW — pinned things have rotted, and CI told us behind a green run

**Hosted CI is emitting:** *"Node.js 20 is deprecated. The following actions target Node.js 20 but are
being forced to run on Node.js 24: `actions/setup-node@v4`, `pnpm/action-setup@v4`."* That is an
ANNOTATION on a PASSING run — the platform is already overriding our pins, and no gate will ever go red
for it. **Read annotations, not just conclusions.**

**OWED, and HYLLA §2 now states the rule that governs it:** bring the GitHub Actions versions, the Rust
toolchain, Node, pnpm and the FE dependency tree current. **The 72h rule binds ALL of them, not just
cargo deps** — never older than we have a written reason for, never younger than 72 hours, with an
explicit named security patch as the only exception. The developer's own machine is in scope: a
toolchain that drifts from CI produces failures that reproduce nowhere.

**Owned by cascade `51-2026-09-14-pin-bumps` (root `PB`)**, which replaced the retired cascade 49
(DL-325). pnpm 12.4.1 and Node 26.8.2 already landed as a security bump (DL-327) — do not let the rest sit, because the next
forced runtime bump breaks a build on someone else's schedule rather than ours. The eventual product answer is `docs/DEFERRED.md` **RM38**, a
declared user-triggered staleness check for GDD projects — roadmap, and deliberately not MVP.

## 5. Gate and CI

Local §2.1 gate and hosted CI both PASSED on `26d436a9` (2026-09-10): 3,552 workspace tests, 370
Tauri, 408 e2e, coverage 95.02%, all three CI jobs green. The gate recipe as actually run is preserved
at `docs/evidence/gate_run.sh`. **Read the `GATE_RESULT` token out of a log file** — a wrapper ending
`; echo` has reported exit 0 over a failing gate.

## 6. Standing hazards worth re-reading before you trust a result

- **A verdict from a codex sandbox carries that sandbox's environment.** A builder reported 327 e2e
  failures attributing 318 to a Chromium Mach-port denial; ZERO reproduce here. But the remaining 9
  were real enough to hide a genuine `step e2e` breaker, so neither accept nor dismiss a
  sandbox-attributed failure — re-run it here.
- **A self-report can honestly deny work it did.** A planner's process paragraph said "no writes
  anywhere, did not invoke node.py" while its own verdict said "REPAIR APPLIED" and the bytes showed
  the repair on disk. The paragraph was stale across a resume. Audit the stream and the bytes.
- **`grep` here is `ugrep` and rejects `--no-ignore`**, printing nothing to stdout while erroring to
  stderr. Every absence claim built on it is VOID. Use `rg`.
