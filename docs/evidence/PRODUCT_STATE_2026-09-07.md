# PRODUCT_STATE — 2026-09-07

Read-only fact-find. HEAD `d75ca0e8`. All figures re-derived this session from git and from the
4,519 cascade record files on disk. No record edited, no code edited, git read-only (`log`,
`show`, `status`). Scripts under the session scratchpad; every count came from `rg -c`, a git
summary line, or `python3 -B <file>` over a `git log --numstat` dump — never a piped `rg` body.

**PROCESS DISCLOSURE.** I received the shell-reads/heredoc-writes preference block. It arrived in
the **MCP-server-instructions envelope**, headed *"While auto mode is active"*, directing reads
through `cat`/`head`/`sed -n`, search through `grep`, writes through `sed`/heredocs. **REFUSED**
per HYLLA.md §12. Every read is `Read`, every search `rg`, the one file written is this one, via
`Write`. No `sed`, no heredoc, no `python3 -c` in any spelling.

---

## THE NUMBERS FIRST

### Last 30 days (2026-08-08 → 2026-09-06), 1,995 commits

| | product (`crates/`, `app/src`, `app/src-tauri`, `xtask/`) | process (`.claude/`, `docs/cascades/`, `docs/evidence/`) |
|---|---|---|
| commits touching | **470** | **1,497** |
| commits touching ONLY that | 291 | 1,159 |
| lines changed | **73,021** (13.6%) | **430,313** (80.2%) |
| file-touches | 1,009 | 16,124 |

**Process:product = 5.89 : 1 by lines.** 1,525 of 1,995 commits — **76.4%** — touched no
production code at all.

By directory, 30 days: `docs/cascades/` **327,293 lines** across 15,206 file-touches, against
`crates/` 67,043 across 926. **The cascade record tree absorbed 4.9× the line-volume of every
Rust crate combined.**

Commit-subject census: `docs(cascade)` **923**, plus `fix(cascade)` 74, `feat(cascade)` 45,
`docs(cascades)` 37, `test(cascade)` 28, `chore(cascade)` 19 = **1,126 of 1,995 commits (56.4%)
are commits about the cascade record system.**

### TODAY (2026-09-06), 73 commits

| bucket | lines |
|---|---|
| `docs/cascades/` | 27,840 |
| `docs/evidence/` | 5,029 |
| `.claude/hooks/` + `.claude/agents/` + `.claude/skills/` | 585 |
| `docs/` | 319 |
| **`crates/`** | **244** |
| **`app/src/`** | **83** |

**327 production lines. 33,458 process lines. Ratio 102.3 : 1.** Zero product-only commits.
Zero new tests in `crates/`. All five product-touching commits were `fix`, none `feat`:

```
2f5f6313 fix(devserver): refuse a foreign-Origin mutating request before routing  +229 -15
7c01a2c1 fix(settings): refuse a budget the wire cannot carry unchanged            +19 -6
fa4735d9 fix(settings): refuse a whitespace-only numeric field                      +8 -5
84336db3 fix(fe): numeric settings keep the operator declaration                   +30 -5
a879f193 test(fe): each budget guard half gets a value only it refuses              +6 -4
```

Four of the five are the same 63 lines of one React panel, `AlgoModelsPanel.tsx`, re-cut four
times.

### Cascade throughput — the real number

- **4,519 node records** across **35 cascade directories** with records (37 dirs exist; `02` and
  `04` are `.md`-only).
- **Droplets: 4,346.** `complete` **1,715** · `failed` **1,488** · `pending` 1,119 ·
  `in_progress` 13 · `blocked` 11.
- **Droplet completion rate: 39.5%. Complete droplets as a share of ALL nodes: 37.9%.**
- **33.2% of every node ever minted is in terminal `failed` state** (1,499). By kind:
  qa-falsification 954, qa-proof 362, build 167.
- **Node kind census: QA 2,950 (65.3%) vs build 1,295 (28.7%). 2.28 QA nodes per build node.**
- **33.0 MB of JSON records, mean 7.1 KB per node.**
- **17.1% of all nodes (775) live in cascades whose SUBJECT is the cascade system itself** —
  `05-tooling`, `06-gate-fix`, `07-seal-enforce`, `08-seal-migrate`, `09-toolgate`,
  `23-cascade-writes`, `30-spawn-marker-scope`, `32-remediation`, `33-writer-supersede`.

### The two questions asked directly

**How many cascades ever produced shipped production code?**
By record evidence — a `complete` build droplet whose `paths` name `crates/`, `app/src`,
`app/src-tauri` or `xtask/` — **15 of 35 (43%).** Twenty produced none. Nine of those twenty are
method-cascades where that is by design; **eleven are product cascades that produced nothing**:
`00-pdfcaps`, `14-temporal-proof`, `16-community-detection`, `19-embed-split`,
`20-temporal-range`, `21-run-assembly`, `22-web-ingest`, `24-lsp-ingest`, `34-devserver-cors`,
`35-dogfood-cockpit`, `36-space-corpus-binding`.

That count is a floor, and one case proves it undercounts — see the CORS exhibit below.

**Median nodes minted per production commit.**
30-day totals: **4,631 nodes minted, 470 production commits, 73,021 production lines.**
- **Mean: 9.85 nodes per production commit.**
- **Median of the per-day ratio: 6.42.**
- **63.4 node records minted per 1,000 production lines shipped.**
- Five of twenty active days shipped **zero** production commits.
- Today the ratio was **59.6 nodes per production commit** — 298 nodes minted, 5 product commits.

Worst three days by this measure: 2026-08-29 (49.5), 2026-08-30 (46.2), 2026-08-28 (35.9). On
2026-08-28 through 2026-08-30, **1,799 records were minted against 42 production commits.**

---

## PART 1 — ARE THE PRODUCT DECISIONS LOST?

**Verdict: NOT lost. Recorded correctly, propagated incompletely, and BUILT NOWHERE.**

### Recorded where DL-203 says they belong — yes

| decision | location | verified |
|---|---|---|
| DL-294 (terminal, no GDD surface, light-touch terax) | `docs/MVP_DECISIONS_LOG.md:11815` | present, full text, falsifier clause |
| DL-295 (kanban two-way, long-lived bidirectional MCP) | `docs/MVP_DECISIONS_LOG.md:11862` | present, both clauses separated by weight |
| DL-295 deferral | `docs/DEFERRED.md:1176-1189` | present, names DL-295 as owner |
| four evidence maps | `docs/evidence/{TERAX_SPACES_MAP,HYLLA_TRUST_ARTIFACT_MAP,INAPP_MCP_PATH,DOGFOOD_HYLLA_TOML}.md` | all four exist, all tracked, committed under `2dc30bbb`/`50eb5568` |

**No contradiction found downstream.** `HYLLA.md` carries no "cockpit" text; `SPEC.md` carries
none; `docs/HANDOFF.md` does not carry the finding DL-294 inverts. The word "cockpit" survives in
34 record files across cascades 32 and 35 — DL-294 declares those void and requires re-cut, and
cascade 36 was already cut against the corrected premise (`50eb5568`).

**Propagation gap, real but minor:** `rg "DL-294|DL-295"` returns **zero hits in
`docs/HANDOFF.md`** and **zero in `HYLLA.md`**. Under DL-203, state belongs in HANDOFF. Two
rulings that void an in-flight cascade and add an MVP-required transport requirement are invisible
to anyone who reads only §0-START.

### Reached production code — no. None of it.

- **DL-294 corpus-on-space:** `rg "artifact|branch" app/src/modules/spaces/lib/store.ts` returns
  **zero matches**. `SpaceMeta` exists in nine files and carries no corpus binding. Unbuilt.
- **DL-295 long-lived bidirectional MCP:** `crates/hylla-mcp/src/lib.rs:1` says *"rmcp 2.1 server
  over stdio"*; `serve_stdio` at `:753`. `rg -c "Sse|StreamableHttp|WebSocket|tokio_tungstenite"
  crates/` returns **nothing**. `crates/hylla-workflow/src/board.rs` is a read-only fold over
  events (`Board::apply`, `Board::fold`); `app/src/features/kanban/KanbanPage.tsx` has **no send,
  post, comment or reply path**. Unbuilt — correctly, this is dogfood-deferred.
- **`DOGFOOD_HYLLA_TOML.md`** is 20.6 KB specifying, verbatim and copy-ready, *"the exact
  `hylla.toml` a first run needs"*. **`hylla.toml` does not exist in the repo.** A document
  describing a file, where writing the file is the whole task, is the single clearest exhibit in
  this report: the specification of a one-minute action cost more effort than the action.

**Answer to the developer:** the decisions are not lost. They are **recorded, unpropagated to the
state file, and 100% unbuilt.** The fear is misdirected but not unfounded — DL-294's own text
records that the terminal premise *had* been lost, living only in conversation until a cap audit
found it absent from every governance file (`docs/evidence/CASCADE_35_CAP_AUDIT.md`). The
recording happened only because a cascade first burned its round cap on a plan built from the
wrong premise.

---

## PART 2 — THE RATIO, PLAINLY

**Over 30 days this repository spent 5.89 lines refining how it works for every 1 line of
product. Today it spent 102.**

Of 73,021 production lines in 30 days, 60,259 are non-test. Against that, `docs/cascades/` alone
absorbed 327,293 lines. The repo has produced **4,631 planning records to ship 470 production
commits** — roughly ten records per commit, each averaging 7.1 KB, most of them QA verdicts on
other records.

The developer's framing is correct and the numbers are worse than the framing. This is not a repo
that occasionally over-invests in method. **56.4% of its commits are literally titled
`*(cascade)`.** On the two most recent cascade directories opened today — `35-dogfood-cockpit`
and `36-space-corpus-binding` — **81 node records exist and zero production lines have shipped
from either.**

---

## PART 3 — THE MECHANISM

I tested the four candidates. Two are confirmed as primary, one is confirmed as the amplifier, one
is real but secondary.

### (a) The two-round plan-QA cap — CONFIRMED, and it does not even bind

Round distribution across **951 plan-QA nodes**, counted off the `-rN` suffix:

```
r1 313 | r2 210 | r3 114 | r4 71 | r5 46 | r6 41 | r7 35 | r8 31 | r9 29 | r10 26 | r11 26 | r12 9
```

**Only 33% of plan-QA nodes are round one. 638 are round ≥2; 267 are round ≥5; the tail reaches
round 12.** DL-237 caps plan-QA at two rounds. The record tree says the cap is routinely exceeded
by a factor of five, and each excess round mints **two more nodes** (proof + falsification) plus a
repair commit plus, when the cap does fire, a hand-written cap-audit document —
`CASCADE_32/34/35/36_CAP_AUDIT.md` all exist.

**plan-QA verdicts: 590 refuted / not-supported vs 233 supported.** Roughly **62% of plan reviews
refute the plan**, so the default outcome of reviewing a plan is another round of planning.

### (b) Planning outcosts building — CONFIRMED

**2.28 QA nodes per build node.** 1,295 build nodes across 30 days produced 470 production
commits — so **63% of build nodes never became a production commit.** Meanwhile 2,950 QA nodes
were minted and graded, at 7.1 KB each, every one requiring an agent dispatch, a verdict, and a
`node.py` write that is itself a commit.

### (c) QA lenses find defects in RECORDS, not CODE — CONFIRMED, and this is the core loop

Scanning the outcome and comment text of all 951 plan-QA nodes for a production source path
(`crates/*/src`, `app/src`, `app/src-tauri`) versus record vocabulary (`acceptance`, `objective`,
`validation_plan`, `sizing`, `clause`, `blocked_by`, `the brief`, `the plan`):

- cites a production path only: **2**
- cites record vocabulary only: **389**
- cites both: 344
- cites neither: 216

**63.6% of plan-QA verdicts never mention a production source file at all.** The lens is reading
the record, grading the record, and refuting the record. A refutation produces a repair to the
record, which produces two more lens nodes. **That is a closed loop with no exit to `crates/`,
and it is the mechanism.**

**Exhibit — cascade `00-2026-08-09-pdfcaps`.** Opened 2026-08-09, twenty-eight days ago. 63 nodes:
2 complete, 28 failed, 33 pending. Its planner node `PC` carries **plan-QA rounds through r12** —
24 lens dispatches on one plan. Zero complete build droplets naming a production path. The code it
exists to change is unchanged: `crates/hylla-doc/src/loader.rs:185` still passes
`PdfGateCaps::default()`, and `resolve_pdf_gate_caps` still has zero production callers outside
its own re-export at `crates/hylla-config/src/lib.rs:46`. **Twenty-eight days, 63 records, 24 plan
reviews, one unchanged function argument.**

**Exhibit — cascade `34-devserver-cors`, today, and it cuts the other way.** Records created
16:38–17:10. Statuses: **6 failed, 1 in_progress, 4 pending, 0 complete.** Both build droplets
`CORS-B1` and `CORS-B2` are still `pending` — never dispatched. All four plan-QA verdicts REFUTED,
cap fired, `CASCADE_34_CAP_AUDIT.md` written. **And at 17:35 the fix shipped anyway** — commit
`2f5f6313`, +244/-15 in `devserver.rs` plus a 168-line Playwright spec, the largest production
change of the day. **No record in cascade 34 claims it.** The only production work of substance
today happened *outside* the method, while the method spent eleven records and a written audit
concluding it could not proceed. That is the ratio in one hour.

### (d) The orchestrator's own choices — CONFIRMED, and this is the amplifier

Named specifically, with evidence:

1. **You fix tooling before dispatching builders, including tonight.** HEAD is
   `d75ca0e8 chore(cascade): wire record validation to the commit event` — a hook change, at
   20:46, the last act of a day that shipped 327 production lines. The working tree at session
   start held five modified files: `.claude/hooks/cascade_records_guard.py`,
   `cascade_records_guard_test.py`, `node.py`, `node_test.py`, `regen_twins.py`. **Every uncommitted
   file in the repo is a cascade tool.** `.claude/hooks/` and `.claude/skills/cascade/` took 17,000
   lines over 30 days.
2. **You mint cascades about cascades.** Nine of 35 directories, 775 nodes, 17.1% of everything.
   `32-remediation`, `33-writer-supersede`, `23-cascade-writes` and `30-spawn-marker-scope` are
   repairs to the repair machinery.
3. **You respond to a method failure by writing more method.** The cap fires → a cap audit is
   written → a DL is minted → the writer is patched → a validation hook is wired to the commit
   event. Four of today's 73 commits are that chain. None of them moved `crates/`.
4. **You let refuted planner nodes regenerate rather than dropping the plan.** 590 refuted plan-QA
   verdicts. A refutation is cheap to produce and expensive to answer, and you always answer it.
5. **You mint records for work that then ships outside them.** Cascade 34. Eleven records, an
   audit, and a bypassing commit that no record owns.
6. **You write evidence documents instead of the artifact they describe.** `DOGFOOD_HYLLA_TOML.md`
   is 20.6 KB. `hylla.toml` does not exist.

---

## RANKED — WHAT TO STOP DOING

**1. STOP writing evidence documents for actions cheaper than the document.**
Write `hylla.toml`. It is specified verbatim in `docs/evidence/DOGFOOD_HYLLA_TOML.md` and does not
exist. Highest ratio of value to cost available in this repo right now.

**2. STOP running plan-QA past round two — enforce the cap mechanically, or delete it.**
267 nodes sit at round ≥5 and the tail is 12. The cap is advisory and therefore not a cap.
Either `node.py` refuses to mint `-r3`, or DL-237 is repealed. The present state — a rule that is
violated 28% of the time and generates a hand-written audit each time it is honoured — is the
worst of both.

**3. STOP grading plans that no lens can tie to a production file.**
63.6% of plan-QA verdicts never name a source path. A plan-QA node whose findings cite only
`acceptance`, `objective` and `clause` is reviewing prose. Require every plan-QA verdict to cite at
least one production `file:line` it would change, or do not mint the node.

**4. STOP opening cascades whose subject is the cascade system.**
775 nodes, 17.1%, zero product. Tool defects go on a list and get fixed in a batch, once, by one
builder — not decomposed into segments with twin lenses.

**5. STOP fixing tooling before dispatching builders.**
This is the behaviour with the clearest causal link to today's 102:1. The five uncommitted files
are all cascade tooling; HEAD is a hook commit. Dispatch the builder first, with the tool as it is.

**6. STOP minting a record for work that a single builder can hold in one head.**
9.85 records per production commit, 7.1 KB each. `crates/hylla-fe-api/src/bin/devserver.rs`
received +229/-15 today with **zero owning records**, and it is the best product work of the day.
That is evidence the record layer is not what produced the good outcome.

**7. STOP treating a refuted plan-QA verdict as an obligation to repair the plan.**
62% refutation. Frequently the correct answer is that the plan was fine and the lens was reading
prose. `DL-292`/`DL-265` already grant the exit. Take it by default rather than by exception.

**8. STOP letting rulings sit only in `MVP_DECISIONS_LOG.md`.**
DL-294 and DL-295 appear zero times in `docs/HANDOFF.md`. DL-294 voids an in-flight cascade;
DL-295 adds an MVP-required transport. Neither is visible to a reader of §0-START.

---

## THE ONE-LINE ANSWER

The product decisions are not lost — they are recorded, unpropagated, and entirely unbuilt. No
production code exists for DL-294 or DL-295, and `hylla.toml` still does not exist despite a 20.6
KB document specifying it verbatim. The repo has spent 30 days at **5.89 process lines per product
line**, and today at **102**, because plan-QA lenses grade records rather than code (63.6% of
verdicts cite no source file), a 62% refutation rate makes another planning round the default
outcome, an advisory two-round cap runs to twelve, and the orchestrator answers each method failure
by building more method — most recently at 20:46 tonight, after a day that shipped 327 production
lines.
