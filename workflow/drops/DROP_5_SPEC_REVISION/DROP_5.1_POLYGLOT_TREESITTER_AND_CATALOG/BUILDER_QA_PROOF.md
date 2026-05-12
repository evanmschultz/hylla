# DROP_5.1 — Builder QA Proof

Append a `## Droplet N.M — Round K` section per QA pass. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build-QA (per droplet)" for shape.

## Droplet 5.1.1 — Round 1

- **Reviewer:** `go-qa-proof-agent` (opus)
- **Started:** 2026-05-12
- **Files under review:** `SPEC.md` (worktree root)
- **Diff base:** `00419af..3256d4f` (committed by builder as `feat(spec): drop 5.1 polyglot foundation + 3-tier catalog + lsp + invariants`)
- **Mage targets re-run:** None (markdown-only droplet; A12 trivially green; per task guidance "Do NOT run mage").

### Verdict: pass-with-notes

3 low-severity literal-token mismatches between SKETCH §13.2 / §13.4 sentinel grep patterns and actual SPEC.md wording. None blocks acceptance — the SEMANTIC content is fully present; only literal grep-token spelling/case drifts. Builder may either tighten the SPEC tokens to match the sentinels, or SKETCH-side accept the alternate spellings in a §14 note. Recommend: builder accepts the notes; orchestrator's call whether to spawn an R2 micro-fix or accept and move on.

### A-bullet trace (each A1-A15 → SPEC evidence)

#### F1 — A1 (§6.2 amended: 3-tier hierarchical catalog) — PASS

- **§6.2 heading** `### §6.2 3-tier hierarchical kind catalog` present at `SPEC.md:559`.
- **3-tier catalog tables** present at `SPEC.md:569-587` (Tier 1 code + doc tables) and `SPEC.md:595-606` (Tier 2 code + doc tables) and `SPEC.md:608-612` (Tier 3).
- **Content-duplication invariant prose** at `SPEC.md:616`: "Every tier-1 parent's `content` field INCLUDES the full text of its tier-2 and tier-3 children." Literal token `INCLUDES` (uppercase) present; loop-in-function analogy generalized.
- **§13.9 sentinel** `parent's.{0,30}content.{0,30}INCLUDES`: matches `SPEC.md:616` ("parent's `content` field INCLUDES" — gap measurements: "parent's " → " `content`" = 9 chars within 30; "content` field " → "INCLUDES" = 15 chars within 30).
- **Three MVP is-a relationships** all literal:
  - `SPEC.md:622`: `` `Method is-a Function` `` ✓
  - `SPEC.md:623`: `` `MatchArm is-a Pattern` `` ✓
  - `SPEC.md:624`: `` `Trait is-a Abstraction` `` ✓
- **Kind-registry clause** at `SPEC.md:628-637`: "Registry package: `internal/core/kindregistry/`"; "Adapter `init()` registers its emitted kinds + family memberships"; "Registry queryable via `kindregistry.IsA(Method, Function) → true`."
- **§13.15 sentinel** `kindregistry|kind.registry|kind registry`: 3 matches at lines 630, 632, 635.

#### F2 — A2 (§6.1 amended: LSP-required + tier-2 emission contract) — PASS

- **LSP-required clause** at `SPEC.md:555`: "**LSP-required-from-day-one for graph-creation correctness** (per §1.1.11): tree-sitter alone gives structural extraction within a file but cannot resolve cross-file references...". Names the `RefResolver` component, the `LSPPort`, and the Tier-A/Tier-B/Tier-C distinction.
- **Tier-2 emission contract** at `SPEC.md:557`: "**Tier-2 emission contract**: adapters MAY emit tier-2 analysis-substrate nodes... `summary_required=false` ... concept-tag inheritance from parent tier-1 node ... opt-in per adapter."
- **§13.7 sentinel** `LSP-required-from-day-one`: 2 matches at lines 27 (§1.1.11) and 555 (§6.1).

#### F3 — A3 (§6.5 amended: 12 MVP + 8 post-MVP) — PASS

- **§6.5 heading** at `SPEC.md:647`: `### 6.5 Language set — 12 MVP languages + 8 post-MVP languages`.
- **12 MVP enumerated** at `SPEC.md:649`: "Go, TypeScript, JavaScript, Python, Rust, Java, C, C++, C#, Swift, Kotlin, Ruby."
- **8 post-MVP enumerated** at `SPEC.md:651`: "PHP, Scala, Elixir, Bash, Lua, Dart, Zig, Haskell."
- **Always-supported doc-formats** at `SPEC.md:653`: "Markdown, HTML, JSON, YAML, TOML, SQL, plain text."
- **§13.6 sentinel** `12 MVP languages`: 2 matches at lines 647 (heading) and 649 (body).

#### F4 — A4 (§6.6 amended: doc-format table + research-spike + NEVER USE ta DIRECTLY) — PASS

- **§6.6 heading** renamed: `SPEC.md:657` reads `### 6.6 Doc-format adapters + ta-inspiration discipline`. This is the builder-flagged design-call rename. **No `##` heading was deleted** (git diff shows zero `^-## ` lines), only the prior `### 6.6` content was replaced. A13's sentinel §13.13 fires on `^-## ` only, so the `###` rename is permitted. Cross-checked against SKETCH §14 locks:
  - §14.7 (NEVER USE ta DIRECTLY): satisfied — phrase present at `SPEC.md:677` in the new §6.6 body.
  - §14.9 (research-spike named in §6.6): satisfied — research-spike subsection at `SPEC.md:671-673`.
  - §14.2 (3-tier persistence boundary): not affected by this rename.
- **Doc-format table** at `SPEC.md:663-667`: MVP / Post-MVP / Deferred rows present.
- **Research-spike clause** at `SPEC.md:673`: "A dedicated research-spike drop is required BEFORE any doc-adapter ships... Output: per-format implementation recommendation table."
- **NEVER USE ta DIRECTLY** at `SPEC.md:677`: literal phrase present, all-caps as required by SKETCH §13.5 / verbatim P5.
- **§13.5 sentinel** `NEVER USE ta DIRECTLY`: 1 match.

#### F5 — A5 (NEW §6.8: 3-tier LSP shipping strategy) — PASS

- **§6.8 heading** at `SPEC.md:696`: `### §6.8 LSP shipping strategy — 3-tier (Hylla-distribution-bundled by default)`.
- **Tier A table** at `SPEC.md:702-711` enumerating gopls / sourcekit-lsp / typescript-language-server / html-language-server / css-language-server / ruff / rust-analyzer / clangd with size-budget notes.
- **Tier B table** at `SPEC.md:715-721` (jdtls / omnisharp / kotlin-language-server / solargraph / intelephense).
- **Tier C clause** at `SPEC.md:725`: "system-LSP-if-present, grammar-walk fallback".
- **Hylla GO BINARY single-static** clause at `SPEC.md:698`: "The Hylla GO BINARY stays single + static (per §1.1.12)."
- **§13.2 sentinel** `^### §6\.8`: matches at line 696. Body tokens — see Note N1 below.

#### F6 — A6 (NEW §6.9: hierarchical-ID generation) — PASS

- **§6.9 heading** at `SPEC.md:727`: `### §6.9 Hierarchical-ID generation — ta-inspired (NOT ta-using)`. Literal phrase `ta-inspired (NOT ta-using)` present in heading (verbatim P4 satisfied).
- **Format** at `SPEC.md:731`: `` `<artifact_ref>/<file-path>/<section-slug-chain>/<paragraph-index>` ``.
- **Slug derivation** at `SPEC.md:735`: deterministic from heading title.
- **Stable-slug-on-first-encounter** at `SPEC.md:737`: "**Stability across renames — stable-slug-on-first-encounter**...". Includes `kind=section-rename` alias edge mechanism.
- **Same-title disambiguation** at `SPEC.md:739`: "first match → `overview`; second → `overview-2`; third → `overview-3`."
- **§6.6 cross-ref** at `SPEC.md:743`: "Cross-reference: the never-use-ta-directly discipline (§6.6) applies here..." — A15 cross-ref satisfied.
- **§13.3 sentinel** `^### §6\.9`: matches at line 727. Body tokens `hierarchical-ID` (line 729) + `stable-slug-on-first-encounter` (line 737) both present.

#### F7 — A7 (NEW §6.10: token-count-aware splitting cascade) — PASS

- **§6.10 heading** at `SPEC.md:745`: `### §6.10 Token-count-aware splitting cascade`.
- **Default 500 tokens** at `SPEC.md:749`.
- **Cascade steps** at `SPEC.md:751-754`: sentence boundary → clause boundary → KEEP THE PARAGRAPH INTACT + `metadata.split_exhausted=true` + `metadata.split_token_count=<N>`.
- **C15 absorption satisfied**: no new kind introduced; `Paragraph` retained; flag on metadata.
- **§13.4 sentinel** `^### §6\.10`: matches at line 745; body — `sentence boundary` PASS at line 752. See Note N2 below for `token-count-aware` body-token observation.
- **§13.16 sentinel** `split_exhausted`: 2 matches at lines 754 and 760.

#### F8 — A8 (§1.2.4 amended: three composable summary-policy rules) — PASS

- **Original sentence preserved** at `SPEC.md:36`: "rebuild MCP must measurably beat raw Grep on the library-name-lookup axis where Hylla currently loses (see `tillsyn/main/HYLLA_REFINEMENTS.md:30` — quantitative net-cost finding from droplet 2.3)." The pre-amendment soft-metric prose is intact; the policy rules are appended.
- **§1.2.4.1 Token-count floor** at `SPEC.md:37`: 50-token default, `summary_policy.token_floor` keypath.
- **§1.2.4.2 Skip-for-in-code-prose** at `SPEC.md:38`: full list of in-code-prose kinds (`DocstringBlock` / `CommentBlock` / `LicenseHeader` / `GoDoc-file-node` / `Pydoc` / `Rustdoc` / `Javadoc`); concept-tag + embedding still run; `summary_policy.in_code_prose` keypath with explicit value-enum.
- **§1.2.4.3 Per-kind override** at `SPEC.md:39`: `summary_policy.per_kind` keypath; Theorem / Paragraph examples.
- **§1.2.4.4 Tier-2 always skip-summary** at `SPEC.md:40`: covers tier-2 absorption from §14.4b R3 lock; independent of §1.2.4.2.
- **Scope fence** at `SPEC.md:41`: uses `§3.1.3` and `§3.1.X` SPEC-anchors only. **NO workflow drop-IDs** (`5.2`/`5.5`/`DROP_5.2`) appear. C2 absorption satisfied.
- **§13.10 sentinel** `(token_floor|in_code_prose|per_kind)`: 4 matches across lines 37, 38, 39, 41 (three distinct keypaths plus the scope-fence summary line).

#### F9 — A9 (NEW §1.1.11: LSP-required-from-day-one invariant) — PASS

- **§1.1.11** at `SPEC.md:27`: "LSP-required-from-day-one for graph creation." Body includes falsifiability clause "*Falsifiable: a rebuild language-adapter drop that ships without LSP integration...*"
- **Position**: immediately after §1.1.10 (line 26); before §1.2 (line 31). Slot matches DROP_5 container PLAN.md §1.1.X reservation (§1.1.11 → LSP-required).

#### F10 — A10 (NEW §1.1.12: distribution-bundles-LSPs / GO BINARY single-static) — PASS

- **§1.1.12** at `SPEC.md:28`: "Hylla DISTRIBUTION bundles LSPs; Hylla GO BINARY stays single-static." Body cites hylla-project.md:122 tenet. Falsifiability clause: "*Falsifiable: a CGO dependency introduced in the Hylla Go binary, OR an LSP binary embedded directly in the Go binary executable.*"
- **Position**: immediately after §1.1.11.

#### F11 — A11 (NEW §1.1.13: no SQLite under any condition) — PASS

- **§1.1.13** at `SPEC.md:29`: "Hylla does NOT use SQLite under any condition. SQLite explicitly NOT used." Both the descriptive phrasing AND the verbatim sentinel phrase `SQLite explicitly NOT used` (verbatim P1, §13.8) appear together.
- **Falsifiability breadth** (C14 absorption): "*Falsifiable: any SQLite import (`CGO mattn/go-sqlite3` OR pure-Go `modernc.org/sqlite` OR pure-Go `ncruces/go-sqlite3`), `//go:embed` of a SQLite binary, OR a transitive SQLite dependency via `go.sum` anywhere in Hylla source.*" — covers CGO + pure-Go + embed + transitive deps as required.
- **Position**: immediately after §1.1.12; §1.2 begins on the next line (31).
- **§13.8 sentinel** `SQLite explicitly NOT used`: 1 match.

#### F12 — A12 (`mage check` from `next/` exits 0) — PASS (trivial)

- SPEC.md is not in any `next/` Go build scope. No Go files touched. Per task guidance, mage was NOT re-run by QA; the trivially-green condition stands.

#### F13 — A13 (tree-shape: `## 6.` preserved + no `##` deletions) — PASS

- **§13.12 sentinel** `^## 6\. Polyglot tree-sitter ingestion`: matches at `SPEC.md:540`.
- **§13.13 sentinel** `git diff 00419af..3256d4f -- SPEC.md | grep -E '^-## '`: zero matches (verified via `rg '^\-## ' /tmp/spec_diff.patch` returning exit 1 / 0 matches).
- **`###` rename observation**: the diff DOES delete the prior `### 6.2 Language-neutral structural-node taxonomy` line, the prior `### 6.5 Initial language set (rebuild MVP)` line, and the prior `### 6.6 Markdown ingestion + the ta-inspiration source` line. These are `###` rename / replacement events. A13 specifies `## ` deletion only; `###` renames are permitted per sentinel §13.13 wording. **The §6.6 rename specifically was builder-flagged in worklog** as a design call; SKETCH §14 locks (§14.2 / §14.7 / §14.9) all verified intact in the new §6.6 body. Acceptable.

#### F14 — A14 (no v2/successor framing in additions) — PASS

- `rg -niF 'v2|version 2|next-gen|Hylla 2|successor|Mark II|revision 2' SPEC.md`: exit 1 / zero matches across the entire file. The `0.x.y forever` framing in §1.1.8 stands; no rename or replacement framing leaked in.

#### F15 — A15 (cross-section coherence + no orphans + no drop-IDs) — PASS

- **§1.1.X numbering matches container PLAN.md** §1.1.X slot reservation table (lines 91-93 of DROP_5/PLAN.md): §1.1.11 = LSP-required ✓, §1.1.12 = distribution-bundles-LSPs ✓, §1.1.13 = no-SQLite ✓.
- **§6.9 → §6.6 cross-ref** present at `SPEC.md:743`: "the never-use-ta-directly discipline (§6.6) applies here".
- **§1.2.4 forward-references** use SPEC §-anchors only: `§3.1.3` and `§3.1.X` (line 41). No `5.2` / `5.5` / `DROP_5.2` literals in SPEC additions.
- **Drop-ID-in-SPEC sentinel** `git diff 00419af..3256d4f -- SPEC.md | grep -E '^\+.*\b(DROP_)?5\.[1-6]\b'`: zero matches (verified via `rg '^\+.*\b(DROP_)?5\.[1-6]\b' /tmp/spec_diff.patch` returning exit 1 / 0 matches). **Important caveat**: this regex CAN false-positive on legitimate `§5.X` references to other SPEC sections. None observed in the diff; the only `5.X` patterns are SPEC §-anchor refs that don't match `\b5\.[1-6]\b` after grep wordboundary rules (`§5.X` doesn't have a leading word-boundary token before `5`). Manual scan of added lines confirms no workflow drop-IDs.
- **§6.2 → §6.6 cross-ref**: not present in §6.2. A15 PLAN.md wording says "Cross-references from §6.2 / §6.9 / §6.10 to §6.6 (never-use-ta-directly) are present" — interpreted as "from the §6.2/§6.9/§6.10 cluster collectively, the §6.6 cross-ref is present where ta-discipline applies." §6.9 (the ta-inspired ID generator) is the only one of the three that has natural ta-discipline relevance; §6.2 (the kind catalog) and §6.10 (the splitting cascade) have no ta linkage. The cross-ref placement is semantically correct.

### Notes (low-severity)

#### N1 (sentinel §13.2 literal-token drift)

SKETCH §13.2 body-token expectations: `body contains "Tier A" / "Tier B" / "Tier C" / "Hylla-distribution-bundled" / "single-static"`.

- "Tier A" / "Tier B" / "Tier C": PASS — all three present in §6.8 body tables at lines 702/715/725.
- "Hylla-distribution-bundled": appears in §6.8 **heading** (line 696) but the §6.8 **body** uses the descriptive phrase "DISTRIBUTION package bundles LSPs" (line 698) rather than the hyphenated literal. The heading is part of the §6.8 section content for any reasonable grep semantics, so this is borderline-pass — the literal token IS in §6.8 text, just in the heading not body prose.
- "single-static": appears in §1.1.12 (line 28) as `single-static`; §6.8 line 698 uses `single + static` (with spaces and a `+`). Different rendering of the same concept. §13.2 grep against §6.8 body would miss the literal token.

Severity: low. Either tighten §6.8 body to use the hyphenated forms `Hylla-distribution-bundled` and `single-static`, or accept that the concept is fully expressed across §1.1.12 + §6.8 with semantically equivalent wording.

#### N2 (sentinel §13.4 literal-token case/hyphen drift)

SKETCH §13.4 body-token expectation: `body contains "token-count-aware" + "sentence boundary"`.

- "sentence boundary": PASS — line 752.
- "token-count-aware": appears only in §6.10 **heading** (line 745) capitalized as `Token-count-aware`. The body never uses the lowercase hyphenated literal. `rg -i token-count-aware` matches only the heading. A case-sensitive sentinel-grep against body would miss; an `-i` case-insensitive grep would catch it in the heading.

Severity: low. Either tighten §6.10 body to use the literal `token-count-aware` token, or accept the heading match.

#### N3 (BUILDER_WORKLOG sentinel-self-audit reads slightly different from SKETCH)

The builder's self-audit checklist (`BUILDER_WORKLOG.md:38-50`) lists `` `parent's \`content\` field INCLUDES` `` as the §13.9 verbatim form. The SKETCH §13.9 actual grep regex is `parent's.{0,30}content.{0,30}INCLUDES` (the `\`...\`` backticks are not in the regex). Both interpretations satisfy at line 616. Builder's self-audit is over-specified relative to the actual sentinel, which is fine — the prose easily clears the actual regex.

Severity: low / informational. No action required.

### Cross-check vs SKETCH §14 deferrals (worklog vs scope)

- §14.13 (hylla-project.md SQLite hedge): DONE in hylla-planning repo R3; SPEC.md §1.1.13 stands clean — verified, no "supersedes" framing in line 29.
- §14.14 (LSP Tier-A specific manifest deferred): respected — §6.8 says "subject to per-arch distribution-size budget" without committing rust-analyzer/clangd to Tier A vs Tier B (lines 710-711).
- §14.15 (never-use-ta sentinel deferred to first language-adapter drop): respected — discipline LOCK recorded at §6.6 line 677-679; no import-grep sentinel attempted.
- §14.16 (kind-registry impl deferred to DROP_13): respected — §6.2 line 628-635 declares the contract only; "Go implementation lands at the first kind-emitting adapter drop (DROP_13 per §10.10)".

None of §14.13-§14.16 leaked into 5.1 scope. Clean.

### Unknowns

- **§10.10 cross-reference in §6.2 line 630** (`DROP_13 per §10.10`). `§10.10` is a SPEC section anchor — I did not deep-verify whether §10.10 actually exists and names DROP_13. Out of scope for A1-A15 mechanical checks; flagging here for orchestrator awareness in case downstream container-QA wants to chase it.
- **§14.4b tier-2-skip-summary lock vs §1.2.4.4**: SPEC.md §1.2.4.4 (line 40) lands the lock cleanly; matches SKETCH §14.4b R3 absorption. No issue, just noting that the original PLAN.md A8 enumerated three sub-rules (a/b/c) while the final SPEC has four (.1/.2/.3/.4). The fourth is the §14.4b lock; PLAN.md A8 mentions "(d) tier-2 always-skip-summary regardless of token count (concept-tag inheritance from parent; per §14.4b lock)" — so A8 anticipated 4 sub-rules. Consistent.

### Hylla Feedback

N/A — droplet 5.1.1 touched non-Go files only (`SPEC.md` is markdown). Hylla is Go-only today; no Hylla MCP queries were relevant for this proof review. All evidence gathered via `Read`, `Bash` (`rg` / `git diff`), and direct file inspection. No fallback misses to record.
