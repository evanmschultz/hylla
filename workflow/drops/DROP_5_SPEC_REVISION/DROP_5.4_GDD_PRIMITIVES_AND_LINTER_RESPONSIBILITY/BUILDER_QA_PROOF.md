# DROP_5.4 — Builder QA Proof

Append a `## Droplet N.M — Round K` section per build-QA proof pass. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build QA (per droplet)".

## Droplet 5.4.1 — Round 1

- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-14
- **Verdict:** **pass**
- **Evidence basis:** committed SPEC.md (commit `d9e47af`, "feat(spec): drop 5.4 amends spec for gdd primitives + linter", 39 insertions / 0 deletions). All sentinel checks verified by direct Read against `/Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/SPEC.md` + `git diff HEAD~1 HEAD -- SPEC.md`. Bash grep against SPEC.md is hook-blocked; Read + `git diff` are the canonical evidence channels for this review.
- **Net change scope:** 3 insertion sites — §1.1.3 expansion (SPEC.md lines 21–27), §1.1.14 new bullet (line 39), §6.11 new section (lines 1095–1122). 0 deletions confirmed via `git diff --shortstat`. No other edits.

### Per-A-Bullet Verification (A1–A31)

| ID | Sentinel | Result | Evidence (verbatim, ≤2 lines) |
|---|---|---|---|
| A1 | §1.1.3 mentions `file_write_mode` sub-axis | PASS | L21: `The per-spawn \`file_write_mode\` sub-axis (§3.1.3) governs which write surface is available to an agent within a GDD flow.` |
| A2 | `read-only-graph` + DEFAULT + MVP | PASS | L23: `**Mode 1 — \`read-only-graph\` (DEFAULT; MVP).**` |
| A3 | `shadow-metadata` + MVP | PASS | L24: `**Mode 2 — \`shadow-metadata\` (MVP).**` |
| A4 | `hylla-applied` + PLANNED FUTURE + post-dogfood | PASS | L25: `**Mode 3 — \`hylla-applied\` / \`hylla-applied-with-tests\` (PLANNED FUTURE; post-dogfood only).**` |
| A5 | `hylla-applied-with-tests` literal | PASS | L25: `\`hylla-applied\` / \`hylla-applied-with-tests\`` |
| A6 | `§1.1.14` anchor present | PASS | L39: `- **§1.1.14 Hylla never runs tests.**` |
| A7 | `never runs tests` or `MUST NOT run tests` | PASS | L39: `**§1.1.14 Hylla never runs tests.** Hylla MUST NOT run tests as part of any ingest cycle ...` |
| A8 | `test runner` / `test binar` within ~5 lines of §1.1.14 | PASS | L39 (same bullet): `any Hylla code path that invokes a test runner, executes test binaries` |
| A9 | `^### §6.11` header | PASS | L1095: `### §6.11 Linter + formatter responsibility model` |
| A10 | Tier A + pure-Go bundled / `gofumpt` | PASS | L1103: `**Tier A — pure-Go bundled (ships in the Hylla Go binary):** \`gofumpt\` (Go), ...` |
| A11 | Tier B + fetcher + prettier/ruff | PASS | L1104: `**Tier B — Hylla-fetcher-installed on-demand** ... \`prettier\` (JS / TS / CSS / HTML / Markdown), \`ruff\` (Python)` |
| A12 | Tier C + `system-formatter-if-present` | PASS | L1105: `**Tier C — system-formatter-if-present:** everything not in Tier A or B.` |
| A13 | `needs-formatting` literal | PASS | L1106: `Hylla emits a \`needs-formatting\` marker in the returned result` |
| A14 | "parse-error detection always" wording | PASS | L1108 header + L1110: `**Parse-error detection (always on; Hylla-owned):**` |
| A15 | `rolled back` / `automatically rolled back` | PASS | L1110: `the edit is automatically rolled back and a structured error is returned` |
| A16 | "style lint optional" / "optional consumer-configurable" | PASS | L1111: `**Style lint (optional; consumer-configurable):**` |
| A17 | `golangci-lint` + `eslint` + `ruff` + `clippy` | PASS | L1111: `Examples: \`golangci-lint run\`, \`eslint\`, \`ruff check\`, \`clippy\`.` |
| A18 | §1.1.17 cross-ref in §6.11 opener (within ~20 lines of §6.11 header) | PASS | L1099 (4 lines after L1095 §6.11 header): `All formatting and linting operations that shell out to external tools or make LSP queries run per §1.1.17 and §7` |
| A19 | §7 cross-ref in §6.11 opener (within ~20 lines of §6.11 header) | PASS | Same line L1099: `run per §1.1.17 and §7 — they are dispatched as concurrent tasks in the ready-queue` |
| A20 | `§6.11` anchor present anywhere | PASS | L1095: `### §6.11 Linter + formatter responsibility model` |
| A21 | `Part VIII` / `post-dogfood` / `6–12 months` present | PASS | L25: `Estimate: 6–12 months of adapter work after the rest of the rebuild lands (Part VIII deferred-plan scope).` |
| A22 | No `^### §6.12` / `^### §6.13` (no spurious sections) | PASS | L1124 immediately after §6.11.3 (line 1122) is `---` then `## 7. Execution Model` at L1126 — no §6.12 / §6.13 introduced. |
| A23 | No `DROP_5.4` / `workflow/drops.*5.4` in SPEC | PASS | `git diff HEAD~1 HEAD -- SPEC.md` shows no drop-ID / workflow-path strings in the 39 inserted lines. |
| A24 | No `Hylla v2` / `Hylla 2` / `next-gen Hylla` | PASS | `git diff` shows no successor-framing strings in inserted lines; preamble §5 ban honored. |
| A25 | No `ObjectCall` / `ObjectMode` / `ObjectResult` / `NoObjectGeneratedError` / `NewAgentTool` | PASS | `git diff` shows no Go-symbol strings in inserted markdown. |
| A26 | §1.1.13 not deleted | PASS | L38 intact: `- **§1.1.13 Hylla does NOT use SQLite under any condition. ...**`; `git diff --shortstat` reports 0 deletions. |
| A27 | §6.10 not overwritten | PASS | L1078 intact: `### §6.10 Token-count-aware splitting cascade`; full §6.10 body lines 1080–1093 unchanged in `git diff`. |
| A28 | `^- **§1.1.14` bold anchor present | PASS | L39: `- **§1.1.14 Hylla never runs tests.**` (starts with `- ` + bold marker). |
| A29 | `^- **§1.1.15` NOT present (LOCK §14.3) | PASS | L38 → L39 → L40 sequence is §1.1.13 → §1.1.14 → §1.1.16. §1.1.15 absent. Confirmed by direct Read of SPEC.md offset=38 limit=5. |
| A30 | Existing §1.1.3 "GDD primitives are core" text preserved (LOCK §14.2) | PASS | L19: `**§1.1.3 GDD primitives are core.**` opening sentence + falsifiable clause unchanged; `git diff` shows expansion appended ONLY after the existing falsifiable clause (line 19 unchanged; new content begins at L20 blank + L21). |
| A31 | `mage check` from `next/` exits 0 | PASS (relayed) | BUILDER_WORKLOG.md L18 + L54 reports `mage check` from `next/` exit 0; coverage cached (`internal/core` 100%, `cmd/hylla` 0.0% per branch-CLAUDE.md testless-carve-out for the help stub). Independent rerun not required for markdown-only diff; commit `d9e47af` touches only SPEC.md per `git show --stat` so the prior cached `mage check` result is not invalidated. |

**Score: 31/31 PASS.**

### LOCK Alignment (§14.1–§14.5)

- **§14.1 Single-droplet decision.** N/A for this proof pass (orchestrator-scope decision, not in QA proof scope). Note: PLAN.md L33 records the decision with rationale (mirrors 5.1.1 / 5.2.1 / 5.3.1 / 5.7.1 precedent); SKETCH §13 31-sentinel battery covers the full edit set in one QA pass.
- **§14.2 §1.1.3 existing text preserved.** PASS. `git diff HEAD~1 HEAD -- SPEC.md` shows the §1.1.3 expansion is purely appended (the @@ -17,6 +17,15 @@ hunk inserts after the existing `*Falsifiable: a rebuild MCP surface that lacks the graph_edit + shadow tool families.*` clause). L19 `**§1.1.3 GDD primitives are core.** ...` literal unchanged. 0-deletion `git diff --shortstat` is conclusive.
- **§14.3 §1.1.15 NOT filled (reserved for 5.5).** PASS. Direct Read of SPEC.md L38–L41 confirms §1.1.13 → §1.1.14 → §1.1.16 → §1.1.17 sequence; §1.1.15 absent. `git diff HEAD~1 HEAD -- SPEC.md` inserted lines contain `§1.1.14` only (one new bullet) and no `§1.1.15` text.
- **§14.4 §6.11 opener contains §1.1.17 + §7 cross-refs.** PASS. L1099 (the §6.11 opener's second paragraph, 4 lines after the §6.11 header at L1095, BEFORE §6.11.1): `All formatting and linting operations that shell out to external tools or make LSP queries run per §1.1.17 and §7 — they are dispatched as concurrent tasks in the ready-queue, not as blocking sequential calls.` Both anchors present in the OPENING paragraph (governs the entire section per PLAN.md Notes line 95) — satisfies OWNERSHIP_CONTRACT.md §6 mandate.
- **§14.5 §3.1.3 NOT modified by 5.4 (5.2-owned).** PASS. `git diff HEAD~1 HEAD -- SPEC.md` 39 insertions all land in three hunks (`@@ -17,6 +17,15 @@`, `@@ -27,6 +36,7 @@`, `@@ -1082,6 +1092,35 @@`) — none touch the §3.1.3 region. 0 deletions means no §3.1.3 line was rewritten. §1.1.3 expansion references §3.1.3 textually (`The per-spawn \`file_write_mode\` sub-axis (§3.1.3)`) but does NOT edit §3.1.3 content.

### Boundary Respect

- **§3.1.3 untouched.** PASS — same evidence as §14.5 above (no diff hunks in the §3.1.3 region; 0 deletions; reference-only mention of `§3.1.3` from §1.1.3 expansion text).
- **Only 3 insertion sites.** PASS. `git diff HEAD~1 HEAD -- SPEC.md` produces exactly 3 hunks:
  1. `@@ -17,6 +17,15 @@` — §1.1.3 expansion (9 lines inserted after existing falsifiable clause: 1 blank + intro sentence + 1 blank + 3 mode bullets + 1 blank + extended-falsifiable + 1 trailing blank).
  2. `@@ -27,6 +36,7 @@` — §1.1.14 new bullet (1 line inserted between existing §1.1.13 and §1.1.16, occupying the §1.1.14 slot reserved in DROP_5 container PLAN.md).
  3. `@@ -1082,6 +1092,35 @@` — §6.11 new section (29 lines inserted between §6.10 closing rationale paragraph and the `---` separator that precedes §7).
- **No other SPEC.md regions touched.** PASS. 39 insertions all account for above; 0 deletions; no out-of-band edits.

### Cross-Ref Discipline (post-5.7 mandate)

Per OWNERSHIP_CONTRACT.md §6, any SPEC text describing shadow / LSP / structural-parsing / dispatch operations MUST cross-ref §1.1.17 or §7. §6.11 introduces all three (formatter dispatch, linter shell-out, parse-error structural parsing).

- **§6.11 opener (L1099, BEFORE §6.11.1):** `All formatting and linting operations that shell out to external tools or make LSP queries run per §1.1.17 and §7 — they are dispatched as concurrent tasks in the ready-queue, not as blocking sequential calls.` PASS — both anchors in the opening paragraph governs the entire section in one sentence per PLAN.md Notes line 95.
- **Reinforcement in §6.11.2 (L1110):** `Parse-error detection uses the same concurrent structural parsing path per §1.1.17 and §7.` Additional defense-in-depth cross-ref (does not weaken the opener mandate).
- **§6.11.3 cross-ref footer (L1122):** `**Cross-ref:** formatter dispatch + linter dispatch + parse-error structural parsing all run per §1.1.17 (Concurrent-by-construction) and §7 (Execution Model).` Triple-anchored — opener + §6.11.2 + footer.

Additionally, §1.1.3 expansion's Mode 2 bullet (L24) carries: `Structural parsing, LSP queries, and shadow write operations run per §1.1.17 and §7.` — covering the §1.1.3 → shadow op cross-ref obligation in the same drop.

### Inherited-Input Verification

- **§1.1.13 (L38).** Confirmed intact by Read offset=38 limit=5: full SQLite-ban bullet preserved verbatim. 0 deletions in `git diff --shortstat` corroborates.
- **§6.10 (L1078 header + L1080–L1093 body).** Confirmed intact by Read offset=1075 limit=160: token-count splitting cascade body unchanged. §6.10 falls in the `@@ -1082,6 +1092,35 @@` hunk's context only as the immediately-preceding section; the diff shows the L1093 closing rationale paragraph survives unchanged and the new §6.11 header at L1095 follows.
- **§7 Execution Model (L1126 header).** Confirmed intact by Read offset=1126 limit=10: `## 7. Execution Model` header + opener paragraph preserved verbatim (the post-5.7 §7 content stays intact; §6.11 insertion is upstream of §7 and does not perturb §7's text).

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md is markdown; PLAN.md is markdown). Hylla indexes committed Go code; markdown is out of scope per CLAUDE.md "Code Understanding Rules" rule 3. All verification done via Read + `git diff HEAD~1 HEAD -- SPEC.md`. No MCP friction encountered (Hylla not consulted by design).

One incidental observation, not a Hylla miss: Bash `grep` against SPEC.md is hook-blocked in this session (preserved by a pre-tooluse guard). Read + `git diff` covered every sentinel without falling back to grep. Recording here only because the builder's worklog L17 also noted it — confirms the hook posture is consistent across builder + QA passes for SPEC.md.

## Droplet 5.4.1 — Round 2

- **Reviewer:** `go-qa-proof-agent`
- **Reviewed:** 2026-05-14
- **Verdict:** **pass**
- **Scope:** verify the orch-direct R2 A10-fix landed cleanly (SPEC §1.1.3 Mode 1 + Mode 3 now carry direct §1.1.17/§7 anchors), confirm R1-PASS regression on all axes, sweep §6.11.X subsections for cross-ref discipline, confirm no collateral edits.
- **Evidence basis:** `git show --stat HEAD` (commit `b5954f4`, 2 ins / 2 del on SPEC.md + 2 ins / 2 del on SKETCH.md, plus R1 QA file additions); `git diff HEAD~1 HEAD -- SPEC.md` (the @@ -20,9 +20,9 @@ hunk); direct Read of SPEC.md L19-26, L36-45, L222-236, L1093-1128; direct Read of SKETCH.md L40-56.

### A10 fix verification — SPEC.md + SKETCH.md mirror

| Site | Direct §1.1.17 anchor | Direct §7 anchor | SKETCH mirror | Result |
|---|---|---|---|---|
| SPEC.md L23 Mode 1 | `Hylla MCP reads and the reingest pipeline run per §1.1.17 and §7.` | same line | SKETCH.md L51 carries identical sentence (verbatim) | **PASS** |
| SPEC.md L24 Mode 2 | `Structural parsing, LSP queries, and shadow write operations run per §1.1.17 and §7.` (pre-existing in R1) | same line | SKETCH.md L52 carries identical sentence (pre-existing) | **PASS (pre-existing; unchanged)** |
| SPEC.md L25 Mode 3 | `All operation paths in this mode — per-language adapter dispatch, formatter and linter runs, multi-edit atomicity — run per §1.1.17 and §7.` | same line | SKETCH.md L53 carries identical sentence (verbatim) | **PASS** |

**SKETCH-SPEC verbatim alignment.** Confirmed by direct Read of SKETCH.md L51 + L53 against SPEC.md L23 + L25. The leading `> - ` quote-bullet prefix on SKETCH lines is structural-only (SKETCH §3.2 quotes the verbatim SPEC bullet); the bullet body matches character-for-character including the em-dash (`—`) and en-dash (`–`) glyphs. LOCK §14.2 (§1.1.3 existing text preserved) is not violated — the A10 fix is APPEND-ONLY to each mode bullet's tail.

### R1-PASS regression check (sampled per orch directive)

Re-verified against current SPEC.md state post-A10-fix:

- **A1 (file_write_mode sub-axis in §1.1.3)** — L21 `The per-spawn \`file_write_mode\` sub-axis (§3.1.3) governs which write surface ...` — unchanged. PASS.
- **A2 (read-only-graph DEFAULT MVP)** — L23 `**Mode 1 — \`read-only-graph\` (DEFAULT; MVP).**` — bullet header unchanged; only tail extended. PASS.
- **A3 (shadow-metadata MVP)** — L24 unchanged. PASS.
- **A4 (hylla-applied PLANNED FUTURE post-dogfood)** — L25 bullet header unchanged; only tail extended. PASS.
- **A5 (hylla-applied-with-tests literal)** — L25 unchanged. PASS.
- **A14 (parse-error detection always)** — L1108 + L1110 unchanged. PASS.
- **A18 (§1.1.17 in §6.11 opener within 20 lines)** — L1099 unchanged. PASS.
- **A19 (§7 in §6.11 opener within 20 lines)** — L1099 unchanged. PASS.
- **A23 (no DROP_5.4 / workflow paths in SPEC)** — A10 fix added only `§1.1.17 and §7` anchor text; no drop markers. PASS.
- **A24 (no Hylla v2 / next-gen Hylla)** — A10 fix added only cross-ref text. PASS.
- **A25 (no fantasy library types)** — A10 fix added only §-anchors. PASS.
- **A28 (§1.1.14 bold anchor)** — L39 unchanged. PASS.
- **A29 (§1.1.15 absent — LOCK §14.3)** — L38 → L39 → L40 sequence confirms §1.1.13 → §1.1.14 → §1.1.16. §1.1.15 not present anywhere in §1.1 block. PASS.
- **A30 (§1.1.3 "GDD primitives are core" preserved — LOCK §14.2)** — L19 unchanged. The A10 fix appends to L23 + L25 (mode-bullet tails), not to L19 (the §1.1.3 opener). PASS.
- **A31 (mage check exits 0)** — A10 fix touches SPEC.md (markdown) + SKETCH.md (markdown in workflow tree). No Go code changes. R1's `mage check` exit-0 result is not invalidated by markdown-only edits. PASS (relayed, same basis as R1).

**All 5 LOCKs (§14.1–§14.5) still satisfied:**

- **§14.1 No fantasy library type names** — A10 fix added only §-anchor text; no library types named. PASS.
- **§14.2 §1.1.3 existing text preserved** — L19 opener + original falsifiable clause unchanged. APPEND-ONLY operation on Mode 1 + Mode 3 bullet tails preserves all pre-existing text. PASS.
- **§14.3 §1.1.15 untouched** — Read of L36-45 confirms §1.1.13 → §1.1.14 → §1.1.16 sequence; no §1.1.15 bullet. PASS.
- **§14.4 §6.11 opener cross-refs §1.1.17 AND §7** — L1099 unchanged. PASS.
- **§14.5 §3.1.3 table not modified by 5.4** — `git diff HEAD~1 HEAD -- SPEC.md` shows the only hunk is `@@ -20,9 +20,9 @@`; the §3.1.3 region starts at L222 and is well outside the diff. Read of L222-236 confirms §3.1.3 table opening + sub-axis registry rows unchanged. PASS.

### Broader §6.11.X cross-ref sweep (new for R2)

Per orch directive: now that Mode 1 + Mode 2 + Mode 3 all carry direct §1.1.17/§7 anchors, sweep §6.11 subsections for the same discipline.

- **§6.11 opener (L1097-1099).** Direct anchor: L1099 `All formatting and linting operations that shell out to external tools or make LSP queries run per §1.1.17 and §7 — they are dispatched as concurrent tasks in the ready-queue, not as blocking sequential calls.` This is an **explicit umbrella-coverage statement** scoped to "All formatting and linting operations" — i.e., the entire §6.11 section's operation surface. PASS.
- **§6.11.1 Formatters (L1101-1106).** No direct §1.1.17/§7 anchor inside the subsection. BUT §6.11.1's domain is exclusively "Formatters" — fully covered by the L1099 umbrella's lexical scope ("All formatting ... operations"). The PLAN.md Notes L95 explicitly authorizes the opener-umbrella pattern as governing the entire section. Meets the R2 sweep criterion "either direct anchor OR explicit umbrella-coverage statement." PASS.
- **§6.11.2 Linters (L1108-1111).** Direct anchor present: L1110 `Parse-error detection uses the same concurrent structural parsing path per §1.1.17 and §7.` Direct + umbrella both PASS.
- **§6.11.3 Responsibility boundary summary (L1113-1122).** Direct anchor present: L1122 footer `**Cross-ref:** formatter dispatch + linter dispatch + parse-error structural parsing all run per §1.1.17 (Concurrent-by-construction) and §7 (Execution Model).` Direct + umbrella both PASS.

**§1.1.14 anchor sweep.** §1.1.14 falsifiable clause names a prohibition (`any Hylla code path that invokes a test runner, executes test binaries, or evaluates test output as a gate ...`) — it forbids a dispatch path rather than asserting one. No §1.1.17/§7 anchor is required for a negative invariant. Confirmed.

**Sweep verdict.** No additional cross-ref gaps detected. The R2 A10-fix closes the §1.1.3 Mode 1 + Mode 3 gaps directly; §6.11.X subsections are covered either directly (§6.11.2, §6.11.3) or via the explicit umbrella at L1099 (§6.11.1).

### No-collateral-edits check

`git show --stat HEAD` (commit `b5954f4`):

```
 SPEC.md                                            |  4 +-
 .../BUILDER_QA_FALSIFICATION.md                    | 75 ++++++++++++++++++
 .../BUILDER_QA_PROOF.md                            | 88 ++++++++++++++++++++++
 .../SKETCH.md                                      |  4 +-
 4 files changed, 167 insertions(+), 4 deletions(-)
```

- **SPEC.md:** +2 / -2 — exactly the Mode 1 (L23) + Mode 3 (L25) tail-append edits. Confirmed by `git diff HEAD~1 HEAD -- SPEC.md` showing one hunk `@@ -20,9 +20,9 @@` with 2 changed lines in 9-line context. No other SPEC.md regions touched.
- **SKETCH.md:** +2 / -2 — exactly the mirror edits to §3.2's Mode 1 + Mode 3 quoted bullets (L51 + L53). No other SKETCH.md content touched.
- **R1 QA file additions:** `BUILDER_QA_FALSIFICATION.md` + `BUILDER_QA_PROOF.md` are R1 commits (expected — R1 review was committed alongside the A10 fix in the same orch-direct commit). Not collateral; these are the R1 review artifacts.
- **No Go-code edits.** No `*.go` file in the commit. No `magefile.go` edit. No collateral.

### Trace summary

A10 cross-ref gap closed cleanly in one orch-direct R2 edit (commit `b5954f4`). Mode 1 + Mode 3 bullets now carry direct §1.1.17/§7 anchors matching Mode 2's pattern. SKETCH §3.2 mirror edits preserve SKETCH-SPEC verbatim alignment per LOCK-discipline. R1's 31/31 sentinel PASS regresses clean — all sampled bullets verify unchanged or extended-only. All 5 LOCKs (§14.1-§14.5) hold. Broader §6.11.X sweep produces no additional findings: §6.11.1 is umbrella-covered by L1099's explicit "All formatting and linting operations" statement; §6.11.2 + §6.11.3 carry direct anchors. §1.1.14 prohibition needs no anchor. No collateral edits to SPEC.md or other source.

### Conclusion

**Verdict: pass.** R2 A10-fix verified clean. R1-PASS regression intact. Broader cross-ref sweep produces no new findings. Drop 5.4 build-QA proof closes on R2.

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md + SKETCH.md are markdown). Hylla is Go-only today per CLAUDE.md "Code Understanding Rules" rule 3. All R2 verification done via Read + `git diff HEAD~1 HEAD` + `git show --stat HEAD`. No MCP friction encountered (Hylla not consulted by design).

The same incidental hook-block on Bash `grep` against SPEC.md observed in R1 persisted in R2 — Read + `git diff` covered every sweep target without grep fallback. Not a Hylla concern.
