# DROP_5.5 — Plan QA Falsification (R1)

**Verdict:** fail (R1) — 2 CONFIRMED counterexamples, 1 borderline routed as Unknown.

**Drop:** DROP_5.5_CONFIG_CASCADE
**Round:** 1
**Reviewer:** go-qa-falsification-agent
**Reviewed:** SKETCH.md (R1), PLAN.md (R1)
**Authority sources read:** `POLYGLOT_GDD_DESIGN_NOTES.md` Part XIV (lines 854-978); `SPEC.md` §1.1.10–§1.1.17 + §3.1.3 + §3.1.6 + §3.1.14–§3.1.15 slot + §5.1–§5.10 + §6.11.2 + §7.1–§7.7; `OWNERSHIP_CONTRACT.md` (rows 17–80, §6 cross-ref mandate, §8 audit allow-list).

---

## §1 R5-broad-sweep posture

Applied broad-sweep from R1 per DROP_5.7 / DROP_5.4 lessons. All 14 attack vectors executed; nothing held back for later rounds.

---

## §2 Per-vector status (A1–A14)

| Vector | Status | Notes |
|---|---|---|
| A1 — Source fidelity (Part XIV verbatim) | PASS | Layer table preserved; minor amplifications (L3 example adds `models.<algo_id>`; L5 cross-ref updated `Part X` → `§3.X shadow-graph implementation`) consistent with cascade declarations |
| A2 — 7-layer completeness | PASS | L0/L1/L2/L3/L4/L5/L6 all named in `§3.1.15` verbatim block (SKETCH lines 59–65) |
| A3 — Slot vacancy verification | PASS | `§1.1.14` line 39 / `§1.1.16` line 40 gap confirmed; `§3.1.15` slot vacant after `§3.1.14` line 290; `§5.11` slot vacant after `§5.10` line ~720 |
| A4 — Cross-sub-drop ownership respect | PASS | SKETCH does not propose edits to `§3.1.3` enum (5.2), `§1.1.3` prose (5.4), `§7` prose (5.7), `§6.2` catalog (5.1); §7.2 / §7.7 are READ-references only |
| A5 — Bracket-resolution correctness | PARTIAL — see CE3 | `§7.2` partial-resolved (cascade-storage committed; specific keypath deferred); `§7.4` resolved; `§7.7` resolved; `§6.11.2` bracket NOT fully resolved (5.5 names cascade layer, not keypath; bracket text becomes stale) |
| A6 — Cross-ref discipline (§1.1.17 / §7 anchors) | PASS | `§3.1.15` body anchors §1.1.17 + §7 (line 67); per-tenant config isolation anchors (line 79); DGraph mirror L4 anchors (line 83); `§5.11` show / reload / shadow-isolate all anchor (lines 167–169). `§1.1.15` is an invariant statement, not an operation path — no anchor required |
| A7 — Sentinel grammar | FAIL — see CE2 | `§14.36` builder note says "exactly 1 match" but verbatim contains 2 occurrences of `hylla.config.set` (SKETCH lines 143 + 171). `§14.11` first clause is broken (`grep -v '§7\.7'` would exclude the only matching line — verbatim line 75 has `(per §7.7)` inline) but OR-fallback compensates. `§14.3` `grep -v '§2\.1'` is poorly-formed (excludes by line containing `§2.1`, not by section context) — works in practice |
| A8 — Fail-loud discipline | PASS | `models.<algo_id>` unresolved → "MUST fail loudly at startup — no silent fallback" (SKETCH line 75); `hylla.config.set` excluded from MVP (line 171); no silent precedence introduced. L0-defaulted keys with implicit fallbacks: acceptable (L0 IS the canonical default layer) |
| A9 — YAGNI on validation forward-pointer | PASS | Validation as named-but-empty axis comes directly from Part XIV §XIV.7 (lines 920–929); SKETCH faithfully reproduces source contract. Not speculative future-proofing |
| A10 — Single-droplet defensibility | PASS | 4 insertion sites (between 5.4's 3 sites / 1 round and 5.7's 5 sites / 5 rounds). All sites are SPEC.md markdown edits at distinct, non-overlapping anchor points. Defensible as single droplet |
| A11 — UNKNOWN routing legitimacy | PASS (with borderline note) | §9.1 (per-tenant goroutine cap keypath → multi-tenant drop) is legitimate — `[tenants.<tenant_id>]` table-family shape is committed in §3.1.15, only the specific server-wide cap keypath is deferred. §9.2 (style-lint keypath) is legitimate cascade-layer-not-keypath deferral. Routing through §9 to dev is correct |
| A12 — Stale-concept axis | PASS | No `v2`, no `next-gen Hylla`, no fantasy library types, no Anthropic tier names, no historical-resolution rollups in SKETCH or PLAN |
| A13 — Multi-occurrence-line audit | FAIL — see CE1 | SKETCH §3.1.15 verbatim line 79 contains literal `DROP_5.6` inside SPEC text that will land in SPEC.md. Violates the broader "no DROP-IDs in SPEC text" convention even if §2.7 LOCK's literal wording bars only `DROP_5.5` |
| A14 — `models.<algo_id>` canonical commitment | PASS | SKETCH §3.1.15 declares the keypath family, names examples (`models.dm_llm`, `models.concept_extraction`, `models.summarization`), defines L0–L6 resolution, names fail-loud (cross-ref §7.7), names L3 as idiomatic home. Canonical commitment per OWNERSHIP_CONTRACT row 77 |

---

## §3 Counterexamples (CONFIRMED)

### CE1 — DROP-ID leak in SPEC verbatim text (§3.1.15 per-tenant isolation paragraph)

**Severity:** medium

**Verbatim evidence** (SKETCH.md line 79, inside the `> ` quote-block that is the verbatim text the builder inserts into SPEC.md):

> "Per-tenant goroutine slot count (§7.2: 'default 4 workers per tenant; config-cascade-owned') is stored as a cascade key; the per-tenant cap keypath and its default value are declared at the multi-tenant dispatch sub-drop (**DROP_5.6** / future multi-tenant SPEC-revision drop). Config cascade resolution, DGraph mirror reads, and tenant-scoped writes all run per §1.1.17 and §7."

**Why this is a CE:**

1. SPEC.md convention is to use generic forward-pointer phrasing ("a future config-cascade SPEC-revision drop", "a future algo-registry SPEC-revision drop") and NEVER name specific drop IDs. Existing §7.2 / §7.7 in SPEC.md follow this convention.
2. The SKETCH's own LOCK §2.7 says: "No DROP-IDs in SPEC text. No `DROP_5.5`, no `5.5`, no `workflow/drops/` in SPEC.md diff." The literal wording bars only `DROP_5.5` / `5.5`, but the spirit and the existing-SPEC convention bar all specific drop IDs.
3. The integrity sentinel §14.31 catches only `DROP_5\.5|workflow/drops.*5\.5` — it does NOT catch `DROP_5.6`. Sentinel is too narrow to prevent this leak.

**Repro:**
- `Read SPEC.md` after builder applies SKETCH §3 verbatim → `DROP_5.6` appears in §3.1.15 prose.
- `grep -cE 'DROP_5\.6' SPEC.md` returns 1 (currently 0 in current SPEC).

**Resolution route:** revise SKETCH §3.2 verbatim text (line 79) to replace `(DROP_5.6 / future multi-tenant SPEC-revision drop)` with `(a future multi-tenant SPEC-revision drop)` — matches existing §7.2 / §7.7 / §7.4 phrasing. Additionally, broaden integrity sentinel §14.31 to `grep -cE 'DROP_[0-9]+(\.[0-9]+)?|workflow/drops' SPEC.md returns 0` so future drop-ID leaks fail-loud.

### CE2 — Sentinel §14.36 contradicts the verbatim text it polices

**Severity:** low-to-medium (sentinel inconsistency; builder will be confused by the §14.36 verification step)

**Verbatim evidence:**

SKETCH §1.1.15 verbatim (line 143):
> "Writing config requires editing TOML files + running `hylla.config.reload` (§5.11). SQLite is explicitly NOT used for config storage at any cascade layer — it is not in Hylla's stack at any layer (§1.1.13 extends to config specifically: no SQLite anywhere, including config). *Falsifiable: any Hylla code path that reads config from a source other than TOML + DGraph mirror, OR that writes config to SQLite, OR that treats the DGraph mirror as mutable by agents, OR that routes config edits through an MCP write tool (**`hylla.config.set` does not exist in MVP**)."

SKETCH §5.11 verbatim (line 171):
> "**NO `hylla.config.set` in MVP.**"

Sentinel §14.36 builder note (SKETCH line 240):
> "(Builder note: the check `grep -cE 'hylla\.config\.set' SPEC.md` should return exactly 1 match, located inside the exclusion statement in §5.11.)"

**Why this is a CE:** the verbatim text the builder is told to insert contains TWO occurrences of the literal `hylla.config.set` (§1.1.15 + §5.11), but sentinel §14.36 expects exactly ONE. The builder will fail §14.36 on a correct insertion, OR will be tempted to delete the §1.1.15 mention to make the sentinel pass. Either path is bad.

**Repro:**
- `grep -cE 'hylla\.config\.set' SPEC.md` after correct insertion = 2; sentinel expects 1; sentinel fails.

**Resolution route:** update §14.36 builder note to read "exactly 2 matches — one inside §1.1.15's falsifiable clause, one inside §5.11's NO-write-tool statement." Both occurrences are negations / exclusions; both are intended.

---

## §4 Borderline finding routed as Unknown

### CE3 (borderline) — §6.11.2 bracket text not updated by 5.5

**Severity:** low (stale-bracket cleanup, not a substantive content gap)

**Evidence:**

Current SPEC.md §6.11.2 line 1111:
> "Style lint (optional; consumer-configurable): consumers declare per-language linter commands in their config (§3.1.X config cascade; **exact keypath TBD by 5.5**)."

SKETCH §3.3 evidence cite (line 106) claims this bracket is "resolved." SKETCH §9.2 says 5.5 names only the cascade LAYER (L2/L3), not the keypath shape; exact keypath is "builder-drop scope for §6.11.2's consuming drop."

**Tension:** the §6.11.2 bracket says "TBD by 5.5"; after 5.5 lands, the bracket should be updated (either to "TBD by §6.11.2-consuming drop" or removed). But 5.5's SKETCH does NOT propose editing §6.11.2 — it's not in the insertion sites (§7). The bracket survives stale post-5.5.

**Why borderline, not CE:**
1. The deferral itself (keypath shape → consuming drop) is legitimate scope-respecting per A11.
2. §9.2 routes this to dev for confirmation OR sub-drop assignment.
3. The fix is mechanical bracket update — could land in DROP_5b retroactive sweep alongside other stale-bracket cleanups (e.g. OWNERSHIP_CONTRACT row 78–80 §3.1.3 / §1.1.16 retroactive items).

**Resolution route:** route to orchestrator + dev for one of:
- (a) Add §6.11.2 bracket-update to 5.5's insertion sites (5 sites instead of 4); update the bracket text in SKETCH §3 to clarify resolution.
- (b) Accept as DROP_5b retroactive-sweep item; explicitly mark in OWNERSHIP_CONTRACT.
- (c) Dev decides 5.5 owns the keypath shape inline (extending scope beyond current SKETCH).

---

## §5 Other observations (non-CE, not blocking)

- **§3.1.15 introduces new `[tenants.<tenant_id>]` table-family shape** (SKETCH line 79). Per OWNERSHIP_CONTRACT row 34 + row 44 cross-ref form, 5.5 owns the per-tenant cascade layer; introducing the table-family shape is in scope. Internal consistency with §9.1's deferral statement is borderline (§9.1 says "5.5 does NOT invent this keypath" — but `[tenants.<tenant_id>]` IS a new keypath shape). Defensible because §9.1 specifically refers to the per-tenant SERVER-WIDE goroutine cap keypath, distinct from the table-family shape. Not a CE; flagged for orchestrator awareness.
- **L5 cascade-table row cross-ref to `§3.X shadow-graph implementation`** (SKETCH line 64). `§3.X` is a future-marker for 5.6's shadow-graph predicate-prefix section per OWNERSHIP_CONTRACT row 49 (current candidates: `§3.X or §1.1.16`; §1.1.16 already taken). Adds a new unresolved forward-pointer bracket that 5.6 will need to close. Not a CE — consistent with existing `§3.1.X` / `§7.X` forward-pointer convention in SPEC.
- **Concrete cascade example inline TOML formatting** (SKETCH §3.2 lines 96–98): uses `[summary_policy]\ntoken_floor = 75` style inline code-spans with literal `\n`, not fenced code blocks. Part XIV uses fenced code blocks (design notes lines 936–939). Minor builder-readability concern — if SKETCH is treated as verbatim-copy, SPEC.md will render literal `\n`. Either acceptable (concrete example is illustrative, not load-bearing) or trivial-fix (builder converts to fenced blocks). Not a CE.
- **Sentinel §14.11 OR-fallback compensates for first-clause bug.** First-clause `grep -v '§7\.7'` excludes the verbatim line (which contains inline `(per §7.7)`); fallback clause `grep -A 5 'models\.<algo_id>' | grep -cE 'fail.*startup|startup.*fail'` works. Sentinel passes overall. Worth cleaning up in R2 but not a CE.

---

## §6 Summary

- **2 CONFIRMED counterexamples** (CE1 + CE2) — both surface-level fixes; substance of cascade design is sound.
- **1 borderline finding** (CE3) routed as Unknown for orchestrator + dev triage.
- **12 of 14 vectors PASS clean.** Core design (7-layer cascade, fail-loud rules, MCP read-only surface, models.<algo_id> family declaration, bracket resolutions §7.4 / §7.7) is well-grounded in Part XIV and OWNERSHIP_CONTRACT.

**Verdict:** fail (R1). Route SKETCH back to planner for R2 absorbing CE1 + CE2. CE3 surfaces to orchestrator for dev call on scope vs DROP_5b retroactive routing.

**R2 absorption recommendation:** narrow scope-fix pass (CE1 verbatim cleanup + CE2 sentinel note correction). Aim for 1 plan-QA round closure per DROP_5.4 precedent. The single-droplet shape, 4-insertion-site layout, and §3.1.15 / §1.1.15 / §5.11 / §3.1.6 content all stand.

---

## Hylla Feedback

N/A — action item touched non-Go files only (SKETCH.md / PLAN.md / SPEC.md / OWNERSHIP_CONTRACT.md are all markdown; one initial Hylla query against §6.11.2 confirmed Hylla is Go-only and the fallback to `Read` was correct, not a miss).
