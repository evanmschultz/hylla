# DROP_5b — Builder Worklog

Append a `## Droplet N.M — Round K` section per build attempt. See `workflow/drops/WORKFLOW.md` § "Phase 4 — Build (per droplet)" for what each section should contain.

## Droplet 5b.1 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-15
- **Files touched:**
  - `SPEC.md` (worktree root) — §6.1 adapter contract bullet list: added 4 new port bullets.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` — state transitions: `todo` → `in_progress` → `done` for droplet 5b.1 row.

### SPEC.md edit — §6.1 adapter contract (lines 931-935, post-edit)

**Before** (§6.1 bullet list, 4 items):
```
- `Grammar` — tree-sitter `Language` instance.
- `StructuralMapper` — converts tree-sitter `Node` to language-neutral structural-node taxonomy (see §6.2).
- `EnrichmentHooks` — language-specific hooks for summary generation (e.g. Go's GoDoc extraction, Python's docstring extraction). Hooks default to a generic comment-extraction fallback.
- `RefResolver` — per-language reference resolution (calls `LSPPort` for languages with LSPs, falls back to grammar-walk for languages without).
```

**After** (§6.1 bullet list, 8 items — 4 existing + 4 new):
```
- `Grammar` — tree-sitter `Language` instance.
- `StructuralMapper` — converts tree-sitter `Node` to language-neutral structural-node taxonomy (see §6.2).
- `EnrichmentHooks` — language-specific hooks for summary generation (e.g. Go's GoDoc extraction, Python's docstring extraction). Hooks default to a generic comment-extraction fallback.
- `RefResolver` — per-language reference resolution (calls `LSPPort` for languages with LSPs, falls back to grammar-walk for languages without).
- `DepManifestParser` — reads language-specific dep manifests (`go.mod`, `requirements.txt`, `Cargo.toml`, etc.); emits Module nodes + declared-version `depends_on` edges (Pass 1 of §6.7 two-pass dep resolution).
- `StdlibDetector` — classifies an import path as stdlib vs third-party per language; used by Pass 2 of §6.7 dep resolution to route imports to the correct resolution target.
- `IDBuilder` — per-language node-ID construction; defines `BuildID(...)` using the language-specific separator convention (`.` for Python, `::` for Rust, `/` for Go package paths, etc.); implements §6.9 stable-slug-on-first-encounter at the per-language level.
- `TailSymbolFor` — per-language tail-symbol derivation from a node's ID; backing implementation for the `tail_symbol` field (see §6.7 for the cross-reference pointer).
```

### AC verification results

| AC | Criterion | Result |
|---|---|---|
| 1 | `rg "DepManifestParser" SPEC.md` ≥2 matches | PASS — 2 matches (§6.1:932, §6.7:1199) |
| 2 | `rg "StdlibDetector" SPEC.md` ≥2 matches | PASS — 2 matches (§6.1:933, §6.7:1202) |
| 3 | `rg "IDBuilder" SPEC.md` ≥1 match | PASS — 1 match (§6.1:934) |
| 4 | `rg "TailSymbolFor" SPEC.md` ≥2 matches | PASS — 2 matches (§6.1:935, §6.7:1227) |
| 5 | §6.1 bullet list remains prose bullets; no Go code stubs | PASS — all 4 new items are backtick-name + em-dash + one-line description |
| 6 | Builder re-anchored against current §6.1 before editing | PASS — Read lines 920-941 before Edit; edit point verified by read, not stale line-number memory |

**AC count: 6/6 PASS**

### Mage target run

- Target: `mage check`
- Result: Pre-existing `[PKG FAIL] github.com/evanmschultz/hylla/internal/adapters/lsp/gopls (0.00s)` is unrelated to SPEC.md markdown edit. Confirmed pre-existing by: (a) `git diff --name-only` shows only `SPEC.md` and `PLAN.md` changed (both markdown), (b) the gopls package failure occurs at `0.00s` indicating a compile-time issue predating this round, (c) all other packages PASS. This failure is not introduced by droplet 5b.1.

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md + PLAN.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only droplet.

## Droplet 5b.1 — Round 2

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Role:** Absorption pass — mechanical text refinement of 3 R1 QA findings (1 MEDIUM UN-1, 2 LOWs NIT-2.2 + NIT-2.3). Droplet state remains `done` from R1.
- **Files touched:**
  - `SPEC.md` (worktree root) — §6.1 adapter contract: edited lines 934-935 (IDBuilder + TailSymbolFor bullets).

### SPEC.md edit — §6.1 IDBuilder + TailSymbolFor (lines 934-935, R2 absorbed)

**Before** (R1 state, lines 934-935):
```
- `IDBuilder` — per-language node-ID construction; defines `BuildID(...)` using the language-specific separator convention (`.` for Python, `::` for Rust, `/` for Go package paths, etc.); implements §6.9 stable-slug-on-first-encounter at the per-language level.
- `TailSymbolFor` — per-language tail-symbol derivation from a node's ID; backing implementation for the `tail_symbol` field (see §6.7 for the cross-reference pointer).
```

**After** (R2 state, absorptions 1 + 2 + 3 integrated):
```
- `IDBuilder` — per-language ID construction strategy producing stable IDs for code-language symbols; consumed by structural ingest at §6.7.
- `TailSymbolFor(id)` — per-language tail-symbol derivation from a node ID; backing implementation for the `tail_symbol` field (§6.7).
```

**Absorption 1 (MEDIUM UN-1):** removed `; implements §6.9 stable-slug-on-first-encounter at the per-language level` from IDBuilder bullet. §6.9 confirmed doc-tier-only (heading-title slug caching for `doc.Section` / `doc.Paragraph` nodes). IDBuilder is for code-language symbols — cross-ref was a semantic stretch. Dev-approved option B wording adopted.

**Absorption 2 (LOW NIT-2.3):** added `(id)` parens to `TailSymbolFor` in §6.1 bullet. §6.7 at line 1227 uses `TailSymbolFor(id)` — §6.1 ↔ §6.7 now match.

**Absorption 3 (LOW NIT-2.2):** prose style shortened to match original §6.1 bullets. IDBuilder: removed multi-clause `;`-chain, replaced with single declarative phrase + §6.7 anchor. TailSymbolFor: removed verbose "see §6.7 for the cross-reference pointer" → terse `(§6.7)`. DepManifestParser + StdlibDetector (lines 932-933) not touched — already at appropriate concision level matching originals.

### Absorption cross-verification

| Absorption | Finding | Action | §6.x cross-ref verified? |
|---|---|---|---|
| 1 (UN-1) | IDBuilder §6.9 claim is semantic stretch | Dropped §6.9 ref; adopted option B wording | Yes — read §6.9 (lines 1260-1276); confirmed doc-tier-only |
| 2 (NIT-2.3) | TailSymbolFor parens drift §6.1 vs §6.7 | Added `(id)` parens | Yes — read §6.7 line 1227; `TailSymbolFor(id)` confirmed |
| 3 (NIT-2.2) | Prose style heavier than original §6.1 | Shortened both affected bullets | Yes — read original 4 bullets (lines 928-931) for style calibration |

### Mage target run

- Target: `mage check`
- Result: All packages PASS. 25 packages pass, 1 skip (`internal/ports`). No failures. (Note: R1 noted a pre-existing `internal/adapters/lsp/gopls` failure at 0.00s; R2 run shows `[PKG PASS] … lsp/gopls (9.53s)` — that pre-existing condition resolved independently; this R2 markdown edit cannot affect any Go package.)

### Hylla Feedback

N/A — R2 touched non-Go files only (SPEC.md is markdown). Hylla is Go-only today.

## Droplet 5b.2 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Files touched:**
  - `SPEC.md` (worktree root) — §4.1.1 heading + predicate block + field-semantics bullet + §4.2.2 new subsection + §7.1 bracket removal.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` — state transitions: `todo` → `in_progress` → `done` for droplet 5b.2 row.

### SPEC.md edits — §4.1.1 heading + predicate block (rows updated)

**Before** (§4.1.1 heading + code block, 5 predicates):
```
#### §4.1.1 Enrichment metadata — 5 sibling top-level scalar predicates

Every enriched graph node carries five sibling top-level scalar predicates for enrichment provenance and re-review management. These are NOT a JSON wrapper — they are flat, individually-indexed DGraph predicates matching the current-tree pattern for queryable scalar metadata:

```
enrichment_algo_provenance: string @index(hash) .
enrichment_algo_version:    string @index(hash) .
enrichment_review_due:      bool   @index(bool)  .
enrichment_last_reviewed_at: datetime            .
enrichment_review_pass:     int                  .
```
```

**After** (6 predicates, heading + intro updated, field-semantics bullet added for `enrichment_status`):
```
#### §4.1.1 Enrichment metadata — 6 sibling top-level scalar predicates

Every enriched graph node carries six sibling top-level scalar predicates for enrichment provenance, re-review management, and lifecycle status tracking. [...]

```
enrichment_algo_provenance: string @index(hash) .
enrichment_algo_version:    string @index(hash) .
enrichment_review_due:      bool   @index(bool)  .
enrichment_last_reviewed_at: datetime            .
enrichment_review_pass:     int                  .
enrichment_status:          string @index(hash) .
```
```

Field-semantics bullet added (after `enrichment_review_pass` bullet):
```
- `enrichment_status` — string lifecycle status of the enrichment record. Indexed for hot-path scheduler queries (§7.1). Values: `enriched` (node has completed enrichment; its output is available for downstream enrichment) and `enrichment_ineligible` (stub node — external artifact, stdlib module, or `is_external_non_ingested=true` target — treated as enriched for dep-set dispatch purposes per §7.1). The ready-queue scheduler (§7.1) reads this field to determine dep-set satisfaction; a node is dispatchable when ALL dep-set members carry `enrichment_status` of `enriched` or `enrichment_ineligible`.
```

### SPEC.md edit — §4.2.2 code.Block decomposition (new subsection)

**Before:** §4.2.1 ended at "The full 22-entry shape-enum is per `POLYGLOT_REQUIREMENTS_FOR_TA.md` §4.1. Concrete predicate sets per type [...] land in per-format adapter drops." followed immediately by `### §4.3 Algorithm registry`.

**After:** New `#### §4.2.2 code.* type family — language-neutral core + per-language extensions` subsection inserted between end of §4.2.1 and `### §4.3`. Content:

```
#### §4.2.2 code.* type family — language-neutral core + per-language extensions

The current Hylla tree bakes Go-specific fields (`visibility`, `build_goos`, `build_goarch`, `build_tags`, `go_version`, `receiver_type_id`) directly into `code.Block`. The rebuild decomposes this into two layers:

**Language-neutral core (`code.Block`):** Predicates universal to all code-corpus nodes regardless of language — `summary`, `docstring`, `tail_symbol`, `node_language`, `parent_id`, `enrichment_*` family (§4.1.1), and the structural graph edges (`code.contains @reverse`, `code.depends_on`, `code.depends_on_package`). Any predicate that a Go query, a Python query, and a TypeScript query all need lives here.

**Per-language extension types:** Language-specific predicates are separated into extension types that compose with the core:

- `code.GoBlock` — Go-specific: `visibility`, `build_goos`, `build_goarch`, `build_tags`, `go_version`, `receiver_type_id`.
- `code.PythonBlock` — Python-specific predicates (decorators, async marker, etc.); concrete predicate set landed in the Python adapter drop (DROP_16+).
- `code.TSBlock` — TypeScript-specific predicates (type parameters, access modifiers, declaration kind, etc.); concrete predicate set landed in the TS adapter drop (DROP_16+).
- Additional per-language extension types follow the same pattern as each language adapter drop lands.

The extension type shape (which predicates each carries) is **adapter-drop scope**, NOT SPEC scope — each per-language adapter drop (DROP_16+) owns its extension type's predicate set. The §6.1 adapter contract (per-language ingestion port) provides the `IDBuilder` port that each extension type's adapter must implement for consistent ID construction across languages.

Per Stream C §3 + §6.9: the core/extension decomposition is the structural foundation for polyglot correctness — no cross-language pollution of the universal query surface.
```

### SPEC.md edit — §7.1 bracket resolution

**Before** (SPEC:1351 pre-edit):
```
The enrichment dispatcher implements a ready-queue, not a level-by-level serial loop. A node N is dispatchable when ALL members of N's dep-set (per §6.3) are in enrichment status `enriched` or status `enrichment_ineligible`. `[FUTURE §4.1.1-status]`
```

**After** (bracket replaced with direct anchor):
```
The enrichment dispatcher implements a ready-queue, not a level-by-level serial loop. A node N is dispatchable when ALL members of N's dep-set (per §6.3) are in enrichment status `enriched` or status `enrichment_ineligible` (per §4.1.1).
```

### AC verification results

| AC | Criterion | Result |
|---|---|---|
| 1 | `rg "code\.GoBlock" SPEC.md` ≥1 match | PASS — 1 match in §4.2.2 (`code.GoBlock — Go-specific: ...`) |
| 2 | `rg "enrichment_status" SPEC.md` ≥2 matches: §4.1.1 predicate + §7.1 anchor | PASS — `rg "enrichment_status" SPEC.md` returns 2 line-matches (§4.1.1 predicate code-block line + §4.1.1 field-semantics bullet). §7.1 carries `(per §4.1.1)` as a cross-ref anchor pointer to the predicate definition — NOT an `enrichment_status` token match. AC threshold ≥2 satisfied. [Worklog corrections 2026-05-16: prior text (a) counted §7.1 `(per §4.1.1)` anchor as a third match (incorrect — anchor pointer, not token); (b) used redundant "×2 in bullet" enumeration (off-by-one vs default rg line-counting). Cleaned to canonical "2 line-matches" wording.] |
| 3 | `rg "\[FUTURE §4\.1\.1-status\]" SPEC.md` = 0 matches | PASS — bracket replaced with `(per §4.1.1)` |
| 4 | §4.1.1 predicate block now has 6 predicates | PASS — code block lines 477-482 have 6 entries including `enrichment_status: string @index(hash) .` |
| 5 | code.Block decomp prose names `code.GoBlock`, `code.PythonBlock`, `code.TSBlock` | PASS — §4.2.2 names all three as examples |
| 6 | Builder re-anchored against current §4.1.1 and §4.2 before editing | PASS — Read lines 455-544 before any Edit; §7.1 bracket re-found by Read at offset 1340 after prior edits shifted line numbers |

**AC count: 6/6 PASS**

### Mage target run

- Target: SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only droplet. No Go files touched. Repo-wide `mage check` runs at DROP_5 L1 close (Phase 6 step 1) only.

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md + PLAN.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only droplet.

## Droplet 5b.2 — Round 2

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Role:** Absorption pass — 2 mechanical text refinements (LOW NIT-1 + LOW NIT-2). Droplet state remains `done` from R1.
- **Files touched:**
  - `SPEC.md` (worktree root) — §4.2.1: added `code.*` type-family pointer-bullet after `paper.*` entry.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md` — R1 AC 2 result-text corrected with inline `[R2 correction]` annotation.

### Absorption 1 (LOW NIT-1) — §4.2.1 code.* pointer-bullet

**Before** (§4.2.1, after `paper.*` entry, before closing prose):
```
- **`paper.Paper`** — academic paper container.
- **`paper.Reference`** — cited external paper.

The full 22-entry shape-enum is per `POLYGLOT_REQUIREMENTS_FOR_TA.md` §4.1.
```

**After** (pointer-bullet inserted):
```
- **`paper.Paper`** — academic paper container.
- **`paper.Reference`** — cited external paper.

**`code.*` type family** — language-neutral core (`code.Block`) + per-language extensions per §4.2.2. Concrete predicates per language land in adapter drops (DROP_16+).

The full 22-entry shape-enum is per `POLYGLOT_REQUIREMENTS_FOR_TA.md` §4.1.
```

**Rationale:** §4.2.1 enumerates type families `doc.*` / `concept.*` / `paper.*`. §4.2.2 (added by R1) introduces the `code.*` family. A reader of §4.2.1 alone saw no mention of `code.*` as a type family. The pointer-bullet closes the enumeration gap without inlining concrete predicates (adapter-drop scope per YAGNI).

### Absorption 2 (LOW NIT-2) — BUILDER_WORKLOG.md R1 AC 2 result-text correction

**Before** (R1 AC table row 2, as written by R1 builder):
```
| 2 | `rg "enrichment_status" SPEC.md` ≥2 matches: §4.1.1 predicate + §7.1 anchor | PASS — ≥2 matches: predicate line in §4.1.1 code block + field-semantics bullet (×2 in bullet) + `(per §4.1.1)` anchor in §7.1 |
```

**After** (with inline `[R2 correction]` annotation):
```
| 2 | `rg "enrichment_status" SPEC.md` ≥2 matches: §4.1.1 predicate + §7.1 anchor | PASS — `rg "enrichment_status" SPEC.md` returns 2 line-matches (§4.1.1 predicate code-block line + §4.1.1 field-semantics bullet). §7.1 carries `(per §4.1.1)` as a cross-ref anchor pointer to the predicate definition — NOT an `enrichment_status` token match. AC threshold ≥2 satisfied. [Worklog corrections 2026-05-16: prior text (a) counted §7.1 `(per §4.1.1)` anchor as a third match (incorrect — anchor pointer, not token); (b) used redundant "×2 in bullet" enumeration (off-by-one vs default rg line-counting). Cleaned to canonical "2 line-matches" wording.] |
```

**Rationale:** The R1 result text conflated the `(per §4.1.1)` cross-ref anchor string in §7.1 with a third `enrichment_status` rg match. The anchor does not contain the token `enrichment_status`; it is a forward-reference pointer. The AC ≥2 threshold was satisfied by 2 genuine §4.1.1 token matches regardless, so this was a worklog-text cosmetic error only, not an AC failure.

### Mage target run

- Target: SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only absorption pass. No Go files touched.

### Hylla Feedback

N/A — R2 touched non-Go files only (SPEC.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today.

## Droplet 5b.2 — Round 3

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Role:** Absorption pass — NIT-1 §4.2.1 stub enumeration update. Dev investigated and confirmed NOT a YAGNI breach. Droplet state remains `done` from R1.
- **Files touched:**
  - `SPEC.md` (worktree root) — §4.2.1: heading update, intro reframe, pointer-bullet replacement with stub form.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md` — appended R3 section (this entry).

### SPEC.md edit 1 — §4.2.1 heading (line 509)

**Before:**
```
#### §4.2.1 Type families — doc.* / concept.* / paper.* (stubs)
```

**After:**
```
#### §4.2.1 Type families — doc.* / concept.* / paper.* / code.* (stubs)
```

**Rationale:** Heading now lists all four type families defined in §4.2.1, consistent with intro claiming four namespaces.

### SPEC.md edit 2 — §4.2.1 intro (line 511)

**Before:**
```
Hylla's polyglot graph defines three type-family namespaces beyond code nodes. Per-type concrete predicate enumeration is deferred to per-format adapter drops (DROP_16+); these stubs commit the namespace.
```

**After:**
```
Hylla's polyglot graph defines four type-family namespaces. Per-type concrete predicate enumeration is deferred to per-format adapter drops (DROP_16+); these stubs commit the namespace.
```

**Rationale:** "Three ... beyond code nodes" was contradictory once `code.*` was enumerated in §4.2.1 (added R2). Reframed to "four type-family namespaces" — accurate count, no exclusionary framing.

### SPEC.md edit 3 — §4.2.1 code.* entry (line 546 area)

**Before** (single-line pointer-only bullet from R2):
```
**`code.*` type family** — language-neutral core (`code.Block`) + per-language extensions per §4.2.2. Concrete predicates per language land in adapter drops (DROP_16+).
```

**After** (stub form matching doc.*/concept.*/paper.* pattern):
```
**`code.*` type family** (structural code nodes; language-neutral core + per-language extensions per §4.2.2):

- **`code.Block`** — language-neutral core block container (function, struct, method, class, etc.).
- **`code.GoBlock`** — Go-specific extension type.
- **`code.PythonBlock`** — Python-specific extension type.
- **`code.TSBlock`** — TypeScript / JavaScript extension type.

Concrete predicates per extension type land in adapter drops (DROP_16+) per §4.2.2.
```

**Rationale:** Stub form commits type names (same level as doc.*/concept.*/paper.* entries) without inlining concrete predicates (adapter-drop scope per §4.2.2 deferral). Structural parallelism with other three families now consistent.

### Post-edit verification

| Check | Result |
|---|---|
| Heading lists all 4 families | PASS — `doc.* / concept.* / paper.* / code.*` |
| Intro says "four type-family namespaces" | PASS — "beyond code nodes" removed |
| `code.*` sub-bullets match doc.*/concept.*/paper.* stub pattern | PASS — header + sub-bullets + deferral line |
| No concrete predicates inlined in stub entries | PASS — GoBlock/PythonBlock/TSBlock bullets are type-name stubs only; predicate details remain in §4.2.2 |
| §4.2.2 forward-pointer preserved | PASS — "per §4.2.2" in header + "per §4.2.2" in deferral line |
| DROP_16+ adapter-drop deferral preserved | PASS — "Concrete predicates per extension type land in adapter drops (DROP_16+) per §4.2.2." |

### Mage target run

- Target: SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only absorption pass. No Go files touched.

### Hylla Feedback

N/A — R3 touched non-Go files only (SPEC.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today.

## Droplet 5b.2 — Round 4

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Role:** Absorption pass — 2 NIT-1 form-class fixes for §4.2.1 universal-predicate-set 4-family completion + outro example parallelism. Droplet state remains `done` from R1.
- **Files touched:**
  - `SPEC.md` (worktree root) — §4.2.1 line 513 (universal-predicate-set sentence) + line 555 (outro example list).
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md` — appended R4 section (this entry).

### Absorption 1 (PRIMARY) — SPEC.md line 513: universal-predicate-set 4-family completion

**Before** (line 513, post-R3 state):
```
All `doc.*` / `concept.*` / `paper.*` types share the universal predicate set from §4.1 + §4.1.1 + §4.2 (including `enrichment_*` family and `node_language`).
```

**After** (Option b — planner-judged shorter/cleaner):
```
All four type families (`doc.*` / `concept.*` / `paper.*` / `code.*`) share the universal predicate set from §4.1 + §4.1.1 + §4.2 (including `enrichment_*` family and `node_language`).
```

**Rationale:** R3 updated heading + intro + stub-enumeration to include `code.*` as the 4th family. The universal-predicate-set sentence at line 513 was left behind, still citing only 3 families. §4.2.2 explicitly states `code.Block` carries `node_language` + `enrichment_*` (universal predicate set per §4.1.1 + §4.2 "carried by every node"). Option (b) chosen: "All four type families" is shorter and directly references the 4-family count established by the §4.2.1 heading.

### Absorption 2 (OPTIONAL COMPANION) — SPEC.md line 555: outro example 4-family parallelism

**Before** (line 555, post-R3 state):
```
Concrete predicate sets per type (e.g. `paper.Paper.doi: string @index(hash)`, `doc.Section.heading_level: int`) land in per-format adapter drops.
```

**After**:
```
Concrete predicate sets per type (e.g. `paper.Paper.doi: string @index(hash)`, `doc.Section.heading_level: int`, `code.GoBlock.visibility: string @index(hash)`) land in per-format adapter drops.
```

**Rationale:** The outro example list cited doc + paper only. After R3 added `code.*` stub enumeration to §4.2.1, the example list became a 2-of-4 asymmetry. Adding one `code.*` example (`code.GoBlock.visibility`) closes the parallelism gap without inlining concrete predicates for all types (adapter-drop scope preserved).

### Post-edit verification

| Check | Result |
|---|---|
| Line 513 now names all 4 families | PASS — "All four type families (`doc.*` / `concept.*` / `paper.*` / `code.*`)" |
| Line 555 example list includes `code.*` example | PASS — `code.GoBlock.visibility: string @index(hash)` added |
| No other §4.2.1 content damaged | PASS — re-read lines 509-556 before editing; only targeted lines changed |
| Both `doc.*`/`concept.*`/`paper.*` references in line 513 preserved | PASS — Option (b) retains all three in parenthetical clarifier |

### Mage target run

- Target: SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only absorption pass. No Go files touched.

### Hylla Feedback

N/A — R4 touched non-Go files only (SPEC.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today.

## Droplet 5b.3 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Files touched:**
  - `SPEC.md` (worktree root) — §6.2 Structural row: doc-namespace substitution (4 kind names prefixed). §4.2.1 `node_language` definition (line 515 area): inline code-vs-human-language clarification added. §6.5: `node_language` value domain disambiguation paragraph added.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` — state transitions: `todo` → `in_progress` → `done` for droplet 5b.3 row.

### Pre-edit re-anchor results

| Target | Cited line (pre-5b.3) | Actual current line (re-anchored) |
|---|---|---|
| §6.2 Structural row | ~965 (pre-5b) | 997 (after 5b.1 + 5b.2 edits) |
| §6.5 section start | ~1046-1054 (pre-5b) | 1078 (after 5b.1 + 5b.2 edits) |
| §4.2.1 `node_language` definition | 513-515 | 513-515 (unchanged by prior droplets) |

### SPEC.md edit 1 — §6.2 Structural row (row 73 obligation)

**Before** (§6.2 Document-side Tier 1 table, Structural row, line 997):
```
| Structural | `Document`, `Section`, `Heading`, `Paragraph` (content-heavy) |
```

**After** (doc-namespace prefixed, same row):
```
| Structural | `doc.Document`, `doc.Section`, `doc.Heading`, `doc.Paragraph` (content-heavy) |
```

Note: `Academic` and `Code-doc cross` rows (lines 998-999) left unchanged — those kind names (`Theorem`, `Lemma`, `README`-Section, etc.) are not yet in the `doc.*` namespace; deferred to per-format-adapter drops (DROP_16+) per OWNERSHIP_CONTRACT row 73.

### SPEC.md edit 2 — §4.2.1 `node_language` inline clarification (row 51 §4.2.1 sub-check)

**Before** (line 515):
```
**`node_language: string @index(hash) .`** — language identifier carried by every node: e.g. `en`, `es`, `zh`, `go`, `python`, `<empty>`. Language is a node attribute, NOT an ID prefix (per §6.9 ID-gen contract).
```

**After** (inline clarification appended to same sentence):
```
**`node_language: string @index(hash) .`** — language identifier carried by every node: e.g. `en`, `es`, `zh`, `go`, `python`, `<empty>`. Language is a node attribute, NOT an ID prefix (per §6.9 ID-gen contract). Code-corpus nodes store the programming language (`go`, `python`, `typescript`, etc.); doc-corpus nodes store the human language (`en`, `es`, `zh`, etc.); both use the same `node_language` predicate (per §6.5 catalog + Option K).
```

**Rationale:** The mixed-example (`en`, `es`, `zh`, `go`, `python`) in the pre-edit definition does not distinguish code vs human language domains. AC check requires disambiguation; added as a one-sentence inline clarification per PLAN.md row 51 scope instruction.

### SPEC.md edit 3 — §6.5 `node_language` value domain paragraph (row 51 §6.5 obligation)

**Before** (§6.5 end, after rationale sentence, before §6.6 heading):
```
MVP language set rationale: covers ~95% of production code volume across the open-source ecosystem. JVM coverage via Java + Kotlin (Scala post-MVP). .NET via C#. Apple via Swift. Systems via C / C++ / Rust. Scripting via Python / Ruby. Web via TypeScript / JavaScript.

### §6.6 Doc-format adapters + ta-inspiration discipline
```

**After** (disambiguation paragraph inserted between rationale sentence and §6.6):
```
MVP language set rationale: covers ~95% of production code volume across the open-source ecosystem. JVM coverage via Java + Kotlin (Scala post-MVP). .NET via C#. Apple via Swift. Systems via C / C++ / Rust. Scripting via Python / Ruby. Web via TypeScript / JavaScript.

**`node_language` value domain (code vs human language):** The language identifiers in this catalog (`go`, `python`, `typescript`, `rust`, etc.) are the values stored in `node_language` for code-corpus nodes (§4.2.1). Doc-corpus nodes use `node_language` to store human language values (`en`, `es`, `zh`, etc.). Both code-language and human-language values use the same universal `node_language` predicate — the distinction is by corpus type, not by predicate name (Option K per dev decision 2026-05-15; see §4.2.1 for predicate definition).

### §6.6 Doc-format adapters + ta-inspiration discipline
```

### AC verification results

| AC | Criterion | Result |
|---|---|---|
| 1 | `rg "doc\.Document" SPEC.md` ≥1 match in §6.2 table area | PASS — 1 match at line 997 (§6.2 Structural row) |
| 2 | Structural row shows `doc.Document` (not unprefixed) | PASS — line 997: `\| Structural \| \`doc.Document\`, \`doc.Section\`, \`doc.Heading\`, \`doc.Paragraph\` (content-heavy) \|` |
| 3 | `rg "node_language" SPEC.md` ≥3 matches after amendment | PASS — 4 matches: line 513 (universal-predicate-set sentence), line 515 (predicate definition + inline clarification), line ~1088 (§6.5 value-domain paragraph), line ~561 (code.Block universal-predicate bullet) |
| 4 | §6.5 amendment makes explicit code-language vs human-language dual use; predicate name is `node_language` (Option K) | PASS — §6.5 value-domain paragraph names both (`go`, `python`, `typescript` + `en`, `es`, `zh`) and preserves `node_language` predicate name |
| 5 | `Academic` and `Code-doc cross` rows retain unprefixed kind names | PASS — lines 998-999 unchanged: `Theorem`, `Lemma`, etc. + `README`-Section, etc. |
| 6 | Builder re-anchored against current §6.2 table and §6.5 positions before editing | PASS — rg confirmed §6.2 Structural row at line 997 and §6.5 start at line 1078; both Read-confirmed before Edit |

**AC count: 6/6 PASS**

### Mage target run

- Target: SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only droplet. No Go files touched. Repo-wide `mage check` runs at DROP_5 L1 close (Phase 6 step 1) only.

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md + PLAN.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only droplet.

## Droplet 5b.3 — Round 2

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Role:** Absorption pass — §6.2 Structural row canonical alignment with §4.2.1 doc.* type family. Droplet state remains `done` from R1.
- **Files touched:**
  - `SPEC.md` (worktree root) — §6.2 Structural row: 4-entry R1 form → 3-entry §4.2.1-canonical form.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md` — appended R2 section (this entry).

### Pre-edit re-anchor

Read SPEC.md lines 988-1000 (§6.2 table area) and lines 510-536 (§4.2.1 doc.* canonical) before editing.

### SPEC.md edit — §6.2 Structural row

**Before** (R1 state, line 997):
```
| Structural | `doc.Document`, `doc.Section`, `doc.Heading`, `doc.Paragraph` (content-heavy) |
```

**After** (§4.2.1-aligned, 3 entries):
```
| Structural | `doc.Doc`, `doc.Section`, `doc.Paragraph` (content-heavy) |
```

### Rationale

§4.2.1 at SPEC:517-521 defines the `doc.*` type-family canonical:
- `doc.Doc` — root container (not `doc.Document`)
- `doc.Section` — heading-anchored container (heading is an attribute of Section, not a separate type)
- `doc.Paragraph` — leaf prose block

No `doc.Heading` type exists in §4.2.1. R1 applied the prior AC verbatim (`doc.Document, doc.Section, doc.Heading, doc.Paragraph`) but flagged the §4.2.1 tension as Unknown. Dev resolution 2026-05-16: §6.2 conforms to §4.2.1 canonical. Two changes:

- `doc.Document` → `doc.Doc` (correct root container name per §4.2.1:519)
- `doc.Heading` dropped (heading is absorbed into `doc.Section` as the heading-anchored container per §4.2.1:520)

### Post-edit verification

| Check | Result |
|---|---|
| §6.2 Structural row contains `doc.Doc` | PASS — confirmed by Edit |
| `doc.Document` no longer in §6.2 Structural row | PASS — substituted out |
| `doc.Heading` no longer in §6.2 Structural row | PASS — dropped from enumeration |
| §4.2.1 canonical lines 517-521 unchanged | PASS — edits scoped to §6.2 only |
| §6.2-vs-§4.2.1 tension resolved | PASS — Structural row now uses exact names from §4.2.1 canonical |

### Mage target run

- Target: SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only absorption pass. No Go files touched.

### Hylla Feedback

N/A — R2 touched non-Go files only (SPEC.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today.

## Droplet 5b.3 — Round 3

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Role:** NIT absorption — CE-5b.3.R1-2 (LOW advisory) cross-ref pointer. Droplet state remains `done` from R1.
- **Files touched:**
  - `SPEC.md` (worktree root) — §6.2 Document-side Tier 1 table: italic below-table note (Option B) added after Code-doc cross row explaining Structural row's 3-entry canonical alignment to §4.2.1.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` — R3 absorption note appended to droplet 5b.3 scope bullet.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md` — R3 section appended (this entry).

### Cause

CE-5b.3.R1-2 (LOW advisory, raised in build-QA R1+R2): §6.2 Structural row was collapsed in R2 from 4 entries (`doc.Document`, `doc.Section`, `doc.Heading`, `doc.Paragraph`) to 3 canonical entries (`doc.Doc`, `doc.Section`, `doc.Paragraph`) to align with §4.2.1. The §6.2 table carried no in-spec pointer back to §4.2.1, leaving a reader scanning §6.2 to see a "truncated-looking" 3-entry Structural row next to Academic (8 entries) and Code-doc cross (5 entries) with no explanation of the canonical alignment.

### Pre-edit re-anchor

- Read SPEC.md lines 994-1001 (§6.2 Document-side Tier 1 table area): confirmed last table row (`Code-doc cross`) at line 999, blank at line 1000, `#### Tier 2` at line 1001.
- Read SPEC.md lines 517-521 (§4.2.1 `doc.*` canonical): confirmed "heading-anchored container" verbatim at line 520 for `doc.Section`.

### SPEC.md edit — §6.2 below-table note (Option B)

**Option selected:** B (below-table italic note) — carries the WHY explanation and is more discoverable than an inline parenthetical alone on the Family cell. Option A (inline parenthetical) would leave a reader guessing why 3 entries rather than 4.

**Before** (lines 999-1001):
```
| Code-doc cross (project docs) | `README`-Section, `CHANGELOG`-Entry, `API-Doc`-Function, `Tutorial`-Step, `RFC`-Section |

#### Tier 2 — Analysis-substrate (persisted, NOT LLM-summarized)
```

**After** (note inserted between table close and Tier 2 heading):
```
| Code-doc cross (project docs) | `README`-Section, `CHANGELOG`-Entry, `API-Doc`-Function, `Tutorial`-Step, `RFC`-Section |

*The Document-side Structural type-family is canonical at §4.2.1: `doc.Section` is the heading-anchored container per §4.2.1's definition, absorbing what would otherwise be a separate `Heading` entry — hence 3 entries instead of 4.*

#### Tier 2 — Analysis-substrate (persisted, NOT LLM-summarized)
```

**Rationale:** The note explains (a) WHERE the canonical authority lives (§4.2.1), (b) WHY `doc.Section` absorbs `Heading` (verbatim "heading-anchored container" language from §4.2.1), (c) WHY the count is 3 not 4. Additive — R2's 3-entry Structural row is preserved unchanged.

### Post-edit verification

| Check | Result |
|---|---|
| `rg "§4\.2\.1" SPEC.md` in §6.2 area | PASS — new italic note after line 999 contains `§4.2.1` (two occurrences) |
| §6.2 Structural row still `doc.Doc, doc.Section, doc.Paragraph` | PASS — row at line 997 not edited; R2 absorption preserved |
| Note wording references §4.2.1 + "heading-anchored container" + 3-vs-4 explanation | PASS — all three elements present in note text |
| `rg "doc\.Heading" SPEC.md` still 0 matches | PASS — no new `doc.Heading` introduced |

### Mage target run

- Target: SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only absorption pass. No Go files touched.

### Hylla Feedback

N/A — R3 touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today.

## Droplet 5b.4 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Files touched:**
  - `SPEC.md` (worktree root) — §3.1.3 `capability_tier.file_write_mode` table row (line 246): enum extended + stale note replaced.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` — state transition: `todo` → `done` for droplet 5b.4 row.

### Pre-edit re-anchor results

| Target | Cited line (pre-5b.4) | Actual current line (re-anchored) |
|---|---|---|
| §3.1.3 `file_write_mode` row | ~246 (pre-5b) | 246 (confirmed: `rg -n "file_write_mode" SPEC.md` → `SPEC.md:246`; Read at offset 238 confirmed table row) |

### SPEC.md edit — §3.1.3 file_write_mode row (line 246)

**Before** (line 246):
```
| `capability_tier` | `capability_tier.file_write_mode` | enum: `read-only-graph` / `shadow-metadata` / `hylla-applied` | `read-only-graph` | Sub-axis name + enum values registered here; mode semantics defined in §1.1.3 by a forthcoming GDD-primitives SPEC-revision drop — mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics |
```

**After** (line 246):
```
| `capability_tier` | `capability_tier.file_write_mode` | enum: `read-only-graph` / `shadow-metadata` / `hylla-applied` / `hylla-applied-with-tests` | `read-only-graph` | Sub-axis name + enum values registered here; mode semantics defined in §1.1.3 (landed in DROP_5.4) — mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics |
```

**Changes applied:**
1. (Row 78) Added `/ \`hylla-applied-with-tests\`` to the enum value list. Enum is now 4-value: `read-only-graph` / `shadow-metadata` / `hylla-applied` / `hylla-applied-with-tests`.
2. (Row 79) Replaced stale "mode semantics defined in §1.1.3 by a forthcoming GDD-primitives SPEC-revision drop — mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics" with "Sub-axis name + enum values registered here; mode semantics defined in §1.1.3 (landed in DROP_5.4) — mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics".

### AC verification results

| AC | Criterion | Result |
|---|---|---|
| 1 | `rg "hylla-applied-with-tests" SPEC.md` ≥2 matches | PASS — 2 matches: line 246 (§3.1.3 table row) + line 25 (§1.1.3 prose) |
| 2 | `rg "forthcoming GDD-primitives" SPEC.md` = 0 matches | PASS — 0 matches (exit code 1 from rg; stale text removed) |
| 3 | §3.1.3 table row note references "landed in DROP_5.4" | PASS — `rg "landed in DROP_5\.4" SPEC.md` returns 1 match at line 246 |
| 4 | Enum field format matches surrounding rows; all 4 values present | PASS — Read line 246 confirmed `enum: \`read-only-graph\` / \`shadow-metadata\` / \`hylla-applied\` / \`hylla-applied-with-tests\`` matching ` / `-separated backtick format of line 245 (`level`) and line 247 (`summary_lane`) |
| 5 | Builder re-anchored against current §3.1.3 table row position before editing | PASS — `rg -n "file_write_mode" SPEC.md` + Read at offset 238 confirmed line 246 before Edit |

**AC count: 5/5 PASS**

### Mage target run

- Target: SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only droplet. No Go files touched. Repo-wide `mage check` runs at DROP_5 L1 close (Phase 6 step 1) only.

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md + PLAN.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only droplet.

## Droplet 5b.4 — Round 2

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Cause:** CE-5b.4.R1-1 (LOW advisory from build-QA falsification R1) — internal contradiction in §1.1.3:21 prose created by R1's enum extension. R1 added `hylla-applied-with-tests` to §3.1.3 (making the enum 4 values) but left §1.1.3:21 claiming "the tuple enum names all three" — which implies 3 enum entries. Mode 3 is legitimately split into 2 variants; the prose was wrong, not the enum.
- **Files touched:**
  - `SPEC.md` (worktree root) — §1.1.3:21 single-line prose fix.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` — R2 absorption note appended to droplet 5b.4 scope block.

### SPEC.md edit — §1.1.3 line 21 (single-line prose fix)

**Before** (SPEC.md:21):
```
  The per-spawn `file_write_mode` sub-axis (§3.1.3) governs which write surface is available to an agent within a GDD flow. Three modes are defined; the tuple enum names all three; MVP ships modes 1 + 2 only; mode 3 is named as a planned future axis:
```

**After** (SPEC.md:21):
```
  The per-spawn `file_write_mode` sub-axis (§3.1.3) governs which write surface is available to an agent within a GDD flow. Three modes are defined; the tuple enum names all three modes, with mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`; MVP ships modes 1 + 2 only; mode 3 is named as a planned future axis:
```

**Wording rationale:** QA-recommended form used verbatim. The clause "names all three modes, with mode 3 split into two variants — `hylla-applied` and `hylla-applied-with-tests`" explicitly acknowledges the 4-value enum reality without changing any other semantic content. Per [[always-lean-clean-consistent]]: this is the cleanest consistent reading — it corrects the false implication (3 enum values) while preserving the mode-centric prose style of the surrounding §1.1.3 text.

### Verification results

| AC | Check | Result |
|----|-------|--------|
| 1 | `rg -n "names all three" SPEC.md` — old wording gone OR updated correctly | PASS — 1 match at line 21; match IS the new correct form ("names all three modes, with mode 3 split into two variants..."); old bare "names all three;" removed |
| 2 | §1.1.3:21 now consistent with §3.1.3:246 4-value enum reality | PASS — Read line 21 confirmed new wording explicitly names both mode-3 variants |
| 3 | `rg "hylla-applied-with-tests" SPEC.md` ≥2 matches (preserved from R1; +1 from R2) | PASS — 3 matches: lines 21 (R2 addition), 25 (§1.1.3 mode-3 definition), 246 (§3.1.3 table row) |
| 4 | SPEC.md:25 Mode 3 prose unchanged | PASS — Read lines 20-22 confirmed line 25 not touched; Mode 3 prose intact |
| 5 | SPEC.md:246 §3.1.3 row unchanged | PASS — confirmed by rg output showing line 246 unchanged |

**AC count: 5/5 PASS**

### Mage target run

- Target: SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only edit. No Go files touched. Repo-wide `mage check` runs at DROP_5 L1 close (Phase 6 step 1) only.

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md + PLAN.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only droplet.

## Droplet 5b.4 — Round 3

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Cause:** CE-5b.4.R2-1 (LOW advisory from build-QA falsification R2) — "variants" terminology introduced at SPEC:21 by R2 was not propagated to SPEC:25 (§1.1.3 Mode 3 definition bullet header) or SPEC:246 (§3.1.3 table cell note). All three sites must use consistent "two variants" terminology per `[[always-lean-clean-consistent]]` Rule 6 (asymmetry → align).
- **Files touched:**
  - `SPEC.md` (worktree root) — two edits: SPEC:25 header + SPEC:246 note text.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` — R3 absorption note appended to droplet 5b.4 scope block.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md` — R3 section appended (this entry).

### Pre-edit re-anchor

Read SPEC.md lines 18-27 (SPEC:21 anchor + SPEC:25 mode-3 bullet). Read SPEC.md lines 240-250 (SPEC:246 table row). Both targets confirmed at expected line numbers — prior R1/R2 edits did not shift §3.1.3 table or §1.1.3 bullet positions.

### SPEC.md edit 1 — SPEC:25 Mode 3 definition header

**Before** (line 25):
```
  - **Mode 3 — `hylla-applied` / `hylla-applied-with-tests` (PLANNED FUTURE; post-dogfood only).** The agent calls structural-edit primitives; ...
```

**After** (line 25):
```
  - **Mode 3 (two variants) — `hylla-applied` / `hylla-applied-with-tests` (PLANNED FUTURE; post-dogfood only).** The agent calls structural-edit primitives; ...
```

**Wording rationale:** `(two variants)` parenthetical inserted immediately after `Mode 3` and before the em-dash separator. Matches the canonical anchor at SPEC:21 ("mode 3 split into two variants") using the same concept-name "variants". Minimum-wording-change rule applied: only the header text is modified; the body of the Mode 3 bullet (structural-edit description, infrastructure required, estimate) is preserved verbatim.

### SPEC.md edit 2 — SPEC:246 §3.1.3 note text

**Before** (line 246 note column):
```
Sub-axis name + enum values registered here; mode semantics defined in §1.1.3 (landed in DROP_5.4) — mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics
```

**After** (line 246 note column):
```
Sub-axis name + enum values registered here; mode semantics defined in §1.1.3 (landed in DROP_5.4); `hylla-applied` and `hylla-applied-with-tests` are the two variants of mode 3 per §1.1.3 — mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics
```

**Wording rationale:** Variant-naming clause `; \`hylla-applied\` and \`hylla-applied-with-tests\` are the two variants of mode 3 per §1.1.3` inserted between the "landed in DROP_5.4" phrase and the "mode definitions are NOT inlined here" clause. The insertion point preserves the existing note structure (opening registration statement → clarification → negative gate → cross-ref). "two variants of mode 3" mirrors SPEC:21 canonical language. Pre-existing "mode definitions are NOT inlined here; cross-ref §1.1.3 for semantics" closing clause preserved verbatim.

### Verification results

| Check | Result |
|---|---|
| SPEC:21 wording unchanged (R2 anchor preserved) | PASS — Read lines 19-22; SPEC:21 not touched in R3; "with mode 3 split into two variants" text confirmed intact |
| SPEC:25 now contains "(two variants)" | PASS — Edit applied; Read line 25 confirms `**Mode 3 (two variants) — \`hylla-applied\` / \`hylla-applied-with-tests\` (PLANNED FUTURE; post-dogfood only).**` |
| SPEC:246 note now contains "two variants of mode 3" | PASS — Edit applied; Read line 246 confirms variant-naming clause present before existing "mode definitions are NOT inlined" clause |
| All three sites (SPEC:21 + SPEC:25 + SPEC:246) use "variants" / "two variants" consistently | PASS — canonical concept-name "variants" present at all three sites |
| `rg "forthcoming GDD-primitives" SPEC.md` = 0 | PASS — R1 absorption confirmed preserved; term absent from SPEC |
| `rg "hylla-applied-with-tests" SPEC.md` ≥3 matches | PASS — 3 matches: SPEC:21 (R2 addition), SPEC:25 (§1.1.3 mode-3 definition body), SPEC:246 (§3.1.3 table row note — R3 addition) |

### Mage target run

- Target: SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only absorption pass. No Go files touched.

### Hylla Feedback

N/A — R3 touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted for this markdown-only droplet.

---

## Droplet 5b.5 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Files touched:**
  - `SPEC.md` (worktree root) — 5 anchor sentences added at §1.1.7, §1.1.16, §3.1.3 Rule 4, Rule 5, Rule 6.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` — state transition: `todo` → `done` for droplet 5b.5 row.

### Scope

Add `§1.1.17`/`§7` cross-reference anchors to 6 SPEC sites (per OWNERSHIP_CONTRACT row 80). Trust sub-axis block (lines 271-278) was evaluated and skipped — purely declarative filter-value rules with no concurrent operation paths.

### Line re-anchoring

Builder re-found current line positions after 5b.1-5b.4 edits:
- §1.1.7: line 32 (unchanged from pre-5b vicinity estimate)
- §1.1.16: line 41 (unchanged from pre-5b vicinity estimate)
- Rule 4: line 267
- Rule 5: line 268
- Rule 6: line 269
- Trust sub-axis: line 271 — SKIP (purely declarative)

### Anchor wording rationale

Per-rule anchors chosen for Rules 4, 5, 6 (not a single shared anchor) because count requirement demands +5 new `§1.1.17` lines (25 pre → ≥30 post); shared anchor would yield only 3 new lines (25+3=28, fails AC 1). Per-rule gives exactly 5 new lines (25+5=30).

Wording form — structurally parallel across all 5 sites: `[Subject] run per §1.1.17 and §7.`

Placement — §1.1.7 and §1.1.16: inserted as new sentence before `*Falsifiable:*` clause. Rules 4/5/6: appended at end of each bullet.

### Edits applied (file:line, post-edit)

| Site | Post-edit line | Anchor wording |
|---|---|---|
| §1.1.7 | 32 | `All operation paths in this invariant — schema-rewriting, dynamic kind-filter application, and tools/list generation — run per §1.1.17 and §7.` |
| §1.1.16 | 41 | `All operation paths in this invariant — search-result filtering, graph-nav tunneling, and write-op scope enforcement — run per §1.1.17 and §7.` |
| Rule 4 | 267 | `Server-side filtering operations run per §1.1.17 and §7.` |
| Rule 5 | 268 | `Graph-nav tunneling operations run per §1.1.17 and §7.` |
| Rule 6 | 269 | `Dynamic-schema generation operations run per §1.1.17 and §7.` |
| Trust sub-axis | 271 | SKIPPED — declarative filter semantics, no concurrent operation paths |

### AC verification

| AC | Verification | Result |
|---|---|---|
| AC 1: `§1.1.17` count ≥ 30 | `rg -c "§1\.1\.17" SPEC.md` = 30 | PASS (25 pre-edit → 30 post-edit; +5 new lines) |
| AC 2: §1.1.16 includes `§1.1.17`/`§7` reference | SPEC:41 now contains `run per §1.1.17 and §7.` | PASS |
| AC 3: §1.1.7 includes `§1.1.17`/`§7` reference | SPEC:32 now contains `run per §1.1.17 and §7.` | PASS |
| AC 4: §3.1.3 Rules 4, 5, 6 each include `§1.1.17`/`§7` reference | Rules 4 (267), 5 (268), 6 (269) each have per-rule anchor | PASS |
| AC 5: No anchor re-states §1.1.17 invariant text | All 5 anchors are terse cross-refs; none restate "Hylla is concurrent by construction…" | PASS |
| AC 6: Builder re-anchored against current positions before editing | Confirmed via Read at lines 32, 41, 267-269 before editing | PASS |

### Mage target run

SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only droplet. No Go files touched.

### Hylla Feedback

N/A — droplet 5b.5 touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted.

## Droplet 5b.5 — Round 2

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Cause:** CE-5b.5.R1-1 (MEDIUM, FORCED) — trust sub-axis block (SPEC:271-278) was incorrectly skipped in R1. R1 judged the trust sub-axis as "purely declarative filter-value rules, no concurrent operation paths." That judgment was wrong: trust filtering IS server-side read filtering — `algo_provenance` allowlist/denylist matching and confidence threshold filtering all run on DGraph reads per §1.1.17 and §7. OWNERSHIP_CONTRACT §5 line 124 explicitly enumerates the trust sub-axis; §6 line 135 "Reads from DGraph" mandate; Rule 4 operational parallelism confirms. ROUTING-B (orchestrator extended scope per `[[always-lean-clean-consistent]]`): audit §1.1.2, §1.1.11, §1.1.14 for missing operation-path anchors.
- **Files touched:**
  - `SPEC.md` (worktree root) — 3 new §1.1.17/§7 anchors added: trust sub-axis (FORCED), §1.1.2 (ROUTING-B, operational), §1.1.11 (ROUTING-B, operational). §1.1.14 audited and skipped (ROUTING-B, purely declarative).
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` — R2 absorption note appended to droplet 5b.5 scope block.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md` — R2 section appended (this entry).

### Scope

**Part 1 — CE-5b.5.R1-1 (FORCED):** Add §1.1.17/§7 anchor at trust sub-axis block after Fail-loud overlap rule bullet.

**Part 2 — ROUTING-B audit:**
- **§1.1.2** — describes parser invocations (tree-sitter grammar registration, structural mapping, AST extraction). Operational. Anchored.
- **§1.1.11** — describes LSP queries and dep-edge resolution (cross-file reference resolution, cross-package dep edges). Operational. Anchored.
- **§1.1.14** — describes what Hylla MUST NOT do (never runs tests). Purely declarative prohibition — no concurrent operation paths, only a "never invoke" constraint. Same skip logic as NIT-A deferred form. Skipped.

### Pre-edit re-anchor

Read SPEC.md to confirm line positions post-R1 + post-prior-drops. All positions confirmed before editing:
- §1.1.2: line 18 (unchanged from R1)
- §1.1.11: line 36 (unchanged from R1)
- §1.1.14: line 39 (unchanged from R1)
- Trust sub-axis: lines 271-278 (SPEC:280 is new anchor insertion point after blank 279)

R1 anchor sites at §1.1.7 (line 32) and §1.1.16 (line 41) confirmed unchanged — not touched in R2 per NIT-A deferred constraint.

### §1.1.14 skip rationale (ROUTING-B audit judgment)

§1.1.14 is a prohibition invariant: "Hylla MUST NOT run tests as part of any ingest cycle, shadow-merge cycle, or mode-3 edit cycle." The falsifiable clause is "any Hylla code path that invokes a test runner, executes test binaries, or evaluates test output as a gate for ingest / shadow-merge / editor-adapter apply." This is a declarative constraint stating what NO operation path does — equivalent to §1.1.8 ("stays pre-1.0 forever") and §1.1.9 ("Apache 2.0 forever"). There is no DGraph read, LLM call, network op, or concurrent dispatch described in this invariant. The §1.1.14 linter integration mention ("reports parse errors and optionally invokes consumer-configured style linters") is specifically scoped to NOT include test execution. Anchor would be circular: §1.1.17 says concurrent operations run concurrently; §1.1.14 says there are NO test-runner operations. No operation to anchor.

### Edits applied (file:line, post-edit)

| Site | Post-edit line | Anchor wording | Judgment |
|---|---|---|---|
| Trust sub-axis | 280 | `Trust-filtering operations (allowlist match, denylist match, confidence threshold) run per §1.1.17 and §7.` | ANCHORED (FORCED — CE-5b.5.R1-1) |
| §1.1.2 | 18 (inline, before `*Falsifiable:*`) | `Polyglot parsing operations (grammar registration, structural mapping, AST extraction) run per §1.1.17 and §7.` | ANCHORED (ROUTING-B — operational) |
| §1.1.11 | 36 (inline, before `*Falsifiable:*`) | `LSP query and dep-edge resolution operations run per §1.1.17 and §7.` | ANCHORED (ROUTING-B — operational) |
| §1.1.14 | — | — | SKIPPED (ROUTING-B — purely declarative prohibition; no concurrent operation paths) |

All R1 anchor sites (SPEC:32 §1.1.7, SPEC:41 §1.1.16, SPEC:267 Rule 4, SPEC:268 Rule 5, SPEC:269 Rule 6) confirmed unchanged.

### AC verification

| AC | Verification | Result |
|---|---|---|
| `§1.1.17` count > 30 (R1 baseline) | `rg -c "§1\.1\.17" SPEC.md` = 33 | PASS (30 post-R1 → 33 post-R2; +3 new lines) |
| Trust sub-axis (SPEC:271-280 area) contains `§1.1.17`/`§7` reference | SPEC:280: `Trust-filtering operations (allowlist match, denylist match, confidence threshold) run per §1.1.17 and §7.` | PASS |
| R1 anchor sites SPEC:32/41/267/268/269 UNCHANGED | Read SPEC:30-43 + 265-270 confirmed; all 5 R1 anchors present, wording intact | PASS |
| §1.1.2 anchored with operational judgment | SPEC:18 now contains `Polyglot parsing operations (grammar registration, structural mapping, AST extraction) run per §1.1.17 and §7.` before `*Falsifiable:*` | PASS |
| §1.1.11 anchored with operational judgment | SPEC:36 now contains `LSP query and dep-edge resolution operations run per §1.1.17 and §7.` before `*Falsifiable:*` | PASS |
| §1.1.14 skip judgment recorded | This worklog R2 section, §1.1.14 skip rationale above | PASS |
| Each anchor-or-skip decision recorded with rationale | See Edits table + §1.1.14 skip rationale above | PASS |
| No regression on prior 5b droplets | All R1 trust anchor wording is new standalone sentence; no existing 5b.1-5b.4 SPEC text modified | PASS |

### Mage target run

SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only droplet. No Go files touched.

### Hylla Feedback

N/A — droplet 5b.5 R2 touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted.

---

## Droplet 5b.6 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Files touched:**
  - `SPEC.md` (worktree root) — Part B: §1.1.19 added, §2.9 added, §2.4 Logger entry amended. Part A: §11.10 fully renumbered + reframed, §11.11 Track 2 block appended. Part C: Electron audit confirmed, no new edits needed.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` — droplet 5b.6 state `todo` → `done`.

### Edit 1 — §1.1.19 new invariant (SPEC.md line 44, post-edit)

**Insertion**: after §1.1.18 (SPEC line 43), before `### 1.2 Soft invariants`. New bullet:
```
- **§1.1.19 — Logger backed by stdlib `log/slog`; no Charm-log or other third-party logger dependency in Hylla source.** The rebuild Logger port (§2.9) uses Go's stdlib `log/slog` as the backing implementation. No `github.com/charmbracelet/log` import, no `github.com/rs/zerolog`, no `go.uber.org/zap`, no other third-party logger dependency appears anywhere in Hylla source. *Falsifiable: any `github.com/charmbracelet/log` import OR any non-stdlib logger import in Hylla source.*
```
Style: matches §1.1.X invariant form (bold §-label + em-dash prose + *Falsifiable:* sentence).

### Edit 2 — §2.9 new section (SPEC.md lines 212-233, post-edit)

**Insertion**: after §2.8 content (last line `internal/cli/config.default.toml`), before `---` separator and `## 3.`. New `### 2.9 Rebuild Logger port specification` section covering:
- 5-method port interface with keyvals signature
- LoggerConfig struct description
- Default slog adapter path (`next/internal/adapters/log/slog/`)
- NoOp adapter path (`next/internal/adapters/log/noop/`)
- Deferred handlers (TUIHandler / file-rotating / MCP-capture)
- Cross-reference to §1.1.19; note on DROP_6 implementation timing

Style: matches §2.x inventory prose form with bold-label sub-sections.

### Edit 3 — §2.4 Logger entry amendment (SPEC.md line 157, post-edit)

**Before:**
```
- `Logger` (`internal/ports/logger.go`) — 10 methods (Charm-log-backed).
```

**After:**
```
- `Logger` (`internal/ports/logger.go`) — 10 methods (Charm-log-backed); **rebuild**: 5-method slog-backed port (§2.9 + §1.1.19) — `SetLevel`/`SetPrefix`/etc. setter methods moved to `LoggerConfig` struct consumed at adapter construction.
```

### Edit 4 — §11.10 full renumber + reframe (SPEC.md lines 1710-1740, post-edit)

**Before:** 14-item numbered list (DROP_3 through DROP_16) with stale assignments (DROP_6=storage adapter, DROP_7=ingest pipeline, DROP_8=tree-sitter adapters, DROP_9=service layer, DROP_16=hosted API+cloud-auth). No reference to parallel tracks or POLYGLOT XII.2.

**After:** Introductory sentence added naming two-track model + `POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2` cross-ref. `**Track 1 — Hylla core ...**` bold header added. 23-item numbered list replacing the old 14-item list. Canonical POLYGLOT XII.2 DROP_6-18 ordering applied:

| Old | New | Canonical assignment |
|---|---|---|
| 4. DROP_6: storage adapter | 4. DROP_6: Logger port (slog-backed) | POLYGLOT XII.2 item 1 |
| 5. DROP_7: ingest pipeline foundation | 5. DROP_7: StoragePort interface | POLYGLOT XII.2 item 2 |
| 6. DROP_8: per-language tree-sitter adapters | 6. DROP_8: Algorithm registry skeleton | POLYGLOT XII.2 item 3 |
| 7. DROP_9: service layer | 7. DROP_9: Concept registry + canonical-ID | POLYGLOT XII.2 item 4 |
| 8. DROP_10: MCP server | 8. DROP_10: Shadow-graph implementation | POLYGLOT XII.2 item 5 |
| 9. DROP_11: GDD primitives | 9. DROP_11: DGraph adapter | POLYGLOT XII.2 item 6 |
| — (absent) | 10. DROP_11.5: Config cascade engine | POLYGLOT XII.2 item 7 |
| 10. DROP_12: cross-artifact graph | 11. DROP_12: Doc adapter research-spike | POLYGLOT XII.2 item 8 |
| 11. DROP_13: TUI rebuild | 12. DROP_13: Markdown doc adapter | POLYGLOT XII.2 item 9 |
| 12. DROP_14: CLI rebuild | 13. DROP_14: HTML doc adapter | POLYGLOT XII.2 item 10 |
| 13. DROP_15: Tillsyn dogfood | 14. DROP_15: CSS doc adapter | POLYGLOT XII.2 item 11 |
| 14. DROP_16: hosted API + cloud-auth | 15. DROP_16: Go language adapter | POLYGLOT XII.2 item 12 |
| — (absent) | 16. DROP_17: TypeScript+JavaScript adapter | POLYGLOT XII.2 item 13 |
| — (absent) | 17. DROP_18: Swift adapter | POLYGLOT XII.2 item 14 |
| — (absent) | 18-23. DROP_19–31+, DROP_X | Extended from POLYGLOT XII.2 |

DROP_3/DROP_4/DROP_5 entries unchanged. "proposed; subject to dev direction" qualifier on `### 11.10` header preserved.

### Edit 5 — §11.11 Track 2 block appended (SPEC.md lines 1752-1762, post-edit)

**Before:** §11.11 had only Track 1 parallel-eligibility bullets. `DROP_8a/b/c/d` and `DROP_10/13/14/15/16` serial refs updated to match new canonical numbering.

**After:** Sequential bullet updated to reflect DROP_3→4→5→6→7→8→9→10→11→11.5 blocking chain. Parallel-eligible bullets revised for new DROP numbers. Then appended:
```
**Track 2 — Hylla FE (parallel with Track 1):**
... DROP_6F / DROP_7F / DROP_8F / DROP_9F / DROP_10F+ bullets ...
**First wiring milestone**: DROP_21 (per-spawn dynamic-schema MCP)...
```
Content from POLYGLOT XII.2 lines 778-786 verbatim in structure. Existing §11.11 bullets left as-is (no new Track 1 sub-header added per PLAN.md directive).

### Part C — Wails / Electron audit

`rg "Electron" SPEC.md` — 4 matches, all parenthetical superseded form:
- SPEC:61 — "supersedes earlier Electron designation per dev direction 2026-05-12"
- SPEC:65 — "formerly designated Electron — superseded by Wails per design notes Part XVI"
- SPEC:1597 — "superseding Electron per design notes Part XVI"
- SPEC:1701 — "supersedes earlier Electron designation per design notes Part XVI"

No standalone active Electron references. Zero new edits needed.

### AC Verification Table (11 ACs)

| AC | Pattern / check | Result |
|---|---|---|
| AC 1 | `rg "Track 1\|Track 2" SPEC.md` ≥2 in §11.10/§11.11 area | PASS — 6 matches total |
| AC 2 negative | `rg "DROP_6.*storage adapter\|DROP_7.*ingest pipeline\|DROP_8.*tree-sitter\|DROP_9.*service layer" SPEC.md` = 0 | PASS — 0 matches |
| AC 2 positive DROP_6 | `rg "DROP_6.*[Ll]ogger"` ≥1 | PASS — SPEC:1719 |
| AC 2 positive DROP_7 | `rg "DROP_7.*StoragePort"` ≥1 | PASS — SPEC:1720 |
| AC 2 positive DROP_8 | `rg "DROP_8.*[Aa]lgorithm registry"` ≥1 | PASS — SPEC:1721 |
| AC 2 positive DROP_9 | `rg "DROP_9.*[Cc]oncept registry"` ≥1 | PASS — SPEC:1722 |
| AC 2 positive DROP_10 | `rg "DROP_10.*[Ss]hadow"` ≥1 | PASS — SPEC:1723 |
| AC 2 positive DROP_11 | `rg "DROP_11.*DGraph adapter"` ≥1 | PASS — SPEC:1724 |
| AC 2 positive DROP_11.5 | `rg "DROP_11\.5.*[Cc]onfig"` ≥1 | PASS — SPEC:1725 |
| AC 2 positive DROP_12 | `rg "DROP_12.*[Dd]oc adapter"` ≥1 | PASS — SPEC:1726 |
| AC 2 positive DROP_13 | `rg "DROP_13.*[Mm]arkdown"` ≥1 | PASS — SPEC:1727 |
| AC 2 positive DROP_14 | `rg "DROP_14.*HTML"` ≥1 | PASS — SPEC:1728 |
| AC 2 positive DROP_15 | `rg "DROP_15.*CSS"` ≥1 | PASS — SPEC:1729 |
| AC 2 positive DROP_16 | `rg "DROP_16.*Go"` ≥1 | PASS — SPEC:1730 |
| AC 2 positive DROP_17 | `rg "DROP_17.*TypeScript\|DROP_17.*TS"` ≥1 | PASS — SPEC:1731 |
| AC 2 positive DROP_18 | `rg "DROP_18.*Swift"` ≥1 | PASS — SPEC:1732 |
| AC 3 | `rg "XII\.2\|POLYGLOT_GDD_DESIGN_NOTES" SPEC.md` ≥1 in §11 area | PASS — SPEC:1712 + 1740 |
| AC 4 | `rg "DROP_6F\|DROP_7F\|DROP_8F"` ≥3 matches | PASS — 3 matches in §11.11 |
| AC 5a | `rg "Rebuild Logger port specification"` ≥1 | PASS — SPEC:212 |
| AC 5b | `rg "^### 2\.9 "` = 1 | PASS — SPEC:212 |
| AC 5c | §2.6/§2.7/§2.8 untouched | PASS — at SPEC:182/188/200 unchanged |
| AC 6 | `rg "log/slog"` ≥1 | PASS — 2 matches (SPEC:226 §2.9, SPEC:44 §1.1.19) |
| AC 7 | `rg "§1\.1\.19"` ≥1 | PASS — 5 matches |
| AC 8 | §2.4 Logger entry names rebuild replacement | PASS — SPEC:157 with §2.9 + §1.1.19 refs |
| AC 9 | `rg "Electron"` — all matches parenthetical superseded | PASS — 4 matches all parenthetical |
| AC 10 | Re-anchored before editing (not relying on stale pre-5b-5 line numbers) | PASS — re-read §11.10 at 1710, §2.8 end at 209, §1.1.18 at 43 after rg queries |
| AC 11 | No §1.1.17/§7 anchors in new content (§1.1.19 is dependency choice; §11.10/§11.11 are planning notes) | PASS — new content contains no §1.1.17/§7 refs |

### Mage target run

SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only droplet. No Go files touched.

### Hylla Feedback

N/A — droplet 5b.6 R1 touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today; no Hylla queries were warranted or attempted.

---

## Droplet 5b.6 — Round 2

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-16
- **Cause:** LOW-5b.6-1 advisory from build-QA falsification (R1 round). Asymmetry identified: §11.10 had explicit `**Track 1 — Hylla core (sequential foundation, then parallel adapter layer):**` bold-label sub-header above the 23-item renumbered list; §11.11's Track 1 content uses implicit framing (no such header). Per `[[always-lean-clean-consistent]]` Rule 6: align §11.10 to match §11.11's implicit structure by removing the explicit Track 1 sub-header.
- **Files touched:**
  - `SPEC.md` (worktree root) — deleted `**Track 1 ...**` bold-label + its trailing blank line at (pre-edit) SPEC:1714-1715.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/PLAN.md` — appended R2 absorption note under droplet 5b.6 scope.
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5b_RETROACTIVE_CLEANUP/BUILDER_WORKLOG.md` — this entry.

### SPEC.md edit — §11.10 Track 1 explicit sub-header removal

**Edit location (pre-edit):** SPEC.md lines 1714–1715.

**Before:**
```
[1712] The rebuild's drop sequence is rebuild-drop scope ... Full parallel-track model in `POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2`.
[1713] (blank)
[1714] **Track 1 — Hylla core (sequential foundation, then parallel adapter layer):**
[1715] (blank)
[1716] 1. **DROP_3**: scaffold rebuild branch ...
```

**After:**
```
[1712] The rebuild's drop sequence is rebuild-drop scope ... Full parallel-track model in `POLYGLOT_GDD_DESIGN_NOTES.md Part XII.2`.
[1713] (blank)
[1714] 1. **DROP_3**: scaffold rebuild branch ...
```

Structure result: intro paragraph → blank line → numbered list (23 items). Matches §11.11's implicit Track 1 framing (no explicit Track 1 sub-header). §11.11's `**Track 2 — Hylla FE (parallel with Track 1):**` bold-label is preserved — it has no implicit counterpart, so Track 2 naming remains explicit there.

### Verification results

| Check | Command | Result |
|---|---|---|
| Track 1 bold-label gone | `rg "^\*\*Track 1" SPEC.md` = 0 | PASS — 0 matches |
| Track 2 block preserved | `rg "Track 2" SPEC.md` ≥1 | PASS — 3 matches (SPEC:1712 intro, SPEC:1750 §11.11 header, SPEC:1752 body) |
| 23-item list intact | `rg "^\d+\. \*\*DROP_" SPEC.md` = 23 | PASS — 23 matches at SPEC:1714–1736 |
| Intro paragraph intact | SPEC:1712 visible after read | PASS |
| POLYGLOT XII.2 cross-ref intact | `rg "XII\.2\|POLYGLOT_GDD_DESIGN_NOTES"` ≥1 in §11 area | PASS — SPEC:1712 + 1738 |
| "proposed; subject to dev direction" qualifier | `rg "proposed; subject to dev direction"` ≥1 | PASS — SPEC:1710 |
| §1.1.19 Logger content intact | `rg "slog invariant\|slog-backed port"` | PASS — SPEC:157 + 232 |
| §2.9 Logger section intact | `rg "Rebuild Logger port specification"` ≥1 | PASS (R1 verified) |
| No regression on 5b.1-5b.5 content | Structure read SPEC:1708–1756 | PASS — no 5b.1-5b.5 content in edit range |

### Mage target run

SKIPPED per `feedback_no_mage_gate_for_markdown_droplets` — markdown-only droplet. No Go files touched.

### Hylla Feedback

N/A — droplet 5b.6 R2 touched non-Go files only (SPEC.md + PLAN.md + BUILDER_WORKLOG.md are markdown). Hylla is Go-only today.
