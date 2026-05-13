# DROP_5.2 — Builder QA Proof

Append a `## Droplet N.M — Round K` section per QA pass. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build QA (per droplet)" for shape.

## Droplet 5.2.1 — Round 1

- **Reviewer:** `go-qa-proof-agent` (opus)
- **Started:** 2026-05-12
- **Files under review:** `SPEC.md` (worktree root)
- **Diff base:** `797104e..bd155fa` (`bd155fa feat(spec): drop 5.2 n-axis tuple registry + consumer-gate invariant`)
- **Mage targets re-run:** None (markdown-only droplet; A16 trivially green per task guidance).

### Verdict: pass

All 20 acceptance bullets (A1-A14, A15a, A15b, A16-A19) are supported by SPEC.md evidence; every sentinel returns its required match count and the SPEC body genuinely satisfies the bullet intent (not sentinel-game). Two SPEC §-anchor false-positives are accepted exceptions under A14's "no workflow drop-IDs" discipline — the §13.21 sentinel pattern `\b5\.[1-9]\b` cannot distinguish workflow drop-IDs from SPEC section-numbers; the matches it produces in 5.2's diff (§5.1, §5.3, §5.6) are all bona-fide SPEC section references, not workflow drop-IDs. **The builder worklog disclosed §5.1 as the known false-positive; §5.3 and §5.6 were also matched but not disclosed** — recording here for completeness (no actual cross-ref discipline failure, all three are SPEC §-anchors).

### A-bullet trace (each A1-A19 → SPEC evidence)

#### A1 — §3.1.3 N-axis open registry with 6 logical groups — PASS

- **§3.1.3 heading** `### §3.1.3 The N-axis per-spawn config tuple (open sub-axis registry)` at `SPEC.md:210`. Sentinel §13.1 (`^### §3\.1\.3`) returns 1 match.
- **Six logical groups named in body** at `SPEC.md:212`: "six top-level logical groups: `transport`, `tool_list`, `scope_binding`, `capability_tier`, `shadow` ... and `trust` (new sixth group)."
- **Sub-axis registry table** spans `SPEC.md:216-243` covering all 6 groups (20+ rows).
- **Open-registry semantics** at `SPEC.md:212`: "The registry is OPEN: future rebuild drops may register additional sub-axes under existing groups without changing the six-group shape" — satisfies SKETCH §3.3 explicitly.

#### A2 — scope_binding kind filter sub-axes + behavioral rules — PASS

- **`scope_binding.kinds_allow`** at `SPEC.md:227`; **`scope_binding.kinds_deny`** at `SPEC.md:228`. Sentinel §13.2 returns 4 matches, §13.3 returns 1 (line count, multiple occurrences possible within line).
- **§6.2 cross-ref** in both rows: "allow includes is-a sub-kinds per §6.2" / "deny excludes is-a sub-kinds per §6.2".
- **Behavioral Rule 1-6** at `SPEC.md:249-254` cover: Rule 1 unrestricted-on-empty; Rule 2 allow restricts / deny excludes + literal-name overlap → config-error; Rule 3 hierarchical is-a; Rule 4 server-side filtering; Rule 5 graph-nav tunneling; Rule 6 tools/list forward-contract.

#### A3 — scope_binding language filter sub-axes with open-world defaults — PASS

- **`scope_binding.language_allow`** at `SPEC.md:229` with default `(all)`; **`scope_binding.language_deny`** at `SPEC.md:230` with default `(none)`. Sentinels §13.4 / §13.5 each return 1.
- **§6.5 cross-ref** in row notes ("Tags: `go`, `python`, `markdown`, etc. (§6.5)").
- **Open-world default** prose at Rule 1 line 249 explicitly extends to language filters: "When both `language_allow` and `language_deny` are empty, no language filter applies."

#### A4 — capability_tier sub-axes with types, defaults, cross-references — PASS

- **`capability_tier.level`** at `SPEC.md:231` — coarse gate sub-axis key (§14.9 LOCK).
- **`capability_tier.file_write_mode`** at `SPEC.md:232` with cross-ref "mode semantics defined in §1.1.3 by a forthcoming GDD-primitives SPEC-revision drop — mode definitions are NOT inlined here" — satisfies §2.8 boundary fence + OWNERSHIP_CONTRACT §1 (no workflow drop-ID; uses "forthcoming" prose).
- **`capability_tier.summary_lane`** at `SPEC.md:233`.
- **`capability_tier.summary_policy.token_floor`** at `SPEC.md:234` cross-referencing §1.2.4.1; **`.in_code_prose`** at `:235` cross-referencing §1.2.4.2; **`.per_kind`** at `:236` cross-referencing §1.2.4.3.
- **`capability_tier.summary_policy.doc_files`** at `SPEC.md:237` with "Rule definition pending §1.2.4.5 (forthcoming in a subsequent SPEC-revision drop)" — no `5.3` workflow ID.
- **`capability_tier.review_cadence`** at `SPEC.md:238` with "Shape pending a forthcoming SPEC-revision drop" — no `5.3` workflow ID.
- Sentinels §13.6 / §13.7 / §13.8 each return 1. §13.25 (`summary_policy.token_floor`) returns 3 (≥2 required: §1.2.4.1 + §3.1.3 row + §11.3-style default doctrine — verified line 234 + line 38 + likely §11 default doctrine inline).

#### A5 — trust sub-axes as new top-level group; provenance entry-format deferred — PASS

- **`trust.algo_provenance_allowlist`** at `SPEC.md:241` with "entry format defined in a forthcoming algo-registry SPEC-revision drop" — no `5.6` workflow ID.
- **`trust.algo_provenance_denylist`** at `SPEC.md:242`.
- **`trust.confidence_threshold`** at `SPEC.md:243` (float 0.0-1.0, default 0.0).
- **Behavioral rules** at `SPEC.md:256-262` cover: empty-allow+empty-deny = trust all; non-empty allowlist; non-empty denylist; threshold; composition (allowlist AND NOT denylist AND confidence ≥ threshold).
- **§14.15 LOCK check** — sentinel `^\+.*(<name>@|semver|semver.constraint)` returns 1 match on `version_pin` row line 50 of diff. **This is a false-positive against §14.15's intent** — §14.15 prohibits committing to `<name>@<semver-constraint>` for the `trust.algo_provenance` entry format. The match here is on `scope_binding.version_pin` (a separate sub-axis) where "semver tag" is one of the valid artifact-backend version-string forms. The algo_provenance rows (lines 241-242 in SPEC) do NOT inline a `<name>@<semver>` form — only "entry format defined in a forthcoming algo-registry SPEC-revision drop." §14.15 intent honored.
- Sentinels §13.9 / §13.10 / §13.11 each return 1.

#### A6 — shadow sub-axes carry-forward — PASS

- **`shadow.access_mode`** at `SPEC.md:239` cross-referencing §1.1.3 existing behavior.
- **`shadow.id`** at `SPEC.md:240` cross-referencing §1.1.3.
- Sentinels §13.12 / §13.13 each return 1.
- No shadow behavioral changes — registry table only.

#### A7 — scope_binding artifact selector list+map form — PASS

- **`scope_binding.artifact_allow`** at `SPEC.md:220` (list of artifact_refs; default empty = all-allowed).
- **`scope_binding.version_pin`** at `SPEC.md:221` (map from artifact_ref → opaque version-string; default `@LATEST`).
- **`scope_binding.version_range`** at `SPEC.md:222` (optional map; default empty).
- **Single-artifact convenience** noted in `artifact_allow` row: "single-artifact consumers use `artifact_allow=[<single-ref>]`".
- **Opaque-version backend examples** in `version_pin` row: "Git: git hash / semver tag / branch HEAD / `@LATEST`; non-git: snapshot label / DOI+revision".
- Sentinels: `grep -cE 'scope_binding\.artifact_allow' SPEC.md` returns 1; `version_pin` returns 1; `version_range` returns 1.

#### A8 — §1.1.7 amended with tools/list kind-filter sub-clause — PASS

- **§1.1.7 heading** at `SPEC.md:23` still exists. Sentinel §13.18 returns 1.
- **Amended body** at `SPEC.md:23` includes: "The dynamic-schema machinery applies `scope_binding.kinds_allow / kinds_deny` (§3.1.3) when generating the advertised tool schemas; an agent with `kinds_allow=[Function]` never sees `kind=Class` as an advertised parameter option in `hylla.search`."
- **Additionally falsifiable sub-clause** present verbatim: "Additionally falsifiable: a rebuild MCP `tools/list` response that advertises kind values outside the spawn's `scope_binding.kinds_allow` filter."
- **Sentinel §13.27 (C4-parity literal-phrase)** `tools/list.*advertises.*kind values` returns 1 match — verified inside §1.1.7 body.
- **"tools/list contract" literal phrase** also present at `SPEC.md:23` ("the tools/list contract is declared here").
- **Forward-contract framing** (no DROP_21 leak) at `SPEC.md:23`: "lands at a future per-spawn dynamic-schema MCP service-layer drop" — anchor-only, no drop-ID.
- Sentinel §13.19 (`kinds_allow` ≥2) returns 13 — well above threshold.

#### A9 — NEW §1.1.16 search-result + graph-nav consumer-gate invariant — PASS

- **§1.1.16 heading + body** at `SPEC.md:30` (single-line — full clause). Body covers:
  - (1) Search-result contract: every `hylla.search`, `hylla.node`, `hylla.refs` filters server-side.
  - (2) Graph-nav tunneling contract: traversal with filtered nodes invisible; edges tunneled; multi-hop chains (A → B_filtered → C_filtered → D_eligible) continue through entire filtered chain.
  - (3) Distinction from §1.1.7: "does not reduce token count in the schema — it enforces the consumer's scope gate in real data responses."
  - (4) Falsifiable clause containing literal "tunneling contract": "OR includes intermediate nodes of a filtered kind in a `graph_nav` traversal result (tunneling contract)."
- **Sentinel §13.20** (`tunneling contract`) returns 1 match on line 30 — confirmed inside §1.1.16 falsification clause body via `grep -n` line-number check (line 30 IS the §1.1.16 clause body).

#### A10 — Fail-loud config-error on kinds_allow ∩ kinds_deny literal-name overlap — PASS

- **Rule 2** at `SPEC.md:250`: "A literal-name overlap — the same kind string appearing in BOTH `kinds_allow` AND `kinds_deny` — raises a structured config-error at tuple-validate time: `config-error: overlapping kind in kinds_allow + kinds_deny: <kind>`. No silent precedence."
- **Non-overlap legal case** noted: "The non-overlap case (e.g. `kinds_allow=[Function], kinds_deny=[Constructor]`) is legal: deny restricts the hierarchically-resolved allowed set."
- **Sentinel** `grep -cE '(config-error|config.error).{0,80}(kinds_allow|kinds_deny)' SPEC.md` returns 1 (covers the exact error-message form).

#### A11 — Hierarchical kind resolution symmetric for allow AND deny — PASS

- **Rule 3** at `SPEC.md:251`: "Hierarchical kind resolution applies symmetrically to both allow and deny. `kinds_allow=[Function]` includes all is-a-Function sub-kinds (e.g. `Method`, per §6.2 declared `Method is-a Function` relationship). `kinds_deny=[Abstraction]` excludes all is-a-Abstraction sub-kinds (e.g. `Trait`, per §6.2 declared `Trait is-a Abstraction` relationship)."
- **§6.2 is-a relationships only**: example uses `Method`/`Function`, `Trait`/`Abstraction`. C9 absorption requirement met — no `ResourceRelease`/`Drop`/`Close`/`Unlock` examples.
- **Three MVP relationships listed**: "`Method is-a Function`, `MatchArm is-a Pattern`, `Trait is-a Abstraction`" — confirmed against §6.2 (5.1's catalog).
- **"is-a" near `kinds_allow`** at line 251 satisfies §13.15 first leg.
- **"hierarchical" near filters** at line 250 ("hierarchically-resolved is-a sub-kinds per §6.2") satisfies §13.15 second leg.
- Sentinel §13.15 returns 8 matches (≥2 required).

#### A12 — Graph-nav tunneling multi-hop semantics explicit — PASS

- **Rule 5** at `SPEC.md:253`: "For multi-hop chains (A → B_filtered → C_filtered → D_eligible), tunneling continues past the entire sequence of filtered intermediates until an eligible neighbor is reached."
- **§1.1.16 body** at line 30 includes the same multi-hop chain example: "for multi-hop chains (A → B_filtered → C_filtered → D_eligible), tunneling continues through the entire filtered chain until an eligible neighbor is reached."
- **Server-side filtering** explicitly named at Rule 4 line 252: "Filtering is server-side by construction, not consumer-side post-filtering."
- Sentinel §13.16 (C5-hardened multi-hop pattern) returns 2; §13.17 (`server-side`) returns 2.

#### A13 — Default-value semantics: open-world allow + deny-nothing + conservative capability_tier — PASS

- **Rule 1** at `SPEC.md:249` uses BOTH phrasings: "When both `kinds_allow` and `kinds_deny` are empty, no kind filter applies; results are unrestricted by kind. ... An unset allow-list does not restrict; absence of an explicit constraint means the constraint does not apply (open-world default)."
- **Two-grep semantic check (§13.14)** — (a) `(empty (allow|deny)|unset (allow|deny))` returns 4; (b) `(unrestricted|no .* filter|no kind .* filter)` returns 5. Both ≥ minimum (≥2 / ≥1).
- **Conservative capability_tier defaults**: `level=scoped-read` (line 231), `file_write_mode=read-only-graph` (line 232), `summary_lane=hybrid` (line 233).
- **Trust defaults**: `confidence_threshold=0.0` (line 243), empty allowlist + empty denylist (lines 241-242).

#### A14 — Cross-ref discipline: no workflow drop-IDs in SPEC additions — PASS WITH ACCEPTED FALSE-POSITIVES

- **Sentinel §13.21** (`^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)`) returns **3 matches** in `git diff 797104e..bd155fa SPEC.md`:
  - Line 101 of diff: `+### 5.1 Six orthogonal dynamic-config axes (per spawn)` — SPEC §5.1 heading.
  - Line 104 of diff: `+Each hylla mcp spawn ... see §5.6` — SPEC §5.6 cross-ref.
  - Line 115 of diff: `+...named in §5.3 below ... The dynamic-config axes parameterize the §5.3 capability classes` — SPEC §5.3 cross-refs.
- **All 3 matches are SPEC §-anchors, not workflow drop-IDs.** The sentinel pattern `\b5\.[1-9]\b` cannot distinguish "DROP_5.x workflow IDs" from "§5.x SPEC section numbers"; the false-positives are mechanical, not substantive. Builder worklog disclosed §5.1; §5.3 and §5.6 were silently caught — recording here for full audit.
- **Positive-confirmation §13.26** (`^\+.*§[0-9]+\.[0-9]+`) returns 24 matches (≥3 required) — confirms many proper §-anchor cross-references in the diff.
- **Forbidden-token sweep**: `^\+.*(DROP_5|drop_5|sub-drop|workflow/drops/|successor|next-gen|Mark II)` returns 0 — no real drop-IDs / successor-framing leaked.

#### A15a — Dash-form 5-axis residual sweep — PASS

- Sentinel `^\+.*5-axis` against the diff returns **0** — no new "5-axis" phrasing introduced.
- Operative description uses "N-axis" / "Six orthogonal" / "six top-level logical groups".

#### A15b — Prose-form residual sweep: §5.1 heading + §5.3 disambiguation updated — PASS

- **§5.1 heading** at `SPEC.md:467` reads "### 5.1 Six orthogonal dynamic-config axes (per spawn)". Sentinel `^### 5\.1 (Six|N-axis|Six orthogonal|N orthogonal|N-axis open registry)` returns 1.
- **§5.1 body sentence** at line 469: "The six independent axes are:" — updated from "The five independent axes are:".
- **Trust row added** at `SPEC.md:478`: `| **Trust** | algo_provenance_allowlist, algo_provenance_denylist, confidence_threshold (see §3.1.3 sub-axis registry) | This SPEC (new sixth axis) |`.
- **§5.3 disambiguation note** at `SPEC.md:480`: "Six axes (N-axis registry) vs 5 capability classes — different concepts; do not conflate. The dynamic-config axes parameterize the §5.3 capability classes; the class names are Hylla-internal taxonomy, not agent identities."
- Sentinel `(N axes|N-axis|six axes|Six axes).{0,80}(capability class|capability_tier)` returns 1.
- **Builder noted** that the prior "Same number — different concept" sentence relied on a count comparison that breaks with 6 axes; removal of that sentence is consistent with bullet intent.

#### A16 — `mage check` trivially green (markdown-only) — PASS

- SPEC.md is at worktree root; not in `next/` Go build scope. Markdown-only droplet.
- Task guidance explicitly noted "Do NOT run mage" — confirmed not run.

#### A17 — No `v2` or successor framing in 5.2 additions — PASS

- Sentinel `^\+.*\bv2\b` against the diff returns 0.
- `.audit-allow.txt` entries (e.g. `GoReleaser v2`, `Bubble Tea v2`) not present in diff additions.
- Cross-check forbidden-token sweep above: "successor", "next-gen", "Mark II" → 0 matches.

#### A18 — §1.1.X non-collision — PASS

- **Sentinel §13.22** (`^- \*\*§1\.1\.(1[0-3]|[1-9])\b`) returns 13 — §1.1.1 through §1.1.13 all still present (`SPEC.md:17-29`).
- **§1.1.7 amended-not-replaced**: heading `- **§1.1.7 Token efficiency by construction.**` still anchors at line 23; body extended in-place.
- **§1.1.16 claimed**: `- **§1.1.16 Search-result + graph-nav consumer-gate invariant.**` at `SPEC.md:30`.
- **§1.1.14 / §1.1.15 NOT used**: `grep -nE '^- \*\*§1\.1\.(14|15)\b' SPEC.md` returns 0 — slots remain reserved for 5.4 / 5.5 per OWNERSHIP_CONTRACT §2.

#### A19 — `summary_policy.doc_files` keypath with pending-rule cross-ref — PASS

- **`capability_tier.summary_policy.doc_files`** at `SPEC.md:237` with type `enum: summary_long_only / summary_all / concept_extraction_only / disabled`, default `summary_long_only`.
- **Pending-rule note** at line 237: "Rule definition pending §1.2.4.5 (forthcoming in a subsequent SPEC-revision drop). This drop registers the tuple keypath only. Cross-ref §1.2.4 when §1.2.4.5 lands." — no `5.3` workflow ID; uses `§1.2.4.5` forward §-anchor + "forthcoming ... drop" prose per A14 discipline.

### Cross-sub-drop fence verification (per OWNERSHIP_CONTRACT.md §1)

- **`file_write_mode` mode semantics (5.4 territory)**: line 232 SPEC text says "mode semantics defined in §1.1.3 by a forthcoming GDD-primitives SPEC-revision drop — mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics." Fence honored — 5.2 names enum values; defers semantics.
- **`doc_files` rule (5.3 territory)**: line 237 SPEC text says "pending §1.2.4.5 (forthcoming in a subsequent SPEC-revision drop)". Fence honored.
- **`review_cadence` shape (5.3 territory)**: line 238 SPEC text says "Shape pending a forthcoming SPEC-revision drop. This drop registers the keypath name only." Fence honored.
- **`algo_provenance` entry format (5.6 territory)**: lines 241-242 SPEC text says "entry format defined in a forthcoming algo-registry SPEC-revision drop". Fence honored — 5.2 names sub-axis; defers format.
- **Shadow predicate-prefix (5.6 territory)**: 5.2 does not touch shadow predicate-prefix; only names `shadow.access_mode` + `shadow.id` (lines 239-240). Fence honored.

### Cross-ref discipline to forthcoming §1.1.17 / §7 (OWNERSHIP_CONTRACT §6)

Per OWNERSHIP_CONTRACT §6 final paragraph: "Sub-drops 5.1 / 5.2 / 5.3 are exempt at their own SKETCH/build time (5.7 hasn't landed yet) — DROP_5b absorbs their cross-refs retroactively, mechanically, orch-direct." 5.2 is explicitly exempt.

**Forward-flag for DROP_5b absorption**: 5.2's text in §3.1.3 Rule 4 / Rule 5 (server-side filtering, graph-nav tunneling) describes operation paths covered by §6's mandatory-anchor list — "Reads from DGraph or any storage backend", "Cascade walking (bottom-up or top-down traversal)". When DROP_5b lands, it should add §1.1.17 / §7 cross-refs at:
- `SPEC.md:247` (Rule preamble: "These rules govern ALL MCP read operations ... Server-side filtering applies").
- `SPEC.md:252` (Rule 4: "Disallowed kinds and disallowed languages never appear in MCP read results. Filtering is server-side by construction").
- `SPEC.md:253` (Rule 5: "When `graph_nav` traversal encounters a node ...").
- `SPEC.md:30` (§1.1.16 invariant body — "Every MCP read operation applies the spawn's ... server-side before returning results"; "`hylla.graph_nav` traversal applies the same scope filters").
This is a NIT-level forward note, not a 5.2 finding.

### Section 5 / Section 5.3 disambiguation prose

`SPEC.md:480` reads: "**Note on naming**: these six dynamic-config axes are *per-spawn config knobs the consumer composes*. They are ORTHOGONAL TO the 5 capability classes named in §5.3 below ... Six axes (N-axis registry) vs 5 capability classes — different concepts; do not conflate." Label-based disambiguation (per A15b's specification "disambiguate by label rather than count") satisfied.

### Open-registry semantics (SKETCH §3.3)

§3.1.3 body at `SPEC.md:212` explicitly notes: "The registry is OPEN: future rebuild drops may register additional sub-axes under existing groups without changing the six-group shape." SKETCH §3.3 requirement met.

## 1. Findings

None of severity ≥ NIT that would block PASS. The closest-to-substantive item below is rated [NIT].

- 1.1 [Axis: spec-conformance] [severity: NIT] **A14 sentinel false-positive set is broader than the builder worklog disclosed.** Builder worklog called out §5.1 as the known accepted false-positive against §13.21's `\b5\.[1-9]\b` pattern; my re-run shows the diff also matches `§5.3` (line 115) and `§5.6` (line 104). All three are SPEC §-anchor references (not workflow drop-IDs), so the discipline is honored — but the next reviewer should not be surprised that §13.21 returns 3 not 1. Evidence: `rtk grep -nE '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)' /tmp/spec_diff.txt` returns lines 101, 104, 115 of the diff. → Fix-hint: when DROP_5b absorbs retroactive cross-refs, tighten the sentinel pattern to exclude SPEC §-anchors (e.g. negative-lookbehind for `§` or "see §" prefix) — or leave the sentinel as-is and document the SPEC-§-anchor false-positive class once in `.audit-allow.txt`-style sibling. Not a 5.2 fix.

- 1.2 [Axis: spec-conformance] [severity: NIT] **A5 §14.15 LOCK semver-sentinel matches the `scope_binding.version_pin` row by accident.** Sentinel `^\+.*(<name>@|semver|semver.constraint)` returns 1 match — on line 50 of the diff, `scope_binding.version_pin` row ("Git: git hash / semver tag / branch HEAD / `@LATEST`"). §14.15's intent is specifically to forbid committing to a `<name>@<semver-constraint>` syntax for **`trust.algo_provenance` entry format**; "semver tag" in `version_pin` describes one valid artifact-backend version-string encoding, which is legitimate per SKETCH §8.1. The lock intent is honored; the sentinel pattern is over-broad. → Fix-hint: scope future versions of the §14.15 sentinel to within the trust-row block, not the whole diff. Not a 5.2 fix.

## 2. Missing Evidence

None. Every acceptance bullet has a sentinel match plus a verified SPEC body citation.

## 3. Summary

**Verdict: PASS.**

All 20 acceptance bullets (A1, A2, A3, A4, A5, A6, A7, A8, A9, A10, A11, A12, A13, A14, A15a, A15b, A16, A17, A18, A19) are supported by SPEC.md evidence. Cross-sub-drop fences (OWNERSHIP_CONTRACT §1: file_write_mode → 5.4 / doc_files → 5.3 / review_cadence → 5.3 / algo_provenance → 5.6 / shadow impl → 5.6) are honored throughout — no inlined definitions of cross-sub-drop concepts; all use "forthcoming SPEC-revision drop" prose plus §-anchors. The A14 known false-positive class (§13.21 sentinel matching SPEC §-anchors `\b5\.[1-9]\b`) is wider than the builder worklog disclosed (3 matches: §5.1, §5.3, §5.6 — all SPEC sections, not workflow drop-IDs) but does not represent a discipline failure.

## Verdict
- **Status:** pass
- **Rationale:** all 20 acceptance bullets verified by independent sentinel re-run + SPEC body inspection; A14 false-positives all classify as SPEC §-anchors (not workflow drop-IDs); cross-sub-drop fences honored; §1.1.16 properly claimed at correct slot; §1.1.14 / §1.1.15 reserved slots untouched.
- **NITs (fix-in-drop default):** 2
- **Substantive findings (dev discussion):** 0

## Hylla Feedback

N/A — droplet 5.2.1 touched non-Go files only (SPEC.md, BUILDER_WORKLOG.md, BUILDER_QA_PROOF.md are markdown). Hylla is Go-only today; no Hylla MCP queries were relevant or attempted for this markdown-only QA pass. No fallback misses to record.
