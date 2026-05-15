# DROP_5.4 — PLAN_QA_FALSIFICATION (Round 1)

**Verdict:** pass

**Drop:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.4_GDD_PRIMITIVES_AND_LINTER_RESPONSIBILITY/`
**Inputs reviewed:** `PLAN.md` (R1), `SKETCH.md` (R1), `SPEC.md` (current state — §1.1.3:19, §1.1.13:29, §1.1.16:30, §1.1.17:31, §3.1.3 file_write_mode row:235, §6.9:1050, §6.10:1068, `---`:1085, §7:1087), `POLYGLOT_GDD_DESIGN_NOTES.md` Parts VII (lines ~440-509) + VIII (lines ~512-548), `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` (container §1.1.X slot table at lines 95-106), `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` (§1 rows 41/42/43/78/79; §6 cross-ref discipline; §2 §1.1.X slot reservation rows 93-94).
**Posture:** R5-broad-sweep from R1 per DROP_5.7 lesson — all 12 attack vectors run + adjacent-axis sweep (source fidelity beyond Parts VII/VIII; sentinel grammar by inspection; ownership-boundary across rows 41-43/78-79; cross-ref discipline mandate scope).

---

## Per-vector status

| # | Vector | Status |
|---|---|---|
| A1 | Source fidelity (Part VII + VIII verbatim) | mitigated (2 minor source-fidelity drifts; not load-bearing) |
| A2 | §1.1.14 slot scoping | not reproducible — slot correctly used; container PLAN row 102 + OWNERSHIP_CONTRACT §2 row 93 match |
| A3 | Cross-sub-drop ownership boundary (§3.1.3) | not reproducible — SKETCH §2.2 + §14.5 LOCK forbid §3.1.3 edits; UNKNOWNs §8.2 + §8.3 correctly deferred to OWNERSHIP_CONTRACT rows 78 + 79 |
| A4 | §6.11 cross-ref discipline (§1.1.17 AND §7) | not reproducible — SKETCH §5.2 verbatim has both anchors in opener + §6.11.2 + §6.11.3; §14.4 LOCK + §13.29/§13.30 sentinels enforce |
| A5 | §6.11 placement risk | not reproducible — verified SPEC.md §6.10:1068 ends ~1083; `---`:1085; §7:1087; §6.11 slot truly vacant |
| A6 | Sentinel grammar | mitigated (two structural sensitivities noted; not blocking) |
| A7 | Fail-loud discipline | not reproducible — needs-formatting marker surfaces always; parse-error auto-rollback explicit; linter strict/lenient both surface |
| A8 | YAGNI on §6.11 sub-sections | not reproducible — all three sub-sections load-bearing for MVP linter/formatter contract |
| A9 | Stale-concept axis | not reproducible — no v2, no DROP-IDs, no fantasy types, no historical-resolution rollups |
| A10 | Single-droplet defensibility | not reproducible — mirrors 5.1.1/5.2.1/5.3.1/5.7.1 precedent; one file, three insertion points, ~68 net markdown LOC |
| A11 | Mode-3 framing | not reproducible — "PLANNED FUTURE; post-dogfood only" explicit; both enum values named; 6–12 months estimate retained |
| A12 | Sentinel battery completeness | mitigated (two sentinel weaknesses noted as SUSPECTED — relies on builder diff discipline; not blocking) |

---

## Findings detail

### A1 — Source fidelity (Part VII + VIII verbatim) — MITIGATED

**Verified verbatim alignment:**

- Part VII §VII.3.1 → SKETCH §3.2 Mode 1: name `read-only-graph`, DEFAULT, agent-writes-files-via-own-tools, no Hylla on write path. Verbatim match.
- Part VII §VII.3.2 → SKETCH §3.2 Mode 2: name `shadow-metadata`, `graph_edit.*` on shadow, no file touched, infra = shadow-graph engine + `graph_edit.*` tools. Verbatim match.
- Part VII §VII.3.3 + VIII.4 → SKETCH §3.2 Mode 3: name `hylla-applied` / `hylla-applied-with-tests`, deferred to post-dogfood, API preservation rationale. Verbatim match.
- Part VII §VII.5 → SKETCH §4.2 §1.1.14: "MUST NOT run tests as part of any ingest / shadow-merge / edit cycle". Verbatim phrasing preserved.
- Part VII §VII.6.2 → SKETCH §5.2 §6.11.1 Tier A/B/C formatters: same library names (gofumpt, pelletier/go-toml/v2, encoding/json, prettier, ruff, rustfmt, clang-format, system-formatter-if-present). Verbatim match.
- Part VII §VII.6.3 → SKETCH §5.2 §6.11.2: parse-error always Hylla-owned + auto-rolled-back; style-lint optional + golangci-lint/eslint/ruff/clippy examples. Verbatim match.
- Part VIII §VIII.2 → SKETCH §3.2 Mode 3 infra: structural-edit primitives ~10-15 per language, formatter integration, linter integration, multi-edit atomicity, 6-12 months estimate. Verbatim match.

**Minor drifts (not load-bearing, mitigated):**

- **Drift 1 — strict/lenient default for style-lint.** Source VII.6.3: "edit rolled-back OR marked draft per consumer policy" — does NOT specify which is default. SKETCH §5.2 adds: "rolled back (strict mode, default) or marked as `draft` (lenient mode)" — assigns strict as default. This is a SKETCH author's interpretation. Severity: low (sensible safety default; fail-loud-aligned). Resolution: acceptable interpretation; builder may keep verbatim from SKETCH.
- **Drift 2 — LSP integration for refactoring omitted.** Source VIII.2 enumerates "LSP integration for refactoring" as a Mode 3 infrastructure item. SKETCH §3.2 omits this from the infrastructure list. Severity: low (LSP integration is per-language adapter scope; out of §1.1.3 invariant text scope). Resolution: acceptable abridgement.

### A2 — §1.1.14 slot scoping — NOT REPRODUCIBLE

**Verified:** container `PLAN.md` line 102 reserves `§1.1.14 | Hylla never runs tests | 5.4`. OWNERSHIP_CONTRACT §2 row 93 (line 93) matches. SPEC.md line 30 jumps from §1.1.13 directly to §1.1.16 — §1.1.14 slot vacant. SKETCH §4.1 + §4.2 use §1.1.14. PLAN.md droplet 5.4.1 inserts §1.1.14 after §1.1.13 (SPEC.md line 29).

### A3 — Cross-sub-drop ownership boundary — NOT REPRODUCIBLE

**Verified:** SKETCH §2.2 + §14.5 LOCK explicitly forbid §3.1.3 edits. SKETCH §8.2 routes `hylla-applied-with-tests` enum addition to orch (OWNERSHIP_CONTRACT row 78 confirms DROP_5b retroactive). SKETCH §8.3 routes shells-out-to-linter §6 row decision to orch. SKETCH §8.5 routes §3.1.3 row note stale-cleanup to orch (OWNERSHIP_CONTRACT row 79 confirms DROP_5b mechanical). All three boundary breaches correctly identified + deferred; none silently overridden.

### A4 — §6.11 cross-ref discipline — NOT REPRODUCIBLE

**Verified:** SKETCH §5.2 verbatim contains §1.1.17 + §7 anchors in three locations:

1. Opener paragraph 2: *"All formatting and linting operations that shell out to external tools or make LSP queries run per §1.1.17 and §7..."*
2. §6.11.2 body: *"Parse-error detection uses the same concurrent structural parsing path per §1.1.17 and §7."*
3. §6.11.3 closing: *"formatter dispatch + linter dispatch + parse-error structural parsing all run per §1.1.17 (Concurrent-by-construction) and §7 (Execution Model)."*

SKETCH §14.4 LOCK requires BOTH anchors (stricter than OWNERSHIP_CONTRACT §6 which requires §1.1.17 OR §7 — stricter is safe). Sentinels §13.29 (≥1 §1.1.17 within `-A 20` of §6.11) + §13.30 (≥1 §7 within same window) enforce automatically. PASS.

### A5 — §6.11 placement risk — NOT REPRODUCIBLE

**Verified directly from SPEC.md read:**

- §6.9 ends at line 1066.
- §6.10 starts at line 1068; content ends at line 1083 ("Consumers can discover oversized nodes via `metadata.split_exhausted=true` and apply their own post-processing.").
- Blank line at 1084.
- `---` separator at line 1085.
- §7 starts at line 1087.

§6.11 slot is truly vacant. SKETCH §5.1 + PLAN.md droplet step 3 instruct insertion immediately before the `---` separator preceding §7 — corresponds to inserting at line 1085 area (after §6.10 closing content). No §6.10/§6.11 collision risk.

### A6 — Sentinel grammar — MITIGATED

**31 sentinels (PLAN.md A1-A31; SKETCH §13.1-§13.31) inspected. Two structural sensitivities noted (non-blocking):**

- **§13.18 / §13.29 / §13.30 multi-anchor window.** `grep -A 20 '§6\.11' SPEC.md` matches the literal `§6.11` AND `§6.11.1` / `§6.11.2` / `§6.11.3` AND any §6.11 cross-ref in §1.1.14 or elsewhere; the `-A 20` window expands per match. This is benign — sentinels require ≥1 occurrence of §1.1.17 / §7 within the union of windows, which the verbatim §5.2 text satisfies in three locations. Multi-match is not a false-positive risk because the sentinels are existence-checks, not absence-checks.
- **§13.22 / A29 §1.1.15 absence sentinel.** `grep -cE '^- \*\*§1\.1\.15' SPEC.md` returns 0 verifies §1.1.15 was not accidentally created. Today's SPEC.md (no §1.1.15 bullet at all per line 30 going from §1.1.13 to §1.1.16) passes; post-builder must still pass (§14.3 LOCK explicit; sentinel covers).

All other sentinels (existence + integrity + cross-ref) inspected and grammatically well-formed: regexes match the verbatim text in SKETCH §3.2 / §4.2 / §5.2; absence-sentinels target distinct patterns; mage-check sentinel §13.31 covers the markdown-only no-op build path.

### A7 — Fail-loud discipline — NOT REPRODUCIBLE

**Verified:**

- **needs-formatting marker:** SKETCH §5.2 §6.11.1: *"No silent format-failure masking — the `needs-formatting` marker is always surfaced."* Explicit surface-loud even on success path.
- **Parse-error rollback:** SKETCH §5.2 §6.11.2: *"the edit is automatically rolled back and a structured error is returned to the caller naming the error position and edit that caused it."* Explicit error surface.
- **Style-lint failure:** SKETCH §5.2 §6.11.2: *"On linter failure, the edit is either rolled back (strict mode, default) or marked as `draft` (lenient mode) per consumer policy."* Both branches surface to caller.
- **§1.1.14 test-running ban:** absolute invariant + falsifiable clause naming test runner / test binary / test output. No silent ignore path.
- **Mode 3 deferred:** SKETCH §3.2 names "PLANNED FUTURE; post-dogfood only" loudly, not silently treated as MVP-shippable.

No silent defaults, silent precedence, or silent shadowing surfaces detected in 5.4 scope.

### A8 — YAGNI on §6.11 sub-sections — NOT REPRODUCIBLE

**Verified each sub-section load-bearing:**

- **§6.11.1 Formatters (Tier A/B/C):** directly maps Part VII §VII.6.2 — required to declare the 3-tier shipping model. Removing means the formatter contract is unstated. Load-bearing.
- **§6.11.2 Linters (parse-error + style-lint):** directly maps Part VII §VII.6.3 — required to separate Hylla-owned parse-error from consumer-configurable style-lint. Load-bearing for MVP linter responsibility.
- **§6.11.3 Responsibility boundary table:** synthesizes §6.11.1 + §6.11.2 + §1.1.14 into one scannable row matrix. NOT new policy — pure ergonomics. **Borderline YAGNI:** the table re-states what §6.11.1/.2 + §1.1.14 already say. However, the table makes the boundary scannable in one place; markdown ergonomic concession. Severity: trivial; defer to builder/dev judgment. Mitigated as ACCEPTED.

### A9 — Stale-concept axis — NOT REPRODUCIBLE

**Verified absent from SKETCH + PLAN.md SPEC-targeted prose:**

- No "v2" / "Hylla 2" / "next-gen Hylla" / "successor" / "Mark II" framing.
- No DROP-IDs (`DROP_5.4`, `5.4`, `workflow/drops/5.4`) in SPEC-targeted §3.2 / §4.2 / §5.2 verbatim text.
- No fantasy library type names (`ObjectCall`, `ObjectMode`, `ObjectResult`, `NoObjectGeneratedError`, `NewAgentTool`) in SPEC-targeted text. SKETCH §14.1 LOCK explicit.
- No Anthropic tier names ("Sonnet", "Opus", "Haiku") in SPEC-targeted text.
- No historical-resolution rollups ("resolved by R0 / formerly proposed / prior version") in PLAN.md or SKETCH normative SPEC content. Per memory `feedback_plan_docs_living_only`.

A9 sentinel coverage (§13.23 + §13.24 + §13.25) automates enforcement.

### A10 — Single-droplet defensibility — NOT REPRODUCIBLE

**Verified:**

- One file (`SPEC.md`).
- Three insertion points (§1.1.3 expansion, §1.1.14 new bullet, §6.11 new section).
- Net ~68 lines markdown (below 80-120 LOC droplet soft cap, even though cap is Go-LOC).
- No section renumbering (§14.2 + §14.3 + §14.5 LOCKs explicit).
- 31-sentinel battery covers all edit sites; failure locality preserved.
- Precedent: DROP_5.1.1 / DROP_5.2.1 / DROP_5.3.1 / DROP_5.7.1 are single-droplet SPEC.md amendments — pattern proven.

Multi-droplet split would fragment cohesive edits without QA benefit. Single droplet defensible.

### A11 — Mode-3 framing — NOT REPRODUCIBLE

**Verified:** SKETCH §3.2 Mode 3 verbatim opens with "**Mode 3 — `hylla-applied` / `hylla-applied-with-tests` (PLANNED FUTURE; post-dogfood only).**" Both enum variants named. Infrastructure scope summarized (per-language editor adapter, structural-edit primitives, formatter integration, linter integration, multi-edit atomicity). 6-12 months estimate retained from VIII.2. API-preservation rationale stated ("Mode 3 is named in this invariant and registered in §3.1.3 so the tuple's API does not change when mode 3 ships"). Framing avoids any MVP shipping commitment.

### A12 — Sentinel battery completeness — MITIGATED

**Two sentinel gaps surfaced (SUSPECTED, not blocking):**

- **Gap 1 — §1.1.3 falsifiable clause integrity.** SKETCH §14.2 LOCK requires the existing §1.1.3 text (through `*Falsifiable: a rebuild MCP surface that lacks the graph_edit + shadow tool families.*`) preserved verbatim. Sentinels §13.26 + A30 only check that the §1.1.13 bullet still exists AND that "GDD primitives are core" still appears. Neither verifies the existing FALSIFIABLE clause is intact. Builder discipline + diff review covers this. Mitigation: ACCEPTED — builder is instructed to verify §1.1.3 text intact pre-commit; orchestrator diff-review catches accidental deletion.
- **Gap 2 — §3.1.3 not modified.** SKETCH §14.5 LOCK forbids §3.1.3 edits. Sentinels §13.23 + A23 (no DROP_5.4 markers in diff) only check that no drop-ID slips in. No sentinel directly verifies §3.1.3 row 235 is unchanged. Builder discipline + diff review covers this. Mitigation: ACCEPTED — builder is instructed to confirm no §3.1.3 edits in diff pre-commit; orchestrator diff-review catches accidental edits.

Both gaps are diff-reviewable in seconds; not catastrophic. Optional enhancement: add `grep -cE 'shadow-graph pattern is the foundation for graph-driven-development' SPEC.md` returns ≥1 (covers Gap 1 verbatim falsifiable-clause-adjacent text); add `grep -A 1 '\`capability_tier.file_write_mode\`' SPEC.md | grep -cE 'shadow-metadata.*hylla-applied' returns ≥1` to assert §3.1.3 row 235 enum string intact. Not required for plan PASS.

---

## Adjacent-axis sweep (R5-broad-sweep posture)

Additional axes inspected beyond A1-A12:

- **A13 — Mode-3-only claim in §6.11.2.** Verified mode 1 + mode 2 do not touch source files; parse-error rollback applies only in mode 3 (correct per VII.3 + VIII).
- **A14 — Circular cross-ref between §1.1.3 and §3.1.3.** Both reference each other post-5.4 (§1.1.3 expansion text says "sub-axis (§3.1.3)"; §3.1.3 row 235 says "mode semantics defined in §1.1.3"). Mutual reference is expected and not a defect. Stale "forthcoming" wording in §3.1.3 row 235 captured by OWNERSHIP_CONTRACT row 79 as DROP_5b retroactive cleanup.
- **A15 — SKETCH §11 vs §5.2 inconsistency on cross-ref placement.** SKETCH §11 describes cross-refs as "in the §6.11 opener paragraph (not inside sub-section bodies individually)" but §5.2 verbatim text has cross-refs in opener + §6.11.2 + §6.11.3. SKETCH meta-doc internal inconsistency — `§11` description doesn't match `§5.2` verbatim. Severity: trivial (verbatim text wins; builder follows §5.2; sentinels accept ≥1 match anywhere within the §6.11 window). SUSPECTED, not blocking. Optional R2 cleanup: amend §11 to acknowledge cross-refs may appear in sub-section bodies for emphasis without violating §14.4 LOCK.
- **A16 — `hylla-applied-with-tests` not in §3.1.3 enum.** §3.1.3 row 235 currently lists `read-only-graph / shadow-metadata / hylla-applied` (3 values). SKETCH §3.2 names BOTH `hylla-applied` AND `hylla-applied-with-tests` in §1.1.3 prose. The asymmetry (prose names 4 values; enum has 3) is acknowledged by OWNERSHIP_CONTRACT row 78 as DROP_5b retroactive enum addition. Not 5.4's responsibility. PASS.
- **A17 — Cross-ref discipline scope.** §6 of OWNERSHIP_CONTRACT enumerates operation paths requiring §1.1.17/§7 anchors. Formatter/linter shell-out is adjacent to but not explicitly named. SKETCH §8.3 routes to orch correctly (open question, no silent override).
- **A18 — Container PLAN §1.1.X slot table coherence.** Slot table at container PLAN.md lines 99-106: §1.1.14 → 5.4 (this drop); §1.1.15 → 5.5; §1.1.16 → 5.2 (LANDED); §1.1.17 → 5.7 (LANDED). Sequence consistent. §1.1.18+ reserved for 5.6. No collision. PASS.
- **A19 — Plan-QA falsification per §6 mandate.** OWNERSHIP_CONTRACT §6 final sentence: "Plan-QA falsification on every sub-drop FROM 5.4 ONWARD (and every post-DROP_5 SPEC-amending drop) MUST attack the 'missing cross-ref to §1.1.17 / §7' case as a SUBSTANTIVE finding when any of the above operation paths appear without anchor." 5.4 §6.11 includes the cross-refs in three places — attack lands but with REFUTED outcome. Discipline satisfied.

---

## CONFIRMED counterexamples

**None.** All attacks either landed mitigated or not reproducible. Two SUSPECTED findings (Gap 1 + Gap 2 on §1.1.3 / §3.1.3 integrity sentinels; A15 SKETCH meta-doc inconsistency) — all non-blocking, mitigated by builder diff discipline + orchestrator diff review + sentinel battery existence-coverage.

---

## R5-broad-sweep summary

Per DROP_5.7 lesson (5-round plan-QA loop was caused by narrow-scope passes), R1 ran:

- **12 named attack vectors (A1-A12)** — all attempted.
- **7 adjacent axes (A13-A19)** — broad-sweep sweep beyond the named list.
- **Source fidelity** — full Part VII §VII.3-§VII.6.3 + Part VIII §VIII.1-§VIII.4 cross-checked verbatim.
- **Sentinel grammar** — all 31 sentinels inspected for grep regex well-formedness against verbatim §3.2 / §4.2 / §5.2 text.
- **Ownership boundary** — OWNERSHIP_CONTRACT §1 rows 41/42/43/78/79 cross-checked against SKETCH scope + open routes.
- **Cross-ref discipline** — §6 mandate scope verified against §6.11 content + open question routing.
- **Stale-concept sweep** — v2 / DROP-IDs / fantasy types / Anthropic tiers / historical-resolution all absent.

**No deferred attack family.** PASS verdict is broad-sweep-confirmed.

---

## Hylla Feedback

N/A — action item touched non-Go files only (SPEC.md + SKETCH.md + PLAN.md + OWNERSHIP_CONTRACT.md are markdown; no Hylla MCP queries needed). Bash `grep` against `SPEC.md` was sandbox-denied for the QA agent; mitigated by reading the file directly via `Read` (line-numbered output proved equally effective for §6.10/§6.11/§7 placement + §1.1.13/.14/.15/.16 slot verification). Not a Hylla MCP issue.

---

## Verdict synopsis

**PASS — Round 1 broad-sweep clean.** 12 attack vectors run; 7 adjacent axes swept; 2 minor source-fidelity drifts mitigated; 2 sentinel weaknesses noted as SUSPECTED but covered by builder diff discipline; 1 SKETCH meta-doc inconsistency noted (optional R2 cleanup, non-blocking). No CONFIRMED counterexample. Plan is dispatch-ready for Phase 4 builder.
