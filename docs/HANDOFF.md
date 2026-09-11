# HANDOFF — current state only

> **THIS FILE HOLDS ONLY WHAT NOTHING ELSE HOLDS.** State that is derivable lives where it is derived:
> what exists and what calls what → `graphify query` then read the bytes (HYLLA.md §7) · what is
> planned, in flight or graded → the cascade records under `docs/cascades/` · what landed → `git log`.
> Ratified intent resolves by DL NUMBER in `docs/MVP_DECISIONS_LOG.md`; normative detail is `SPEC.md`;
> process is `docs/CASCADE_METHODOLOGY.md`; execution authority is `HYLLA.md`.
>
> **A fact copied into this file starts rotting the moment it is written.** The previous version of
> this file reached 3,563 lines and repeatedly told agents that finished work was unbuilt. If you find
> yourself adding a status, a count, a line number or a test name here, it belongs in a record or in
> the code, not here.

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

**MODEL POLICY MOVED TWICE (DL-317, DL-318).** astra plans and takes PLAN-QA falsification; sol takes
BUILD-QA falsification; sol BUILDS, MEDIUM routine and HIGH on risky or complex. Cross-family decides
every exception: where sol built the droplet, its build-QA falsification goes to OPUS, because DL-318
made the same-family collision the default rather than the exception. A codex builder writes through
`apply_patch` and nothing else.

**RECONCILE BEFORE ANY BUILDER WAVE.** Seven droplets dispatched in one session came back "already
built at HEAD". The deciding instrument is `git log -S '<symbol the acceptance requires>' -- <path>`,
not `reconcile.py`, which flags scope-touching commits and says so in its own docstring.

### Open decisions — the developer's, not the orchestrator's

- **`MD-27y`** — when a write is blocked because another session holds an unfinished edit, does that
  reuse today's conflict error with a machine-readable reason, or get its own error type? Today a
  caller can only tell it from a genuine retryable race by string-matching English prose, which
  HYLLA §8 forbids. **Orchestrator recommendation: separate variant**, because a reason field fails
  OPEN (a caller may ignore it and retry against a lock) while a separate variant fails CLOSED (the
  compiler refuses until every caller decides). DL-71(b) at `docs/MVP_DECISIONS_LOG.md:1614-1615`
  chose the shared variant for two OTHER cases in July and never saw this one, so the change is a
  dated amendment naming what it supersedes, not a reversal.

### Rulings made this session

- **EV-3m — MVP ALLOWS NO MID-WRITE READS.** Corrected framing at
  `docs/evidence/EV_3M_RULING_CORRECTED.md`, which SUPERSEDES `EV_3M_RULING.md`. This is **not** a
  policy debate about work-in-progress: `VersionPin` parses `snapshot:<i64>` with NO BAND VALIDATION,
  and GDD working states are scaled i64, so `snapshot:1000001` IS `working(1,1)`. An agent whose lagom
  policy pins it to committed state reaches working state by ARITHMETIC on the pin. **The bound does
  not hold**, which makes it an authority-model escape rather than a preference. Fix belongs at the
  pin parse/resolve boundary. The roadmap "look in" capability is unaffected and remains WANTED — that
  is the declared case; this is the undeclared one.
- **DL-316** — only SUBSTANCE blocks a seal; a record-shape gap is MAJOR, never BLOCKING.
- **DL-317, DL-318** — the model policy above.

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
   fork is a code/design change to make the guarantee absolute, versus stating an honest narrower
   guarantee. The WITHDRAWAL at `docs/evidence/MD_4_RULING_WITHDRAWN.md` overstated in the other
   direction and is itself corrected by this entry.
2. **`EV-CASDRIFT` — REFUTED. STALE WAS WRONG; the node is LIVE.** All three mis-scoped `CasDrift`
   producers remain. The node-window overlap refusal returns that variant at
   `crates/hylla-storage-libsql/src/apply.rs:3238`, and callers still have no typed reason separating
   it from a genuine compare-and-set drift. This is the SAME defect family as `MD-27y` above, so
   whatever is ruled there should govern both.
3. **Lanes — PARTLY, and nothing is lost.** Branch measurements confirmed; no unique commits and no
   retained-reflog commits outside main. `lane-a`'s untracked test matches the committed evidence copy
   EXACTLY, so nothing is stranded — but it is still absent from main's runnable suite, which is
   correct while WA-0 is blocked on `DG-2d`.

## 1. Repository and worktree state

`main` carries the work; `lane-a`, `lane-b`, `lane-c` are worktrees that are **0 commits ahead** of
main and behind it. They are NOT merged and NOT deleted — there is nothing in them to merge, but the
branches exist. `lane-a` holds one untracked file,
`crates/hylla-cli/tests/workflow_autonomy_start.rs`, preserved as
`docs/evidence/WA0_workflow_autonomy_start.rs.txt`; it is WA-0's build, correct and compiling, blocked
only on cascade 38's `DG-2d` supplying a production `SpawnInputs` producer.

**Each worktree resolves its OWN graphify graph.** `.mcp.json` reads
`${GRAPHIFY_GRAPH_JSON:-<main's graph>}` and each lane sets that variable in its gitignored
`.claude/settings.local.json`. `${CLAUDE_PROJECT_DIR}` does NOT work for this — it stays at the
project root where the session started. The `post-commit` hook rebuilds the COMMITTING worktree's
graph and always did; the lanes simply had no `graphify-out/` until 2026-09-10.

**Cascade records are gitignored** (`.gitignore:119`). Cascade state and git state are independent: a
half-finished cascade cannot make a push unsafe, because none of that state is pushed.

## 2. What is actively being built

Read the cascade roots for detail; this is the map only.

- **`44-hardcode-conformance` (`HC`)** — close the HYLLA §1 violations: composites, the MAST taxonomy,
  hook kinds, events, kanban columns as user-editable DEFINITIONS rather than compiled variants.
  `HC-R3` carries the composite-store chain and now also owns the HC-1 capability regression below.
- **`45-workflow-autonomy` (`WA-v2`)** — events, the causal activation join, suspend/resume, retry.
  Re-cut under DL-292 after both falsification rounds refuted; `WA-SEAL` was superseded by
  `WA-SEAL-v2` because `complete` is terminal even for a seal.
- **`46-harness-generation` (`HG`)** — summary and concept generation route through the harness and
  the user declares the route. `HG2` re-cut to `HG2-v2` under DL-292.
- **`47-summary-fidelity` (`SF`)** — prompts direct the agent to derive behaviour from CODE, not from
  docstrings; a `DocsFidelity` field makes a lying docstring queryable.
- **`48-composite-key` (`CK`)** — NUL-safe reads, an NFC-then-exact typed key, a DDL-shape guard.
- **`38-dogfood-assembly` (`DG-v2`)** — admission, spawner composition, run routes, the audit key.

**THE HIGHEST-VALUE OPEN DEFECT, byte-verified twice:** `HC-1` shipped a **capability regression**.
Before `80923418`, `{"kind":"judge",…}` was declarable over HTTP and IPC. At HEAD neither `judge` nor
`composite` is: `load_declared` has exactly one production caller (the CLI), while the devserver and
the Tauri command still call plain `load`, and `Node` carries `deny_unknown_fields` over five
variants. Separately `SHIPPED_COMPOSITES` is two `include_str!` calls with no production `insert_json`
caller, so adding a composite still requires a recompile — DL-196 RELOCATED, not removed. Full
write-up: `docs/evidence/HC1_CAPABILITY_REGRESSION.md`. `HC-R3`'s acceptance now covers both.

## 3. Gate and CI

Local §2.1 gate and hosted CI both PASSED on `26d436a9` (2026-09-10): 3,552 workspace tests, 370
Tauri, 408 e2e, coverage 95.02%, all three CI jobs green. The gate recipe as actually run is preserved
at `docs/evidence/gate_run.sh`. **Read the `GATE_RESULT` token out of a log file** — a wrapper ending
`; echo` has reported exit 0 over a failing gate.

## 4. Standing hazards worth re-reading before you trust a result

- **A verdict from a codex sandbox carries that sandbox's environment.** A builder reported 327 e2e
  failures attributing 318 to a Chromium Mach-port denial; ZERO reproduce here. But the remaining 9
  were real enough to hide a genuine `step e2e` breaker, so neither accept nor dismiss a
  sandbox-attributed failure — re-run it here.
- **A self-report can honestly deny work it did.** A planner's process paragraph said "no writes
  anywhere, did not invoke node.py" while its own verdict said "REPAIR APPLIED" and the bytes showed
  the repair on disk. The paragraph was stale across a resume. Audit the stream and the bytes.
- **`grep` here is `ugrep` and rejects `--no-ignore`**, printing nothing to stdout while erroring to
  stderr. Every absence claim built on it is VOID. Use `rg`.
