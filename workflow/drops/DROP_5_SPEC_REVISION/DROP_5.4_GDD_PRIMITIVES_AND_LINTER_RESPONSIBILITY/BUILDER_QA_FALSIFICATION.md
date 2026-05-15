# DROP_5.4 — Builder QA Falsification

Append a `## Droplet N.M — Round K` section per build-QA falsification pass.

## Droplet 5.4.1 — Round 1

- **QA agent:** `go-qa-falsification-agent`
- **Started:** 2026-05-14
- **Round:** 1
- **Verdict:** **PASS** (no CONFIRMED counterexamples; one SUSPECTED plan-QA-level miss routed as orchestrator advisory)

### Premises (claim under attack)

Builder claims 31/31 sentinels PASS for droplet 5.4.1: three SPEC.md edits (§1.1.3 expansion appended, §1.1.14 inserted, §6.11 new section with three sub-sections), verbatim from SKETCH §3.2 / §4.2 / §5.2, no out-of-scope edits, all LOCKs satisfied. R5-broad-sweep mandate per DROP_5.7 lesson.

### Evidence sources

- `git show d9e47af -- SPEC.md` — authoritative diff of the 5.4 commit (39 insertions, 0 deletions).
- `Read SPEC.md offset=1-60` — §1.1.3 expansion + §1.1.14 in-place verification.
- `Read SPEC.md offset=36-43` — §1.1.13 / §1.1.14 / §1.1.16 / §1.1.17 sequence (§1.1.15 absent).
- `Read SPEC.md offset=1065-1090` — §6.10 anchor preserved.
- `Read SPEC.md offset=1080-1170` — §6.11 body + `---` separator + §7 boundary.
- `Read SKETCH.md` — source-of-truth verbatim text in §3.2 / §4.2 / §5.2.
- `Read OWNERSHIP_CONTRACT.md` — §1 ownership rows, §6 cross-ref discipline mandate, row 78 (`hylla-applied-with-tests` 5b-deferred enum), row 79 (§3.1.3 stale-note 5b-deferred).
- `Read PLAN.md` — droplet 5.4.1 acceptance criteria A1-A31.
- `Read BUILDER_WORKLOG.md` — builder's self-reported sentinel table.

### Per-vector attack results

| Vector | Surface attacked | Status | Notes |
|---|---|---|---|
| **A1** | §1.1.3 expansion source fidelity — character-for-character vs SKETCH §3.2 | **REFUTED** | SPEC lines 21-27 match SKETCH lines 49-55 verbatim (intro paragraph, three mode bullets, extended falsifiable clause). No drift. |
| **A2** | §1.1.14 falsifiable-clause attack-surface completeness | **REFUTED** | SPEC line 39 names three concrete surfaces: "invokes a test runner, executes test binaries, or evaluates test output as a gate." Three distinct attack vectors covering invocation, binary execution, and output-as-gate. Identical to SKETCH §4.2. |
| **A3** | §6.11 sub-section structural integrity (§6.11.1/§6.11.2/§6.11.3) | **REFUTED** | All three sub-sections present at lines 1101 (Formatters), 1108 (Linters), 1113 (Responsibility boundary summary). Each carries the content specified in SKETCH §5.2: Tier A/B/C formatter list + missing-formatter behavior; parse-error-detection + style-lint optional; 4-row responsibility table. |
| **A4** | §1.1.3 existing text preservation (LOCK §14.2) | **REFUTED** | SPEC line 19 retains the original §1.1.3 bullet verbatim ("**§1.1.3 GDD primitives are core.** ... *Falsifiable: a rebuild MCP surface that lacks the graph_edit + shadow tool families.*"). Expansion appended after the original falsifiable clause as an indented continuation block. Original falsifiable clause preserved; new "Extended falsifiable" clause is a separate italic line. Git diff confirms no modification to pre-existing characters. |
| **A5** | §1.1.15 slot reservation (LOCK §14.3) | **REFUTED** | SPEC sequence verified: §1.1.13 (line 38) → §1.1.14 (line 39) → §1.1.16 (line 40) → §1.1.17 (line 41). §1.1.15 slot is vacant. No `- **§1.1.15` bullet anywhere in inserted text. |
| **A6** | §3.1.3 boundary (LOCK §14.5) — 5.2-owned table untouched | **REFUTED** | `git show d9e47af -- SPEC.md` shows only three hunks: @@-17,6 (§1.1.3 expansion), @@-27,6 (§1.1.14 insertion), @@-1082,6 (§6.11 new section). No hunks touch §3.1.3 (which lives around line 235). 5.4 did not modify the 5.2-owned table. |
| **A7** | §6.11 opener cross-ref to §1.1.17 AND §7 (LOCK §14.4) | **REFUTED** | SPEC line 1099 explicit: "All formatting and linting operations that shell out to external tools or make LSP queries run per §1.1.17 and §7 — they are dispatched as concurrent tasks in the ready-queue, not as blocking sequential calls." Both §1.1.17 AND §7 anchors present in the opener paragraph, before §6.11.1. |
| **A8** | Multi-occurrence §-reference lines audit (DROP_5.7 lesson) | **REFUTED** | Each inserted line bearing multiple §-refs verified: line 25 ("(§6.11)" twice — both refer to the same new §6.11 section, correct); line 39 ("§6.11" + "§1.1.3 / §3.1.3" — each ref points to its correct target); line 1099 ("§1.1.17 and §7" — both valid concurrency-model anchors); line 1110 ("§1.1.2" + "§1.1.17 and §7" — tree-sitter + concurrency, both correct); line 1120 ("(§1.1.14)" in table — correct); line 1122 ("§1.1.17 ... §7" — both correct). No mis-resolved cross-refs detected. |
| **A9** | Negative sentinels (§13.23 no DROP-IDs / §13.24 no v2 framing / §13.25 no fantasy library types) | **REFUTED** | Git diff scanned: zero occurrences of `DROP_5.4`, `workflow/drops`, `Hylla v2`, `Hylla 2`, `next-gen Hylla`, `ObjectCall`, `ObjectMode`, `ObjectResult`, `NoObjectGeneratedError`, `NewAgentTool` in the 39 inserted lines. (The string "DROP_1 §8.4 LOCKED" in SPEC line 19 is pre-existing original §1.1.3 text — not a 5.4 addition.) |
| **A10** | Cross-ref discipline broader sweep (OWNERSHIP §6 mandate over operation-path text) | **SUSPECTED — mitigated; advisory route** | OWNERSHIP §6 requires §1.1.17 OR §7 anchor on text describing reads, writes, LLM dispatch, structural parsing, LSP queries, cascade walking, ingestion pipeline dispatch, doc/paper enrichment dispatch, algorithm registry invocation, shadow create/merge/delete, or multi-tenant scoping. §1.1.3 Mode 2 bullet ("Structural parsing, LSP queries, and shadow write operations run per §1.1.17 and §7" — line 24) has direct anchor — PASS. §1.1.3 Mode 1 bullet (line 23: "reads via Hylla MCP", "reingests on the next commit", "parser + LSP for reads") describes reads + ingest-pipeline-dispatch + parser + LSP and lacks DIRECT §1.1.17/§7 anchor. §1.1.3 Mode 3 bullet (line 25: "structural-edit primitives", "applies the change to the source file", "runs the formatter", "linter") describes writes + algo dispatch and relies on §6.11 cross-ref (which itself anchors). **Why not a CONFIRMED CE:** (a) §6.11 opener carries umbrella anchor covering formatter/linter dispatch; Mode 3's §6.11 reference is transitive grounding. (b) This text is SKETCH §3.2 verbatim — builder followed the SKETCH faithfully, so the gap (if any) is plan-QA-level, not build-QA-level. (c) Mode 1 describes the trivial "Hylla NOT on write path" case where the operation paths are intentionally outside Hylla's runtime. (d) The OWNERSHIP §6 paragraph explicitly mandates "plan-QA falsification on every sub-drop FROM 5.4 ONWARD" must attack this — and plan-QA R1 cleared the SKETCH text. Recommendation: orchestrator may want to add direct §1.1.17 anchors to Mode 1 and Mode 3 bullets in a DROP_5b absorption pass, but this is not a build-QA fail. Route as advisory. |
| **A11** | §6.11 placement (between §6.10 close and `---` preceding §7) | **REFUTED** | SPEC line 1093 ends §6.10 ("Rationale: word-boundary splits..."). Line 1095 = `### §6.11 Linter + formatter responsibility model`. Line 1124 = `---`. Line 1126 = `## 7. Execution Model`. Sequence §6.10 → §6.11 → `---` → §7 verified. No header collision. No spurious §6.12+ (also satisfies A22 / SKETCH §13.21). |
| **A12** | `hylla-applied-with-tests` named in §1.1.3 prose (not §3.1.3 enum — that's 5b-deferred per OWNERSHIP row 78) | **REFUTED** | SPEC line 25 Mode 3 header: "**Mode 3 — `hylla-applied` / `hylla-applied-with-tests` (PLANNED FUTURE; post-dogfood only).**" Both variants named in §1.1.3 prose. Builder did NOT reach into §3.1.3 enum (correct — 5b-deferred per ownership boundary). |

### R5-broad-sweep summary (DROP_5.7 lesson — verify cleaner scope held through implementation)

- **No renumber surface in scope** — 5.4 inserts §1.1.14 between §1.1.13 and the §1.1.15 vacancy (no displacement) and §6.11 after §6.10 (no displacement). The §1.1.13 / §1.1.16 / §1.1.17 numbering shifts the renumber-risk axis attacked in 5.7 R1 below the threshold for this drop.
- **Plan-QA closed cleanly in R1** — no carried-over LOCK ambiguity from plan-QA rounds (the SKETCH was clear; §14.1-§14.5 LOCKs are explicit; builder satisfied each).
- **Single-file diff** — `git show --stat` confirms only SPEC.md (+39) + BUILDER_WORKLOG.md (+59 -8) + PLAN.md (+2 -1) touched. No accidental Go-file edits.
- **Mage check exit 0** — builder ran `mage check` from `next/`; markdown-only changes; trivially green. Coverage gates (`internal/core` 100%, `cmd/hylla` 0% testless-carve-out per branch CLAUDE.md) intact.
- **All 31 builder-sentinels independently re-verified above** via direct Read inspection at the line numbers in the worklog table. No false-positive sentinel claims detected.

### Counterexamples — none CONFIRMED

A10 is SUSPECTED but does not rise to CONFIRMED CE for this build-QA pass — see the Notes column in the per-vector table for the four reasons.

### Unknowns / advisory routes to orchestrator

- **A10 advisory:** §1.1.3 Mode 1 + Mode 3 bullets describe operation paths (reads / ingest pipeline / writes / algo dispatch) without DIRECT §1.1.17 OR §7 anchors. Mode 2 has direct anchor. Mode 3 anchors transitively via §6.11. OWNERSHIP §6 cross-ref discipline LITERAL reading would require direct anchors on Mode 1 + Mode 3 as well. SKETCH §3.2 specifies the text verbatim and plan-QA R1 cleared it, so this is plan-level not build-level. Orchestrator may consider a DROP_5b absorption pass to add `(per §1.1.17 and §7)` parentheticals to Mode 1 and Mode 3 bullets for cross-ref-discipline strictness. Low severity.
- **Forward-pointer carry-overs from PLAN.md "Open routes" section** (not 5.4 build-QA findings; carried for orch visibility):
  - OWNERSHIP_CONTRACT §6 row for "shells out to linter" — open question whether a new operation-path row is needed.
  - `hylla-applied-with-tests` §3.1.3 enum addition — 5b-deferred per OWNERSHIP row 78. PLAN.md notes this; build-QA confirms 5.4 did not reach §3.1.3.
  - §3.1.3 `file_write_mode` row stale-note ("forthcoming GDD-primitives SPEC-revision drop") — 5b-deferred per OWNERSHIP row 79.

### Trace summary

5.4.1 builder produced a clean, surgical, faithful execution of SKETCH §3.2 / §4.2 / §5.2. Three insertion-only hunks. Zero deletions. All LOCKs (§14.1-§14.5) satisfied. Sentinel battery independently re-verified. No CONFIRMED counterexamples. One SUSPECTED cross-ref-discipline gap on §1.1.3 Mode 1 + Mode 3 bullets — mitigated as plan-QA-level rather than build-QA-level, routed as orchestrator advisory.

### Conclusion

**Verdict: PASS.** No CONFIRMED counterexample produced after 12 attack vectors exhausted. The cleaner plan-QA scope (single R1 round) held through implementation. The A10 SUSPECTED finding is routed as advisory, not a fail.

## Hylla Feedback

N/A — task touched non-Go files only (SPEC.md is markdown). Hylla is Go-only today; the falsification verification used Read tool, git show, and direct line-number inspection. No MCP friction surfaced during this pass.
