# DROP_5.2 SKETCH QA — Falsification — Round 1

**Verdict:** pass-with-mitigations

**Counterexample count:** 10 CONFIRMED, 4 REFUTED, 2 EXHAUSTED (no counterexample found)

**Reviewer:** sketch-QA falsification subagent, round 1 (2026-05-12)

**Files in scope:**
- SKETCH under attack: `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.2_TUPLE_AXES_EXPANSION/SKETCH.md`
- Drop PLAN.md, DROP_5 container PLAN.md
- Project-root PLAN.md, WORKFLOW.md, CLAUDE.md, AGENT_CASCADE_DESIGN.md
- SPEC.md (current state, 1071 lines)
- POLYGLOT_GDD_DESIGN_NOTES.md (1216 lines) — Parts I, II, IV, VII, IX, X, XIII, XIV in particular
- `.audit-allow.txt`
- DROP_5.1 SKETCH_QA_FALSIFICATION.md (structural example)

The §1.1.7-amendment-vs-new-slot question (prompt 1) and §16.1 / §14.2 dev-call: see C1. Empty-allow open-world default (prompt 2): see R1. Deny-wins vs config-error (prompt 3): see C2. Backward-compat (prompt 4): see R2. Coverage gaps (prompt 5): see C3 + C4. Sentinel gaming (prompt 6): see C5 + C6 + C7. Cross-sub-drop coupling (prompt 7): see C8. YAGNI (prompt 8): see R3. Hidden dependencies (prompt 9): see C9. No-v2 audit (prompt 10): see R4. DROP_5.1 absorption patterns (prompt 11): see C10.

---

## Counterexamples

### C1 — [SUBSTANTIVE] CONFIRMED — §1.1.7 amendment framing is tendentious; design notes do NOT decisively endorse "kind-filter IS token-efficiency"

**Attack** (per prompt 1 + §14.2 + §16.1 lock).

**Failure case.** SKETCH §9.3 + §14.2 + §16.1 lean heavily on the claim *"design notes Part II.3 explicitly says 'add explicit kind-filter rule to the token-efficiency invariant'"* — concluding the kind-filter IS a token-efficiency mechanism and must therefore amend §1.1.7. The literal text at design notes Part II.3 (lines 156-160) reads:

> - **§3.1.3** — expand the 5-axis tuple's `scope_binding` description to enumerate `kinds_allow` / `kinds_deny` / `language_allow` / `language_deny` sub-axes.
> - **§1.1.7** — add explicit kind-filter rule to the token-efficient-construction invariant.
> - **§6.2** — catalog separation (code-side vs doc-side) so the catalog is navigable.

This is a *to-do list of SPEC amendments* authored when the existing token-efficiency invariant was already at §1.1.7. It is a recommendation, NOT an axiomatic claim that the kind-filter is reducible to token efficiency. The design-notes Part II.2 body (lines 136-154) is the canonical rationale, and it frames kind-filtering as:

- A `scope_binding` axis sub-axis (NOT a `capability_tier` knob, NOT a §1.1.7 token-efficiency knob),
- Whose behavioral rules include *"Tools/list contract: disallowed kinds never appear in advertised tool schemas"* AND *"Search-result contract: disallowed kinds never appear in result lists"* AND *"Graph-nav contract: disallowed kinds are invisible from traversal"*.

Two of those three rules are not token-efficiency-shaped — they are **scope-binding-invariant-shaped**. Specifically: the search-result-contract and graph-nav-contract rules describe what nodes the agent CAN OBSERVE — a §1.1.6 ("Consumer-defined gating") sibling, not a §1.1.7 sibling. §1.1.6 reads: *"Each consumer chooses what its agents can access... Hylla supports the gates; consumers choose them."* Server-side kind-filtering on read responses fits §1.1.6 squarely.

A reasonable alternative framing: kind-filtering is a **scope-binding invariant** that COMPOSES with §1.1.7's tools/list schema-stripping. The schema-stripping aspect (tools/list contract) is the only one that fits §1.1.7's existing falsification clause cleanly. The search-result + graph-nav contracts are §1.1.6 enforcement, not §1.1.7 enforcement.

This matters because:

1. The SKETCH's claim that "kind-filter IS a token-efficiency mechanism" is one valid reading, not the only valid reading. The §14.2 LOCK frames the SKETCH author's preference as if it were design-notes-mandated. §16.1's dev question is then biased by §14.2's framing.
2. If the kind-filter rule lands as a §1.1.7 sub-clause, future readers see only the token-efficiency motivation — losing the consumer-gate / scope-binding-invariant motivation that is the stronger justification.
3. A NEW slot under §1.1.X (e.g. §1.1.14 "Consumer-declared scope filters are enforced server-side") would be cleaner: it inherits §1.1.6's gate-integrity heritage AND gets its own falsifiable clause without bundling into §1.1.7's existing "tools/list + bound params" surface.

**Mitigation.** SKETCH §16.1 must surface this as a GENUINE OPEN QUESTION, not a recommendation-with-rationale. Concretely:

- §14.2 should drop "LOCKED (recommended; dev sign-off needed)" to **"OPEN — dev call between §1.1.7 amendment and new §1.1.X slot"**.
- §9.3 should acknowledge the two-framings case: (a) §1.1.7 amendment if the consumer-gate motivation can be subsumed under token efficiency; (b) new slot if the consumer-gate motivation deserves its own falsification surface.
- §16.1 should add a third option: **(c) split — `tools/list` filter prose extends §1.1.7 (genuinely a token-efficiency mechanism); search-result + graph-nav filter prose goes to a new §1.1.X slot (consumer-gate enforcement).**

This is the LOAD-BEARING dev question for this drop. SKETCH currently understates the OPEN-ness.

---

### C2 — [SUBSTANTIVE] CONFIRMED — Deny-wins-silently has a concrete shadow-bug counterexample SKETCH §16.2 understates

**Attack** (per prompt 3 + §14.4 + §16.2).

**Failure case.** SKETCH §14.4 LOCKs "deny wins within the restricted set" with the §16.2 fail-loud alternative posed as a tradeoff sentence. The actual counterexample is sharper than §16.2 admits:

**Concrete repro:** A consumer composes a tuple in a TOML profile file:

```toml
[agents.research]
scope_binding.kinds_allow = ["Function", "Method", "Class"]
scope_binding.kinds_deny = ["Class"]   # operator intent: "but skip Class in this profile"
```

The operator intended `kinds_allow=[Function, Method, Class]` to DECLARE what the agent CAN see and added `kinds_deny=[Class]` to OVERRIDE one entry — assuming the deny would error or warn. Under §14.4's deny-wins-silently rule, `Class` is silently excluded; the agent never receives Class nodes; the operator's `kinds_allow` declaration of Class is dead text. The agent's behavior diverges from the apparent allow-list with no diagnostic.

This is a **silent-shadowing config bug** of exactly the kind the join-validation-fail-loud philosophy (SPEC §5.2) was designed to prevent. §5.2 lists `--allow-tools=hylla.graph_edit.* requires --tier=scoped-edit` as a fail-loud invariant; an allow/deny overlap is structurally similar — an operator declaring two conflicting things at once.

Counter to the SKETCH §16.2 framing ("more friction for consumers building exploratory configs"):

- Exploratory configs are TYPICALLY developed by ITERATION on the file with re-spawn; fail-loud at spawn is the iteration's signal. Friction is the value, not the cost.
- Silent deny-wins is exactly the failure mode `~/.claude/CLAUDE.md` § "Pre-QA LSP Refresh Discipline" warns about ("stale evidence layer"): operator reads the allow-list, assumes it's authoritative, doesn't realize deny is silently overriding.
- The §14.4 framing "deny wins within the restricted set... standard firewall semantics" misleads: firewalls are designed for INDEPENDENT allow + deny declarations (allow source IP X; deny port Y). For allow-list-and-deny-list-on-the-same-axis-with-the-same-values, firewalls also typically warn or error (most production firewall configs treat allow+deny on the same value as a misconfiguration).

**Mitigation.** SKETCH §14.4 should be re-stated:

- LOCK = "overlap between `kinds_allow` and `kinds_deny` (same kind in both lists) is a config-validation ERROR raised at MCP-spawn-init, NOT a silent deny-wins"
- The non-overlap case (deny names a kind NOT in allow but a kind that would be IN allow via hierarchical resolution — e.g. `kinds_allow=[Function], kinds_deny=[Constructor]`) IS legal — deny restricts the hierarchically-resolved allowed set, no overlap exists at the literal value level. This is the *"all Functions except Constructors"* use case the SKETCH cites.
- §5.2 fail-loud join-validation gets one more invariant: "literal overlap between allow and deny on the same sub-axis."

§16.2 should be promoted from "open question" to **"LOCK: overlap is config-error per join-validation §5.2 family"** unless the dev explicitly prefers silent deny-wins.

---

### C3 — [SUBSTANTIVE] CONFIRMED — Part XIII coverage gap: `scope_binding.artifact_allow` (list, all) silently renamed to `scope_binding.artifact_ref` (str, required)

**Attack** (per prompt 5 + §8 carry-forward).

**Failure case.** Design notes Part XIII (the canonical source per the drop's stated authority) names a sub-axis:

| Sub-axis | Type | Default | Notes |
|---|---|---|---|
| `scope_binding.artifact_allow` | list of artifact_refs | (all) | Existing |
| `scope_binding.branch` / `version` | str / int | (current) | Existing |

The SKETCH §8 carry-forward table instead names:

| Sub-axis | Type | Default | Notes |
|---|---|---|---|
| `scope_binding.artifact_ref` | str | (required for most tools) | Per §5.1 existing base fields |
| `scope_binding.branch` | str | (current) | Per §5.1 |

These are **NOT the same sub-axis**:

1. `artifact_ref` (str, required) — a SINGLE bound artifact; consumer must pick exactly one. Matches SPEC §5.1's existing base-fields ("`artifact_ref`, `branch`, `path_prefix`, `node_id`, `subtree_only`").
2. `artifact_allow` (list, all-default) — a MULTI-artifact open allow-list, fitting the "tuple as N-axis open registry" framing of Part XIII; aligns with the multi-branch ingestion semantics (SPEC §3.6) where cross-branch / cross-artifact queries are a first-class capability.

The SKETCH §8 silently picks `artifact_ref` (the §5.1-derived shape) over `artifact_allow` (the Part XIII proposal). The Part XIII row is then NOT covered in the §3.1.3 expansion the SKETCH calls for. Same for `version` (Part XIII names "`scope_binding.branch` / `version`" — type "str / int" — SKETCH carries only `branch`, drops `version`).

This is consequential because:

- SPEC §3.1.2 LOCKs `version_start / version_end` time-travel queries. A `scope_binding.version` sub-axis is the per-spawn surface for time-travel — a consumer that wants its research-agent pinned to a specific historical commit declares `scope_binding.version=N`. Without this in the §3.1.3 table, the time-travel surface has no tuple syntax.
- The multi-artifact `artifact_allow` is the natural primitive for cross-graph concept-join queries (SPEC §4.10) — a cross-domain research agent declares `scope_binding.artifact_allow=[paper-corpus@main, code-corpus@main]` and queries cross-artifact.

**Mitigation.** SKETCH §8 must reconcile:

- Either ADOPT Part XIII's `artifact_allow` (list, default all) AND add a `scope_binding.version` row + acknowledge that `artifact_ref` (singular) was a §5.1 base-field name that gets superseded by `artifact_allow` (list) in the N-axis registry — with a transition note that single-artifact consumers can set `artifact_allow=[<single-ref>]`.
- OR keep `artifact_ref` (singular, required) AND DOCUMENT that Part XIII's `artifact_allow` was renamed (with rationale: single-artifact-required is the §5.1 base contract, multi-artifact is YAGNI for MVP) AND add the `version` sub-axis row separately.

Either path is acceptable; current SKETCH §8 makes the choice silently. The "open registry" framing implies the planner has authority to pick — but the planner needs to KNOW Part XIII proposed something different so the choice is conscious.

This is C5-level coverage drift from the design-notes canonical source.

---

### C4 — [SUBSTANTIVE] CONFIRMED — `summary_policy.doc_files` sub-axis registered without backing rules in §1.2.4 — undocumented hidden dependency

**Attack** (per prompt 9 + §5.4 keypath-cross-ref claim).

**Failure case.** SKETCH §5.4 LOCKs that summary_policy.* sub-axes are "TUPLE KEYPATHS surfacing the §1.2.4 RULES" — the §3.1.3 entry must cross-reference §1.2.4 as the rule source. SKETCH §5.1 table row:

| Sub-axis | Type | Default | Source |
|---|---|---|---|
| `capability_tier.summary_policy.doc_files` | enum: `summary_long_only` / `summary_all` / `concept_extraction_only` / `disabled` | `summary_long_only` | Part IV.4b |

But §1.2.4 in the current SPEC (lines 36-41) covers FOUR clauses: §1.2.4.1 (token_floor), §1.2.4.2 (in-code-prose skip), §1.2.4.3 (per-kind override), §1.2.4.4 (tier-2 always skip-summary). **§1.2.4 does NOT define a `doc_files` rule.** The `summary_policy.doc_files` rule lives in design notes Part IV.4b (lines 280-287, authored 2026-05-12 in the same design notes session). DROP_5.1 SKETCH §10 absorbed §1.2.4.1-§1.2.4.4 from design notes Part I.2; it did NOT absorb Part IV.4b's `doc_files` rule into §1.2.4.

Consequence: SKETCH §5.4's "the summary_policy.* sub-axes... do NOT redefine the rules" + "the builder cross-references §1.2.4 from the §3.1.3 table entry" — when applied to `doc_files`, the cross-reference points at a §1.2.4 clause that doesn't exist. The builder absorbing this lands a SPEC.md §3.1.3 entry with a `(per §1.2.4)` cross-ref pointing at an undefined rule.

DROP_5.1 SKETCH §10 row-by-row was clear on what it absorbed:
- §1.2.4.1 — token_floor (Part I.2.1) ✓
- §1.2.4.2 — in_code_prose (Part I.2.2) ✓
- §1.2.4.3 — per_kind (Part I.2.4) ✓
- §1.2.4.4 — tier-2 always skip-summary (Part I.2.3) ✓
- *No §1.2.4.5 — Part IV.4b doc_files NOT absorbed.*

DROP_5.3 covers Part IV per the container PLAN.md ("§4.11 reframe from auto-create to LLM-driven + periodic re-review") — so Part IV.4b lands in 5.3. This means 5.2 is registering a tuple keypath whose backing rule lands LATER in the dependency chain (5.3 blocked-by 5.2 per `_BLOCKERS.toml` chain).

**Mitigation.** SKETCH §5.4 must explicitly handle this:

Option A: REMOVE `summary_policy.doc_files` from the 5.2 §3.1.3 table; defer it to 5.3 which absorbs Part IV.4b — 5.3 adds both the §1.2.4.5 rule AND the §3.1.3 keypath in one drop. Cleanest.

Option B: KEEP `summary_policy.doc_files` in 5.2 BUT mark it explicitly: *"`doc_files` rule is defined in 5.3's §1.2.4.5 amendment; 5.2 registers the tuple keypath; build-QA on 5.3 verifies the rule lands."* This matches the existing 5.2 pattern for `review_cadence` (§5.5 in SKETCH).

Option C: Pre-absorb §1.2.4.5 (doc_files rule) in 5.2 as part of §3.1.3 expansion. Requires the builder to ALSO add a §1.2.4 child clause, expanding 5.2 scope.

Recommendation: Option B (matches `review_cadence` precedent). SKETCH currently does this for `review_cadence` (§5.5 "registered-but-shape-deferred") but NOT for `doc_files`. Symmetric handling fixes the asymmetry.

---

### C5 — [SUBSTANTIVE] CONFIRMED — Sentinel §13.16 ("tunneling") and §13.20 ("tunneling contract") are gameable; one-occurrence sentinels do not verify multi-hop semantics

**Attack** (per prompt 6 + §13.16, §13.20).

**Failure case.** SKETCH §13.16: `grep -E 'tunnel' SPEC.md` returns ≥1 match. §13.20: `grep -E 'tunneling contract'` returns ≥1 match.

The §17.4 prompt itself surfaces the multi-hop ambiguity: *"if the traversal hits a chain of filtered intermediates (A → B_filtered → C_filtered → D_eligible), does tunneling continue through the entire chain or stop at the first filtered node?"* — but the sentinel does NOT enforce that the SPEC text actually answers this. A builder can land the prose:

> Filtered kinds are tunneled in graph_nav traversals.

That single sentence matches both §13.16 and §13.20 (passes), but **says nothing about multi-hop chains**. The downstream MCP implementation drop has SPEC-level latitude to pick either semantic — the sentinel doesn't constrain.

Worse: a footnote-style mention like "*[tunneling contract: see future drop]*" passes both sentinels.

**Mitigation.** §13.16 + §13.20 should be tightened to verify the SEMANTIC claim:

- §13.16 — replace with: `grep -E '(multi.{0,3}hop|continues past|hides intermediate.{0,20}filtered)' SPEC.md` returns ≥1 match in §3.1.3 or §1.1.7 context. The builder commits prose that explicitly answers the multi-hop question.
- §13.20 — add a sibling: `grep -E 'tunneling contract' SPEC.md` matches **inside §1.1.7** (so it's a falsification clause, not a stray reference). Use `grep -nE '^- \*\*§1\.1\.7' SPEC.md` then `awk` to extract the §1.1.7 paragraph, then sub-grep for `tunneling contract`.

This converts the sentinel from "phrase exists somewhere" to "phrase exists in the right structural context with the right semantic content."

---

### C6 — [SUBSTANTIVE] CONFIRMED — Sentinel §13.21 misses the most-likely drop-ID leak patterns

**Attack** (per prompt 6 + §17.7).

**Failure case.** SKETCH §17.7 itself surfaces the concern: *"is the grep pattern correct? Does this catch all drop-ID forms?"* — the SKETCH author then leaves this OPEN for QA. Let me run the attack.

The current pattern is `git diff HEAD SPEC.md | grep -E '^\+.*DROP_5|^\+.*drop-5'`. It catches:
- ✓ `DROP_5.2`
- ✓ `drop-5.2`
- ✓ `DROP_5`
- ✓ `drop-5_revision`

But it MISSES:
1. **Lowercase no-hyphen**: `drop_5` or `drop_5.2` — common typo / informal style. Pattern needs `drop_5` alternation.
2. **Bare numeric**: `(per 5.2)`, `(see 5.4)`, `as in 5.2`. Bare numeric is the most likely drop-ID-as-prose form when a builder is trying to be informal. Pattern needs `\b5\.[0-9]+\b` or similar.
3. **Workflow path leak**: `workflow/drops/DROP_5.2_*` (path references in prose). Same as #1 underlying — `workflow/drops/` substring in SPEC text is a drop-ID leak even if `DROP_5` is technically allowed by the regex via `DROP_5` already.
4. **5.X placeholder**: `5.X` (where SKETCH §1 uses this multiple times to refer to future sub-drops). If the builder copies SKETCH prose into SPEC, `5.X` lands as SPEC text. The regex does NOT match `5.X`.
5. **Sketch-ID itself**: the SKETCH §13.21 itself contains `DROP_5` (in references) — `git diff` against SKETCH-mention-counts in SPEC may add a `^+` line of SKETCH cross-reference that the pattern catches AS a positive (good) but doesn't catch the bare-numeric form when a builder transcribes informally.

Concrete repro: a builder writes in §3.1.3 expansion text: *"This rule lands in 5.2; the algorithm-registry coupling is per 5.6. See sub-drop 5.3 for re-review cadence shape."* — all three numerics pass the current sentinel.

**Mitigation.** §13.21 needs a broader pattern:

```
git diff HEAD SPEC.md | grep -E '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)'
```

with optional `--ignore-case`. Plus a separate sentinel for `5\.X` literal placeholders. Plus a positive-confirmation that the SPEC additions DO contain SPEC §-anchors (e.g. count `§3.1.3` matches in diff ≥1) so the diff isn't simply empty / silent.

---

### C7 — [NIT] CONFIRMED — Sentinel §13.14 phrase-match is too narrow; legitimate prose variations fail

**Attack** (per prompt 6).

**Failure case.** §13.14: `grep -E 'Empty allow.{0,20}empty deny.{0,30}unrestricted' SPEC.md` returns ≥1 match.

This requires the builder to use the LITERAL phrasing "Empty allow ... empty deny ... unrestricted" with specific spacing. Legitimate alternative phrasings the builder might commit:

- *"An unset allow-list combined with an unset deny-list means no filter applies (unrestricted)."* — fails (no `Empty allow`).
- *"When both kinds_allow and kinds_deny are empty, results are not kind-filtered."* — fails (`unrestricted` missing).
- *"Default (empty allow + empty deny): no filtering."* — passes literal `empty allow` and `empty deny` but possibly fails `unrestricted` if the prose ends after "no filtering."

This sentinel forces the builder into ONE phrase. NIT-severity because the workaround is just to commit to the literal phrase — but it does over-constrain.

**Mitigation.** Loosen §13.14 to verify the SEMANTIC rule via a less-rigid regex set:

```
grep -E '(empty (allow|deny)|unset (allow|deny))' SPEC.md  # >= 2 matches in §3.1.3
grep -E '(unrestricted|no .* filter|no kind .* filter)' SPEC.md  # >= 1 in §3.1.3
```

This converts a single brittle literal-phrase grep into a 2-grep semantic-coverage check. Same overall guarantee, more linguistic flexibility for the builder.

---

### C8 — [SUBSTANTIVE] CONFIRMED — Cross-sub-drop coupling for `file_write_mode`: 5.2 names it under capability_tier; design notes Part VII.7 says §1.1.3 + §3.1.3 dual-home

**Attack** (per prompt 7 + §2.1 + §5.2).

**Failure case.** SKETCH §2.1 explicitly defers algorithm-registry deep detail to 5.6 (clean fence). SKETCH §5.2 names `capability_tier.file_write_mode` as a 5.2-registered sub-axis. But design notes Part VII.7 (lines 502-508) reads:

> - **§1.1.3** — add `file_write_mode` as a tuple sub-axis (under `capability_tier`).
> - **§1.1.3** — name mode 3 as planned future axis.
> - **§3.1.3** — expand 5-axis tuple to N-axis-open with `file_write_mode`...

§1.1.3 (current SPEC, line 19) is the GDD-primitives invariant: *"`hylla.graph_edit.{add_node, add_edge, update_metadata, remove_edge}` + `hylla.shadow.{copy, delete, diff, merge}` are first-class MCP surfaces..."*. The Part VII.7 todo says BOTH §1.1.3 AND §3.1.3 should add `file_write_mode` text. Container PLAN.md sub-drop 5.4 line: *"SPEC §1.1.3 GDD primitives expansion (`file_write_mode` sub-axis; modes 1+2 in MVP; mode 3 named as planned future)"* — so 5.4 owns the §1.1.3 amendment.

The SKETCH §2.7 cross-sub-drop scope fence captures the symmetric case for `summary_policy` (5.1 has rules, 5.2 has tuple syntax). But for `file_write_mode`, the SKETCH does NOT articulate the analogous fence: **5.4 has the §1.1.3 GDD-primitives invariant amendment (with mode 1/2/3 named in the invariant text); 5.2 has the §3.1.3 tuple keypath.** Two SPEC sections, two sub-drops, no fence stated.

Falsification angle: a builder reading SKETCH §5.2 will write §3.1.3 prose like *"`capability_tier.file_write_mode` enum modes: `read-only-graph`, `shadow-metadata`, `hylla-applied` (future). Per Part VII.3."* — but a sibling 5.4 builder will later write §1.1.3 prose like *"GDD primitives include a `file_write_mode` axis with three modes per Part VII.3..."*. The two passages will either DUPLICATE Part VII.3's mode definitions or DRIFT (e.g. 5.2's table shows `hylla-applied`, 5.4's invariant text says `hylla-applied-with-tests` — both legal future names per Part VIII.4).

**Mitigation.** SKETCH §2.1 (boundary invariants) must add an explicit cross-sub-drop fence for `file_write_mode` matching the §2.7 fence pattern for `summary_policy`:

> §2.8 No `file_write_mode` mode-definition prose in 5.2. 5.2 registers the §3.1.3 table row with sub-axis name + type + default + a cross-reference to §1.1.3 (which 5.4 amends). The MODE DEFINITIONS (`read-only-graph` semantics, `shadow-metadata` semantics, `hylla-applied` deferred semantics) live in §1.1.3 (5.4's scope). 5.2 names the modes in the enum but does NOT redefine their semantics.

Plus a §13.X sentinel: SKETCH §5.2 should NOT redefine mode semantics in 5.2's diff. Verify: `git diff HEAD SPEC.md | grep -B1 -A3 'file_write_mode'` — the 5.2 surface should be a table row + cross-ref only; semantic prose belongs to 5.4. SKETCH §5.2 currently violates this (it CONTAINS the mode definitions inline in §5.2.1, §5.2.2, §5.2.3 — pre-empting 5.4's scope).

This is the analog of DROP_5.1's C3 (summary_policy keypath leakage); same pattern, different sub-axis.

---

### C9 — [SUBSTANTIVE] CONFIRMED — Cross-ref to §6.2 hierarchical resolution: SKETCH cites kinds that don't appear in SPEC §6.2 catalog

**Attack** (per prompt 9 + §4.2 Rule 3 + §14.5).

**Failure case.** SKETCH §4.2 Rule 3 (hierarchical kind resolution example):

> `kinds_allow=[Function]` includes `Method`, `StaticMethod`, `ClassMethod`, `Constructor`, `Destructor`, `Lambda`, `Closure`, `AnonymousFunction`, `Getter`, `Setter` (all is-a-Function per §6.2 kind-registry). `kinds_deny=[ResourceRelease]` excludes `Drop`, `Close`, `Unlock` (all sub-kinds of ResourceRelease).

Checked against SPEC §6.2 (the post-5.1 catalog):

- ✓ `Method`, `StaticMethod`, `ClassMethod`, `Constructor`, `Destructor`, `Lambda`, `Closure`, `AnonymousFunction`, `Getter`, `Setter` — ALL present in SPEC §6.2 Functions family (line 573).
- ✓ `ResourceRelease` — present in SPEC §6.2 Tier 2 (line 597 "Memory/resource family").
- ✗ **`Drop`, `Close`, `Unlock`** — these sub-kinds are NOT listed in SPEC §6.2. The §6.2 Tier 2 row reads: *"Memory/resource | `Allocation`, `ResourceAcquisition`, `ResourceRelease`"* — three kinds only. `Drop` / `Close` / `Unlock` are claimed as is-a-ResourceRelease sub-kinds but the SPEC catalog doesn't actually enumerate them.

SPEC §6.2 "Kind-hierarchy resolution" section (line 618-625) declares THREE MVP is-a relationships:
- `Method is-a Function`
- `MatchArm is-a Pattern`
- `Trait is-a Abstraction`

There is NO `Drop is-a ResourceRelease` claim. Per design notes I.3.4 (line 107-110):

> Kind queries resolve hierarchically. `kinds_allow=[Function]` matches `Function` AND all is-a-Function kinds (`Method`, `StaticMethod`, `Constructor`, etc.). `kinds_deny=[ResourceRelease]` denies `Drop` and `Close` and `Unlock` (all sub-kinds of ResourceRelease).

So the design notes DO list `Drop`/`Close`/`Unlock` as ResourceRelease sub-kinds, but DROP_5.1 did NOT absorb that hierarchy claim into SPEC §6.2. SPEC §6.2 names ResourceRelease as a single kind (no sub-kinds enumerated in the catalog or in the three MVP is-a relationships).

A builder writing 5.2's §3.1.3 expansion will lift SKETCH §4.2 Rule 3's example verbatim — committing a SPEC paragraph that claims `Drop`/`Close`/`Unlock` is-a ResourceRelease. Cross-spec attack: the SPEC §6.2 catalog does not back this claim — a future kind-registry implementer reading §3.1.3 will look up Drop in §6.2 and find no entry.

**Mitigation.** Two paths:

Option A (preferred): SKETCH §4.2 Rule 3 example should be revised to use ONLY the three MVP is-a relationships SPEC §6.2 actually declares. Concretely: change the deny example to *"`kinds_deny=[Abstraction]` excludes `Interface`, `Trait`, `Protocol`"* — matching the SPEC §6.2 declared MVP set. Keep `kinds_allow=[Function]` example as-is (that one IS declared in §6.2).

Option B: SKETCH §4.2 Rule 3 keeps the `Drop/Close/Unlock` example BUT flags it: *"The `Drop`/`Close`/`Unlock` sub-kinds are post-MVP enumeration; SPEC §6.2 currently declares only `ResourceRelease` as a parent without sub-kind enumeration. A later language-adapter drop (the Rust drop for `Drop`; the Go drop for `Close`; etc.) will register the is-a-ResourceRelease relationship in the kind-registry."*

Option A is cleaner — Rule 3's job is to illustrate hierarchical resolution; using a non-declared hierarchy weakens the example.

---

### C10 — [NIT] CONFIRMED — DROP_5.1 absorption pattern C4 (build-time slot recheck): SKETCH §9.4 implements C4 for §1.1.7 but NOT for the §1.1.X numbering of OTHER sub-drops

**Attack** (per prompt 11 + DROP_5.1 absorption patterns).

**Failure case.** DROP_5.1 absorbed pattern C4 (build-time slot recheck before authoring SPEC clauses). SKETCH §9.4 implements C4 for the §1.1.7 amendment: *"The builder MUST re-verify §1.1.7 exists at its current location in SPEC.md before authoring the amendment. Slot collision check: `grep -nE '^- \*\*§1\.1\.[0-9]+' SPEC.md` returns the full list of existing §1.1.X clauses."*

But 5.2's container PLAN.md also says (line 87-99):

> **§1.1.X invariant slot reservation (cross-sub-drop coordination)**
> Pre-reserved to prevent numbering collision across sequentially-landing sub-drops...
> §1.1.11 — LSP-required (5.1) ... §1.1.14 — Hylla never runs tests (5.4) ... §1.1.15 — Config canonical TOML (5.5).

5.2 itself does NOT add a NEW §1.1.X invariant per the SKETCH (it amends §1.1.7). So the slot-reservation table doesn't need a 5.2 entry. BUT: §16.1's open question contemplates "new §1.1.X slot instead" — if dev picks that path, 5.2 WILL add a §1.1.X invariant, and the SKETCH currently does NOT pre-reserve a slot or apply C4 to that case.

Specifically, if dev picks "new slot" (§16.1 alternative):
- 5.1 took §1.1.11 + §1.1.12 + §1.1.13.
- 5.2's hypothetical new slot would be §1.1.14.
- But container PLAN.md reserves §1.1.14 for 5.4 ("Hylla never runs tests").

This is a latent numbering collision. The SKETCH §9.4 only applies C4 to the §1.1.7-amendment path; it doesn't pre-reserve a §1.1.X slot for the alternative path or apply C4 to detect the collision.

NIT severity because the §14.2 LOCK + §16.1 recommendation steers toward §1.1.7 amendment, so the collision is unlikely to fire. But if dev flips to "new slot" at sketch-QA, the planner's Phase 1 will need to coordinate with 5.4's reserved slot.

**Mitigation.** SKETCH §16.1 should add an explicit slot-reservation contingency: *"If dev chooses new §1.1.X slot path: planner Phase 1 picks the next-available slot AFTER 5.1's §1.1.13 AND BEFORE 5.4's §1.1.14 — i.e. there is NO available slot in the current reservation; dev must also re-number 5.4 / 5.5 reservations to start at §1.1.15. C4 build-time slot recheck applies to BOTH paths (verify §1.1.7 exists; OR verify the new slot's number is still available)."*

---

## REFUTED attacks

### R1 — REFUTED — Empty-allow-list = unrestricted is the only viable default for the N-axis registry

**Attempted attack** (per prompt 2). Construct counterexamples where empty-list-means-empty-set (zero kinds allowed = read nothing) is the consumer's natural expectation.

**Refutation.** Examined three candidate "empty-means-empty" framings:

1. **Strict-allow agents** — a research-paper-only agent declares an explicit kinds_allow but accidentally commits an empty list. Under empty=unrestricted, the agent gets ALL kinds (over-access). Under empty=empty-set, the agent gets NOTHING.
   - **Counter-counter:** Under §5.2 join-validation fail-loud philosophy, an EMPTY kinds_allow declared explicitly (vs. unset) could be caught at validation time as a config error. The empty-vs-unset distinction is a config-language concern, not a default-semantic concern. The right default for UNSET stays empty=unrestricted; EMPTY-LITERAL can fail-loud independently.

2. **Backward-compat break** — existing §5.1 per-spawn-tuple consumers haven't set these sub-axes. If empty-list-means-empty-set were the default, every existing tuple would suddenly return zero results.
   - This is exactly the §14.3 LOCK rationale and it is correct: the empty-allow-unrestricted default is the ONLY backward-compatible choice.

3. **Cognitive-load argument** — "empty allow = unrestricted" reads counterintuitively to operators expecting "an empty allow-list literally allows nothing." But: this is the open-world default philosophy throughout firewall / RBAC / SQL-grant systems. Operators familiar with those domains expect "no restriction declared = no restriction enforced."

No CONCRETE counterexample where empty-means-empty-set is structurally preferred. §14.3 LOCK stands.

No counterexample constructed.

### R2 — REFUTED — Adding sub-axes is backward-compatible for existing 5-axis consumers

**Attempted attack** (per prompt 4). Find a case where an EXISTING 5-axis consumer breaks because a new sub-axis has a non-default value that changes effective tuple behavior.

**Refutation.** Every new sub-axis SKETCH §4-§7 introduces has a default that is THE PRE-EXISTING IMPLICIT BEHAVIOR:

- `kinds_allow = (all)` — pre-existing behavior was unrestricted; default preserves it.
- `kinds_deny = (none)` — pre-existing behavior was no deny; default preserves it.
- `language_allow = (all)` — same.
- `language_deny = (none)` — same.
- `file_write_mode = read-only-graph` — pre-existing default behavior was read-only-graph (per Part VII.3.1).
- `summary_lane = hybrid` — pre-existing default per Part VII.4.
- `summary_policy.token_floor = 50` — matches existing SPEC §1.2.4.1 from 5.1.
- `summary_policy.in_code_prose = skip` — matches existing SPEC §1.2.4.2 from 5.1.
- `algo_provenance_allowlist = []` — empty = trust all = backward-compatible.
- `confidence_threshold = 0.0` — accept all = backward-compatible.

A consumer that sets only `transport=stdio`, `tools_allow=[...]`, `scope_binding.artifact_ref=...` (5.1-shape) gets DEFAULT values for every new sub-axis, which equals pre-existing behavior. No break.

No counterexample constructed.

### R3 — REFUTED — YAGNI on the registered sub-axes — each has at least one consumer use case

**Attempted attack** (per prompt 8). Find a sub-axis that lacks a concrete consumer-tier use case.

**Refutation.** Walked the SKETCH §4-§7 sub-axes against design notes consumer narratives:

- `kinds_allow / kinds_deny / language_allow / language_deny` — Tillsyn research-agent + builder-agent + qa-agent use cases (design notes Part II + VII.1).
- `file_write_mode` — Tillsyn-style GDD flow (Part VII.1); modes 1 + 2 ship MVP.
- `summary_lane` — Tillsyn ingest-vs-spawn cost optimization (Part VII.4).
- `summary_policy.*` — DROP_5.1 absorbed these from Part I.2 use cases (research-paper vs code consumers).
- `review_cadence` — Part IV concept-extraction re-review cadence (consumer-configurable lane).
- `trust.algo_provenance_*` — Part IX.2.3 trust-tier filtering use case (consumer that only trusts human-curated edges).
- `trust.confidence_threshold` — Part IX.2.3 high-confidence-only consumer use case.
- `shadow.*` — already in §1.1.3; carry-forward.

The ONLY borderline case is `trust.algo_provenance_denylist` — empty default + denylist semantics largely overlap with `algo_provenance_allowlist=[everything-except-X]`. But Part IX.2.3 names denylist as a distinct primitive (explicit "block this experimental extractor"), and it's symmetric with `kinds_deny` / `language_deny` — keeping the symmetry is worth one sub-axis even if the use case overlaps with allowlist.

No CONFIRMED YAGNI. C4 above is a coverage gap (missing rule definition), not a YAGNI on the sub-axis itself.

No counterexample constructed.

### R4 — REFUTED — No-v2 audit clean

**Attempted attack** (per prompt 10). Scan SKETCH for `[Vv]2`, "version 2", "next-gen", "Hylla 2", "successor", "Mark II", "revision 2".

**Refutation.** Manual scan of the SKETCH text:
- The only `2` references in SKETCH are: drop IDs (`5.2`, `5.4`, etc.), section anchors (`§1.2.4`, `§14.2`, `§5.2`, etc.), and the `5-axis → N-axis` graduation framing. None of these match the no-v2 patterns.
- "successor" — does not appear.
- "next-gen" / "Mark II" / "revision 2" / "version 2" — do not appear.
- The drop IDs are SKETCH-internal only and per §10 cross-ref discipline NOT carried into SPEC additions. Sentinel §13.24 catches any `v2` leak in the diff.

The `.audit-allow.txt` entries (`GoReleaser v2`, `golangci-lint v2`, `Bubble Tea v2`, etc.) don't apply because SKETCH doesn't reference them.

No counterexample constructed.

---

## EXHAUSTED attacks (attempted, no counterexample found)

### E1 — EXHAUSTED — N-axis framing change in §14.13 doesn't fully reconcile residual "5-axis" SPEC text

SKETCH §14.13 LOCKs the section title shift to "N-axis per-spawn config tuple (open sub-axis registry)." SPEC.md currently has multiple "5-axis" references beyond §3.1.3 — e.g. SPEC §3.1.3 itself line 208: *"The 5-axis dynamic-config tuple per spawn"*, plus §5.1 line 412: *"5-axis dynamic-config tuple (per spawn)"*, plus §5.3 line 424: *"They are ORTHOGONAL TO the 5 capability classes named in §5.3"*.

§17.5 surfaces this as a sketch-QA prompt. The SKETCH §14.8 LOCK on "trust group is NEW" implicitly bumps the count to 6, and §14.13 commits to "N-axis" framing — but does NOT explicitly enumerate which other SPEC paragraphs need updating to drop "5-axis."

Tried to construct a CONCRETE counterexample: a sentence in current SPEC that becomes wrong after 5.2 lands. Found §5.1 line 412 *"5-axis dynamic-config tuple (per spawn)"* — but the surrounding §5.1 prose names the 5 axes and the table lists 5 rows. After 5.2 adds `trust` as a 6th group, §5.1's table becomes incomplete; updating §5.1 too is required for coherence.

This is structurally a coverage-gap concern but the SKETCH §17.5 PROMPT to sketch-QA already asks the planner to handle it. Not constructive to repeat as a CONFIRMED counterexample — it's already a tracked open question.

If the planner Phase 1 omits the §5.1 table update, build-QA falsification at that stage catches it. No SKETCH-level fix beyond §17.5 is needed; the sketch already flags this for planner attention.

Cannot promote to CONFIRMED without observing the omission in a planner draft. EXHAUSTED.

### E2 — EXHAUSTED — `trust` as 6th top-level group vs. design-notes structural framing as "5 + trust"

§14.8 LOCKs trust as a new 6th group. Design notes Part XIII (line 822-848) presents the sub-axis registry as ONE table — the top-level groupings are visible by the dotted-key prefix (`scope_binding.*`, `capability_tier.*`, `trust.*`, `shadow.*`) but the design notes do NOT explicitly enumerate "5 vs 6 vs N." The framing as "6 top-level groups" is a SKETCH-author choice.

Attempted to construct a counterexample: an alternative framing where trust sub-axes go UNDER `capability_tier` instead (e.g. `capability_tier.algo_provenance_allowlist`) — keeping 5 top-level groups. This is structurally defensible: trust IS about what an agent can do with edge data, which is capability-tier-shaped.

BUT: this is a stylistic choice between two valid framings, not a counterexample. Design notes don't pick. Either landing is defensible. §16.X dev question could add this if dev cares; otherwise EXHAUSTED.

---

## Verdict
- **Status:** pass
- **Rationale:** SKETCH faithfully absorbs design notes Parts II, VII, IX, X, XIII and stays within the 5.2-vs-5.1/5.3/5.4/5.5/5.6 scope fences. 10 CONFIRMED counterexamples identify text-level issues a builder absorbing the SKETCH would replicate; each has a concrete mitigation that does NOT require restructuring 5.2. The two highest-leverage findings (C1 — §1.1.7-vs-new-slot framing tendentious; C2 — deny-wins-silently silent-shadow-bug) are LOAD-BEARING dev questions the SKETCH currently understates as open questions; everything else is fix-in-drop nit-or-substantive prose-level refinements.
- **NITs (fix-in-drop default):** 2 (C7, C10)
- **Substantive findings (dev discussion):** 8 (C1, C2, C3, C4, C5, C6, C8, C9)

Recommended path: dev signs off on C1 + C2 (§16.1 + §16.2 require explicit dev calls; cannot land as planner-Phase-1 unilateral choices) and on C3 (artifact_allow vs artifact_ref + version row coverage) before planner Phase 1. C4 (doc_files rule absorption), C8 (file_write_mode cross-sub-drop fence), and C9 (Drop/Close/Unlock not in §6.2) absorb as SKETCH §14 LOCK refinements at the planner's Phase 1 entry. C5 + C6 + C7 (sentinel hardening) become planner-Phase-1 brief notes.

---

## Hylla Feedback

N/A — sketch-QA on a markdown-only drop touched only non-Go files (SKETCH.md, PLAN.md, SPEC.md, POLYGLOT_GDD_DESIGN_NOTES.md, WORKFLOW.md, CLAUDE.md, AGENT_CASCADE_DESIGN.md, `.audit-allow.txt`, DROP_5.1 SKETCH_QA_FALSIFICATION.md). Hylla is Go-only today; the review needed no Hylla MCP queries. No fallback misses to record.
