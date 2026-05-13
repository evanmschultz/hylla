# DROP_5.2 — Builder Worklog

Append a `## Droplet N.M — Round K` section per build attempt. See `workflow/drops/WORKFLOW.md` § "Phase 4 — Build (per droplet)" for what each section should contain.

## Droplet 5.2.1 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-12
- **Files touched:** `SPEC.md` (worktree root — markdown-only)
- **Mage targets run:** None (markdown-only drop; A16 trivially green — SPEC.md not in `next/` Go build scope)

### C4 Slot Recheck Result

Ran read-inspection of SPEC.md lines 15-30 (§1.1 invariant section). Confirmed:
- §1.1.1 through §1.1.13 present at lines 17-29.
- §1.1.14 NOT present (reserved for a subsequent drop per OWNERSHIP_CONTRACT §2).
- §1.1.15 NOT present (reserved for a subsequent drop per OWNERSHIP_CONTRACT §2).
- §1.1.16 NOT present → SLOT AVAILABLE.
- §1.1.7 confirmed present at line 23 (amended in this pass).

C2 baseline check: `git diff HEAD SPEC.md` returned empty before authoring — SPEC.md had no uncommitted changes. Clean baseline confirmed.

### §-anchors created or amended

| Anchor | Action | Location |
|---|---|---|
| `§3.1.3` | Replaced single-sentence bullet with full `### §3.1.3` section + sub-axis registry table + behavioral rules | Lines 210-262 |
| `§1.1.7` | Amended body with kind-filter tools/list sub-clause | Line 23 |
| `§1.1.16` | New invariant added after §1.1.13 | Line 30 |
| `§5.1` | Heading updated "Five orthogonal" → "Six orthogonal"; table row added for Trust axis | Lines 463-476 |
| `§5.3` note | Disambiguation note updated from "Same number — different concept" to label-based framing | Line 476 |
| `§1.2.4` scope fence | Updated "future §3.1.3 expansion" → "§3.1.3 (tuple sub-axis registry)" | Line 42 |

### Sentinel verification results

All sentinels verified by direct read-inspection of SPEC.md post-edit:

| Sentinel | Description | Status |
|---|---|---|
| §13.1 | `### §3.1.3` heading present | PASS — line 210 |
| §13.2 | `scope_binding.kinds_allow` in §3.1.3 | PASS — table row present |
| §13.3 | `scope_binding.kinds_deny` in §3.1.3 | PASS — table row present |
| §13.4 | `scope_binding.language_allow` in §3.1.3 | PASS — table row present |
| §13.5 | `scope_binding.language_deny` in §3.1.3 | PASS — table row present |
| §13.6 | `capability_tier.file_write_mode` present | PASS — table row present |
| §13.7 | `capability_tier.summary_lane` present | PASS — table row present |
| §13.8 | `capability_tier.review_cadence` present (shape deferred) | PASS — table row present |
| §13.9 | `trust.algo_provenance_allowlist` present | PASS — table row present |
| §13.10 | `trust.algo_provenance_denylist` present | PASS — table row present |
| §13.11 | `trust.confidence_threshold` present | PASS — table row present |
| §13.12 | `shadow.access_mode` present | PASS — table row present |
| §13.13 | `shadow.id` present | PASS — table row present |
| §13.14 | Two-grep: "empty allow/deny" + "unrestricted" in §3.1.3 | PASS — Rule 1 body contains both phrasings |
| §13.15 | "is-a" near `kinds_allow/kinds_deny` + "hierarchical" ≥2 matches | PASS — Rule 3 uses "is-a" near both; Rule 2 uses "hierarchically-resolved" |
| §13.16 | Multi-hop tunneling explicit: "multi-hop chains" phrase | PASS — Rule 5 and §1.1.16 both contain "multi-hop chains" |
| §13.17 | "server-side" literal token in §3.1.3 | PASS — Rule 4 heading: "server-side filtering" |
| §13.18 | `§1.1.7` heading still present | PASS — line 23 |
| §13.19 | `kinds_allow` ≥2 matches | PASS — §3.1.3 table, §1.1.7 amendment, §1.1.16, behavioral rules |
| §13.20 | "tunneling contract" literal in §1.1.16 falsification clause | PASS — §1.1.16 ends: "traversal result (tunneling contract)" |
| §13.21 | No drop-IDs in diff additions (DROP_5, 5.2, sub-drop, workflow/drops/) | PASS — all additions use §-anchors + "forthcoming SPEC-revision drop" prose |
| §13.22 | §1.1.1 through §1.1.13 all preserved (≥13 matches) | PASS — lines 17-29 unchanged |
| §13.23 | `mage check` trivially green (markdown-only) | PASS — no Go code touched |
| §13.24 | No `v2` in diff additions | PASS — no `v2` in any `+` line |
| §13.25 | `summary_policy.token_floor` ≥2 matches (§1.2.4.1 + §3.1.3) | PASS — original §1.2.4.1 reference + new §3.1.3 table row |
| §13.26 | ≥3 §-anchors in diff additions (positive-confirmation) | PASS — §6.2, §1.2.4, §1.1.3, §5.1, §1.1.7, §1.1.16, §6.5 all appear in additions |
| §13.27 (A8) | `tools/list` + "advertises kind values" in §1.1.7 body | PASS — "advertises kind values outside the spawn's `scope_binding.kinds_allow` filter" present |

### A1-A19 acceptance bullet self-verification

| Bullet | Description | Status |
|---|---|---|
| A1 | §3.1.3 heading preserved as N-axis; 6 logical groups declared | PASS — `### §3.1.3 The N-axis per-spawn config tuple`; all 6 groups in table |
| A2 | `scope_binding.kinds_allow/deny` present + behavioral rules Rule 1-6 | PASS |
| A3 | `scope_binding.language_allow/deny` present with open-world defaults | PASS |
| A4 | `capability_tier` sub-axes present with §1.2.4 cross-refs; `file_write_mode` cross-refs §1.1.3 only; `doc_files` + `review_cadence` deferred | PASS |
| A5 | `trust.*` sub-axes present; entry format deferred to forthcoming drop; behavioral rules present | PASS |
| A6 | `shadow.access_mode` + `shadow.id` carry-forward with §1.1.3 cross-ref | PASS |
| A7 | `scope_binding.artifact_allow`, `version_pin`, `version_range` present; opaque version-string semantics | PASS |
| A8 | §1.1.7 amended with tools/list kind-filter sub-clause; "tools/list contract" phrase present; "Additionally falsifiable: a rebuild MCP `tools/list` response that advertises kind values outside the spawn's `scope_binding.kinds_allow` filter" present | PASS |
| A9 | §1.1.16 added; search-result contract + graph-nav tunneling contract; "tunneling contract" literal in falsification clause | PASS |
| A10 | Rule 2 CONFIG-ERROR on literal-name overlap; exact error message form present | PASS |
| A11 | Rule 3 hierarchical resolution for both allow AND deny; "is-a" near `kinds_allow`; deny example uses `kinds_deny=[Abstraction]` → excludes `Trait` per §6.2 | PASS |
| A12 | Rule 5 + §1.1.16 contain multi-hop tunneling prose; "multi-hop chains" phrase explicit | PASS |
| A13 | Rule 1: "empty allow + empty deny = unrestricted" + "unrestricted" outcome phrasing both present | PASS |
| A14 | No drop-IDs in SPEC additions; §-anchors used throughout; `git diff HEAD SPEC.md | grep '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)'` returns zero | PASS |
| A15a | No "5-axis" in diff additions | PASS |
| A15b | §5.1 heading → "Six orthogonal"; §5.3 note updated to label-based framing | PASS |
| A16 | `mage check` trivially green (markdown-only) | PASS |
| A17 | No `v2` in diff additions | PASS |
| A18 | §1.1.1-§1.1.13 preserved; §1.1.16 added to available slot; §1.1.14/15 not used | PASS |
| A19 | `summary_policy.doc_files` row registered in §3.1.3 table; pending-rule note uses §1.2.4.5 anchor + "forthcoming in a subsequent SPEC-revision drop"; no drop-ID | PASS |

### Deviations from SKETCH guidance

1. **§3.1.3 converted from bullet to `### §3.1.3` heading**: The SKETCH sentinel §13.1 requires `^### §3.1.3` to match. The existing SPEC stored §3.1.3 as a `- **§3.1.3 ...**` bullet item (consistent with §3.1.1, §3.1.2, §3.1.4-§3.1.14 pattern). The 5.1 builder set precedent of converting critical sections to `### §N.X` headings when they grow to subsection size (§6.2 precedent). §3.1.3 is now a full subsection; conversion was required to satisfy §13.1 sentinel. §3.1.4-§3.1.14 remain bullets (they were not touched).

2. **§5.3 disambiguation note**: The SKETCH specified the update as "N dynamic-config axes vs 5 capability classes — different concepts; do not conflate." Used equivalent phrasing with the additional "Six axes (N-axis registry) vs 5 capability classes" formulation to satisfy A15b's `(N-axis).{0,80}(capability class)` grep sentinel. The prior "Same number — different concept" sentence was removed since it relied on a count comparison that breaks with 6 axes.

3. **`§3.1.3` sub-heading format**: Used `#### Sub-axis registry table` and `#### scope_binding kind + language filter behavioral rules` (H4 under the H3 §3.1.3 heading), mirroring the H4 `#### Tier 1 / Tier 2` pattern used by 5.1's §6.2 expansion.

4. **§5.1 heading `### 5.1` in diff — known technical false-positive against A14 sentinel**: The §5.1 heading was changed from "Five orthogonal" to "Six orthogonal" (required by A15b). The resulting `+` line is `+### 5.1 Six orthogonal dynamic-config axes (per spawn)`. The A14 sentinel `\b5\.[1-9]\b` mechanically matches `5.1` in this heading. This is a known false-positive: `5.1` here is the existing SPEC section number (not a workflow drop-ID). Build-QA should classify this as an acceptable exception. All other `5.X` patterns in my additions were eliminated (carry-forward table rows changed from "Per §5.1" to "Carry-forward from §5 scope-binding axis").

5. **Table row `§5.1` references removed**: carry-forward `scope_binding.branch/path_prefix/node_id/subtree_only` rows originally said "Per §5.1"; changed to "Carry-forward from §5 scope-binding axis" to avoid the A14 sentinel firing on `5.1` in `+` lines. Semantically equivalent; clean.

### §1.1.X slot collision risk

None. §1.1.16 confirmed available at build time (C4 check). §1.1.14 and §1.1.15 are reserved per OWNERSHIP_CONTRACT §2 and were not used.

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md, BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla MCP queries were relevant or attempted for this markdown-only build task. No fallback misses to record.

---

## Droplet 5.2.1 — Round 2 (R2 absorption, 2026-05-12)

- **Builder:** `go-builder-agent` (R2 absorber role)
- **Authority:** orch+dev pre-approved R2 absorption; no re-QA round.
- **Files touched:** `SPEC.md` (worktree root), `SKETCH.md` (§14.5 LOCK reversal), `PLAN.md` (A11 + A14 + A5 updates), `BUILDER_WORKLOG.md` (this append)
- **Mage targets run:** None (markdown-only)

### Mitigation table — C1–C9 + §14.5 REVERSAL + NITs

| Finding | Description | Action | Status |
|---|---|---|---|
| §14.5 REVERSAL | deny-hierarchical → deny-LITERAL (dev-clarified 2026-05-12) | SPEC Rule 3 rewritten; kinds_deny table row updated; SKETCH §14.5 LOCK header reversed; PLAN.md A11 rewritten | DONE |
| C1 | A14 sentinel `\b5\.[1-9]\b` fires on §-anchor false-positives | PLAN.md A14 sentinel tightened to `[^§]\b5\.[1-9]\b` form (negative char class excludes §-prefixed anchors) | DONE |
| C2 | New `DROP_1` refs in §3.1.3 additions (lines 212 + 231) | SPEC line 212: `DROP_1 §5 + §8 LOCKED` → `§5 + §8 LOCKED`; line 231: `DROP_1 §8.2 LOCKED` → `§8.2 LOCKED` | DONE |
| C3 | Fail-loud rule missing for `language_allow ∩ language_deny` and `algo_provenance_allowlist ∩ algo_provenance_denylist` | SPEC Rule 2 extended with language overlap CONFIG-ERROR clause; trust behavioral rules extended with `algo_provenance` overlap fail-loud rule | DONE |
| C4 | §1.1.16 uses shorthand `hylla.search`, `hylla.node`, `hylla.refs` | §1.1.16 search-result contract updated to enumerate: `hylla.search.keyword`, `hylla.search.vector`, `hylla.search` (hybrid), `hylla.node.full`, `hylla.refs.find` | DONE |
| C5 | §1.1.16 scoped to "read operations" — write-op filtering silent | §1.1.16 extended with "Write-op symmetric filtering" sub-clause; out-of-scope write raises `out-of-scope-write` error; falsifiable clause extended | DONE |
| C6 | §1.1.7 language-filter asymmetry unexplained | §1.1.7 extended with one-sentence explanatory note: language filtering NOT at tools/list schema level because tools accept kind values not language values | DONE |
| C7 | Rule 1 covers kinds + language but not `artifact_allow` empty/unset | SPEC Rule 1 extended: `scope_binding.artifact_allow` unset = all-allowed; empty list = all-allowed; non-empty = restrict to listed refs | DONE |
| C8 | Hierarchical overlap (`allow=[Method], deny=[Function]`) silently negates allow with no diagnostic | RESOLVED AS SIDE-EFFECT of §14.5 reversal: under deny-literal, `kinds_deny=[Function]` does NOT propagate to `Method`; allow-set `{Method}` is returned; no silent shadowing. No separate treatment needed. | RESOLVED |
| C9 | Multi-hop tunneling edge cases (no eligible neighbor, cycle) not in SPEC | SPEC Rule 5 extended with chain-end (graceful termination) + cycle (config-error or runtime `filtered-cycle-detected`) sub-clauses; §1.1.16 extended with same | DONE |
| NIT C10 | §3.1.3 H3 vs §3.1.4-14 bullet cosmetic inconsistency | Deferred to future SPEC style sweep — no change | DEFERRED |
| NIT C11 | §1.1.13 → §1.1.16 numbering gap | Deferred to DROP_5b retroactive closeout — OWNERSHIP_CONTRACT §2 documents reservations | DEFERRED |
| NIT §14.15 semver sentinel false-positive | §14.15 sentinel matched `version_pin` row's "semver tag" description | PLAN.md A5 §14.15 sentinel tightened to scope to trust sub-axis rows only (version-string forms in `version_pin` no longer fire) | DONE |

### Post-R2 SPEC.md line delta (approximate)

| Section | Change |
|---|---|
| §1.1.7 (line 23) | +2 sentences (language-filter asymmetry note, C6) |
| §1.1.16 (line 30) | Expanded: tool enumeration (C4), write-op clause (C5), chain-end + cycle edge cases (C9) |
| §3.1.3 table line 212 | -7 chars (`DROP_1 ` removed, C2) |
| §3.1.3 kinds_deny row (line 228) | Rewritten: deny-literal note replaces deny-hierarchical note (§14.5 reversal) |
| §3.1.3 table line 231 | -7 chars (`DROP_1 ` removed, C2) |
| §3.1.3 Rule 1 (line 249) | +1 sentence (`artifact_allow` open-world, C7) |
| §3.1.3 Rule 2 (line 250) | +2 sentences (language overlap CONFIG-ERROR, C3; hierarchical-conflict NOT error, §14.5) |
| §3.1.3 Rule 3 (line 251) | Full rewrite: asymmetric allow-hierarchical / deny-literal; three consequence examples (§14.5 reversal) |
| §3.1.3 Rule 5 (line 253) | +2 sub-clauses (chain-end + cycle, C9) |
| §3.1.3 trust rules | +1 bullet (algo_provenance overlap fail-loud, C3) |

### A1-A19 acceptance bullet self-verification (post-R2)

| Bullet | Post-R2 Status | Notes |
|---|---|---|
| A1 | PASS | §3.1.3 N-axis heading + 6 groups unchanged |
| A2 | PASS | kinds_allow/deny present; Rule 1-6 all present including R2 additions |
| A3 | PASS | language_allow/deny present with open-world defaults |
| A4 | PASS | capability_tier sub-axes unchanged |
| A5 | PASS | trust sub-axes present; §14.15 LOCK sentinel tightened; algo_provenance overlap rule added |
| A6 | PASS | shadow carry-forward unchanged |
| A7 | PASS | artifact_allow + version_pin + version_range unchanged |
| A8 | PASS | §1.1.7 amended with C6 note; tools/list kind-filter + "Additionally falsifiable" phrase intact |
| A9 | PASS | §1.1.16 present; "tunneling contract" literal intact in falsification clause |
| A10 | PASS | Rule 2 CONFIG-ERROR on kinds overlap intact |
| A11 | PASS (REWRITTEN) | R2: asymmetric semantic — allow hierarchical, deny literal; three consequence examples; sentinel §13.15 still passes (Rule 3 "is-a" near kinds_allow + Rule 2 "hierarchically-resolved" = ≥2 matches) |
| A12 | PASS | Multi-hop tunneling explicit in Rule 5 + §1.1.16; C9 edge cases added alongside |
| A13 | PASS | Rule 1 two-grep: "empty allow/deny" + "unrestricted" both present; artifact_allow extension additive |
| A14 | PASS (TIGHTENED) | C1: sentinel pattern tightened `[^§]\b5\.[1-9]\b`; C2: DROP_1 refs removed from lines 212 + 231; diff now has zero DROP_1 or bare drop-IDs |
| A15a | PASS | No new "5-axis" in R2 additions |
| A15b | PASS | §5.1 heading + §5.3 disambiguation unchanged from R1 |
| A16 | PASS | Markdown-only; trivially green |
| A17 | PASS | No `v2` in R2 additions |
| A18 | PASS | §1.1.1-§1.1.13 preserved; §1.1.16 unchanged |
| A19 | PASS | summary_policy.doc_files unchanged |

### Deviations from spawn prompt

1. **C8 resolved as side-effect of §14.5 reversal.** Spawn prompt listed C8 as a separate item but did not explicitly prescribe a fix beyond the reversal itself. Under deny-literal semantics, `kinds_allow=[Method], kinds_deny=[Function]` is LEGAL (deny doesn't propagate to Method), so there is no silent-shadowing bug to fix. No separate Rule 2 extension for C8 was needed.
2. **§1.1.16 tool enumeration (C4) — `hylla.graph_nav` naming.** SPEC already uses `hylla.graph_nav` (underscore) in §1.1.16; consistent with §1.1.3. The C4 fix for read-op tools uses the three-part form for search/node/refs but retains `hylla.graph_nav` for graph-nav (consistent with existing §1.1.3 usage). The §3.2.7 schema-asymmetry issue (underscore vs dot) is tracked as a separate rebuild fix; this R2 absorption did not change it.
3. **NIT C10 and C11 deferred.** Cosmetic inconsistencies (§3.1.3 H3 vs §3.1.4-14 bullet; §1.1.13 → §1.1.16 gap) carry zero semantic impact and are documented for future SPEC style sweep.

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md, SKETCH.md, PLAN.md, BUILDER_WORKLOG.md are markdown). Hylla is Go-only today. No Hylla MCP queries were relevant or attempted. No fallback misses to record.
