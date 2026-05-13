# DROP_5.3 — Plan QA Proof Review

## Plan — Round 1

**Reviewer:** go-qa-proof-agent (subagent)
**Date:** 2026-05-12
**Scope:** PLAN.md droplet 5.3.1 + acceptance bullets A1-A29 (A1-A26 prior; A27/A28/A29 NEW from TME-audit 2026-05-12)
**Inputs read:** WORKFLOW.md, project CLAUDE.md, OWNERSHIP_CONTRACT.md, SKETCH.md (R2; §§1-16 + §14 locks), PLAN.md, POLYGLOT_GDD_DESIGN_NOTES.md Parts IV / XVIII / XIX, SPEC.md (current state at lines 14-30, 196-280, 610-770).
**Context7 calls:** 3 (resolve-library-id `Dgraph` + 2 query-docs calls on `/dgraph-io/dgraph` covering @index/JSON sub-fields and @facets traversal filtering).

---

### Verdict per area

| Area | Verdict | Notes |
|---|---|---|
| §1 SKETCH-PLAN faithfulness (decomposition) | **pass** | Single droplet matches SKETCH §12 + §14.1 LOCK; precedent from 5.1 / 5.2. |
| §2 SPEC sentinel grammar — A1, A2, A3, A4, A5, A6, A7, A8 | **mixed — see P1, P2, P3** | A4 Context7 evidence is unverified; A26 sentinel count is impossible. |
| §3 Cross-sub-drop boundary discipline (OWNERSHIP_CONTRACT §1 + §6) | **pass** | All A1-A29 cross-refs use the canonical anchor forms from SKETCH §9 + OWNERSHIP_CONTRACT §1. |
| §4 SPEC §6.3 / §6.6 / §6.7 placement | **mixed — see P4** | Current SPEC §6.3-§6.7 headings use `### 6.X` (no §); sentinels in A5/A7/A8/A9/A10/A11-A18 + A29 §13.50 assume `### §6.X` form. |
| §5 A26 §1.1.X slot preservation sentinel | **fail — see P3** | Sentinel threshold ≥16 is unsatisfiable; only 14 §1.1.X bullets exist + §1.1.17 stub from A29 = 15 (and 17 is outside the regex range anyway). |
| §6 A27 skip-list predicate grammar (NEW) | **pass with caveat — see P5** | 4 predicate types coherent and Go-const friendly; fail-loud rule is enforceable at compile/test time; minor wording in sentinel §13.41 enumeration. |
| §7 A28 target_id namespace grammar (NEW) | **mixed — see P6, P7** | Scheme-form vs artifact-form disambiguation by `@`-before-first-`:` rule works for the 3 SKETCH §6.7.8 examples; reserved scheme set enumerated; minor gap on the `https://...` example which contains no `@` and no single trailing scheme-colon body. |
| §8 A29 §1.1.17 SLOT + invariant statement stub (NEW) | **pass** | SKETCH §14.10 REFINED 2026-05-12 explicitly permits the stub; A29 sentinel §13.49 enforces the forbidden-list at `git diff` grep level; §13.50 enforces §6.3 anchor replacement scope correctly. |
| §9 DGraph v25 Context7 mandate | **fail — see P2** | A4 commits SPEC to `@index` on JSON sub-field booleans, which is NOT in current DGraph v25 documented capabilities (Context7-verified); A11-A15 + A17-A18 `@facets` traversal filtering not confirmed by Context7 either (snippets unavailable). |

---

## Findings

### P1 — [Axis: spec-conformance] [severity: medium] A2 cross-ref form conflict between PLAN (§4.10) and design notes IV.6 (§4.1)

**Claim.** A2 prose says human-curated edge cross-refs land in "§4.1.1 or §4.3 cross-ref area" (the sentinel §13.2 description). Design notes Part IV.6 commits the re-review version dimension to **§4.1** (not §4.1.1). SKETCH §4.1 LOCK F2 then refines this to a NEW sub-section §4.1.1.

**Evidence pointer.** PLAN.md A2; SKETCH §4.1 (LOCK F2); design notes Part IV.6 line 296 (`§4.1 — name the re-review version dimension explicitly`); SPEC.md line 30 (§1.1.16 only — no §4.1 reference; current SPEC §4.1 is in §4 area).

**Reasoning.** No actual conflict — Part IV.6 was the early design-notes recommendation, refined by SKETCH F2 to §4.1.1. PLAN.md A2 correctly tracks the refined target. The proof is that A2 explicitly names "one in §4.1.1 OR §4.3 cross-ref area" and SKETCH §4 lands the new sub-section at §4.1.1. Annotated for falsification's benefit (likely they'll flag this).

**Fix hint.** No PLAN.md change needed; the falsification sibling may flag this as a contradiction — record this finding as the resolved-design-history note.

### P2 — [Axis: spec-conformance + acceptance-criteria-coverage] [severity: HIGH] A4 commits SPEC to DGraph `@index` on JSON sub-field boolean — NOT a Context7-documented v25+ capability

**Claim.** A4 mandates SPEC §4.1.1 SPEC text MUST include "an explicit DGraph `@index` requirement for `enrichment_metadata.review_due` — the boolean sub-field on the hot re-review query path (LOCK C4)." This commits SPEC to a schema form Context7 cannot confirm DGraph v25+ supports.

**Evidence pointer.**
- Context7 query 1 (`/dgraph-io/dgraph`, "v25 DQL schema @index on JSON sub-field or nested field boolean type indexing syntax"): returned only top-level predicate indexing examples (`name: string @index(...) .`, `age: int @index(int) .`, `created_at: datetime @index(hour) .`, `embedding: float32vector @index(hnsw(...))`). Per Dgraph's own DQL MCP prompt: *"DQL supports various data types such as `string`, `int`, `float`, `bool`, `datetime` (RFC3339 format), `geo` for geographical data, `uid` for node links, and `float32vector` for vector similarity searches."* **JSON / object types are NOT in DQL's documented type set; sub-field indexing is NOT documented.**
- SKETCH §4.2 + §14.3 LOCK C4 + OWNERSHIP_CONTRACT §7 all assume the JSON-sub-field-`@index` form exists.

**Reasoning.** DGraph v25 uses flat predicates. The conventional shape for the `enrichment_metadata` object as described in SKETCH §4.2 (5 sub-fields: `algo_provenance`, `algo_version`, `review_due`, `last_reviewed_at`, `review_pass`) is one of:

1. **Flatten to 5 top-level predicates** — `enrichment_algo_provenance: string @index(exact) .`, `enrichment_review_due: bool @index(bool) .`, etc. Loses the JSON grouping but gains documented `@index` support. **This is the well-trodden DGraph path.**
2. **Single JSON-as-string predicate** — `enrichment_metadata: string .` (no index). Forces full-scan to filter by sub-field. **Performance claim in §4.4 (`efficient WHERE enrichment_metadata.review_due = true` query) does NOT hold under this shape.**
3. **Type predicate with nested type definition** — DGraph types CAN compose, but the type definition is the surface for object grouping, not JSON-on-predicate. Index goes on the leaf predicates of the nested type.

A4's SPEC commitment as currently worded (JSON sub-field + `@index`) does not match documented DGraph v25 schema semantics. The builder will hit this at build time when trying to write the `@index` annotation form per OWNERSHIP_CONTRACT §7's "Context7 for current DGraph v25+ DQL semantics" mandate.

**Fix hint.** Three options for the planner to consider with dev:

- **Option (a) — Flatten the schema.** Revise SKETCH §4.2 + §14.3 LOCK C4 + A4 + A17/A18 to declare 5 sibling flat predicates (`enrichment_algo_provenance`, `enrichment_review_due`, etc.) with documented `@index` directives. Drop the "JSON sub-field" framing. **Likely the right call given Context7 evidence.**
- **Option (b) — Defer the index commitment.** Revise A4 to say "SPEC text MUST commit to an efficiently-queryable schema for `review_due`; exact DGraph schema form (flat predicates vs JSON-string vs nested type) defers to the first DGraph-touching code drop (DROP_11)." This keeps SPEC intent without committing to a specific @index form Context7 cannot confirm.
- **Option (c) — Builder re-verifies via Context7 + DGraph v25 release notes at build time.** Leave the lock as-is; require the builder to surface the Context7 outcome in BUILDER_WORKLOG.md and escalate if the documented form differs. **Risk: defers a known-unverified claim to build phase.**

This is a substantive Round-1 finding that should be routed to dev for direction. Dev confirmed the DGraph v25+ DQL discipline mandate in OWNERSHIP_CONTRACT §7 explicitly so this kind of evidence gap surfaces during plan-QA, not at build time.

### P3 — [Axis: acceptance-criteria-coverage] [severity: HIGH] A26 sentinel §13.36 threshold ≥16 is unsatisfiable

**Claim.** A26's sentinel §13.36 reads: `grep -E '^- \*\*§1\.1\.(1[0-6]|[1-9])\b' SPEC.md` returns ≥16 matches. The regex matches §1.1.1 through §1.1.16 inclusive. Current SPEC.md has only **14** matching bullets at lines 17-30 (§1.1.1 through §1.1.13 plus §1.1.16 — NOT §1.1.14 or §1.1.15, which OWNERSHIP_CONTRACT §2 reserves for 5.4 and 5.5 respectively, neither of which has built yet). After 5.3's diff lands §1.1.17 as a STUB (per A29), §1.1.17 is OUTSIDE the regex character class `[1-6]` and is not counted — and even if the regex were widened, the post-5.3 count would be 15 not 16.

**Evidence pointer.** SPEC.md lines 17-30 (visible §1.1.X bullets); OWNERSHIP_CONTRACT.md §2 (table — §1.1.14 reserved for 5.4, §1.1.15 reserved for 5.5); PLAN.md A26 sentinel text; SKETCH §11 (slot table) + §14.10 REFINED.

**Reasoning.** A26's descriptive text says "Existing §1.1.1 through §1.1.16 all present and unmodified" — but §1.1.14 and §1.1.15 are NOT yet in SPEC. The sentinel as written cannot pass at build time. The sentinel must be revised either to (a) enumerate the specifically landed slots, or (b) lower the threshold AND widen the regex to count §1.1.17, or (c) reformulate as a non-regression check (no §1.1.X bullet present pre-build is removed; one new §1.1.17 bullet is added).

**Fix hint.** Revise A26 sentinel §13.36 to one of:

- `grep -E '^- \*\*§1\.1\.(1[136]|[1-9])\b' SPEC.md` returns exactly the count of pre-existing landed slots (14) — i.e. drop §1.1.14 and §1.1.15 from the regex range — then add a separate sentinel `grep -E '^- \*\*§1\.1\.17\b' SPEC.md` returns ≥1.
- Alternative: pre-build snapshot the count via `EXPECTED=$(grep -cE '^- \*\*§1\.1\.[0-9]+\b' SPEC.md)`; post-build assert `$EXPECTED + 1` (the one new §1.1.17 stub).

Builder must not be put in the position of debugging an unsatisfiable sentinel.

### P4 — [Axis: spec-conformance] [severity: HIGH] §6.3 / §6.4 / §6.5 / §6.6 / §6.7 SPEC headings currently use `### 6.X` (no `§`); A5/A7/A8/A9/A10/A11-A18/A29 §13.50 sentinels assume `### §6.X`

**Claim.** Current SPEC.md uses heading form `### 6.3 Enrichment hooks language-agnostic` (line 696), `### 6.4 MCP search shape across all ingested languages` (line 700), `### 6.5 Language set` (line 704), `### 6.6 Doc-format adapters` (line 714), `### 6.7 Patterns from ta worth evaluating` (line 740). These are missing the `§` sigil. By contrast, §6.2 (line 616), §6.8 (line 753), §6.9 (line 784), §6.10 (line 802) DO carry `§`. SPEC heading form is internally inconsistent.

The acceptance sentinels in PLAN.md A5, A6, A7, A8, A9, A10, A11, A12, A13, A14, A15, A16, A17 (implicit), A18 (implicit), A29 §13.50 all anchor their `awk` extractions to `^### §6\.3` / `^### §6\.6` / `^### §6\.7` — they will return 0 matches against the current heading form.

**Evidence pointer.** SPEC.md lines 696 (`### 6.3 Enrichment hooks`), 700 (`### 6.4 MCP search`), 704 (`### 6.5 Language set`), 714 (`### 6.6 Doc-format adapters`), 740 (`### 6.7 Patterns from ta`); compare with line 616 (`### §6.2`), 753 (`### §6.8`); A5 sentinel `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md`; A29 §13.50 sentinel `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md`.

**Reasoning.** Two equivalent fixes:

- **(a) Builder normalizes the §6.X headings during this drop** — replace `### 6.3` → `### §6.3` (and §6.4, §6.5, §6.6, §6.7) as part of the 5.3 diff. This costs 5 line edits and aligns SPEC heading form. The 5.3 diff is the natural place since it's amending §6.3 + §6.6 + adding §6.7 anyway.
- **(b) Sentinels relaxed to match `### (§)?6\.X`** — change each `awk '/^### §6\.X/' to `awk '/^### §?6\.X/'`. Cheaper to write but leaves SPEC inconsistent.

**Fix hint.** Plan should adopt (a). Add an acceptance bullet (call it `A30 — §6.3 / §6.4 / §6.5 / §6.6 / §6.7 heading normalization`) instructing the builder to standardize the heading form during the same diff. Sentinel: `grep -cE '^### §6\.[3-7] ' SPEC.md` returns exactly 5. This also makes the existing A5/A7/A8/A9/A10/A11-A18/A29-§13.50 sentinels actually pass. Without this, the builder will hit a "sentinels all fail" surprise and need a Round-2 fix.

**Sub-finding (related to A29 §13.50):** A29 sentinel §13.50 includes `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '\[FUTURE §1\.1\.17\]'` returns 0 (no remaining bracket-markers) AND `... | grep -cE '§1\.1\.17'` returns ≥1. Both halves depend on the `### §6.3` heading form. With current `### 6.3` form, both halves degrade to "false pass" (zero matches in an empty awk range — vacuously satisfies the "= 0" half but vacuously fails the "≥1" half). The fix in A30 resolves this implicitly.

### P5 — [Axis: spec-conformance] [severity: LOW] A27 skip-list predicate grammar is coherent; minor wording gap

**Claim.** A27's 4-predicate-type grammar (basename_literal / basename_suffix / dir_component / exact_relative_path) is coherent, Go-const-friendly, and mutually disjoint by predicate-type-tag (predicates are tagged literal-only matchers, not pattern-matchers). The fail-loud rule "if the same literal appears under two different predicate types in the binary const... Hylla refuses to compile/start" IS enforceable at compile/test time via a `go:generate` consistency check OR a top-level `init()`-time validator wrapped in `t.Fatal` from a generated test. **A27's compile/test-time claim holds.**

**Evidence pointer.** PLAN.md A27 text; SKETCH §6.6.5 (placement); memory `feedback_fail_loud_always`; design notes Part XVIII (skip-list contents).

**Reasoning.** Verifying each predicate type:

- **basename_literal** (`go.sum`, `.DS_Store`): exact filename equality. Trivially literal.
- **basename_suffix** (`.exe`, `.pyc`): literal trailing-string match on basename. **Caveat:** the wording "exact extension match including the dot" + "NOT a glob — only a literal trailing-string match on the basename" risks confusion with the `dir_component` predicate when a directory has a `.zip`-suffixed name (e.g. some test fixture dirs). The match-order shortcircuit clause "basename_literal then basename_suffix then dir_component then exact_relative_path" handles this — but the SKETCH text should make match-order explicit too. A27 acceptance text correctly enforces the order.
- **dir_component** (`node_modules`, `__pycache__`, `target`, `.git`): any path component equals one of a literal set. Naturally disjoint from basename_* predicates. **Note:** `.git` is BOTH a basename (when looking at the directory's own entry) AND a dir_component (when looking at children under it). This is fine — match-order handles it. A27 wording is consistent.
- **exact_relative_path**: literal full-path match. Disjoint from all 3 above (different scope). MVP-empty per A27.

The Go-const friendliness check: each predicate type is naturally expressible as a `var <predicate>List = []string{...}` slice in the binary; the validator at init() time can union the 4 slices and detect duplicates via map[string]predicateType. Compile-time strictness requires `go:generate` codegen or a code-style check; **runtime fail-loud at init() is the documented form**, which is acceptable as "compile/test-time" per Go convention (an `init()`-time panic fires during `go test`).

**Caveat — sentinel wording.** A27 sentinel §13.41 reads `awk '/^### §6\.6\.5/,/^### §[0-9]/' SPEC.md | grep -cE '(basename_literal|basename_suffix|dir_component|exact_relative_path)'` returns ≥4. **This counts MATCHES across the awk range, not distinct predicate types.** If the SPEC text mentions `basename_literal` 3 times in §6.6.5 and never mentions `exact_relative_path`, the sentinel passes with 3+ matches but the SPEC is incomplete on 1 of 4 predicates. **Sentinel should be tightened to require ≥1 match per predicate type, not ≥4 total.**

**Fix hint.** Tighten A27 sentinel §13.41 to four separate `grep -c` calls (one per predicate type), each ≥1. Optionally add explicit match-order language to the SKETCH-derived SPEC text so the builder doesn't leave it as a footnote.

### P6 — [Axis: spec-conformance] [severity: MEDIUM] A28 scheme-form `https` example does not fit the documented ABNF

**Claim.** A28 reserved-scheme set includes `https` / `http` ("external URL"). The grammar declares scheme-form as `<scheme>:<body>` where `<scheme>` is `ALPHA *( ALPHA / DIGIT / "-" )`. The example `https://github.com/foo/bar` parses as scheme=`https`, body=`//github.com/foo/bar`. The body's leading `//` is RFC 3986 URI-syntax artifact, not Hylla-specific. **OK so far.** BUT: detecting artifact-form via "presence of `@` before the first `:`" — `https://github.com/foo/bar@v1.2.3:Func` would mis-classify as artifact-form (the `@v1.2.3` is before the `:Func`), even though the URL prefix is `https://`. The disambiguation rule's edge case is unaddressed.

**Evidence pointer.** PLAN.md A28; SKETCH §6.7.8 examples (3 examples: `arxiv:1234.5678`, `github.com/foo/bar@v1.2.3:internal/baz/Func`, `graph:biology/concept:dna-replication`); A28 grammar `<scheme>:<body>` + `<artifact-ref>:<relative-path>` + `presence of @ before first colon` disambiguation.

**Reasoning.** The 3 SKETCH §6.7.8 examples conform:

- `arxiv:1234.5678` — no `@`, scheme-form, scheme=`arxiv` matches reserved. PASS.
- `github.com/foo/bar@v1.2.3:internal/baz/Func` — `@` before first `:`, artifact-form. PASS.
- `graph:biology/concept:dna-replication` — no `@`, scheme-form, scheme=`graph` matches reserved. PASS.

But the disambiguation rule fails on the (legitimate) `https://github.com/foo/bar@v1.2.3:Func` case — a versioned GitHub URL as `https` external reference. Current rule says: "`@` before first `:` → artifact-form." That would mis-classify this URL. Equally, a versioned `pypi:cobra@1.2.3:Func` (scheme + version segment) is ambiguous.

The fix is one of:

- **(a) Disambiguation by scheme-table-first**: if the leading `<token>:` parses as a reserved scheme (e.g. `https`, `arxiv`, `graph`, ...), treat as scheme-form regardless of `@` presence. Only fall through to artifact-form if no reserved-scheme prefix.
- **(b) Require artifact-form to NOT match a reserved scheme**: enforce `<artifact-ref>` does not start with `<reserved-scheme>:`. Fail-loud config-error if ambiguous.
- **(c) Drop `https`/`http` from the reserved scheme set**: treat URL-form as a sub-case of external-non-ingested with metadata.url. **Probably overrestricts.**

**Fix hint.** Revise A28 disambiguation to (a). Add a sentinel: pick a scheme-form-with-@ test vector (e.g. `pypi:cobra@1.2`) and assert the SPEC declares it as scheme-form, not artifact-form.

### P7 — [Axis: parallelization-graph] [severity: LOW] A28 reserved scheme set is forward-extensible but lacks an extension-protocol sentinel

**Claim.** A28 reserved-scheme set names 10 schemes (`graph`, `arxiv`, `doi`, `pypi`, `npm`, `cargo`, `gopkg`, `https`, `http`, `file`). The text says "extension by future drop is allowed but must amend this section, not silently extend." Good — fail-loud on unknown scheme is encoded in the fail-loud rule. But there's no sentinel verifying the SPEC text uses an explicit-list pattern (e.g. enumerated Go const) vs a registry-pattern (open registration). **Either works** but they have different downstream implications.

**Evidence pointer.** PLAN.md A28 text; SKETCH §6.7.8 (no equivalent enumeration in source — A28 is the first place the reserved set is declared); design notes Part XIX.8 (cross-graph + cross-artifact + external-non-ingested — names 3 schemes by example, not by enumerated reserved set).

**Reasoning.** This is a forward-design choice the SPEC should make explicit. The acceptance bullet should clarify whether the reserved set is closed (Go const, fail-loud on any non-listed scheme) or open-registry (`schemeregistry.Register("newscheme")` in adapter init, like the kind registry per §6.2). **Closed seems aligned with "primitives-not-policy" + "ingest-all-minus-binary-skip-list" pattern from 5.3.** Open-registry would match the kind-registry pattern from 5.1 §6.2.

**Fix hint.** Add a planner-to-dev question (route via orch) — does the reserved scheme set ship as a closed Go const (like the skip-list) or an open registry (like kinds)? **Probably closed for MVP** (matches the 5.3 simplification ethos); leave open-registry as a post-MVP refinement. Add sentinel: `awk '/^### §6\.7\.8/,/^### §[0-9]/' SPEC.md | grep -cE '(reserved.{0,40}scheme.{0,40}(closed|const|enumerated|amend this section))'` returns ≥1.

### P8 — [Axis: spec-conformance] [severity: LOW] A29 forward-pointer scope is correctly limited but §13.50's "0 remaining bracket-markers in §6.3" assumes builder catches ALL bracket-markers

**Claim.** A29 §13.50 requires: `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '\[FUTURE §1\.1\.17\]'` returns 0 (no remaining bracket-markers to §1.1.17 in §6.3 area). The SKETCH writes §6.3 amended text with multiple `[FUTURE §1.1.17]` markers (e.g. SKETCH §5.2's "EXECUTION MODEL... is defined in `[FUTURE §1.1.17]` and `[FUTURE §7]`" line plus §5.5 cross-ref-requirement table line). The builder is required to replace ALL of them within §6.3 with concrete `§1.1.17` — but the `[FUTURE §7]` markers in §6.3 stay (per A29 wording). **OK so far.** Risk: builder mis-replaces only the obvious one and leaves a hidden marker in the table or footnote.

**Evidence pointer.** PLAN.md A29 §13.50 text; SKETCH §5.2 line "EXECUTION MODEL — concurrent dispatch, scheduling, pool sizing — is defined in `[FUTURE §1.1.17]` and `[FUTURE §7]`"; SKETCH §5.5 cross-ref-requirement; SKETCH §9.3 table — line "Cascade walking (§6.3 ORDER) → `[FUTURE §1.1.17]`+`[FUTURE §7]`".

**Reasoning.** §13.50 sentinel-form is correct: `grep -cE '\[FUTURE §1\.1\.17\]'` inside §6.3 awk range returns 0 = all replaced. The risk is that the builder's diff covers the `### §6.3` body but misses, e.g., a §6.3-internal table cell that still says `[FUTURE §1.1.17]`. The sentinel catches this — pass.

A29 wording "5.3 does NOT author scheduler / pool / back-pressure content" — sentinel §13.49 (`git diff HEAD SPEC.md | grep -E '^\+.*(ready-queue scheduler|goroutine pool size|back-pressure semantics|dispatch quota)' | wc -l` returns ≤1) is the correct enforcement form. It correctly permits the single forward-pointer line in §1.1.17 that says "Concrete falsification clauses, ready-queue scheduler, goroutine pool sizing, and back-pressure are owned by §7 (DROP_5.7 scope)." **One match expected, hence ≤1.** Good.

**Fix hint.** No PLAN.md change. The combination of §13.49 + §13.50 + §13.47 + §13.48 + §13.46 covers the A29 scope well. Note this as a verified-correct stub for falsification's reference.

### P9 — [Axis: spec-conformance] [severity: LOW] A26 description says "5.3 lands §1.1.17 as STUB only per A29 below (refined §14.10 LOCK)" — but A26 sentinel §13.36 regex range `(1[0-6]|[1-9])` does NOT cover 17

**Claim.** A26's descriptive text says §1.1.17 is landed by A29. The sentinel regex `(1[0-6]|[1-9])` matches 1-9 and 10-16, **not 17**. After 5.3's diff, the new §1.1.17 bullet exists but is invisible to §13.36's count. The threshold ≥16 is then computed against pre-existing 14 bullets that match — fails.

**Evidence pointer.** PLAN.md A26 text; PLAN.md A26 sentinel §13.36; cross-ref §13.46 (which DOES match §1.1.17 separately).

**Reasoning.** Two issues compound (already covered in P3 from the threshold angle):

1. Regex range tops at 16; §1.1.17 is uncounted.
2. Threshold ≥16 doesn't match the actual landed count even with §1.1.17 included (would be 15).

The fix in P3 (separate sentinels per slot or widened regex with corrected threshold) resolves this.

**Fix hint.** Tied to P3.

---

## Missing Evidence

### M1 — Context7 confirmation of @facets traversal filtering syntax for v25

**Claim.** A11 through A18 commit SPEC to `@facets` traversal queries on `depends_on` edges with facets `is_test_only`, `is_cross_language`, `is_external_non_ingested`, etc. SKETCH §6.7.10 enumerates GDD validation use cases queryable via DGraph `@facets`.

**Missing evidence.** Context7 query returned no specific `@facets` traversal-filtering snippets — only generic DQL query examples. Cannot confirm the documented v25+ `@facets` filtering syntax form.

**Routing.** Builder MUST re-verify via Context7 at build time (per OWNERSHIP_CONTRACT §7 DQL discipline mandate). If Context7 STILL returns no `@facets` examples, builder should escalate to orch before authoring the SPEC commitment. The DGraph well-known docs (outside Context7) DO document `@facets` traversal filtering as `someEdge @facets(eq(facet_name, value)) { ... }` — but plan-QA cannot rely on un-Context7-verified well-knowns per the spawn prompt mandate.

### M2 — Test-dep direction LSP detection feasibility

**Claim.** A13 (and SKETCH §6.7.5) say "LSP + tree-sitter detect test direction natively via build tags / file-naming conventions / `#[cfg(test)]` / `_test.go` suffix."

**Missing evidence.** Plan-QA does not have Go-LSP / tree-sitter source-of-truth on whether `_test.go` suffix detection is mainline LSP territory or per-adapter ad-hoc. The 5.3 SPEC text just declares "detected natively" without naming an adapter-port responsibility. This is OK because per-language adapter drops (DROP_16+ Go, DROP_17+ TS+JS) will implement test-dep direction concretely — SPEC §6.7.5 declares the schema, not the detection.

**Routing.** No PLAN.md change needed. Recommend the builder cites which adapter is responsible for test-dep classification (likely the StructuralMapper port) in §6.7.5's SPEC text as a forward-contract. Soft suggestion; not a finding.

---

## Context7 Confirmation Block

**Library:** `/dgraph-io/dgraph` (resolved via `mcp__plugin_context7_context7__resolve-library-id`; query: "DGraph v25 DQL schema @index on JSON sub-field boolean and @facets traversal filter"; reputation High; 476 code snippets).

**Query 1 (A4 evidence):** "v25 DQL schema @index on JSON sub-field or nested field boolean type indexing syntax"
- **Result:** Only top-level predicate indexing examples returned. Per Dgraph's MCP prompt at `github.com/dgraph-io/dgraph/blob/main/dgraph/cmd/mcp/prompt.txt`, the DQL types are exactly `string`, `int`, `float`, `bool`, `datetime`, `geo`, `uid`, `float32vector`. **JSON / object types not in DQL's documented type set.** `@index` directives apply only to documented scalar types. **A4's commitment to `@index` on JSON sub-field boolean is unverified.** See P2.

**Query 2 (A11-A18 evidence):** "@facets on predicate query filter by facet value e.g. is_test_only or version, traversal facet filtering syntax"
- **Result:** Generic DQL query / HTTP API examples returned; no `@facets` traversal-filter snippets. **Cannot confirm v25+ `@facets` traversal-filter syntax via Context7.** See M1.

**Query 3 (A4 deeper):** "predicate types supported - string, int, float, bool, datetime, geo, uid - and which can be indexed. Is there a JSON or object type in DQL schema?"
- **Result:** Same documented type list. **JSON type confirmed absent from documented DQL schema types.**

---

## Overall Verdict

**Verdict: FAIL — Round 1.**

The plan is well-structured at the decomposition level (single droplet matches SKETCH §14.1 LOCK + precedent) and the cross-sub-drop boundary discipline is correct. A1-A3 / A5-A8 / A19-A25 / A27 / A29 are largely sound. **Three substantive findings block plan acceptance:**

- **P2 (high)** — A4's DGraph `@index` on JSON sub-field commitment is unverified by Context7; needs dev call on flatten-vs-defer-vs-builder-reverify.
- **P3 + P9 (high, compound)** — A26 sentinel §13.36 threshold ≥16 is unsatisfiable; regex range doesn't include §1.1.17. Must be rewritten.
- **P4 (high)** — Current SPEC §6.3 / §6.4 / §6.5 / §6.6 / §6.7 headings are missing the `§` sigil; A5/A7/A8/A9/A10/A11-A18/A29-§13.50 sentinels all match `### §6.X`. Without a heading-normalization acceptance bullet (proposed A30), the builder will hit a "sentinels all fail" surprise.

Plus medium / low findings P1, P5, P6, P7, P8 worth absorbing in plan-QA Round 2 if the planner-revise pass is happening anyway.

Three plan-QA Round 2 revisions recommended:

1. **P2 + dev call** — decide DGraph schema commitment (flatten / defer / build-time reverify) before SPEC is amended.
2. **P3 + P9** — rewrite A26 sentinel §13.36 to use either per-slot enumeration or pre-build / post-build snapshot comparison.
3. **P4 → A30** — add an A30 acceptance bullet requiring the builder to normalize `### 6.X` → `### §6.X` for §6.3-§6.7 in the same diff, with a sentinel `grep -cE '^### §6\.[3-7] ' SPEC.md` returns exactly 5.

Round 2 plan-QA proof can pass once these land.

---

## Hylla Feedback

- **Query:** `mcp__plugin_context7_context7__query-docs` on `/dgraph-io/dgraph` with `"v25 DQL schema @index on JSON sub-field or nested field boolean type indexing syntax"` and `"@facets on predicate query filter by facet value"`.
  - **Missed because:** Context7 returned generic DQL HTTP API examples and a single schema-alter example showing top-level predicate indexing — but no v25-specific snippets covering JSON-sub-field indexing or @facets traversal-filter syntax. The Dgraph repo's own MCP prompt has the type list embedded but not @facets examples. Plan-QA cannot rely on un-cited well-knowns per the spawn prompt's DQL mandate.
  - **Worked via:** Inferring from the documented type list (string/int/float/bool/datetime/geo/uid/float32vector — no JSON/object) that A4's claim is unverified. No fallback for @facets — recorded as M1 Missing Evidence requiring builder re-verification.
  - **Suggestion:** Context7 / Dgraph docs would benefit from a dedicated `@facets` traversal section with paired schema-define + query-filter examples. Currently the @facets surface is documented mostly via API reference, not query-pattern examples that are easy to retrieve via natural-language queries.
- **Ergonomic note:** Hylla MCP (this project's own evidence tool) was not used here — 5.3 is a markdown-only SPEC-amendment drop; no Go code touched; Hylla is Go-only today. N/A for this Round 1.
