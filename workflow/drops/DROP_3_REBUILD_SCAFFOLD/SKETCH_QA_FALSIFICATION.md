# DROP_3 — Sketch QA Falsification (Round 1)

**Reviewer:** sketch-QA falsification subagent (cold read)
**Sketch under attack:** `workflow/drops/DROP_3_REBUILD_SCAFFOLD/SKETCH.md` (draft 1, authored 2026-05-12)
**Source contracts:** `SPEC.md` (DROP_2 closed 2026-05-11)
**Authored:** 2026-05-12 (sketch-QA round 1)

Falsification asks *"can I construct a case where this design is wrong?"* Counterexamples below name the specific SKETCH line under attack, the construction, the implication if accepted unchanged, and either a recommended mitigation or an explicit-accept rationale. Attacks that did not land are omitted (no padding).

---

## Counterexample C1 — SKETCH §5.1 cites a SPEC section that does not say what SKETCH claims it says

**SKETCH lines under attack:** §5.1 godoc lines 92-95 (`SKETCH.md:92-95`):

> `// Snapshot bounds an artifact row's validity window using the snapshot_start`
> `// / snapshot_end axis per SPEC §2.4 modern axis. The rebuild commits to this`
> `// axis from day one; the legacy version_start / version_end fallback per`
> `// SPEC §3.1.2 is NOT carried forward …`

Plus the §9.2 LOCKED decision row (`SKETCH.md:210`): "`snapshot_*` axis from day one (SPEC §2.4 modern)."

**Concrete construction.** SPEC §2.4 (`SPEC.md:127-139`) is titled **"`internal/ports/*` interfaces"** and enumerates the 7 ports (`StoragePort`, `LedgerPort`, `Logger`, `LSPPort`, `ParserPort`, `GitDiffPort`, `EnrichmentPort`). It contains zero references to a "modern snapshot axis," zero references to `snapshot_start` / `snapshot_end`, and zero references to a `Snapshot` window contract. The closing sentence is "The port surface IS the rebuild's adapter contract" — nothing about a snapshot axis.

Worse, the canonical SPEC contract for the version-window axis is the OPPOSITE of what SKETCH claims it cites:

- SPEC §3.1.1 (`SPEC.md:198`): "`ArtifactRef = (artifact_id, branch)` as the foundation key. … The `(artifact_id, branch, version_start, version_end)` shape is the **load-bearing index** for time-travel + multi-branch + cross-snapshot queries."
- SPEC §3.1.2 (`SPEC.md:199`): "**`version_start` / `version_end` time-travel schema.** Reads default to "current" (`version_end IS NULL`); explicit `as_of_version` queries see prior rows. **Schema invariant.**"

So SKETCH §5.1's godoc (1) cites a SPEC section (§2.4) that is on a different topic entirely, and (2) explicitly rejects the axis (`version_start / version_end`) that SPEC §3.1.2 names as a **schema invariant**. Hylla's own committed code on `main` (verified via `hylla_node_full github.com/evanmschultz/hylla/internal/core/ArtifactRef`) currently carries BOTH `version_start / version_end` AND `snapshot_start / snapshot_end` fields side-by-side — there is no live precedent for the rebuild's "snapshot-only" axis.

**Implication if accepted unchanged.** DROP_3 ships the foundation type with godoc that (a) cites a fabricated section reference, (b) contradicts the canonical schema invariant from a closed DROP_2 SPEC, and (c) commits the rebuild to a single-axis design that an explicit SPEC §3.1.2 invariant has already named the opposite way. The first builder QA on `next/internal/core/artifact_ref.go` will catch the SPEC contradiction; before then, the planner reading SKETCH §5.1 will write the wrong contract into `PLAN.md`. This is a load-bearing sketch error that propagates downstream.

**Mitigation (recommended).** Rework §5.1 and §9.2 against SPEC §3.1.1 / §3.1.2 as the truth. Two correction paths the dev should choose between:

1. **Honor SPEC literally.** Rename the type from `Snapshot` to `VersionWindow` (or `VersionRange`); fields `VersionStart int64` / `VersionEnd int64`; sentinel `OpenVersionEnd`. SKETCH §5.1 godoc cites SPEC §3.1.2 as the schema-invariant contract. The `snapshot_*` naming gets deferred to whichever later drop owns the Hylla schema decision (DROP_6 storage adapter at earliest, per SPEC §10.10).
2. **Defer the version-window type out of DROP_3 entirely.** DROP_3 ships only `ArtifactRef = (ArtifactID, Branch)` per §3.1.1's *foundation* clause. The time-travel axis (`version_start / version_end` per §3.1.2) lives with the storage adapter drop where the schema is real. This is the cleaner option — DROP_3 stays irreducible, and the version-window axis lands when its consumer (storage) lands. Couples §3.1.1 to the foundation and §3.1.2 to the storage drop, which matches the SPEC's own §10.10 "DROP_6: storage adapter" line.

Either way, the `snapshot_*` vs `version_*` axis decision needs explicit dev re-LOCK if SKETCH §9.2 stands — and §5.1's "per SPEC §2.4 modern axis" citation must be removed or corrected because SPEC §2.4 simply does not say what SKETCH claims.

---

## Counterexample C2 — Forward-only invariant misframed as a *read* constraint when SPEC §3.7 names it as a *write* constraint

**SKETCH lines under attack:** §5.1 godoc lines 93-95 (`SKETCH.md:93-95`):

> `// SPEC §3.1.2 is NOT carried forward (forward-only ingest per §3.1.13 means`
> `// the rebuild never reads pre-snapshot_* data).`

**Concrete construction.** SPEC §3.7 (`SPEC.md:270-277`) is titled "Forward-only ingest (no historical regression)" and says:

> "Re-ingesting an EARLIER commit for the same `(artifact_ref, branch)` is rejected at the **ingest entry point** with a structured error."
> "'I want to see the older version' is handled by `version_start / version_end` **time-travel reads** (§3.1.2) — no re-ingest required. Time-travel reads expose prior rows via an `as_of_version` query input on read tools."

So forward-only is a constraint on the INGEST WRITER. Reads explicitly RETAIN the ability to view prior rows via `as_of_version`. SKETCH §5.1's "the rebuild never reads pre-snapshot_* data" is exactly the opposite of SPEC §3.7's "time-travel reads expose prior rows" — and SPEC §3.1.2's "explicit `as_of_version` queries see prior rows. **Schema invariant.**"

**Implication if accepted unchanged.** The foundation's godoc encodes a query-side restriction the SPEC explicitly *does not impose*. A later read-side drop (search / nav / refs) will discover that `version_end < now` rows must still be queryable, then revise this godoc and any code patterned on it. The foundation type becomes a load-bearing source of misinformation about a schema invariant.

**Mitigation.** Strike the "the rebuild never reads pre-snapshot_* data" sentence. If SKETCH retains a version-window type at all (see C1), godoc cites SPEC §3.7 correctly: forward-only **writes**; `as_of_version` **reads** remain supported. Better: defer the windowing type out of DROP_3 entirely (C1 mitigation option 2) so the misframing has no surface to land on.

---

## Counterexample C3 — `EnrichmentMode` is unreachable in DROP_3 → "smallest concrete design" violation

**SKETCH lines under attack:** §1 goal bullet (`SKETCH.md:18`) and §5.2 (`SKETCH.md:117-140`):

> "- SPEC §3.1.5 `EnrichmentMode` enum exists with its three constants (`structural_only` / `embeddings_only` / `full_enrichment`)."

**Concrete construction.** Trace every code path that constructs, accepts, or returns an `EnrichmentMode` value within DROP_3's declared scope (§2 exclusions strip ingest, enrichment, embeddings, storage, MCP, CLI subcommands):

1. `cmd/hylla/main.go` (§7.1 Droplet 3.1): help stub. No `EnrichmentMode` usage.
2. `internal/core/artifact_ref.go` (§7.2 Droplet 3.2): `ArtifactRef` + windowing types. No `EnrichmentMode` usage.
3. `internal/core/enrichment_mode.go` (§7.3 Droplet 3.3): defines the type.
4. `internal/core/enrichment_mode_test.go`: tests `Valid()` returns true/false on bounded inputs.

That is the entirety of the type's reachability in DROP_3. The TEST is the only consumer. Project CLAUDE.md § "Go Development Rules" § Structure + Style says: **"Smallest concrete design. No abstraction for hypothetical future variation."** An enum whose only consumer is its own test is by definition an abstraction for hypothetical future variation — there is no live caller, no live branching, no production behavior gated by it. The `Valid()` method is similarly unreachable: nobody in DROP_3 validates an `EnrichmentMode` from external input.

**Implication if accepted unchanged.** DROP_3 ships ~50 LOC of code-plus-test for a type the rebuild cannot exercise. The harm is small in pure LOC terms but real in two other ways: (a) it sets the precedent that "scaffolding drops" ship un-reachable types speculatively for future drops, which violates the SPEC §1.1.10 "clean-slate from contracts" rule because the type IS the contract — it should land *with its first consumer*; (b) the test cannot meaningfully exercise behavior beyond enum equality, padding coverage with trivial assertions and inviting "we already have tests" complacency. SPEC §10.10's proposed drop sequence lists DROP_5 as the `core` types + config drop and DROP_7 as the ingest pipeline foundation — `EnrichmentMode` lands cleanly in DROP_5 or, even better, in DROP_7 where the consumer exists.

**Mitigation.** Drop §7.3 entirely. Defer `EnrichmentMode` to DROP_5 (`core` types drop per SPEC §10.10) or DROP_7 (ingest pipeline). DROP_3 then ships two droplets — 3.1 module bootstrap + 3.2 `ArtifactRef` — and the SPEC §3.1.1 `(artifact_id, branch)` foundation key is the only contract-level type. Sketch §1 goal bullet drops the EnrichmentMode line. Cumulative LOC drops below 100 net, well within the cascade's "atomic" sizing.

Cross-mitigation tie: if dev adopts C1 mitigation option 2 (defer the windowing type), DROP_3 collapses to ONE droplet — pure module bootstrap with a stub `ArtifactRef = (ArtifactID, Branch)` foundation key. That is the most-irreducible-foundation reading of "first scaffolding drop on a new branch," and arguably the right shape.

---

## Counterexample C4 — Tooling-path coupling: `.goreleaser.yml` at branch root points at the OLD tree (`./cmd/hylla`)

**SKETCH lines under attack:** §3 "Module shape — separate `next/go.mod`" (`SKETCH.md:38-49`); §8.2 "tree shape" sentinel (`SKETCH.md:197`).

**Concrete construction.** The polyglot-foundation worktree root currently contains:

- `.goreleaser.yml:5`: `main: ./cmd/hylla` (verified by `Read`).
- `.golangci.yml:5`: `linters: settings: funlen: lines: 100` with no path scoping (verified by `Read`).
- `.golangci.yml:18`: `run: go: '1.26'` (workspace-wide).
- Top-level `magefile.go` (66.7 KB, existing — the OLD-tree build automation).
- Top-level `go.mod` (the OLD-tree module).

After DROP_3 lands, the worktree has TWO Go modules: the old at root, the rebuild at `next/`. The `.goreleaser.yml` `main: ./cmd/hylla` reference is relative to the goreleaser config file's directory (`./cmd/hylla` = worktree-root `cmd/hylla`, the OLD CLI). If a contributor runs `goreleaser build` from worktree root, it builds the OLD binary, not the rebuild's. There is no `.goreleaser.yml` under `next/` proposed by SKETCH. There is no SKETCH discussion of how release tooling handles the two-module world.

Similarly, `.golangci.yml` at worktree root has no `path` or `exclude-dirs` scoping that distinguishes old vs new tree. Running `golangci-lint run ./...` from worktree root would lint both modules cross-cutting (or fail because of cross-module type misuse). SKETCH §6 says the magefile only declares `build / check / fix` — `check` runs `go test -race ./...` (verified at SKETCH.md:146). That `./...` is relative to where the magefile sits (`next/`), so the rebuild's `mage check` is correctly scoped — but external tools invoked outside mage (`golangci-lint` on its own, `goreleaser`) aren't.

**Implication if accepted unchanged.** Goreleaser silently builds the OLD binary on release. CI configs (`.github/workflows/ci.yml`, `release.yml` — both named in SPEC §2.8 as "consumers depend on") may invoke goreleaser; until reviewed, releases would ship the OLD binary unchanged. The SPEC §1.1.10 "clean-slate from contracts" invariant has a structural hole: the rebuild's binary cannot become the artifact `goreleaser` produces without explicit per-module configuration. SPEC §10.5 ("HTTP MCP transport drop") and §10.4 ("Self-ingest baseline migration") both implicitly assume the rebuild eventually supersedes the old tree's binary path — but that supersession requires release-tooling work this SKETCH does not flag.

The `.golangci.yml` workspace-wide config also creates friction for the lint allowance/exclusion rules: rebuild code might justify different linter exclusions than old code, and one shared file forces homogenization.

**Mitigation.** Two complementary edits:

1. Add a §2 boundary-invariant bullet `**§2.10 No release-tool migration in DROP_3.** Goreleaser and CI release flows continue to point at the old tree's binary; rebuild release wiring is its own later drop after the rebuild's `cmd/hylla` actually has substance worth shipping.` This makes the deferral explicit instead of silent.
2. Add §8.9 sentinel: `.goreleaser.yml main:` path remains `./cmd/hylla` after DROP_3 (no accidental edit to point at `next/cmd/hylla`). Sentinel fires false-positive if DROP_3 accidentally touches release tooling.

Optional extension (mitigation, not requirement): add §2.11 noting that `.golangci.yml` linter exclusions may need a path-prefix split when rebuild code's exclusion needs diverge — but defer the actual split to a later drop. Naming the future-friction now means the planner can flag it on the way through, not get blindsided.

---

## Counterexample C5 — §6 magefile target list does not name the package-with-tests vs package-without-tests gating semantics

**SKETCH lines under attack:** §6 (`SKETCH.md:141-152`) + §7.1 acceptance (`SKETCH.md:165`) + §7.2 / §7.3 acceptance "coverage ≥ 90% on this file" (`SKETCH.md:178, 189`) + §9.5 LOCKED (`SKETCH.md:213`).

**Concrete construction.** The `check` target's job per §6:

> "**`check`** — the default verification target. Runs `go test -race ./...` + `go vet ./...` + a coverage threshold check (70% floor per SPEC §1.2.1). Coverage threshold is enforced even though `internal/core` is the only package with tests in DROP_3."

Three independent semantics rolled into one target with no explicit reconciliation in SKETCH:

1. **Zero-test packages must pass cleanly.** §7.1 acceptance says: "`mage check` from `next/` passes with no test files yet (vet + race-test target must accept the zero-test case cleanly, OR the magefile gates on coverage only when tests exist)." OR construct — SKETCH explicitly leaves it ambiguous which.
2. **70% per-package floor on packages with tests.** §8.6 sentinel: "≥ 70% coverage on every package with tests."
3. **90% per-file coverage** on `artifact_ref.go` / `enrichment_mode.go` per §7.2 and §7.3 acceptance.

Now run the construction: at Droplet 3.1 close, packages `cmd/hylla` (zero tests) and the module root (no Go files) exist. `go test -race ./...` over zero-test packages emits `[no test files]` per package — race build still passes. `go tool cover` over zero-test packages outputs nothing. The magefile that "checks coverage" has to choose: does it interpret "no coverage data" as a 0% floor breach, or as "no packages with tests, skip"? §9.5 LOCKED says skip testless packages — but §6 says "Coverage threshold is enforced even though `internal/core` is the only package with tests" — which is the OPPOSITE direction (threshold applied even when only one package qualifies, implying threshold IS enforced not skipped). The two LOCKED decisions point opposite directions for the same scenario.

Add to this the 90%-per-file gate: per-FILE coverage is not Go's standard granularity (Go reports per-package or per-function via `-coverprofile`). The magefile would need bespoke parsing of `-coverprofile` output to enforce per-file. SKETCH §6 does not name this requirement; SKETCH §7.2 acceptance bullet just states "coverage ≥ 90% on this file" as if it were a standard mage target capability.

**Implication if accepted unchanged.** Droplet 3.1's builder hits the magefile-design fork — does `check` allow no-test packages? do they count against the 70% floor? — with no SKETCH guidance. Builder picks one interpretation, build-QA may pick the other, the round-2 builder revises, the round-3 builder hits the OTHER ambiguity (per-file 90%) and finds Go's standard tooling doesn't measure per-file. The shakedown drop becomes a magefile-implementation grind instead of a workflow shakedown.

Worse: when DROP_4 / DROP_5 add packages without tests for short windows (a new domain landing before its tests), this same fork re-fires.

**Mitigation.** Sharpen §6 with three explicit semantics, then sharpen §7.1 / §7.2 / §7.3 acceptance:

1. `check` skips coverage checks on packages with zero test files (§9.5's reading; §6 text revised to match).
2. `check` enforces a 70%-per-package floor on packages that DO have test files (matches SPEC §1.2.1).
3. **Drop the per-file 90% acceptance.** Replace with per-package 90% on `internal/core` after 3.2 + 3.3 land. Go's tooling measures per-package; per-file is bespoke and unnecessary for a foundation type.

If the dev wants per-file enforcement, that's a magefile feature worth a separate later drop (it ships with the tooling that needs it, not as a side effect of the foundation drop).

---

## Counterexample C6 — Help stub content advertises positioning, not a stub

**SKETCH lines under attack:** §9.4 LOCKED (`SKETCH.md:212`):

> "**§9.4 Help stub content** — DECIDED: `"hylla — graph-driven development primitives"` one-liner."

**Concrete construction.** §10 attack-vector enumeration (`SKETCH.md:221`):

> "**Help stub**: does this drop preview MCP / CLI surface it shouldn't? (Should not — help stub is content-neutral.)"

The locked content is *not* content-neutral. "graph-driven development primitives" is a direct extraction of SPEC §1's opening mission line (`SPEC.md:13`): "Hylla is a **flexible primitives provider for graph-driven development across multi-domain artifacts**." It commits the CLI's first-impression text to the rebuild's load-bearing pitch — *before* any actual surface exists to back it. A user running `hylla --help` after DROP_3 sees a mission statement attached to a binary that does literally nothing else. The juxtaposition is misleading marketing.

The trade-off is between two SKETCH self-rules:

- **§9.4 LOCKED:** ship a content-ful one-liner so the help stub isn't blank.
- **§10 attack vector:** help stub must not preview surface.

These collide. "graph-driven development primitives" PREVIEWS the rebuild's positioning, even if it doesn't preview tool names. The content-neutral choice would be a deliberately-bland string ("hylla — placeholder" or "hylla CLI (rebuild scaffolding)") that signals "this binary is not yet functional," not "this binary is the production surface for our mission."

**Implication if accepted unchanged.** Anyone scanning the rebuild's progress runs `hylla --help` and gets a confident mission-statement that the rebuild has not earned yet. Pre-MVP positioning per the user's `feedback_no_v2_naming.md` rule says the rebuild *is* the design, not a successor — but it isn't a *shipped* design either. A help stub that confidently advertises Hylla's mission misrepresents the maturity of the binary by one full SPEC's worth of work.

**Mitigation.** Re-LOCK §9.4 to a deliberately-stub one-liner. Two candidates:

1. `"hylla (rebuild scaffolding — no commands yet)"` — explicit about maturity.
2. `"hylla — pre-MVP rebuild; see SPEC.md"` — explicit pointer at the contract.

Either signals "this binary is in motion, not finished" without leaking positioning. SPEC §1 mission text reappears on the help stub when the binary actually does the things the mission claims it does.

**Explicit-accept rationale (alternate path).** If dev prefers the current §9.4 content because "the help text accurately describes the rebuild's target" and accepts the maturity-misrepresentation cost, fine — but the SKETCH should then strike the §10 "help stub is content-neutral" bullet as misleading self-assertion. Either change §9.4 or change §10 — they cannot both stand as-is.

---

## Counterexample C7 — 3.2 → 3.3 strict chain conflates *package serialization* with *droplet dependence*

**SKETCH lines under attack:** §7 prelude (`SKETCH.md:155`) + §7.3 `Blocked by: 3.2` (`SKETCH.md:190`).

**Concrete construction.** Project CLAUDE.md § "Drops and Droplets" (per the canonical rule on hylla/main, mirrored by this worktree's WORKFLOW.md § Phase 1 step 5):

> "**Droplets sharing a package MUST have explicit `blocked_by`** between them. A Go package is one compile unit; parallel builders on the same package trip over each other's `mage checkPkg <pkg>` runs."

That rule justifies **serialization** between 3.2 and 3.3, not **directional dependence**. Look at the actual code Goods:

- 3.2 writes `internal/core/artifact_ref.go` + `internal/core/artifact_ref_test.go`.
- 3.3 writes `internal/core/enrichment_mode.go` + `internal/core/enrichment_mode_test.go`.

Zero symbol overlap. Zero shared types. The only relationship is "same package, must serialize on `mage checkPkg internal/core`." If you swap their order — 3.3 first, then 3.2 — nothing breaks. So `blocked_by: 3.2` is mis-attributing the dependence: 3.3 doesn't depend on 3.2's *content*, it depends on 3.2's *exclusive write window on the package*. Either could be first.

This matters because SKETCH §7 says "Three droplets, strict chain 3.1 → 3.2 → 3.3" — committing the planner to a serialization that's stricter than necessary, and (combined with C3's argument that 3.3 should probably not exist at all) over-decomposing the drop.

**Implication if accepted unchanged.** Two effects:

1. The cascade's first build drop teaches the rebuild's planner the wrong default: "different files in same package → chain them." That precedent propagates. Future drops over-serialize and the parallel-eligible cases under SPEC §10.11 ("Per-language adapters … all parallel after DROP_4 + DROP_5 + DROP_7 land") get over-blocked at the package-serialization level.
2. If 3.2 hits a build-QA failure (which is plausible — version-window axis is contested, see C1), 3.3 stays blocked even though it has no semantic dependence. A QA loop on 3.2 idles 3.3 unnecessarily.

**Mitigation.** Reword §7 prelude and §7.3 `Blocked by`:

- §7 prelude: "Three droplets. 3.1 must finish first (creates the package). 3.2 and 3.3 are siblings sharing `internal/core` — they serialize per the package-share rule, but either order is valid; the planner picks one at Phase 1."
- §7.3 `Blocked by: 3.2` becomes `Blocked by: 3.1 (and serialized after 3.2 per package-share rule; either 3.2 or 3.3 may finish first as long as both are sequential)`.

If C3 mitigation lands (drop 3.3 entirely), this counterexample dissolves — there's no second droplet to serialize. C3 and C7 stack cleanly.

---

## Counterexample C8 — §8.4 grep sentinel false-positives on legitimate third-party version pins

**SKETCH lines under attack:** §8.4 (`SKETCH.md:199`):

> "**§8.4 No `v2` / successor framing.** `grep -ri 'v2\|version 2\|next-gen\|successor' next/` returns zero matches (allow-list third-party version refs if they crop up)."

**Concrete construction.** The sentinel runs against `next/`. The magefile in `next/magefile.go` (per §7.1) will, by precedent of the old-tree `magefile.go:51-58`, pin tool versions like:

```go
const (
    gofumptVersion       = "v0.9.2"
    goplsVersion         = "v0.21.1"
    golangciLintVersion  = "v2.11.4"     // <-- contains literal "v2"
    mageVersion          = "v1.17.0"
)
```

Note `golangciLintVersion = "v2.11.4"`. The literal string contains `v2`. SPEC §2.8 already names "golangci-lint v2 schema" as a current-tree non-Go contract artifact. SKETCH §8.4 says "allow-list third-party version refs if they crop up" — but says nothing about HOW. The sentinel `grep -ri 'v2\|version 2\|next-gen\|successor' next/` is not parameterized for an allow-list; it's a hard zero-match assertion.

A second class of construction: `next/.goreleaser.yml` (if DROP_3 ships one — SKETCH doesn't say) typically opens with `version: 2` per goreleaser's own config-format-version field. The literal `version: 2` is `version` + space + `2` — does `version 2` match? The regex is `version 2` literal (one space). `version: 2` has a `:` between, so it does NOT match. Fine, that one's narrow. But `mage v2` or `Charm v2` references in design comments WOULD match.

**Implication if accepted unchanged.** Droplet 3.1 builder writes the magefile with `golangciLintVersion = "v2.11.4"` (or similar), runs §8.4 sentinel as part of acceptance, gets a positive match, and either:

(a) Removes the version pin to satisfy the sentinel — and the rebuild loses build-tool determinism, regressing on SPEC §7.5 ("Plain `mage <target>` from the worktree root. No ad-hoc env overrides.") which implicitly relies on pinned tool versions.

(b) Adds an ad-hoc allow-list — but the allow-list mechanism isn't in §8.4, isn't in the magefile, isn't in the magefile target's regex; it has to be invented during the build.

(c) Lowers the version below `v2` — i.e. downgrade golangci-lint, which is regression.

None of these is satisfying.

**Mitigation.** Rewrite §8.4 with an explicit allow-list pattern up front, two parts:

1. Sentinel command: `grep -riE '(v2(\W|$)|version 2|next-gen|successor)' next/ | grep -vE '(golangci-lint|gofumpt|gopls|mage|goreleaser|tree-sitter|Charm)'` — first grep finds candidates; second `grep -v` strips known third-party tool / library names.
2. SKETCH names the allow-list explicitly: "Third-party version refs allowed: `golangci-lint vN`, `gofumpt vN`, `gopls vN`, `mage vN`, `goreleaser vN`, `tree-sitter vN`, `Charm vN` / `Charm-log vN`. Add new allow-list entries via SKETCH revision."

This converts the sentinel from a hard-zero gate into a curated gate. The closeout pattern referenced in `HYLLA_FEEDBACK.md` (which currently has no v2-allowlist entry, verified by `Read`) gets a real allow-list pattern to anchor against.

Alternate accept (weaker): defer §8.4 to droplet 3.1's actual encounter — let the builder discover and add the allow-list when the magefile needs `v2.11.4`. But that's the same problem as C5: leaving the build to discover SKETCH ambiguity defeats sketch's job.

---

## Counterexample C9 — `Snapshot` shape ambiguity defers a load-bearing call from sketch to planner without a decision rule

**SKETCH lines under attack:** §5.1 trailing paragraph (`SKETCH.md:106`):

> "Exact final shape is the planner's call (`Snapshot` as a struct vs `SnapshotStart` / `SnapshotEnd` as bare `int64` fields on `ArtifactRef` are both viable)."

Plus §9.2 LOCKED restates: "`Snapshot{Start, End int64}` struct OR bare `SnapshotStart` / `SnapshotEnd` fields on `ArtifactRef` both acceptable — planner picks the exact shape during Phase 1."

**Concrete construction.** The two shapes have measurably different downstream consequences:

- **Struct `Snapshot{Start, End int64}` separate from `ArtifactRef`.** Future callers pass `(ArtifactRef, Snapshot)` as two arguments. Time-travel reads (per SPEC §3.1.2) take the `Snapshot` independently — `Snapshot` is the cursor, `ArtifactRef` is the row identity. This matches SPEC §3.1.1's `(artifact_id, branch, version_start, version_end)` as a *4-tuple index* — the version-window is part of the row key but distinct from the row identity.
- **Bare `SnapshotStart` / `SnapshotEnd` on `ArtifactRef`.** Every `ArtifactRef` value carries the window. The window becomes inseparable from row identity. Time-travel reads must construct a new `ArtifactRef` per query window — `ArtifactRef` is no longer a stable handle, it's a windowed query.

The second shape conflicts with SPEC §3.1.1's foundation framing: "`ArtifactRef = (artifact_id, branch)`" — TWO fields, not four. SPEC §3.1.1's `(artifact_id, branch, version_start, version_end)` is described as "the load-bearing index" — i.e. the composite key into the schema, NOT a four-field `ArtifactRef` Go type. If the rebuild adopts the bare-fields shape, the `ArtifactRef` Go type diverges from SPEC §3.1.1's `ArtifactRef = (artifact_id, branch)` definition.

So one of the two shapes is wrong against SPEC. The planner deferral creates a falsifiable mismatch the planner is asked to resolve from §5.1 alone, and §5.1 doesn't give them the SPEC §3.1.1 cue. They might pick the wrong one.

**Implication if accepted unchanged.** Plan-QA round 1 catches the mismatch (probably the falsification subagent that fires on the planner's output flags it against SPEC §3.1.1). The drop loops. The cascade-shakedown drop spends a planner-round on a sketch ambiguity the sketch could have resolved.

**Mitigation.** SKETCH §5.1 + §9.2 LOCK the shape against SPEC §3.1.1 directly: "`ArtifactRef = (ArtifactID, Branch)` is two fields per SPEC §3.1.1. The version-window axis is a separate value type (or, per C1 mitigation 2, deferred out of DROP_3 entirely). `ArtifactRef` never carries the window." The planner then has one shape.

Tie-in with C1: if dev adopts C1 mitigation 2 (defer the window type), C9 dissolves — there is no `Snapshot` shape ambiguity because there is no `Snapshot` type in DROP_3. Stacks with C3 + C7 cleanly.

---

## Counterexample C10 — Coverage carve-out for `cmd/hylla` is silent about how it scales

**SKETCH lines under attack:** §9.5 LOCKED (`SKETCH.md:213`):

> "**§9.5 Coverage check scope** — DECIDED: ≥70% on every package that has tests; testless packages (e.g. `cmd/hylla` in DROP_3) skipped. Later drops that add real CLI subcommands bring real tests."

**Concrete construction.** The locked rule has two parts: "testless packages skipped" + "later drops bring real tests." The second part is an obligation the SKETCH places on FUTURE drops without naming any mechanism that enforces it.

Consider Future Drop K (a CLI subcommand drop, e.g. DROP_14 per SPEC §10.10): it adds `hylla ingest <args>` to `cmd/hylla`. The droplet boundary is small (~80 LOC). The builder ships the new subcommand but skips writing the integration test "because the carve-out from DROP_3 §9.5 still applies — `cmd/hylla` is testless by precedent." The QA subagent reads SKETCH §9.5 ("testless packages … skipped"), sees the carve-out is package-scoped not droplet-scoped, finds no positive obligation to add tests, marks QA pass.

The trap: §9.5's "later drops bring real tests" is not in any SPEC invariant, not in any sentinel command, not in any QA gate. It's a verbal promise. Verbal promises don't enforce themselves.

**Implication if accepted unchanged.** The CLI surface accumulates untested subcommands. Coverage on `cmd/hylla` stays 0% indefinitely, justified by the original DROP_3 carve-out. Per SPEC §1.2.1 the 70% floor applies to packages with tests, so a 0%-on-package-with-no-tests-because-the-tests-were-never-written situation passes the floor trivially. This is the path of least resistance.

**Mitigation.** §9.5 LOCKED gets a second sentence converting the verbal obligation into a future-drop gate:

> "Future drops adding CLI subcommands (per SPEC §10.10's planned DROP_14) MUST add an integration test per added subcommand; the subcommand drop's sketch-QA fires a counterexample on any subcommand droplet that ships without a test."

This converts "later drops bring real tests" into a binding rule that every CLI-subcommand drop's sketch-QA agent can attack against. Without it, the obligation is decorative.

---

## Mitigations summary

Concrete SKETCH edits recommended (highest priority first):

- **M1 (from C1):** Rework §5.1 and §9.2 to honor SPEC §3.1.1 / §3.1.2 (`version_start / version_end` axis, NOT `snapshot_*`). Strike the false §2.4 citation. **Dev preference recommended: option 2 — defer the version-window type out of DROP_3 entirely.** Move it to the storage adapter drop (DROP_6 per SPEC §10.10).
- **M2 (from C2):** If a windowing type stays in DROP_3, strike the "the rebuild never reads pre-snapshot_* data" sentence in §5.1 godoc — forward-only per SPEC §3.7 is a *write* constraint; `as_of_version` reads remain supported.
- **M3 (from C3):** Drop §7.3 droplet 3.3 (`EnrichmentMode`) entirely. Defer to DROP_5 or DROP_7 per SPEC §10.10. Update §1 goal bullet + §2 scope text.
- **M4 (from C4):** Add §2.10 boundary invariant — "No release-tool migration in DROP_3" — explicit deferral of `.goreleaser.yml` / CI release wiring. Add §8.9 sentinel — `.goreleaser.yml main:` path stays `./cmd/hylla` after DROP_3.
- **M5 (from C5):** Sharpen §6 — `check` skips coverage on zero-test packages, enforces 70% on tests-having packages. Drop per-file 90% from §7.2 / §7.3 acceptance; replace with per-package 90% (Go's standard granularity).
- **M6 (from C6):** Re-LOCK §9.4 help stub to a deliberately-bland string. Recommended: `"hylla (rebuild scaffolding — no commands yet)"`. OR strike §10 "help stub is content-neutral" if §9.4 keeps the positioning line — the two cannot both stand.
- **M7 (from C7):** Reword §7 prelude + §7.3 `Blocked by` to acknowledge package-serialization is order-agnostic between 3.2 and 3.3, not directional. If M3 lands, this dissolves automatically.
- **M8 (from C8):** Rewrite §8.4 with an explicit third-party version-pin allow-list (`golangci-lint`, `gofumpt`, `gopls`, `mage`, `goreleaser`, `tree-sitter`, `Charm`). Sentinel becomes `grep ... | grep -v <allow-list>`.
- **M9 (from C9):** SKETCH §5.1 + §9.2 lock the shape per SPEC §3.1.1: `ArtifactRef = (ArtifactID, Branch)` — two fields only. Window axis is separate (or deferred per M1). Strike the "planner picks" deferral. If M1 option 2 lands, this dissolves automatically.
- **M10 (from C10):** Add a second sentence to §9.5: future-drop CLI subcommand sketches must require tests; sketch-QA fires a counterexample on any subcommand droplet shipping without one.

**Stacking summary.** If dev adopts M1 option 2 + M3, DROP_3 collapses to ONE droplet — module bootstrap with a stub `ArtifactRef = (ArtifactID, Branch)` foundation key. That is the most-irreducible-foundation reading and arguably the right shape for "first scaffolding drop on a new branch." C7 + C9 dissolve. C5 simplifies (only one package to reason about). C6 + C8 + C10 + C4 stand independently.

---

## Verdict

**`pass-with-mitigations`** — the SKETCH frames the goal correctly, names the right boundary invariants, and structures the droplet decomposition along defensible lines. But three load-bearing problems require sketch-level mitigation before the planner spawns:

- **C1 / C2 (SPEC contradiction on the snapshot vs version axis + forward-only misframing)** — load-bearing. If shipped as-is, the foundation type encodes a falsifiable contradiction with a closed DROP_2 SPEC's `version_start / version_end` schema invariant. **Must mitigate.**
- **C3 (`EnrichmentMode` YAGNI)** — load-bearing. Violates SPEC §1.1.10 "clean-slate from contracts" + project CLAUDE.md "smallest concrete design." The type is unreachable in DROP_3's declared scope; it lands cleanly in DROP_5 or DROP_7. **Should mitigate.**
- **C4 / C5 / C6 / C7 / C8 / C9 / C10** — narrower but each adds a concrete sketch edit that prevents downstream rework. **Mitigate before planner spawns.**

No `fail-redesign-required` finding. The SKETCH's high-level shape (separate `next/go.mod` per §3, three-target magefile per §6, droplet-decomposition pattern per §7) is sound. The required edits sharpen specific SPEC alignments and remove a future-drop YAGNI surface, not redesign the drop.

No `blocked` finding. All evidence cited above was read directly from worktree files (paths cited inline) and Hylla MCP queries against `github.com/evanmschultz/hylla@main` (verified outputs in this round).
