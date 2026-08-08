# HANDOFF (2026-08-05 · research+hardening session complete · resume = START HERE, then §0-NOW)

## START HERE — THREE STAGED SESSIONS (dev-ruled 2026-08-05)

Deliberately staged. **Session A is small on purpose** — it validates that the cascade machinery
actually works before Session C is trusted to run unattended to MVP feature-complete. Do not merge
A into C.

### SESSION A — green the CI, then ONE small cascade as a machinery test

**A1. Gate and push the EXISTING stack FIRST. Make NO source edits before this.** Run the §6
quiet-tree gate on the tree exactly as you find it, then push (with the developer's explicit
consent — pushing always requires it) and pin CI to the exact SHA. **Re-derive the ahead-count with
`git rev-list --count origin/main..HEAD`; do not trust any number written here.** Hosted CI has
validated NONE of those commits. Origin is RED only because the fix (`6323571b`) sits among them —
see §0-NEXT item 2. The 2026-08-05 session touched no Rust, so the gate measures the pre-existing
stack, not that session's docs work.
*(A1 has no ordering conflict with A2/A3: those come AFTER the push, in their own wave. The
2026-08-05 docs were already Sol-falsified three times — nothing doc-side is owed before A1.)*
**Falsifier, do not skip:** after CI runs, confirm the five named `hylla-mcp tools::ingest::tests`
went green. If they still fail on a tree that contains `6323571b`, the §0-NEXT item 2 diagnosis was
WRONG and it becomes a real unit. A green overall checkmark is NOT the check — those five are.

**A2. Docs reconciliation** — do this AFTER A1's push, and let it ride with A3's wave so it is
gated alongside real code: fix `crates/hylla-ingest/tests/builder_code.rs:245` (`as_of_version` →
`as_of`, assertion-message string only), and the two genuinely stale `hylla-edit` refs at
`docs/WAVE2_PLAN.md:71` and `docs/GDD_GAP_INVENTORY.md:52` (repo-root-relative paths).

**A3. ONE small `/cascade` — a MACHINERY TEST, not a feature.**
**Unit: reject self-loop edges in `Edge::validate`** (`crates/hylla-model/src/edge.rs`).

**Sizing — do NOT pre-assume one symbol; the planner must re-derive it.** `EdgeError`
(`edge.rs:126-171`) currently has **no self-loop variant**, and `Edge::validate` (`edge.rs:234-264`)
has no existing error that fits. A typed implementation therefore likely touches **two** production
symbols (the new `EdgeError` variant + the `validate` arm), still inside DL-143's ≥3 threshold but
NOT the "exactly one" this document previously claimed. **Unspecified and needing a decision during
planning:** the exact error variant name and message, and **which EDGE FAMILIES forbid self-loops.**
`EdgeFamily` (`crates/hylla-model/src/edge.rs:33-44`) has exactly three variants — `Contains`,
`DependsOn`, `DefinesValueOf`. **`expresses` and `analogous-to` are NOT families; they are
`relation_kind` verbs under `DependsOn`** (`edge.rs:37-40`). So the real question is
**all three families, or `DependsOn` only** — and note that scoping the guard to the
`expresses` relation kind alone would **NOT** close F1, whose bad edge is `analogous-to`. A real
semantic decision, not a detail.

**Why this unit:** it is genuinely valuable rather than busywork, and being RISKY (it gates graph
writes) it exercises the full machinery end to end — plan → plan-QA twins → droplet → sonnet builder
→ `cargo xtask ci` → build-QA twins → Sol falsification → executed probe → closeout. Clean
falsifier: a test asserting a self-loop edge is rejected.
**Scope honesty:** this closes the **self-loop** class only. It does **NOT** fix F1's slug collapse
or its dangling-endpoint arm — those are droplets B and C (§0-NEXT item 3).

**What A3 is really measuring — report on each explicitly:**
- Did the sonnet builder stay inside budget, and would it have raised `BLOCKED — OVERSIZE`?
- Did plan-QA re-derive the sizing rather than accept the label?
- Did Sol reach via `codex exec`, or did it silently fall back to the opus persona?
- Did the `.*` recorder actually capture the subagents' internal tool calls
  (`.claude/agent-records/<session>/`)? **This has never been exercised.**
- Did `cas_closeout` run the real gate rather than trusting the builder?
- Anything in the 13 personas or `/cascade` that was wrong, ambiguous, or unused in practice.

**A3 is allowed to FAIL.** A methodology defect found here is the entire point — it is far cheaper
than finding it during Session C.

### SESSION B — fix what A3 exposed, then prepare the big run

Fold A3's findings back into `docs/CASCADE_METHODOLOGY.md`, the `cas_*` personas, and
`.claude/skills/cascade/SKILL.md`. **Then rewrite this handoff** so Session C can run unattended:
concrete unit list, explicit `blocked_by` graph, and the stop conditions below. Run `cas_retro`
over A3's audit rows — that is what it is for.

### SESSION C — cascade to MVP feature-complete, mostly unattended

Run the full cascade. **The test for stopping is MECHANICAL, so apply it instead of judging "is
this important":**

> **RULE 1 — ALWAYS STOP, no test applied:** a **destructive or outward-facing action** outside the
> approved flow (push, delete, anything leaving the machine); **WF-4 G12** — mandatory stop and
> major handoff, never auto-advance past it.
>
> **RULE 2 — otherwise, stop ONLY if BOTH hold:**
> **(1)** you searched **THIS FILE**, `HYLLA.md`, `SPEC.md`, and `docs/MVP_DECISIONS_LOG.md`
> (DL-1..149) and found **no ruling** — say what you searched. **This handoff counts as a ruling
> source**: it settles things the other three do not (e.g. `hylla_gdd_read`'s whole-file variant is
> defined in §5 and appears nowhere else). Searching only the other three would wrongly report
> "no ruling". **AND**
> **(2)** two defensible readings would produce **materially different shipped products, schemas,
> wire contracts, or user-visible behaviour** — not merely different code.
>
> **When (2) is genuinely close, do not agonise — pick the reading that preserves the most
> capability and is easiest to reverse, WRITE DOWN the assumption and its alternative, and keep
> going.** Surface it in the closing report. A wrong-but-recorded assumption is cheap; a stalled
> unattended run is not.

**Worked examples, so the boundary is not re-litigated:**
- **STOP** — "should self-loops be forbidden for all three edge families or `DependsOn` only?" (no
  ruling; changes the graph contract). "R2: density or flow objective?" (explicitly open).
- **DO NOT STOP** — an oversize droplet (re-plan it, that is the designed response). A failing gate
  (diagnose and fix). A QA finding you can act on. Choosing an error variant's name. Anything
  answered by DL-148/149 or §4.20.3a. Deciding whether to commit (yes, routinely; just never push).

**A QA verdict alone is NOT a stop** — only escalate one when it surfaces a conflict meeting BOTH
conditions above. Previous wording said "a QA verdict needing a human ruling", which was circular
and would have licensed stopping at will.

### The parallelism map for Session C

Four branches. **F1 and Hardening are independent of everything; GDD and the rename COLLIDE and need a `blocked_by`:**

> **⚠ COLLISION — GDD dogfood ∩ `Community`→`ConceptGroup`, in `crates/hylla-mcp/`.** Both edit
> **`src/registry.rs` and `src/lib.rs`**: the rename changes the `hylla_community` wire name and the
> registry parity table, while GDD unit 2 (`hylla_gdd_read`) and later unit 7 (`hylla_gdd_status`)
> REGISTER NEW TOOLS in the same two files. **Unit 2 is in the minimal dogfood loop, so this
> collision bites EARLY — it is not deferrable to the tail of the branch.** `tools/gdd.rs` vs `tools/analytics.rs` do NOT collide —
> the registry does. **Set `blocked_by` on whichever runs second, or split the registry edits into
> a shared shallow leaf both depend on** (the methodology's preferred shape, §1: a shared thing
> several siblings need is emitted as a SHALLOW leaf). Do not let two builders touch `registry.rs`
> concurrently — `U5` requires registry↔router bidirectional parity, so a lost update there is a
> silent contract break, not a merge conflict.

The other pairings share no files:

| Branch | Scope | Notes |
|---|---|---|
| **F1 corruption fix** | `hylla-concept/src/handlers/link.rs`, `hylla-model/src/edge.rs` | §0-NEXT item 3. If A3 landed the guard, only droplets B+C remain. RISKY. |
| **GDD dogfood 1–5** | `hylla-settings`, `hylla-gdd`, `hylla-mcp/src/tools/gdd.rs`, `hylla-cli` | §5. **Start here and treat unit 1 as a PROBE** — §1 lists four capabilities built, green, and unreachable; if LSP wiring exposes a fifth, that changes the estimate, and learning it now beats learning it at G12. |
| **`Community`→`ConceptGroup`** | `hylla-search/analytics/`, `hylla-mcp/src/tools/analytics.rs`, `hylla-fe-api`, `app/` | §3 inventory: ~148 sites, 21 files, 1 file rename. Mechanical. **Wire-breaking for FE** — `communities` / `include_communities`. |
| **Hardening** | `.claude/hooks/subagent_gate.py`, `.claude/hooks/agent_record.py` | §4: the `command git commit` bypass, and recorder redaction + retention. Shallow leaf, no Rust. |

**⚠ The GDD and rename rows above list only their DISTINCT files. Both ALSO touch
`crates/hylla-mcp/src/registry.rs` and `crates/hylla-mcp/src/lib.rs` — see the collision box. Do
not derive file ownership from those two rows alone.**

**The GDD branch does NOT end at unit 5. Read §5 carefully — it defines two different sets, and
they are easy to conflate:**
- **The MINIMAL working dogfood loop (~11 units)** = GDD **1–5**, plus GDD unit **8** (`G12b` —
  position disputed, see the ⚠ box below;
  regenerate `packaging/lagom/gdd-editor.toml` from the live registry), plus **`WFAUTH-2/3`**,
  **`NCA-2/3/4`**, **`WF5C`**. *(`G12b` and "GDD unit 8" are THE SAME UNIT — count it once.)*
  This set is what unlocks building the remaining lanes THROUGH Hylla.
- **GDD units 6, 7, 9, 10** (`rename_changeset` into `move_file`; `hylla_gdd_status`; the
  disk-hash-vs-graph lock strengthening; GDD doc reconciliation) are in §5's path and are needed for
  **MVP feature-complete**, but are NOT in §5's own minimal-loop list.

> **⚠ G12b's POSITION IS THE WRONG QUESTION — orchestrator recommendation below, PENDING A
> DEVELOPER RULING (recorded like R2–R4; not decided).**
>
> The conflict: §5 presents units 1→10 as an ORDERED path, but §5's own minimal-loop list pulls
> unit **8** (`G12b`) in while leaving 6, 7, 9, 10 out. Not merely editorial — G12b regenerates
> `packaging/lagom/gdd-editor.toml` **from the LIVE registry**, so running it before unit 7
> (`hylla_gdd_status`) emits a profile missing that tool.
>
> **Diagnosis: G12b is not a unit at a position, it is a DERIVED ARTIFACT.** It goes stale whenever
> a unit registers a tool — and **three do: unit 2 (`hylla_gdd_read`), unit 5
> (`hylla_gdd_rederive`), unit 7 (`hylla_gdd_status`).** Any fixed slot is wrong for at least one of
> them. That is why §5 contradicts itself: it is assigning a linear position to a non-linear thing.
>
> **RECOMMENDATION (a) — model it as a `confluence`, not a droplet.** The cascade vocabulary already
> has this exact shape: *"a merge point where streams rejoin, MUST have non-empty `blocked_by`"*
> (`docs/CASCADE_METHODOLOGY.md` §4.1). Make profile regeneration `blocked_by` EVERY tool-registering
> unit. It then runs once, last, correct by construction — and the 6-vs-7-vs-8 ordering question
> dissolves instead of being answered. Whether unit 7 is inside the minimal loop stops mattering.
>
> **RECOMMENDATION (b) — add a profile DRIFT CHECK to the gate.** Assert the committed
> `gdd-editor.toml` byte-matches what the live registry would generate. Precedent is direct:
> **GENERATED TOOL DOCS is one of HYLLA.md §1's five invariants**, and this is the same class — a
> generated artifact currently kept correct by remembering to regenerate it. A drift check converts
> "someone forgot" into a loud failure and retires this question permanently. Silent profile
> staleness is exactly the §1 "built, green, unreachable" class: an agent cannot call a tool its
> lagom profile omits.
>
> **THE OPEN CALL FOR THE DEVELOPER:** hard gate failure vs warning. Hard is more correct and matches
> the invariant, but any tool-registry change without a regen turns CI red mid-cascade.
> Orchestrator recommends HARD. This is a real tradeoff, not an obvious one — do not let an
> unattended Session C decide it by default.

**Serial after ALL of the above:** PR1a (§1.3 — BLOCKING, touches node identity, last attempt
reverted because fixtures fed the registry its own vocabulary) → **G12**.

**Do NOT start community detection.** R1 is ruled (DL-149, imports-weighted) but **R2/R3/R4 remain
open**, and none of it is needed to dogfood. Dogfooding does NOT require MVP feature-complete —
~11 units vs ~28. Build the remaining lanes THROUGH Hylla so the roadmap becomes dogfood evidence.

---

> Prior handoff (when this file was still named `HANDOFF_NEXT_SESSION.md`):
> `git show 6a599c3f:docs/HANDOFF_NEXT_SESSION.md`. **The file was renamed to `docs/HANDOFF.md` on
> 2026-08-05** — `git log --follow docs/HANDOFF.md` crosses the rename.
> History lives in `git log` and
> `docs/MVP_DECISIONS_LOG.md`, not here. **Everything below is CURRENT and ACTIONABLE.** If a block
> stops being actionable, DELETE it rather than marking it historical. This file was cut from
> 143 KB on 2026-08-05 — do not let it regrow.

## 0-NOW. CURRENT STATE

- **`main` is AHEAD of `origin/main` and UNPUSHED — **re-derive the count, never quote one** (this session
  added several docs/config commits). **Re-derive with `git rev-list --count origin/main..HEAD` — do not
  quote this number.** Plus, at the moment of writing, this session's uncommitted
  docs/config work. HEAD at session start `6a599c3f`. **Hosted CI has NOT run any of it.**
- Last reported green gate: `cargo xtask ci` exit 0 at `a9fb7785`, coverage 93.20%, full CLI
  37.55/38 MiB, Homebrew-shadow workaround applied, slim sidecar SKIPPED pending Q4.
  **CAVEAT — these numbers are SELF-REPORTED, not byte-verified.** `a9fb7785` is a settings-only
  commit (`.claude/settings.json | 11 +-`) and `rg '93\.20|37\.55/38'` finds them only in handoff
  prose, never in a durable gate artifact. Re-run the gate rather than trusting them.
- **This session ran NO Rust gate — it changed no Rust.** Docs/config only, so it rides the next
  code wave per HYLLA.md §5. Do not push docs alone.
- Graphify, measured live 2026-08-05: **15,808 nodes / 43,905 edges / 625 communities**
  (97% EXTRACTED / 3% INFERRED). The prior handoff's "15,802 / 43,899 / 634" was stale — the
  community count moved by 9, so do not treat that figure as a fixed baseline.

### What this session did (2026-08-05, research + hardening + planning)

**Phase 1 — research done. THE FINDINGS NOW LIVE IN `SPEC.md` §4.20.2 / §4.20.3 / §4.20.3a**, with
verbatim quotes, DOIs, URLs, and 2026-08-05 access dates. Read them there; they are not restated
here. What you need to know to ACT:
- The research **refuted** parts of the spec rather than confirming them: three naming candidates
  were wrong, "the resolution limit is known and contested" was false, and several citations were
  mis-routed. All corrected in place.
- **`cross-artifact concept alignment` is RECOMMENDED but NOT RATIFIED** — naming is dev-ruled
  (§4.20.1 precedent). Needs a ruling before it enters code or an article.
- **`SPEC.md` §4.20.3a carries four OPEN DEVELOPER RULINGS, R1–R4. R1 is BLOCKING** and outranks
  the objective choice: decide WHICH EDGE SET before choosing an algorithm, because modularity/CPM
  over a containment tree is **near-tautological** — it re-derives the hierarchy Hylla already
  stores. (An earlier draft called it "degenerate" and said a tree "induces no flow"; both are
  FALSE and were refuted by counterexample. See SPEC §4.20.3 item 2.)
- Recommended default, with reasoning from cited failure modes: **Leiden + CPM implemented directly
  on `petgraph` 0.8.3.** No Rust crate implements SBM inference at all.
- **Nothing here has been probed on the real graph.** The cost claim is extrapolated from a
  3.2M-node published measurement. Probe before any number enters a doc.

**Phase 1 also grilled the concept model. Verdict: REFUTED — findings in §3.** The identity core is
genuinely sound (120/120 `hylla-concept` tests pass). The refutation is at the edges, and **F1 is a
live deterministic silent-graph-corruption bug**, not a design question.

**Phase 2 — doc hardening.**
- `MEMORY.md` pruned 78 → 52 entries, **16,930 → 11,155 ch (−5,775 ch, ≈ −1,830 tok/session)**.
  **Then the whole memory layer was wiped at the developer's instruction** — all 53 files plus the
  index, archive deleted, unrecoverable. See §0-NEXT item 5 for the two rules rescued from it.
- `HYLLA.md` trimmed; §10's `hylla-search` row corrected per SPEC §4.20.4 (now reads
  "FTS/vector/CONCEPT-GROUP projections"). **Trim measured 45,377 → 42,130 BYTES (`wc -c`), −7.2%**
  — bytes, not characters (`wc -m`: 45,116 → 41,858). **DL-148's model-policy rewrite then grew it
  back up again**; net change this session is roughly −2,100 bytes. Re-measure, do not
  quote.
  **The ~36,000 target was NOT met, and the byte evidence says it is unreachable under "cut no
  rule" — treat that target as RETIRED, not outstanding.** Stripping every SHA, run ID, ms value,
  test count, coverage %, and past-build size yields only ~1,900 ch (verified: `grep -c` for all
  15 such tokens now returns 0). What remains is rules and crate-specific gotchas end to end.
  Spot-verified surviving: cosmos.gl ruling, never-port-Solid, DL-111 (×8), `[role="alert"]`, the
  eight-execution BUSY/LOCKED budget, `pnpm size`, FE3c-C serialization, NO SILENT CAPS, the G12
  deletion-manifest fixture, Sol-owns-falsification, audit fail-closed. One intentional drop:
  **DL-109**, which appeared only as a past-gate result; its governing rule lives in §5.
- `MVP_BUILD_PLAN.md` / `WAVE2_PLAN.md` / `GROUP_D_PLAN.md` marked **SUPERSEDED, retained**.
- `docs/DEV.md` did not exist — the prior handoff's item 4 was already resolved.

**Phase 3 — cascade setup.** 13 `cas_*` agents written; `/cascade` skill at
`main/.claude/skills/cascade/SKILL.md`, per-skill symlinked from the bare root; audit recorder
built and wired into both settings files with verified JSON and non-hook key parity.

### ⚠️ THE PRIOR HANDOFF'S OWN CLAIMS WERE PARTLY FALSE — verify before acting on any doc

Its Phase 2.2 stale-term list did not survive byte-verification. Recording this because it is the
second consecutive session in which orchestrator doc output failed its own QA (HYLLA.md §5).

- **`turso` — ZERO stale uses.** All 5 hits are correct: `DEPENDENCIES.md:43-45` names the REAL
  `turso` crate (ex-Limbo, a different product), and the others are deliberate rename history.
- **`dgraph` — ONE hit** (`REMEDIATION_AND_ENRICHMENT_PLAN.md:51`), and it RECORDS the DGraph
  purge. The 5 app/ hits are false positives (`buildGraphChunked`, `loadGraph`).
- **`as_of_version` — 12 files, not 8**, and nearly all are deliberate rename-history doc comments
  in `hylla-model/src/query.rs`. Only ONE genuinely stale use:
  `crates/hylla-ingest/tests/builder_code.rs:245`, an assertion message string.
- **`hylla-edit` — the claim "nothing references them" is FALSE for the plan docs.**
  `MVP_BUILD_PLAN.md` is cited by name from **13 production source files plus one test file**
  (`rg -l MVP_BUILD_PLAN --glob '!target' --glob '!docs/**' --glob '!*.md'` → 14, of which
  `crates/hylla-ingest/tests/builder_code.rs` is the test); `WAVE2_PLAN.md` from
  `hylla-workflow/src/audit_agent.rs`; `GROUP_D_PLAN.md` from `hylla-mcp/src/tools/gdd.rs`.
  **Deleting them would have orphaned 16 code citations.** They were marked superseded instead.
  Genuinely stale `hylla-edit` refs remain at `docs/WAVE2_PLAN.md:71` (W7) and `docs/GDD_GAP_INVENTORY.md:52`
  (the latter says HYLLA.md needs a fix that has already landed).

---

## 0-NEXT. MANDATE FOR THE NEXT SESSION

### 1. Finish what this session did not

- **`HYLLA.md` is over the ~40,000 warning threshold — but do NOT re-run a
  generic "trim" on it.** That was tried and the measurement above shows the non-normative text is
  exhausted. Closing the remaining ~2,100 ch requires a DEVELOPER RULING on which rules may move
  out of the always-loaded file (e.g. relocating §10's TOON to a pointer-loaded doc, or splitting
  §3's G12 preflight into `docs/`). **Do not let an agent decide that by cutting.**
- **Sol falsification: DONE, three passes, all BLOCKING, all folded in** (DL-140, HYLLA.md §5).
  SPEC §4.20.2/§4.20.3/§4.20.3a, HYLLA.md, this file, and the 13 `cas_*` agents were all written
  by the orchestrator and are NOT self-certifying. Codex 0.146.1 is installed and
  `~/.codex/auth.json` is present. Disable the researcher MCP for QA spawns.
- **Both consent-gated deletions were APPROVED AND EXECUTED on 2026-08-05. Nothing is pending —
  do NOT re-ask.** (a) The nine `ta-*.md` personas are deleted; `find .claude/agents -name 'ta-*.md'`
  → 0, `cas_*` → 13. They are recoverable from git history. (b) The memory layer was wiped
  ENTIRELY at the developer's instruction — not just the 25 superseded files but all 53 plus the
  index. `~/.claude/projects/-Users-evanschultz-Developer-hylla-hylla/memory/` is empty and the
  archive tarball was deleted by the developer, so **none of it is recoverable.** Two rules that
  lived only there are recorded in §0-NEXT item 5 below.
- Fix `crates/hylla-ingest/tests/builder_code.rs:245` (`as_of_version` → `as_of` in the message)
  with the next code wave.

### 2. Hosted CI is RED — already diagnosed, no investigation needed

**The scheduled `coverage` workflow failed 2026-08-05T04:01Z (run `30973923824`). It is NOT a
coverage-threshold failure.** `cargo llvm-cov nextest` exited 100 on **test failures**:
`2592 tests run: 2587 passed, 5 failed, 17 skipped`. The five are exactly:

```
hylla-mcp tools::ingest::tests::mcp_and_cli_recorded_versions_order_consistently
hylla-mcp tools::ingest::tests::mcp_ingest_then_gdd_edit_preserves_content
hylla-mcp tools::ingest::tests::mcp_release_version_bitpacks_identically_to_cli
hylla-mcp tools::ingest::tests::tools_ingest_ingests_a_real_fixture_repo_with_non_zero_counts
hylla-mcp tools::ingest::tests::tools_ingest_mints_committed_bands_by_ingest_count
```

**That is the known `StorageAdapter` checkpoint-forwarding bug, and the fix is commit `6323571b`
— which is UNPUSHED.** The scheduled job runs against `origin/main`, which is behind by the count above and
therefore still lacks it. Coverage succeeded on 08-02, 08-03, and 08-04 and first failed on 08-05,
consistent with the bug landing on origin before the fix did. The four `ci` failures on 2026-08-04
are the same class on pre-fix commits.

**Action: none, beyond pushing.** Do NOT open a parallel investigation or a cascade unit for this —
it is already root-caused and already fixed locally. **Verify by pinning CI to the exact SHA after
the next push**; if these five still fail on a tree containing `6323571b`,
THEN it is a new problem and worth a unit. *(This block was written after the developer flagged a
suspected coverage failure; the suspicion was correct that CI is red, but the cause is not
coverage.)*

### 3. F1 — fix via cascade, IN PARALLEL (dev-ruled 2026-08-05)

§3's **F1 is a live silent-corruption bug**, not a design question. The developer ruled it be fixed
**in parallel** via `/cascade` — not serialized ahead of other work.

**Staging, so this does not conflict with START HERE:** droplet A (the self-loop guard) is pulled
forward into **Session A3** as the cascade machinery test. **Session C's F1 branch is then droplets
B and C only.** Check `Edge::validate` for the guard before planning; if A3 did not land it, C
carries all three.

**F1 parallelizes cleanly against the other branches.** It touches
`crates/hylla-concept/src/handlers/link.rs` and `crates/hylla-model/src/edge.rs`, which the GDD and
rename branches do not. **But note the GDD ∩ rename collision on
`crates/hylla-mcp/src/{registry.rs,lib.rs}` documented in START HERE — those two are NOT mutually
free, and that pair needs a `blocked_by` or a shared shallow leaf.** F1 vs either of them is free.

**Recommended shape** — droplet A is the cheap piece and closes the **self-loop class only**; the
slug-collapse and dangling-endpoint arms need B and C:
- droplet A: self-loop guard in `Edge::validate`. **Likely TWO production symbols** (a new
  `EdgeError` variant + the `validate` arm) — see START HERE A3 for the full contract question,
  including the fact that `expresses`/`analogous-to` are relation kinds, not edge families.
  **⚠ SEQUENCING — droplet A is ALSO the Session-A3 cascade machinery test (see START HERE).**
  It is deliberately the same unit, not a duplicate. If A3 landed it, **Session C's F1 branch is
  droplets B and C ONLY** — do not re-plan A. If A3 did not land it (cascade defect, or A3 was
  skipped), Session C's F1 branch carries all three. **Check `Edge::validate` for the guard before
  planning this branch.**
- droplet B: stop `handlers/link.rs` collapsing homonyms through the slug `HashMap`; carry exact
  sense ids instead
- droplet C: regression test using two opaque `{mode:"new"}` homonym senses — the current 3
  `link_corpus` tests use none, which is why this survived
- **RISKY: yes** — it writes graph edges. Needs proof ∥ Sol falsification plus an executed probe.

#### 3 (cont.) — the remaining concept findings still need a ruling

§3's **F1 is a live silent-corruption bug**, not a design question. It needs a build unit.

### 4. Then plan to MVP feature-complete, and run G12

**A VERIFIED CONSTRAINT THAT CHANGES THE PLAN — do not re-litigate it, it was checked with bytes:**
the mandate preferred "codex terra/sol" for G12's model tiering. **They cannot serve.**
`crates/hylla-llm/src/openai_compat.rs:1` is the ONLY adapter and speaks HTTP `reqwest` against
`/v1/chat/completions` + `/v1/embeddings`. `codex --help` exposes no openai-compat server —
`mcp-server` is stdio MCP; `app-server`/`exec-server` are experimental Codex-specific protocols.
**There is no subprocess/CLI `ChatModel` adapter.** So either:
- **(a) use an openai-compat provider (OpenRouter/OpenAI) for BOTH tiers** — recommended, no new
  code; or
- **(b) build a subprocess `ChatModel` adapter** — a real, spec'd unit, not a G12 side quest.

Model tiering itself stands as dev-ruled: **smaller model + less thinking for block summaries;
larger model + more thinking for concept connections.** Embeddings via OpenRouter/OpenAI; OUR
canonical embedding evidence uses the OpenAI API (DL-41).

G12 requirements that are NOT optional (HYLLA.md §3): fresh `HYLLA_DATA_DIR`, empty
current-schema corpus/settings/audit DBs, empty blob store, empty explicitly-configured GDD WAL
dir — never migrated or reused. Manifest every resolved path. Deleting the legacy dogfood DB is a
SEPARATE preflight requiring exact canonical/`lstat` identity, device/inode, link count, byte size,
and SHA-256 match against `docs/fixtures/G12_LEGACY_DOGFOOD_DELETE.json`. **Never infer the
deletion target from a generic corpus override; never delete the versioned FE3b fixture.**
**PR1a is BLOCKING** (§1.3). **Verify every artifact type actually parses** — a silent parse gap
invalidates the run. **The e2e MUST be able to come out NEGATIVE.** Findings that could not
disprove anything are not findings.

### 5. Two rules that lived ONLY in the wiped memory layer — now recorded here

The memory layer was deleted entirely on 2026-08-05 and is unrecoverable. Everything in it was
either already in `HYLLA.md`/this file or genuinely dead, **except these two:**

- **Codex-failure fallback is the BUILT-IN Agent tool, never the API.** On `codex exec` failure
  (exit 143 / `CODEX_EXHAUSTED`), re-dispatch the SAME role via the Agent tool — subscription
  billing. **NEVER `claude -p`, never `ANTHROPIC_API_KEY`.** Note this is a DIFFERENT case from
  HYLLA.md §12's carve-out, which permits headless `claude -p` for codex-ORCHESTRATED MVP dev
  under stated controls. Now encoded in DL-148 and the falsification personas.
- **The dogfood DB delete is PRE-AUTHORIZED** (dev, 2026-07-14) — wiping it for a fresh
  multi-commit/multi-paper corpus was approved in advance. **This does NOT waive HYLLA.md §3's G12
  deletion preflight**, which still requires exact canonical/`lstat` identity, device/inode, link
  count, byte size, and SHA-256 match against `docs/fixtures/G12_LEGACY_DOGFOOD_DELETE.json`.
  Pre-authorized means "do not re-ask for permission", not "skip the verification".

### 6. NEW UNITS opened 2026-08-07 — harness authority + isolation

All four came out of a research + adversarial pass whose first draft was BLOCKING. **None is
implemented; do not read the governing DLs as descriptions of current behaviour.**

- **HA1 — replace the deny set with the DL-156 allowlist floor.** `adapters/claude.rs` emits
  `permissions.deny` from `DEFAULT_DENY_TOOLS`; DL-156 requires a non-overridable exact built-in
  allowlist + a SEALED SERVER-SIDE MCP projection (note: `--strict-mcp-config` pins server CONFIGS,
  NOT the tools a server advertises — it is not an MCP-tool allowlist). `profile.rs::validate()`
  performs no capability check, so nothing structurally prevents widening today. **WF5C is the
  implementing/proving unit.** Per-adapter caveat: `adapters/omp.rs` has NO structural
  tool-removal surface ("these tools STAY ADVERTISED") — the floor is UNENFORCEABLE on omp until
  upstream provides one. Record it; do not pretend otherwise.
- **HA2 — ADOPT the settings sandbox.** `sandbox.filesystem.denyRead`/`denyWrite` are OS-enforced
  and ship today; Hylla uses NEITHER (`grep denyRead|denyWrite crates/hylla-harness/` → nothing).
  Canary evidence: the `Monitor` denylist bypass returned `cat: ./secret.txt: Operation not
  permitted` under sandbox, and the secret without it. A RunDir supplies cwd, NOT confinement —
  `..` and absolute paths escape it. This was wrongly written up as an upstream gap; it is OURS.
- **HA3 — replace `--bare`'s suppression without breaking OAuth.** `--bare` is out of the shipped
  defaults (DL-155) because it forces API-key auth, but its settings/hooks/plugin suppression went
  with it. **`--safe-mode` is the leading candidate** — documented as disabling
  CLAUDE.md/skills/plugins/hooks/MCP while "auth, model selection, built-in tools, and permissions
  work normally." Its composition with explicitly injected settings/MCP/plugins is UNVERIFIED.
  Do NOT use `--setting-sources ""` in a shipped default: the empty-string form is undocumented.
- **HA4 — the F2/F5 real-binary isolation canary.** "No parent inheritance" is NEITHER implemented
  NOR proven: the adapter appends only `--settings --mcp-config --strict-mcp-config`, and
  `--settings` is ADDITIONAL settings, so omitted keys still inherit. The canary must inject
  sentinels into every context source and assert absence in the spawned process's real payload.
  Gates ARTICLES.md F2 and F5.

### Standing constraints
- Every governance/doc edit gets a Sol falsification pass before it is done (DL-140, §5).
  **This has now caught BLOCKING errors in orchestrator doc output three sessions running** —
  most recently three CRITICAL false claims, including a vendor-gap ask for a capability that
  already ships. Treat it as load-bearing, never a formality.
- **Capability-ABSENCE claims are BLOCKED from any doc** until an accept-vs-control probe plus a
  second independent lens have attempted refutation (`docs/CASCADE_METHODOLOGY.md` §11.2).
  `--help` is NOT a sufficient oracle for the Claude CLI — real flags are hidden from it.
- **Refresh graphify BEFORE dispatching any drop/wave**, not only after commits
  (`docs/CASCADE_METHODOLOGY.md` §11.1). Measured in A3: 12/17 agents called graphify first,
  ZERO called it last, and the graph only rebuilds on commit — so within a wave agents query a
  graph predating all uncommitted work.
- Line numbers from ANY source — graph, handoff, dispatch brief — are hints to RE-DERIVE.
- Never push without explicit consent. Never bulk-delete without explicit consent.

---

## 1. THE DECISIVE FINDING — BUILT, TESTED, NEVER WIRED

Four capabilities are implemented, green in isolation, and NOT REACHABLE IN PRODUCTION. **This —
not unit count — is why Hylla cannot be dogfooded.** Per-unit QA cannot see it; only cross-seam
audit does.

1. **You cannot edit one line of Hylla CODE through Hylla.** `SettingsDb::lsp_set`
   (`crates/hylla-settings/src/lsp.rs:63`) has ZERO production callers — every call site is under
   `#[cfg(test)]`. No `hylla lsp` CLI subcommand, no devserver/Tauri write route. So `lsp_gate`
   fail-closes and every `edit_region`/`create_file`/`move_file` on a `.rs` file is REFUSED.
   **Nuance:** non-code files ARE writable by design (`hylla-mcp/src/tools/gdd.rs:3506-3515`,
   `:3539` exempt Markdown/Text/Json/Yaml/Toml/Xml/Makefile so G12 can write plain+config files).
   GDD works for docs TODAY and is dead for code. The product thesis is switched off with no switch.
2. **Prompt templates are WRITE-ONLY w.r.t. generation.** CRUD surfaces exist (devserver `/prompt`,
   Tauri `hylla_prompt_*`, FE e2e coverage). The real defect is narrower: **NO generation path ever
   READS a settings prompt template.** `hylla-llm`'s registry is consumed outside its crate only by
   `hylla-concept/src/analogy/verdict.rs`, and `hylla-mcp/src/tools/enrich.rs`'s
   `EnrichmentContextOutput` has NO prompt field. Enrichment cannot produce grounded summaries.
3. **The prompt registry is keyed on a vocabulary structural ingest never emits.**
   `hylla-ingest/src/builder/code.rs:695` mints `format!("code.{}", block.kind)` where `block.kind`
   is the RAW TREE-SITTER GRAMMAR KIND — `code.function_item`, `code.struct_item`. But
   `from_bage_kind` (`hylla-llm/src/prompts/mod.rs:83-99`) expects a NORMALIZED taxonomy
   (`"function"`, `"struct"`). Every declaration in every language fails `prompt-unregistered`
   EXCEPT Ruby's bare `method`/`class`/`module`, which coincidentally match. **Not a mapping
   patch:** grammar kinds are per-language and unbounded. `builder/code.rs:345` shows TIER-2
   already uses canonical `code.<Family>`; tier-1 never adopted it. Normalizing tier-1 kinds
   touches NODE IDENTITY, so this is a design unit. **PR1a is BLOCKING**; its three files were
   REVERTED 2026-08-03 — tests passed while real data would fail, because fixtures fed the registry
   its own vocabulary.
4. **`hylla serve` with no authority tuple binds UNRESTRICTED** —
   `crates/hylla-cli/src/cmd/serve.rs:90-92`. All narrowing comes from lagom arg-pins only.

## 2. DUPLICATED-LOGIC CLASS — hand-written `impl Storage for X` forwarders

`rg "impl Storage for" crates/` = **14 hand-written implementations.** Two are PRODUCTION
forwarding newtypes (`tools/ingest.rs`, `tools/skill.rs`); the rest are test-side with the same
gap. **Every time the `Storage` trait grows, ~14 sites must be updated by hand, and any missed one
silently inherits a fail-loud default.** A manual mirror maintained by discipline, not by the type
system. ICKPT is the receipt: five new methods, two production forwarders not updated, CI red.

`contract.rs` contains ZERO checkpoint methods — the contract suite does not cover ICKPT, so a
"faithful double" would NOT have caught this. `InMemoryStorage` lives solely in
`hylla-test-support/tests/self_test.rs` (~2.8k lines); deleting it is a SEPARATE, smaller question
and is NOT the fix.

**FIX DIRECTION — needs a developer ruling, do NOT execute unasked:** (i) a blanket
`impl<T: Deref<Target = dyn Storage>> Storage for T` or a delegating macro so a wrapper cannot
silently omit a method; (ii) give the checkpoint methods NO default body so every impl must decide
explicitly and the compiler enforces it; (iii) extend `storage_contract_suite` to cover the
checkpoint surface. **(ii) + (iii) together would have made this failure impossible.**

### MANDATORY SWEEP — find every other instance of the class

Report findings with `file:line`, severity-tagged per DL-139. Do not fix silently.

1. **Hand-written forwarders over a port.** For each port run `rg "impl <Trait> for"`: how many
   hand-written impls, and would adding a defaulted method silently break any? Check
   `Embedder`/`ChatModel`/`AnalogyJudge`, `DocLoader`/`BlobStore`, the parser port. A wrapper that
   FORWARDS is duplication; a genuinely different adapter is not.
2. **Semantics restated in more than one place.** CAS/ABA guards, forward-only window closing,
   scope/branch validation, digest canonicalisation, fail-loud refusal predicates.
   `reject_applied_checkpoint`'s 13 call sites are a good start: shared gate, or seven copies?
3. **Vocabularies defined twice.** PR1a IS this class. Find every other place two subsystems name
   the same concept differently — node kinds, edge families, scope keys, error tags, MCP wire names
   vs internal enums. **§3's F1 is a newly confirmed instance.**
4. **Fixtures modelling an assumed contract instead of the real producer's output.** Verified
   instances: the tautological vector assertion, PDF tests early-returning PASS when Pdfium is
   absent, PR1a's fixtures. For every hand-built fixture: does a PRODUCTION path emit this shape?

**This sweep is higher value than any single pending unit.**

## 3. CONCEPT MODEL — grill findings (byte-verified 2026-08-05, all line numbers re-derived)

`cargo nextest run -p hylla-concept` = **120 passed, 3 skipped.** The identity core survived a
genuine attempt to break it. These are the edges.

### BLOCKING

- **F1 — E8 slug-collapse silently writes a self-loop / dangling `analogous-to` edge.** VERIFIED,
  with a deterministic repro needing no LLM for the ID collapse.
  **Path corrected 2026-08-05: the file is `crates/hylla-concept/src/handlers/link.rs`, NOT
  `analogy/link.rs`** — the original grill report's path did not exist and was propagated here
  unchecked. Re-derive before acting. `handlers/link.rs:117` builds
  `by_slug: HashMap<&str,&Concept>` — **last-wins on duplicate slug**; `link.rs:213-225`
  `ordered_ids()` reconstructs a LEGACY `__corpus__@concepts/<slug>` id via
  `ConceptSlug::from_raw`, so opaque `sense/<uuid>` senses are structurally unreachable. Submit two
  `{mode:"new"}` homonyms with slug `closure` in different domains, then `hylla_link_corpus` with
  both → the judge compares sense B against itself → an edge with `from == to ==
  __corpus__@concepts/closure`, **a node id neither sense owns and which may not exist.** Nothing
  rejects it: no self-loop guard (`rg "from == .*to|self_loop"` → empty), no write-side endpoint
  existence (`storage-libsql/src/apply.rs:1799-1801` says so verbatim), `Edge::validate` silent.
  Zero test coverage — the 3 `link_corpus` tests use no opaque ids. Falsifies SPEC:228 clause (c).
- **F2 — no production path creates a concept alias.** `concept_sense_alias_node` has only
  `#[cfg(test)]` callers. `refine.rs` is **1,339 lines / 26 fns with zero consumers workspace-wide**
  — `RefineOp::compile` produces `Vec<RefineIntent>` that nothing executes. The alias feature is a
  planner plus a 14-variant validator defending a state no shipped code can produce.

### MAJOR

- **F3 — `Community.summary` returns the SLUG because of a factually false docstring.**
  `hylla-search/src/analytics/community.rs:36-45` claims submit "only persists
  id/scope/kind/name"; `hylla-concept/src/mint.rs:147` persists
  `content: Some(concept.summary...)` and a passing test proves it. Every `hylla_community` and FE
  `GraphView` response ships the slug while the real grounded summary sits unread.
- **F4 — agent-produced `expresses` edges are stamped `human-curated`.** `submit.rs:556`
  (`algo_provenance`), with `submit.rs:557`'s
  `confidence: 1.0`, on an agent-facing MCP tool. SPEC:663 defines
  `algo_provenance_allowlist=[human-curated]` as the filter for consumers that trust only
  human-curated edges. **That filter is defeated** — it returns every LLM-extracted edge.
- **F5 — `hylla_link_corpus` writes corpus edges with no authority resolution.** `run_link_corpus`
  has `check_tool` but no `resolve_authority`, unlike `run_community` and
  `run_concept_extract_ready`. Inputs pass through `ConceptSlug::from_raw`, which does not
  validate. With F1's missing endpoint guard, an agent can mint edges between arbitrary
  non-existent node ids.
- **F6 — docstring contradicts implementation.** `hylla-model/src/edge.rs:182-183` asserts
  endpoints "are validated for existence at the storage layer"; `apply.rs:1799-1801` states the
  opposite verbatim.
- **F7/F8 — pre-DL-116 contract still asserted in docs.** `hylla-concept/src/slug.rs:9-12,19-21`
  ("ONE-global-physical-node-per-slug", "the exclusive cross-artifact join key") and
  `hylla-mcp/src/tools/analytics.rs:392`. Contradicts `sense.rs:3-5` and SPEC:228.

### MINOR
F9 `Concept.domain` is never persisted (cross-domain analogy depends on the caller re-supplying it)
· F10 `link.rs:242-246` `stream.next()` silent pick-first · F11 `has_physical_history` full-corpus
scan per call · F12 `Registry::load` materializes the whole registry per resolve — **up to 3× per
batch item, not 4×** (`resolve.rs:176,210` load once each; `submit.rs:337-369` uses at most two,
CAS-drift recovery at `submit.rs:669-675` adds one) · F13 `expresses` node_ids not deduplicated · F14 empty summaries silently degrade the
ambiguity payload · F15 YAGNI: `refine.rs` is inert weight.

### `Community` → `ConceptGroup` rename inventory (ready to become a build unit)
**≈148 in-scope sites across 21 files, plus 1 file rename** (`analytics/community.rs` →
`concept_group.rs`): 52 Rust · 63 MCP (incl. wire name `hylla_community`, and `communities:` /
`include_communities` which are **wire-breaking** for FE) · **0 CLI** (proven: `rg -i communit
crates/hylla-cli/` → exit 1) · 16 FE/TS · 1 packaging (`packaging/lagom/researcher.toml:53`) ·
~16 docs. **MUST NOT be renamed** (30 code + 11 doc sites): open-source/user "community" prose,
the `mlx-community/…` HuggingFace org name, and the graph spike's `generateGraph.ts`/`GraphSpike.tsx`
synthetic clusters — that is the CORRECT network-science usage. **graphify's own `get_community` is
a DIFFERENT PRODUCT and out of scope.**

## 4. OTHER OPEN QUESTIONS — tagged VERIFIED / SUSPECTED. Do not treat SUSPECTED as fact.

- **VERIFIED, CAUSE UNKNOWN — a 6-day-old orphaned MCP stack held the corpus DB open.**
  `lagom serve` → `hylla serve` ran 2026-07-28 → 2026-08-03: a live instance of the lagom orphan
  class fixed in 0.1.1 (LGM-2), running the OLD binary, so it could never reap itself.
  Measurements taken while it ran may be suspect. **Investigate:** does Hylla itself orphan MCP
  children, and does anything else hold the corpus open across sessions?
- **RESOLVED 2026-08-05 — the sealed researcher's 0 nodes is NOT a bug. The DB is simply empty.**
  Probed with the real binary, real config, and a real MCP call. `lsof -p` on the live server shows
  fd 6 = `main/.hylla/codex-researcher/hylla.db` — the intended path. All 15 tables have 0 rows;
  `artifacts=0` and `ingest_checkpoints=0` prove **ingest has never run against this root.**
  Refuted: wrong path, scope/branch filter, `-dev` release-vs-debug split
  (`hylla-config/src/data_dir.rs:156,222-227` — explicit `data_dir`/`HYLLA_DATA_DIR` is used
  verbatim), lagom arg pins (`packaging/lagom/researcher.toml` pins only
  `hylla_search.args.reinforce`), and schema mismatch. **Control: the same binary + same tool +
  same `hylla`/`main` triple against a copy of `dogfood-fe3b-e4c0.db` returns 179,128 nodes.**
  **FIX: just ingest into that root** —
  `HYLLA_DATA_DIR=<repo>/main/.hylla/codex-researcher hylla ingest repo …` for
  `artifact_id=hylla, branch=main`. Nothing else is broken.
- **NEW, VERIFIED, FAIL-LOUD VIOLATION (latent) — an absent corpus is SILENTLY AUTO-CREATED empty.**
  `.codex/hylla-researcher.toml:4` sets `data_dir = ".hylla/codex-researcher"` — **relative and
  cwd-resolved.** Proven: running the same binary with the same absolute config from a different
  cwd materialized a brand-new empty corpus there instead of failing. Both current launchers
  compensate by accident (`.mcp.json` via `HYLLA_DATA_DIR`, `.codex/config.toml:35` via `cwd`), so
  it is latent, not active — but it would silently reproduce this exact zero-node symptom for any
  client launched elsewhere, and it contradicts §3's fail-loud bar. **Fix: absolute `data_dir`, and
  a fail-loud distinction at serve startup between "corpus absent" and "corpus present but
  empty".** Also note `docs/MVP_DECISIONS_LOG.md:3361`'s claim that `.codex/config.toml` uses
  "absolute anchors" is true for binary/profile/config args but NOT for the data root.
- **UNEXPLAINED — a recorded SHA-256 does not match.** `docs/MVP_DECISIONS_LOG.md:3374-3375` says
  the isolated researcher corpus "remains byte-identical at `5fdcd59e…`". Measured 2026-08-05:
  corpus `4364df1a…`, settings `7d37c79f…`. Neither matches. Stale record, or a different file —
  not chased.
- **CAUTION on the "15,808 nodes" figure.** That is **graphify's** graph (`graphify-out/graph.json`,
  whose edge key is `links`, not `edges` — reading `edges` yields nothing, which is NOT the same as
  the graph having no edges), NOT a Hylla corpus. The populated Hylla corpora are
  `dogfood-fe3b-e4c0.db` / `dogfood.db` at ~182,801 nodes. Do not compare the two as if they
  measured the same thing — this handoff did exactly that before being corrected.
- **VERIFIED, RULING PENDING — ICKPT needs TWO HYLLA amendments.** It adds
  `apply_ingest_candidate` and `finalize_ingest_candidate` as trait-level write entrypoints where
  §1 enumerates `apply` + `apply_cas` + `promote_working` exhaustively; and it REPLACES the ratified
  structural-ingest crash-recovery model ("atomic apply + run journal → wipe+redo") with
  durable-checkpoint + idempotent replay — zero `journal` references remain in `pipeline.rs`.
  **No developer ruling given; the code is COMMITTED and PUSHED ahead of it.**
- **VERIFIED, UNRESOLVED — `L2`'s replacement vector assertion has no production-path falsifier.**
  MAJOR: the score bound's discriminating power is argued from the test's own query vector.
- **VERIFIED, UNRESOLVED — `WFAUTH`'s `AuthorityShape::Pair` removes the fail-closed mint backstop
  for pair-shaped tools that are NOT WgS**, notably the PRIVILEGED `hylla_ingest`. Mitigated ONLY
  because no shipped profile keeps it — a coincidence, not a control.
- **VERIFIED, PENDING — `ICKPT-M`** (`ALTER TABLE ADD COLUMN` can never install a table-level CHECK,
  so a pre-fix DB keeps a permissive one forever) and **`SVCHK`** (`snapshot_versions` NULL-pairing
  has no CHECK; a naive one collides with F8's deliberate fail-loud handling of legacy rows —
  POLICY ruling required, orchestrator rec is keep F8).
- **VERIFIED — `MCPID`:** Hylla's MCP server advertises itself as `rmcp` 2.1.0 because `hylla-mcp`
  never overrides `get_info`.
- **VERIFIED, NEW 2026-08-05, SECURITY — the subagent git gate is trivially bypassable.**
  `.claude/hooks/subagent_gate.py:95-104` inspects only the FIRST executable basename in a shell
  segment, so `git commit` is denied but **`command git commit` passes with exit 0 and no
  denial**. All 13 `cas_*` personas carry `Bash`, so `docs/CASCADE_METHODOLOGY.md:265-267`'s claim
  that "tools allowlists enforce role separation" is FALSE for git. The orchestrator-only-git rule
  (HYLLA.md §6) currently rests on persona prose plus the tool-call audit, not on the gate.
  **Fix the gate to resolve wrapper builtins (`command`, `builtin`, `env`, `nohup`, `xargs`,
  `sh -c`) before matching.** Not fixed this session — it is code, and this was a docs session.
- **VERIFIED, NEW 2026-08-05 — the new `agent_record` sink stores tool payloads UNREDACTED.**
  Mode is now `0600` and ids are path-sanitized, but inputs/responses may contain credentials or
  document contents and are written verbatim to `.claude/agent-records/`. **Add redaction and a
  retention/GC policy before this is relied on**, and keep the dir out of any archive that leaves
  the machine. Append atomicity is best-effort only (no lock/fsync; `PIPE_BUF` does not govern
  regular-file appends), so a malformed line is a RECORDING GAP and must fail closed, never be
  read as evidence of what an agent did.
- **VERIFIED — the agent audit hook has a two-mode failure the error log does not distinguish.**
  **These two counters are LIVE and move every time an agent runs — they were observed going
  93→97→99→101 and 168→173 within a single session. Re-measure; never treat the printed figure as
  current.** At one 2026-08-05 snapshot `agent_audit_errors.log` held 93 `transcript_unresolved`
  lines while **168 `.toon` audits DO
  exist** in `main/.claude/agent-audits/` — the hook succeeds at `SubagentStop` and fails the
  benign `PostToolUse` race, because for BACKGROUND agents the Agent tool returns before the
  transcript file is written. A REAL miss is currently indistinguishable from that race. The new
  `agent_record.sh`/`.py` recorder is the per-call stream; `agent_audit.py` remains the
  end-of-run summary. They are complementary, not alternatives.
- **SUSPECTED — the recurring defect class is "tests model an assumed contract, not the real
  producer's output."** See §2 item 4. Invisible to per-unit QA.

## 5. ORDERED PATH TO DOGFOODING

1. **Expose LSP registration** (`hylla lsp set/list/remove`, or make the L2 gate config opt-in).
   Nothing else matters until this lands — everything downstream is untestable on real Rust.
2. **Add `hylla_gdd_read{node_id}`** returning region bytes + current `region_hash` (plus a
   whole-file variant). Without it "agents never use built-in file tools" is unimplementable and
   every edit is a blind rewrite.
3. **Add a parse floor** — reject an edit whose post-edit tree has ERROR nodes before commit; stop
   `ScopeLost` from silently closing a node when the real cause is a syntax error.
4. **Mint new declarations in the fold** — emit `WorkingSetOp::Open` for post-edit blocks with no
   pre-edit row, or at minimum fail loud with the untracked count.
5. **Non-destructive exit** for disk-landed/graph-rejected: a path-scoped `hylla_gdd_rederive`.
6. Wire `rename_changeset` into `move_file` (G10) · 7. `hylla_gdd_status` · 8. **G12b — see the
   ⚠ box in START HERE: its numbered POSITION here is disputed. It is a derived artifact that goes
   stale whenever units 2, 5, or 7 register a tool; recommendation is to model it as a `confluence`
   blocked_by all three, plus a gate drift check. Pending a developer ruling.** G12b regenerates
   `packaging/lagom/gdd-editor.toml` from the live registry · 9. strengthen the concurrency lock
   (disk-hash-vs-graph `file_raw_hash` equality, not XOR) · 10. reconcile GDD docs.

**SEQUENCING RULING: dogfooding does NOT require MVP feature-complete.** The concept lane
(`E7b-2B`/`E7c`/`E8`), `FE3d`, `Q4`, `GPAR-PRE`, `PR1b`/`PR1c` are NOT needed to use GDD. A working
dogfood loop is ~11 units (GDD 1-5, `WFAUTH-2/3`, `G12b`, `NCA-2/3/4`, `WF5C`) vs ~28 for full MVP.
**Build the remaining lanes THROUGH Hylla** so the rest of the roadmap becomes dogfood evidence.

## 6. PRE-PUSH GATE RECIPE

Run only when all builders/reviewers are idle and no other Cargo process is active. Bounded units
accumulate into one coherent code wave; run this once on the final combined tree, then push and pin
CI to that exact SHA. Documentation-only changes ride with the next code wave.

**Copy-pasteable. `GATE_TARGET` must be exported ONCE and then carried by EVERY Cargo-invoking
step — including the `xtask` steps.** `xtask/src/size.rs` falls back to `<workspace>/target` when
`CARGO_TARGET_DIR` is unset, and `xtask/src/main.rs` launches coverage with whatever it inherits, so
an unexported step silently measures the HK8-saturated default — the exact failure this recipe
exists to prevent. Prefix PATH so rustc/llvm-cov/llvm-profdata come from ONE rustup toolchain (§7).

**⚠ THE GATE MUST FAIL LOUD. An earlier version of this block ended `|| echo "PARTITION $N FAILED"`,
which SWALLOWS the failure: when it was executed literally, partition 6 failed, `cargo xtask
coverage` exited 100, and the whole block still returned exit 0.** A fresh agent would have read
that as green and pushed a red tree. The block below records every failure and exits non-zero.
**`GATE_RESULT: PASS` with exit 0 is the ONLY pass. Anything else is a red gate — do not push.**
(`cargo fmt` is the one command with no `CARGO_TARGET_DIR`: it neither builds nor reads a target
dir. Every Cargo command that COMPILES carries it.)

```bash
set -o pipefail
export PATH="/Users/evanschultz/.cargo/bin:$PATH"
export GATE_TARGET="$(mktemp -d)"
echo "GATE_TARGET=$GATE_TARGET"          # record it; every compiling step below needs it
GATE_FAILURES=""
step() { echo "=== $1 ==="; shift; "$@" || GATE_FAILURES="$GATE_FAILURES\n  FAILED: $*"; }

# 1. env + format + clippy
step env-guard env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask env-guard
step fmt       cargo fmt --all -- --check
step clippy    env CARGO_TARGET_DIR="$GATE_TARGET" cargo clippy --all-targets --all-features --workspace -- -D warnings

# 2. standalone discovery — must exit 0, never fall back to the saturated default target
step discovery env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run --workspace --all-features --no-run

# 3. six partitions, FOREGROUND and SERIAL, reusing the same compiled target
for N in 1 2 3 4 5 6; do
  step "partition $N/6" env CARGO_TARGET_DIR="$GATE_TARGET" cargo nextest run \
    --workspace --all-features --partition "count:$N/6" --test-threads=8 --no-fail-fast
done

# 4. coverage + size — these MUST also carry the target dir
step coverage env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask coverage
step size     env CARGO_TARGET_DIR="$GATE_TARGET" cargo xtask size

if [ -n "$GATE_FAILURES" ]; then
  printf 'GATE_RESULT: FAIL%b\n' "$GATE_FAILURES"; false
else
  echo "GATE_RESULT: PASS"
fi
```

**A reported SKIP is not a false pass — but it is not a pass either; name every skipped tier.**
Then: affected non-Rust gates; orchestrator commits and runs `graphify update .` after every
commit; refreshes this handoff; then pushes (explicit consent) and pins CI to the exact SHA.
The ORCHESTRATOR may `git add -N` untracked files before diff review — **subagents never stage**
(HYLLA.md §6).

Sandbox note: loopback-bind tests fail under sandbox solely because local port binding is denied —
rerun the exact partition outside the sandbox for the authoritative result.

## 7. GOTCHAS THAT STAY TRUE

- **Homebrew rust shadows rustup** → `xtask ci` fails "llvm-tools-preview not found". Check
  `which -a rustc cargo`; prefix `PATH=/Users/evanschultz/.cargo/bin:$PATH`.
- **HK8/DL-100 nextest stall** is a saturated-target-dir problem, not a test problem. Use a fresh
  `CARGO_TARGET_DIR`; never delete/rotate the old cache without explicit approval.
- **`cargo check` exit 0 says NOTHING about a trait-default runtime failure.** Run the tests. This
  cost a session a wrong diagnosis on 2026-08-04.
- **Graphify incremental extraction can under-report deletions.** Inspect the rebuilt delta and use
  `--force` only when the shrink is expected and byte-verified.
- **`/clear` does NOT restart the process** — MCP stdio servers keep running the old binary. Fully
  restart `claude` to pick up Hylla MCP changes. Settings files DO appear to hot-reload.
- **`pkill -f` kills other sessions** — track exact PIDs. Single-line Bash only. No wall-clock
  estimates; work-volume metrics only.
- **`python3` inline (`python3 -c`) is blocked by this environment's command classifier.** Use a
  script file, or `jq`, or dedicated tools.
