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
