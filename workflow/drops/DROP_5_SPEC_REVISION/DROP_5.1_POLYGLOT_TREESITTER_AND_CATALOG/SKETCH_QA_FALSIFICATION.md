# DROP_5.1 SKETCH QA — Falsification — Round 1

**Verdict:** pass-with-mitigations

**Counterexample count:** 11 CONFIRMED, 4 REFUTED, 3 EXHAUSTED (no counterexample found)

**Reviewer:** sketch-QA falsification subagent, round 1 (2026-05-12)

**Files in scope:**
- SKETCH under attack: `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.1_POLYGLOT_TREESITTER_AND_CATALOG/SKETCH.md`
- Drop PLAN.md, DROP_5 container PLAN.md, DROP_5 `_BLOCKERS.toml`
- Project-root PLAN.md, WORKFLOW.md, CLAUDE.md
- SPEC.md (current state, 904 lines)
- POLYGLOT_GDD_DESIGN_NOTES.md (960 lines)
- `hylla-planning/hylla-project.md` (433 lines)
- `.audit-allow.txt`

---

## Counterexamples

### C1 — CONFIRMED — hylla-project.md:160 directly contradicts SKETCH §14.6 SQLite-NOT-used invariant

**Attack** (per prompt 11 + 6.8 / 14.6 lock).

**Failure case.** SKETCH §14.6 locks the "SQLite explicitly NOT used" invariant against `hylla-project.md:122`. Falsifiable test bullet in SKETCH §11: *"a SQLite import anywhere in Hylla source."* But `hylla-project.md:160` (`## Stack` section, "Language" bullet) reads verbatim:

> **Language:** Go (single static binary, no CGO via `modernc.org/sqlite` for any local SQLite needs)

The cited line explicitly NAMES `modernc.org/sqlite` as the dependency for "any local SQLite needs" — meaning the source-of-truth project doc CONTEMPLATES SQLite usage as long as it's pure-Go (no CGO). This is a direct factual contradiction with the SKETCH's claimed invariant. A planner / builder absorbing SKETCH §14.6 into SPEC will produce a SPEC clause that contradicts a planning-doc line the project rules treat as authoritative.

**Quoted SKETCH §14.6**: *"Hylla-distribution-bundles-LSPs / Go-binary-single-static / SQLite-NOT-used — LOCKED as §1.1.X invariant. Per design notes Part III.3. Hylla GO BINARY tenet from hylla-project.md:122 holds; LSPs ship as sibling files in the install package."* — design notes Part III.3 + hylla-project.md:122 do NOT prove the SQLite-NOT-used clause; line 122 is about static-binary tenet, NOT a SQLite ban.

**Quoted POLYGLOT_GDD_DESIGN_NOTES.md XIV.3**: *"SQLite explicitly rejected — adds a dependency without solving anything TOML + DGraph doesn't already solve."* — Part XIV.3 IS the source of the no-SQLite stance, but XIV.3 is scoped to **CONFIG STORAGE**, not blanket "anywhere in Hylla source." SKETCH §11 promotes this from "no SQLite for config" to "no SQLite anywhere" — overscope that collides with the planning doc.

**Mitigation.** SKETCH §11 + §14.6 must NARROW the invariant. Two acceptable phrasings (planner picks one):

1. *"SQLite is NOT used for config or graph data"* — matches XIV.3's actual scope; doesn't collide with hylla-project.md:160 (which is about pure-Go SQLite for local needs that may legitimately arise outside config / graph storage).
2. *"SQLite is NOT a Hylla dependency for config, graph data, or LSP lifecycle; if SQLite ever ships, it MUST be pure-Go (`modernc.org/sqlite`), never CGO."* — explicitly aligns with hylla-project.md:160 + preserves the single-static-binary tenet.

Either phrasing closes the contradiction. The current SKETCH text DOES NOT.

---

### C2 — CONFIRMED — Content-duplication invariant phrasing ambiguous; design notes already crisp

**Attack** (per prompt 3 + §15.2).

**Failure case.** SKETCH §3 and §13.9 reference the content-duplication invariant but the SKETCH itself uses ambiguous prose: *"the child's text **also remains in the parent's content field**. Same text, two places."* A planner / builder reading this might implement either:

- **Interpretation A**: parent's `content` field IS the file substring of its `body_range`; children naturally contained because byte-range contains their bytes. Storage cost: parent stored once.
- **Interpretation B**: parent has a SEPARATE `content` field that EXPLICITLY mirrors all children's text concatenated in. Storage cost: parent + every child duplicated.

POLYGLOT_GDD_DESIGN_NOTES.md I.1.4 is crisp on this (Interpretation B): *"Storage cost trade-off: same text appears at parent + child in DGraph string storage. Cheap byte cost; gained query simplicity (every node self-contained for search, no substring-extraction logic)."* The SKETCH text is NOT that crisp. Sentinel §13.9 only greps for `parent.*content.*INCLUDES` — but both interpretations satisfy that grep.

**Mitigation.** SKETCH §3 must restate the design notes I.1.4 storage-cost-trade-off clause verbatim or paraphrase explicitly (e.g. *"intentional storage duplication — parent's `content` string is materialized to contain every child's text, NOT computed at read time from byte ranges"*). Sentinel §13.9 should extend to grep for a phrase like *"materialized"* / *"stored at parent"* / *"NOT computed from byte ranges"* to catch any builder who reaches for Interpretation A.

---

### C3 — CONFIRMED — Cross-sub-drop scope leakage: SKETCH §10 imports `summary_policy.*` config keys that belong to 5.5

**Attack** (per prompt 1 + §15.8).

**Failure case.** SKETCH §10 names config keys `summary_policy.token_floor`, `summary_policy.in_code_prose`, `summary_policy.per_kind`. These are CONFIG SCHEMA — where they live in the cascade is 5.5's scope per the DROP_5 container PLAN.md sub-drop 5.5 line: *"Source: POLYGLOT_GDD_DESIGN_NOTES.md Part XIV."* + design notes XIV.8 explicitly walks `summary_policy.token_floor` through the 7-layer cascade.

SKETCH §10 frames these as already-named SPEC keys without saying *"the config-cascade home for these keys is 5.5 scope; 5.1 only declares the rules, NOT the config keypaths."* Falsification angle: a builder absorbing §10 might extend SPEC §1.2.4 with TOML examples (`[summary_policy] token_floor = N`) — that's a 5.5 config-cascade clause, not a 5.1 summary-rule clause.

SKETCH §10's note line *"the `summary_policy.*` tuple sub-axes themselves... are defined in 5.2's §3.1.3 expansion"* addresses tuple sub-axes (5.2), but NOT the CONFIG-STORAGE keypath (5.5). The two are different: 5.2 is *"how is the rule surfaced in the per-spawn tuple"*; 5.5 is *"where do these keys live in TOML/DGraph cascade."* The SKETCH conflates them.

**Mitigation.** SKETCH §10 needs an explicit cross-sub-drop fence: *"5.1 names the RULES (token-count floor / in-code-prose skip / per-kind override). 5.2 defines the per-spawn tuple sub-axis surface for these rules. 5.5 defines the TOML / DGraph config-cascade storage home for these keys. 5.1's SPEC text uses prose-level names like 'token-count floor', NOT TOML keypath syntax like `summary_policy.token_floor`."* Without this, a builder will silently land 5.5 config-cascade content in 5.1.

---

### C4 — CONFIRMED — §6.8 LSP shipping size estimate "200MB-1GB" exceeds typical distribution channels

**Attack** (per prompt 5 + §15.3).

**Failure case.** SKETCH §7 (Tier A bundle) names: gopls + sourcekit-lsp + typescript-language-server + html-language-server + css-language-server + ruff + rust-analyzer + clangd. Design notes III.3.1 gives per-LSP sizes: gopls ~30MB, rust-analyzer ~80MB per arch, clangd ~100MB per arch, plus Node-bundle for typescript+html+css. Realistic per-arch totals:

- gopls 30 + rust-analyzer 80 + clangd 100 + Node runtime for ts/html/css (~80MB Node + ~50MB combined ts-server packages) + sourcekit-lsp (~150MB on non-macOS) + ruff (~20MB) = ~510MB **per arch**.
- × 4 arches (darwin-arm64, darwin-amd64, linux-amd64, linux-arm64) for brew/release manifest = potentially 2GB total release weight.

The "200MB-1GB" range design notes III.4 cites bottoms-out where rust-analyzer + clangd are EXCLUDED, but SKETCH §7 lists them as bundled subject to size budget — and that conditional is buried.

Falsification: Homebrew has soft caps and best practices that discourage formulae over ~250-500MB; package managers like apt typically expect <100MB per package with separate -extras. A 510MB-per-arch bundle WILL get scrutiny / rejection from distribution maintainers.

**Quoted design notes III.4**: *"Distribution-size note: the Hylla install package will be 200MB-1GB depending on which Tier-A LSPs ship by default. Acceptable given the alternative (user manually installs 10+ LSPs to use Hylla)."* — the rationale ("alternative is 10 manual installs") is a value statement; it does NOT address whether brew/apt MAINTAINERS will accept the formula at that size.

**Mitigation.** SKETCH §7 needs either (a) a smaller default Tier A (gopls + Node bundle + ruff + sourcekit-lsp; rust-analyzer + clangd moved to Tier B for default) OR (b) explicit acknowledgement in §7 that "Tier A defaults size to ~250MB per arch; per-LSP inclusion is itself a distribution-build-time decision subject to package-manager constraints, not a SPEC lock." Current §7 over-commits.

---

### C5 — CONFIRMED — §6.9 hierarchical-ID stability strategy silent on same-title-disambiguation

**Attack** (per prompt 6 + §15.4).

**Failure case.** SKETCH §8 names `<artifact_ref>/<file-path>/<section-slug-chain>/<paragraph-index>` and stable-slug-on-first-encounter. But two failure modes are unaddressed:

1. **Two sections share the same title under the same parent.** Example: a README has two "Overview" headings (one in §1, one in §3). Slug derivation `## Overview` → `overview` produces TWO siblings with the same slug → ID collision.
2. **Heading moved between parent sections.** `## Quick Start` originally under `## Installation`, later under `## Getting Started`. Stable-slug-on-first-encounter caches `quick-start` → but parent-slug-chain `installation/quick-start` vs `getting-started/quick-start` are now DIFFERENT IDs. The cached slug stabilizes only the leaf, not the chain. Hylla emits `kind=section-rename` per SKETCH §8, but section-rename presumes rename-of-leaf-title, not move-of-section.
3. **Same content in two artifacts.** Two artifacts both have `README.md` with `## Installation`; the IDs differ by `<artifact_ref>` prefix, so no collision — REFUTED. But SKETCH §8 doesn't say this explicitly.

Design notes XI.1 acknowledges *"Hierarchical-ID stability strategy at edge cases — what if multiple sections share a title? Disambiguate via index suffix (`quick-start-2`). Detailed handling at markdown-adapter drop."* — the disambiguation rule EXISTS in design notes (Part XI open-question) but is NOT in SKETCH §8.

**Mitigation.** SKETCH §8 must record at least the same-title disambiguation rule design notes XI.1 names (`quick-start-2` index suffix), and acknowledge that move-between-parents emits a separate `kind=section-move` edge distinct from `kind=section-rename`. If the planner intentionally defers these to the markdown-adapter drop, SKETCH §8 should NAME them as deferred explicitly, not stay silent.

---

### C6 — CONFIRMED — §6.10 token-cascade word-boundary fallback destroys semantic units

**Attack** (per prompt 7 + §15.5).

**Failure case.** SKETCH §9 says: *"if still too large, split at word boundary."* For a 600-token paragraph that has NO clause-boundary punctuation (rare but real — e.g. a code block embedded as a paragraph, a verse-style poetry line, a non-Western-punctuation text), splitting at word boundary chops mid-sentence, destroying the semantic unit the paragraph represents. A downstream search hit on `paragraph-0-split-1` returns a token-window with no grammatical edge; the LLM doing concept-extraction on it sees a fragment.

The cascade should STOP at clause-boundary and emit a "too-large paragraph" structural flag (warning + the consumer's choice: accept the over-token-budget node OR refuse ingest). Word-boundary fallback is a footgun: it ALWAYS produces a node; the node is potentially garbage; downstream pipelines don't know to skip it.

Counter-example concrete repro: ingest a CommonMark file with a single 600-token-equivalent paragraph that lacks `.`/`?`/`!`/`,`/`;` (e.g. URL list, embedded JSON, transliterated text with foreign punctuation). The cascade splits on whitespace — `paragraph-0-split-0` ends mid-URL or mid-JSON-key.

**Mitigation.** SKETCH §9 should be amended: *"Cascade: sentence boundary → clause boundary. If still too large, emit a `too_large_paragraph` warning + retain the full paragraph as one node (over budget); the consumer's review pipeline decides re-split strategy. Word-boundary splitting is NOT a default fallback — it destroys semantic units."*

Alternative mitigation: keep word-boundary fallback but mark the resulting nodes with `kind_metadata.split_at=word_boundary` so downstream concept-extraction can deprioritize / skip them.

---

### C7 — CONFIRMED — §1.2.4 in-code-prose skip default conflicts with EnrichmentMode user expectation; SKETCH text silent on composition

**Attack** (per prompt 8 + §15.6).

**Failure case.** SKETCH §10 doesn't state the EnrichmentMode composition rule. Design notes IV.4b is crisp:

> **Relationship to EnrichmentMode (SPEC §3.1.5)**: EnrichmentMode is artifact-level coarse; `summary_policy.*` is finer-grain per-kind. They compose. `enrichment_mode=full_enrichment` + `summary_policy.in_code_prose=skip` + `summary_policy.doc_files=summary_long_only` = structural + embeddings + concept-extraction + summaries on the configured kinds only.

A consumer setting `enrichment_mode=full_enrichment` reasonably EXPECTS docstrings to get LLM-summarized — "full enrichment" semantically reads as *"do everything you can to enrich"*. The §1.2.4.2 default (`in_code_prose=skip`) contradicts that expectation silently. SKETCH §10 does NOT state the composition rule, so a builder writing the SPEC text would land §1.2.4 without the EnrichmentMode-composes clause — and consumers WILL hit the surprise (DocstringBlock summaries missing despite `full_enrichment`).

**Mitigation.** SKETCH §10 must include the EnrichmentMode-composition clause explicitly. Add a §10.5 (or similar): *"Composition with EnrichmentMode: `summary_policy.*` rules compose with `enrichment_mode` from SPEC §3.1.5. `enrichment_mode=full_enrichment` enables the LLM call lane; `summary_policy.in_code_prose=skip` (default) keeps DocstringBlock OUT of that lane unless overridden. Concept-extraction + embedding still run regardless. To override: set `summary_policy.in_code_prose=generate` or `generate_if_token_count > N`."*

Without this, the SPEC text lands with a silent behavioral surprise.

---

### C8 — CONFIRMED — Catalog-OPEN clause undermines cross-language consistency; no enforcement of family-relationships

**Attack** (per prompt 14 + §15.10).

**Failure case.** SKETCH §3 says *"Catalog is OPEN per language-adapter drop. Each adapter emits its language's relevant subset; cross-language family relationships enable broadening/narrowing in queries."* But there's no mechanism enforcing that a Rust adapter can't emit a kind labeled `GoStruct`, or that a Go adapter can't invent `RustTrait`. Family-relationships (`Method is-a Function`) are mentioned but the SKETCH doesn't say WHERE these are stored, who validates new kind additions, or what prevents adapter authors from inventing arbitrary kinds that break cross-language joins.

Cross-prompt: prompt 17 — *"Hierarchical kind resolution (Method is-a Function) requires a registry"* — SKETCH §3 acknowledges hierarchical resolution but doesn't NAME the registry. Design notes XI.2 calls this out as an open: *"Hierarchical-kind taxonomy machinery — how is the Method is-a Function relationship encoded + queried? Needs SPEC clause."*

A Rust adapter emitting `RustImpl` (Rust-specific) is fine. A Rust adapter emitting `GoStruct` (cross-namespace pollution) is NOT — but the SKETCH provides no gate. Cross-language queries (`kinds_allow=[Function]`) only work if every adapter consistently emits is-a-Function kinds; without a registry, this is by convention only.

**Mitigation.** SKETCH §3 must add a "kind-registry" clause — even minimal: *"Cross-language kind hierarchy is stored in a Hylla-owned kind-registry (location: 5.1 declares prose; 5.4 or a later drop names the implementation package, e.g. `internal/kindregistry/`). Adapter-emitted kinds are registered at adapter init() time; the registry rejects kinds that conflict with existing names from a different language family. Cross-language family relationships (`Method is-a Function`) live in the registry."* This addresses prompt 17 simultaneously.

Note: the design notes Part V (concept registry) is concept-not-kind — different registry. Don't reuse that machinery for kinds without acknowledging the distinction.

---

### C9 — CONFIRMED — §14.11 §1.1.X numbering deferred to planner with no coordination across 5.4 / 5.5

**Attack** (per prompt 13 + §15.9).

**Failure case.** SKETCH §14.11 defers §1.1.X numbering: *"DEFERRED to planner Phase 1 (planner picks the next-available §1.1.X numbers based on current SPEC.md state)."*

But:
- 5.1 adds 2 §1.1.X invariants (LSP-required + distribution-bundles-LSPs + SQLite).
- 5.4 (per design notes VII.7) adds 1 §1.1.X invariant ("Hylla never runs tests").
- 5.5 (per design notes XIV.9) adds 1 §1.1.X invariant (config-git-trackable / TOML-canonical / DGraph-mirror-read-only / SQLite-NOT-for-config).

Sub-drops 5.1, 5.4, 5.5 are sequential per the `_BLOCKERS.toml` chain — 5.4 BLOCKED-BY 5.3 BLOCKED-BY 5.2 BLOCKED-BY 5.1 — so in principle 5.4 inherits the SPEC state after 5.1 lands. That serialization PREVENTS numbering collision at first glance.

BUT: if the dev later parallelizes 5.4 + 5.5 (per dev direction at any phase), or if a planner emits both invariants in one combined SPEC diff under one sub-drop, the deferred-to-planner rule offers no coordination. The SKETCH doesn't say *"5.1 takes §1.1.11 + §1.1.12; 5.4 will take §1.1.13; 5.5 will take §1.1.14, §1.1.15"* — it leaves each sub-drop's planner to pick locally.

Falsification: a deeper risk — if SPEC.md currently has §1.1.1 through §1.1.10 and 5.1 takes §1.1.11 + §1.1.12, then 5.4's planner reads the post-5.1 SPEC and takes §1.1.13. So far fine. But if 5.1 and 5.5 BOTH add a "SQLite-NOT-used" invariant (5.1 wants the blanket clause per §14.6; 5.5 wants the config-scoped clause per design notes XIV.9), without prior coordination 5.5's invariant either DUPLICATES 5.1's clause (redundant SPEC text) OR CONTRADICTS it (different scopes). C1 above is the same underlying issue.

**Mitigation.** SKETCH §14.11 should be tightened: *"5.1 reserves §1.1.11 + §1.1.12. 5.4 and 5.5 will each reserve subsequent §1.1.X slots in container-PLAN-coordination at their respective Phase 1. The SKETCH for each subsequent sub-drop names its expected §1.1.X numbers based on the SPEC state at the prior sub-drop's close."* Plus: SKETCH must explicitly say the SQLite invariant lands ONCE (5.1 only, narrowed scope per C1's mitigation) — not in 5.5 again.

---

### C10 — CONFIRMED — Never-use-ta-directly discipline has no sentinel enforcement

**Attack** (per prompt 12.)

**Failure case.** SKETCH §13.5 sentinels `grep -E 'NEVER USE ta DIRECTLY' SPEC.md` — checks the SPEC text has the prose. But there's no sentinel checking that future Go code (in any later drop) doesn't `import "ta"` or `import "github.com/...ta..."`. Drop 5.1 is markdown-only so today there's no enforcement gap, but the LOCK is a future-facing discipline — if every later drop's QA falsification omits the ta-import sentinel, a builder could accidentally pull ta in via go.mod and the discipline doesn't catch it until human review.

This is technically out of 5.1's scope (5.1 ships SPEC text, not Go), but the SKETCH §14.7 LOCK says "never use ta directly" — a LOCK without a mechanical check is honor-system only.

**Mitigation.** SKETCH §14.7 should add an enforcement obligation passed to a future drop: *"Sentinel obligation: every rebuild drop that introduces Go code MUST grep go.sum + go.mod for `ta` / `github.com/evanmschultz/ta` and fail if any match. 5.1 ships the SPEC prose; the import-gate sentinel becomes a per-drop sentinel obligation from DROP_6 onward (first drop that adds new Go code)."*

This converts an honor-system LOCK into a mechanically-enforceable rule.

---

### C11 — CONFIRMED — Single droplet 5.1.1 is QA-able as one builder pass — but acceptance bundles 9+ SPEC sections; ambiguous failure resolution

**Attack** (per prompt 18 + §14.1).

**Failure case.** SKETCH §14.1 locks single-droplet decomposition. SPEC §13.1-§13.14 sentinels grep for 14 distinct conditions across §6.2, §6.8, §6.9, §6.10, §1.2.4, §6.5, §6.6, §1.1.X, §6.1. If the builder lands 13 of 14 sentinels green but §13.6 (`grep -E '12 MVP languages' SPEC.md`) fails (e.g. builder wrote `"twelve MVP languages"` in prose), the QA fails — and the next builder pass must touch §6.5 area. That's a fix, fine.

But: if the builder's §6.2 catalog table is correct on tier-1 + tier-3 but mis-tiers a kind on tier-2 (e.g. `Defer` accidentally placed at tier-1), no sentinel catches that — the regex sentinels are TEXTUAL existence checks, not semantic-correctness checks. Build-QA-proof / build-QA-falsification rounds would need to do that work, but with a single-droplet decomposition, every QA failure roundtrips the FULL SPEC.md diff (potentially 500-1000 LOC per design notes XII.1) for one fix.

A multi-droplet decomposition (e.g. split into 5.1.1 = §6.2 catalog, 5.1.2 = §6.1 + §6.5, 5.1.3 = §6.8, 5.1.4 = §6.9 + §6.10, 5.1.5 = §1.2.4, 5.1.6 = §1.1.X invariants) would (a) parallelize across multiple builders if SPEC supports sub-section ordering, (b) localize QA-failure-fix loops, (c) reduce one builder's blast radius. Granted, droplets must serialize on the same file (SPEC.md), so true parallelism is bounded.

The §14.1 LOCK rationale (*"multi-droplet split adds no value when the file under change is a single file"*) is partially wrong: multi-droplet adds QA-failure-locality value even for one file, because each droplet's QA rounds touch a smaller diff.

**Mitigation.** SKETCH §14.1 should be re-evaluated. Either:

- Keep single droplet but ADD a sentinel-set that verifies semantic correctness of tier assignments (e.g. `grep -B2 -A2 'Tier 2' SPEC.md | grep -E '(Function|Method|Class|Interface|Struct)'` should be zero — those are tier-1 kinds that must NEVER appear in tier-2 lists). 6-8 additional semantic-cross-check greps would catch the most likely builder errors.
- OR split into 3-4 droplets where each droplet has its own SPEC-area focus + its own sentinels. Multi-droplet on one file is fine when builders are sequential (the file lock is the serializer).

Either path is acceptable; the current LOCK rules out the second option without considering it. The SKETCH doesn't reflect that trade-off being weighed.

---

## REFUTED attacks

### R1 — REFUTED — Tier boundary ambiguity (prompt 2)

**Attempted attack.** Construct a kind that's ambiguous between tiers (e.g. `ImportStatement` — tier-1 because symbol-level, or tier-2 because import-resolution-relevant?).

**Refutation.** Design notes I.3.1 places `Import` / `Use` / `Include` / `Require` / `From` UNDER tier-1 family "Imports." Tier-2 is reserved for analysis-substrate kinds (`Allocation` / `ResourceAcquisition` / `EarlyReturn` / `Panic` / `Defer` / `FunctionCall` selective / `Spawn`) — these are NOT import-related. `ImportStatement` is unambiguously tier-1 by family classification. The tier boundary IS crisp: tier-1 = symbol-level addressable units; tier-2 = sub-symbol analysis-substrate. An adapter author asking *"is this kind addressable as a top-level symbol?"* answers tier-1 / tier-2 / tier-3 unambiguously. The SKETCH §3 prose ("Symbol-level nodes; addressable units" vs "Sub-symbol nodes enabling graph-traversal heuristics") matches design notes.

No counterexample constructed.

### R2 — REFUTED — LSP-required falsifiability gap (prompt 4 + §15.5)

**Attempted attack.** SKETCH says "languages where an LSP is available" — niche dialects (e.g. Common Lisp via SLY/cl-lsp) where LSP exists but is unstable.

**Refutation.** SKETCH §14.5 explicitly LOCKS the invariant for languages "where an LSP is available." III.3.3 (Tier C) covers exactly this case: *"system-LSP-if-present, grammar-walk fallback"* — niche / outdated LSPs Hylla doesn't manage. Falsifiable invariant in SKETCH §11 reads *"a rebuild language-adapter drop that ships without LSP integration for languages where an LSP is available"* — for a niche Lisp with unstable LSP, the adapter ships with `Tier C` posture (uses if present, falls back to grammar-walk if absent). The invariant is NOT violated by the niche-language case. The invariant IS violated by, say, a Python adapter shipping without ruff/pyright integration on the first pass.

No counterexample constructed.

### R3 — REFUTED — Multi-LSP competing-implementation falsifiability (prompt 10)

**Attempted attack.** A language with TWO competing LSPs, one buggy.

**Refutation.** SKETCH §14.5 invariant is *"LSP integration for languages where an LSP is available"* — singular. Design notes III.3.1 / III.3.2 do name LSP choices (gopls, sourcekit-lsp, pyright OR ruff for Python, etc.) but at the SPEC level, the invariant requires that AN LSP integration exists, not a specific one. Per-language LSP CHOICE is a rebuild-drop decision per §11.2 (SPEC.md current state). A buggy LSP gets swapped for a better one in a subsequent drop; the invariant only fires if zero LSP integration ships when at least one is available.

No counterexample constructed.

### R4 — REFUTED — Tier-2 emission opt-in heterogeneity breaks cross-language analysis (prompt 16)

**Attempted attack.** Go adapter emits tier-2; Rust adapter waits; "find all allocations across all languages" works for Go but returns empty for Rust.

**Refutation.** SKETCH §4 says *"tier-2 emission is opt-in per adapter"* and design notes I.4 acknowledges *"Tier-2 kind catalog grows open-ended as use cases expand. Each kind ADD is its own rebuild drop."* The heterogeneity IS by design: Hylla ships per-language drops sequentially (design notes XII.2 DROP_16 Go, then DROP_17 TS, then DROP_18 Swift, second-wave DROP_22 Python, DROP_23 Rust...). Each adapter ships its tier-2 MVP set per design notes I.3.2 (`Allocation`, `ResourceAcquisition`, `ResourceRelease`, `EarlyReturn`, `Panic`/`Throw`, `Defer`/`Finally`, `FunctionCall` selective, `Spawn`). The "all languages" query is satisfied incrementally as adapters land.

The user-facing surprise (query returns empty until adapter ships) is a documentation issue, not a SKETCH-level falsification.

No counterexample constructed.

---

## EXHAUSTED attacks (attempted, no counterexample found)

### E1 — EXHAUSTED — §13 sentinel regex correctness (prompt 9)

Walked through each sentinel (§13.1-§13.14). Regexes are well-formed Go-style basic regex. `grep -E '^### §6\.2' SPEC.md` matches `### §6.2` (the SPEC.md heading style per the existing §6.1 / §6.5 / §6.6 headings I read in SPEC.md offset 530-580). `grep -E '(token_floor|in_code_prose|per_kind)' SPEC.md` returns ≥3 matches — relies on those 3 strings appearing distinctly. §13.13 `git diff SPEC.md | grep '^- ## '` checks no top-level deletion — assumes `git diff` format with `-` prefix for deleted lines and the heading style `## X` (which IS the SPEC.md heading style). All sentinels are mechanically reasonable. No counterexample found in the regex authoring itself.

(Note: I marked C2 as a different sentinel-completeness issue — content-duplication phrase grep is too loose to distinguish Interpretation A from B. That's a SEMANTIC sentinel gap, not a regex error.)

### E2 — EXHAUSTED — Tier-2 emission opt-in vs cross-language analysis (prompt 16)

See R4 above. The opt-in pattern + sequential per-language drop sequencing handles the heterogeneity by design.

### E3 — EXHAUSTED — Distribution-size brew/apt acceptability (prompt 15)

This overlaps C4 substantially. Without firm 2026-05-12 brew formula data via Context7, I can name the concern but cannot construct a CONCRETE counterexample with an actual rejected formula. The concern stands as risk-flagged via C4; cannot be promoted to additional CONFIRMED without empirical confirmation.

---

## Summary

**Verdict:** **pass-with-mitigations**.

The SKETCH captures the design-notes Part I / II / III faithfully and stays within the 5.1-vs-5.2-5.6 scope boundary on most fronts. The locked decisions (§14) absorb most blocking decisions. 11 CONFIRMED counterexamples identify specific text-level issues a builder absorbing the SKETCH into SPEC would replicate; each has a concrete mitigation that does not require restructuring 5.1.

**Most load-bearing CONFIRMED:**
- **C1** — the SQLite-NOT-used invariant directly contradicts `hylla-project.md:160`. Must narrow scope before SPEC lands. **HIGH SEVERITY** — falsifiable invariant lands wrong.
- **C7** — EnrichmentMode composition rule missing causes silent user surprise. **HIGH SEVERITY** — behavioral contract gap.
- **C8** — kind-registry mechanism unnamed; cross-language consistency by convention only. **HIGH SEVERITY** — catalog-OPEN clause undermines itself without it.
- **C3** — `summary_policy.*` keypath leakage into 5.1 risks landing 5.5 scope. **MEDIUM SEVERITY** — phrasing fix in SKETCH §10.

**Lower severity but worth fixing:**
- C2 (content-duplication phrasing), C4 (LSP bundle size), C5 (same-title disambiguation), C6 (word-boundary fallback), C9 (§1.1.X numbering coordination), C10 (ta-import sentinel deferred), C11 (single-droplet QA-failure-locality trade-off).

Recommended path: dev signs off on C1 + C3 + C7 + C8 (highest-leverage edits to the SKETCH) before planner Phase 1; other counterexamples land as either §14 LOCK refinements or planner-Phase-1 brief notes.

---

## Hylla Feedback

N/A — sketch-QA on a markdown-only drop touched only non-Go files (SKETCH.md, PLAN.md, SPEC.md, POLYGLOT_GDD_DESIGN_NOTES.md, hylla-project.md, WORKFLOW.md, CLAUDE.md, `_BLOCKERS.toml`, `.audit-allow.txt`). Hylla is Go-only today; the review needed no Hylla MCP queries. No fallback misses to record.
