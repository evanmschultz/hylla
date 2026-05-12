# DROP_5.1 — Polyglot tree-sitter + 3-tier catalog + LSP requirements (SKETCH)

**Status:** draft 3 (R3 polish absorbs sketch-QA R2 mitigations 2026-05-12, no R3 QA round — mechanical absorptions only), authored 2026-05-12 by orch
**R3 source:** sketch-QA Round 2 proof `pass-with-notes` (3 minor: R2-1 line-number citations, R2-2 missing kind-registry sentinel, R2-3 missing tier-2-skip-summary §14 lock) + falsification `pass-with-mitigations` (4 confirmed: C12 SQLite citation-grounding gap, C13 kind-registry owner drop, C14 §1.1.13 falsifiability breadth, C15 too-large-paragraph kind catalog leakage). Dev correction during Phase 3 R2 discussion: C12's actual root cause is hylla-project.md:160 being a speculative SQLite-hedge (NOT actual Hylla planning) — `hylla-cloud-auth.md:57-65` rejects SQLite, and the `license-server` referenced as SQLite-likely is for Ro/Tillsyn (NOT Hylla). R3 absorption: cleaned up hylla-project.md:160 in the hylla-planning repo (drops SQLite hedge from Go stack line); SPEC §1.1.13 stands without "supersedes" framing. R3 mitigations: C12 → drop hylla-project.md citations from §11/§14.6b (hylla-project.md is now clean); C13 → §14.16 names DROP_13 as registry-scaffolding owner; C14 → §1.1.13 falsifiability mirrors §1.1.12 (embed + transitive deps); C15 → §9 uses `metadata.split_exhausted=true` on Paragraph, no new kind; R2-2 → §13.15 kind-registry sentinel; R2-3 → §14.4b tier-2-skip-summary lock. No R3 QA round per dev direction (mechanical only; same cost-curve as DROP_4 R3).
**R2 source:** sketch-QA Round 1 proof `pass-with-notes` (1 blocking F1 + 3 sentinel mismatches F2-F4 + 2 lower-sev) + falsification `pass-with-mitigations` (11 confirmed, 4 refuted, 3 exhausted). Dev correction during Phase 3 discussion: QA agents misframed C1 (SQLite scope — design notes Part XIV.3 supersede hylla-project.md:160; keep general invariant in 5.1, rephrase for breadth) and C7 (EnrichmentMode "composition" — content-duplication invariant means parent already summarizes docstring text; child skip is dedup not contradiction; rephrase §10 not add composition clause). R2 absorbs corrected mitigations + accepted §3+§4 polish: M1a* (rephrased general SQLite invariant; KEEP in 5.1), M7* (rephrased §10 per content-duplication model; no separate composition clause), M8 (kind-registry clause in §3.5), M3 (§10 keypath references → 5.5 cross-ref), M9 (§1.1.X slot pre-reservation in container PLAN), F2/F3/F4 sentinel regex fixes, C2 content-duplication phrasing tightening, C5 same-title positional index suffix, C6 word-boundary fallback → warning-emission, C11 single-droplet rationale tweak. Deferred: C4 LSP size budget (to LSP-shipping rebuild drop), C10 ta-import sentinel (to first language-adapter drop). Followup flagged: hylla-project.md:160 doc-update (out of 5.1 scope).
**Audience:** dev (R2 locks signed off) + planner subagent for Phase 1
**Source contracts:** `POLYGLOT_GDD_DESIGN_NOTES.md` Parts I, II, III + XII.3 entries scoped to 5.1; current `SPEC.md`. Design notes supersede `hylla-planning/hylla-project.md` where conflicts arise.
**Branch context:** `polyglot-foundation/` worktree; SPEC.md at worktree root is the amendment target; markdown-only drop

---

## §1. Goal

Amend `SPEC.md` to land the polyglot tree-sitter foundation as a single coherent SPEC delta. After 5.1:

- SPEC §6.2 expresses the **3-tier hierarchical kind catalog** (code-side + doc-side; tier 1 structural / tier 2 analysis-substrate / tier 3 opaque) replacing today's 6-monolithic-kind list.
- SPEC §6.1 declares the **per-language-adapter contract** including **LSP-required-from-day-one** for cross-file dep-graph correctness + **tier-2 emission contract**.
- SPEC §6.5 names the **12 MVP languages + 8 post-MVP languages**.
- SPEC §6.6 lists the **doc-format table** + names the **research-spike drop** + records the **never-use-ta-directly discipline**.
- SPEC NEW §6.8 names the **3-tier LSP shipping strategy** (Hylla-distribution-bundled by default; Hylla GO BINARY stays single-static).
- SPEC NEW §6.9 + §6.10 capture **hierarchical-ID generation** + **token-count-aware splitting** patterns.
- SPEC §1.2.4 expresses **three composable summary-policy rules** (token-count floor + in-code-prose skip + per-kind override).
- SPEC NEW §1.1.X invariants land **LSP-required-from-day-one** + **Hylla-distribution-bundles-LSPs / GO-BINARY-single-static / SQLite-NOT-used**.

5.1 is the foundational SPEC-revision sub-drop within the DROP_5 container — the kind taxonomy + LSP framing lands here so 5.2 (tuple kind-filter axes), 5.3 (concept extraction docs↔code edges), 5.4 (GDD modes), 5.5 (config), 5.6 (concept registry + shadow) can reference the catalog.

## §2. Boundary invariants — what 5.1 does NOT do

Each excluded item is its own sub-drop within DROP_5. Naming them here resolves "why not include X" attacks at sketch-QA cleanly.

- **§2.1 No §3.1.3 tuple-sub-axes expansion.** Goes to 5.2.
- **§2.2 No §1.1.7 explicit kind-filter rule.** Belongs in 5.2 where tuple sub-axes are defined. 5.1 defines the KIND taxonomy; 5.2 says how tuple FILTERS over it.
- **§2.3 No §4.11 docs↔code-edges reframe.** Goes to 5.3.
- **§2.4 No §4.1 `algo_metadata` JSON field addition.** Goes to 5.3 (part of the algo provenance reframe).
- **§2.5 No §6.3 bottom-up topological cascade order.** Goes to 5.3 (part of the ingest-cascade reframe).
- **§2.6 No §1.1.3 GDD primitives expansion.** Goes to 5.4.
- **§2.7 No file-write-mode / linter / formatter / test-never-Hylla.** Goes to 5.4.
- **§2.8 No config cascade (Part XIV).** Goes to 5.5.
- **§2.9 No §3.1.6 graph-registry confirmation.** Goes to 5.5 (where config cascade L3 is defined).
- **§2.10 No concept canonical-ID registry, no shadow impl, no algorithm registry deep detail.** Goes to 5.6.
- **§2.11 No Go code.** SPEC.md amendments only. `mage check` from `next/` remains trivially green.

## §3. SPEC §6.2 — 3-tier hierarchical catalog (the biggest change in 5.1)

Replaces the existing 6-kind monolithic taxonomy with:

- **Tier 1 — Structural (always persisted, always summarized via LLM).** Symbol-level nodes; addressable units; full enrichment (summary + embedding + concept-tag extraction + docs↔code edges).
- **Tier 2 — Analysis-substrate (persisted, NOT LLM-summarized).** Sub-symbol nodes enabling graph-traversal heuristics; concept-tag inheritance from parent tier-1 node.
- **Tier 3 — Opaque (lives inside parent's body_range, not separately persisted).** Loop counters, single-line expressions without resource semantics, syntactic noise.

**Content-duplication invariant** (applies across all tiers): every tier-1 parent's `content` field **INCLUDES the full text of its tier-2 and tier-3 children**. A Function's `content` = its entire `{ … }` body INCLUDING embedded docstrings, comments, loop bodies, allocation sites, function calls, etc. Tier-2 child nodes (and tier-1 doc-children like DocstringBlock) carry their OWN `content` field with their own text — a substring of the parent's content. Same text, two places: parent has it as part of its full body, child has it as its standalone unit. Intentional redundancy for queryability. Loop-in-function analogy generalizes universally (the loop's text lives in both the Function's `content` and the LoopStatement child's `content`).

**Hierarchical kind resolution**: kinds form an is-a hierarchy (`Method is-a Function`, `MatchArm is-a Pattern`, `Trait is-a Abstraction`). Kind queries (`kinds_allow=[Function]`) resolve to include all is-a-Function kinds.

**Kind registry — declared in SPEC, implementation in later drop**: the is-a hierarchy lives in a Hylla-internal kind-registry. SPEC declares: (a) registry exists at `internal/core/kindregistry/` package; (b) adapter `init()` registers its emitted kinds + family memberships at registration time; (c) catalog is OPEN per adapter — adapters add kinds — but family memberships are DECLARED in code, preventing cross-language drift; (d) registry queryable via `kindregistry.IsA(Method, Function) → true`. Actual implementation of the registry is a later rebuild-drop (not 5.1; not within DROP_5 SPEC-revision container at all). 5.1 only declares the registry's existence + contract in SPEC; the Go code lands when the first language-adapter drop materializes.

**Code-side, Tier 1 (structural)** — full table per design notes Part I.3.1:
- Module-level, Imports, Functions, Types, Values, ADT, Meta, Tests, Code-doc cross families.

**Code-side, Tier 2 (analysis-substrate)** — full table per design notes Part I.3.2. MVP set: `Allocation`, `ResourceAcquisition`, `ResourceRelease`, `EarlyReturn`, `Panic`/`Throw`, `Defer`/`Finally`, `FunctionCall` (selective), `Spawn`.

**Document-side** — full table per design notes Part I.3.3 + Part II. Tier 1 structural (`Document`, `Section`, `Heading`, `Paragraph`), Tier 2 specialized (`Citation`, `Equation`, `Figure`, `Table`, `CodeBlock`), Tier 1 paper-specific (`Theorem`, `Lemma`, `Proof`, etc.), Tier 1 code-doc cross (`README`-Section, `CHANGELOG`-Entry, etc.), Tier 3 in-text.

**Catalog is OPEN per language-adapter drop.** Each adapter emits its language's relevant subset; cross-language family relationships enable broadening/narrowing in queries.

## §4. SPEC §6.1 — per-language-adapter contract + LSP-required-from-day-one + tier-2 emission contract

Amend §6.1 to clarify:

- Each adapter registers Grammar + StructuralMapper + EnrichmentHooks + RefResolver (existing).
- **LSP-required-from-day-one for graph creation correctness**: tree-sitter alone gives structural extraction within a file but cannot resolve cross-file references (`Foo()` resolution), cross-package dep edges, or import-target resolution (TypeScript path aliases, Go vendoring, Python namespace packages). LSP-equivalent resolution required for the dep graph to be correct.
- **Grammar-walk-fallback exists** for languages without LSP support, with reduced precision on cross-file resolution; not the day-one default for Tier-A or Tier-B languages.
- **Tier-2 emission contract**: adapters MAY emit tier-2 nodes; tier-2 nodes carry `summary_required=false` flag; tier-2 nodes inherit concept-tag from parent tier-1 node; tier-2 emission is opt-in per adapter (an adapter that ships Go for example may emit `Allocation`/`ResourceAcquisition`/etc. as tier-2 from day one).

## §5. SPEC §6.5 — language set

Replace existing "initial language set" prose with:

- **12 MVP languages**: Go, TypeScript, JavaScript, Python, Rust, Java, C, C++, C#, Swift, Kotlin, Ruby.
- **8 post-MVP languages**: PHP, Scala, Elixir, Bash, Lua, Dart, Zig, Haskell.
- **Always-supported regardless of language tier**: Markdown, HTML, JSON, YAML, TOML, SQL, plain text (ride doc-adapter framework, not language-adapter framework).

## §6. SPEC §6.6 — doc adapters

Replace markdown-only framing with:

- **Doc-format table** (MVP: Markdown, HTML, RST, plain text; post-MVP: AsciiDoc, Org-mode, LaTeX, Jupyter Notebooks; deferred PDF per existing §11.13).
- **Research-spike drop** named as implementation-strategy gate before any doc-adapter ships. Planner researches `tree-sitter-markdown` quality, `tree-sitter-html`, `tree-sitter-rst`, `tree-sitter-latex`, `langchain-go` document loaders, `goldmark` Go markdown parser, ta's hand-rolled byte-walker pattern as inspiration. Output: per-format recommendation table.
- **Never-use-ta-directly discipline**: ta is one-way design study. No import, no dependency, no call from Hylla code. Patterns RE-IMPLEMENTED in Hylla. **Mechanical sentinel** (import-grep against `ta/` paths) deferred to the first language-adapter drop where Go imports actually land — 5.1 has no Go code so the sentinel has nothing to check. The discipline LOCK is recorded in SPEC now; sentinel enforcement arrives with the first import-bearing rebuild drop. (C10 deferral.)

## §7. SPEC NEW §6.8 — LSP shipping strategy (Hylla-distribution-bundled by default)

Add new §6.8 with the 3-tier shipping strategy:

- **Tier A (Hylla-distribution-bundled by default)**: gopls, sourcekit-lsp, typescript-language-server, html-language-server, css-language-server, ruff (LSP mode); rust-analyzer and clangd subject to per-arch distribution-size budget.
- **Tier B (Hylla-fetcher-installed on-demand via `hylla install lsp:<name>`)**: jdtls + JDK, omnisharp + .NET, kotlin-language-server, solargraph (Ruby), intelephense (PHP).
- **Tier C (system-LSP-if-present, grammar-walk fallback)**: niche / outdated LSPs not worth Hylla managing.

Hylla DISTRIBUTION package bundles LSPs as sibling files in the install package, distributed via brew/apt/pacman/scoop/Windows installer. Hylla GO BINARY itself stays single + static per hylla-project.md:122. Hylla manages LSP lifecycle: spawn-on-demand per language, `hylla update lsp:*`, version-compatibility checking, sandbox-per-LSP for isolation.

**Tier-A specific membership deferred** (C4): rust-analyzer (~80MB/arch) and clangd (~100MB/arch) are listed as "subject to size budget" in design notes Part III.3.1. 5.1 declares the 3-tier STRATEGY in SPEC; the specific Tier-A vs Tier-B partition for size-borderline LSPs is finalized at the LSP-shipping rebuild drop (after DROP_5 SPEC revision closes). 5.1's SPEC text covers the framework; the rebuild drop commits the specific bundle manifest.

## §8. SPEC NEW §6.9 — hierarchical-ID generation

Add new §6.9 with ta-inspired hierarchical-ID pattern:

- **Format**: `<artifact_ref>/<file-path>/<section-slug-chain>/<paragraph-index>`. Example: `github.com/me/foo@main/README.md/installation/quick-start/0`.
- **Slug derivation**: deterministic from heading title (`## Quick Start` → `quick-start`).
- **Stability across renames** via **stable-slug-on-first-encounter**: cache slug-from-title at first ingest; on subsequent ingest, prefer cached slug; emit `kind=section-rename` alias edge when title-derived slug changes; old IDs continue to resolve via aliases.
- **Same-title disambiguation (intra-file)**: when multiple sections share the same title within the same parent (e.g. two top-level `## Overview` sections in the same Markdown file), append a positional index suffix to occurrences after the first: first match → `overview`; second → `overview-2`; third → `overview-3`. File extension does NOT help here — cross-file same-title is already disambiguated by `<file-path>` in the ID; only intra-file conflicts need this rule. (C5 absorption.)
- **Format-agnostic**: HTML / RST / AsciiDoc all use the same pattern (different parser, same tier model + ID scheme).
- **NEVER USE ta DIRECTLY** discipline recorded inline (cross-reference to §6.6).

## §9. SPEC NEW §6.10 — token-count-aware splitting

Add new §6.10 with the splitting cascade:

- **Default**: 500 tokens per paragraph max (configurable per consumer).
- **Cascade**: if paragraph exceeds N tokens → split at sentence boundary (`. ` / `? ` / `! `) → if still too large, split at clause boundary (`, ` / `; `) → **if still too large, KEEP THE PARAGRAPH INTACT and set `metadata.split_exhausted=true` + `metadata.split_token_count=<N>` on the existing Paragraph node**, so the over-budget case is queryable for consumer review. (C6 absorption — word-boundary splits would destroy semantic units. C15 absorption R3 — using a metadata flag on the existing Paragraph kind rather than introducing a new `kind=too-large-paragraph` keeps the kind catalog clean; the flag is structural metadata, not a content type.)
- **Each split is a sibling node** under the parent section, indexed (`paragraph-0`, `paragraph-0-split-1`, etc.).
- **Tokenizer**: rebuild-drop decision (likely `tiktoken-go` or similar; named-but-not-locked here).

## §10. SPEC §1.2.4 — three composable summary-policy rules

Expand §1.2.4 with three composable RULES governing which nodes get their own dedicated LLM summary call. The rules apply ON TOP OF EnrichmentMode (§3.1.5) — EnrichmentMode is artifact-level coarse (which enrichments run at all); these rules are finer-grain per-kind (which nodes get their OWN summary call vs. coverage-via-parent).

**Context — content-duplication invariant matters here**: per §3 above, a tier-1 parent's `content` field INCLUDES the full text of its children (docstrings, comments, loop bodies, etc.). When the parent gets its LLM summary call per EnrichmentMode, the parent's content (including child text) is what the LLM sees — so child text IS already summarized via the parent's summary. The summary-policy rules below decide whether children ALSO get their OWN dedicated summary call (usually redundant, configurable per consumer).

- **§1.2.4.1 Token-count floor** — nodes below default 50 tokens of content skip the LLM summary call. Configurable per consumer.
- **§1.2.4.2 Skip-for-in-code-prose by default** — `DocstringBlock`, `CommentBlock`, `LicenseHeader`, `GoDoc-file-node`, `Pydoc`, `Rustdoc`, `Javadoc` blocks skip their OWN dedicated LLM summary call by default. Their text IS already covered by the parent tier-1 node's summary (per content-duplication invariant) — a separate summary on the child node would be a second LLM call on the same text, redundant and divergence-prone. Default skip; consumer can OPT IN to per-child-node summaries (rarely useful; available for consumers who want a separately-addressable summary of just the docstring). Concept-tag extraction + embedding STILL run on child nodes regardless of this rule.
- **§1.2.4.3 Per-kind override** — consumer config can override defaults per kind (e.g. enable summary on `Theorem` kind for academic-paper consumers; disable on `Paragraph` kind for terse-content consumers). Composable with the above two rules.
- **Tier-2 always skip-summary** regardless of token count. Concept-tag inheritance from parent tier-1 node. Same dedup logic — tier-2 child text is part of parent's content.

This is rules-in-prose. The per-spawn TUPLE sub-axis keypaths that surface these knobs (`summary_policy.token_floor`, `summary_policy.in_code_prose`, `summary_policy.per_kind`) are defined in 5.2's §3.1.3 expansion. 5.1 declares the rules; 5.2 declares how the rules are surfaced as tuple sub-axes; 5.5 declares where the values are stored (config cascade). Cross-sub-drop scope fence: 5.1 has the rules; 5.2 has the tuple syntax; 5.5 has the storage layer.

## §11. SPEC NEW §1.1.X hard invariants

Add three new falsifiable invariants. Slot reservation pre-locked at the DROP_5 container PLAN.md level (per M9): 5.1 owns §1.1.11 + §1.1.12 + §1.1.13.

- **§1.1.11 — LSP-required-from-day-one for graph creation.** Tree-sitter alone cannot resolve cross-file references; cross-package dep edges + import-target resolution depend on LSP-equivalent semantic info. *Falsifiable: a rebuild language-adapter drop that ships without LSP integration for languages where an LSP is available.*

- **§1.1.12 — Hylla DISTRIBUTION bundles LSPs; Hylla GO BINARY stays single-static.** Per hylla-project.md:122 the Go binary tenet holds; the distribution package carries LSPs as sibling files. *Falsifiable: a CGO dependency in the Hylla Go binary, OR an LSP binary embedded directly in the Go binary executable.*

- **§1.1.13 — Hylla does NOT use SQLite under any condition.** No SQLite for config storage, no SQLite for graph data, no SQLite for on-disk caches, no SQLite for test fixtures, no SQLite for any other purpose. Storage is DGraph; ephemeral state is in-memory or filesystem-as-files. This is a general invariant, not config-specific. *Falsifiable: any SQLite import (CGO `mattn/go-sqlite3` OR pure-Go `modernc.org/sqlite` OR pure-Go `ncruces/go-sqlite3`), `//go:embed` of a SQLite binary, OR a transitive SQLite dependency via `go.sum` anywhere in Hylla source.*

## §12. Droplet decomposition

**Single droplet 5.1.1.** The entire 5.1 scope is one SPEC.md diff; builder writes the diff in one pass.

### §12.1 Droplet 5.1.1 — SPEC.md amendments

- **Paths**: `SPEC.md` (worktree root).
- **Packages**: — (markdown only).
- **Acceptance**: each of §3-§11 above lands in SPEC.md per its specification; sentinels in §13 below pass mechanically.
- **Blocked by**: —.

## §13. Acceptance criteria + sentinel checks

Mechanical verification of the SPEC.md diff:

- **§13.1** `grep -E '^### §6\.2' SPEC.md` matches; section body contains "3-tier" and the catalog tables.
- **§13.2** `grep -E '^### §6\.8' SPEC.md` matches (NEW section); body contains "Tier A" / "Tier B" / "Tier C" / "Hylla-distribution-bundled" / "single-static".
- **§13.3** `grep -E '^### §6\.9' SPEC.md` matches; body contains "hierarchical-ID" + "stable-slug-on-first-encounter" + the ta-inspiration discipline phrasing. Builder commits the §6.9 section title or first sentence to include the literal phrase "ta-inspired (NOT ta-using)" so this sentinel is checkable. (F3 fix — earlier the sentinel demanded a literal token §6.9 prose didn't commit to.)
- **§13.4** `grep -E '^### §6\.10' SPEC.md` matches; body contains "token-count-aware" + "sentence boundary".
- **§13.5** `grep -E 'NEVER USE ta DIRECTLY' SPEC.md` returns ≥1 match (the discipline lock).
- **§13.6** `grep -E '12 MVP languages' SPEC.md` returns ≥1 match; the 12 language names are enumerated.
- **§13.7** `grep -E 'LSP-required-from-day-one' SPEC.md` returns ≥1 match (invariant lock).
- **§13.8** `grep -E 'SQLite explicitly NOT used' SPEC.md` returns ≥1 match (invariant lock).
- **§13.9** Content-duplication invariant phrase present in §6.2 prose: `grep -E "parent's.{0,30}content.{0,30}INCLUDES" SPEC.md` returns ≥1 match. Builder commits §6.2 prose to use the literal token "INCLUDES" (capitalized) so the sentinel matches. (F2 fix — earlier the sentinel didn't match the prose as written; now both sides aligned on "INCLUDES" as the load-bearing token.)
- **§13.10** Three summary-policy rules visible: `grep -E '(token_floor|in_code_prose|per_kind)' SPEC.md` returns ≥3 distinct matches.
- **§13.11** `mage check` from `next/` exits 0 (trivially green; SPEC.md edits don't touch Go code).
- **§13.12** `grep -E '^## 6\. Polyglot tree-sitter ingestion' SPEC.md` still matches (section header preserved; only sub-section content changed).
- **§13.13** No deleted SPEC headings — the existing §6 structure expands, not contracts. `git diff SPEC.md | grep -E '^-## '` returns zero matches. (F4 fix — git unified diff format is `-## ` not `- ## `; regex updated to match the actual diff format.)
- **§13.14** No `v2`/successor framing in 5.1's SPEC additions. Existing audit allow-list at worktree root applies.
- **§13.15** Kind-registry SPEC clause present: `grep -E 'kindregistry|kind.registry|kind registry' SPEC.md` returns ≥1 match in §6.2 (per §3.5 above). (R2-2 fix — adds sentinel for the §3.5 kind-registry clause added in R2.)
- **§13.16** `metadata.split_exhausted` flag mentioned in §6.10: `grep -E 'split_exhausted' SPEC.md` returns ≥1 match (per §9 above, C15 R3 absorption — flag-on-Paragraph replaces the prior `kind=too-large-paragraph` framing).

## §14. Locked decisions — Round 1 (2026-05-12)

- **§14.1 Single droplet** — LOCKED: one SPEC.md diff in one builder pass. SPEC-amendment drops are markdown-only; multi-droplet split adds limited value when the file under change is a single file. **Trade-off acknowledged (C11)**: multi-droplet would add QA-failure-locality (a regression in one section localizes to one droplet). Mitigated here by build-QA falsification's mandatory section-by-section walk of the SPEC diff — a regression in §6.2 doesn't go undetected just because §6.9 also changed in the same droplet. Single droplet retained for SKETCH simplicity; if build-QA finds the trade-off was wrong, R2 builder can split.
- **§14.2 3-tier model boundary at "what gets persisted"** — LOCKED: tier 1 + tier 2 persist as nodes; tier 3 lives inside parent's body_range text. Per design notes Part I.1. No tier-2 LLM summary (concept-tag inheritance only).
- **§14.3 Content-duplication invariant** — LOCKED: parent content INCLUDES child text. Per design notes Part I.1.4 + content-duplication-invariant commit.
- **§14.4 In-code-prose default skip-summary** — LOCKED: `DocstringBlock` + `CommentBlock` + `LicenseHeader` + `GoDoc-file-node` (+ language equivalents) skip LLM summary by default. Per design notes Part I.2.2. Concept-extraction + embedding still run.
- **§14.4b Tier-2 always skip-summary** — LOCKED R3 per R2-3 absorption: tier-2 analysis-substrate nodes (`Allocation`, `ResourceAcquisition`, `ResourceRelease`, `EarlyReturn`, `Panic`/`Throw`, `Defer`/`Finally`, `FunctionCall`-selective, `Spawn`, etc.) always skip their OWN dedicated LLM summary call regardless of token count. Concept-tag inheritance from parent tier-1 node. Per design notes Part I.2.3 (distinct from Part I.2.2 in-code-prose default — different scope, both apply). Separate from §14.4 because tier-2 is structural-not-prose; the LOCK trace is cleanest when split.
- **§14.5 LSP-required-from-day-one** — LOCKED as §1.1.X invariant. Per design notes Part III.2. Cross-file dep-graph correctness depends on LSP-equivalent resolution.
- **§14.6 Hylla-distribution-bundles-LSPs / Go-binary-single-static** — LOCKED as §1.1.12 invariant per §11 above. Per design notes Part III.3. Hylla GO BINARY tenet from hylla-project.md:122 holds; LSPs ship as sibling files in the install package.
- **§14.6b No SQLite anywhere** — LOCKED as separate §1.1.13 invariant per §11 above. Per dev policy direction 2026-05-12 + design notes Part XIV.3 (rejects SQLite within config-cascade discussion; the policy direction generalizes to all Hylla use). The rule is GENERAL — no SQLite for graph data, on-disk caches, test fixtures, or any other purpose. **Trace**: SQLite was never planned for any concrete Hylla use. `hylla-cloud-auth.md:57-65` rejects SQLite for the auth server (uses Postgres). The license server (referenced in `hylla-cloud-auth.md:21`, for Ro/Tillsyn) is the only place SQLite might be planned and it is NOT Hylla. `hylla-planning/hylla-project.md:160` previously carried a speculative SQLite hedge ("no CGO via `modernc.org/sqlite` for any local SQLite needs") — that line was cleaned up in the hylla-planning repo during R3 absorption (commit `docs(hylla-project): drop sqlite hedge from go stack line`). SPEC §1.1.13 now stands without "supersedes" framing — the invariant is the project's actual policy, not a correction of an earlier framing.
- **§14.7 Never-use-ta-directly** — LOCKED. Per design notes Part VI.5. ta is one-way design study; no import/dependency/call.
- **§14.8 12 MVP + 8 post-MVP language set** — LOCKED. Per design notes Part III.1.
- **§14.9 Doc-adapter implementation strategy deferred to research-spike** — LOCKED: 5.1 NAMES the spike; actual implementation choice is the spike's deliverable in a later drop. Per design notes Part VI.2.
- **§14.10 Tokenizer choice deferred** — LOCKED: 5.1 NAMES the splitting cascade; actual tokenizer is rebuild-drop decision. Likely `tiktoken-go` or similar; not pinned in SPEC.
- **§14.11 §1.1.X numbering pre-reserved at DROP_5 container level** — LOCKED R2 per M9: 5.1 owns §1.1.11 (LSP-required), §1.1.12 (distribution-bundles-LSPs / Go-binary-single-static), §1.1.13 (no-SQLite). 5.4 owns §1.1.14 (never-run-tests; planner Phase 1 confirms). 5.5 owns §1.1.15 (config TOML-canonical-git-trackable; planner Phase 1 confirms). DROP_5 container PLAN.md records the reservation. Sequential `_BLOCKERS.toml` chain prevents conflict but pre-reservation makes builder Phase 4 invariant-numbering deterministic. (M9 absorption.)
- **§14.12 NO Go code in 5.1** — LOCKED. SPEC.md amendments only.
- **§14.13 hylla-project.md SQLite hedge cleanup DONE R3 in hylla-planning repo** — LOCKED R3 per C12 dev-correction. The `hylla-planning/hylla-project.md:160` SQLite hedge ("no CGO via `modernc.org/sqlite` for any local SQLite needs") was a speculative residue from older framing — never described actual Hylla planning. Cleanup committed in hylla-planning repo (`docs(hylla-project): drop sqlite hedge from go stack line`) as part of R3 absorption. Sweep confirmed no other Hylla-relevant SQLite mentions in hylla-planning — `license-server.md` SQLite mentions are for Ro/Tillsyn's license server (NOT Hylla); `ro-email-project.md` SQLite mentions are for ro-email product (NOT Hylla). Hylla docs now align: no SQLite anywhere.
- **§14.14 LSP Tier-A specific bundle manifest deferred to LSP-shipping rebuild drop** — LOCKED R2 per C4: 5.1's SPEC commits the 3-tier shipping STRATEGY; the specific Tier-A vs Tier-B membership for size-borderline LSPs (rust-analyzer, clangd) is the LSP-shipping rebuild drop's deliverable, not 5.1.
- **§14.15 Never-use-ta sentinel deferred to first language-adapter drop** — LOCKED R2 per C10: 5.1 has no Go code; the import-grep sentinel makes sense at the first import-bearing rebuild drop. Discipline LOCK is recorded in SPEC now; sentinel enforcement arrives later.
- **§14.16 Kind-registry implementation deferred to DROP_13 (first kind-emitting drop)** — LOCKED R3 per C13 absorption: 5.1 declares `internal/core/kindregistry/` registry EXISTS in SPEC + contract (adapter `init()` registers family memberships; queryable via `kindregistry.IsA`). **DROP_13** (Markdown doc-adapter, first kind-emitting drop per design notes XII.2) scaffolds the registry Go package. DROP_14/15 (HTML/CSS doc-adapters) + DROP_16-18 (Go/TS/Swift language-adapters) consume the registry via the same `init()` registration pattern. 5.1 is SPEC text only.

## §15. What sketch-QA should attack

When the sketch-QA pair fires (proof + falsification), useful attack vectors:

- **§15.1 Is the 3-tier catalog actually well-defined?** Are tier-1 / tier-2 / tier-3 boundaries crisp enough that an adapter author can place a new kind unambiguously?
- **§15.2 Is the content-duplication invariant well-defined?** Specifically: does "parent contains child text" mean the parent's text is the file substring of its byte range (which naturally contains children), or does the parent have a DISTINCT content field that explicitly mirrors children? If the former, storage is once; if the latter, storage is duplicated. Design notes Part I.1.4 lean duplicated — confirm that's the actual model.
- **§15.3 Does the §6.8 LSP shipping strategy survive distribution-size scrutiny?** Tier-A bundle could grow to 1-2GB across platforms (per design notes III.3.4 size note). Is that acceptable for brew/apt distribution?
- **§15.4 Is the §6.9 hierarchical-ID stability strategy actually stable?** What happens when two sections share the same title? When a heading is moved between parent sections? When the same content appears in two artifacts?
- **§15.5 Is the §6.10 token-count cascade overspecified?** Specifically the word-boundary fallback — is that ever a sensible split, or should the cascade STOP at clause-boundary and emit a "too-large paragraph" warning?
- **§15.6 Does §1.2.4 conflict with EnrichmentMode (DROP_4)?** EnrichmentMode is artifact-level coarse; summary_policy is finer-grain per-kind. They should compose. Does the SPEC text make the composition explicit?
- **§15.7 Are tier-2 kinds defined sharply enough to be useful?** `ResourceAcquisition` covers file/socket/conn/mutex — but how does the adapter KNOW a function call is a "resource acquirer"? Requires a registered-interesting-targets registry. Is that in scope for 5.1 or deferred?
- **§15.8 Cross-sub-drop scope leakage** — did 5.1's SPEC clauses accidentally include something that belongs in 5.2-5.6? Specifically check: did we land any tuple sub-axes (5.2 scope) by accident? Any docs↔code reframe (5.3 scope)? Any GDD primitive (5.4 scope)? Any config cascade (5.5 scope)? Any concept canonical-ID (5.6 scope)?
- **§15.9 SPEC §1.1.X numbering conflicts** — confirm new §1.1.X clauses don't collide with existing §1.1.1-§1.1.10 or with 5.4/5.5's later §1.1.X additions.
- **§15.10 Does the catalog OPEN clause undermine the catalog's usefulness?** If every adapter can add kinds, is there any cross-language consistency guarantee? Family relationships (Method is-a Function) help — confirm SPEC makes families load-bearing.
- **§15.11 Test-package convention for the existing DROP_3 tests** — 5.1 doesn't touch Go code, but does the SPEC text imply a convention DROP_3 doesn't currently honor? Cross-check.
- **§15.12 Distribution-size budget for Tier A** — what's the actual size budget? 200MB acceptable? 1GB acceptable? Design notes say "200MB-1GB" — pin or leave open?

## §16. Acceptance for sketch-QA close

Sketch is `done` when:

1. Dev signs off on §14 locked decisions (R1 done 2026-05-12; R2 mitigations signed off 2026-05-12 during Phase 3 R1 discussion; R3 polish + cleanup signed off 2026-05-12 during Phase 3 R2 discussion).
2. Sketch-QA proof + falsification rounds close with no unmitigated counterexamples. R1 closed `pass-with-notes` (proof, 6) + `pass-with-mitigations` (falsification, 11C+4R+3E). R2 closed `pass-with-notes` (proof, 3 minor) + `pass-with-mitigations` (falsification, 4C+3R+1E). **No R3 sketch-QA round** per dev direction 2026-05-12 — R3 absorbs only mechanical / prose-clarification mitigations + the hylla-project.md cleanup; same cost-curve discipline as DROP_4 R3.
3. Locked decisions in §14 absorb every blocking finding across R1 + R2. R3 absorption verified: C12 → §11 + §14.6b + §14.13 reframed without "supersedes" framing (hylla-project.md:160 cleaned up in hylla-planning repo); C13 → §14.16 names DROP_13 as registry-scaffolding owner; C14 → §1.1.13 falsifiability mirrors §1.1.12 (embed + transitive deps); C15 → §9 uses `metadata.split_exhausted=true` on Paragraph (no new kind); R2-1 → all hylla-project.md SQLite citations dropped (cleanup made them unnecessary); R2-2 → §13.15 kind-registry sentinel added; R2-3 → §14.4b tier-2-skip-summary lock added.
4. The planner agent can read `SKETCH.md` and produce a `PLAN.md` Planner section that fills droplet 5.1.1 with no ambiguity.

**Sketch phase status: DONE (R3 close, no further QA round).** Phase 1 planner spawn is the next move per dev approval.
