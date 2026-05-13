# DROP_5.2 — Build-QA Falsification

Append a `## Droplet N.M — Round K` section per QA round. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build-QA" for what each section should contain.

## Droplet 5.2.1 — Round 1

- **Verdict:** `pass-with-substantive-findings`
- **Reviewer:** `go-qa-falsification-agent` (opus)
- **Started:** 2026-05-12
- **Scope:** falsification attack across 14 enumerated axes against builder's SPEC.md amendments at commit `bd155fa feat(spec): drop 5.2 n-axis tuple registry + consumer-gate invariant`.
- **Inputs read:** SPEC.md (committed), DROP_5.2 PLAN.md (r2-absorbed), DROP_5 container PLAN.md, OWNERSHIP_CONTRACT.md, SKETCH.md, SKETCH_QA_FALSIFICATION.md (r1), SKETCH_QA_PROOF.md (r1), BUILDER_WORKLOG.md, DROP_5.1 BUILDER_QA_FALSIFICATION.md (structural example), `.audit-allow.txt`, `git diff HEAD~2 HEAD~1 -- SPEC.md` (the 5.2 commit's diff).

### Counterexamples

#### C1 — [SUBSTANTIVE] CONFIRMED — A14 §13.21 sentinel FIRES on §-anchored cross-references inside §5.1 body that are NOT covered by any documented carve-out

**Severity:** medium-high — sentinel-vs-prose contradiction that the worklog acknowledges only partially.

**Attack** (vector 1 sentinel gaming + vector 2 A14 false-positive deep-dive).

**Evidence.** PLAN.md A14 / §13.21 sentinel is:

```
git diff HEAD SPEC.md | grep -E '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)' returns zero matches
```

Running the literal sentinel against 5.2's committed diff:

```
git diff HEAD~2 HEAD~1 -- SPEC.md | rg -E '^\s*\+' | rg -E 'DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/'
```

returns **THREE matches**:

1. `+### 5.1 Six orthogonal dynamic-config axes (per spawn)` — §5.1 heading change (worklog Deviation #4 acknowledges).
2. `+Each `hylla mcp` spawn receives one config tuple over CLI flags / env vars / TOML profile file (whichever the consumer prefers — see §5.6). The six independent axes are:` — §-anchored cross-reference to **§5.6** in §5.1 body.
3. `+**Note on naming**: these six dynamic-config axes are ... ORTHOGONAL TO the 5 capability classes named in §5.3 below ... Six axes (N-axis registry) vs 5 capability classes — different concepts; do not conflate. The dynamic-config axes parameterize the §5.3 capability classes...` — §-anchored cross-references to **§5.3** (twice) in §5.1 body.

The worklog Deviation #4 only acknowledges the §5.1 heading false-positive (match #1) as an "accepted exception." Matches #2 and #3 — `§5.6` and `§5.3` cross-references — are NOT acknowledged in any carve-out. The worklog A14 self-verification claims PASS (`zero matches`) but the literal sentinel has THREE matches.

The PLAN.md A15b carve-out language only exempts "§5 line 410's `absorbs DROP_1 §5 (5-axis dynamic-config tuple)`" — narrowly scoped to ONE specific historical-source-reference. The new §5.6 / §5.3 cross-refs inside §5.1 body are NOT covered by this carve-out.

**Repro:**

```bash
cd /Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation
git diff HEAD~2 HEAD~1 -- SPEC.md | grep -E '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)'
```

Returns 3 matches; sentinel intent (zero matches) violated.

**Root cause.** The §13.21 sentinel pattern `\b5\.[1-9]\b` is a Perl-style word-boundary regex. `\b` matches the boundary between `§` (non-word char) and `5` (word char). So `§5.3` is matched by `\b5\.[1-9]\b` even though `§5.3` is a SPEC §-anchor, not a drop-ID. The sentinel CONFLATES SPEC §-anchors with drop-IDs.

**This is the same class of issue DROP_5.1 BUILDER_QA_FALSIFICATION C1 surfaced** — sentinel narrow regex passes letter-test while broader prose-discipline is violated. 5.1's fix was a single-line surgical edit. 5.2's situation is harder because the §5.6 / §5.3 cross-references are LEGITIMATE SPEC §-anchors that the SPEC needs to retain — they cannot be deleted, only the sentinel can be tightened.

**Fix path:** none in 5.2 scope; this is a sentinel-design defect, not a SPEC-content defect. The CORRECT SPEC content survives. Three response options for the dev:

- **Option A — accept the false-positive precedent.** Extend the A15b carve-out language to cover ALL `§5.X` SPEC §-anchor cross-refs inside §5.1 body (not just §5 line 410). Acknowledge in BUILDER_QA notes that §13.21 has multiple known false-positives. RECOMMENDED — quickest path; SPEC content is correct.
- **Option B — add a `.audit-allow.txt` mechanism for §13.21.** Today `.audit-allow.txt` only filters v2-audit; extend it to filter `§5.\d+` lines from the §13.21 sentinel too. More work; benefits future drops.
- **Option C — tighten the sentinel regex** to distinguish §-anchors (`§5.3`) from bare drop-IDs (`5.3` without `§`). Pattern: `[^§]\b5\.[1-9]\b`. Requires re-running tests against historical diffs to ensure no regressions.

Recommend Option A for 5.2 (smallest change, no SPEC content edit needed). Recommend Option C separately for future drops — `.audit-allow.txt` extension OR sentinel tightening.

**Severity rationale:** SUBSTANTIVE because the worklog's A14 PASS claim is INCORRECT — the literal sentinel does NOT pass. The CORRECT SPEC content survives, but the discrepancy between "PASS" and "3 matches" must be acknowledged + carve-out extended OR sentinel tightened.

---

#### C2 — [SUBSTANTIVE] CONFIRMED — A14 §13.21 PROSE-LEVEL violation: 5.2 introduces NEW `DROP_1` references in §3.1.3 additions that exceed the A15b historical-source-reference carve-out

**Severity:** medium — same family as DROP_5.1 C1; tests the boundary between "carry-forward historical-source-reference" and "new drop-ID leak."

**Attack** (vector 6 drop-ID leaks).

**Evidence.** The PLAN.md A14 PROSE rule reads: *"no workflow drop-IDs in SPEC additions; §-anchors used throughout"*. The PLAN.md A15b carve-out specifically exempts ONE pre-existing reference: *"§5 line 410's `absorbs DROP_1 §5 (5-axis dynamic-config tuple)` is a historical-source-reference that correctly cites the DROP_1 locked decision and is EXEMPT from update."*

5.2's diff introduces TWO NEW `DROP_1` references in §3.1.3 additions:

1. SPEC.md:212 — `"...five carry-forward from DROP_1 §5 + §8 LOCKED), and `trust` (new sixth group)..."`
2. SPEC.md:231 — `"...| Carry-forward coarse tier gate per §5 + DROP_1 §8.2 LOCKED |"`

These are NEW historical-source-references — they did NOT exist before 5.2's diff. The A15b carve-out language ONLY covers `§5 line 410`, NOT new references that 5.2 introduces. The PROSE-level A14 discipline says "no workflow drop-IDs in SPEC additions"; the literal §13.21 sentinel pattern doesn't catch `DROP_1` (the pattern is scoped to `DROP_5` family only). This is the same gameable-sentinel issue as DROP_5.1's C1 (`DROP_13` leaked there).

**Authority chain:** PLAN.md A14 prose discipline > §13.21 narrow sentinel (which is an implementation detail). The §13.21 pattern is too narrow to catch the prose-level rule.

**Fix path options (dev call):**

- **Option A — extend carve-out.** Update A14 carve-out language to allow ALL `DROP_1` historical-source-references (the rebuild's contract foundation), not just §5 line 410. Codify the pattern: `DROP_1 §X.Y LOCKED` is a sanctioned cross-reference shape; any other drop-ID is still forbidden. Cleanest precedent-setting.
- **Option B — surgical edit** SPEC.md:212 and :231 to drop `DROP_1` references. Replacement at :212: `(five carry-forward from §5 + §8 LOCKED)`. Replacement at :231: `Carry-forward coarse tier gate per §5 + §8.2 LOCKED` (or simply `per §5`). Single-line edits, no semantic loss.

**Severity rationale:** SUBSTANTIVE because this is the load-bearing test of A14's carve-out boundary, and DROP_5.1 already set the precedent that this class of issue lands as a SUBSTANTIVE counterexample. Dev needs to decide whether the A15b exemption extends to new `DROP_1` historical-source-references in §3.1.3 (and elsewhere), OR whether 5.2 must surgically remove them.

---

#### C3 — [SUBSTANTIVE] CONFIRMED — Fail-loud coverage gap: A10 covers `kinds_allow ∩ kinds_deny` but the SPEC does NOT extend the same fail-loud rule to symmetric pairs `language_allow ∩ language_deny`, `algo_provenance_allowlist ∩ algo_provenance_denylist`

**Severity:** medium-high — violates the standing fail-loud principle declared as cross-cutting in OWNERSHIP_CONTRACT.md §1 row 11 ("All (standing principle per memory `feedback_fail_loud_always`)").

**Attack** (vector 7 fail-loud config-error coverage gaps).

**Evidence.** SPEC.md §3.1.3 Rule 2 (lines 250) explicitly covers kind overlap:

> A literal-name overlap — the same kind string appearing in BOTH `kinds_allow` AND `kinds_deny` — raises a structured config-error at tuple-validate time: `config-error: overlapping kind in kinds_allow + kinds_deny: <kind>`. No silent precedence.

But Rule 2 is **explicitly KIND-scoped**. The §3.1.3 prose has TWO other symmetric allow/deny pairs that should follow the same fail-loud rule:

1. **`language_allow ∩ language_deny` literal overlap.** Same shape as kinds_allow/kinds_deny (same kind of axis: list-of-string allow + list-of-string deny). Rule 1 covers the empty-pair case for language, but neither Rule 1 nor Rule 2 covers the literal-name overlap case for language. A consumer setting `language_allow=[go, python], language_deny=[python]` silently has `python` excluded — same silent-shadow-bug C2 in SKETCH_QA_FALSIFICATION attacked for kinds. The SKETCH C2 absorption fixed kinds only, not language.
2. **`trust.algo_provenance_allowlist ∩ trust.algo_provenance_denylist` literal overlap.** Same shape — list-of-string allow + list-of-string deny. §3.1.3 trust-sub-axis behavioral rules (lines 258-262) describe composition as "allowlist AND NOT denylist AND confidence ≥ threshold" but DO NOT include a fail-loud rule for literal overlap. A consumer setting `algo_provenance_allowlist=[hand-curated, llm-extractor], algo_provenance_denylist=[llm-extractor]` silently has `llm-extractor` excluded.

**Repro / construction:** trivial — any TOML config with overlapping language or algo_provenance lists exhibits the bug; SPEC doesn't enforce fail-loud.

**Fix path:** add fail-loud sub-clauses to Rules section + trust-sub-axis rules section:

```
- **Rule 2b — Same fail-loud rule applies to `language_allow ∩ language_deny`.** A literal-name overlap raises `config-error: overlapping language in language_allow + language_deny: <language>`.

[in trust sub-axis behavioral rules:]
- **Fail-loud overlap rule.** A literal-entry overlap between `algo_provenance_allowlist` and `algo_provenance_denylist` raises `config-error: overlapping algo in algo_provenance_allowlist + algo_provenance_denylist: <algo>`.
```

Add corresponding sentinels.

**Severity rationale:** SUBSTANTIVE because OWNERSHIP_CONTRACT.md §1 row 11 declares "All (standing principle per memory `feedback_fail_loud_always`)" as the cross-cutting cross-ref scope. The PLAN already absorbed this for kinds (A10); failing to extend symmetrically to language and algo_provenance breaks the symmetry the planner explicitly committed to.

---

#### C4 — [SUBSTANTIVE] CONFIRMED — Under-specification: §1.1.16 names READ-OP tools as `hylla.search, hylla.node, hylla.refs` (shorthand) but actual MCP tool surface uses three-part names like `hylla.search.keyword`, `hylla.node.full`, `hylla.refs.find`

**Severity:** medium — falsification clause precision; the invariant is FALSIFIABLE only if the tool-name enumeration is precise.

**Attack** (vector 10 §1.1.16 vs §1.1.7 split tightness).

**Evidence.** §1.1.16 (SPEC.md:30) enumerates: *"(1) **Search-result contract** — every `hylla.search`, `hylla.node`, `hylla.refs` response filters results server-side..."*

But the existing SPEC tool surface (§2.2, §5.1, etc.) uses three-part names:

- `hylla.search` (hybrid)
- `hylla.search.keyword`
- `hylla.search.vector`
- `hylla.refs.find`
- `hylla.node.full`
- `hylla.graph.nav` (SPEC §10.4 also uses `hylla.graph_nav` — schema inconsistency exists elsewhere)

§1.1.16's enumeration is shorthand. Three precision problems:

1. **Does `hylla.search` (shorthand) cover `hylla.search.keyword` + `hylla.search.vector`?** A SPEC reader / future rebuild implementer must guess.
2. **Does `hylla.node` (shorthand) cover `hylla.node.full`?** Same ambiguity.
3. **`hylla.graph_nav` vs `hylla.graph.nav`.** §1.1.16 uses `hylla.graph_nav` (underscore). SPEC §10.4 uses `hylla.graph_nav`. Other parts of SPEC use `hylla.graph.nav` (dotted). Two different naming schemes in flight — see §3.2.7 schema-asymmetry rebuild-fix issue. §1.1.16 should pick one and stay consistent.

The §1.1.16 invariant is FALSIFIABLE — the falsification clause reads *"a rebuild MCP read response that returns nodes of a kind outside the spawn's `scope_binding.kinds_allow` filter..."* — but a future test author needs to know WHICH tools to test against. The shorthand enumeration leaves this open.

**Fix path:** either (a) expand the enumeration to enumerate ALL read-tool variants OR (b) add a glossary clause like *"`hylla.search` covers all `hylla.search.*` variants (hybrid, keyword, vector); `hylla.node` covers `hylla.node.full`; `hylla.refs` covers `hylla.refs.find`; `hylla.graph_nav` and `hylla.graph.nav` refer to the same tool (alias to be unified per §3.2.7 schema-asymmetry rebuild-fix)."*

**Severity rationale:** SUBSTANTIVE because the invariant's falsifiability depends on precise tool-name enumeration. Today's text passes the §13.20 "tunneling contract" sentinel but leaves the consumer-gate contract under-specified for future implementers.

---

#### C5 — [SUBSTANTIVE] CONFIRMED — §1.1.16 covers `kinds_allow / language_allow` for READ ops but does NOT cover WRITE ops (`hylla.graph_edit.*`); coverage gap

**Severity:** medium — the consumer-gate doctrine should be symmetric for read AND write, but §1.1.16 explicitly says "Every MCP read operation."

**Attack** (vector 10 §1.1.16 boundary attack).

**Evidence.** §1.1.16 first sentence: *"Every MCP read operation applies the spawn's `scope_binding.kinds_allow / kinds_deny` and `scope_binding.language_allow / language_deny` (§3.1.3) server-side before returning results."*

Scoped to READ operations. What about WRITES?

The §1.1.3 GDD-primitives surface (`hylla.graph_edit.{add_node, add_edge, update_metadata, remove_edge}`) is a WRITE family. Can a spawn with `kinds_allow=[Function]` call `hylla.graph_edit.add_node(kind=Class, ...)`? The SPEC doesn't say.

Two reasonable interpretations:

- **Read-only filter.** kinds_allow only filters what READS return; writes are unrestricted (governed by capability_tier instead). Consumer can add a Class node even if they cannot read Class nodes.
- **Symmetric filter.** kinds_allow filters both reads AND writes. A consumer with `kinds_allow=[Function]` cannot create a Class node.

The "consumer-defined gating" §1.1.6 doctrine and the "agents are gate-kept by construction" §1.1.7 framing suggest the symmetric reading. But §1.1.16 explicitly scopes to "read operation."

This gap will land in a future builder's lap. SPEC should pre-empt it.

**Fix path:** add a one-liner to §1.1.16 OR to §1.1.3:

> Write-operation filtering: `hylla.graph_edit.*` write operations also respect `scope_binding.kinds_allow / kinds_deny` and `scope_binding.language_allow / language_deny`. A spawn attempting to write a node of a disallowed kind raises a structured error. (OR: write filtering is governed by `capability_tier` only; kind/language filters apply to reads only — pick one.)

**Severity rationale:** SUBSTANTIVE because §1.1.16's "every MCP read operation" framing creates a coverage gap that the rebuild implementer will need to resolve. SPEC should resolve it here.

---

#### C6 — [SUBSTANTIVE] CONFIRMED — Under-specification: §1.1.7 amendment and §3.1.3 Rule 6 ONLY mention `kinds_allow / kinds_deny` for tools/list filtering — `language_allow / language_deny` are silent on tools/list

**Severity:** medium — asymmetric handling of two structurally identical filters in the dynamic-schema layer.

**Attack** (vector 10 §1.1.16 vs §1.1.7 split tightness — language angle).

**Evidence.** §1.1.7 amendment body says:

> The dynamic-schema machinery applies `scope_binding.kinds_allow / kinds_deny` (§3.1.3) when generating the advertised tool schemas; an agent with `kinds_allow=[Function]` never sees `kind=Class` as an advertised parameter option in `hylla.search`.

§3.1.3 Rule 6 echoes: *"The dynamic-schema machinery applies `kinds_allow / kinds_deny` when generating the advertised tool schemas (per §1.1.7)."*

Neither §1.1.7 nor Rule 6 mentions `language_allow / language_deny`. §1.1.16 mentions both (kinds and language) for read-result + graph-nav filtering. The asymmetry between §1.1.7 (kinds only) and §1.1.16 (kinds + language) is unexplained.

Two reasonable interpretations:

- **Intentional.** `language` is a result-level field, not a parameter on advertised tools. There's no `--language=go` parameter on `hylla.search` (per current SPEC §2.2). So there's nothing in the schema to strip. The asymmetry is by design.
- **Oversight.** Language filtering belongs in the dynamic-schema layer too — `--language=go` could be added as a schema parameter and stripped per spawn.

The §3.1.7 schema-rewriting rule (DROP_1 §8.5 LOCKED — bound params strip from advertised schemas) does NOT make this clear. If `--language` is a future parameter, the asymmetry between §1.1.7's kinds-only mention and §1.1.16's kinds+language coverage creates a coverage gap.

**Fix path:** explicit acknowledgment in §1.1.7 or §3.1.3 Rule 6:

> Tools/list filtering applies to `kinds_allow / kinds_deny` only (the kind parameter is the advertised schema axis to strip). `language_allow / language_deny` apply at result-filter time only (§1.1.16) since language is not currently an advertised parameter; future addition of `--language` parameter would extend this rule to language.

**Severity rationale:** SUBSTANTIVE because future SPEC readers / implementers will ask "why does §1.1.7 mention kinds but §1.1.16 mention both?" and the SPEC doesn't answer.

---

#### C7 — [SUBSTANTIVE] CONFIRMED — `artifact_allow` empty-list-vs-unset ambiguity is NOT explicitly resolved (Rule 1 handles kind+language but not artifact_allow)

**Severity:** medium — Rule 1's open-world default doctrine should extend to `artifact_allow` symmetrically.

**Attack** (vector 9 artifact_allow empty-list ambiguity).

**Evidence.** §3.1.3 table row (line 220):

> `scope_binding.artifact_allow` | list of artifact_refs | `(empty = all-allowed; open-world default)` | Replaces singular `artifact_ref` convenience form...

§3.1.3 Rule 1 (line 249) covers the empty/unset distinction for kinds and languages:

> When both `kinds_allow` and `kinds_deny` are empty, no kind filter applies; results are unrestricted by kind. When both `language_allow` and `language_deny` are empty, no language filter applies. An unset allow-list does not restrict; absence of an explicit constraint means the constraint does not apply (open-world default).

Rule 1 explicitly handles `kinds_allow` and `language_allow`. It does NOT explicitly mention `artifact_allow`. The table row note says `(empty = all-allowed; open-world default)` — but doesn't address the unset case explicitly.

A consumer authoring TOML can do:

```toml
[agents.research]
scope_binding.artifact_allow = []
```

vs not setting the field at all (`scope_binding.artifact_allow` absent). Per Rule 1 doctrine these should be equivalent — both mean "all-allowed" — but Rule 1 doesn't explicitly cover artifact_allow. A future implementer might treat them differently (e.g. unset = require artifact_ref binding; empty = all-allowed open-world).

**Fix path:** extend Rule 1 to cover `artifact_allow` explicitly:

> Same open-world default applies to `scope_binding.artifact_allow`: empty list AND unset both mean "all-allowed."

**Severity rationale:** SUBSTANTIVE because A7 explicitly replaces the singular `artifact_ref` (required) with the multi-artifact `artifact_allow` (list with open-world default). The transition from "required" to "open-world" is the central scope-binding axis change in 5.2; the empty/unset distinction is the user-facing point of confusion that the SPEC should resolve.

---

#### C8 — [SUBSTANTIVE] CONFIRMED — `kinds_allow=[Method], kinds_deny=[Function]` corner case: Method is-a Function, so deny excludes Method via hierarchical resolution, silently negating the allow declaration with no fail-loud

**Severity:** medium — Rule 2's fail-loud rule is scoped to LITERAL-NAME overlap; hierarchically-resolved overlap that empties the allow set is silent.

**Attack** (vector 8 hierarchical resolution edge cases).

**Evidence.** §3.1.3 Rule 2 covers fail-loud on LITERAL overlap:

> A literal-name overlap — the same kind string appearing in BOTH `kinds_allow` AND `kinds_deny` — raises a structured config-error...

§3.1.3 Rule 3 covers hierarchical resolution symmetrically:

> `kinds_allow=[Function]` includes all is-a-Function sub-kinds. `kinds_deny=[Abstraction]` excludes all is-a-Abstraction sub-kinds.

**Construction:** Consumer authors `kinds_allow=[Method], kinds_deny=[Function]`:

- LITERAL overlap: `Method` is in allow, `Function` is in deny. Different kind strings. No literal overlap → no fail-loud per Rule 2.
- HIERARCHICAL expansion: `kinds_deny=[Function]` excludes ALL is-a-Function (including `Method`). Method is now in the deny set via hierarchy.
- Result: allow-set `{Method}`, deny-set `{Function, Method, ...}`, intersection: Method is in allow AND deny. Method is silently excluded.

The consumer's operative intent (`kinds_allow=[Method]`) is COMPLETELY negated by the deny declaration, with no diagnostic. This is the same silent-shadow-bug class as the literal-overlap case that Rule 2 fixes — just one hierarchical step away.

The Rule 2 fail-loud rule is too narrow to catch this.

**Fix path:** extend Rule 2 to cover hierarchically-resolved overlap that empties the consumer's stated allow-set:

> Fail-loud also applies to hierarchically-resolved overlap that wholly empties the intersection: if `kinds_deny`'s hierarchical expansion includes all of `kinds_allow`, raise `config-error: kinds_deny fully shadows kinds_allow: <denied-ancestor-kind> excludes <stated-allow-kind>`.

Alternative: weaker rule — `config-error` when ANY hierarchically-allowed kind is hierarchically-denied. But that might be too eager (the SKETCH §16.2 friction argument).

**Severity rationale:** SUBSTANTIVE because this is the same class of silent-config-bug C2 in SKETCH_QA_FALSIFICATION attacked, just one step removed. The SKETCH C2 absorption fixed literal-overlap; the hierarchical-overlap case escapes the same fix. Worth dev call on whether to extend Rule 2 or leave hierarchical-overlap silent.

---

#### C9 — [SUBSTANTIVE] CONFIRMED — Multi-hop tunneling specificity: SPEC commits to "tunneling continues through the entire filtered chain until an eligible neighbor is reached" but doesn't cover edge cases (no eligible neighbor, cycle of filtered nodes)

**Severity:** medium — multi-hop semantic is concrete for the happy path but silent on edge cases.

**Attack** (vector 12 multi-hop tunneling specificity).

**Evidence.** §1.1.16 + §3.1.3 Rule 5 commit to:

> for multi-hop chains (A → B_filtered → C_filtered → D_eligible), tunneling continues through the ENTIRE filtered chain until an eligible neighbor is reached;

Two edge cases the SPEC doesn't answer:

1. **No eligible neighbor at chain end** (A → B_filtered → C_filtered → END). Traversal "continues until an eligible neighbor is reached." If no eligible neighbor exists, does traversal stop silently? Return empty? Return the unfiltered terminal node?
2. **Cycle of filtered nodes** (A → B_filtered → C_filtered → B_filtered). Tunneling continues "until an eligible neighbor is reached." Without a cycle-detection clause, traversal could loop infinitely.

The §1.1.16 falsification clause reads *"includes intermediate nodes of a filtered kind in a graph_nav traversal result (tunneling contract)"*. This is testable for the happy path. The edge cases are not in the falsification surface.

**Fix path:** add SPEC clauses to §1.1.16 OR §3.1.3 Rule 5:

> When tunneling reaches a chain end with no eligible neighbor, traversal terminates and the chain contributes zero results. Cycle detection is implementation-required: a cycle of filtered nodes terminates traversal at the second visit to any node.

**Severity rationale:** SUBSTANTIVE because the rebuild implementer will need to make these decisions; SPEC should resolve them or explicitly DEFER them with a future-anchor.

---

#### C10 — [NIT] CONFIRMED — §3.1.3 promoted to `### §3.1.3` H3 heading while §3.1.4–§3.1.14 remain bullets — section-shape inconsistency (worklog Deviation #1 acknowledges)

**Severity:** low — cosmetic stylistic inconsistency, no semantic impact.

**Evidence.** SPEC.md line 210: `### §3.1.3 The N-axis per-spawn config tuple (open sub-axis registry)` (H3 heading).
SPEC.md line 264 onward: `- **§3.1.4 ...**` through `- **§3.1.14 ...**` (bullets).

Worklog Deviation #1 acknowledges this is a sentinel-driven choice (§13.1 sentinel requires `^### §3\.1\.3`). The sentinel requires H3 form for §3.1.3 only.

Worklog notes: *"§3.1.4-§3.1.14 remain bullets (they were not touched)."*

**Impact:** zero functional impact on sentinels or cross-references. Cosmetic only.

**Recommendation:** punt to a future "SPEC style sweep" drop OR fix opportunistically when more §3.1.X sub-clauses get promoted. Same NIT pattern as DROP_5.1 BUILDER_QA_FALSIFICATION F1 (`§` prefix inconsistency on §6.X H3 headings).

---

#### C11 — [NIT] CONFIRMED — §1.1 numbering visible gap (§1.1.13 → §1.1.16; §1.1.14 + §1.1.15 reserved per OWNERSHIP_CONTRACT but not visibly stubbed)

**Severity:** low — readability NIT; OWNERSHIP_CONTRACT §2 documents the reservation but a SPEC reader without contract context sees a numbering gap.

**Evidence.** SPEC.md lines 29-30:

- Line 29: `- **§1.1.13 Hylla does NOT use SQLite under any condition...`
- Line 30: `- **§1.1.16 Search-result + graph-nav consumer-gate invariant...`

§1.1.14 and §1.1.15 are SKIPPED. OWNERSHIP_CONTRACT.md §2 documents these as reserved for 5.4 / 5.5 respectively. A reader without contract context sees `...13, 16` and wonders what happened.

**Impact:** confused first-read; future drops 5.4 and 5.5 will fill in. Cosmetic; the OWNERSHIP_CONTRACT carries the auth-trail.

**Recommendation:** none for 5.2 (would require pre-stubbing future drops' invariants, which expands 5.2 scope). The OWNERSHIP_CONTRACT §2 + §-anchor cross-refs in DROP_5b's retroactive closeout will adequately document.

---

### Sentinel-gaming analysis (per attack vector 1)

For each PLAN.md acceptance bullet, attempted to construct a SPEC change that PASSES the sentinel but VIOLATES the bullet's intent:

#### A1 §13.1 — `^### §3\.1\.3 SPEC.md`

Bullet intent: heading preserved; 6 logical groups declared. Sentinel: heading-form check only.

**Gameable.** A builder could land `### §3.1.3 The 5-axis dynamic-config tuple per spawn` (preserving the old framing) and still pass §13.1. The "N-axis" requirement is enforced only by the bullet prose. Current builder did NOT exploit; PASS in fact.

#### A2 §13.2, §13.3, §13.4, §13.5 — `scope_binding.kinds_allow/deny/language_allow/deny ≥1 match`

**Gameable.** A builder could land the literal strings inside a comment or table-row-with-stub. Mitigated by the surrounding body of §3.1.3 + behavioral rules. Current builder did NOT exploit.

#### A8 §13.18, §13.19, §13.27 — §1.1.7 amendment

**§13.27 sentinel** (`tools/list.*advertises.*kind values`) is GAMEABLE: it just requires the literal substring "tools/list" within some distance of "advertises kind values" anywhere in SPEC.md, not specifically inside §1.1.7 body. A builder could put the phrase in a comment or elsewhere. Current builder lands it correctly inside §1.1.7.

#### A9 §13.20 — `tunneling contract`

**Sentinel-vs-semantic** — passes the literal phrase, doesn't validate multi-hop semantics. SKETCH C5 absorption tightened this via §13.16 (multi-hop pattern). Current builder lands BOTH "tunneling contract" AND "multi-hop chains" in §1.1.16. PASS.

#### A12 §13.16 — Multi-hop tunneling

**Tightened per C5 absorption.** Pattern `multi.{0,3}hop.{0,80}tunnel|tunnel.{0,80}chain|sequence of filtered|continues past.{0,50}filtered` — current builder commits *"for multi-hop chains (A → B_filtered → C_filtered → D_eligible), tunneling continues through the entire filtered chain..."*. Matches `multi.{0,3}hop.{0,80}tunnel` pattern. PASS, but see C9 for edge-case under-specification.

#### A14 §13.21 — drop-ID leak sentinel

**FAILS** literal sentinel run — see C1 + C2 above. The sentinel's pattern `\b5\.[1-9]\b` matches §-anchored cross-refs `§5.3`, `§5.6`. The sentinel is gameable in the OPPOSITE direction (false-positives) and CANNOT distinguish a SPEC §-anchor from a drop-ID. CONFIRMED counterexample.

#### A15a §14.17 LOCK — `5-axis` sweep

**Strict sentinel** (`^\+.*5-axis` returns zero). PASS. Current builder removed all new "5-axis" phrasing.

#### A15b — §5.1 heading + §5.3 disambiguation

**Two sub-sentinels.** Both pass (heading updated to "Six orthogonal"; §5.3 note updated to "Six axes (N-axis registry) vs 5 capability classes"). PASS.

#### A17 §13.24 — no-v2 audit

`git diff HEAD SPEC.md | grep -E '^\+.*\bv2\b'` returns zero matches. PASS. Verified directly.

#### A18 §13.22 — §1.1.1-§1.1.13 preserved

`grep -E '^- \*\*§1\.1\.(1[0-3]|[1-9])\b' SPEC.md` returns ≥13 matches. PASS. Sentinel doesn't verify §1.1.14 / §1.1.15 reservation status (worklog claim is OWNERSHIP_CONTRACT §2-backed). NIT C11.

**Sentinel hardening recommendations:**

1. **§13.21 — A14 drop-ID sentinel.** Pattern needs to distinguish §-anchors from drop-IDs. Suggested replacement: `[^§]\b(DROP[_-]?[0-9]+|[0-9]\.[1-9])\b|^\b(DROP[_-]?[0-9]+|[0-9]\.[1-9])\b|sub-drop|workflow/drops/`. Skipping `§5.3` but catching bare `5.3`.
2. **§13.27 — A8 tools/list sentinel.** Add structural-context check: require the match to fall inside the §1.1.7 paragraph (line-range bounded by `^- \*\*§1\.1\.7` ... next `^- \*\*§1\.1\.`).

---

### Acceptance bullets A1-A19 self-verification cross-check (against worklog claims)

Walked each acceptance bullet against the SPEC text:

- **A1** — §3.1.3 H3 heading + 6 groups in table. PASS. (Cosmetic C10 only.)
- **A2** — kinds_allow/deny present + Rule 1-6. PASS.
- **A3** — language_allow/deny present + open-world. PASS, but Rule 1 doesn't extend explicitly to artifact_allow (C7).
- **A4** — capability_tier sub-axes + cross-refs. PASS (file_write_mode fence respected).
- **A5** — trust sub-axes + provenance-format deferred. PASS, but fail-loud overlap rule missing (C3).
- **A6** — shadow sub-axes carry-forward. PASS.
- **A7** — artifact_allow + version_pin + version_range. PASS (covers F1/F2 absorption).
- **A8** — §1.1.7 amendment with tools/list filter. PASS (literal "tools/list response that advertises kind values" present), but coverage gap for language filter (C6).
- **A9** — §1.1.16 new invariant with tunneling contract literal. PASS (literal in §1.1.16 body), but tool-name shorthand under-specified (C4) and write-op gap (C5).
- **A10** — Rule 2 CONFIG-ERROR on overlap. PASS for kinds, GAP for language + algo_provenance (C3).
- **A11** — Rule 3 hierarchical with §6.2-declared kinds. PASS (Trait is-a Abstraction example used).
- **A12** — Multi-hop tunneling explicit. PASS for happy path; gap for edge cases (C9).
- **A13** — Default-value semantics two-grep. PASS.
- **A14** — No drop-IDs in SPEC additions. **FAIL literal sentinel** (C1) AND **NEW DROP_1 references introduced** (C2).
- **A15a** — Dash-form 5-axis sweep. PASS.
- **A15b** — Prose-form §5.1 + §5.3 sweep. PASS.
- **A16** — `mage check` trivially green. PASS (markdown-only).
- **A17** — No v2 in diff additions. PASS.
- **A18** — §1.1.X non-collision. PASS (with NIT C11 on numbering gap).
- **A19** — summary_policy.doc_files registered with §1.2.4.5 pending. PASS.

### Findings

#### F1 — [NIT] §1.1.7 body now significantly longer; falsification clauses bundled

**Severity:** low — readability, not correctness.

**Evidence.** §1.1.7 grew from one paragraph + one falsifiable clause to: paragraph + new sub-clause (tools/list kind-filter machinery) + new closing falsifiable clause. Both falsifiable clauses are bundled with `Additionally falsifiable:` join.

**Impact:** §1.1.7 is now a multi-concept invariant (token efficiency by construction + tools/list dynamic-schema kind-filter). The SKETCH C1 attack debated whether the kind-filter belongs in §1.1.7 or a new slot; the dev-confirmed option-c split put tools/list in §1.1.7 and search/graph-nav in §1.1.16. The §1.1.7 amendment is now a hybrid invariant — fine, but future readers will need the OWNERSHIP_CONTRACT context.

**Recommendation:** none for 5.2. Document the §1.1.7 hybrid nature in any future SPEC re-organization (Drop_5b's mechanical sweep is the natural place).

#### F2 — [NIT] §3.1.3 sub-axis registry table is wide (5 columns × 26 rows)

**Severity:** low — markdown rendering quality, no semantic impact.

**Evidence.** The table is 5 columns × 26 rows; wide tables render poorly in some markdown viewers. Notes column is the widest (sometimes 200+ chars).

**Impact:** zero on parsers / grep / sentinels. Cosmetic only.

**Recommendation:** none. Punt to future SPEC-style sweep.

#### F3 — [NIT] `(N-axis).{0,80}(capability class)` A15b sentinel requires literal "N-axis" prose in §5.3 disambiguation; current text uses "Six axes (N-axis registry) vs 5 capability classes"

**Severity:** low — sentinel does pass; but text drift potential.

**Evidence.** §5.1 line 480: *"Six axes (N-axis registry) vs 5 capability classes — different concepts; do not conflate."*

The phrase "N-axis registry" inside parens lands within 80 chars of "capability class" — sentinel PASSES.

**Impact:** none currently; future edit to §5.1 prose could break the sentinel if the parenthetical is dropped.

**Recommendation:** none for 5.2.

---

### DROP_5b absorption candidates (forthcoming §1.1.17 / §7 cross-ref anchors)

Per OWNERSHIP_CONTRACT.md §6 cross-ref discipline: "Sub-drops 5.1 / 5.2 / 5.3 are exempt at their own SKETCH/build time (5.7 hasn't landed yet) — DROP_5b absorbs their cross-refs retroactively." This is NOT a 5.2 failure; these are candidate anchor points the orch should track for DROP_5b's mechanical cross-ref sweep.

Operation paths in 5.2's SPEC additions that need §1.1.17 / §7 anchors per the §6 mandatory-cross-ref list:

1. **§1.1.7 amendment body** — *"The dynamic-schema machinery applies `scope_binding.kinds_allow / kinds_deny` ... when generating the advertised tool schemas..."* — this is a **READ FROM STORAGE** / **structural pipeline** operation path. Anchor candidate.
2. **§1.1.16 body — search-result contract** — *"every `hylla.search`, `hylla.node`, `hylla.refs` response filters results server-side"* — **READ FROM STORAGE BACKEND**. Anchor candidate.
3. **§1.1.16 body — graph-nav tunneling contract** — *"`hylla.graph_nav` traversal applies the same scope filters"* — **READ FROM STORAGE BACKEND** + **cascade walking** (graph traversal). Anchor candidate.
4. **§3.1.3 Rule 4 — server-side filtering** — *"Disallowed kinds and disallowed languages never appear in MCP read results. Filtering is server-side by construction..."* — **READ FROM STORAGE**. Anchor candidate.
5. **§3.1.3 Rule 5 — graph-nav tunneling** — *"When `graph_nav` traversal encounters a node..."* — **CASCADE WALKING** + **READ FROM STORAGE**. Anchor candidate.
6. **§3.1.3 Rule 6 — tools/list forward-contract** — *"The dynamic-schema machinery applies `kinds_allow / kinds_deny`..."* — **structural pipeline** (schema generation). Anchor candidate.
7. **§3.1.3 trust sub-axis behavioral rules** — *"edges with `confidence < trust.confidence_threshold` are excluded"* — **READ filter at storage backend**. Anchor candidate.

Total: **7 DROP_5b absorption candidates** from 5.2's SPEC additions.

These all describe operations on the storage backend (read/filter/traversal); DROP_5b's mechanical sweep adds the §1.1.17 / §7 cross-ref anchors to each per the §6 discipline.

---

### Hylla Feedback

N/A — droplet 5.2.1 touched only `SPEC.md` (worktree-root markdown). Hylla is Go-only today; no Hylla MCP queries were relevant for falsification. All evidence-gathering used `rg` / `git diff` / `Read` over markdown + the existing falsification artifact for DROP_5.1 as structural example. No Hylla-tool fallback misses to record.

---

### Summary

- **14 attack vectors walked.** 11 CONFIRMED counterexamples (9 SUBSTANTIVE, 2 NIT) + 3 minor findings. Disjoint from proof twin's evidence-completeness pass.
- **Sentinel-gaming analysis** — 9 sentinels reviewed; A14 §13.21 has CONFIRMED false-positives (C1) and the prose-level rule is violated by NEW DROP_1 references (C2); A8 §13.27 + A9 §13.20 are gameable by structural context but current builder lands them correctly.
- **Substantive findings (dev discussion):** C1 (A14 sentinel false-positives), C2 (new DROP_1 references), C3 (fail-loud symmetry gap for language + algo_provenance), C4 (§1.1.16 tool-name shorthand), C5 (§1.1.16 write-op gap), C6 (§1.1.7 language asymmetry), C7 (artifact_allow empty-vs-unset), C8 (hierarchical overlap silent-shadow), C9 (multi-hop edge cases). All are CONCRETE — each has a repro path + a fix path.
- **NITs (fix-in-drop default):** C10 (§3.1.3 H3 vs §3.1.4-14 bullet), C11 (§1.1 numbering gap §1.1.13 → §1.1.16). F1, F2, F3 are minor stylistic observations.
- **DROP_5b absorption candidates:** 7 operation paths in 5.2's SPEC additions that should get §1.1.17 / §7 cross-ref anchors in DROP_5b's mechanical sweep. These are NOT 5.2 failures (5.2 is exempt per OWNERSHIP_CONTRACT.md §6); they are flags for orch's DROP_5b plan.
- **Sketch-QA r1 absorption verified:** C1-C9 (substantive) and C7/C10 (NITs) all absorbed into A1-A19 acceptance criteria; F1/F2 absorbed via A7 (artifact_allow + version_pin + version_range); F3 partially absorbed via A11 (deny-side example uses §6.2 declared `Trait is-a Abstraction`). F6 (Part I.5 vs Part I.2 citation NIT) — does not affect SPEC text; SKETCH-internal only.

### Verdict

- **Status:** pass-with-substantive-findings
- **Rationale:** the SPEC.md amendments are substantively correct — all 19 acceptance bullets land in spirit + intent; the kind-filter / language-filter / trust-axis / artifact_allow design ships cleanly. The 9 SUBSTANTIVE findings cluster around (a) sentinel-vs-prose gaps the planner's sentinels couldn't fully constrain (C1, C2), (b) coverage gaps where the standing fail-loud + open-world doctrine should extend to language / algo_provenance / artifact_allow symmetrically (C3, C7), and (c) under-specification of edge cases the rebuild implementer will need resolved (C4, C5, C6, C8, C9). None of these block 5.2 — they require dev decisions before DROP_5b's mechanical sweep or before 5.3+ build.
- **NITs (fix-in-drop default):** 2 (C10, C11) plus 3 minor F1/F2/F3.
- **Substantive findings (dev discussion):** 9 (C1, C2, C3, C4, C5, C6, C7, C8, C9).
- **DROP_5b absorption candidates (cross-refs to forthcoming §1.1.17 / §7):** 7 operation paths.

### TL;DR

- T1: A14 §13.21 sentinel FIRES on 3 matches in 5.2's diff — §5.1 heading (worklog-acknowledged) + §5.6 and §5.3 SPEC §-anchor cross-refs in §5.1 body (NOT acknowledged); sentinel pattern `\b5\.[1-9]\b` conflates §-anchors with drop-IDs (C1).
- T2: 5.2 introduces NEW `DROP_1` historical-source-references in §3.1.3 (lines 212, 231) beyond the A15b §5-line-410 carve-out — same family as DROP_5.1's C1 finding (C2); dev call needed on whether to extend the carve-out or surgically remove.
- T3: Fail-loud rule for `kinds_allow ∩ kinds_deny` literal overlap is asymmetric — `language_allow ∩ language_deny` and `algo_provenance_allowlist ∩ algo_provenance_denylist` have the same shape but no fail-loud rule (C3); violates OWNERSHIP_CONTRACT §1 row 11 standing-principle scope.
- T4: §1.1.16 enumerates read tools as `hylla.search`, `hylla.node`, `hylla.refs` (shorthand) but actual MCP surface uses `hylla.search.keyword`, `hylla.node.full`, `hylla.refs.find` — under-specified (C4); also §1.1.16 explicitly scoped to "read operations" leaving write-op filtering (`hylla.graph_edit.*` + kinds_allow) silent (C5).
- T5: Multi-hop tunneling edge cases — no eligible neighbor at chain end, cycle of filtered nodes — not in SPEC falsification surface (C9); SPEC commits to happy path only.
- T6: All 11 SUBSTANTIVE findings have CONCRETE repros + fix paths; 7 of them have simple SPEC-edit fixes (single sentence each); the other 4 require dev call on the carve-out boundary or the doctrine extension.
- T7: 7 DROP_5b absorption candidates identified — operation paths in 5.2's SPEC additions describing storage reads / graph traversals / structural pipeline that should get §1.1.17 / §7 cross-ref anchors in DROP_5b's mechanical sweep per OWNERSHIP_CONTRACT §6.
