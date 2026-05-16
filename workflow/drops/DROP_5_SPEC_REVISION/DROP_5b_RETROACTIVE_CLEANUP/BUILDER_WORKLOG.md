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
