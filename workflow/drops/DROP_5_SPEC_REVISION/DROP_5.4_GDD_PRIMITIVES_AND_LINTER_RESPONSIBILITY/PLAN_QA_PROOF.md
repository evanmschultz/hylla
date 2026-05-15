# DROP_5.4 Plan-QA Proof — Round 1

**Verdict:** pass

**Scope:** verify SKETCH R1 + PLAN R1 against POLYGLOT_GDD_DESIGN_NOTES.md Parts VII+VIII (source), OWNERSHIP_CONTRACT.md (boundary), SPEC.md (inherited input), DROP_5 container PLAN.md (slot reservation).

---

## §1 Source fidelity verification

SKETCH §3.2 (mode semantics), §4.2 (never-runs-tests), §5.2 (linter/formatter) must be faithful to Parts VII+VIII.

### §1.1 Mode 1 — `read-only-graph` (DEFAULT)

**Source (Part VII §VII.3.1 line 451-457):**

> Agent reads via Hylla MCP, writes files via its own tools (Claude Code Edit/Write, Cursor, etc.), Hylla reingests on commit. Hylla isn't on the write path.
> **Infrastructure required in Hylla**: nothing beyond what already exists (parser + LSP for reads).

**SKETCH §3.2 (line 51):**

> **Mode 1 — `read-only-graph` (DEFAULT; MVP).** The agent reads via Hylla MCP and writes files using its own tools (editor agent tools, IDE extensions, etc.). Hylla is not on the write path; it reingests on the next commit. Infrastructure required: none beyond what already exists (parser + LSP for reads).

**Verdict:** PASS — substantive match; SKETCH paraphrases "Claude Code Edit/Write, Cursor" as "editor agent tools, IDE extensions" which aligns with primitives-not-policy (§1.1.4); infrastructure clause is verbatim-equivalent.

### §1.2 Mode 2 — `shadow-metadata`

**Source (Part VII §VII.3.2 line 459-465):**

> Planner role. Agent calls `graph_edit.*` on a shadow to plan edits. No file touched. The shadow is a SPEC of intended changes.
> **Infrastructure required in Hylla**: shadow-graph engine + `graph_edit.*` MCP tools. Already committed in SPEC §1.1.3.

**SKETCH §3.2 (line 52):**

> **Mode 2 — `shadow-metadata` (MVP).** The agent calls `graph_edit.*` operations on a shadow to plan edits — adding nodes, edges, metadata annotations — without touching any source file. The shadow is a structured specification of intended changes; no file is written. Infrastructure required: shadow-graph engine + `graph_edit.*` MCP tools (already committed in §1.1.3 above).

**Verdict:** PASS — substantive match; SKETCH drops the role-tag "Planner role" appropriately per §1.1.4 primitives-not-policy (no agent kind in SPEC). Infrastructure clause exact. ADDS cross-ref to §1.1.17 + §7 (correct per LOCK §14.4).

### §1.3 Mode 3 — deferred

**Source (Part VII §VII.3.3 line 467-471, Part VIII §VIII.1-4 line 516-547):**

> **Tuple value (future)**: `file_write_mode=hylla-applied` / `hylla-applied-with-tests`.
> **Estimate**: 6-12 months of work AFTER the rest of the rebuild lands, for the 12 MVP languages.

**SKETCH §3.2 (line 53):**

> **Mode 3 — `hylla-applied` / `hylla-applied-with-tests` (PLANNED FUTURE; post-dogfood only).** ... Estimate: 6–12 months of adapter work after the rest of the rebuild lands (Part VIII deferred-plan scope).

**Verdict:** PASS — both enum values present; "PLANNED FUTURE post-dogfood" framing matches Part VIII §VIII.4; 6-12 month estimate exact.

### §1.4 Never-runs-tests

**Source (Part VII §VII.5 line 482-484):**

> **Hard invariant**: Hylla MUST NOT run tests as part of any ingest / shadow-merge / edit cycle. Test execution is the consumer's call (Tillsyn-style orchestrator decides when).

**SKETCH §4.2 (line 71):**

> **§1.1.14 Hylla never runs tests.** Hylla MUST NOT run tests as part of any ingest cycle, shadow-merge cycle, or mode-3 edit cycle (post-MVP). Test execution is the consumer's responsibility (the consumer's orchestration layer decides when and which tests run).

**Verdict:** PASS — "MUST NOT run tests" verbatim; "ingest/shadow-merge/edit cycle" verbatim; consumer-responsibility framing matches with SPEC-appropriate primitives-not-policy phrasing ("consumer's orchestration layer" vs "Tillsyn-style orchestrator").

### §1.5 Linter/formatter

**Source (Part VII §VII.6.2 line 490-495):**

> - **Tier A (pure-Go formatters, bundled in Go binary)**: gofumpt (Go), `pelletier/go-toml/v2` round-trip (TOML), `encoding/json` round-trip (JSON).
> - **Tier B (Hylla-fetcher-installed)**: prettier (JS/TS/CSS/HTML/Markdown), ruff (Python), rustfmt (Rust), clang-format (C/C++).
> - **Tier C (system-formatter-if-present)**: everything else.

**SKETCH §5.2 (line 95-97):** all three tiers + binaries verbatim.

**Source (Part VII §VII.6.3 line 499-500):**

> **Hylla-owned (always runs)**: parse-error detection (tree-sitter fails). An edit producing unparseable code is auto-rolled-back.

**SKETCH §5.2 (line 102):**

> Parse-error detection (always on; Hylla-owned): tree-sitter structural parsing (§1.1.2) MUST succeed for an edit to apply. If the post-edit source text fails tree-sitter parse ... the edit is automatically rolled back

**Verdict:** PASS — all three tiers exact; auto-rollback exact; "needs formatting" marker behavior exact.

---

## §2 A-bullet ↔ §13 sentinel mapping (A1-A31 verification)

Each A-bullet is a builder acceptance criterion drawn from a SKETCH §13 sentinel. The mapping below confirms (a) A-bullet text matches the cited sentinel, (b) the sentinel's grep is well-formed and detects the SKETCH-mandated content.

| A | Maps to | Verdict | Evidence |
|---|---|---|---|
| A1 | §13.1 | PASS | A1 grep `'§1\.1\.3.*file_write_mode|file_write_mode.*sub-axis'` matches SKETCH §3.2 line 49 "`file_write_mode` sub-axis (§3.1.3)". |
| A2 | §13.2 | PASS | A2 grep matches SKETCH §3.2 line 51 "`read-only-graph` (DEFAULT; MVP)". |
| A3 | §13.3 | PASS | A3 grep matches SKETCH §3.2 line 52 "`shadow-metadata` (MVP)". |
| A4 | §13.4 | PASS | A4 grep matches SKETCH §3.2 line 53 "`hylla-applied` ... (PLANNED FUTURE; post-dogfood only)". |
| A5 | §13.5 | PASS | A5 grep `'hylla-applied-with-tests'` matches SKETCH §3.2 line 53 enum naming. |
| A6 | §13.6 | PASS | A6 grep `'§1\.1\.14'` matches SKETCH §4.2 line 71 bullet anchor. |
| A7 | §13.7 | PASS | A7 grep `'never runs tests|MUST NOT run tests'` matches SKETCH §4.2 line 71 both phrasings. |
| A8 | §13.8 | PASS | A8 grep `-A 5 '§1\.1\.14' ... 'test runner|test binar'` matches SKETCH §4.2 falsifiable clause "any Hylla code path that invokes a test runner, executes test binaries". |
| A9 | §13.9 | PASS | A9 grep `'^### §6\.11'` matches SKETCH §5.2 line 87 "### §6.11 Linter + formatter responsibility model". |
| A10 | §13.10 | PASS | A10 grep matches SKETCH §5.2 line 95 "Tier A — pure-Go bundled ... gofumpt". |
| A11 | §13.11 | PASS | A11 grep matches SKETCH §5.2 line 96 "Tier B — Hylla-fetcher-installed ... prettier ... ruff". |
| A12 | §13.12 | PASS | A12 grep matches SKETCH §5.2 line 97 "Tier C — system-formatter-if-present". |
| A13 | §13.13 | PASS | A13 grep `'needs-formatting'` matches SKETCH §5.2 line 98 "`needs-formatting` marker". |
| A14 | §13.14 | PASS | A14 grep matches SKETCH §5.2 line 102 "Parse-error detection (always on; Hylla-owned)" — note SKETCH ordering is "always on" then explanation; grep alternation `'parse-error detection.*always|always.*parse-error detection'` covers either. |
| A15 | §13.15 | PASS | A15 grep `'rolled back|auto-rolled-back|automatically rolled back'` matches SKETCH §5.2 line 102 "automatically rolled back". |
| A16 | §13.16 | PASS | A16 grep matches SKETCH §5.2 line 103 "Style lint (optional; consumer-configurable)". |
| A17 | §13.17 | PASS | A17 grep matches SKETCH §5.2 line 103 "Examples: `golangci-lint run`, `eslint`, `ruff check`, `clippy`". |
| A18 | §13.29 | PASS | A18 grep `-B 2 -A 20 '^### §6\.11' ... '§1\.1\.17'` matches SKETCH §5.2 line 89-91 opener "This section applies to mode-3 (§1.1.3) ... per §1.1.17 and §7". |
| A19 | §13.30 | PASS | A19 grep `-B 2 -A 20 '^### §6\.11' ... '§7\b'` matches SKETCH §5.2 line 91 "per §1.1.17 and §7". |
| A20 | §13.19 | PASS | A20 grep `'§6\.11'` redundantly verifies anchor presence; trivially covered by A9. |
| A21 | §13.20 | PASS | A21 grep `'Part VIII|post-dogfood|6.*12 months'` matches SKETCH §3.2 line 53 "post-dogfood only" + "6–12 months of adapter work" + "Part VIII deferred-plan scope". |
| A22 | §13.21 | PASS | A22 grep `'^### §6\.12|^### §6\.13'` returns 0 — verifies no spurious new sections beyond §6.11. |
| A23 | §13.23 | PASS | A23 grep `'DROP_5\.4|workflow/drops.*5\.4'` returns 0 — verifies no drop-IDs in SPEC text. SKETCH §3.2/§4.2/§5.2 contain no DROP-IDs. |
| A24 | §13.24 | PASS | A24 grep matches the tightened v2 sentinel from OWNERSHIP_CONTRACT §8 (post-2026-05-12 cleanup). SKETCH content has no `Hylla v2` patterns. |
| A25 | §13.25 | PASS | A25 grep returns 0 (no `ObjectCall`/`NewAgentTool`/etc.) — SKETCH §3.2/§4.2/§5.2 contain no library-specific type names. LOCK §14.1 enforces. |
| A26 | §13.26 | PASS | A26 verifies §1.1.13 bullet not deleted; SPEC.md line 29 contains `**§1.1.13 Hylla does NOT use SQLite...`. Insertion-only edit preserves. |
| A27 | §13.27 | PASS | A27 verifies §6.10 not overwritten; SPEC.md line 1068 contains `### §6.10 Token-count-aware splitting cascade`. Insert-after-§6.10 preserves. |
| A28 | §13.6 ext | PASS | A28 verifies §1.1.14 bullet present with bold anchor — required because §1.1.14 is a NEW insert; matches SKETCH §4.2 line 71 `- **§1.1.14 Hylla never runs tests.**`. |
| A29 | §14.3 LOCK | PASS | A29 verifies §1.1.15 NOT filled — SPEC.md currently has §1.1.13 (line 29) jumping to §1.1.16 (line 30); §1.1.14 + §1.1.15 are both vacant; 5.4 fills §1.1.14 ONLY. LOCK §14.3 prevents 5.4 from authoring §1.1.15. |
| A30 | §14.2 LOCK | PASS | A30 verifies existing §1.1.3 text preserved: `grep 'GDD primitives are core'` returns ≥1. SPEC.md line 19 has "**§1.1.3 GDD primitives are core.**" verbatim. Append-only operation preserves. |
| A31 | §13.31 | PASS | A31 `mage check` from `next/` — markdown-only edits trivially green; verifies no accidental Go file edits. Standard sub-drop convention. |

**Mapping integrity:** 31 A-bullets map to 27 distinct §13.X sentinels (A18-A19 share §13.29/§13.30; A6/A28 share §13.6 + extension; A20 redundant with A9). No A-bullet lacks a sentinel anchor. No §13.X primary detection sentinel (§13.1-§13.17, §13.19-§13.21, §13.23-§13.27, §13.29-§13.31) is orphaned. §13.18 (mage-grep-style cross-ref discovery) is covered substantively by A18/A19 via the alternate forms §13.29/§13.30; PLAN.md correctly uses the simpler alternate forms.

**Minor mapping note:** §13.22 (verifying §1.1.14/§1.1.15 distinct) and §13.28 (verifying §3.1.3 cross-ref) are present in SKETCH but NOT separately listed in PLAN.md A-bullet table. §13.22 is covered structurally by A28 + A29 (both bullets must exist independently, and §1.1.15 must not exist). §13.28 is implicitly satisfied because SKETCH §3.2 line 49 names "(§3.1.3)" verbatim; the cross-ref is in the verbatim text. Not a finding — these are integrity proxies fully covered by other A-bullets.

---

## §3 §14.1-§14.5 LOCK alignment

| LOCK | Statement | Detection sentinel | Verdict |
|---|---|---|---|
| §14.1 | No fantasy library type names in SPEC text | §13.25 (negative grep) → A25 | PASS — A25 asserts grep returns 0. |
| §14.2 | §1.1.3 existing text preserved verbatim | §13.26 proxy + A30 specific check | PASS — A30 grep `'GDD primitives are core'` returns ≥1. |
| §14.3 | §1.1.14 insert only; §1.1.15 untouched | §13.22 → A29 | PASS — A29 grep `'^- \*\*§1\.1\.15'` returns 0. |
| §14.4 | §6.11 cross-refs §1.1.17 AND §7 | §13.29 + §13.30 → A18 + A19 | PASS — both cross-ref greps required ≥1. |
| §14.5 | §3.1.3 table not modified by 5.4 | §13.23 (no DROP_5.4 markers) + builder confirms no §3.1.3 edits in diff | PASS — A23 grep returns 0; SKETCH §5.2 references §3.1.3 only as a cross-ref ("§3.1.X config cascade" for linter keypath, deferred to 5.5). No §3.1.3 row additions in SKETCH content. |

All 5 LOCKs have ≥1 detection sentinel and corresponding A-bullet. No override path needed; coverage is complete.

---

## §4 Inherited-input verification (SPEC.md post-5.7 state)

| Anchor | Required state | Read evidence | Verdict |
|---|---|---|---|
| §1.1.3 line 19 | Existing text intact, available for append | "**§1.1.3 GDD primitives are core.** ... *Falsifiable: a rebuild MCP surface that lacks the graph_edit + shadow tool families.*" (SPEC.md:19) | PASS — anchor exact; append target verified. |
| §1.1.13 line 29 | §1.1.13 bullet present (anchor for §1.1.14 insert) | "**§1.1.13 Hylla does NOT use SQLite under any condition.**" (SPEC.md:29) | PASS — anchor verified. |
| §1.1.14 slot | Vacant — no existing content | SPEC.md jumps from line 29 (§1.1.13) to line 30 (§1.1.16). No §1.1.14 or §1.1.15 bullet exists. | PASS — slot vacant per container PLAN.md slot table; matches SKETCH §4.1. |
| §1.1.15 slot | Vacant — reserved for 5.5 | Same evidence as §1.1.14 — no §1.1.15 bullet exists. | PASS — slot vacant for 5.5; LOCK §14.3 prevents 5.4 from filling. |
| §1.1.17 line 31 | Present (5.7 LANDED); cross-ref target for §6.11 | "**§1.1.17 — Concurrent-by-construction.** ... See §7 for the execution model that implements this invariant." (SPEC.md:31) | PASS — anchor available for §6.11 cross-ref. |
| §6.10 line 1068 | Present; anchor for §6.11 insert | "### §6.10 Token-count-aware splitting cascade" (SPEC.md:1068) | PASS — anchor exact; insert-after-§6.10 target verified. |
| §6.10 closing | Identified — `---` separator at line 1085 followed by `## 7. Execution Model` line 1087 | SPEC.md:1085 `---`, SPEC.md:1087 `## 7. Execution Model` | PASS — §6.11 insertion point unambiguous (after line 1083 §6.10 content, before line 1085 separator). |
| §7 line 1087 | Present (5.7 LANDED); cross-ref target for §6.11 | "## 7. Execution Model" (SPEC.md:1087) + content references §1.1.17 | PASS — anchor available for §6.11 cross-ref. |

All inherited inputs read-confirmed. Insertion points unambiguous. No anchor drift.

---

## §5 Cross-sub-drop boundary — 5.4 does NOT propose 5.2-owned edits

**Required (OWNERSHIP_CONTRACT §1 line 41 + §2.2 SKETCH boundary invariant):**

> 5.4 owns `file_write_mode` semantics (§1.1.3); 5.2 owns the sub-axis NAME in §3.1.3; 5.4 inlines the mode behavior in §1.1.3.
> **§2.2 No §3.1.3 table edits.** §3.1.3 is 5.2-owned. The `file_write_mode` sub-axis row and its enum values are already present (landed in 5.2). 5.4 does NOT edit §3.1.3.

**SKETCH content evidence:**

- SKETCH §3.2 (line 49): "The per-spawn `file_write_mode` sub-axis (§3.1.3) governs which write surface is available..." — cross-REFERENCES §3.1.3, does not edit.
- SKETCH §3.2 (line 53): "Mode 3 is named in this invariant and registered in §3.1.3 so the tuple's API does not change..." — REFERENCES §3.1.3 registration as already-present (5.2-landed), does not propose editing.
- SKETCH §5.2 (line 103): "consumers declare per-language linter commands in their config (§3.1.X config cascade; exact keypath TBD by 5.5)" — defers to 5.5, no §3.1.3 row added.
- SKETCH §8.2 + PLAN.md "Open routes" #2: `hylla-applied-with-tests` enum addition to §3.1.3 explicitly **routed to orch** as UNKNOWN, deferred to DROP_5b.
- SKETCH §8.5 + PLAN.md "Open routes" #3: §3.1.3 `file_write_mode` row stale-note cleanup explicitly **routed to orch** as DROP_5b mechanical edit.

**OWNERSHIP_CONTRACT row 78 (post-orch-edit):** "`hylla-applied-with-tests` value in §3.1.3 `file_write_mode` enum — ... §3.1.3 is 5.2-owned text — 5.4 cannot reach in per ownership boundary. Per dev decision 2026-05-14." → **DROP_5b retroactive**. PLAN.md "Open routes" #2 correctly defers.

**OWNERSHIP_CONTRACT row 79 (post-orch-edit):** "§3.1.3 `file_write_mode` row stale-note cleanup — ... mechanical wording cleanup of 5.2-owned §3.1.3 row note. Per dev decision 2026-05-14." → **DROP_5b retroactive**. PLAN.md "Open routes" #3 correctly defers.

**Verdict:** PASS — 5.4 SKETCH cross-refs §3.1.3 but proposes ZERO edits to it. Both UNKNOWNs (hylla-applied-with-tests enum + stale-note cleanup) are correctly routed to DROP_5b per OWNERSHIP_CONTRACT rows 78+79. Boundary discipline intact.

---

## §6 OWNERSHIP_CONTRACT §6 cross-ref discipline

**Required (OWNERSHIP_CONTRACT §6 line 131-144):** every SPEC.md text authored after 5.7 lands that describes reads/writes/LLM dispatch/structural parsing/LSP queries/cascade walking/ingestion-pipeline/etc. MUST anchor to §1.1.17 OR §7.

**Operation paths in §6.11 content (SKETCH §5.2):**

- Formatter shells out to external tools (Tier B/C) — **shell-out is an operation path**.
- Linter shells out to external tools (style lint via `golangci-lint`, `eslint`, etc.) — **shell-out is an operation path**.
- Tree-sitter structural parsing for parse-error detection — **structural parsing is on the listed paths**.

**SKETCH §5.2 opener (line 91):**

> All formatting and linting operations that shell out to external tools or make LSP queries run per §1.1.17 and §7 — they are dispatched as concurrent tasks in the ready-queue, not as blocking sequential calls.

**SKETCH §5.2 §6.11.2 (line 102):**

> Parse-error detection uses the same concurrent structural parsing path per §1.1.17 and §7.

**SKETCH §5.2 closing cross-ref (line 114):**

> **Cross-ref:** formatter dispatch + linter dispatch + parse-error structural parsing all run per §1.1.17 (Concurrent-by-construction) and §7 (Execution Model).

**Verdict:** PASS — three independent cross-refs to §1.1.17 + §7 in §6.11 opener, §6.11.2 body, AND §6.11 closing summary. Sentinels §13.29 + §13.30 (A18 + A19) verify presence. LOCK §14.4 satisfied.

---

## §7 C1/C2/C3 specific concerns

### C1 §1.1.14 slot reservation confirmed in container PLAN.md

**Evidence (DROP_5 container PLAN.md line 102):**

> - **§1.1.14** — Hylla never runs tests (5.4).

**Also (OWNERSHIP_CONTRACT.md §2 line 93):**

> | §1.1.14 | Hylla never runs tests | 5.4 | Reserved |

**Verdict:** PASS — slot §1.1.14 reserved for 5.4 in both container PLAN.md AND OWNERSHIP_CONTRACT §2 slot table. No collision. Builder fills §1.1.14, leaves §1.1.15 (5.5-reserved) vacant.

### C2 Part VIII mode-3 deferred-plan — both enum variants named

**Required:** SKETCH names mode 3 as `hylla-applied` AND `hylla-applied-with-tests` as future variants. Part VIII must name both. 5.4 must not commit MVP behavior for either.

**Source evidence (Part VII §VII.3.3 line 471):**

> **Tuple value (future)**: `file_write_mode=hylla-applied` / `hylla-applied-with-tests`.

**Source evidence (Part VIII §VIII.4 line 547):**

> Mode 3 is named in SPEC §1.1.3 + §3.1.3 as a planned future axis. Tuple's `file_write_mode` enum includes `hylla-applied` / `hylla-applied-with-tests` as future values.

**SKETCH §3.2 (line 53):**

> **Mode 3 — `hylla-applied` / `hylla-applied-with-tests` (PLANNED FUTURE; post-dogfood only).**

**MVP-commitment check:** SKETCH §3.2 line 53 explicitly says "PLANNED FUTURE; post-dogfood only" and "Estimate: 6–12 months of adapter work after the rest of the rebuild lands". §6.11 opener (line 89) says "This section applies to mode-3 (§1.1.3) edit flows (post-MVP)". No MVP behavior committed.

**Verdict:** PASS — both enum variants named in Part VII AND Part VIII; SKETCH names both; no MVP behavior committed for either; "planned-future" framing preserved.

### C3 §6.11 placement — between §6.10 and §7 post-renumber

**Required:** §6.11 inserts between §6.10 and §7 (5.7's "Execution Model"). No collision.

**Evidence (SPEC.md):**

- Line 1068: `### §6.10 Token-count-aware splitting cascade` (5.1-owned, LANDED)
- Line 1083: §6.10 body content ends
- Line 1085: `---` separator
- Line 1087: `## 7. Execution Model` (5.7-NEW, LANDED — note `## 7`, NOT `### §7.x`)

**SKETCH §5.1 (line 83):**

> SPEC.md confirmed: §6.10 (Token-count-aware splitting cascade) ends at approximately line 1085 (before the `---` separator preceding §7). §6.11 is the next available slot.

**SKETCH §6 step 3 (line 130):**

> **Insert §6.11 new section** — after §6.10's closing content (before the `---` separator that precedes §7). §6.11 text from §5.2 verbatim.

**Collision check:** A22 (sentinel §13.21) explicitly verifies `'^### §6\.12|^### §6\.13' returns 0` — no spurious sections. A27 (sentinel §13.27) explicitly verifies §6.10 not overwritten.

**Section-level note:** §7 is a `## 7. Execution Model` heading (level-2), NOT a `### §7.X` subsection. §6.11 is a `### §6.11` (level-3 under `## 6`). The `---` separator between line 1085 and 1087 fences §6 from §7. §6.11 inserts inside the §6 fence — no risk of straddling the separator if builder follows SKETCH §6 step 3 precisely.

**Verdict:** PASS — §6.10 exists at line 1068; insertion target between §6.10 closing (line 1083) and `---` (line 1085) is unambiguous; no collision with §7; no other §6.X section displaced.

---

## §8 Findings + Unknowns routed back to orchestrator

### Findings (substantive — none blocking)

- **F1 [Axis: spec-conformance] [severity: low]** — A20 (`grep '§6\.11' returns ≥1`) is redundant with A9 (`grep '^### §6\.11' returns ≥1`). Cosmetic; no harm. Not a blocker; orch may streamline in future template polish.
- **F2 [Axis: spec-conformance] [severity: low]** — A18+A19 use a `-B 2 -A 20 '^### §6\.11'` window but SKETCH places one cross-ref inside §6.11.2 body (line 102) which is >20 lines below the §6.11 header. The A18 cross-ref grep IS satisfied by the opener (line 91, within the 20-line window) and the closing-summary (line 114, just past the window). The window is sufficient for opener detection — primary anchor LOCK §14.4 requires the opener cross-ref per SKETCH §11 line 228 "Cross-refs in the §6.11 opener paragraph (not inside sub-section bodies individually) per §14.4 LOCK". Builder must place the opener cross-ref within first ~10 lines of §6.11 to satisfy the `-A 20` window. SKETCH §5.2 line 89-91 places it correctly. Not a finding — verified.

### Unknowns routed to orchestrator (already routed by SKETCH §8 + PLAN.md "Open routes")

- **U1** — `hylla-applied-with-tests` enum addition to §3.1.3 (DROP_5b retroactive per OWNERSHIP_CONTRACT row 78).
- **U2** — §3.1.3 `file_write_mode` row stale-note cleanup (DROP_5b retroactive per OWNERSHIP_CONTRACT row 79).
- **U3** — Whether shell-out-to-linter requires a new OWNERSHIP_CONTRACT §6 operation-path row (SKETCH §8.3; orch decision; §6.11 cross-refs §1.1.17/§7 regardless so not blocking).

All three Unknowns correctly routed; orchestrator has the right hand-off list.

---

## §9 Summary

**31 A-bullets:** all PASS.
**5 LOCKs (§14.1-§14.5):** all have ≥1 detection sentinel + A-bullet anchor.
**Source fidelity (Parts VII+VIII):** verbatim or substantive match across §1.1.3 expansion + §1.1.14 + §6.11.
**Inherited inputs (SPEC.md):** §1.1.3, §1.1.13, §1.1.14 slot, §1.1.15 slot, §1.1.17, §6.10, §7 all read-confirmed.
**Cross-sub-drop boundary:** 5.4 does NOT edit §3.1.3 (5.2-owned); both UNKNOWNs routed to DROP_5b correctly.
**§6 cross-ref discipline:** §6.11 contains explicit cross-refs to §1.1.17 + §7 in opener, §6.11.2 body, and closing summary.
**C1 §1.1.14 slot:** reserved for 5.4 in container PLAN.md + OWNERSHIP_CONTRACT §2.
**C2 Mode-3 variants:** both `hylla-applied` and `hylla-applied-with-tests` named verbatim in Parts VII + VIII; SKETCH names both as planned-future; no MVP commitment.
**C3 §6.11 placement:** unambiguous insertion point between §6.10 (line 1068-1083) and `---`/§7 (line 1085-1087); no collision.

**No blocking findings.** SKETCH R1 + PLAN R1 are READY for build (Phase 4).

**Verdict:** **pass**

---

## Hylla Feedback

N/A — DROP_5.4 plan-QA touched non-Go files only (SPEC.md, SKETCH.md, PLAN.md, OWNERSHIP_CONTRACT.md, POLYGLOT_GDD_DESIGN_NOTES.md). Hylla is Go-only today; no MCP friction encountered.
