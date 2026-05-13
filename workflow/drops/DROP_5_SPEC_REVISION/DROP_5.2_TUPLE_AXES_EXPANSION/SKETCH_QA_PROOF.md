# DROP_5.2 SKETCH QA — Proof — Round 1

**Verdict:** pass-with-notes

**Reviewer:** sketch-qa-proof subagent, opus
**Reviewed file:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.2_TUPLE_AXES_EXPANSION/SKETCH.md`
**Date:** 2026-05-12

The SKETCH lands a clean SPEC-amendment proposal for graduating SPEC §3.1.3 from a fixed 5-axis description into an open registry of named sub-axes, plus a §1.1.7 amendment threading a kind-filter falsification clause into the existing token-efficiency invariant. Every "locked" decision in §14 traces cleanly to a specific Part XIII row, Part II.2 behavioral rule, or Part VII / IX bullet — verified line-by-line below. Two coverage gaps versus the canonical Part XIII table (the new `scope_binding.artifact_allow` list-form sub-axis and the `scope_binding.version` int sub-axis) are SUBSTANTIVE — Part XIII enumerates them as named MVP sub-axes; the SKETCH never registers either. A third SUBSTANTIVE issue: §14.5 locks "hierarchical resolution applies to deny as well as allow" but Part II.2 only enumerates hierarchical resolution for `kinds_allow`; the deny-side extension is the SKETCH's own inference rather than a design-notes commitment. Two other issues — §17.5's "5-axis" residual-sweep call-out lacks a backing §14 lock or sentinel, and the SKETCH header miscites "Part I.5" as a secondary source when the actual content used is Part I.2 — are NITs. Verdict is `pass-with-notes` rather than `fail` because each substantive finding is a one-row table edit or one-sentence §14 cleanup, not a structural redesign.

---

## 1. Findings

### 1.1 Substantive findings

- **F1 [Axis: design-notes-coverage] [severity: high] [SUBSTANTIVE] Part XIII row `scope_binding.artifact_allow` (list of artifact_refs, Existing) is NOT registered in the SKETCH §3.1.3 expansion. The SKETCH §8 carry-forward table registers only the singular `scope_binding.artifact_ref` (str).**
  - Evidence: `POLYGLOT_GDD_DESIGN_NOTES.md:834` literal: `| scope_binding.artifact_allow | list of artifact_refs | (all) | Existing |`. SKETCH §8 line 186 registers only `scope_binding.artifact_ref` (str, required for most tools). The SKETCH treats this as the SPEC §5.1 existing base field, which is correct for the singular form — but Part XIII explicitly registers the LIST form `artifact_allow` as a separate MVP sub-axis (note the row label: "Existing", meaning Part XIII claims the multi-artifact list-form already exists or was intended to exist).
  - Cross-check: SPEC §5.1 base scope-binding fields enumerated at SPEC.md:420 are `artifact_ref`, `branch`, `path_prefix`, `node_id`, `subtree_only` — only the singular `artifact_ref`. So Part XIII is introducing a NEW list-form sub-axis (or renaming) that the SKETCH then drops. This is a coverage gap the planner / builder will inherit without resolution.
  - Fix hint: add a §8 table row (or §4 row, depending on whether dev considers this a `scope_binding` allow-list peer to `kinds_allow` / `language_allow`) for `scope_binding.artifact_allow` (list of artifact_refs, default `(all)`, Part XIII line 834). Add a §13 sentinel grep `scope_binding\.artifact_allow`. Add a §14 lock if dev wants to commit the semantic (single `artifact_ref` is convenience for the common case; `artifact_allow` list is the multi-artifact gate). Alternative: open §16 question whether Part XIII line 834 is a typo / duplicate of `artifact_ref` — but dev should adjudicate, not the SKETCH silently drop it.

- **F2 [Axis: design-notes-coverage] [severity: high] [SUBSTANTIVE] Part XIII row `scope_binding.branch / version` (str / int) splits into TWO sub-axes (branch + version); the SKETCH §8 registers `scope_binding.branch` (str) but NOT `scope_binding.version` (int).**
  - Evidence: `POLYGLOT_GDD_DESIGN_NOTES.md:835` literal: `| scope_binding.branch / version | str / int | (current) | Existing |`. SKETCH §8 line 187 lists `| scope_binding.branch | str | (current) | Per §5.1 |` — `version` is absent.
  - Cross-check: SPEC §3.1.2 (`SPEC.md:207`) explicitly names "`as_of_version` queries see prior rows" as a schema invariant, and SPEC §3.1.1 (`SPEC.md:206`) names "`(artifact_id, branch, version_start, version_end)` shape" — so `version` is load-bearing for time-travel queries. Part XIII registers it as a sub-axis (likely the per-spawn override for which `version` to query against, default "current"). Dropping it leaves a SPEC-load-bearing primitive un-registered in the tuple.
  - Fix hint: add `scope_binding.version` row to §8 (type int, default `(current)`, source Part XIII line 835). Add §13 sentinel `scope_binding\.version`. If dev considers `version` to be conceptually different from `branch` (one selects a temporal slice; the other selects a refspec), the §3.1.3 prose should distinguish them; if dev considers them paired (the same row in Part XIII suggests they are), the §8 row can be `scope_binding.branch` + `scope_binding.version` listed as a paired sub-axis pair with shared semantics. Either way the `version` name MUST land.

- **F3 [Axis: design-notes-trace-completeness] [severity: medium] [SUBSTANTIVE] §14.5 locks "hierarchical resolution applies to deny as well as allow" but Part II.2 only enumerates hierarchical resolution for `kinds_allow`. The deny-side extension is the SKETCH's inference, not a design-notes commitment.**
  - Evidence: `POLYGLOT_GDD_DESIGN_NOTES.md:151` literal: `Hierarchical kind resolution: kinds_allow=[Function] includes all sub-kinds.` Only `kinds_allow` is named. Part II.2 lines 142-154 (the full behavioral-rules enumeration) do NOT mention `kinds_deny=[ResourceRelease]` covering sub-kinds. SKETCH §4.2 Rule 3 (line 81) AND §14.5 (line 362) both commit deny-side hierarchical resolution as locked.
  - Cross-check: design-notes Part II.2 line 150 "deny excludes from that set" is silent on whether the deny semantics are flat-name-match or hierarchical-is-a-match. The SKETCH makes a defensible design choice (symmetric semantics simplify the consumer mental model) but should mark this as a SKETCH-AUTHORED extension and route it through §16 as a dev decision, OR explicitly call out the design-notes silence and lock the symmetric semantics as the SKETCH's recommendation with rationale.
  - Fix hint: either (a) move §14.5 to §16 as an open question with the SKETCH's recommendation flagged, or (b) keep §14.5 as a lock but add a one-sentence note "design-notes Part II.2 is silent on hierarchical resolution for deny; this is the SKETCH's symmetric-semantics extension, recommended on consumer-mental-model grounds." This preserves trace honesty.

### 1.2 NIT findings (fix-in-drop default; not relayed to dev)

- **F4 [Axis: sentinel-vs-proposal-text-match] [severity: medium] [NIT] §13.21 sentinel `git diff HEAD SPEC.md | grep -E '^\+.*DROP_5|^\+.*drop-5'` is narrower than the SKETCH §10 prose claims ("No `5.2`, no `DROP_5.2`, no `(per §10.10)`, no `(per DROP_5.2 tuple expansion)`"). The sentinel will NOT catch bare `5.2` or `5.3` numeric drop-ids slipping into SPEC additions.**
- **F5 [Axis: sentinel-vs-proposal-text-match] [severity: low] [NIT] §17.5 attacks "are ALL `5-axis` references swept to `N-axis`?" but no §14 lock or §13 sentinel commits the planner to the sweep. Today's SPEC has three additional `5-axis` references at lines 248, 264, 410, plus the canonical §3.1.3 line 208 — verified by direct grep.**
- **F6 [Axis: source-citation-precision] [severity: low] [NIT] SKETCH header line 5 cites "Part I.5" as a secondary source contract but Part I.5 (`POLYGLOT_GDD_DESIGN_NOTES.md:118-122`) lists SPEC sections to amend for Part I (§6.2 / §6.1 / §1.2.4) — none of which are 5.2's scope. The actual Part I content the SKETCH uses (summary-policy rules) is Part I.2 (`POLYGLOT_GDD_DESIGN_NOTES.md:38-62`).**
- **F7 [Axis: sentinel-buggy-regex] [severity: low] [NIT] §13.15 sentinel `grep -E 'kinds_allow.{0,30}is-a' SPEC.md` requires the literal substring "is-a" within 30 chars of "kinds_allow". The SKETCH §4.2 Rule 3 prose says "all is-a-Function per §6.2 kind-registry" — that IS within 30 chars, so the sentinel works for §4.2 prose. But the §11.1 doctrine prose ("Empty allow-list = unrestricted (accept all). An unset `kinds_allow` does not restrict kinds.") doesn't include "is-a" near `kinds_allow`, so a §3.1.3 expansion that lifts §11.1's doctrine verbatim could pass §13.2/§13.4 (presence) while failing §13.15 (hierarchical phrasing). Builder needs to ensure the §3.1.3 prose explicitly uses "is-a" near `kinds_allow` — recommend the builder commit the §4.2 Rule 3 phrasing rather than the §11.1 doctrine phrasing.**
- **F8 [Axis: sentinel-vs-proposal-text-match] [severity: low] [NIT] §13.20 sentinel requires the literal "tunneling contract" phrase in §1.1.7's amendment. SKETCH §9.2 proposed amendment text (line 209) uses the literal "(tunneling contract)" — match — but the builder MUST keep that exact phrase intact through any phrasing tweak. Builder gloss: "tunneling discipline" or "tunneling rule" both break the sentinel.**

### 1.3 Drop-ID discipline cross-check (C2 from DROP_5.1)

Per the DROP_5.1 C2 absorption rule, SPEC additions authored in 5.2 must not contain workflow drop-IDs. The SKETCH itself is workflow-internal and is allowed to mention drop-IDs in its prose (correctly does so for cross-sub-drop scope fencing); §13.21's sentinel correctly targets the SPEC.md DIFF, not the SKETCH. The single exception worth noting: §9.2's proposed §1.1.7 amendment text and §14.14's tools/list forward-contract description both stay drop-ID-free in the SPEC text, while the SKETCH's wrapping prose around them mentions "DROP_21" for the forward-contract implementation drop. The SKETCH-wrapping prose is fine; the builder MUST NOT carry "DROP_21" into the SPEC text. Recommend the builder explicitly verify §13.21 against the §14.14 implementation by treating the forward-contract clause as an §-anchor-only cross-reference (e.g. "Implementation lands at a future per-spawn dynamic-schema MCP service-layer drop").

### 1.4 No-v2 / successor-framing audit

`grep -E '[Vv]2|version 2|next-gen|Hylla 2|successor|Mark II|revision 2' SKETCH.md` returns exactly one match: `§13.24` literal text quoting the sentinel pattern. This is the sentinel definition itself, not a successor-framing violation. Per `.audit-allow.txt`, the existing allow-list entries (`GoReleaser v2`, `golangci-lint v2`, `Dgraph v25`, `Bubble Tea v2`, `tree-sitter v0.20/v0.21`) are not invoked by the SKETCH. **No-v2 audit passes.**

---

## 2. Missing Evidence

- **2.1 [Axis: source-trace] [severity: low] [NIT] §14.2 cites design-notes Part II.3 for the §1.1.7 amendment authority. The trace verifies: `POLYGLOT_GDD_DESIGN_NOTES.md:159` literal "**§1.1.7** — add explicit kind-filter rule to the token-efficient-construction invariant." This grants the authority cleanly. Listed for documentation symmetry, not a missing-evidence finding.**

- **2.2 [Axis: design-notes-coverage] [severity: low] §16.4 raises the algo_provenance format-spec question and recommends "leave format TBD." Part XIII line 843 source citation is `Per IX.2.3`. Part IX.2.3 (`POLYGLOT_GDD_DESIGN_NOTES.md:569-571`) uses literal `embedding-cosine@v0.4.0+` semver-range syntax. The SKETCH's recommendation to defer the format to 5.6 is consistent with §2.1's boundary fence, but the §14.X lock should be explicit (currently §14 has no lock corresponding to §16.4; the planner inherits the open question without resolution).**

- **2.3 [Axis: §14-lock-coverage] [severity: low] No §14 lock corresponds to the §3.3 open-registry-semantics claim ("future sub-drops or rebuild drops may register additional sub-axes under existing groups"). §3.3 is a load-bearing structural claim — without it, the §3.1.3 expansion reads as a closed table, not an open registry. Recommend a §14.X lock "LOCKED: §3.1.3 is an OPEN sub-axis registry. Future drops may register additional sub-axes within the existing top-level groups without changing the group shape." Symmetric with §14.13 N-axis framing.**

---

## 3. Per-§14 Decision Trace Verification

Each §14 lock cross-checked against the cited design-notes Part (and SPEC.md when relevant):

| Lock | Citation | Verification | Status |
|---|---|---|---|
| §14.1 Single droplet | (markdown-only argument; no design-notes cite) | Same logic as DROP_5.1 §14.1; defensible. | OK |
| §14.2 §1.1.7 amendment (not new slot) | Part II.3 | `POLYGLOT_GDD_DESIGN_NOTES.md:159` says exactly "§1.1.7 — add explicit kind-filter rule to the token-efficient-construction invariant." Direct match. | OK |
| §14.3 Empty allow-list = unrestricted | Part II.2 line 149 | `POLYGLOT_GDD_DESIGN_NOTES.md:149` says "Empty allow + empty deny = unrestricted." Direct match. | OK |
| §14.4 deny-wins-over-allow when both populated | Part II.2 line 150 | `POLYGLOT_GDD_DESIGN_NOTES.md:150` says "Allow + deny both populated: allow restricts the set; deny excludes from that set." Match — the "deny excludes from that set" wording is the design-notes phrasing for the SKETCH's "deny wins within the restricted set." | OK |
| §14.5 Hierarchical resolution applies to deny | Part II.2 line 151 | `POLYGLOT_GDD_DESIGN_NOTES.md:151` says "Hierarchical kind resolution: `kinds_allow=[Function]` includes all sub-kinds." Design-notes name ONLY `kinds_allow`. Deny-side extension is SKETCH inference. | **F3** |
| §14.6 graph-nav tunneling (filtered kinds invisible) | Part II.2 line 154 | `POLYGLOT_GDD_DESIGN_NOTES.md:154` says "Graph-nav contract: disallowed kinds are invisible from traversal — `graph_nav` skips them as if they don't exist. Edges that pass through a disallowed-kind node are 'tunneled' (traversal continues past, hiding the intermediate)." Direct match including "tunneled" literal. | OK |
| §14.7 summary_policy keypaths cross-reference §1.2.4 | Part I.2 + 5.1 prior work | `POLYGLOT_GDD_DESIGN_NOTES.md:38-62` (Part I.2) defines the rules; current SPEC §1.2.4 (`SPEC.md:36-41`) already authored by DROP_5.1 has rules §1.2.4.1-§1.2.4.4. SKETCH §5.4 commits keypath-not-redefinition discipline cleanly. | OK |
| §14.8 trust group is NEW (6th group) | Part XIII rows 843-845 + Part IX.2.3 | Part XIII has trust.algo_provenance_allowlist / denylist / confidence_threshold as their own group (not nested under capability_tier). Match. | OK |
| §14.9 capability_tier.level named for coarse gate | (no design-notes cite; renaming-for-clarity) | SPEC §5.1 (`SPEC.md:421`) names "Capability tier" with values `scoped-read` / `scoped-edit` / `full`. SKETCH renames this to `capability_tier.level` for sub-axis-registry consistency. Defensible but design-notes-silent — Part XIII doesn't enumerate `capability_tier.level` as a distinct row. The SKETCH is filling a gap Part XIII left implicit. | OK with caveat (design-notes-silent extension; OK because preserves backward-compat) |
| §14.10 No shadow semantics changes | (boundary lock per container PLAN) | DROP_5 container PLAN row 5.6 (`PLAN.md:67`) names "shadow-graph implementation" as 5.6 scope. Boundary lock consistent. | OK |
| §14.11 review_cadence shape deferred to 5.3 | Part IV.6 + XI.2 open | Part IV.6 (`POLYGLOT_GDD_DESIGN_NOTES.md:293-299`) says "NEW §4.X — re-review cadence as a consumer-configurable lane." Part XI.2 (`POLYGLOT_GDD_DESIGN_NOTES.md:688`) names "Re-review cadence sub-axis API — exact shape of consumer config" as an open question. SKETCH's deferral to 5.3 (which owns §4.X) is consistent. | OK |
| §14.12 No Go code in 5.2 | (drop-scope constraint; PLAN row) | DROP_5.2 PLAN.md scope row consistent. | OK |
| §14.13 N-axis framing in §3.1.3 section header | Part XIII section header | `POLYGLOT_GDD_DESIGN_NOTES.md:822` literal: "Part XIII — Summary of new SPEC tuple sub-axes" + line 824 "open-registry of named sub-axes." Direct match. | OK |
| §14.14 tools/list forward-contract | Part II.2 line 152 | `POLYGLOT_GDD_DESIGN_NOTES.md:152` says "Tools/list contract: disallowed kinds never appear in advertised tool schemas. A doc-only agent never sees `kind=Class` in `hylla.search` parameter docs." Direct match. The forward-contract deferral to DROP_21 is a SKETCH-authored sequencing decision, not a design-notes claim, but consistent with XII.2's DROP_21 = "Per-spawn dynamic-schema MCP service-layer." | OK |

Summary: 12 of 14 locks trace cleanly; §14.5 has the F3 design-notes-silent issue; §14.9 fills a gap Part XIII left implicit (acceptable; documented above).

---

## 4. Sub-axis coverage — Part XIII vs SKETCH §3-§8

Direct row-by-row diff of `POLYGLOT_GDD_DESIGN_NOTES.md:826-847` against SKETCH §4 + §5 + §6 + §7 + §8 tables:

| Part XIII row | SKETCH location | Coverage |
|---|---|---|
| `transport` | §8 line 184 | ✓ |
| `tool_list` | §8 line 185 | ✓ |
| `scope_binding.kinds_allow` | §4 line 70 | ✓ |
| `scope_binding.kinds_deny` | §4 line 71 | ✓ |
| `scope_binding.language_allow` | §4 line 72 | ✓ |
| `scope_binding.language_deny` | §4 line 73 | ✓ |
| `scope_binding.artifact_allow` (list) | — (missing; §8 has only singular `artifact_ref`) | **F1 missing** |
| `scope_binding.branch / version` | §8 lines 187 (branch only; version missing) | **F2 missing** |
| `capability_tier.file_write_mode` | §5 line 100 | ✓ |
| `capability_tier.summary_lane` | §5 line 101 | ✓ |
| `capability_tier.summary_policy.token_floor` | §5 line 102 | ✓ |
| `capability_tier.summary_policy.in_code_prose` | §5 line 103 | ✓ |
| `capability_tier.summary_policy.doc_files` | §5 line 104 | ✓ |
| `capability_tier.summary_policy.per_kind` | §5 line 105 | ✓ |
| `capability_tier.review_cadence` | §5 line 106 | ✓ |
| `trust.algo_provenance_allowlist` | §6 line 141 | ✓ |
| `trust.algo_provenance_denylist` | §6 line 142 | ✓ |
| `trust.confidence_threshold` | §6 line 143 | ✓ |
| `shadow.access_mode` | §7 line 169 | ✓ |
| `shadow.id` | §7 line 170 | ✓ |

**Coverage**: 18 of 20 Part XIII rows are registered cleanly; 2 are missing (F1 + F2). Additionally the SKETCH ADDS one row (`capability_tier.level` per §14.9) that Part XIII doesn't enumerate — this is documented as a defensible gap-fill.

---

## 5. Sentinel verifiability — §13 mechanical-execution mental trace

Each §13 sentinel cross-checked against expected post-build SPEC.md content:

- **§13.1-§13.13 (structural presence)**: grep targets are sub-axis dotted-name literals (`scope_binding.kinds_allow`, `capability_tier.file_write_mode`, etc.). For each, the SKETCH's §3-§7 prose commits to writing those literal strings into the §3.1.3 table. Sentinels will fire correctly — verifiable.
- **§13.14 (Empty-allow/deny default)**: regex `Empty allow.{0,20}empty deny.{0,30}unrestricted`. SKETCH §11.1 commits the literal "Empty allow-list = unrestricted (accept all)" + "Empty deny-list = deny nothing" doctrine, but does NOT commit the exact tri-part "Empty allow + empty deny = unrestricted" phrasing from Part II.2 line 149. Verifiable IF the builder uses the Part II.2 phrasing verbatim — recommend the SKETCH explicitly direct the builder to commit "Empty allow + empty deny = unrestricted" in §3.1.3 prose, not the doctrine-version split.
- **§13.15 (Hierarchical kind resolution)**: see F7 NIT — sentinel works for §4.2 Rule 3's phrasing but not §11.1's doctrine phrasing.
- **§13.16 (graph-nav tunneling)**: regex `tunnel` (broad). SKETCH §4.2 Rule 5 + §9.2 + §14.6 all use "tunnel" / "tunneled" / "tunneling." Verifiable.
- **§13.17 (server-side filtering)**: regex `server-side`. SKETCH §4.2 Rule 4 line 82 uses the literal "server-side, not consumer-side." Verifiable IF the builder lifts the §4.2 Rule 4 phrasing into the §3.1.3 prose.
- **§13.18-§13.20 (§1.1.7 amendment)**: §13.18 checks `^- \*\*§1\.1\.7` — heading preserved; §13.19 checks `kinds_allow` appears ≥2 times (one in §3.1.3, one in §1.1.7); §13.20 checks `tunneling contract` literal in §1.1.7. SKETCH §9.2 commits all three; verifiable IF the builder preserves the exact "(tunneling contract)" parenthetical. See F8 NIT.
- **§13.21 (drop-ID-free diff)**: regex `^\+.*DROP_5|^\+.*drop-5` — narrow per F4 NIT.
- **§13.22 (preservation of §1.1.1-§1.1.13)**: regex `^- \*\*§1\.1\.(1[0-3]|[1-9])\b` — matches §1.1.1 through §1.1.13. Verified against current SPEC: 13 matches. Sentinel is correct.
- **§13.23 (`mage check` green)**: SPEC.md-only diff; trivially green. Verifiable.
- **§13.24 (no v2 in diff)**: regex `^\+.*\bv2\b`. SKETCH §9.2 + §5.2 propose no v2-introducing text; verified.
- **§13.25 (summary_policy cross-reference)**: regex `summary_policy\.token_floor` ≥2 matches (one §1.2.4.1, one §3.1.3). Verified — SPEC.md:37 already has `summary_policy.token_floor` from DROP_5.1; SKETCH §5 line 102 commits the second match in §3.1.3.

Overall sentinel suite is well-designed; the issues flagged in F4 / F7 / F8 are NITs that the builder can avoid by lifting the §4.2 Rule prose into §3.1.3 verbatim rather than the §11 doctrine prose. Recommend the planner explicitly direct the builder on prose-source preference in droplet 5.2.1's acceptance criteria.

---

## 6. §2 Boundary partition cross-check vs DROP_5 container PLAN

Each §2 boundary item checked against `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md`:

| §2.N | Item | Container PLAN row | Verification |
|---|---|---|---|
| §2.1 | No algo-registry deep detail | 5.6 row line 67 | Match — 5.6 owns "algorithm registry deep detail". |
| §2.2 | No `[tuples.<id>]` TOML config layer | 5.5 row line 59 | Match — 5.5 owns "config cascade (`[tuples.<id>]` TOML sections + `tuple.algo_provenance_*` defaults from L4 user config)". |
| §2.3 | No per-tuple test-suite enumeration | (out-of-DROP_5 scope per row 30) | Match — DROP_5 PLAN explicitly says "Per-tuple test-suite enumeration → out-of-scope". |
| §2.4 | No review_cadence object shape | 5.3 row line 43 | Match — 5.3 owns "re-review cadence". |
| §2.5 | No shadow-graph impl detail | 5.6 row line 67 | Match — 5.6 owns "shadow-graph implementation". |
| §2.6 | No Go code | (markdown-only per container PLAN line 17) | Match. |
| §2.7 | No DROP_5.1 scope re-do | 5.1 done | Match — 5.1 owns §1.2.4 rules; 5.2 only registers keypaths. |

Boundary partition is complete and disjoint. Internal consistency between §2 and §14 verified.

---

## 7. §1.1.7 amendment authority claim verification

SKETCH §9.3 (lines 211-213) claims design-notes Part II.3 grants authority to amend §1.1.7 rather than open a new §1.1.X slot. Verification:

- `POLYGLOT_GDD_DESIGN_NOTES.md:156-160` (Part II.3) literal:
  > **§3.1.3** — expand the 5-axis tuple's `scope_binding` description to enumerate `kinds_allow` / `kinds_deny` / `language_allow` / `language_deny` sub-axes.
  > **§1.1.7** — add explicit kind-filter rule to the token-efficient-construction invariant.
  > **§6.2** — catalog separation (code-side vs doc-side) so the catalog is navigable.

- Cross-check: `POLYGLOT_GDD_DESIGN_NOTES.md:793` (Part XII.3 SPEC-amendment table) also literal: `| §1.1.7 | Add explicit kind-filter rule to token-efficiency invariant | II.3 |`. The Part XII.3 table affirms Part II.3 as the source authority for the §1.1.7 amendment.

- Builder slot-recheck: SKETCH §9.4 commits the builder to re-verify §1.1.7 at SPEC.md line 23 at build time. Verified live: `SPEC.md:23` is `**§1.1.7 Token efficiency by construction.**`. Slot is stable.

**Authority claim verified clean.** §14.2's "LOCKED (recommended; dev sign-off needed)" framing in the SKETCH is appropriate — design-notes Part II.3 is unambiguous; the only residual question is whether dev prefers a new slot for aesthetic / falsification-isolation reasons (raised cleanly in §16.1).

---

## 8. Hylla Feedback

N/A — this review touched non-Go files only (SKETCH markdown, design-notes markdown, SPEC markdown, container PLAN markdown, audit-allow text). Hylla is Go-only today.

---

## Verdict

- **Status:** pass-with-notes
- **Rationale:** The SKETCH lands a coherent SPEC-amendment proposal with 12 of 14 §14 locks tracing cleanly to design-notes; the 2 substantive coverage gaps (F1 `scope_binding.artifact_allow` list, F2 `scope_binding.version` int) and the 1 design-notes-silent extension (F3 deny-side hierarchical resolution) are one-table-row / one-§14-lock edits, not structural redesigns. NITs are minor sentinel-phrasing and citation-precision polish.
- **NITs (fix-in-drop default):** 5 (F4-F8)
- **Substantive findings (dev discussion):** 3 (F1, F2, F3)
