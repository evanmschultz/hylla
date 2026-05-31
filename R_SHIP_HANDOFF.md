# R-SHIP-POLY — Handoff to Dev

**Date:** 2026-05-30
**Tillsyn refinement:** `2433de73-588f-486f-83c8-9aff81a89a05` (R-SHIP-POLY)
**Source-of-truth sibling:** `ta` (architecture) + `tillsyn` (CASCADE_METHODOLOGY.md canon)
**Memory rule:** `feedback_no_sibling_git_mutations` — orch wrote files only; ALL git is yours.

polyglot-foundation is an existing **FE + Go** sibling. Orch sync'd the agent architecture (Batch 1, 13 personas) + canonicalized the magefile (Batch 2). No git touched.

---

## Batch 1 — agent infrastructure (cp from ta, byte-identical)

`bin/agent-dispatch.sh`, `bin/agent-audit-toon.py`, `.claude/hooks/ta_action_gate.py`, `.claude/hooks/post_tooluse_agent_audit.py`, **13** persona `settings.json` + `.md` (FE + Go; Path B 2.2.A), `.claude/settings.json` (PostToolUse Agent matcher added), `CASCADE_METHODOLOGY.md` (sha256 `87708e81…`).

## Batch 2 — magefile canonicalized

`magefile.go` now exposes the canonical 12-target shape (verified via `mage -l` — 18 targets). poly's rich per-package coverage-floor machinery, `CheckPkg` per-package gate, `Build`, `UiDev`, `UiBuild`, `Integration` all preserved.

- **Renames:** `Check`→`CI` (default target; `check` alias preserved), `Fix`→`Format` (`fix` + `fmt` aliases preserved), `CheckPkg` kept (the richer per-package race+vet+coverage-floor gate; `check-pkg` alias).
- **New targets:** `Test` (plain `go test -count=1 ./...`), `TestPkg`, `TestFunc(pkg, testName)`, `Race`, `RacePkg`, `Vet`, `VetPkg`, `FormatFile`, `FormatCheck`, `Tidy`. Per-package targets accept the bare import path (`internal/core`) OR `./`-form, guarded by `filepath.IsLocal` like `CheckPkg`.
- **CI body:** FormatCheck → Vet → test (race + atomic coverage) → coverage floor (70%, test-having packages only) → Tidy.

`mage -l` lists 18 targets: canonical 12 + Build + CheckPkg + Integration + UiDev + UiBuild + (CI default).

### ⚠️ NEW CI stages may surface preexisting issues

poly's CI gate now runs **FormatCheck** and **Tidy** stages the old `Check` did NOT:

- FormatCheck = `gofumpt -l .` (gofmt fallback). May surface preexisting formatting drift (run `mage format` to fix).
- Tidy = `go mod tidy` + drift check. May surface go.mod/go.sum drift.

If `mage ci` fails on FormatCheck or Tidy, that's a **preexisting issue newly caught**, not a regression. Fix inline (`mage format` / commit the tidy result) or spawn a fix cascade in poly via `ta`.

### FE / a11y note

poly is FE+Go (`ui/` + Wails). `UiDev`/`UiBuild` are preserved. poly does NOT yet have a `CiUI`/`UiA11y` target (those exist in ta/tillsyn). If poly wants FE CI parity (Vitest + Astro build + Playwright a11y as a separate GH Actions job like ta's `a11y` job), that's a follow-up — flag it and orch/you can add it. The canonical 12 are the GO gate; FE gating is a separate axis.

---

## Verify + commit (YOUR hands)

```sh
cd /Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation
git status
mage ci                          # FormatCheck + Vet + test(race+cover) + coverage-floor + Tidy
# If FormatCheck/Tidy surface preexisting issues: mage format / commit tidy, or spawn a ta cascade.
git add bin/ .claude/ CASCADE_METHODOLOGY.md magefile.go R_SHIP_HANDOFF.md
git commit -m "chore: sync agent infra from ta + canonical magefile (12-target shape + format/tidy gates)"
git push origin main
gh run watch --exit-status
```

**Hylla ingest** (after CI green) — poly is `hylla/polyglot-foundation`; use the correct artifact ref:
```
mcp__hylla__hylla_ingest(source_url="<poly GitHub remote>.git", ref="<SHA>", branch="main", enrichment_mode="full_enrichment", stream=true)
```

Then tell orch the SHA + ingest task id so R-SHIP-POLY closes.

## Note: CLAUDE.md + GH workflow

- **poly's `CLAUDE.md` was caveman'd in the P5 pass (2026-05-30): 52,742 → ~29,757 chars (−44%), 23 → 19 sections.** Fixed: 3 dangling refs to the now-deleted `ta/main/docs/cascade-methodology.md` (→ `ta/main/docs/cascade-reference.md`); 2 contradictory "per-droplet QA twins auto-spawn via `cascade.droplet.auto_spawn`" claims (→ canon-aligned: droplet gate is `mage`, no LLM QA at the leaf — matches the schema change in ta); the duplicate `## Branch Context` header (folded into Bare-Root/Worktree); the "never TaskCreate" rule (→ dual-use); Title-Cased headers. Kept verbatim: the Agent Bindings table, the `TA_ALLOWLIST` block, the `localhost:34917` FE endpoint, the tech stack. **poly's `CLAUDE.md` is a ta record (`agents_md` schema) — run `ta index rebuild` once after pulling so `.ta/index.toml` re-validates against the new sections** (orch edited it as a plain file since its `ta` MCP was pinned to tillsyn). Stage `CLAUDE.md` with this commit.
- Confirm poly's `.github/workflows/` invokes `mage ci` (the `check` alias still maps to CI). If a workflow calls `mage check`, it still works via the alias; `mage ci` is the canonical name.
