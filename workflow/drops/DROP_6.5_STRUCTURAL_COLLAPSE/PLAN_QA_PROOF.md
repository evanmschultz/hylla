# DROP_6.5 — Plan QA Proof

## Round 1 (Proof)

**Reviewer:** go-qa-proof-agent (opus)
**Date:** 2026-05-18
**Verdict:** FAIL — 3 findings (1 medium, 1 medium, 1 low) + 1 minor ambiguity. Planner revision required before build phase.

---

### Evidence cross-checks (PASS)

Every cited piece of audit evidence in PLAN.md verified against the filesystem and git state:

| Claim | PLAN.md ref | Verification | Result |
|---|---|---|---|
| Root has `cmd/`, `internal/`, `magefile.go`, `go.mod`, `go.sum`, `hylla` binary | lines 22-27 | `ls` root | PASS — all present |
| Root has no `README.md` | implied by 6.5.2 mv target | `ls` root | PASS — no README.md at root |
| `next/` has `cmd/`, `internal/`, `magefile.go`, `go.mod`, `README.md`, `cover.out`, `bin/` | lines 29-40 | `ls next/` | PASS — all present |
| `next/go.sum` does not exist | line 37 | `ls next/` | PASS — confirmed absent |
| `next/go.mod` declares `github.com/evanmschultz/hylla-next` | line 36 | rg | PASS — line 1 of next/go.mod |
| 10 import-path occurrences across 8 Go files + go.mod | lines 42-51 | rg | PASS — count verified exactly |
| `next/internal/core/artifact_ref_test.go` test data has string literals `"github.com/evanmschultz/hylla-next"` on lines 33/34/38/39 | line 53 | Read | PASS — confirmed test-data context, not import |
| SPEC.md logger section has `next/` at lines 216/226/228 | line 58 | Read + rg | PASS — line 216 (Port interface), 226 (Default slog adapter), 228 (NoOp adapter) |
| SPEC.md lines 1752/1757 reference `next/desktop/` in stil-solid Track 2 context (unrelated Tauri/Wails app, NOT Hylla rebuild) | line 58 | Read | PASS — confirmed Track 2 FE context (DROP_6F+) |
| CI YAML has no `next/` references | line 62 | rg `.github/workflows/ci.yml` | PASS — 0 matches |
| `.golangci.yml` (263B) and `.goreleaser.yml` (287B) tiny | line 64 | `ls -la` | PASS — sizes match |
| CLAUDE.md has 3 `next/` references | line 56 | rg | PASS — lines 69, 75, 206 |

### Structural verification (PASS)

- **Droplet count**: 4 droplets (6.5.1 → 6.5.2 → 6.5.3 → 6.5.4). ✓
- **Sequential blocked_by chain**: 6.5.1 → 6.5.2 → 6.5.3 → 6.5.4. Each touches the preceding droplet's filesystem state. No parallelism possible. ✓
- **State**: header `state: planning`, all droplets `state: todo`. ✓
- **mage check gating**: only on 6.5.3 (first compilable post-rename state). 6.5.1 has no go.mod; 6.5.2 has broken imports; 6.5.4 is markdown-only. ✓ (with caveat — see F3)
- **Yes/no acceptance criteria**: each AC is grep/ls/diff-verifiable. ✓
- **Forward-vs-historical doc distinction**: planner correctly limits markdown updates to forward-looking docs (CLAUDE.md, SPEC.md, README.md). Historical drop rows in PLAN.md are NOT updated. ✓ (with caveat — see F2)

### String-literal preservation rationale (PASS)

`next/internal/core/artifact_ref_test.go` lines 33/34/38/39 contain `core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla-next", Branch: "polyglot-foundation"}` etc. as parser-test inputs. Reading the file (lines 23-62) confirms:

- These are `cases` table-test inputs exercising `ArtifactRef.String()` round-trip behavior against an arbitrary `ArtifactID` value.
- The parser handles arbitrary artifact IDs (the contract is shape-agnostic per artifact_ref.go:24-31 godoc).
- Renaming these test data strings would NOT improve test value and WOULD reduce coverage of `"hylla-next"`-shaped IDs as test fixtures.

PLAN.md line 53 rationale is sound. Preserving the test data is the correct call.

---

### Findings

#### F1 [Axis: spec-conformance] [severity: medium] — `artifact_ref.go:27` godoc gap

`next/internal/core/artifact_ref.go:27` contains:

```go
// "github.com/evanmschultz/hylla-next"). The shape is intentionally
```

This is a godoc package-doc example string for `ArtifactRef.ArtifactID`. After `git mv` to `internal/core/artifact_ref.go`, the comment will reference a module name that no longer exists in this repo.

**Why this matters**: Droplet 6.5.3's `A6.5.3.1` says `rg "hylla-next" go.mod internal/ cmd/ magefile.go` — zero matches in import paths and module declarations. The exemption clause covers only "string literals in `artifact_ref_test.go` test data". The docstring example on artifact_ref.go:27 is NEITHER an import path NOR a string literal — it is a `//`-comment with a quoted example. The AC as written would fail this rg match unless builder treats it as exempt, and it is not exempt by the AC's text.

**Recommended fix** (lean clean / consistent — per standing rule): update the docstring example to `"github.com/evanmschultz/hylla"`. Add this file to droplet 6.5.3's path list.

**Alternative**: expand A6.5.3.1's exemption to include the godoc example. Less clean; leaves stale documentation.

Add to 6.5.3 paths:
- `internal/core/artifact_ref.go` — update line 27 docstring example from `"github.com/evanmschultz/hylla-next"` to `"github.com/evanmschultz/hylla"`.

#### F2 [Axis: spec-conformance] [severity: medium] — `PLAN.md` (project root) forward-looking refs missing from 6.5.4

Project root `PLAN.md` has 5 `next/` references (verified via `rg "next/" PLAN.md`):

- Line 19: "rebuild code lives under **`next/`** (see `next/README.md`)" — **forward-looking**, in Branch Context section. Stale post-collapse.
- Line 25: "ingested from `next/`. Subagent queries about rebuild code go here." — **forward-looking**, in Hylla Self-Ingest section. Stale post-collapse.
- Lines 40, 41, 49: inside historical drop rows describing past DROP_1/2/3 work — **historical**, per standing rule should NOT be updated.

PLAN.md (project root) is missing from droplet 6.5.4's path list. Lines 19 + 25 are forward-looking and will be stale after collapse. Lines 40/41/49 stay per the forward-vs-historical principle (memory `feedback_plan_docs_living_only.md` — git log carries resolution history).

**Recommended fix**: add `PLAN.md` to droplet 6.5.4's path list with the 2-line scope (forward-looking sections only, line 19 + line 25; historical drop rows untouched).

#### F3 [Axis: spec-conformance] [severity: low] — `A6.5.4.5 mage check` contradicts markdown-only rule

Droplet 6.5.4 is markdown-only (CLAUDE.md, SPEC.md, README.md, .golangci.yml, .goreleaser.yml). A6.5.4.5 prescribes `mage check` PASS as the terminal AC.

Per standing rule (memory `feedback_no_mage_gate_for_markdown_droplets.md` and WORKFLOW.md Phase 5): markdown-only droplets are structurally no-op for Go compilation and skip the per-droplet mage gate. Repo-wide `mage check` fires once at L1 drop close per Phase 6.

**Recommended fix**: replace A6.5.4.5's `mage check` requirement with: "builder confirms via `git diff --stat` that no `.go` files were touched in this droplet's commit". The L1-drop-close `mage check` in Phase 6 catches any accidental Go regression.

#### Minor — `next/cover.out` "skip" alternative conflicts with `A6.5.2.2`

PLAN.md droplet 6.5.2 paths bullet for `next/cover.out`: "git mv only if tracked; if not tracked, plain `mv` or **skip**". `A6.5.2.2` requires "No `next/` directory present" after the droplet. If builder picks "skip" and cover.out is untracked, `next/` won't be empty and A6.5.2.2 fails.

**Resolution (minor wording)**: tighten the "skip" alternative to "plain `mv` or `rm`" — either way the file leaves `next/`. Not a blocker; clarifying note recommended.

---

### Findings summary

| # | Axis | Severity | Subject |
|---|---|---|---|
| F1 | spec-conformance | medium | `artifact_ref.go:27` godoc not enumerated; A6.5.3.1 ambiguity |
| F2 | spec-conformance | medium | `PLAN.md` (project root) lines 19+25 missing from 6.5.4 |
| F3 | spec-conformance | low | A6.5.4.5 `mage check` contradicts markdown-only rule |
| — | spec-conformance | minor | next/cover.out "skip" alternative vs A6.5.2.2 |

---

### Verdict

**FAIL** — 3 findings (F1, F2, F3) + 1 minor wording ambiguity require planner revision before build phase entry. Audit evidence and structural design are sound; gaps are localized in (a) one Go-source docstring missed in the rename inventory, (b) one forward-looking markdown doc missed in the doc-update inventory, (c) one AC contradicting the standing markdown-only-no-mage-gate rule.

---

## Hylla Feedback

None — review used filesystem, rg, and Read tools directly (non-Go files for SPEC.md / PLAN.md / CLAUDE.md; verified-via-rg/Read for Go files because the rebuild artifact's freshness is uncertain mid-DROP and direct read was authoritative). No Hylla queries attempted; this review's evidence was filesystem-truth-grounded rather than committed-graph-grounded, appropriate for a planner-output review on mid-DROP filesystem state.
