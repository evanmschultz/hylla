# DROP_3 — Sketch QA Proof (Round 1)

**Reviewer:** sketch-QA-proof subagent (proof-oriented pass)
**Round:** 1
**Authored:** 2026-05-11
**Subject:** `workflow/drops/DROP_3_REBUILD_SCAFFOLD/SKETCH.md` (draft 1, 233 lines, authored 2026-05-12 by orch)
**Sources cross-checked:** `SPEC.md` (904 lines), `CLAUDE.md` (worktree root, 293 lines), `workflow/drops/WORKFLOW.md` (282 lines), `next/README.md` (22 lines), `workflow/drops/DROP_3_REBUILD_SCAFFOLD/PLAN.md` (43 lines), `internal/core/ingest_modes.go` (current-tree reference), `internal/core/types.go::ArtifactRef.String` (via Hylla on `github.com/evanmschultz/hylla@main`).

This file is the QA-proof round-1 verdict on `SKETCH.md`. Asks the proof question: *"does the evidence in SKETCH.md actually support its claims?"*. Falsification (the asymmetric sibling) attacks separately.

---

## Finding F1 — `pass`: SPEC §3.1.1 cite resolves cleanly

**SKETCH claim** (§1 line 17): *"SPEC §3.1.1 `ArtifactRef` exists as a concrete Go type with its version-window contract (`version_start` / `version_end` per §3.1.2)."*

**Cross-evidence** (`SPEC.md:198`): `"§3.1.1 `ArtifactRef = (artifact_id, branch)` as the foundation key.** Every artifact identified by (id, branch). The `(artifact_id, branch, version_start, version_end)` shape is the load-bearing index..."`

Cite resolves. SPEC §3.1.1 explicitly names `ArtifactRef = (artifact_id, branch)` as foundation key, and explicitly names `version_start`, `version_end` as the time-travel index columns. The SKETCH §1 cite is correct. **Verdict: pass.**

## Finding F2 — `pass`: SPEC §3.1.2 cite resolves cleanly

**SKETCH claim** (§1 line 17, §5.1 line 94): citation of SPEC §3.1.2 for "the legacy `version_start` / `version_end` fallback".

**Cross-evidence** (`SPEC.md:199`): `"**§3.1.2 `version_start` / `version_end` time-travel schema.** Reads default to 'current' (`version_end IS NULL`); explicit `as_of_version` queries see prior rows. Schema invariant."`

The cite resolves: SPEC §3.1.2 is literally about `version_start / version_end`. **Note** the SKETCH labels these as "legacy" + "fallback" — SPEC labels them as a "**schema invariant**." See F4 for the consequence — the SKETCH's framing of `version_*` as legacy contradicts SPEC's framing of `version_*` as the actual schema. **Verdict: pass on cite resolution; framing flagged in F4.**

## Finding F3 — `pass`: SPEC §3.1.5 cite resolves cleanly

**SKETCH claim** (§1 line 18, §5.2 line 122-123): SPEC §3.1.5 `EnrichmentMode` enum with three constants `structural_only` / `embeddings_only` / `full_enrichment`.

**Cross-evidence** (`SPEC.md:202`): `"**§3.1.5 The `EnrichmentMode` axis** (`structural_only` / `embeddings_only` / `full_enrichment`) per `internal/core/ingest_modes.go`."`

**Triple-check against current-tree source** (`internal/core/ingest_modes.go:5-12`):

```go
const (
    EnrichmentModeStructuralOnly = "structural_only"
    EnrichmentModeEmbeddingsOnly = "embeddings_only"
    EnrichmentModeFull           = "full_enrichment"
)
```

Three constants confirmed with the three documented values. Current-tree Go constant name is `EnrichmentModeFull` (no `Enrichment` suffix on the third); SKETCH §5.2 line 129 uses `EnrichmentModeFullEnrichment`. Naming choice deferred to planner per SKETCH §5.2's "planner's call" stance; the *axis values* match SPEC. **Verdict: pass.**

## Finding F4 — `fail`: SKETCH §5.1 mis-cites SPEC §2.4; also inverts version-axis framing

This is the load-bearing finding. Two distinct errors stack here.

### F4a — `fail`: SPEC §2.4 is not about a snapshot/version axis

**SKETCH claim** (§5.1 lines 92-95, §7.2 line 175): cites *"SPEC §2.4 modern axis"* / *"SPEC §2.4 modern snapshot_* axis with version_* as fallback"*.

**Cross-evidence** (`SPEC.md:127-139`): SPEC §2.4 is titled **"`internal/ports/*` interfaces"** and enumerates the 7 port interfaces (StoragePort, LedgerPort, Logger, LSPPort, ParserPort, GitDiffPort, EnrichmentPort) with method counts and coupling notes. SPEC §2.4 contains zero text about `snapshot_*`, zero text about `version_*` schema columns, and zero text about row-validity windows.

The SKETCH cite is wrong. SPEC §2.4 is the wrong section for this concept.

### F4b — `fail`: SPEC names the schema axis `version_start` / `version_end`, not `snapshot_*`

**SKETCH claim** (§5.1 lines 92-95): *"`Snapshot` bounds an artifact row's validity window using the snapshot_start / snapshot_end axis per SPEC §2.4 modern axis. The rebuild commits to this axis from day one; the legacy version_start / version_end fallback per SPEC §3.1.2 is NOT carried forward."*

**Cross-evidence:**
- `SPEC.md:198` (§3.1.1): *"the `(artifact_id, branch, version_start, version_end)` shape is the load-bearing index"*
- `SPEC.md:199` (§3.1.2): *"`version_start` / `version_end` time-travel schema. Reads default to 'current' (`version_end IS NULL`)... **Schema invariant.**"*
- `SPEC.md:265` (§3.6): *"each `(artifact_id, branch)` pair gets its own row in the schema with distinct `version_start / version_end` timelines"*
- `SPEC.md:297` (§4.1): *"`version_start` / `version_end` — schema-managed temporal fields"*
- `SPEC.md:395` (§4.13): *"`version_start / version_end` time-travel"*

**Nowhere in SPEC.md** does the schema axis appear as `snapshot_start / snapshot_end`. The token "snapshot" appears in SPEC only as prose ("snapshot moves FORWARD only" at line 274 — meaning a moment-in-time, not a schema column name). SPEC consistently and explicitly names the axis `version_start / version_end` and calls it a "schema invariant."

The SKETCH inverts the framing — calls SPEC's invariant axis "legacy" and "fallback," and introduces a `snapshot_*` axis that has no precedent in SPEC. SKETCH §9.2 line 210 records this as a dev-LOCKED decision on 2026-05-12, but the LOCKED text doesn't address the SPEC contradiction.

**Consequence:** if the rebuild commits to `snapshot_*` field names in Go types and ignores `version_*`, the rebuild's schema invariants will not match SPEC §3.1.2 or §4.1, which is a §1.1.10 invariant violation (the rebuild is supposed to express SPEC's concepts as contracts).

**Recommendation:** sketch-QA must surface this to dev. Three resolution paths:
1. The rebuild keeps SPEC's `version_start / version_end` axis — SKETCH §5.1 and §7.2 rewrite to use `version_*` field names; §9.2 LOCKED decision needs revisiting.
2. Dev confirms the rebuild explicitly redesigns SPEC's schema axis to `snapshot_*` — SPEC needs an amendment recording that decision before DROP_3 lands code that references the new axis.
3. The two names coexist (rebuild uses `snapshot_*` in Go DTOs while DGraph schema columns stay `version_*`) — SKETCH must explicitly say so and explain the mapping.

**Verdict: fail.** This is the single most consequential finding in this review.

## Finding F5 — `pass-with-notes`: SPEC §3.1.13 cite resolves; forward-only invariant framing matches

**SKETCH claim** (§5.1 line 93, §7.2 line 175, §8.8): forward-only ingest per SPEC §3.1.13.

**Cross-evidence** (`SPEC.md:210`): *"§3.1.13 Forward-only ingest semantics. Per dev direction 2026-05-09: an `(artifact_ref, branch)` snapshot moves FORWARD only — once a commit is ingested, you cannot ingest an EARLIER commit."*

Cite resolves; SPEC §3.1.13 is exactly about forward-only ingest. SKETCH framing aligns. **Note:** SPEC §3.1.13 + §3.7 explicitly state that "I want to see the older version" is handled by `version_start / version_end` time-travel reads (line 276) — which **re-confirms F4b**'s evidence that SPEC's axis is `version_*`, not `snapshot_*`. Forward-only-ingest does NOT eliminate the need for the `version_*` time-travel axis; SPEC line 276 explicitly couples the two. **Verdict: pass on cite; the §5.1 claim that forward-only-ingest justifies dropping `version_*` does not hold against SPEC line 276.**

## Finding F6 — `fail`: drop's `PLAN.md` Scope contradicts SKETCH §2.1 + §4

**SKETCH claim** (§2.1 line 26): *"§2.1 No `StoragePort` (SPEC §2.5 names a 38-method port; scaffolding all 38 methods + their godoc is a drop unto itself)."*

**SKETCH claim** (§4 lines 53-66): tree shape includes only `cmd/hylla/`, `internal/core/`. No `internal/storage/` directory.

**Cross-evidence — drop's PLAN.md** (`workflow/drops/DROP_3_REBUILD_SCAFFOLD/PLAN.md:5-6`):

```
**Paths (expected):** `next/go.mod`, `next/cmd/hylla/`, `next/internal/core/`, `next/internal/storage/`, `next/magefile.go`
**Packages (expected):** `github.com/evanmschultz/hylla-next` (new module), `.../cmd/hylla`, `.../internal/core`, `.../internal/storage`
```

**Cross-evidence — drop's PLAN.md** (line 20): *"SPEC §2.5 core contracts as Go declarations: `ArtifactRef`, `Snapshot`, `StoragePort` interface (no implementation). Per-droplet which-types-go-where is the planner's call."*

The drop's `PLAN.md` (which is what the planner subagent will read in Phase 1) declares `next/internal/storage/` and `StoragePort` interface as in-scope. The SKETCH (which is also what the planner reads) declares both **out-of-scope**. The two documents disagree about whether DROP_3 includes a `storage` package.

This is not a citation error; it's a drop-internal coordination breakdown. The planner will either:
- follow the SKETCH and produce a 3-droplet plan with no `internal/storage/` (SKETCH §7 is explicit: §7.1 / §7.2 / §7.3 with no storage droplet), OR
- follow the `PLAN.md` Scope section and produce a 4+ droplet plan that includes a `storage` package skeleton.

Either way the planner gets contradictory input. SKETCH §11 line 232 lists "the planner agent can read `SKETCH.md` and produce a `PLAN.md` Planner section that fills in droplet rows for 3.1 / 3.2 / 3.3 with no ambiguity" as the close-condition for sketch-QA — but the PLAN.md Scope section explicitly mentions a fourth concept (storage) that doesn't appear in SKETCH §7's droplet decomposition.

Also note: drop's `PLAN.md` line 20 mis-cites SPEC §2.5 for `ArtifactRef` + `Snapshot` — SPEC §2.5 is about "**Public service entrypoints**" (lines 142-156), not foundational types. `ArtifactRef` is in SPEC §3.1.1 / `Snapshot` is not in SPEC at all (see F4b). The `StoragePort` 38-method count IS in SPEC §2.4 line 131. Drop's `PLAN.md` line 20 confuses §2.4 with §2.5.

**Recommendation:** before sketch-QA close, the orchestrator must reconcile drop's `PLAN.md` Scope + Paths-expected with SKETCH §2.1 + §4. Either drop `internal/storage/` from `PLAN.md` to match SKETCH, or expand SKETCH to include `internal/storage/` (and address the 38-method scaffolding cost SKETCH §2.1 raised as the reason to defer it).

**Verdict: fail.** Internal-inconsistency block on sketch-QA close per SKETCH §11.4.

## Finding F7 — `pass-with-notes`: SPEC §2.7 magefile target cite resolves; SKETCH narrows correctly

**SKETCH claim** (§6 lines 141-149): magefile has only `build` / `check` / `fix`; explicitly excludes `dev`, `inspect`, `install`, `integration`, `checkPkg`, `bootstrap`, `ui:*`, `dgraph:*`.

**Cross-evidence** (`SPEC.md:166-174`, §2.7): SPEC §2.7 enumerates the **current-tree** 19 mage targets across 3 namespaces — including unnamespaced `bootstrap`, `build`, `check`, `checkPkg`, `dev`, `fix`, `inspect`, `install`, `integration`, plus `ui:*` (2 targets) and `dgraph:*` (8 targets). SPEC §2.7 is descriptive (current state), not prescriptive (rebuild requirement).

SKETCH §6 names a strict subset for DROP_3 only and defers the rest. This is a deliberate scope-narrowing, not a cite mis-match.

**Note 1:** SKETCH §6 does NOT include `checkPkg` in the DROP_3 magefile. Per `CLAUDE.md:159`: *"Per-droplet verification (during build-QA, Phase 5 of WORKFLOW.md): builder runs `mage checkPkg <pkg>` for the touched Go package."* And per `WORKFLOW.md:191`: *"**Automated package-level gate first.** Before LLM QA runs, the builder (last in the package) triggers `mage checkPkg <pkg>`."* If DROP_3's magefile does not implement `checkPkg`, the Phase 5 automated gate WORKFLOW.md requires cannot run on DROP_3. This is potentially blocking — flag for dev clarification: either `checkPkg` enters DROP_3's magefile after all, or Phase 5's gate is interpreted as `mage check` (whole-repo) for DROP_3 since there's only one package with tests anyway.

**Note 2:** SKETCH §6 says `check` runs `go test -race ./...` + `go vet ./...` + coverage threshold. Per `CLAUDE.md:162`: *"NEVER run `go test`, `go build`, `go run`, `go vet`, or any raw `go` toolchain command. Always `mage <target>`."* The mage targets internally call the `go` toolchain — SKETCH §6 is describing what `check` does under the hood, which is fine. No violation. **Verdict: pass-with-notes.**

## Finding F8 — `pass`: §9 module-path decision is internally consistent

**SKETCH claim** (§3 line 40, §9.1 line 209, §7.1 line 162): module path `github.com/evanmschultz/hylla-next`.

**Cross-evidence — SKETCH internal:**
- §3 line 40: `"github.com/evanmschultz/hylla-next"`
- §3 line 45: `"github.com/evanmschultz/hylla-next/internal/core"`
- §7.1 line 160: `"github.com/evanmschultz/hylla-next"`
- §7.2 line 171: `"github.com/evanmschultz/hylla-next/internal/core"`
- §7.3 line 184: `"github.com/evanmschultz/hylla-next/internal/core"`
- §8.1 line 196: `grep -r "github.com/evanmschultz/hylla[^-]" next/` — the `[^-]` anchor correctly excludes the `-next` suffix
- §9.1 line 209: `"github.com/evanmschultz/hylla-next"`

**Cross-evidence — supporting docs:**
- `CLAUDE.md:75`: `"github.com/evanmschultz/hylla-next@polyglot-foundation"` — rebuild artifact ref
- `next/README.md:11`: `"github.com/evanmschultz/hylla-next@polyglot-foundation"`
- drop's `PLAN.md:6`: `"github.com/evanmschultz/hylla-next"`

Module path is consistent in all five SKETCH occurrences and in all three external doc references. **Verdict: pass.**

## Finding F9 — `pass-with-notes`: §9.3 String() empty-branch semantics match current-tree behavior

**SKETCH claim** (§5.1 lines 87-89, §9.3 line 211): *"String returns the canonical 'artifact_id@branch' form, omitting the @branch suffix when Branch is empty (matches current-tree core.ArtifactRef.String() behavior)."*

**Cross-evidence** — Hylla query on `github.com/evanmschultz/hylla@main`, `ArtifactRef.String`:
> *"ArtifactRef.String returns a compact, canonical string for an artifact reference: empty string when ArtifactID is empty, just the ArtifactID when Branch is empty, otherwise 'ArtifactID@Branch'."*

The empty-Branch case behaves per SKETCH claim. **Note:** the current-tree implementation has a third case — `ArtifactID == ""` returns empty string. SKETCH only describes two cases (empty-Branch and populated-Branch). Whether the rebuild needs to preserve the empty-ArtifactID case is a planner-level decision, but it's worth surfacing as an unknown.

**Recommendation:** planner Phase 1 spec should clarify whether `ArtifactRef{}.String() == ""` is part of the contract or whether the rebuild can simplify. **Verdict: pass-with-notes.**

## Finding F10 — `pass`: §9.4 help stub literal is internally consistent

**SKETCH claim** (§7.1 line 164, §9.4 line 212): help stub returns `"hylla — graph-driven development primitives"`.

**Cross-evidence — SKETCH internal:**
- §7.1 acceptance bullet 3: *"`hylla --help` (after `mage build`) returns a non-empty help string and exits 0."*
- §9.4 line 212: *"DECIDED: `'hylla — graph-driven development primitives'` one-liner. No SPEC mission paragraph, no placeholder."*
- §8.5 line 200: *"`next/bin/hylla --help` returns a non-empty string + exits 0."*

The three references are mutually consistent — §9.4 names the exact literal; §7.1 and §8.5 require non-empty-and-exit-0 which the literal satisfies. The literal does not preview MCP or CLI surface (per §10 line 221's attack vector — "Help stub: does this drop preview MCP / CLI surface it shouldn't?"). **Verdict: pass.**

## Finding F11 — `pass-with-notes`: §9.5 coverage carve-out partially consistent with §6

**SKETCH claim** (§6 line 146): *"Coverage threshold is enforced even though `internal/core` is the only package with tests in DROP_3."*

**SKETCH claim** (§9.5 line 213): *"DECIDED: ≥70% on every package that has tests; testless packages (e.g. `cmd/hylla` in DROP_3) skipped."*

Reading the two together: ≥70% on `internal/core` (which has tests in droplets 3.2 + 3.3); `cmd/hylla` skipped (no tests). This is self-consistent if the magefile's coverage check filters by "has-tests."

**Note:** SKETCH §7.1 line 165 phrases this differently: *"`mage check` from `next/` passes with no test files yet (vet + race-test target must accept the zero-test case cleanly, OR the magefile gates on coverage only when tests exist)."* The "OR" is doing a lot of work — it's not a decision, it's two alternatives. §9.5 LOCKED resolves to the second alternative (gates only when tests exist). The §7.1 wording should be tightened in revision to match §9.5's decision. Not blocking; a polish item. **Verdict: pass-with-notes.**

## Finding F12 — `pass-with-notes`: §8 sentinels are mostly mechanically executable

Walking through each §8.x sentinel and whether closing-time grep / find / mage can evaluate it on the DROP_3 deliverables:

- **§8.1** module isolation: `grep -r "github.com/evanmschultz/hylla[^-]" next/` — executable. The `[^-]` anchor is correct (excludes `-next`).
- **§8.2** tree shape: `find next/ -type f -name '*.go'` exact-6 — executable; sub-claim depends on droplets 3.1 / 3.2 / 3.3 producing exactly the named files (main.go, magefile.go, artifact_ref.go + test, enrichment_mode.go + test = 6 .go files; SKETCH §4 line 68 says "6 production + 2 test" but §4 tree-block only lists 4 production + 2 test files. **Off-by-two in §4 line 68 prose** — should read "4 production + 2 test" to match the tree block. Sentinel §8.2 says "exactly the 6 files" then "(4 production + 2 test)" — the parenthetical agrees with the tree block; the "6 files" inclusive count is correct. The §4 line 68 prose "6 production + 2 test" should read "4 production + 2 test").
- **§8.3** `mage -l` returns exactly three targets — executable.
- **§8.4** `grep -ri 'v2\|version 2\|next-gen\|successor' next/` returns zero matches — executable. Allow-list caveat is reasonable.
- **§8.5** `next/bin/hylla --help` returns non-empty + exits 0 — executable.
- **§8.6** coverage ≥ 70% on every package with tests — executable via `mage check` output parse.
- **§8.7** "all verification routes through `mage`" — not mechanically executable as a single grep; it's a process invariant. Could be loosely enforced by `grep -r 'go test\|go build\|go vet' next/magefile.go next/Mage* 2>/dev/null` — but is allowed inside the magefile itself per F7 Note 2. Soft sentinel.
- **§8.8** godoc cites SPEC §3.1.13 — executable via `grep -l 'SPEC §3.1.13' next/internal/core/`. **But** if F4b is resolved by switching to `version_*`, the godoc must also cite §3.1.2 (where the schema lives), and the sentinel should be updated accordingly.

**Verdict: pass-with-notes** — §8.1 / §8.3 / §8.4 / §8.5 / §8.6 / §8.8 are clean mechanically; §8.2 prose at §4 line 68 has an off-by-two ("6 production + 2 test" should be "4 production + 2 test"); §8.7 is a soft process invariant rather than a hard sentinel.

## Finding F13 — `pass-with-notes`: scope-exclusion list (§2) is mostly exhaustive but PLAN.md leak applies

**SKETCH claim** (§2 lines 22-36): nine excluded items (StoragePort, Logger, DGraph, ingest/parser/LSP/enrichment/embeddings/git-diff, MCP/CLI/TUI, tree-sitter, magefile-targets beyond build/check/fix, Config/GraphConfig, ArtifactUpdatePolicy).

**Cross-evidence — §5 + §6 dependency check:**
- §5.1 `ArtifactRef` + `Snapshot` — pure value types. Imports `math` (for `MaxInt64`). No port, no adapter, no storage. ✓ Self-contained.
- §5.2 `EnrichmentMode` — pure value type. ✓ Self-contained.
- §6 magefile `build` / `check` / `fix` — needs `go` toolchain + `gofumpt` + `github.com/magefile/mage`. No internal Hylla dependency. ✓ Self-contained.

The §5 / §6 surface area does not require anything §2 excludes. Internally consistent.

**Leak from outside SKETCH:** drop's `PLAN.md:5-6` declares `internal/storage/` and `StoragePort` as in-scope (F6). If the planner honors `PLAN.md` over SKETCH, the §2 exclusion list is undermined. The leak is upstream of SKETCH (in `PLAN.md`) but it lands on SKETCH §11.4's no-ambiguity acceptance condition. **Verdict: pass-with-notes**, contingent on F6 resolution.

## Finding F14 — `pass-with-notes`: cascade-shape claim is plausible

**SKETCH claim** (§1 line 20, §2 line 36, §7 line 154): DROP_3 ~120-180 LOC across three droplets that exercise WORKFLOW.md Phases 1-7.

**Cross-evidence:**
- WORKFLOW.md:90 confirms Phases 1-7 sequence (Plan → Plan QA → Discuss → Build → Build QA → Verify → Closeout).
- SKETCH §5.1 `ArtifactRef` + `Snapshot` + `String()` ≈ 30-50 LOC production + 30-50 LOC tests = 60-100 LOC droplet 3.2.
- SKETCH §5.2 `EnrichmentMode` enum + `Valid()` ≈ 15-25 LOC production + 20-30 LOC tests = 35-55 LOC droplet 3.3.
- Droplet 3.1: `go.mod` (~5 lines) + `magefile.go` (~50-80 lines for 3 targets with mage idioms) + `main.go` (~15-25 lines for `--help` stub) ≈ 70-110 LOC.

Sum: 165-265 LOC. The high end exceeds SKETCH §1's "120-180 LOC" estimate but is comparable to SKETCH §2 line 36's "~120-180 LOC" and within CLAUDE.md:27's droplet ceiling (~80 LOC typical, ~200 soft). Closer to "200 LOC, 3 droplets" than "120 LOC."

**Note:** the magefile is the dominant LOC contributor in droplet 3.1 — if the magefile target implementations are richer than ~50 lines (e.g. coverage parsing logic, vet-output filtering), droplet 3.1 alone could approach the 200-LOC soft ceiling. Planner Phase 1 should size droplet 3.1 carefully or split if needed. **Verdict: pass-with-notes** — plausible at the upper bound; planner should re-size if the magefile's coverage-check logic grows.

## Finding F15 — `pass`: droplet decomposition `blocked_by` chain is consistent

**SKETCH claim** (§7 line 154-190): three droplets in strict chain 3.1 → 3.2 → 3.3.

**Path/package disjointness check:**
- 3.1 paths: `next/go.mod`, `next/magefile.go`, `next/cmd/hylla/main.go`. Packages: module-root (no Go files) + `cmd/hylla`.
- 3.2 paths: `next/internal/core/artifact_ref.go`, `next/internal/core/artifact_ref_test.go`. Package: `internal/core`.
- 3.3 paths: `next/internal/core/enrichment_mode.go`, `next/internal/core/enrichment_mode_test.go`. Package: `internal/core`.

3.1 has zero overlap with 3.2 or 3.3 — disjoint paths and disjoint packages.

3.2 and 3.3 share package `internal/core` but DO NOT share files. Per `CLAUDE.md:27`: *"Droplets are **sub-package** — many droplets can target files in one Go package, and they serialize with explicit `blocked_by` because a Go package shares one compile."* SKETCH §7 §7.3 line 190 declares droplet 3.3 `blocked_by: 3.2` — explicit serialization satisfied.

3.2 `blocked_by: 3.1` and 3.3 `blocked_by: 3.2` — strict chain, no cycle. **Verdict: pass.**

---

## Verdict

**`fail` (Round 1).**

**Rationale:** two distinct blocking findings prevent sketch-QA close per SKETCH §11:

1. **F4** — SKETCH §5.1 and §7.2 mis-cite SPEC §2.4 (which is about port interfaces, not a schema axis) and invert SPEC's `version_*` schema-invariant framing into a `snapshot_*` framing that has no precedent in SPEC. The §9.2 dev-LOCKED decision needs revisiting against SPEC §3.1.1 / §3.1.2 / §3.6 / §4.1 evidence; the orch should surface the contradiction to dev before the planner reads `SKETCH.md`. This is load-bearing — the rebuild's foundational schema invariant cannot drift from SPEC silently.

2. **F6** — Drop's `PLAN.md` Scope + Paths-expected (lines 5-6, 20) declares `internal/storage/` and `StoragePort` in-scope, which directly contradicts SKETCH §2.1 (StoragePort excluded) and SKETCH §4 (no `internal/storage/` directory). The planner subagent in Phase 1 will read both documents and cannot satisfy both — SKETCH §11.4 acceptance condition ("planner can produce a `PLAN.md` Planner section ... with no ambiguity") is unmet.

**Non-blocking findings worth folding into Round 2:**

- **F2** + **F5**: tighten SKETCH framing of `version_*` as "legacy" / "fallback" — SPEC §3.1.2 + §3.1.13 (via §3.7 line 276) couple forward-only-ingest with `version_*` time-travel reads. The two are complementary, not alternatives.
- **F7 Note 1**: clarify whether DROP_3's magefile implements `checkPkg` (WORKFLOW.md Phase 5 gate) or whether Phase 5 is interpreted as repo-wide `check` for DROP_3.
- **F9**: planner Phase 1 spec should clarify whether `ArtifactRef{}.String() == ""` (empty ArtifactID) is part of the contract.
- **F11**: tighten §7.1 acceptance bullet 4 to match §9.5 LOCKED decision (drop the "OR" alternative).
- **F12** + **F8.2**: fix §4 line 68 prose ("6 production + 2 test" → "4 production + 2 test"); §8.7 should be marked a soft process invariant rather than a mechanical sentinel; §8.8 may need to also reference §3.1.2 depending on F4 resolution.
- **F14**: planner should re-size droplet 3.1 if the magefile's coverage logic grows beyond ~50 LOC.

**Passing findings:** F1, F3, F8, F10, F13, F15 — internal consistency and remaining SPEC cites resolve cleanly.

**Next action:** orchestrator routes F4 (axis-name reconciliation) + F6 (PLAN.md / SKETCH scope drift) to dev for decision before re-spawning the planner. Round 2 of sketch-QA opens after `SKETCH.md` revision lands and `PLAN.md` Scope is reconciled.
