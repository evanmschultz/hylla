# The consolidation table and plan

Synthesized from eight research slices (`R1`–`R8` in this directory). **58 tracked markdown files**
were adjudicated, not the 42 an earlier boundary claimed. Nothing here is executed yet — this is the
proposal, and the rows marked **ASK** need a developer ruling before anyone touches them.

---

## Part 1 — the table: what happens to each document

| # | document | lines | action | why |
|---|---|---|---|---|
| 1 | `docs/evidence/SPECNEW_DRAFT_R1..R5.md` | 3691 | **DELETE all 5** | 757 of R5's 760 lines are byte-identical to `SPEC.md`. DL-220 ordered the rebuild; it completed at `58d612b4`. Zero inbound references. Two lenses agreed independently. |
| 2 | `docs/MVP_EXECUTION_PLAN.md` | 354 | **DELETE ~60%**, keep Tracks Em/Hs/V/Q4-Q6 | §0-A duplicates HANDOFF verbatim; §2 lanes, §3 waves and Tracks S/Sk/G are landed-or-never-used framing. |
| 3 | `HYLLA.md` | 769 | **FIX 18 · CONSOLIDATE 5 · KEEP 19 · DELETE 0** | 33 §8 self-violations (it claims 11); ~18 dangling `SPEC §n.n` citations; thirty rulings DL-209…DL-238 absent. Every §1 MUST stays. |
| 4 | `docs/HANDOFF.md` | 1331 | **FIX 13 · DELETE 2 · KEEP 10 · ASK 1** | `:296-299` misdirects the next orchestrator; push state stale by 56 commits; pending chain wrong on 5 of 9 cascades. |
| 5 | `SPEC.md` | 770 | **KEEP 12 · FIX 3 · DELETE 0** | Cleanest document in the repo — all 52 citations byte-verify. Value runs OUTWARD: ~22 of its invariants are duplicated into HYLLA.md §1. |
| 6 | `docs/DEFERRED.md` | 631 | **DELETE 2 · FIX 4 · KEEP 36 · ASK 1** | 9 of 45 AF entries no longer deferred; ~15 non-AF rows already marked RESOLVED sit against the file's own removal rule. |
| 7 | `docs/DEPENDENCIES.md` | 250 | **FIX 6 · KEEP 22 · ASK 1** | `rustc` row names 1.97.0, actual 1.98.0. Four "deps" absent from `Cargo.lock` entirely. ~55 of ~60 rows lack the required re-evaluation trigger. |
| 8 | `docs/MVP_DECISIONS_LOG.md` | 8340 | **KEEP ALL · ADD a generated index** | Append-only by design. 209 LIVE / 23 AMENDED / 9 SUPERSEDED. Not in DL order — a 37-step descending run exists. |
| 9 | `docs/CASCADE_METHODOLOGY.md` + `FORMAT.md` | 1120 | **FIX 28 · CONSOLIDATE 5** | Reflects DL-212/213 only. DL-235/236/237 appear nowhere. §5.3's relation table states a rule the checker now FAILS. |
| 10 | `.claude/agents/*.md` (13) | — | **FIX 6** | Six planner/QA personas say "Use Edit or Write" while granted neither. `node.py` appears in 0 of 16 process docs. |
| 11 | `.claude/skills/cascade/SKILL.md` | — | **FIX + CONSOLIDATE** | Its "adds nothing normative" claim fails four ways — it is the sole home of the Sol contract, and it *refutes* HYLLA.md §5 on one flag. |
| 12 | `README.md`, `SECURITY.md`, `CONTRIBUTING.md` | 323 | **FIX 8** | Two contact addresses are `‹TBD›`. Coverage floor advertised as hard in three places; CONTRIBUTING states both answers in one sentence. |
| 13 | `app/**` (18 files) | ~1500 | **FIX 3 · KEEP 11 · ASK 4** | 4 HYLLA-AUTHORED, 4 MIXED, 10 VENDORED. `app/AGENTS.md:1` points at a forbidden nonexistent file. |
| 14 | `docs/dep-digests/bage.md` | 107 | **FIX, urgent** | Documents `v0.7.0`; we pin `v0.8.4`. Three production-adjacent call sites point at it. |
| 15 | `ARTICLES`, `PAPER_PARSING`, `VENDOR_TERMS`, `PROVENANCE`, `packaging/lagom` | ~800 | **KEEP · ASK 2** | Live references. Two are orphaned-but-load-bearing. |

---

## Part 2 — what the code actually says, because it changes what the docs may claim

`R1_CODE_REALITY.md` is the anchor: **22 WIRED · 14 ORPHANED · 2 NOT BUILT · 6 CONTRADICTED**.

Five claims the docs make that the code does not support:

1. **Vector search has zero production callers.** No MCP tool, no CLI, no FE. HYLLA.md §1 calls it
   "the differentiator" and "the FLOOR" for graphify parity.
2. **MCP `hylla_ingest` publishes a wholly vector-less graph** — a direct violation of EMBEDDINGS
   REQUIRED, which says such an ingest MUST hard-fail.
3. **`audit.db` has zero production writers.** Three wired query tools read an empty database.
4. **The whole harness / isolation / lagom / workflow leg is unreachable from every shipping
   binary.** `hylla-runtime` has 0 reverse deps and roots the orphan leg.
5. **Prompt customization has an editor and no consumer** — the only production reader is the
   compiled registry.

**None of these are doc bugs.** They are the gap between intent and implementation, and per HYLLA.md
§1 that is a defect tracked in HANDOFF, never a repeal. **The docs should say so explicitly rather
than reading as though the features ship.**

---

## Part 3 — sequencing

**Phase A — deletions, no judgment required.** SPECNEW ×5. Highest ratio of lines removed to risk
taken in the whole plan, and git holds them losslessly.

**Phase B — the dangerous-wrongness fixes.** `HANDOFF:296-299` (misdirects the next session), the
`bage` digest (three call sites at a stale API contract), the two `‹TBD›` contact addresses, and the
coverage-floor overclaim in three files. These mislead a reader into acting wrongly.

**Phase C — structural.** Generate the decisions-log index. Fold `HYLLA.md`'s ~22 duplicated
invariants down to SPEC references. Sweep the 676 dangling `SPEC §N` citations. Bring
DL-235/236/237 into the methodology. Fix the six planner personas and teach them `node.py`.

**Phase D — ASK rows.** Listed below; nothing in A–C is blocked on them.

---

## Part 4 — the ASK list

1. **Where does operational mass live?** §2.1's gate recipe, §3's G12 paragraph, §11's gotchas and
   ~90% of §10's crate table are operational, not constitutional. DL-203 sends state to HANDOFF, but
   HANDOFF is 1331 lines and always loaded. A third home — `docs/OPERATIONS.md` — may be right.
2. **`HYLLA.md` §5's two "WHY load-bearing" paragraphs** are history by §8's own rule, but they are
   the entire justification for the two-lens policy. Carve-out, or rewrite as invariant?
3. **PLATFORM_VISION's §RULINGS and R-A..R-K duplicate the decisions log.** One home. Which?
4. **`app/ROADMAP.md`'s 24-item Planned backlog is upstream Terax's.** Does a hard fork keep it?
5. **AF3's re-open trigger has fired** (`cargo-bloat` is now installed). Take the snapshot, or
   restate the blocker?
6. **Delete the four Sol JSONL verdicts alongside the SPECNEW drafts, or keep them orphaned?**
7. **Four of nine cascade directories are RED**, unmigrated to DL-236. Migrate, or accept?
8. **`PAPER_PARSING_RESEARCH` §7 open questions are tracked nowhere else.** Extract to DEFERRED and
   archive, or keep the file live?

---

## Part 5 — what this analysis got wrong about itself

Recorded because the same errors will otherwise recur.

- **The corpus boundary was wrong twice** — first `app/` excluded wholesale, then excluded by
  `-maxdepth 1`, which is the same directory rule wearing a disguise. Real count 58.
- **The orchestrator dispatched eight researchers to write files, and `cas_research` holds no
  `Write` tool.** Fixed in the agent definitions earlier the same day, then repeated in the
  dispatch. Two agents found a scratchpad-plus-`cp` route; the rest were transcribed by hand.
- **The dispatch's own suggested command was wrong**: `git ls-files "app/**/*.md"` returns 9, not 18.
- **`DL-238` was written naming no superseded ruling**, leaving it and DL-216 both live and mutually
  unfollowable — the exact failure DL-215 exists to punish. Found by a lens reading the log, not by
  any checker. Corrected, with DL-216's hardening half explicitly preserved.
