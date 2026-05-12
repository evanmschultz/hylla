# DROP_3 — Sketch QA Proof (Round 2)

**Reviewer:** sketch-QA-proof subagent (proof-oriented pass, R2)
**Round:** 2
**Authored:** 2026-05-11
**Subject:** `workflow/drops/DROP_3_REBUILD_SCAFFOLD/SKETCH.md` (draft 2, R2 reconciliation 2026-05-12, 214 lines) + drop's `PLAN.md` (44 lines, R2-edited)
**R1 sources cross-checked:** `SKETCH_QA_PROOF.md` (findings F1-F15), `SKETCH_QA_FALSIFICATION.md` (counterexamples C1-C10), `SPEC.md` (904 lines), worktree-root `.goreleaser.yml:1-20`, current-tree `internal/service/scope/filter.go::OpenVersionEnd` (via Hylla on `github.com/evanmschultz/hylla@main`).
**Mode:** mitigation-landing audit (per R2 spawn brief) + standard proof discipline.

This file is the QA-proof Round 2 verdict on the R2-revised `SKETCH.md` + R2-revised drop `PLAN.md`. Asks both:

1. Did every R1 blocking finding (F4 / F6 / C1 / C2 / C3 / C4 / C5 / C6 / C7 / C8 / C10) get a landed R2 mitigation, or did anything silently drop?
2. Do R2's new sections (§2.10 / §2.11 / §8.4 allow-list / §8.5 literal stub / §8.9 goreleaser sentinel / §9.6 / §9.7 / §9.8) cite real SPEC text + real R1 attack references?
3. Does R2 introduce any NEW proof-axis problem the R1 review didn't catch?

---

## R1 Finding Coverage

One row per R1 blocking finding. Verdicts: `landed` = mitigation addresses the R1 concern with concrete edits; `partial` = mitigation present but incomplete; `decorative` = mitigation acknowledged but not enforced; `silently-dropped` = R2 ignored.

### F4 — `landed`. SPEC §2.4 mis-cite removed; `version_*` axis honored per SPEC §3.1.2 schema invariant.

R1's F4a/F4b said SKETCH §5.1 cited a non-existent "SPEC §2.4 modern axis" and inverted SPEC's `version_start / version_end` schema invariant into a `snapshot_*` framing.

R2 SKETCH §9.2 (line 189):

> "**§9.2 Version-window axis** — REVERTED R2: `version_start / version_end` axis per SPEC §3.1.2 **schema invariant**. The Round 1 lock on `snapshot_*` cited a 'SPEC §2.4 modern axis' that does not exist (§2.4 is about `internal/ports/*` interfaces). `Version{Start, End int64}` struct OR bare `VersionStart` / `VersionEnd` fields on `ArtifactRef` — planner picks the exact shape during Phase 1. `OpenVersionEnd = int64(^uint64(0) >> 1)` is the open-row sentinel."

R2 SKETCH §5.1 godoc (lines 94-99):

> "// Version bounds an artifact row's validity window using the version_start / version_end axis per SPEC §3.1.2 schema invariant. Forward-only ingest per SPEC §3.1.13 means the rebuild only writes monotonically-increasing Start values per (ArtifactID, Branch); time-travel reads (as_of_version) are retained per §3.1.2 + §3.7. End == OpenVersionEnd indicates the row is still open (not yet superseded by a later version)."

Cross-check against SPEC: `SPEC.md:199` (§3.1.2): *"`version_start` / `version_end` time-travel schema. Reads default to 'current' (`version_end IS NULL`); explicit `as_of_version` queries see prior rows. **Schema invariant.**"* — cite resolves. `SPEC.md:127` (§2.4 title): *"`internal/ports/*` interfaces"* — confirms §2.4 is ports, not axis. R2 §9.2 explicitly acknowledges the R1 mis-cite. `OpenVersionEnd` constant exists in current tree at `internal/service/scope/filter.go` (verified via Hylla query — docstring confirms `^uint64(0) >> 1` = math.MaxInt64).

Type renamed from `Snapshot` to `Version` (R2 line 100). Field names `Start / End` are axis-neutral, but the godoc + sentinel name + the SPEC cite all anchor to `version_*`. Clean. **Landed.**

### F6 — `landed`. Drop's `PLAN.md` Scope + Paths reconciled with SKETCH §2 + §4.

R1's F6 said drop's `PLAN.md` line 5-6 declared `next/internal/storage/` + `StoragePort` in-scope while SKETCH §2.1 + §4 excluded both. Also flagged a SPEC §2.5 mis-cite on `PLAN.md:20`.

R2 drop's `PLAN.md` line 5:

> "**Paths (expected):** `next/go.mod`, `next/cmd/hylla/`, `next/internal/core/`, `next/magefile.go`"

R2 drop's `PLAN.md` line 6:

> "**Packages (expected):** `github.com/evanmschultz/hylla-next` (new module), `.../cmd/hylla`, `.../internal/core`"

`next/internal/storage/` and `.../internal/storage` are both gone. R2 drop's `PLAN.md` line 20:

> "SPEC §3.1.1 + §3.1.2 core contracts as Go declarations: `ArtifactRef` + its `version_start` / `version_end` schema window. `StoragePort`, `Logger`, `EnrichmentMode`, and every other port / type are deferred to later drops (see SKETCH §2)."

Now cites `§3.1.1 + §3.1.2` correctly — `SPEC.md:198` (§3.1.1) names `ArtifactRef = (artifact_id, branch)` as foundation key; `SPEC.md:199` (§3.1.2) names the schema invariant. R1's mis-cite of SPEC §2.5 for `ArtifactRef` is corrected.

R2 `PLAN.md` line 21 also adds: *"`mage check` from `next/` passes. `mage build` produces a binary. `next/cmd/hylla --help` prints `\"hylla CLI\"`."* — matches R2 §9.4 lock.

R2 `PLAN.md` line 25 still cites `SPEC §2.4 / §2.5 port + service type` — which is accurate (`StoragePort` lives at SPEC §2.4 line 131; `EnrichmentMode*` lives at SPEC §2.5 line 150 `internal/core` listing). Cite resolves; this is the *correct* axis split for the deferred types.

R2 `PLAN.md` line 32 adds `Release-tooling cutover (.goreleaser.yml repoint)` to the explicit-exclusion list — coordinated with SKETCH §2.10. R2 `PLAN.md` line 34: "Two droplets, strict chain (`3.1 → 3.2`), ~80-120 LOC net." Matches SKETCH §7 droplet count post-collapse. **Landed.**

### C1 — `landed`. Same axis-reconciliation as F4. SPEC §3.1.1 + §3.1.2 honored, §2.4 mis-cite struck.

C1's recommended mitigations 1 + 2 (honor SPEC literally OR defer the window type out of DROP_3 entirely) — R2 picks option 1 (honor SPEC literally with `version_start / version_end` axis in DROP_3, type renamed `Version`). Type stays in DROP_3 droplet 3.2; godoc + sentinels anchor on SPEC §3.1.2 + §3.1.13. The decision to NOT defer (option 2) is implicit in the R2 lock — orch chose mitigation path 1, not path 2. R2 SKETCH §11.1 (line 211) records the dev sign-off on §9 R2 locks. **Landed.**

### C2 — `landed`. Forward-only as write constraint preserved; `as_of_version` reads retained.

C2's attack: SKETCH §5.1 godoc said "the rebuild never reads pre-snapshot_* data" — opposite of SPEC §3.7 which preserves time-travel reads.

R2 SKETCH §5.1 godoc lines 94-99 (quoted above under F4) now explicitly preserves time-travel reads:

> "...time-travel reads (as_of_version) are retained per §3.1.2 + §3.7."

The "never reads pre-..." sentence is gone. Replaced with the correct framing: forward-only is a **write** constraint (R2 says "the rebuild only writes monotonically-increasing Start values"); reads via `as_of_version` are retained.

Cross-check `SPEC.md:276` (§3.7): *"'I want to see the older version' is handled by `version_start / version_end` time-travel reads (§3.1.2) — no re-ingest required. Time-travel reads expose prior rows via an `as_of_version` query input on read tools."* — R2 godoc aligns with this verbatim. **Landed.**

### C3 — `landed`. `EnrichmentMode` deferred; droplet 3.3 removed; droplet count collapses 3 → 2.

C3's attack: `EnrichmentMode` is unreachable in DROP_3's scope; ships ~50 LOC of code-plus-test for a type with no live consumer.

R2 SKETCH §1 line 22:

> "**R2 deferral.** `EnrichmentMode` (SPEC §3.1.5) was in draft 1 §5.2 / droplet 3.3. R2 defers it — it is unreachable in DROP_3's scope (no ingest pipeline, no enrichment, no storage). It lands in whichever later drop first needs it. See §9.2 / §9.6 lock notes."

R2 §2.11 (line 38):

> "**§2.11 No `EnrichmentMode`.** Deferred per R2 reconciliation (was draft 1 §5.2 / droplet 3.3). Unreachable in DROP_3's scope; lands in whichever later drop first needs it."

R2 §5.2 (line 127):

> "### §5.2 _(removed in R2 — `EnrichmentMode` deferred per §2.11)_"

R2 §7 prelude (line 142): "Two droplets, strict chain `3.1 → 3.2`." Droplet 3.3 entirely gone from §7. R2 §9.6 (line 193) records the deferral as a NEW R2 lock. R2 drop's `PLAN.md:20` lists `EnrichmentMode` among deferred types. **Landed.**

### C4 — `landed`. Release-tooling deferral made explicit; §2.10 + §8.9 + §9.7 lock the boundary.

C4's attack: silent goreleaser coupling — `.goreleaser.yml:5` points `main: ./cmd/hylla` at the old tree; SKETCH said nothing about it.

R2 SKETCH §2.10 (line 37):

> "**§2.10 No release-tooling cutover.** The worktree-root `.goreleaser.yml:5` points `main: ./cmd/hylla` at the OLD tree on this branch. DROP_3 does NOT touch `.goreleaser.yml`. A future drop (release-flow cutover, scoped separately) repoints the goreleaser config to `next/cmd/hylla` once the rebuild has enough surface to release. Until then, any release commands run on `polyglot-foundation` build the old binary, which is acceptable because we are not releasing from this branch. §8.9 sentinel enforces the deferral."

R2 §8.9 (line 182):

> "**§8.9 Release-tooling deferral.** Worktree-root `.goreleaser.yml` is unchanged from `main` at end of DROP_3. The `main:` field still points at the old tree's `./cmd/hylla` (which is correct for `main`-branch releases). DROP_3 explicitly does not repoint goreleaser to `next/cmd/hylla` (per §2.10 boundary invariant). Sentinel: `git diff polyglot-foundation^ -- .goreleaser.yml` shows no changes from the previous DROP_3 commit baseline."

R2 §9.7 (line 194):

> "**§9.7 Goreleaser deferral** — NEW R2: `.goreleaser.yml` is NOT modified in DROP_3 (falsification C4 attack on silent release-tooling coupling). Per §2.10. A future release-flow cutover drop repoints `main:` to `next/cmd/hylla`."

R2 drop's `PLAN.md:32` adds `Release-tooling cutover (.goreleaser.yml repoint)` to the explicit-exclusion list.

Cross-check the file claim: I read `/Users/evanschultz/.../polyglot-foundation/.goreleaser.yml:1-20`; line 5 contains `main: ./cmd/hylla` verbatim. R2 cite resolves. The §8.9 sentinel command (`git diff polyglot-foundation^ -- .goreleaser.yml`) is mechanically executable — diff against the prior commit is standard git. Soft caveat: the sentinel's choice of `polyglot-foundation^` (parent of the current branch tip) is a moving target; at DROP_3 commit time it points one commit back, but if DROP_3 spans several commits the sentinel must rebase against the DROP_3 baseline commit, not the literal `polyglot-foundation^`. Minor; non-blocking. **Landed.**

### C5 — `landed`. `mage check` semantics sharpened; per-file 90% gate dropped; per-package floor stands.

C5's attack: three independent semantics rolled into `check` with no reconciliation — zero-test packages, 70% per-package floor, 90% per-file gate. R1 §7.2 / §7.3 had per-file 90%; §9.5 said skip testless; §6 said "Coverage threshold is enforced even though `internal/core` is the only package with tests" (opposite direction).

R2 SKETCH §6 (line 134):

> "**`check`** — the default verification target. Runs `go test -race -coverprofile=cover.out -covermode=atomic ./...` + `go vet ./...`. Coverage threshold (70% floor per SPEC §1.2.1) is applied **per-package, only to packages that have test files** — packages with zero `*_test.go` files are excluded from the gate (per §9.5 lock). This is Go's standard granularity; per-file thresholds are not enforced. DROP_3 has tests in `internal/core` only; the gate applies there."

R2 §7.2 acceptance line 167:

> "`mage checkPkg internal/core` passes with package coverage ≥ 70% (90% target per SPEC §1.2.1)."

Per-FILE language is gone; 90% is a target on the package, not the file. R2 §9.5 (line 192) clarifies: "≥70% per-package on every package that has at least one `*_test.go` file; testless packages skipped from the gate (Go's standard granularity, not per-file)."

R2 §8.6 (line 179) sentinel: "`mage check` from `next/` reports ≥ 70% coverage on every package that has at least one `*_test.go` file. Packages with zero test files are excluded from the gate (per §9.5). DROP_3 enforces this against `internal/core` only."

Cross-check `SPEC.md:30` (§1.2.1): *"Coverage: 70% per-package floor; 90% target for service packages."* — R2 SPEC cite is correct; SPEC's own granularity is per-package. R2 honors SPEC.

R2 §6 also adds `checkPkg` to the magefile target list (line 135) — addresses R1 F7 Note 1's concern that `mage checkPkg <pkg>` is required by WORKFLOW.md Phase 5 for per-droplet verification. Four targets now (`build`, `check`, `checkPkg`, `fix`), matching §8.3 sentinel: "`mage -l` from `next/` returns exactly four targets." Internally consistent.

R2 §7.1 acceptance line 154: "`mage check` from `next/` passes. With zero test files, the coverage gate is a no-op (gate applies per-package only to packages that have tests, per §9.5)." — replaces R1's "OR" ambiguity with a single decision. **Landed.**

### C6 — `landed`. Help stub re-locked to `"hylla CLI"` bare identifier; positioning string rejected.

C6's attack: R1 §9.4 locked `"hylla — graph-driven development primitives"` which previews SPEC §1's mission line as positioning.

R2 SKETCH §9.4 (line 191):

> "**§9.4 Help stub content** — RE-LOCKED R2: `\"hylla CLI\"` bare identifier. Round 1's `\"hylla — graph-driven development primitives\"` previewed SPEC §1's mission line as positioning (falsification C6 attack). The bare identifier ships nothing beyond the binary name + the 'this is a CLI' disambiguation."

R2 §8.5 sentinel (line 178): "`next/bin/hylla --help` prints `\"hylla CLI\"` on stdout (locked per §9.4 R2) and exits 0. The bare identifier is checked literally; a positioning string like `\"hylla — graph-driven development primitives\"` (the rejected draft 1 stub) would fail this sentinel."

R2 §7.1 acceptance line 153: "`hylla --help` (after `mage build`) prints `\"hylla CLI\"` (the locked stub per §9.4 R2) and exits 0."

R2 §1 goal bullet line 17: "`hylla` binary (the rebuild's CLI) compiles and returns a stub `--help`." (Neutral phrasing.)

R2 drop's `PLAN.md:21`: "`next/cmd/hylla --help` prints `\"hylla CLI\"`." — coordinated.

Three references (§7.1, §8.5, §9.4) name the exact literal `"hylla CLI"`; §1 + drop PLAN.md coordinate. The literal is content-neutral per §10 line 203 attack vector ("help stub is content-neutral"). The R1 collision between §9.4 and §10 dissolves. **Landed.**

### C7 — `landed-via-collapse`. Droplet count 3 → 2; chain edge becomes a true directional dependence.

C7's attack: 3.2 → 3.3 strict chain conflated *package serialization* (commute-able) with *droplet dependence* (directional). The R1 falsification recommended either rewording the chain or removing droplet 3.3.

R2 drops droplet 3.3 entirely (per C3 landing). R2 §7 (line 142) now has two droplets: `3.1 → 3.2`, strict chain. The remaining edge (`3.2 blocked_by 3.1`) is a true directional dependence — 3.2 writes `internal/core/artifact_ref.go` and runs `mage checkPkg internal/core` which requires the module to exist (3.1's `go.mod` + `magefile.go`). No package-share-only serialization in the residual chain.

R2 §7 prelude line 144's justification is slightly looser than ideal: *"the bootstrap droplet writes only `module-root` and `cmd/hylla`, droplet 3.2 writes `internal/core` — different packages, but the magefile + go.mod themselves are shared infrastructure that 3.2 imports, so serialization still applies."* The "3.2 imports the magefile" framing is imprecise (Go code doesn't `import` a magefile; it depends on the magefile *running* and the `go.mod` *resolving*). But the conclusion (3.2 blocked_by 3.1) is correct because 3.1 must create the module before 3.2 can write Go files into it. The justification is sound even if the prose is loose. Acceptable; non-blocking. **Landed-via-collapse.**

### C8 — `landed`. v2-grep sentinel adds explicit `.sketch-audit-allow.txt` allow-list mechanism.

C8's attack: §8.4 sentinel `grep -ri 'v2\|version 2\|next-gen\|successor' next/` false-positives on legitimate third-party version pins (golangci-lint v2, GoReleaser v2, etc.).

R2 SKETCH §8.4 (line 177):

> "**§8.4 No `v2` / successor framing in rebuild prose.** `grep -ri 'v2\|version 2\|next-gen\|successor' next/` returns zero matches against rebuild-authored content (rebuild Go files, godoc, READMEs). **Allow-list mechanism:** third-party version refs (e.g. `GoReleaser v2`, `golangci-lint v2`, `Dgraph v25`, `Bubble Tea v2.x`) are pre-known and allow-listed in a small `.sketch-audit-allow.txt` file at drop dir root (one literal substring per line). The grep filters out any line containing an allow-list substring before counting matches. This mirrors the closeout audit pattern surfaced in `REFINEMENTS.md` DROP_2 entry 5."

The mechanism is concrete: a `.sketch-audit-allow.txt` file with one literal substring per line; grep filters out any matching line before zero-match assertion. Mechanically executable. The named exemplars (GoReleaser v2, golangci-lint v2, Dgraph v25, Bubble Tea v2.x) cover the four C8 attack candidates.

Note: R2 places the allow-list file at "drop dir root" — the DROP_3 dir, not the worktree root. This couples the audit file to the drop boundary, which is sensible (different drops can have different allow-lists). Implementation hint left to droplet 3.1 builder. Mechanically executable as a sentinel. **Landed.**

### C10 — `landed`. Future-drop CLI-test gate added as §9.8.

C10's attack: §9.5's testless-package carve-out is silent about how it scales — verbal "later drops bring real tests" is not in any sentinel or QA gate.

R2 SKETCH §9.8 (line 195):

> "**§9.8 Future-drop CLI-test gate** — NEW R2: §9.5's testless carve-out applies ONLY in DROP_3 for `cmd/hylla` (stub). Future drops that add real CLI subcommands to `next/cmd/` MUST add per-subcommand tests; the carve-out is not a permanent escape hatch (falsification C10 mitigation). This binds future drops, not DROP_3 itself."

The gate is named but not (yet) backed by a sentinel command — it's a verbal obligation on future drops' sketch-QA agents. C10's recommended mitigation was: *"the subcommand drop's sketch-QA fires a counterexample on any subcommand droplet that ships without a test."* R2 §9.8 phrases this as a MUST on future drops' sketches. The enforcement substrate is "the future drop's sketch-QA agent reads §9.8 and attacks any test-less subcommand droplet" — which is decorative *until* a future CLI-subcommand drop's sketch is written.

That said, R2 §9.8 is the correct artifact: it lives in the lock list of the foundational drop (DROP_3), so any future sketch-QA agent reviewing a CLI-subcommand drop has a binding rule to anchor against. C10 itself recognized this is the best available enforcement absent a runtime gate. R2 §9.8 lands the rule into the durable record. **Landed.**

---

## R1 Findings Not in the Blocking Set

R1 also surfaced non-blocking findings (F2 framing, F5 forward-only framing, F7 Note 1, F9 empty-ArtifactID, F11 §7.1 OR-alternative, F12 §4 line-68 off-by-two + §8.7 soft sentinel + §8.8 cite). The R2 spawn brief did not require these to land; checking briefly for completeness:

- **F2 + F5 (framing of `version_*` as legacy/fallback):** R2 §5.1 + §9.2 now treat `version_*` as the SCHEMA INVARIANT (not "legacy / fallback"). Framing inverted to match SPEC. **Folded.**
- **F7 Note 1 (`checkPkg` in DROP_3 magefile):** R2 §6 explicitly includes `checkPkg` as one of the four magefile targets (line 135). WORKFLOW.md Phase 5 gate now satisfiable on DROP_3. **Folded.**
- **F9 (empty-ArtifactID `String()` contract):** R2 §5.1 line 122 names this as a planner decision (returns `""` OR panics — *"Document the choice."*). Still deferred to planner; explicit in test coverage list. **Acceptable defer.**
- **F11 (§7.1 OR-alternative):** R2 §7.1 line 154 drops the OR ("With zero test files, the coverage gate is a no-op"). Single decision, matches §9.5. **Folded.**
- **F12 / §4 line 68 off-by-two:** R2 §4 line 70 now reads *"Files: 4 production + 1 test."* — and R2 §8.2 sentinel says "exactly 4 files (3 production + 1 test)". The two counts use different scopes: §4 counts all files including `go.mod` (4 production = `go.mod` + `magefile.go` + `cmd/hylla/main.go` + `internal/core/artifact_ref.go`); §8.2 sentinel `find next/ -type f -name '*.go'` returns Go files only (3 production .go + 1 test .go = 4). The two are internally consistent if you read §4 as "all files" and §8.2 as ".go files only." Marginal: §4's prose count is potentially confusing because the §4 tree block shows 4 file *icons* + a separate `go.mod`. Minor; flagged as F17.
- **F12 / §8.7 soft sentinel:** R2 §8.7 (line 180) is *"All verification routes through mage targets. The `go test` invocation **inside** `mage check`'s implementation does not count — that is the canonical path."* Phrased as a process invariant, not a grep. **Acceptable.**
- **F12 / §8.8 cite:** R2 §8.8 (line 181) cites SPEC §3.1.13 — the forward-only invariant. The R2 godoc at §5.1 ALSO cites §3.1.2, which §8.8 sentinel does not require. Cite resolves. **Acceptable.**

No R1 finding was silently dropped.

---

## New R2 Findings F16+

R2's revisions introduced some surfaces R1 didn't review. Auditing them per the spawn brief:

### F16 — `pass-with-notes`: §5.1 still offers bare `VersionStart / VersionEnd` fields on `ArtifactRef` as one shape — re-introduces C9's SPEC §3.1.1 tension

**Subject** (R2 SKETCH §5.1 lines 111-114):

> "Exact final shape is the planner's call. Two viable shapes:
> - `Version` as a separate struct with `Start` / `End int64` fields (above). Composable; methods like `Open()` / `Contains(int64)` attach naturally.
> - Bare `VersionStart` / `VersionEnd int64` fields on `ArtifactRef` itself. Simpler; matches current-tree `internal/cli/mcp_queries.go` filter shape directly."

R1 falsification C9 attacked this exact deferral: bare-fields-on-ArtifactRef makes `ArtifactRef` a 4-tuple, which contradicts SPEC §3.1.1's `ArtifactRef = (artifact_id, branch)` 2-field framing. C9 recommended the SKETCH lock the shape to "ArtifactRef is two fields; window is separate."

R2 §9.2 (line 189) re-states both shapes as acceptable: *"`Version{Start, End int64}` struct OR bare `VersionStart` / `VersionEnd` fields on `ArtifactRef` — planner picks the exact shape during Phase 1."* — same defer.

Cross-check `SPEC.md:198` (§3.1.1): *"`ArtifactRef = (artifact_id, branch)` as the foundation key. ... The `(artifact_id, branch, version_start, version_end)` shape is the **load-bearing index** for time-travel + multi-branch + cross-snapshot queries."*

SPEC explicitly names `ArtifactRef` as `(artifact_id, branch)` — two fields. The 4-tuple `(artifact_id, branch, version_start, version_end)` is described as the load-bearing INDEX, not as `ArtifactRef`'s Go shape. If the planner picks bare-fields-on-ArtifactRef, the Go type's shape diverges from SPEC §3.1.1's definition.

**Consequence:** Plan-QA round 1 likely catches this against SPEC §3.1.1 (the falsification subagent that fires on the planner's output will re-fire C9). The drop loops a planner-round. C9 was non-blocking in R1 (orch deferred to planner), so this is consistent with that decision, but it's worth surfacing to dev as a deliberate plan-QA-loop cost.

**Verdict: pass-with-notes.** The R2 spawn brief did NOT include C9 in the blocking list, so leaving the shape ambiguous is within the orch's authority. But the planner's bare-fields option remains in tension with SPEC §3.1.1. Recommendation: the orch's planner spawn prompt should pre-emptively tell the planner "Pick the separate-struct shape; bare-fields-on-ArtifactRef makes ArtifactRef a 4-tuple, which contradicts SPEC §3.1.1's 2-field definition." That saves the plan-QA round.

### F17 — `pass-with-notes`: §4 file-count prose mixes Go-file count and all-file count without flagging the scope distinction

**Subject** (R2 SKETCH §4 line 70):

> "Files: 4 production + 1 test. No subdirectories beyond what is shown. No `Doc()` mage target. No README inside `internal/core/` (godoc on the package declaration suffices)."

The §4 tree block (lines 57-68) lists 5 file entries: `go.mod`, `magefile.go`, `cmd/hylla/main.go`, `internal/core/artifact_ref.go`, `internal/core/artifact_ref_test.go`. Of those, `go.mod` is not a Go file; the other 4 are.

§4 prose ("4 production + 1 test") counts ALL files including `go.mod`. §8.2 sentinel `find next/ -type f -name '*.go'` returns exactly 4 (`magefile.go` + `main.go` + `artifact_ref.go` + `artifact_ref_test.go` = 3 production .go + 1 test .go = 4 Go files). The two are internally consistent *if* you read §4 as "all files in the §4 tree block" and §8.2 as ".go files only" — but §4 line 70 doesn't flag the scope distinction. The R2 spawn brief asserted "§4 tree = 3 production + 1 test files" which matches the .go-only reading.

**Consequence:** Marginal. A planner reading §4 in isolation might misread the count. §8.2 is mechanically correct (the find command is well-formed). No build hazard.

**Recommendation:** Re-word §4 line 70 to "Files: 3 production Go files + 1 test Go file + `go.mod` (5 total)." Or simply align §4 prose with §8.2's .go-only count. Non-blocking polish.

### F18 — `pass-with-notes`: §8.9 sentinel uses `polyglot-foundation^` which is a moving target across DROP_3's commit span

**Subject** (R2 SKETCH §8.9 line 182):

> "Sentinel: `git diff polyglot-foundation^ -- .goreleaser.yml` shows no changes from the previous DROP_3 commit baseline."

If DROP_3 lands across multiple commits (planner commit + droplet 3.1 commit + droplet 3.2 commit + closeout commit), `polyglot-foundation^` (HEAD~1) only checks the most recent commit, not the full DROP_3 commit span. A goreleaser edit in an earlier DROP_3 commit would slip through.

The correct sentinel would diff against the DROP_3 baseline commit — i.e. the commit immediately before droplet 3.1 started, or the `BLANK_FOUNDATION_BASELINE` tag if one exists. Practical fix: name the baseline as `git merge-base polyglot-foundation main` (the divergence point with `main`) or capture the baseline SHA in §8.9 as part of the lock.

**Consequence:** Mechanical false-negative possible. Non-blocking for sketch-QA close because the *intent* of the sentinel is clear — and §2.10 + §9.7 lock the deferral verbally. But the sentinel as written is loosely specified for a multi-commit drop.

**Recommendation:** Tighten §8.9 sentinel command to either (a) "diff against the DROP_3 baseline commit (captured at closeout)" or (b) "the `.goreleaser.yml main:` field literal equals `./cmd/hylla` after DROP_3 lands — `grep -E '^\s*main:\s*\./cmd/hylla' .goreleaser.yml` returns exactly 1 match." Option (b) is content-based, not diff-based, and immune to the commit-span issue.

### F19 — `pass`: §7 prelude justification is loose but the conclusion holds

**Subject** (R2 SKETCH §7 prelude line 144):

> "Two droplets, strict chain `3.1 → 3.2`. Same Go module — serialized per project CLAUDE.md 'Package-share serialization' rule (the rule fires when droplets share a Go *package*; the bootstrap droplet writes only `module-root` and `cmd/hylla`, droplet 3.2 writes `internal/core` — different packages, but the magefile + go.mod themselves are shared infrastructure that 3.2 imports, so serialization still applies)."

The "magefile + go.mod ... that 3.2 imports" framing is imprecise. Go code does not `import` a magefile, and the `go.mod` is not an import target — it's a module manifest. The actual reason 3.2 is blocked by 3.1 is simpler: 3.1 must create the module (`go.mod`) before 3.2 can write Go files into a non-existent module, AND the magefile must exist before `mage checkPkg internal/core` can run.

**Consequence:** The conclusion (`3.2 blocked_by 3.1`) is correct. The justification prose is loose but doesn't introduce an error. Reader-level confusion only.

**Verdict: pass.** Conclusion stands; prose could be sharpened. Non-blocking.

### F20 — `pass`: SPEC §3.1.5 cite in R2 §2.11 + §9.6 resolves cleanly

**Subject** (R2 SKETCH §1 line 22): "`EnrichmentMode` (SPEC §3.1.5) was in draft 1 §5.2 / droplet 3.3." R2 §9.6 line 193: "`EnrichmentMode` (was draft 1 §5.2 / droplet 3.3) is unreachable in DROP_3's scope".

Cross-check `SPEC.md:202` (§3.1.5): *"The `EnrichmentMode` axis (`structural_only` / `embeddings_only` / `full_enrichment`) per `internal/core/ingest_modes.go`."* — cite resolves. The deferral notes don't re-introduce the type into DROP_3; they cite where it WAS in draft 1 and where it WILL eventually land. Clean. **Pass.**

---

## Sentinel mechanical-executability spot-check (§8 R2)

Walking the eight §8 sentinels for mechanical executability on the R2 deliverables (excluding the §8.9 caveat in F18):

- **§8.1** module isolation: `grep -r "github.com/evanmschultz/hylla[^-]" next/` — executable.
- **§8.2** tree shape: `find next/ -type f -name '*.go'` exact-4 — executable.
- **§8.3** `mage -l` returns exactly four targets — executable.
- **§8.4** v2-grep with `.sketch-audit-allow.txt` filter — executable; allow-list mechanism named.
- **§8.5** help-stub literal `"hylla CLI"` — executable.
- **§8.6** coverage ≥70% on tests-having packages — executable via `mage check` output parse.
- **§8.7** "all verification routes through mage" — process invariant, not a single command. Acceptable as a soft sentinel.
- **§8.8** `grep -E "SPEC §3\.1\.13" next/internal/core/artifact_ref.go` returns ≥1 match — executable.
- **§8.9** see F18.

Coverage is good. **Pass on §8 mechanical executability** (modulo F18's tightening recommendation).

---

## Scope-exclusion (§2 R2) exhaustiveness check

R2 §2 carries 11 exclusion bullets (§2.1 - §2.11). Cross-check against §5 / §6 / §7 inclusions:

- §5.1 `ArtifactRef` + `Version` — pure value types, imports `math` (for `MaxInt64`). No port, no adapter, no storage. ✓
- §5.2 _(removed)_ — n/a.
- §6 magefile targets — `go` toolchain + `gofumpt` + `github.com/magefile/mage`. No internal Hylla deps. ✓
- §7.1 droplet 3.1 — module bootstrap; no port/adapter/service imports. ✓
- §7.2 droplet 3.2 — `internal/core` package; no port/adapter/service imports. ✓

§2 exhaustively excludes ports (§2.1-§2.4), magefile-target overgrowth (§2.7), config-graph (§2.8), update policy (§2.9), release tooling (§2.10), EnrichmentMode (§2.11). The §5 / §6 / §7 inclusions don't require anything in §2's exclusion list. **Internally consistent.**

The R1 F6 leak (drop's `PLAN.md` declaring `internal/storage/`) is closed — R2 `PLAN.md:5-6` no longer mentions storage. The two documents now coordinate. ✓

---

## Verdict

**`pass-with-notes`** — R2 lands every R1 blocking finding (F4, F6, C1, C2, C3, C4, C5, C6, C7, C8, C10) with concrete mitigations + sentinels + locks. No silent drops. New sections (§2.10 / §2.11 / §8.4 allow-list / §8.5 literal stub / §8.9 goreleaser sentinel / §9.6 / §9.7 / §9.8) all cite real SPEC text + real R1 attack references. Droplet collapse (3 → 2) is self-consistent across §1 / §4 / §7 / §8.2 / drop `PLAN.md:34`. Help-stub literal `"hylla CLI"` consistent across §7.1 / §8.5 / §9.4 / drop `PLAN.md:21`. SPEC cites (§3.1.1 / §3.1.2 / §3.1.5 / §3.1.13 / §3.7 / §1.1.10 / §1.2.1 / §2.4 / §2.5) all resolve verbatim against `SPEC.md:198 / 199 / 202 / 210 / 270-277 / 26 / 30 / 127 / 142`. R1 axis-name reconciliation is complete: no `snapshot_*` or `Snapshot` references in R2 SKETCH.md or drop `PLAN.md` as current contracts; the only `snapshot_*` mentions are historical-context references in §9.2 + §10 (acceptable — they cite the R1 mistake, they don't perpetuate it).

**Notes (R2-introduced, non-blocking for sketch-QA close):**

- **F16** (load-bearing-ish): §5.1's still-offered bare-fields-on-`ArtifactRef` shape re-introduces R1 C9's SPEC §3.1.1 tension. C9 was non-blocking in R1, so this is consistent — but recommend the orch pre-empt with the planner spawn prompt to pick `Version`-as-separate-struct, saving a plan-QA loop.
- **F17** (polish): §4 line 70 prose ("4 production + 1 test") counts all files including `go.mod`; §8.2 sentinel counts Go files only (4 = 3 prod + 1 test). Both internally consistent; reword §4 to align.
- **F18** (sentinel-tightening): §8.9 `git diff polyglot-foundation^ -- .goreleaser.yml` is loose for multi-commit drops. Recommend content-based variant: `grep -E '^\s*main:\s*\./cmd/hylla' .goreleaser.yml` returns exactly 1 match.
- **F19** (prose polish): §7 prelude justification ("3.2 imports the magefile + go.mod") is loose; conclusion holds.

None of F16-F19 blocks sketch-QA close. The R2 spawn brief required mitigation-landing for the R1 blocking set + axis cleanliness + new-section cite resolution + droplet self-consistency. All four required surfaces pass.

**Recommendation to orch:** sketch-QA Round 2 closes `pass-with-notes`. Hand off to the planner subagent for Phase 1 with two pre-emptive directions in the planner spawn prompt: (1) pick the `Version`-as-separate-struct shape (resolves F16 ahead of plan-QA); (2) tighten §4 line 70 prose to align with §8.2's Go-file-only count (resolves F17). F18 + F19 are polish-level and can land at any later revision.

**Verdict: `pass-with-notes`** — sketch-QA Round 2 proof pass clears.
