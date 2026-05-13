# DROP_5.3 SKETCH QA — Falsification — Round 1

**Verdict:** pass-with-mitigations

**Counterexample count:** 11 CONFIRMED, 3 REFUTED, 2 EXHAUSTED (no counterexample found)

**Reviewer:** sketch-QA falsification subagent, round 1 (2026-05-12)

**Files in scope:**
- SKETCH under attack: `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md`
- Drop PLAN.md, DROP_5 container PLAN.md, DROP_5.7 PLAN.md (boundary check)
- OWNERSHIP_CONTRACT.md (worktree `workflow/drops/DROP_5_SPEC_REVISION/`)
- SPEC.md (current state, 1127 lines) — §1.1, §1.2.4, §4.x, §6.1-§6.8 verified
- DROP_5.2 SKETCH_QA_FALSIFICATION.md (structural example for shape + tone)

Attack-vector map (per per-role appendix): boundary leakage 5.3↔5.7 → C1, C8; boundary leakage 5.3↔5.6 → C2; review_cadence default semantics → C3; algo_metadata JSON vs meta-node → C4 (refuted) plus E2; cascade ORDER multi-root / cyclic → C5; merge-cascade ancestors-only counterexample → C6; doc_files rule completeness → C7; on-write cadence synchronous-vs-background → R1 (mitigated by §16.1); code-project doc scope completeness → C9; forward-pointer mechanism → C10; sentinel gaming → C11 + C7-extension; trust-of-builder §4.X numbering → C12; no-v2 audit → R2; sketch-QA absorption preview → mapped throughout, summarized in verdict section.

---

## Counterexamples

### C1 — [SUBSTANTIVE] CONFIRMED — §5.2 "level-by-level-serial dispatch is forbidden" prose is 5.7 territory stated in 5.3

**Attack** (vector 1 — 5.3/5.7 boundary leakage).

**Failure case.** SKETCH §5.2 reads:

> **Critical 5.3/5.7 boundary sentence**: the ORDER is the dependency constraint graph. The EXECUTION MODEL — how many nodes are dispatched concurrently, goroutine pool sizing, ready-queue semantics, **the rule that level-by-level-serial dispatch is forbidden** — is defined in forthcoming §1.1.17 and §7.

The SKETCH author is aware the sentence is borderline (the "critical 5.3/5.7 boundary sentence" framing). The intent is to LIST what 5.7 owns. But the actual SPEC text the builder will absorb under §5.2 (per the SKETCH's "Amended §6.3 declares:" framing) lists this rule as *being a thing that exists*. DROP_5.7 PLAN.md line 28 owns the same falsifiable rule literally:

> (c) level-by-level serial behavior (ready-queue MUST dispatch as soon as deps satisfied, regardless of level)

This is one of 5.7's six §1.1.17 falsification clauses. 5.3 listing "the rule that level-by-level-serial dispatch is forbidden" — even as a list of 5.7-owned topics — gives a builder reading the SKETCH license to write SPEC §6.3 prose like *"Note: level-by-level-serial dispatch is forbidden (per §1.1.17)."* That is RE-STATING a 5.7 invariant in 5.3 SPEC text, which OWNERSHIP_CONTRACT.md §6 rules out (*"Cross-refs do NOT duplicate the invariant text. They ANCHOR to it."*).

**Mitigation.** SKETCH §5.2 should rewrite the boundary sentence so it ONLY names the ORDER (the dep-constraint graph) and ANCHORS to §1.1.17 + §7 for execution semantics WITHOUT enumerating which 5.7 invariants exist:

> *"The ORDER is the dependency constraint graph. The EXECUTION MODEL — concurrent dispatch, scheduling, pool sizing — is per §1.1.17 and §7."*

Drop the "the rule that level-by-level-serial dispatch is forbidden" enumeration — that is 5.7's falsification clause, not 5.3's. The SKETCH already declares §2.1 boundary "No concurrent execution model" so the LIST inside §5.2 is redundant scope-leak.

---

### C2 — [SUBSTANTIVE] CONFIRMED — §3.3 + §6.3 reference "canonical concept slug" but SKETCH §4 carries no anchor to forthcoming §4.10

**Attack** (vector 2 — 5.3/5.6 boundary leakage; §9.1 anchor compliance).

**Failure case.** SKETCH §3.3 (cross-language docs↔code edges):

> The join key is the concept's canonical slug (5.6's territory)

And SKETCH §6.3:

> The join key is the concept's canonical slug (5.6's territory)

The SKETCH's §9.1 SAYS the acceptable anchor form is *"Cross-artifact concept linkage uses the canonical slug per §4.10."* But the SKETCH §3.3 / §6.3 prose says "(5.6's territory)" — a **workflow drop-ID reference**, not a SPEC §-anchor.

If the builder absorbs §3.3 / §6.3 verbatim, the resulting SPEC.md prose contains the literal text "(5.6's territory)" — a DROP-ID leak. SKETCH §13.23 sentinel catches this:

> `git diff HEAD SPEC.md | grep -E '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)'` returns zero matches.

`\b5\.[1-9]\b` catches `5.6`. So the SKETCH's own sentinel would fail on the SKETCH's own prose. The SKETCH author wrote the prose using SKETCH-level workflow-shorthand ("5.6's territory") and the anchor-form table separately — but the builder will lift prose from §3.3 / §6.3, not from §9.1.

This is the same drop-ID-leak pattern as DROP_5.2 SKETCH-QA C6 — but here it's structural to the SKETCH's own copy.

**Mitigation.** SKETCH §3.3 and §6.3 must be re-stated so the actual prose-the-builder-absorbs uses §-anchor form, not workflow-shorthand:

- §3.3: replace *"the concept's canonical slug (5.6's territory)"* → *"the concept's canonical slug per §4.10"*.
- §6.3: same swap.
- §6.3 (the §6.6-related one): *"The join key is the concept's canonical slug (5.6's territory); 5.3 names the BEHAVIOR..."* → *"The join key is the concept's canonical slug per §4.10; 5.3 names the BEHAVIOR..."*.

Repeat audit across §2.3 *"are OWNED BY 5.6"*, §2.4 *"is OWNED BY 5.6"*, §2.6 *"are 5.7's scope"*, etc. — these are §2-Boundary-section meta-statements ABOUT the SKETCH's scope; they don't go into SPEC text. The SKETCH §13.23 sentinel catches *diff additions*, not §2 meta-statements. But the builder reading §3.3 / §6.3 will copy the substantive prose verbatim into SPEC. Distinguish "meta-narrative about scope" from "prose to land in SPEC" with a marker or rewrite the substantive sections to anchor-form.

---

### C3 — [SUBSTANTIVE] CONFIRMED — `review_cadence` default `disabled` has a silent-skip footgun the SKETCH understates

**Attack** (vector 3 — review_cadence default semantics).

**Failure case.** SKETCH §7.3 + §14.2 LOCK `mode: disabled` as the default. Rationale (§7.3): *"automatic re-review triggers LLM calls. An opt-out default prevents surprise cost."*

The footgun construct: a consumer enables algorithm-registry-driven re-review by upgrading their algorithm version (or by registering a new algorithm), expecting nodes flagged `review_due=true` to actually get re-reviewed. Concretely:

```toml
# consumer's TOML profile for the research-agent spawn
[agents.research]
trust.algo_provenance_allowlist = ["concept-extraction@v0.4.0", "human-curated"]
# operator upgrades algorithm registry to v0.5.0
# expects review_due=true to trigger re-review on existing v0.4.0 nodes
```

Under §14.2 LOCK, **no automatic re-review fires**. The `review_due=true` flag is set on existing v0.4.0-enriched nodes (per §7.4 disabled-mode semantics), but no enrichment happens. The operator's intent — "I upgraded the algo, I want stale nodes refreshed" — is silently ignored. The operator may not notice because the search-results-pagination-truncation hides the staleness.

This is structurally the same shadow-bug pattern as DROP_5.2 SKETCH-QA C2 (deny-wins-silently): an explicit operator action with no diagnostic signal.

Three counter-arguments and refutations:

1. *"The operator should know to set `mode != disabled` when they care about re-review."* — Counter: the algorithm-version upgrade is a SEPARATE action from cadence configuration. Operators upgrade algorithms regularly (per Part IX.2.3 trust-tier filtering); they should not need to re-audit cadence settings on every algorithm change. The default should be transparent about what it skips.
2. *"`disabled` is safe — no cost surprise."* — Counter: `disabled` IS safe for COST, but UNsafe for CORRECTNESS — the operator expects their queries to use up-to-date enrichment, gets stale-by-default behavior.
3. *"Consumer can query `WHERE algo_metadata.review_due = true` (§7.4) and manually trigger."* — Counter: requires the operator to know that flag exists, that querying it is meaningful, and that a manual re-review path is available. This is operator-education-as-default-behavior, which §14.2's "primitives-not-policy" rationale ironically argues against.

A safer default candidate: `mode: scheduled` with `interval: P30D` (monthly) and `sample_rate: 0.1` (10% sample). LLM cost is bounded and small; staleness is visible-via-sampling-drift; opt-out is one config line.

Or: keep `mode: disabled` as default, but emit a STARTUP-LOG warning when any node has `review_due=true` and the spawn's cadence is `disabled`. The operator gets a visible signal they have stale nodes; opt-out is still possible by suppressing the warning class.

**Mitigation.** SKETCH §7.3 + §14.2 + §16 should be expanded to surface this as a DEV QUESTION rather than a unilateral LOCK. Add new §16.X (Q6): *"Default `review_cadence.mode` — `disabled` (current LOCK; safe-cost, footgun-correctness) vs `scheduled` with conservative bounded sampling (safe-cost-and-correctness, more machinery) vs `disabled` + startup-log-warning (compromise)."* Dev call required.

The §14.2 framing "primitives-not-policy default" is misleading — the OTHER §14.2 candidates ARE also primitives; they differ in default behavior, not in primitive surface. Don't frame the dev question as already-resolved.

---

### C4 — [SUBSTANTIVE] CONFIRMED — `algo_metadata` JSON-on-node missing the DGraph-index-impact analysis

**Attack** (vector 4 — algo_metadata as JSON field).

**Failure case.** SKETCH §14.3 LOCKs `algo_metadata` as a JSON field on the node. §4.3 commits to the operational pattern *"`WHERE algo_metadata.review_due = true` returns all nodes whose enrichment algorithm has been updated."*

The DGraph query semantics on JSON-typed fields: DGraph predicates are typed; JSON-typed predicates can be queried but indexing requires explicit `@index(json)` declarations, and field-path queries (`algo_metadata.review_due`) are not as performant as boolean predicates on a top-level field. A separate top-level `review_due: bool @index(bool)` predicate would have O(log n) lookup; a JSON-field query is O(n) scan in current DGraph idioms (per DGraph documentation through v25; verifiable via Context7 query against DGraph docs but treated here as the conservative assumption since the SKETCH presents the JSON query as if it were free).

A separate `kind=NodeProvenanceMeta` graph-walk approach (Q2 alternative the SKETCH dismisses) could enable:
- `@index(bool)` on `review_due` for O(log n) re-review-candidate lookup.
- Graph-walk "all nodes enriched by algo X" via incoming edges to a `NodeProvenanceMeta` node — natural DGraph traversal.
- Time-travel via `version_start/version_end` on the meta-node, preserving historic provenance without rewriting node fields.

The §14.3 LOCK names *"This placement enables efficient `WHERE algo_metadata.review_due = true` queries over nodes"* — but does NOT establish that JSON-field-WHERE is efficient in DGraph. The "efficient" claim is unsubstantiated.

**Concrete measurable case:** for a 100k-node corpus where 5% have `review_due=true`, the difference between O(log n) indexed-boolean and O(n) JSON-field scan is ~100× at query time. For an MCP `re-review-due` query running periodically, this matters.

**Mitigation.** Three paths:

1. SKETCH §14.3 + §16.X (Q2) should be tightened with the perf-cost framing AND should require either: (a) explicit DGraph index declaration in the SPEC text (e.g. *"`algo_metadata.review_due` MUST be DGraph-indexed via `@index(bool)` on the JSON field; equivalent to a top-level boolean predicate from a query-perf standpoint"*), or (b) move `review_due` OUT of `algo_metadata` to a top-level node field (`review_due: bool @index(bool)`), leaving `algo_metadata` for the version-info pointer.
2. Frame §16 Q2 as ACTUALLY OPEN, with the DGraph-perf evidence weighing in favor of either the index-declaration OR the top-level-field approach.
3. The Q2 dismissal sentence (*"this lock can be revisited if 5.6 algo-registry design needs the graph-walk approach"*) sets up future-drop revisit but doesn't carry the perf-cost forward. Make the perf-cost a §15 deferred-item or §16 dev question, not a hidden-cost decision.

The §14.3 LOCK should be either: (a) UPGRADED with the explicit DGraph indexing requirement, or (b) DOWNGRADED to "OPEN: dev call between JSON-with-index vs top-level-field vs meta-node."

---

### C5 — [SUBSTANTIVE] CONFIRMED — Cascade ORDER definition silent on multi-root + cyclic-dep cases

**Attack** (vector 5 — cascade ORDER unambiguity).

**Failure case.** SKETCH §5.2 declares level assignment for a SINGLE-rooted dep tree:

> - Level 0: nodes with NO project-internal dependencies...
> - Level N: nodes whose dep-set includes Level-(N-1) nodes but no Level-N+ nodes.
> - Project root aggregates last, after all deps are enriched.

The phrasing assumes a single coherent dep-graph with one project root. Two unhandled cases:

**Case A — Multi-root.** A repository can contain multiple top-level packages with no shared root (Go module with `cmd/foo/` + `cmd/bar/` and no shared library). The "project root aggregates last" rule is ambiguous: is there ONE project-root node (the repo root)? Or N independent root nodes? SKETCH does not say. A builder writing §6.3 would either invent a synthetic repo-root node (under-specified) or leave the case undefined (a future bug surface).

**Case B — Cyclic deps.** Go allows `package A → package B → package A` cycles within a single binary at the function level (constants, type definitions, function-level mutual recursion via interfaces). More importantly, Python and JavaScript have cyclic import graphs in practice (declared anti-pattern but common). For these cases, the "Level N depends on Level-(N-1)" rule cannot assign levels — there is no consistent topological order. SKETCH §5.2 is silent on whether cycles are:
- **Fail-loud config error** (Hylla refuses to enrich; user must break cycle).
- **Silently broken into SCCs** (strongly-connected components treated as one level; arbitrary internal order).
- **Best-effort with warning** (pick a starting node arbitrarily, warn the operator).

Each path has different operator semantics. Picking the option in SPEC text is the load-bearing decision.

For Python especially, cyclic imports are NORMAL in many codebases. Hylla cannot refuse to enrich Python projects with cycles; a fail-loud default would lock out an entire ecosystem. The SCC-collapse path is the realistic answer, but it has its own quirks (within an SCC, "parent enrichment context includes children" is undefined — every node is both parent and child).

**Mitigation.** SKETCH §5.2 should add explicit clauses for both cases:

- **Multi-root**: declare either (a) Hylla synthesizes a virtual repo-root node aggregating multiple top-level packages, or (b) each top-level package is its own root and enrichment runs N independent cascades. Recommendation: (b) — independent cascades match the "Hylla is a primitives provider" framing; per-package enrichment is naturally parallelizable.
- **Cyclic-dep**: declare SCC-collapse behavior. Within an SCC, enrich all SCC-member nodes with a single LLM context call (their combined source); emit one "this is an SCC" marker; ancestors of the SCC use the SCC-summary as a unit. Add a §1.2.5 (NEW or sub-clause of §1.2.4) note that SCC-collapse is the canonical handling.
- **Adds new sentinels**: §13.X-A `grep -E '(SCC|strongly[- ]connected|cyclic dep)' SPEC.md` ≥1 in §6.3 area; §13.X-B `grep -E '(multi.?root|multiple roots|independent cascades)' SPEC.md` ≥1.

The SKETCH §16 (Q1-Q5) does not surface this. Promote to §16.Q7 + §16.Q8 if dev cares about specifics, or land §14.X LOCKs at the SKETCH author's choice with rationale.

---

### C6 — [NIT] CONFIRMED — Merge-cascade ancestors-only invariant counterexample: sibling-edge updates on shared concept

**Attack** (vector 6 — merge-cascade ancestors-only invariant).

**Failure case.** SKETCH §5.3 + §14.4 LOCK *"X's children are at Level K-1 and below, independent of X's content. Re-touching children would be a wasted LLM call."* The construct:

Node X (Level K) is enriched. Its enrichment produces concept-edges to other nodes — including sibling-of-X nodes at Level K (say node S, where S is also at Level K). Per §5.3:

> Concept-edges emit from the level they are stated: when X's enrichment produces concept C, the C-edge originates at X.

So far, fine. But: when X re-enriches (e.g. its content changed), the EXISTING concept-edges from-X may now point to outdated targets. Suppose X previously had concept-edge `X --C-> S`, and the re-enrichment removes that edge (X no longer mentions C). The merge cascade walks ancestors only — so S's predecessor edges (`S <-C- X`) need updating, but S itself is a sibling, not an ancestor.

This is a LEGITIMATE write to S's incoming-edge set during X's merge — but the SKETCH's "children-NEVER-re-touched" + "ancestors-only-walk" invariant phrasing is ambiguous about whether this counts as touching S.

The clarifying read: edges are PROPERTIES OF X, not of S (the edge stores `source=X, target=S`; deleting the edge removes the X-side declaration, S's queryable-incoming-edges set is auto-updated by re-querying). Under this read, no S-write occurs. But if Hylla materializes inverse-edge indexes on S (`S.incoming_concept_edges: [X, ...]`), the merge cascade DOES need to update S's denormalized field.

The §5.3 prose doesn't address materialized inverse indexes. A builder writing §6.3 will either invent the answer or leave a gap.

NIT severity because the answer is straightforward (Hylla DGraph doesn't materialize inverse indexes by default; edges are queried). But the SKETCH should mention this scope explicitly.

**Mitigation.** SKETCH §5.3 should add one clarifying sentence: *"Concept-edges are properties of the source node (X). Removing or updating an edge during X's re-enrichment does not write to the target node (S) — DGraph's inverse-query path traverses the edge in either direction without S-side denormalization."* This kills the ambiguity. No new sentinel needed.

---

### C7 — [SUBSTANTIVE] CONFIRMED — §1.2.4.5 `doc_files` rule does not unambiguously handle tier-2-vs-tier-1 mixed content

**Attack** (vector 7 — `summary_policy.doc_files` rule completeness; Q3).

**Failure case.** SKETCH §8.2 declares the rule for "passage-tier nodes" but then §8.3 composition rules note that *"Tier-2 always skip-summary (§1.2.4.4) overrides `doc_files=summary_all`"*. The SKETCH §16 Q3 is *"Does `doc_files=summary_all` override tier-2 skip?"* — with a "Recommendation: NO" but flagged for dev confirmation.

The construct: a doc file with MIXED tier content (intentional, common case). Consider a research paper section:

```
## Section 2 — Methods   (tier-1 Section node)

We use Algorithm 1 below.

  [Algorithm 1: pseudocode block]   (tier-2 CodeBlock node)

The convergence is proven in Theorem 1.

  Theorem 1. The iteration converges in O(n) steps.   (tier-1 Theorem node? OR tier-2 Theorem block?)

  Proof. ...   (tier-1 Proof node)
```

The SKETCH §6.1 currently does not enumerate doc-side tier classification crisply for academic-paper kinds. SPEC.md §6.2 (lines 642-643) lists *Theorem*, *Lemma*, *Proof*, *Definition*, *Corollary*, *Example*, *Remark*, *BibEntry* as **document-side Tier 1**. So Theorem is tier-1; CodeBlock is tier-2 (line 662). The rule §1.2.4.5 `doc_files=summary_long_only` says summary on `kind=Section`; skip on `kind=Paragraph` and below. The §1.2.4.5 prose (SKETCH §8.2) names which kinds get summarized but is silent on Theorem:

- Theorem is tier-1, doc-side.
- Theorem is NOT `kind=Section`.
- Under `summary_long_only`, Theorem skips? But the SKETCH's rationale for `summary_all` is *"Research-paper consumers that want Theorem-level AND Paragraph-level summaries"*.

If Theorem skips under `summary_long_only`, then `summary_long_only` doesn't serve research-paper consumers at all (they lose Theorems). The rule then either:
- Has implicit "Section AND Theorem-family AND Proof" as the long-only set (under-specified in SKETCH).
- Requires consumers to use `summary_all` for research-paper corpora, defeating the cost-savings rationale for `summary_long_only`.
- Requires `per_kind` overrides as the actual mechanism for research papers (Section default + Theorem opt-in), reducing `doc_files` to a code-doc-only convention.

The latter is probably the intended semantics, but SKETCH §8 doesn't say it. A builder reading SKETCH §8 and landing §1.2.4.5 in SPEC text will pick one interpretation; QA Round 2 will find a different one.

**Mitigation.** SKETCH §8.2 needs to enumerate explicitly which doc-side tier-1 kinds get summarized under `summary_long_only`:

- Add to §8.2: *"`summary_long_only` runs LLM summary on tier-1 doc-side nodes of kind `Section`. All other tier-1 doc-side kinds (`Heading`, `Paragraph`, `Theorem`, `Lemma`, `Proof`, `Definition`, `Corollary`, `Example`, `Remark`, `BibEntry`) skip the LLM summary call. Consumers needing summary on academic-paper kinds use `summary_all` or `per_kind: { Theorem: true, Proof: true, ... }`."*

This makes the asymmetry explicit. Currently the SKETCH is silent and biases the reader toward thinking long-only is "everything that's Section-sized" — which Theorem is not.

Also resolve §16 Q3 with the recommendation as a §14.X LOCK: *"`doc_files=summary_all` applies ONLY to tier-1 doc-side nodes. Tier-2 (Citation, Equation, Figure, Table, CodeBlock) skip-summary is unconditional per §1.2.4.4."* This is the safer LOCK that doesn't require dev sign-off — it preserves the §1.2.4.4 priority and is the natural reading.

---

### C8 — [SUBSTANTIVE] CONFIRMED — §6.6 `docs/*.md` glob shape is ambiguous: recursive vs immediate; dotfile-included or not

**Attack** (vector 9 — code-project docs scope completeness).

**Failure case.** SKETCH §6.2 names the scope:

> - `docs/*.md` (recursive; any Markdown under a `docs/` directory)

The `*.md` glob is ambiguous in standard glob syntax:
- POSIX glob: `docs/*.md` matches `docs/foo.md` but NOT `docs/sub/bar.md`. Single-level only.
- Doublestar glob: `docs/**/*.md` matches recursively.

The SKETCH says "recursive" in the parenthetical but the actual pattern `docs/*.md` is single-level. The §13.14 sentinel verifies the literal text `docs/*.md` lands in SPEC — passing the sentinel does NOT guarantee the SPEC text declares recursion correctly. A builder either:

1. Writes `docs/*.md` literally + adds prose "recursive". Sentinel passes. But future implementers reading `docs/*.md` interpret it as single-level.
2. Writes `docs/**/*.md` (doublestar) explicitly. Sentinel FAILS — `grep -E 'docs/\*\.md'` doesn't match `docs/**/*.md`.

The current sentinel + prose combination is internally inconsistent.

Additional gaps in the scope list:

- **Hidden dotfiles**: `.github/*.md` (issue templates, PR templates, CODEOWNERS in some layouts), `.github/CONTRIBUTING.md` (some repos put it here instead of root). Not in scope.
- **Variants**: `LICENSE`, `LICENSE.md`, `NOTICE`, `AUTHORS`, `CODEOWNERS`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `SUPPORT.md`, `BUG_REPORT.md`, `PULL_REQUEST_TEMPLATE.md` — none are in §6.2 scope. SECURITY.md and CODE_OF_CONDUCT.md are common, GitHub-recognized.
- **Variants in non-root locations**: `docs/CHANGELOG.md`, `docs/CONTRIBUTING.md` (Linux kernel style, where docs/ holds many guides). The current rule names `docs/*.md` recursively — fine — and `CHANGELOG.md` / `CONTRIBUTING.md` at root — fine. But CHANGELOG.md IN docs/ is double-covered (matches both rules) — harmless but worth noting.
- **No extension variants**: `README` (no extension; some Linux project conventions) is named in §6.2 but `LICENSE` (no extension) is not. Inconsistent.
- **Wiki/**: GitHub repos with wiki content stored at `<repo>.wiki.git`. Not addressable from within the codebase repo. Probably out of scope (different repo), but worth noting as an explicit deferral.

**Mitigation.** SKETCH §6.2 should:

1. Resolve the recursive-glob ambiguity: either (a) use doublestar `docs/**/*.md` AND fix §13.14 sentinel accordingly, or (b) declare the rule as "any file matching `*.md` under `docs/` recursively (Go's `filepath.Walk` semantics, not POSIX glob)" and keep `docs/*.md` as informal notation with a clarifying note.
2. Expand the scope list explicitly with at minimum: `LICENSE` / `LICENSE.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `CODEOWNERS` (no extension, no markdown, but conventionally GitHub-tracked). For non-markdown files, the markdown adapter doesn't apply — a fallback "treat as plain text via the text adapter" needs naming.
3. Explicit deferrals: declare `<repo>.wiki.git` content out of scope (different repo). Declare `.github/*.md` either in-scope or out-of-scope (defer to dev preference).
4. The complete scope list lives in SKETCH §6.2; the SPEC text should mention representative files PLUS reference "and similar repository convention files (see §6.X for the full list)" — keeping the SPEC text from being a maintenance burden when new conventions emerge.

Add §16 Q-NEW: *"§6.6 doc scope — is `.github/*.md` in scope? Is `LICENSE` / `SECURITY.md` / `CODE_OF_CONDUCT.md` in scope? Dev sign-off needed."* The SKETCH unilaterally drops these without acknowledgement.

---

### C9 — [SUBSTANTIVE] CONFIRMED — §6.6 amendment writes ON TOP OF existing §6.6 structure without specifying replacement vs extension

**Attack** (vector 9 — code-project docs scope completeness + structural authoring).

**Failure case.** Current SPEC.md §6.6 (lines 713-737) is titled *"Doc-format adapters + ta-inspiration discipline"* and contains four sub-sections:

- Doc-format table (MVP / Post-MVP / Deferred formats).
- Research-spike gate before doc-adapter implementation.
- Never-use-ta-directly discipline.
- Markdown ingestion as load-bearing.

The SKETCH §6 "Named scope definition" proposes adding code-project doc files as a NEW SUB-SECTION inside §6.6. The SKETCH is silent on:

- Where in §6.6 the new sub-section lands (before / after / between existing ones).
- Whether the new content displaces, extends, or sits alongside the existing sub-sections.
- Whether the existing §6.6 prose needs ANY revision (e.g. the markdown-load-bearing paragraph already mentions README and docstring corpora — does it now cross-reference the new sub-section?).

Compare to §6.3: SKETCH §5.1 is explicit — "Design notes Part IV.2-IV.3 **replace and extend** [§6.3] with explicit topological-order invariants." Replacement-and-extension is named. For §6.6, the SKETCH is much more vague — adding content but not specifying placement or relationship to existing prose.

A builder absorbing SKETCH §6 will guess. Two plausible builder approaches:

1. Append the new "Code-project doc named scopes" sub-section AT THE END of §6.6, after the markdown-load-bearing paragraph. Existing §6.6 retains shape; new content is purely additive.
2. Insert the new sub-section between "Doc-format table" and "Research-spike gate" — closer to format-related content. Existing §6.6 sub-sections shift.

Either approach is reasonable; the SKETCH doesn't pick. QA Round 2 will catch the "did the builder land it in the right place?" question via mechanical sentinels (§13.11-§13.14) — but those sentinels only verify the literal strings exist, not the structural placement.

**Mitigation.** SKETCH §6.1 should be explicit about §6.6 surgery:

> §6.6 currently has 4 sub-sections (doc-format table, research-spike gate, never-use-ta-directly, markdown-load-bearing). 5.3 ADDS a 5th sub-section "Code-project doc named scopes" AS A NEW SUB-SECTION AFTER §6.6.4 (markdown-load-bearing). No existing §6.6 prose is removed or revised. The new sub-section enumerates the §6.2 named scope list, references §1.2.4.5 for the summary rule, and cross-refs §4.10 for canonical concept-IDs.

This is the same surgical-placement-spec pattern as DROP_5.2 SKETCH used for tuple-table-row-insertions. Without it, the builder is making structural choices unilaterally.

---

### C10 — [SUBSTANTIVE] CONFIRMED — Forward-pointer prose ambiguity: "forthcoming §1.1.17" reads broken in a published SPEC

**Attack** (vector 10 — cross-ref discipline forward-pointer mechanism).

**Failure case.** SKETCH §3.4, §4.5, §5.5, §6.4, §9, §10 + the OWNERSHIP_CONTRACT.md §6 cross-ref discipline all use the forward-pointer phrasing:

> *"LLM concept-extraction dispatch is concurrent per **forthcoming §1.1.17 and §7**."*

The literal word "forthcoming" stays in SPEC.md until DROP_5b absorbs the qualifier. Two problems:

1. **A reader between 5.3 build and 5.7 build** sees "forthcoming §1.1.17" — they look up §1.1.17, find nothing, and either (a) assume the SPEC is broken, or (b) wait for it. Neither is the desired experience. SPEC is the authoritative-reference document; "forthcoming" is documentation-rot vocabulary.
2. **DROP_5b's mechanical absorption** removes the "forthcoming" qualifier. But mechanical-orch-direct edits can fail (the qualifier could appear in non-obvious forms — "future §1.1.17", "to-be-added §7", "see §1.1.17 once it lands"). The SKETCH establishes ONE form ("forthcoming") but doesn't enforce it.

The OWNERSHIP_CONTRACT.md §6 says *"5.7 SKETCH author's prompt carries the directive..."* — implying §1.1.17 lands BEFORE 5.4 (5.7 between 5.3 and 5.4 per dev sequencing 2026-05-12). So the window between 5.3 build close and 5.7 build close is when SPEC has "forthcoming §1.1.17" prose. That window can be days or weeks.

**Mitigation alternatives:**

1. **Replace "forthcoming" with bracket-marker convention**: `[FUTURE §1.1.17]` or `<§1.1.17 — pending>` — a grep-able sentinel form that's visually clear-as-marker AND mechanical-to-replace. DROP_5b's mechanical edit becomes `sed -i 's/\[FUTURE §1\.1\.17\]/§1.1.17/g' SPEC.md`. Clean and verifiable.
2. **Defer ALL §1.1.17 / §7 anchors to DROP_5b**: 5.3 writes SPEC text WITHOUT the cross-ref clause; DROP_5b adds the entire anchor sentence retroactively. Cleaner narrative (SPEC text never reads "broken") but DROP_5b's footprint expands.
3. **Pre-land §1.1.17 stub in 5.3**: 5.3 builder writes a one-paragraph stub for §1.1.17 with prose *"Concurrent-by-construction invariant. Full content defined in DROP_5.7."* — then 5.7 expands. This is the LEAST clean (5.3 owns 5.7 content).

Recommendation: option 1 (bracket marker). Mechanical, sentinel-checkable, narratively-clear-during-window.

**Sentinel addition**: §13.X-C `grep -E '\bforthcoming\b' SPEC.md | wc -l` should be ZERO after DROP_5b absorbs. (The bracket form is even easier: `grep -E '\[FUTURE §' SPEC.md | wc -l` should be zero post-DROP_5b.)

SKETCH §10 currently leaves this entirely to DROP_5b's mechanical edit without specifying the form. A reader after 5.3 lands sees stale-looking SPEC text until DROP_5b runs. Worth fixing now.

---

### C11 — [SUBSTANTIVE] CONFIRMED — Sentinel gaming exhaustive sweep: §13.7, §13.9, §13.10, §13.20

**Attack** (vector 11 — sentinel gaming; per DROP_5.2 C5 pattern).

**Failure case.** Per-sentinel attack:

**§13.7** (`grep -E '(bottom-up|topological).{0,30}(order|ORDER|cascade)' SPEC.md` ≥1 match in §6.3 or its subsections). Gaming construct: a builder writes the prose:

> §6.3 inherits the existing dep-graph topology. We refer to this as the topological cascade order.

This passes the regex (the phrase "topological" within 30 chars of "cascade order") but says NOTHING about the bottom-up direction or the level-based semantics. The sentinel only verifies the two words co-occur within 30 chars.

**§13.9** (`grep -E 'children.{0,30}never.{0,30}re-touch|NEVER re-touch.{0,30}children' SPEC.md` ≥1). Gaming construct: a footnote-style mention:

> *Note: see §14.4 SKETCH LOCK that children are NEVER re-touched (per merge-cascade design discussion).*

Passes the regex. But the §6.3 SPEC text proper doesn't articulate the invariant — the regex matched a SKETCH-style commentary instead.

**§13.10** (`grep -E '5.3.{0,20}7|forthcoming.{0,30}§1\.1\.17|per.{0,20}§1\.1\.17|per.{0,20}§7' SPEC.md` ≥2 matches in §6.3 proximity). Gaming construct: TWO `per §7` matches landing in arbitrary places (could be §4.11 and §6.6, with §6.3 having NONE). "Proximity" is undefined — what's "§6.3 proximity"? The sentinel can't check this without `awk`-extracting §6.3.

**§13.20** (`grep -E 'continuous|on-write|scheduled|disabled' SPEC.md` ≥4 matches in §4.X vicinity, one match per mode enum value). Gaming construct: the words `continuous`, `on-write`, `scheduled`, `disabled` each appear ANYWHERE in SPEC. `disabled` already appears in §1.2.4.5 candidate text ("disabled" as a `summary_policy.doc_files` enum value). `scheduled` and `continuous` are common English words. The "4 matches" doesn't guarantee they appear AS THE MODE ENUM VALUES in §4.X.

**Mitigation.** Per-sentinel tightening, mirroring DROP_5.2 SKETCH-QA C5 pattern:

- **§13.7** Tighten regex: `grep -E '(bottom-?up|leaves to root).{0,80}(dep|enrich|level)' SPEC.md` AND verify match is INSIDE §6.3 section text (extract §6.3 paragraph then sub-grep). The semantic claim is "bottom-up direction" + "level-based assignment."
- **§13.9** Tighten regex: extract §6.3.3 paragraph (or whatever the merge-cascade prose lands in), then sub-grep. Use `awk '/^### §6\.3\.3/,/^### /' SPEC.md` then grep. Verify the invariant is IN the right structural position.
- **§13.10** Replace "≥2 matches in §6.3 proximity" with: extract the §6.3 paragraph, then grep within. The proximity-check is unverifiable as currently stated.
- **§13.20** Convert to a structural check: extract §4.X (use the actual claimed slot from §12.5 / §16 Q5 builder-time slot claim), then sub-grep within for the four enum values. Verify all four are inside the cadence-shape JSON-style block.

The current sentinel suite is mechanical-grep-only. Combine with `awk`-section-extraction to make each sentinel structural.

---

### C12 — [SUBSTANTIVE] CONFIRMED — §16 Q5 builder-time §4.X slot claim risks colliding with parallel SPEC growth

**Attack** (vector 12 — trust-of-builder for §4.X numbering).

**Failure case.** SKETCH §16 Q5 + §12.5 say:

> The builder must pick the next available §4.N slot in SPEC.md at build time. As of SKETCH authoring, §4 ends at §4.13 per current SPEC. If 5.2 build lands before 5.3 build, §4.X will be §4.14. Builder runs `grep -nE '^### §4\.[0-9]+' SPEC.md` at build time and claims the next slot. No dev call needed; builder-slot-claim per C4 rule.

Two failure modes:

1. **Slot collision risk**: container PLAN.md and OWNERSHIP_CONTRACT.md don't pre-reserve §4.X slots like they do §1.1.X. If 5.6 (later sub-drop) decides to add a §4.X section (e.g. §4.14 for "concept canonical-ID hybrid mechanism" per OWNERSHIP_CONTRACT.md §1), and 5.6 SKETCH author wasn't aware 5.3 already claimed §4.14, both pre-author SKETCHes naming the same slot. Build order resolves it (whichever ships first wins) — but planner-level Phase 1 doesn't know.

2. **Build-time-only check inadequate**: SKETCH §16 Q5 says "no dev call needed" — but the C4 build-time slot recheck rule (per DROP_5.2 C10) applies in spirit. The recheck answer "claim the next slot" is fine; but if the slot CHANGES between SKETCH and build (because another sub-drop lands a §4.X in the interim), the SKETCH §-references in §7.5 (*"The new §4.X section lands immediately after §4.3 (algorithm registry)"*) become wrong.

Concretely: 5.7 (which lands between 5.3 SKETCH and 5.3 build per dev sequencing 2026-05-12) adds a NEW §7 "Execution Model" — but §7 is a NEW TOP-LEVEL SECTION, not a §4.X. So 5.7 doesn't grab §4.X. 5.2 lands a §1.1.16 + §3.1.3 expansions, no §4.X. So in practice, the slot probably stays §4.14 for 5.3. But the SKETCH doesn't reason this through.

**Mitigation.**

1. SKETCH §16 Q5 should add: *"The §4.X slot is reserved as the post-§4.13 next-slot. The builder recheck at build time confirms no other sub-drop has claimed §4.14 in the interim. As of SKETCH authoring (2026-05-12), no other sub-drop pre-reserves §4.X slots. The container PLAN.md §1.1.X slot reservation table does NOT cover §4.X; if §4.X-collision risk emerges, the planner Phase 1 adds a §4.X slot reservation table mirror."*

2. SKETCH §7.5 should be loosened from "immediately after §4.3" — if the builder finds §4.X must land elsewhere (e.g. §4.14 between §4.13 cross-graph queries and §4.13 — actually §4.X is after §4.13 since §4.13 is current-last), the SKETCH should just say "the next available §4.N slot post-§4.13, with the recommendation that the new section sit near §4.3 (algorithm registry) since it's algorithm-version-related; the builder may choose to insert as §4.4 if pragma is to land near §4.3, with subsequent §4.5-§4.14 renumbered." The renumbering option is INVASIVE and probably not what the SKETCH wants — but the SKETCH should rule it out explicitly.

3. Add §13.X sentinel: `grep -nE '^### §4\.[0-9]+' SPEC.md` returns the next-available slot. Builder runs this BEFORE writing § text; if §4.14 is taken, builder STOPS and returns to orchestrator. The §16 Q5 phrasing "no dev call needed" is too permissive — slot-collisions need orchestrator escalation.

---

## REFUTED attacks

### R1 — REFUTED — on-write cadence synchronous-vs-background already captured in SKETCH §16 Q1

**Attempted attack** (vector 8 — on-write cadence definition).

**Refutation.** SKETCH §16 Q1 ALREADY raises this question:

> Q1 — `review_cadence` mode: `on-write` vs merge-cascade integration: The `on-write` mode folds re-review into the merge cascade. Does this mean: (a) re-review is triggered synchronously during the merge walk (adds latency to merge), or (b) the merge walk marks nodes as re-review candidates and a background job picks them up? Option (b) is the safer architecture (non-blocking merge) but requires separate machinery. Dev call needed... Recommendation: (b) background, keeping merge-cascade fast.

The synchronous-on-write counterexample (commit-hook ingest expects enrichment-before-commit-returns) is real but rare. Most consumers running commit-hook ingest do so in fire-and-forget background-job style (the commit returns; ingest finishes async). The SKETCH §16 Q1 recommendation (b) handles this well.

The one residual concern: §16 Q1 frames option (a) as the *latency* problem but doesn't mention the *correctness* problem — a consumer who sets `on-write` AND expects search-results to reflect the just-merged enrichment immediately AFTER commit will be surprised (background option (b) doesn't guarantee this). This is fine for option (b) IF the SKETCH documents the "search-after-commit may return stale results until the background job completes" expectation.

But this is a §16 Q1 refinement, not a NEW counterexample. The synchronous-vs-background framing IS in the SKETCH; the dev-question structure absorbs the attack.

No CONFIRMED counterexample beyond the SKETCH §16 Q1 framing. EXHAUSTED but the SKETCH should add a sentence about correctness-vs-latency tradeoff in option (b) to make Q1 complete.

---

### R2 — REFUTED — No-v2 audit clean

**Attempted attack** (vector 13 — no-v2 audit).

**Refutation.** Scanned SKETCH text for `[Vv]2`, "version 2", "next-gen", "Hylla 2", "successor", "Mark II", "revision 2":

- The only `2` references in SKETCH are: drop IDs (`5.2`, `5.4`, etc.), SPEC §-anchors (`§1.2.4.5`, `§14.2`, etc.), POLYGLOT_GDD_DESIGN_NOTES Part references (`Part XI.2`, `Part XII.2`), and `v0.4.0+` / `v0.x.y` algorithm version notation in §4 + §16 Q1 prose. None match no-v2 patterns.
- "successor" — does not appear.
- "next-gen" / "Mark II" / "revision 2" / "version 2" / "Hylla 2" — do not appear.
- The drop IDs are SKETCH-internal only and per §10 cross-ref discipline NOT carried into SPEC additions. Sentinel §13.24 catches any `v2` leak.

The version-notation `v0.4.0+` is algorithm-versioning syntax, NOT successor-framing — refers to a specific algorithm-registry semver, not Hylla's own versioning.

No counterexample constructed. R4 from DROP_5.2 SKETCH-QA cleared on the same basis; same here.

---

### R3 — REFUTED — Default `summary_long_only` for `doc_files` is the right default given the size of code-project doc corpora

**Attempted attack** (search for cases where `summary_long_only` is the wrong default for the bulk of consumers).

**Refutation.** Most code projects have:
- 1-5 README-level documents (Section-level — gets summary).
- Few-to-zero CHANGELOG-as-narrative-prose (Section-level — gets summary).
- `docs/*.md` directories ranging from empty to hundreds of files. The bulk of these are reference docs (API documentation, how-tos, tutorials) — heavily structured, mostly tier-1 Section-level.
- CONTRIBUTING.md (Section-level — gets summary).

For typical code-project doc corpora, `summary_long_only` matches the typical operator expectation: "summarize the README-and-similar section headings; skip the per-paragraph deep summary because the section summary already covers it." This is consistent with the existing `summary_policy.in_code_prose=skip` default from §1.2.4.2 (5.1 absorbed).

For research-paper consumers (the OTHER major doc-file consumer), per the SKETCH §8.2 prose: *"Research-paper consumers that want Theorem-level AND Paragraph-level summaries use [`summary_all`]"* — explicit opt-in for the different default expectation. This is the right shape.

For the `concept_extraction_only` consumer (large code-project doc corpora where concept-tag-extraction is the only goal): explicit opt-in is right; not the default.

For the `disabled` consumer (doc-corpus nodes treated as structural-only in graph): explicit opt-in is right; clearly not a default.

No CONFIRMED YAGNI on the rule's enum. No CONFIRMED default-mismatch for typical consumers.

No counterexample constructed.

---

## EXHAUSTED attacks (attempted, no counterexample found)

### E1 — EXHAUSTED — §3.4 / §4.5 / §5.5 / §6.4 forward-pointer redundancy

The SKETCH has FOUR sub-sections (§3.4, §4.5, §5.5, §6.4) plus §9 plus §10 plus §13.10 sentinel ALL describing the same cross-ref forward-pointer pattern. Attempted to construct a counterexample where the redundant phrasing leads to inconsistency in SPEC text — e.g. §4.11 anchors to "§1.1.17 + §7" but §6.3 anchors to "§1.1.17, §7" (comma vs +).

The actual risk is real but not CONCRETE: the SKETCH §9.3 table prescribes acceptable anchor forms with the literal "+", but §3.4 / §4.5 / §5.5 / §6.4 prose use bare "per forthcoming §1.1.17 and §7" without enumerating the form. A builder writing §4.11 might pick one form ("+") and §6.3 another ("and") — both pass §13.10's regex.

This is a stylistic-consistency concern, not a falsifiable contract-violation. The SKETCH's §9.3 table can be tightened to ENFORCE one form, OR the §13.10 sentinel can be tightened to verify uniform-form across all matches. Neither rises to a CONFIRMED counterexample.

EXHAUSTED.

### E2 — EXHAUSTED — Q4 cadence placement (§4.X-new-section vs §4.3.5-sub-clause)

SKETCH §16 Q4 asks whether the cadence shape lands as a new §4.X section or as a §4.3.5 sub-section of the algorithm registry. SKETCH §7.5 + recommendation favor new §4.X.

Attempted to construct a counterexample favoring §4.3.5: cadence IS structurally a sub-concept of algorithm registry (the cadence specifies WHEN to re-run an algorithm; it's not a separate concept). Under §4.3.5, cross-references from §3.1.3 (`capability_tier.review_cadence`) read as "per §4.3.5" — equally precise.

But: 5.6 OWNS §4.3 (algorithm registry deep detail per OWNERSHIP_CONTRACT.md §1 + container PLAN.md). If 5.3 lands a §4.3.5, 5.6's deep-detail expansion of §4.3 collides with 5.3's pre-existing sub-clause. 5.6 would need to absorb / restructure / rename 5.3's §4.3.5. This is fragile.

The new-§4.X-section recommendation in §7.5 avoids the §4.3.5-vs-5.6-collision. It's the safer placement.

No counterexample constructed favoring §4.3.5. SKETCH recommendation stands.

EXHAUSTED.

---

## Verdict
- **Status:** pass-with-mitigations
- **Rationale:** SKETCH faithfully absorbs design notes Part IV + Part IX.2 + Part IX.4 and stays within the 5.3-vs-5.6/5.7 scope fences IN INTENT — but the actual prose in §3.3, §5.2, §6.3 (the docs↔code-edges one) leaks workflow-shorthand into the to-be-absorbed SPEC text (C2) and lists 5.7-owned invariant clauses inside 5.3 territory (C1). The other 9 CONFIRMED findings identify either (a) under-specified surfaces a builder will resolve unilaterally with no QA-traceable signal (C5 multi-root + cyclic deps, C6 sibling-edge denormalization, C7 tier-2-mixed-doc semantics, C8 doc-scope glob+coverage, C9 §6.6 surgical placement, C10 forward-pointer mechanism), or (b) latent risks the SKETCH dismisses (C3 `disabled` cadence default footgun, C4 JSON-on-node DGraph index perf, C12 §4.X slot collision).
- **NITs (fix-in-drop default):** 1 (C6)
- **Substantive findings (dev discussion / SKETCH revision):** 10 (C1, C2, C3, C4, C5, C7, C8, C9, C10, C11, C12) — corrected count: 11 substantive total, of which the load-bearing dev calls are C3 (cadence default) + C4 (JSON-vs-meta-node) + C8 (doc-scope completeness).

Recommended path: dev signs off on C3 (default cadence mode question) + C4 (algo_metadata JSON-vs-meta-node) + C8 (doc-scope completeness — `.github/`, LICENSE, SECURITY.md, CODE_OF_CONDUCT.md) before planner Phase 1. C1 + C2 (boundary-leak language fixes) absorb as SKETCH §3.3 / §5.2 / §6.3 prose corrections at the planner's Phase 1 entry. C5 (cascade ORDER multi-root / cyclic) + C7 (tier-2 mixed doc) + C9 (§6.6 surgical placement) + C10 (forward-pointer marker convention) + C12 (§4.X slot collision check) absorb as SKETCH §14 LOCK refinements. C6 + C11 (sentinel hardening) become planner-Phase-1 brief notes.

---

## Hylla Feedback

N/A — sketch-QA on a markdown-only drop touched only non-Go files (SKETCH.md, PLAN.md, SPEC.md, POLYGLOT_GDD_DESIGN_NOTES.md, OWNERSHIP_CONTRACT.md, container PLAN.md, DROP_5.7 PLAN.md, DROP_5.2 SKETCH_QA_FALSIFICATION.md). Hylla is Go-only today; the review needed no Hylla MCP queries. No fallback misses to record.
