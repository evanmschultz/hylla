# DROP_5.1 SKETCH QA — Falsification — Round 2

**Verdict:** pass-with-mitigations

**Counterexample count (this round):** 4 CONFIRMED, 3 REFUTED, 1 EXHAUSTED

**Reviewer:** sketch-QA falsification subagent, round 2 (2026-05-12)

**Authority order applied** (per R2-specific instruction): design notes > SPEC > hylla-project.md. When a contradiction is found, canonical side declared BEFORE recommending fix.

**Files in scope:**
- SKETCH R2: `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.1_POLYGLOT_TREESITTER_AND_CATALOG/SKETCH.md`
- R1 proof + falsification (durable): same dir
- Drop PLAN.md, DROP_5 container PLAN.md
- Project-root PLAN.md
- SPEC.md (current — verified §1.1.1-§1.1.10 only)
- POLYGLOT_GDD_DESIGN_NOTES.md
- hylla-project.md

---

## Summary up-front

Three of the four new CONFIRMED counterexamples target the R2 absorption of C1 (SQLite invariant). The dev's R2 framing claims design notes Part XIV.3 supersedes hylla-project.md:122 and the no-SQLite rule is "general, not config-specific." Direct read of design notes Part XIV.3 does NOT support the general-scope framing — Part XIV is titled "Configuration cascade + storage" and XIV.3 is "Storage choice rationale" for config storage, with the rationale table comparing config-storage options (TOML-only vs DGraph-only vs hybrid). The "TOML + DGraph doesn't already solve" phrase is comparing config-storage options. The SKETCH's expansion to "graph data, on-disk caches, test fixtures, or any other purpose" is a scope expansion the cited authority doesn't explicitly write.

This is a documentation-grounding issue, NOT a disagreement about the policy. The fix is either to NARROW the SPEC invariant to match design notes XIV.3 as written, OR to add a new design-notes clause that authoritatively scopes the rule generally and then cite THAT in the SPEC. The current text asserts general scope while citing an authority that wrote config-scope.

The other R2 absorptions are well-shaped. M8 (kind-registry clause), M9 (§1.1.X slot pre-reservation), M3 (5.5 cross-ref), and the sentinel regex fixes (F2/F3/F4 → §13.9/§13.3/§13.13) all close their R1 counterexamples cleanly. C6 (warning emission) and C7 (content-duplication reframe of EnrichmentMode composition) introduce minor new attack surface but nothing blocking.

---

## Counterexamples (continuing C-series from R1)

### C12 — CONFIRMED — §11 §1.1.13 + §14.6b "general invariant, not config-specific" framing not grounded in cited authority

**Attack** (prompts 3 + 13).

**Failure case.** SKETCH §14.6b reads verbatim:

> Per design notes Part XIV.3 (which scopes "SQLite explicitly rejected" within the config-cascade discussion, but the rule is GENERAL — no SQLite for graph data, on-disk caches, test fixtures, or any other purpose).

The parenthetical claims design notes XIV.3 is scoped to config-cascade BUT the rule is "general." Direct read of design notes XIV.3 (lines 847-857, `POLYGLOT_GDD_DESIGN_NOTES.md`):

- Part XIV header (line 825): *"Configuration cascade + storage"*
- Part XIV opening (line 827): *"Where config values ... physically live, and how they merge into an effective value at MCP-tool-call time."*
- XIV.3 title (line 847): *"Storage choice rationale"* — followed by a 3-column table comparing TOML-only / DGraph-only / Hybrid as **config-storage options** (rows: git-trackable / queryable / time-travel / bootstrap / per-graph).
- XIV.3 conclusion (line 857): *"SQLite explicitly rejected — adds a dependency without solving anything TOML + DGraph doesn't already solve."*

The phrase "TOML + DGraph doesn't already solve" is a comparison of **config-storage options** within Part XIV's config-storage rationale table. It does not assert "no SQLite for any purpose anywhere in Hylla."

Additionally, design notes XII.3 line 788 (the SPEC-amendment plan):

> NEW §1.1.X invariant — Config is git-trackable; canonical source is TOML; DGraph mirror is read-only-queryable; **SQLite explicitly NOT used for config**.

The design notes' SPEC-amendment plan explicitly scopes the new §1.1.X invariant to CONFIG. The SKETCH R2's expansion to "graph data, on-disk caches, test fixtures, or any other purpose" is broader than what XII.3 + XIV.3 wrote.

**Canonical authority side** (per R2 instruction): design notes are canonical. The dev's R2 verbal framing introduced scope not in the design notes.

**Mitigation options** (planner picks one, dev confirms):

1. **Narrow SKETCH §11 §1.1.13 + §14.6b to match cited authority**: invariant scope = "config storage." Drop "for graph data, on-disk caches, test fixtures, or any other purpose" from §11 invariant text. Cite design notes XII.3 + XIV.3 as written.
2. **Author a new design-notes addendum** (out of 5.1 scope) that authoritatively scopes the rule generally, then cite THAT in the SPEC invariant. Until that addendum exists, the SPEC text cannot legitimately claim "general invariant per design notes Part XIV.3."
3. **Land the invariant ON DEV AUTHORITY rather than design-notes authority**: §14.6b's parenthetical becomes *"Per dev direction during DROP_5.1 Phase 3 discussion; supersedes design notes Part XIV.3's narrower config-scope framing. A doc-update followup (§14.13) propagates the general scope into the design notes."* This is more honest about where the broadened scope came from.

Currently the SKETCH cites design notes as the authority for a scope the design notes don't explicitly write. The follow-up to hylla-project.md (§14.13) is the right direction — but it doesn't fix the citation issue against design notes Part XIV.3 itself.

**Severity**: HIGH. A SPEC invariant cited to an authority that doesn't support the cited scope is a load-bearing documentation-grounding gap. Anyone (planner, builder, future contributor) reading SKETCH §14.6b + checking design notes Part XIV.3 finds the scopes don't match.

---

### C13 — CONFIRMED — §3 kind-registry clause declares existence without naming which rebuild drop owns implementation

**Attack** (prompts 1 + 6).

**Failure case.** SKETCH §3 fifth paragraph + §14.16 declare the kind-registry's EXISTENCE in SPEC but defer implementation to "the first language-adapter drop." Per design notes XII.2 (verified `POLYGLOT_GDD_DESIGN_NOTES.md:718`):

> DROP_16 — Go language adapter (gopls Tier-A bundled; tier-1 + tier-2 MVP set + tier-3 opaque body; LSP cross-file references).

DROP_16 is named as the first language-adapter drop. But:

- DROP_5 contains 5.1, 5.2, 5.3, 5.4, 5.5, 5.6 (markdown-only) — closes around DROP_5 container close.
- After DROP_5, DROP_6 (Logger port), DROP_7 (StoragePort), DROP_8 (Algorithm registry), DROP_9 (Concept registry), DROP_10 (Shadow), DROP_11 (DGraph adapter), DROP_11.5 (config cascade), DROP_12 (doc adapter spike), DROP_13/14/15 (Markdown/HTML/CSS adapters).
- THEN DROP_16 (first language adapter).

**At least 10 rebuild drops between SPEC text landing (5.1) and kind-registry implementation (DROP_16).** During that 10-drop window:

- DROP_8 ships an algorithm registry skeleton (`internal/algoregistry/`) but NOT a kind registry.
- DROP_9 ships a concept registry but design notes XI.2 (line 673) explicitly says: *"Hierarchical-kind taxonomy machinery — how is the `Method is-a Function` relationship encoded + queried? Needs SPEC clause."* This is OPEN — concept registry ≠ kind registry per the SKETCH §3's own caveat: *"the design notes Part V (concept registry) is concept-not-kind — different registry."*
- DROP_13/14/15 are DOC adapters — they ship kinds (`Section`, `Heading`, `Paragraph`, `Citation`, `Equation`, etc.) that need to register in the kind-registry. If DROP_13 ships before DROP_16, the doc adapter has nowhere to register its kinds. Either DROP_13 ships kinds without a registry (violating SPEC §3 "adapter init() registers"), or DROP_13 is blocked behind DROP_16, or DROP_13 ships kinds AND scaffolds the registry first.

The SKETCH says §14.16 implementation lands in "the first language-adapter drop." But doc adapters are ALSO adapters that emit kinds. If "language adapter" excludes "doc adapter" (the SKETCH's §6.6 distinction at line 80 separates language-adapter framework from doc-adapter framework), then DROP_13 (Markdown adapter, 3-5 drops before DROP_16) needs the registry first.

**Canonical authority side**: design notes XII.2 ordering is canonical (it's the planner's drop sequence). The SKETCH's §14.16 deferral underspecifies which drop owns the implementation.

**Mitigation.** Either:

1. **Name DROP_13** (doc-adapter or the first kind-emitting drop) as the registry-implementation owner — first drop that emits kinds needs to scaffold the registry first.
2. **Add a separate small drop** (DROP_5.5-something or a new DROP_5.7) that ships `internal/core/kindregistry/` BEFORE any kind-emitting drop, so the registry exists when DROP_13+ ship.
3. **Acknowledge** in SKETCH §14.16 that the first kind-emitting drop (DROP_13 per current XII.2 ordering) implements the registry as part of its scope, and tighten the SKETCH text from "first language-adapter drop" to "first kind-emitting drop (doc or code adapter, whichever lands first)."

Currently SKETCH §14.16 says "first language-adapter drop" — verbatim — and design notes XII.2 names DROP_16 as the first language-adapter drop. If a planner reads this literally, DROP_13/14/15 ship without a kind-registry. That's the gap.

**Severity**: MEDIUM. Implementation-ordering issue that surfaces at DROP_13 planning time. Easy to fix in SKETCH §14.16 now.

---

### C14 — CONFIRMED — §11 §1.1.13 "any SQLite import" sentinel doesn't cover the actual import vectors

**Attack** (prompt 8 — extension; new attack surface from R2's invariant text).

**Failure case.** SKETCH §11 §1.1.13 invariant *"Falsifiable: any SQLite import (CGO or pure-Go `modernc.org/sqlite`) anywhere in Hylla source."*

Two real-world import vectors evade "SQLite import":

1. **Go's `embed` package embedding a SQLite binary.** Go can embed binary blobs at compile time via `//go:embed`. A future contributor could embed a SQLite executable (similar to how LSP binaries are bundled in §6.8 Tier A). This wouldn't be a Go `import` — it would be an `embed` directive — but it'd violate the spirit of "Hylla doesn't use SQLite."
2. **Indirect dependency via a third-party Go module.** If Hylla depends on package X, and X indirectly depends on `modernc.org/sqlite`, the SQLite library ends up in `go.sum` without any direct Hylla `import "modernc.org/sqlite"`. A grep on `*.go` import statements doesn't catch this — only a `go.mod`/`go.sum` scan does.

The §1.1.12 invariant covers vector 2 in a different domain — it says *"a CGO dependency in the Hylla Go binary, OR an LSP binary embedded directly in the Go binary executable"* — explicitly mentioning embed for LSPs. But §1.1.13 stops at "import" without addressing embed or transitive dependency.

**Canonical authority side**: not a design-notes conflict; design notes XIV.3 didn't write the sentinel either. The SKETCH authored §1.1.13's falsifiability test prose, so this is a SKETCH-authored gap.

**Mitigation.** SKETCH §1.1.13 invariant should mirror §1.1.12's broader language:

> *Falsifiable: any SQLite dependency in Hylla source — direct `import "modernc.org/sqlite"` OR `import "github.com/mattn/go-sqlite3"` OR similar; a transitive dependency in `go.sum` that pulls SQLite via a third-party module; OR a SQLite binary embedded via `//go:embed` or sibling distribution.*

This makes the invariant mechanically checkable against `go.mod` + `go.sum` + embed directives, not just `import` statements.

Note: this attack assumes C12 is fixed (or §1.1.13 narrowed). If the invariant scope narrows to config-only per C12, this attack reformulates as "the §1.1.13 config-only invariant should similarly cover all dependency vectors for config storage."

**Severity**: MEDIUM. Sentinel under-coverage; could be tightened at builder Phase 4 time without restructuring.

---

### C15 — CONFIRMED — §9 token-cascade introduces `kind=too-large-paragraph` warning node not in any tier catalog

**Attack** (prompts 9 + 14).

**Failure case.** SKETCH §9 (R2 absorption of C6) says:

> if still too large, KEEP THE PARAGRAPH INTACT and emit a `kind=too-large-paragraph` warning node linked to the original paragraph for downstream attention.

This introduces a NEW kind named `too-large-paragraph` to the catalog. But:

- Design notes I.3.3 (doc-side tier catalog, `POLYGLOT_GDD_DESIGN_NOTES.md:99-105`) lists exactly: Tier 1 (Document/Section/Heading/Paragraph), Tier 2 (Citation/Equation/Figure/Table/CodeBlock), Tier 1 paper-specific (Theorem/Lemma/Proof/...), Tier 1 code-doc cross (README-Section/...), Tier 3 in-text. **`too-large-paragraph` doesn't appear in any of these.**
- SKETCH §3 says the catalog is OPEN per language-adapter drop — but §9's warning kind is emitted by the SPLITTING CASCADE (not a language-adapter, not a doc-adapter). It's emitted by Hylla's core ingest machinery during paragraph processing.
- The SKETCH §3.5 + §14.16 require adapter `init()` to register kinds + family memberships in the kind-registry. Hylla-core-emitted kinds (like `too-large-paragraph`) have no `init()` adapter to register them — they're emitted from core code, not from a per-adapter package.

This creates an undefined situation: a kind exists in the running system but doesn't fit the registration contract. Cross-language queries on `kinds_allow=[Paragraph]` should they include or exclude `too-large-paragraph` family-wise? `too-large-paragraph is-a Paragraph` would be a reasonable family relationship — but the SKETCH doesn't declare it.

**Canonical authority side**: design notes I.3 (the catalog) is canonical. The SKETCH's R2 C6 absorption added a kind not in the catalog without registering it.

**Mitigation.** Either:

1. **Add `too-large-paragraph` to the Tier-2 doc-side catalog** in SKETCH §3 (or have the SKETCH explicitly defer this kind's tier + family-membership assignment to the markdown-adapter drop where it'll first emit).
2. **Reclassify the warning** — instead of a node KIND, make `too_large_paragraph` a flag/metadata on the existing Paragraph node (e.g. `metadata.split_exhausted=true`). Then no new kind enters the catalog.
3. **Defer the §9 cascade rule to a later drop** — keep the SPEC text as "warning-emission strategy TBD at markdown-adapter implementation drop." Loses some R2 absorption value but cleans up the kind-catalog leakage.

Option 2 is cleanest — flag-on-existing-node avoids polluting the kind catalog with a sentinel kind.

**Severity**: MEDIUM. Cross-cuts SKETCH §3 (catalog) + §9 (cascade) + §14.16 (registry). Easy to fix by reframing the warning as metadata rather than kind.

---

## REFUTED attacks

### R5 — REFUTED — §10 EnrichmentMode `embeddings_only` orphans the "parent summary covers docstring" reframe (prompt 2)

**Attempted attack.** SKETCH §10's R2 reframe (M7*) says: *"when the parent gets its LLM summary call per EnrichmentMode, the parent's content (including child text) is what the LLM sees — so child text IS already summarized via the parent's summary."* But when `enrichment_mode=embeddings_only` (per SPEC §3.1.5 confirmed at `SPEC.md:202` — *"`structural_only` / `embeddings_only` / `full_enrichment`"*), summaries don't run at all. There's no parent summary to "cover" the child. The "covered by parent" framing assumes summary lane is active.

**Refutation.** Re-reading SKETCH §10 carefully, the reframe DOES handle this case correctly even if not perfectly explicit:

> The rules apply ON TOP OF EnrichmentMode (§3.1.5) — EnrichmentMode is artifact-level coarse (which enrichments run at all); these rules are finer-grain per-kind (which nodes get their OWN summary call vs. coverage-via-parent).

When `embeddings_only` is set, the summary lane is OFF at EnrichmentMode level. The per-kind summary-policy rules become moot — there's no summary lane for them to gate. The "parent summary covers docstring" framing is the rationale for WHY the default is skip in the case where summary lane IS active. When summary lane is OFF, the rationale doesn't apply but the outcome is the same (no child summary) — for a different reason.

The §10 prose could be clearer about this ("when EnrichmentMode disables the summary lane, the in-code-prose-skip default is moot — no summaries run for any node"), but it's not a CONFIRMED counterexample. Mitigation would be a one-sentence clarification, not a structural change.

**Sub-recommendation (non-blocking)**: SKETCH §10's "Context — content-duplication invariant matters here" paragraph could add one sentence: *"When EnrichmentMode disables the summary lane (e.g. `embeddings_only` or `structural_only`), the per-kind summary-policy rules become moot at runtime — no summaries run for any node. The skip-defaults exist for the case where summary lane IS active."*

No counterexample constructed.

---

### R6 — REFUTED — §11 §1.1.13 invariant precludes legitimate future SQLite use cases (prompt 3)

**Attempted attack.** The blanket "no SQLite for any purpose" forbids on-disk caching for the Apple-native consumer, embedded-server mode for the Electron app, local-mode-fallback storage when DGraph isn't running.

**Refutation.** Per the R2-specific note: design notes are canonical authority. Design notes XII.3 line 788 + XIV.3 line 857 reject SQLite explicitly. The use cases I'd attack with (Electron embedded mode, Apple-native on-device cache) are speculative — none of them are in current design notes or hylla-project.md as requirements. hylla-project.md:130-138 confirms "Local mode ... runs on user's machine: hylla binary + user's own dgraph" — DGraph is the storage, not SQLite. The Electron app is described as a UI shell (line 129), not a storage layer. There's no current requirement that would NEED SQLite.

Even if I think the blanket is over-rigid in policy terms, the canonical sources don't ask for SQLite. Per the R2-specific note ("declare which side is canonical AND why before recommending a fix"), the canonical side is the SKETCH+design-notes' rejection. My attack is speculative-future-need, not present-design-need.

No counterexample constructed.

(Note: this is DIFFERENT from C12, which attacks the SCOPE-CITATION grounding, not the policy itself. C12 stands; R6 is refuted.)

---

### R7 — REFUTED — §14.11 §1.1.X slot pre-reservation collides with current SPEC state (prompt 5)

**Attempted attack.** Container PLAN.md and SKETCH §14.11 reserve §1.1.11 / §1.1.12 / §1.1.13 for 5.1. If SPEC.md already has §1.1.11+, the reservation is wrong.

**Refutation.** Direct read of `SPEC.md:17-26` confirms invariants run from §1.1.1 through §1.1.10:

- §1.1.1 Stdio MCP only.
- §1.1.2 Polyglot tree-sitter from day one.
- §1.1.3 GDD primitives are core.
- §1.1.4 Primitives-not-policy.
- §1.1.5 Hexagonal architecture, interface-first ports.
- §1.1.6 Consumer-defined gating.
- §1.1.7 Token efficiency by construction.
- §1.1.8 `0.x.y` forever semver.
- §1.1.9 Apache 2.0 forever, source-available never.
- §1.1.10 Clean-slate rebuild from contracts.

The next-available slots are exactly §1.1.11, §1.1.12, §1.1.13. SKETCH §14.11 + container PLAN.md `§1.1.X invariant slot reservation` section match. No collision.

Container PLAN.md (`workflow/drops/DROP_5_SPEC_REVISION/PLAN.md:87-98`) declares:
- §1.1.11 — LSP-required-from-day-one (5.1).
- §1.1.12 — Distribution-bundles-LSPs (5.1).
- §1.1.13 — No SQLite anywhere (5.1).
- §1.1.14 — Hylla never runs tests (5.4).
- §1.1.15 — Config canonical TOML (5.5).

SKETCH §14.11 says 5.1 owns §1.1.11/§1.1.12/§1.1.13 — matches container PLAN.md exactly. Cross-check passes.

No counterexample constructed.

---

## EXHAUSTED attacks

### E4 — EXHAUSTED — §3 "INCLUDES" capitalization fragility for sentinel reliability (prompt 14)

§13.9 sentinel: `grep -E "parent's.{0,30}content.{0,30}INCLUDES" SPEC.md`. The "INCLUDES" capitalization is a builder-side commitment to spell it that way in SPEC §6.2 prose (SKETCH §3 already commits this in line 50 of the SKETCH, R2). A builder following the SKETCH writes "INCLUDES" capitalized; sentinel matches.

Hypothetical attack: a future SPEC edit (post-5.1) lowercases "INCLUDES" → "includes" for prose-style reasons; sentinel breaks. But this is a long-tail maintenance risk, not a 5.1 counterexample. R1's C2 mitigation was already applied (§14.3 + sentinel agreed on "INCLUDES" capitalization). No concrete repro for a 5.1 builder violating this.

If the dev wants to harden the sentinel against case drift, a `grep -iE` (case-insensitive) would do — but that's polish, not a counterexample.

No counterexample constructed.

---

## R1 inherited unresolved sweep (attack 15)

Walking R1 CONFIRMED list for partial absorption:

- **C1** (SQLite scope) → R2 absorbed via §11 + §14.6b + §14.13 broadened-and-kept-in-5.1. **PARTIAL** — see C12 above (authority-grounding gap on the broadened scope).
- **C2** (content-duplication phrasing) → R2 absorbed via §3 "INCLUDES" capitalization + §13.9 sentinel agreement. **COMPLETE**.
- **C3** (5.5 keypath leakage) → R2 absorbed via §10 cross-sub-drop scope fence ("5.1 has the rules; 5.2 has the tuple syntax; 5.5 has the storage layer"). **COMPLETE**.
- **C4** (LSP Tier-A bundle size) → R2 deferred via §14.14 to LSP-shipping rebuild drop. **COMPLETE** as a deferral; the bundle-size question is properly out-of-5.1.
- **C5** (same-title disambiguation) → R2 absorbed via §8 positional suffix rule. **COMPLETE**.
- **C6** (word-boundary fallback) → R2 absorbed via §9 warning-emission. **PARTIAL** — see C15 above (warning-emission introduces a kind not in catalog).
- **C7** (EnrichmentMode composition) → R2 reframed via §10 content-duplication invariant. **COMPLETE** per dev correction; R5 above attempted to re-attack and refuted.
- **C8** (kind-registry mechanism) → R2 absorbed via §3.5 registry clause + §14.16 deferral. **PARTIAL** — see C13 above (which drop owns implementation is underspecified).
- **C9** (§1.1.X numbering coordination) → R2 absorbed via §14.11 + container PLAN.md slot reservation. **COMPLETE** — verified in R7 above.
- **C10** (ta-import sentinel) → R2 deferred via §14.15 to first language-adapter drop. **COMPLETE** as a deferral.
- **C11** (single-droplet QA-failure-locality) → R2 absorbed via §14.1 trade-off acknowledgment. **COMPLETE** as written; the locked-but-acknowledged framing is sound.

**Summary of inherited unresolved**: 3 partial absorptions (C1 → C12, C6 → C15, C8 → C13). Each is captured as a new R2 counterexample.

---

## What R2 absorbed cleanly (positive verification)

For balance: most R2 absorptions are well-shaped.

- **M3** (§10 keypath references → 5.5 cross-ref): the 3-way split ("5.1 has the rules; 5.2 has the tuple syntax; 5.5 has the storage layer") is crisp. A planner reading §10 can decide what's in-scope cleanly. (Prompt 10 — REFUTED as an attack vector; the split passes.)
- **F2/F3/F4 sentinel regex fixes** (§13.9/§13.3/§13.13): all three regex corrections from R1 land in §13 cleanly. §13.13's `-## ` (no space) matches actual git-diff format. §13.9's "INCLUDES" agreed-token commitment closes the prose-vs-sentinel mismatch. §13.3's "ta-inspired (NOT ta-using)" literal-phrase commitment locks the §6.9 title-prose.
- **M9** (§1.1.X pre-reservation in container PLAN.md): container PLAN.md and SKETCH §14.11 agree on the numbering. Verified in R7.
- **§14.13** (hylla-project.md:122 doc-update followup): correctly flagged as out-of-5.1 + tracked.

---

## Top counterexamples (severity-ordered)

1. **C12 (HIGH)** — SQLite invariant scope citation issue. Cited authority (design notes XIV.3) doesn't support the claimed general scope. Fix path: narrow invariant to match design notes XIV.3 as written, OR author a new design-notes addendum that authoritatively scopes the rule generally, OR explicitly ground the broadened scope to "dev direction" not "design notes."
2. **C13 (MEDIUM)** — kind-registry implementation ownership underspecified. "First language-adapter drop" per design notes XII.2 = DROP_16, but doc adapters (DROP_13/14/15) also emit kinds and need the registry first. Fix: name the first kind-emitting drop (likely DROP_13) as registry-implementation owner.
3. **C14 (MEDIUM)** — §1.1.13 sentinel doesn't cover embed-directive or transitive-dependency vectors. Fix: broaden falsifiability prose to match §1.1.12's coverage.
4. **C15 (MEDIUM)** — §9 introduces `kind=too-large-paragraph` not in any tier catalog and not registerable via adapter init(). Fix: reclassify as metadata on existing Paragraph node, OR add to Tier-2 catalog with explicit family membership.

---

## Hylla Feedback

N/A — sketch-QA R2 on a markdown-only drop touched only non-Go files (SKETCH.md, SPEC.md, POLYGLOT_GDD_DESIGN_NOTES.md, hylla-project.md, container PLAN.md, project-root PLAN.md, R1 QA durables). Hylla is Go-only today; no Hylla MCP queries needed; no fallback misses to record.

---

## Verdict

**pass-with-mitigations**. R2 absorbed most of R1's findings well, but 3 partial absorptions need additional cleanup (C12, C13, C15) and 1 new attack surface (C14) emerged from R2 invariant text. Highest-leverage edit: fix C12 (SQLite invariant authority-grounding) before planner Phase 1 takes the SKETCH. C13/C14/C15 are MEDIUM and can absorb as §14 LOCK refinements or planner Phase 1 brief notes — none require structural redesign.

The R2-specific framing rule ("declare canonical authority side before recommending fix") landed cleanly: design notes are canonical, the SKETCH's broadened SQLite scope doesn't have design-notes grounding for the broadened-half, and the fix path is narrow-the-SPEC-or-broaden-the-design-notes rather than fight-the-dev's-policy-intent. The dev's R1 correction (C1 misframed by R1 falsification) stands; this round's attack is on the DOCUMENTATION-GROUNDING of the dev's R2 framing, not on the dev's policy intent itself.

Recommended path: dev signs off on C12 fix path (option 1/2/3 above) before planner Phase 1; C13/C14/C15 absorb into planner Phase 1 brief notes.
