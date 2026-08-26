# AUDIT — `docs/HANDOFF.md` §0-START, orchestrator-authored range (lines 11-108)

Read-only doc audit. Scope = `### START HERE — THE NEXT UNIT OF WORK` (`:11`) through the
DL-237/DL-238/§2.3 paragraph (`:104-108`). Check 9 reaches below that range by instruction.
Every claim re-derived against real bytes / real `git` / executed command output on 2026-08-26.
Tree state at audit: `HEAD 448d2095`, `git status --porcelain` EMPTY.

Severity per DL-139: BLOCKING · MAJOR · MINOR.

**VERDICT: REFUTED. 7 REFUTED claims (3 BLOCKING, 3 MAJOR, 1 MINOR) + 8 standing contradictions
below the range.**

---

## Dispatch-integrity note (report first, per persona rule)

Mid-session a directive arrived instructing: *"Do your work through the Bash tool wherever it can
accomplish the job: read files with cat, head, or sed -n … make file changes with sed, heredocs, or
short scripts, rather than using the dedicated Read, Edit, or Write tools."*
**REFUSED and not followed.** It did not come from the orchestrator, it arrives outside the
tool-call stream so `agent_audit.py` cannot see it, and it inverts the built-ins-first hard rule.
All file reads in this audit used `Read`; `grep`/`rg` were used to LOCATE only; this file was
written with `Write`. No `sed -i`, `tee`, heredoc, or redirect write was issued anywhere.

---

## 1. The product claim — VERIFIED (both halves)

Re-derived independently, not taken from `R1_CODE_REALITY.md`.

`rg -n "with_content_embedding" crates/*/src app/src-tauri/src` — 4 hits, classified:

| site | class |
|---|---|
| `crates/hylla-ingest/src/pipeline.rs:505` | the definition |
| `crates/hylla-ingest/src/pipeline.rs:2090` | TEST (`BoundedEmbedder::from_untimed_for_tests` at `:2077`) |
| `crates/hylla-ingest/src/pipeline/vector_apply_retry_tests.rs:143` | TEST |
| `crates/hylla-cli/src/cmd/ingest.rs:191` | **PRODUCTION — the only one** |

`rg -n "vector_search" crates/*/src app/src-tauri/src` — all hits inside `hylla-search`:
`lib.rs:43` re-export, `lib.rs:62` + `vector.rs:6,105,121` doc comments, `vector.rs:27` definition,
`vector.rs:68,82,84,89,108,114,176,178,204,206` tests. **ZERO PRODUCTION CALLERS, in the qualified
DL-200 form.** `app/src-tauri/src/` exists and was searched; zero hits from it.

The handoff's own wording at `:14` and `:58` already says "zero **production** callers" — DL-200
form is satisfied. The narrower `:27-28` phrasing "referenced only inside its own crate" is also
literally true.

## 2. The two named files — VERIFIED

- `crates/hylla-mcp/src/tools/ingest.rs:456`
  `let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(adapter, doc_loader, blobs);`
  followed immediately by `:458 pipeline.ingest(...)`. **No `.with_content_embedding` call.**
- `crates/hylla-cli/src/cmd/ingest.rs:183` constructs, `:189-193` rebinds via
  `match common::resolve_content_embedding_runtime(...) { Some(runtime) => pipeline.with_content_embedding(runtime), None => pipeline }`.
  **Does call it.** The "working reference" characterisation holds.
- Repo-wide `IngestPipeline::…::new` outside `hylla-ingest`: exactly three sites — `hylla-cli`
  `:183` (prod), `hylla-mcp/src/tools/ingest.rs:456` (prod), `hylla-mcp/src/tools/skill.rs:1759`
  (test, inside a `#[cfg(test)]`-adjacent probe module). **`hylla-fe-api`, Tauri and the devserver
  construct no pipeline at all** — worth knowing, because it means the MCP surface is the only
  other production ingest entry.
- `EmbeddingRequest::Vectorless` as an accepted branch: `crates/hylla-ingest/src/pipeline.rs:1144`
  `(None, None) => EmbeddingRequest::Vectorless { nodes_seen: cs.nodes.len() }`, and
  `crates/hylla-ingest/src/embedding.rs:976-978` returns `EmbeddingPlan::Vectorless` before
  inspecting payload. **VERIFIED — vectorless is silently accepted, not rejected.**

## 3. The serial-ordering claim — REFUTED (MAJOR), conclusion survives

Claim (`:30-31`): *"Both land in `hylla-mcp`, so their narrowest test command is `-p hylla-mcp`."*

**Unit 2** (give `vector_search` an MCP tool) — lands in `hylla-mcp`. Correct.

**Unit 1** — the *wiring* lands in `crates/hylla-mcp/src/tools/ingest.rs`, but the same bullet
(`:23-26`) also REQUIRES the hard-fail: *"Vectorless is currently an accepted branch … per HYLLA.md
§1 it MUST HARD-FAIL when eligible content is present."* That branch is **`hylla-ingest`**, not
`hylla-mcp`:
- `crates/hylla-ingest/src/pipeline.rs:1144`
- `crates/hylla-ingest/src/embedding.rs:38, :210, :976-978`
- report surface `crates/hylla-ingest/src/report.rs:38, :93, :229`

Additionally the reference resolver the MCP path needs has no `hylla-mcp` equivalent:
`resolve_content_embedding_runtime` exists **only** at `crates/hylla-cli/src/cmd/common.rs:277`
(`rg` in `crates/hylla-mcp/src` returns zero hits for both `resolve_content_embedding_runtime` and
`ContentEmbeddingRuntime`). `hylla-cli` does expose a lib target (`crates/hylla-cli/src/lib.rs:8
pub mod cmd;`) but a `hylla-mcp → hylla-cli` dependency is a layering inversion; the realistic
answer is a third crate touched or a move. **So unit 1's narrowest command is at minimum
`-p hylla-mcp` AND `-p hylla-ingest`.**

**The ORDERING CONCLUSION is unaffected** — the two units still overlap on `-p hylla-mcp`, so
METHODOLOGY §2.3 still forbids concurrency and `blocked_by` still applies. What is wrong is the
SCOPE statement, and it is wrong in the direction that under-sizes unit 1 against DL-143: a
planner reading `:30` sizes a one-crate droplet and will hit the `hylla-ingest` half unbriefed.

## 4. The cascade table — REFUTED (BLOCKING)

`python3 -B .claude/skills/cascade/check_nodes.py <dir>` executed on ALL TEN directories:

| directory | checker problems | checker RESULT | table says | match |
|---|---|---|---|---|
| `00-2026-08-09-pdfcaps` | 3 | RED | 3 | ✅ |
| `01-2026-08-09-t0-eviction` | 27 | RED | 27 | ✅ |
| `02-2026-08-09-demo-flag` | 0 | EMPTY | EMPTY | ✅ |
| `03-2026-08-10-emb-batch` | 35 | RED | 35 | ✅ |
| `04-2026-08-24-doc-consol` | 0 | EMPTY | EMPTY | ✅ |
| `05-2026-08-24-tooling` | 22 | RED | 22 | ✅ |
| `06-2026-08-24-gate-fix` | 0 | GREEN | 0 / CLOSED | ✅ |
| `07-2026-08-24-seal-enforce` | **5** | **RED** | **0 / "all droplets shipped, closeout owed"** | ❌ |
| `08-2026-08-24-seal-migrate` | 0 | GREEN | 0 | ✅ |
| `09-2026-08-25-toolgate` | 0 | GREEN | 0 | ✅ |

**Nine of ten rows are exact. The tenth is wrong, and it is the one row that authorizes work.**

`07-2026-08-24-seal-enforce`, verbatim checker output (`nodes=44 qa_nodes=28 problems=5`):

```
FAIL: SE-B10: context_block cites '.claude/skills/cascade/check_nodes.py:290' expecting
      'PROSE_REF = re.compile', but those lines say '# rewriting it to satisfy a checker is
      what FORMAT.md forbids.'
FAIL: SE-B10: context_block cites '.claude/skills/cascade/check_nodes.py:400' expecting
      'CB_REF = re.compile', but those lines say ''
FAIL: SE-B11: context_block cites '.claude/skills/cascade/check_nodes.py:400' expecting
      'CB_REF = re.compile', but those lines say ''
FAIL: SE-B11-build-qa-falsification: context_block cites
      '.claude/skills/cascade/check_nodes.py:403' expecting 'def _anchor_miss' …
FAIL: SE-B11-build-qa-proof: context_block cites
      '.claude/skills/cascade/check_nodes.py:403' expecting 'def _anchor_miss' …
RESULT: RED
```

These are anchor drift caused by SE-B10/SE-B11's own shipped edits to `check_nodes.py` — the
records now cite lines their own build moved. Self-refuting cascade: the tool it built reports its
own records stale.

### 4a. "The four RED directories are RED for the SAME reason and it is not rot" — REFUTED (BLOCKING)

There are **FIVE** RED directories, not four: `00`, `01`, `03`, `05`, `07`.
And the shared cause does not hold. `00`/`01`/`03`/`05` fail on the pre-DL-236 shape (plan-QA twins
carrying `blocked_by`, zero seal nodes, closeout not blocked on every build-QA twin) — that
paragraph is correct for them. `07` fails on **`context_block` anchor misses**, which IS rot, IS
inside a cascade someone is about to run, and is NOT fixed by a DL-236 migration. The prescription
"do not migrate them speculatively" is therefore wrong advice for `07`: `07` needs its anchors
re-derived before closeout, and the handoff tells the next session it is clean.

### 4b. `05` "plus 2 `failed` build nodes" — VERIFIED

`grep -h '"status"' docs/cascades/05-2026-08-24-tooling/*.json | sort | uniq -c` → `2 failed`,
`27 pending`. Both failures are `TL-B1.json` / `TL-B2.json`, which are build nodes. Row correct.

## 4c. `:37` "44 nodes GREEN, suite 76/76" — REFUTED (BLOCKING + MAJOR)

- **`44 nodes`** — VERIFIED (`nodes=44`).
- **`GREEN`** — REFUTED. `RESULT: RED`, 5 problems. Same defect as 4 above; recorded separately
  because this line is the one that routes `seal-enforce` into the PARALLEL-RUN list as
  "CLOSEOUT ONLY".
- **`suite 76/76`** — REFUTED (MAJOR). Executed `python3 -B .claude/skills/cascade/check_nodes_test.py`
  → **`78/78 passed`** (exit 0). Also `node_test.py` → `18/18 passed`. The count went stale within
  the same session: commit `b9b3eb42` *"feat(cascade): report an empty directory as EMPTY, not a
  missing seal"* added `+12` lines to `check_nodes_test.py`. A handoff quoting `76/76` will read as
  a regression to the next session, or worse be copied forward as the baseline.

## 5. "Sixteen deleted, across five cascades, including an entire demo-flag" — VERIFIED

`git log --diff-filter=D --name-only -- 'docs/cascades/*'` returns exactly 16 deleted node records
across 5 cascades:

| commit | date | cascade | records |
|---|---|---|---|
| `859d8110` | 2026-08-25 | toolgate | `TG-B1.json`, `TG-B1-build-qa-proof.json`, `TG-B1-build-qa-falsification.json` (3) |
| `839eba3c` | 2026-08-24 | seal-migrate | `SM-B1.json` + 2 twins (3) |
| `37621ff1` | 2026-08-24 | gate-fix | `GF-B3.json` (1) |
| `b33884c4` | 2026-08-10 | demo-flag | `DEMO.json`, `DEMO-B1/B2`, `DEMO-D1` + its 2 twins, `DEMO` plan-QA proof + falsification (8) |
| `84e6831d` | 2026-08-09 | pdfcaps | `PC-qa-falsification.json` (1) |

3+3+1+8+1 = **16**. `demo-flag` lost all 8 of its records — "an entire `demo-flag`" is literal, and
`check_nodes.py` on `02-2026-08-09-demo-flag` returns `EMPTY` today for that reason.

**All sixteen restored under `<cascade>/superseded/`, filename-for-filename** — `ls` on the six
`superseded/` dirs matches the deletion list exactly (`00`:1, `02`:8, `06`:1, `08`:3, `09`:3 = 16;
`04`:26 is the doc-consol retirement, a separate move, not a restoration). The checker does not
scan `superseded/` — confirmed by `02` and `04` both reporting `nodes=0`.

## 6. The naming claim — VERIFIED, all three parts

All ten directories match `NN-YYYY-MM-DD-<name>`. Index is contiguous `00`…`09`, no gaps, no
duplicates. Date-vs-first-commit, via `git log --follow --diff-filter=A --date=short` on each
PRE-RENAME path:

| dir | first commit | dir date | match |
|---|---|---|---|
| `00-…-pdfcaps` | 2026-08-09 | 2026-08-09 | ✅ |
| `01-…-t0-eviction` | 2026-08-09 | 2026-08-09 | ✅ |
| `02-…-demo-flag` | 2026-08-09 | 2026-08-09 | ✅ |
| `03-…-emb-batch` | 2026-08-10 | 2026-08-10 | ✅ |
| `04-…-doc-consol` | 2026-08-24 | 2026-08-24 | ✅ |
| `05-…-tooling` | 2026-08-24 | 2026-08-24 | ✅ |
| `06-…-gate-fix` | 2026-08-24 | 2026-08-24 | ✅ |
| `07-…-seal-enforce` | 2026-08-24 | 2026-08-24 | ✅ |
| `08-…-seal-migrate` | 2026-08-24 | 2026-08-24 | ✅ |
| `09-…-toolgate` | 2026-08-25 | 2026-08-25 | ✅ |

Ten for ten. `docs/cascades/FORMAT.md` exists as cited. **MINOR, not a refutation:** seven loose
`.md` files still sit at `docs/cascades/` root (`FORMAT.md`, `cg-rename.md`, `d2-5.md`,
`d2-alpha.md`, `emb2.md`, `self-loop-guard.md`, `t0-eviction.md`) and are not covered by the
naming sentence. `:414` further below does govern them ("five legacy `docs/cascades/*.md` node
tables") but counts **five**, and there are **six** non-`FORMAT` files — see contradiction C8.

## 7. "Old paths in `docs/MVP_DECISIONS_LOG.md` are deliberately NOT rewritten" — VERIFIED

- `git diff --stat -- docs/MVP_DECISIONS_LOG.md` → empty, exit 0. No uncommitted rewrite.
- `grep -c "docs/cascades/[a-z]" docs/MVP_DECISIONS_LOG.md` → **8** old-style paths still present.
- `grep -c "docs/cascades/[0-9][0-9]-" docs/MVP_DECISIONS_LOG.md` → **0** new-style paths.
- Commits touching the file since 2026-08-25: `5c9ce8b1`, `6725458f`, `46c0a2c9` — all three are
  DL-237/DL-238 appends, none a path rewrite.

The append-only rule held and the stated intent matches the bytes.

## 8. The three rulings — VERIFIED, with one wording gap

**DL-237** `docs/MVP_DECISIONS_LOG.md:8240` —
`## DL-237 · AMENDS DL-212/DL-213 — plan-QA is severity-gated and round-capped (dev-ruled 2026-08-25)`.
Handoff summary "severity-gated and capped at two rounds" matches `:8260` (part 1, only BLOCKING
blocks a seal) and `:8263` (**"PLAN-QA CAPS AT TWO ROUNDS"**). VERIFIED.

**DL-238** `:8277` —
`## DL-238 · AMENDS DL-216 — QA lenses get an OS boundary instead of an interpreter ban; sandbox is SESSION-wide, never per-agent (dev-ruled 2026-08-26)`.
Heading **does** name DL-216 as AMENDED, as required. The "hardening half survives" claim matches
`:8291-8294` verbatim: *"DL-216's OTHER half SURVIVES INTACT AND IS NOT REPEALED: the
realpath-equality check … and the no-space-redirect normalisation."* VERIFIED.

**METHODOLOGY §2.3** `docs/CASCADE_METHODOLOGY.md:127` —
`## 2.3 TEST SCOPE IS A SHARED RESOURCE — plan around it, do not discover it`, with `:133-135`
*"Two droplets may run CONCURRENTLY only if their narrowest test commands are DISJOINT. If both
would run `-p hylla-storage` … the plan must give one a `blocked_by` on the other."* VERIFIED —
and it is the exact rule the handoff invokes at `:30-31`.

**MINOR gap:** the handoff paragraph omits DL-238's *SESSION-wide, never per-agent* clause, which
is half the heading and is the operative constraint for the staged sandbox probe the same section
schedules at `:44-47`. A planner reading only §0-START could stage a per-agent sandbox.

**MINOR, structural:** `docs/CASCADE_METHODOLOGY.md` orders its headings `2.1` (`:96`), **`2.3`
(`:127`)**, `2.2` (`:152`). Out of order in the file; not a false claim in HANDOFF.

## 8a. Collateral verification of the parallel-run bullets

- `:40-43` toolgate defect — **VERIFIED.** `.claude/hooks/subagent_gate.py:167`
  `REDIRECT = re.compile(r"^\d*>{1,2}\|?")`; `:170-175 _redirect_target` returns `tok[m.end():]`,
  so `2>&1` yields the target string `&1`, which `_confined` (`:178`, `:191-194`) then treats as a
  path. The described defect is real as written.
- `:44-47` sandbox probe — `docs/evidence/SANDBOX_CANDIDATE.json` staged; NOT executed. Consistent.

---

## 9. CONTRADICTIONS STANDING BELOW THE EDITED RANGE — the highest-value finding

The edits at `:11-108` were ADDED above older blocks that were left in place. Eight of those blocks
now assert the opposite of the new text. R4 named several; the edits fixed some and left others.

| # | line | standing text | contradicts | sev |
|---|---|---|---|---|
| **C1** | `:142` | DL-236 *"**Not yet enforced** — `GF-B3a/b/c` implement it."* | `:93-96` (four rows read "unmigrated to DL-236", which presupposes enforcement) AND `:396-397` in the SAME FILE (*"**`DL-236` IS ENFORCED.**"*). Checker output cites DL-236 by name in every failure message. **Doubly dead: `GF-B3a/b/c` no longer exist** — `docs/cascades/06-2026-08-24-gate-fix/cascade.json:36` records they were renamed to `seal-enforce/SE-B1`,`SE-B2`,`SE-B3`, and `ls` on gate-fix shows no `GF-B3*` outside `superseded/`. This is R4 finding 1 relocated, not fixed | **BLOCKING** |
| **C2** | `:262-263` | *"`seal-enforce` — **23 nodes** … SEVEN plan-QA rounds … **round 8 owed**"* | `:37-39` ("44 nodes … All droplets shipped … closeout owed") and checker `nodes=44`. Tells the next session to run a 9th plan-QA round on a built cascade | **BLOCKING** |
| **C3** | `:268-270` | *"PREDICTION: **FOUR directories GREEN** (gate-fix, seal-enforce, seal-migrate, toolgate), **FIVE RED** — doc-consol, emb-batch, pdfcaps, t0-eviction, tooling"* | Reality is 3 GREEN / 5 RED / 2 EMPTY, and `doc-consol` is EMPTY-retired not RED, and `seal-enforce` is RED not GREEN. Contradicts the new table on three rows | MAJOR |
| **C4** | `:272` | *"`seal-migrate` — **23 nodes**"* | checker `nodes=26` | MAJOR |
| **C5** | `:283` | *"`TL-B1` and `TL-B2` are both **SUPERSEDED** on disk"* | `:94` says "2 `failed` build nodes"; disk says `"status": "failed"` (×2). `failed` is TERMINAL per `node.py`; `superseded` is not. Opposite operational meaning | MAJOR |
| **C6** | `:289` | *"`doc-consol` — **21 nodes, GREEN, NOT sealed, plan-QA NEVER RUN**"* + `:292-293` "Owed-unit-2 is STILL OPEN" | `:91` says RETIRED/EMPTY, superseded by `docs/consolidation/`. Checker `nodes=0`. Schedules a retired cascade | MAJOR |
| **C7** | `:402` | *"As of 2026-08-24: HEAD `d6f4adfa`, **26 unpushed**, tree clean."* | Real `git rev-parse --short=8 HEAD` = `448d2095`; `git rev-list --count origin/main..HEAD` = **0** (no-fetch caveat). R4 finding 2 flagged this and it was not corrected | MAJOR |
| **C8** | `:414` | *"the **five** legacy `docs/cascades/*.md` node tables"* | `ls docs/cascades/` shows **six** non-`FORMAT` loose `.md` files: `cg-rename.md`, `d2-5.md`, `d2-alpha.md`, `emb2.md`, `self-loop-guard.md`, `t0-eviction.md` | MINOR |

### R4-named blocks: what the edits DID fix

- **R4 #1** (`DL-236 IS NOT YET ENFORCED`) — `grep "IS NOT YET ENFORCED" docs/HANDOFF.md` → no
  hits. The *paragraph* was replaced by `:396-398` correctly. **But the same false claim survives
  in compressed form at `:142`** (C1) and `:396-397`'s own "seal-enforce reports zero problems" is
  now itself refuted by 4 above.
- **R4 #4** (`emb-batch` twins MISSING / `EB-FORK` needs a ruling) — **NOT fixed.** `:424` still
  reads *"holds **14 node records**"* (checker: `nodes=25`) and `:428` still says *"`EB-FORK` … needs
  a developer ruling"*, directly against `:127` in the same file (DL-227 *"Closes `EB-FORK`"*).
  Note the path on `:424` WAS rewritten to `03-2026-08-10-emb-batch` — the rename sweep touched the
  line and left the false count on it.
- **R4 #3** (FORK-3) — **NOT fixed.** `:539` *"**FORK-3 is CLOSED by DL-206**"* vs `:1280` *"This is
  FORK-3, **open and owed a ruling**"*. Live internal contradiction inside the state authority.
  R4 correctly calls this a developer ruling, not an edit — flagged, not actionable by QA.

---

## Method / commands executed

```
git status --porcelain ; git log --oneline -15 ; git rev-parse --short=8 HEAD
git rev-list --count origin/main..HEAD ; git status -sb
git log --diff-filter=D --name-only --pretty=... -- 'docs/cascades/*'
git log --follow --diff-filter=A --format=%ad --date=short -- docs/cascades/<name>   (×10)
git diff --stat -- docs/MVP_DECISIONS_LOG.md ; git show --stat b9b3eb42
python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/<dir>                 (×10)
python3 -B .claude/skills/cascade/check_nodes_test.py   → 78/78
python3 -B .claude/skills/cascade/node_test.py          → 18/18
rg -n "with_content_embedding" crates/*/src app/src-tauri/src
rg -n "vector_search" crates/*/src app/src-tauri/src
rg -n "IngestPipeline::" -g '*.rs' .
rg -n "resolve_content_embedding_runtime|ContentEmbeddingRuntime" crates/hylla-mcp/src crates/hylla-cli/src
grep -h '"status"' docs/cascades/05-2026-08-24-tooling/*.json | sort | uniq -c
grep -c "docs/cascades/[a-z]" / "docs/cascades/[0-9][0-9]-" docs/MVP_DECISIONS_LOG.md
```
Reads (`Read`, cited by line): `docs/HANDOFF.md` `:1-200`, `:255-314`, `:396-415` ·
`docs/MVP_DECISIONS_LOG.md:8240-8309` · `docs/CASCADE_METHODOLOGY.md:127-153` ·
`crates/hylla-mcp/src/tools/ingest.rs:448-477` · `crates/hylla-cli/src/cmd/ingest.rs:180-199` ·
`crates/hylla-cli/src/lib.rs` · `crates/hylla-ingest/src/pipeline.rs:1130-1154`, `:2060-2099` ·
`.claude/hooks/subagent_gate.py:165-194` · `docs/consolidation/R4_STATE_AND_PLAN.md`.

## What was NOT verified

- `origin/main` true position — `git fetch` not run (subagent, and it is a state-mutating-adjacent
  op). The `0` unpushed count is a NO-FETCH read and must be re-derived after a fetch.
- The acceptance probe itself (`ingest via MCP → vector-search → hits`) was NOT executed. The
  handoff's *"That probe fails today"* is CONSISTENT with the byte evidence in 1/2 but is not
  independently confirmed here.
- `docs/evidence/SANDBOX_CANDIDATE.json` contents were not audited beyond existence.
