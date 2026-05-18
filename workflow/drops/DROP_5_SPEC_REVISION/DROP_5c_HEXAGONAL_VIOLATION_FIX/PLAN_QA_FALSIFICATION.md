# DROP_5c — Plan-QA Falsification (Round 1)

**Verdict:** pass
**Round:** 1
**Reviewer:** go-qa-falsification-agent
**Date:** 2026-05-18
**Plan under review:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5c_HEXAGONAL_VIOLATION_FIX/PLAN.md` (3-droplet decomposition: 5c.1 DTO types, 5c.2 port interfaces, 5c.3 fakes + tests).

---

## Round 1 (Falsification)

### Independent evidence baselines

Re-verified directly from disk (Hylla MCP unavailable per spawn prompt):

| Claim | Evidence | Verdict |
|---|---|---|
| `next/internal/ports/` does not exist | `ls next/internal/` → only `core/` present | confirmed |
| `next/internal/ingest/` does not exist | `ls next/internal/ingest/` → No such file or directory | confirmed |
| `next/internal/adapters/` does not exist | `ls next/internal/adapters/` → No such file or directory | confirmed |
| `next/` contains zero `internal/lang/go` or old-tree `golang.*` imports | `rg "internal/lang/go|/golang\""` against `next/` → 0 results | confirmed (clean tree) |
| `next/go.mod` module = `github.com/evanmschultz/hylla-next` | Read confirms `module github.com/evanmschultz/hylla-next` (Go 1.26.1) | confirmed |
| Old-tree `internal/ports/parser.go:7` imports `golang "github.com/evanmschultz/hylla/internal/lang/go"` and returns `[]golang.File` | direct Read confirms | confirmed |
| Old-tree `internal/ports/lsp.go:7-19` uses `golang.Position` / `golang.Definition` / `golang.PackageInfo` / `golang.Reference` | direct Read confirms | confirmed |
| SPEC §3.2.2 is a one-sentence reference: "Rebuild's ports return language-neutral DTOs per §6" | SPEC.md:382 | confirmed |
| SPEC §6.1 defines `StructuralMapper` / `RefResolver` / `DepManifestParser` / `StdlibDetector` / `IDBuilder` / `TailSymbolFor` as **per-language adapter components under `internal/lang/<grammar>`**, NOT free-standing ports | SPEC.md:977-990 | confirmed |
| SPEC §8.1: "Every port has a fake under `internal/ports/<port>/fake.go` (or equivalent)" | SPEC.md:1510 | confirmed |
| SPEC §11.10 DROP_4: "ports interfaces (carry-forward shape; language-neutral DTOs for `LSPPort` + `ParserPort` per §6)" | SPEC.md:1715 | confirmed |
| `next/magefile.go` coverage gate excludes testless packages (no `*_test.go` files) | magefile.go:174-178 + magefile.go:108-123 | confirmed (5c.1/5c.2 testless-bypass claim valid) |
| OWNERSHIP_CONTRACT row 70 routes hex-violation-fix to DROP_5c | DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md:70 | confirmed |

The planner's audit findings §1 (PLAN.md lines 27-41) are independently re-verified. `next/` is genuinely clean of old-tree port imports; the violations are entirely confined to the branch-root reference-only tree.

---

### Attack matrix (24 attacks attempted)

#### A1 — Scope re-interpretation (refactor vs clean-creation)

- **Hypothesis:** Planner re-interpreted OWNERSHIP_CONTRACT row 70's "fix violations" mandate as "clean creation." If row 70 truly meant "refactor existing `next/internal/ports/`," the planner has dropped scope.
- **Evidence:** `ls next/internal/` confirms only `core/` exists. `rg "internal/lang/go" next/` returns zero results. There is literally nothing in `next/` to refactor.
- **Verdict:** **MITIGATED.** Clean-creation is the correct interpretation. The planner explicitly documents this discovery at PLAN.md:41.
- **Side observation:** Row 70 text itself cites paths with `next/internal/ports/parser.go:5-13` etc. prefixes that don't exist. See A11.

#### A2 — Flat vs per-port subpackage structure

- **Hypothesis:** SPEC §8.1 says "internal/ports/<port>/fake.go (or equivalent)" — the planner picked flat (`ports/parser_fake.go`). Future port drops (DROP_6 Logger, DROP_7 Storage) may pick sub-packages, creating asymmetry per `[[always-lean-clean-consistent]]` Rule 6.
- **Evidence:** SPEC §8.1 explicit "(or equivalent)" carve-out permits flat. Only 2 ports (Parser, LSP) in this drop — sub-package split would be premature. Per-language adapter components (`DepManifestParser`, `StdlibDetector`, `IDBuilder`, `TailSymbolFor`, etc.) per SPEC §6.1 do NOT live in `internal/ports/` — they live under `internal/lang/<grammar>`. So the only future port-package inhabitants are: Logger (DROP_6), StoragePort (DROP_7), and any later service-layer ports.
- **Verdict:** **MITIGATED for this drop.** PLAN.md "Decision" note at line 119 explicitly addresses the structural decision.
- **Forward-looking advisory:** see CE-2 below — convention not pinned for future port drops.

#### A3 — Per-port subpackage required by Go test conventions

- **Hypothesis:** Flat may force test-package-name collisions; per-port sub-package could give isolated test scope.
- **Evidence:** `package ports_test` (blackbox) is idiomatic Go and works fine with flat structure. Single `ports_test.go` with TestX functions exercising both fakes is conventional.
- **Verdict:** **MITIGATED.** No test-convention pressure forces sub-packages.

#### A4 — DTO names vs SPEC §4.2.1 `code.*` namespace

- **Hypothesis:** §4.2.1 establishes `doc.*` / `concept.*` / `paper.*` / `code.*` type-family namespaces. The planner's proposed DTO names (`Position`, `Range`, `ParsedFile`, `Decl`, `Import`, `Definition`, `PackageInfo`, `Reference`) are unprefixed. Per Rule 6: is this asymmetric with §4.2.1?
- **Evidence:** §4.2.1's `code.*` namespace is for **DGraph node kinds** (graph schema types). Port DTOs are in-process Go struct types for adapter ↔ service plumbing — different abstraction layer. There is no DGraph node called `ports.ParsedFile`; there is a DGraph node called `code.Block`. The two namespaces don't intersect.
- **Verdict:** **MITIGATED.** Different conceptual layers; no asymmetry.

#### A5 — ParseFiles signature reasonableness

- **Hypothesis:** Old-tree `ParseFiles(ctx, paths) → []golang.File`. New `ParseFiles(ctx, paths) → []ParsedFile`. Is `ParsedFile` an adequate language-neutral replacement, or does the rebuild's structural pipeline need a different shape (e.g., streaming, per-file callbacks)?
- **Evidence:** SPEC §6.1 places `StructuralMapper` (tree-sitter → language-neutral structural node) at the adapter, not at the port. The port returns whatever the adapter produces; the structural-mapper component converts at the language-adapter layer. `[]ParsedFile` (file path + package + imports + decls) is the same shape category as `[]golang.File` — just typed neutral.
- **Verdict:** **MITIGATED.**

#### A6 — 5c.3 atomicity (could split into 5c.3 + 5c.4)

- **Hypothesis:** 5c.3 = 3 files (`parser_fake.go`, `lsp_fake.go`, `ports_test.go`). Could split into 5c.3 (parser fake + test) + 5c.4 (lsp fake + test) for tighter atomicity.
- **Evidence:** Cascade ceiling is ≤3 files / ≤200 LOC / ~80 LOC typical. 5c.3 estimated total: `parser_fake.go` ~15-20 LOC + `lsp_fake.go` ~30-40 LOC + `ports_test.go` ~30-50 LOC = ~75-110 LOC across 3 files. AT the file ceiling but well under LOC ceiling. Splitting would (a) force the coverage-gate-bearing test file to live in only one of the two droplets, leaving the other in testless-bypass — which would conflict with the AC requiring "fakes for both ports usable by service-package tests by drop close," (b) split a naturally-coupled chunk of work (the two fakes are siblings serving the same `ports` package).
- **Verdict:** **MITIGATED.** Splitting would be busywork without atomicity gain.

#### A7 — Coverage gate feasibility (≥70% on `ports` package after 5c.3)

- **Hypothesis:** PLAN.md AC 5c.3 A8 requires `mage checkPkg internal/ports` to pass with ≥70% coverage. Fake methods are minimal-statement (return configured fields). Can one `TestX` realistically hit 70%?
- **Evidence:** Non-test statements after 5c.3 close ≈ FakeParser.ParseFiles (1 return statement) + FakeLSP.{Definition,PackageInfo,References,Doc} (4 return statements) = ~5 statements total in coverable code. (Struct declarations, interface declarations, and `var _ Port = (*Fake)(nil)` package-level assertions don't count as statements.) A single `TestX` invoking all 5 methods reaches 100%. The 70% floor is comfortably attainable.
- **Verdict:** **MITIGATED.** Coverage budget is realistic.

#### A8 — DROP_16 deferral / interim usefulness

- **Hypothesis:** Per SPEC §11.10, DROP_16 is the Go language adapter (will implement ParserPort via tree-sitter). Without DROP_16, the port has zero real adapter implementations. Are the ports + fakes useful in the interim?
- **Evidence:** Per SPEC §8.1, fakes are the test-side wiring for service packages. DROP_6 (Logger) and DROP_7 (StoragePort) land before DROP_16; their service tests can use `FakeParser` / `FakeLSP` immediately as injection points for any code path that depends on parser/LSP availability. The interim utility is the test substrate, which is exactly the SPEC pattern.
- **Verdict:** **MITIGATED.**

#### A9 — Old-tree retention rule

- **Hypothesis:** CLAUDE.md says old-tree files are "reference-only — never imported by rebuild code." PLAN.md is silent on what happens to old-tree `internal/ports/parser.go` etc. Is silence on deletion an oversight, or implicit "leave in place"?
- **Evidence:** Branch context (CLAUDE.md § "Branch Context — polyglot-foundation"): "The old tree at branch root is **reference-only** — never imported by rebuild code. Rebuild work treats `next/` as the project root for path-relative reasoning". Implicit policy: old tree stays put as reference. No scope expansion needed.
- **Verdict:** **MITIGATED.** PLAN.md silence is correct; old-tree files stay (reference). No deletion-scope risk.

#### A10 — SPEC §3.2.2 DTO redesign cross-ref

- **Hypothesis:** SPEC §3.1.4 says "See §3.2.2 for the per-port DTO redesign." Does §3.2.2 commit specific DTO names that PLAN.md must honor?
- **Evidence:** §3.2.2 (SPEC.md:382) is a single sentence: "Go-DTO-coupled `LSPPort` and `ParserPort` ... Rebuild's ports return language-neutral DTOs per §6." No specific names, no field shapes. The DTO design is delegated to the planner (and within that, partly to the builder per PLAN.md line 50's "Builder names these types; ACs verify zero Go-specific type names appear at the port signature level").
- **Verdict:** **MITIGATED.** §3.2.2 imposes a mandate (lang-neutral) without specific names; PLAN.md aligns.

#### A11 — OWNERSHIP_CONTRACT row 70 framing contradiction — **CE-1 (MED)**

- **Hypothesis:** Row 70 reads: "Hexagonal violation fix (DROP_6+ precondition) — `next/internal/ports/parser.go:5-13` imports `golang.*`; `next/internal/ports/lsp.go:5-19` same; `next/internal/ingest/structural/service.go:7-9` imports `go/ast`/`go/token`/`go/types`; `next/internal/adapters/parser/treesitter/parser.go:33-38` hardcodes `tree_sitter_go.Language()`." The cited paths all use `next/` prefix — but `ls next/internal/` confirms NONE of these files exist in `next/`. The actual violations are at branch-root `internal/ports/...` (old tree).
- **Evidence:** All four cited `next/...` paths verified absent. The corresponding old-tree paths (`internal/ports/parser.go`, `internal/ports/lsp.go`, `internal/ingest/structural/service.go`, `internal/adapters/parser/treesitter/parser.go`) exist and DO contain the cited violations.
- **Contradiction:** After DROP_5c closes, OWNERSHIP_CONTRACT row 70 will need a "LANDED" marker, but its body text describes "fixing" files at paths that never existed at those paths. A future reader sees "DROP_5c LANDED — fixed violations in `next/internal/ports/parser.go`" but `next/internal/ports/parser.go` was never broken (it didn't exist); it was newly created. Per `[[always-lean-clean-consistent]]` (clean end state, no contradiction): row 70 must be updated at drop close to reflect "DROP_5c CREATED clean language-neutral ports in `next/internal/ports/` (paths were `next/`-absent prior; violations remained only in old-tree reference paths)."
- **Severity:** **MED.** Not a planner-decomposition CE (PLAN.md correctly handles execution). The CE is against the contract framing inherited from row 70's mis-pathing; PLAN.md does not commit to updating row 70 at drop close.
- **Mitigation path:** Add a Notes paragraph in PLAN.md committing that drop-close CLOSEOUT.md (or sub-drop closeout flow) updates OWNERSHIP_CONTRACT row 70's framing to "CREATED clean (paths were absent in `next/` pre-drop)" rather than "FIXED VIOLATIONS." Alternative: the orchestrator handles this in the L1 closeout sweep — but explicit PLAN.md commitment closes the loop more reliably.

#### A12 — Trace coherence (scope ↔ ACs ↔ blocked_by)

- 5c.1 scope "Define language-neutral value types" → A1-A5 verify file exists / no Go-specific imports / Godoc / mage gate. **Coherent.**
- 5c.2 scope "Create parser.go + lsp.go interfaces" → A1-A7 verify file exists / methods / no Go-specific types / Godoc / mage gate. **Coherent.**
- 5c.3 scope "Create fakes + tests" → A1-A9 verify files exist / TestX present / compile-time assertions / no Go-AST imports / coverage 70% / mage check no-regression. **Coherent.**
- Blocked_by chain: 5c.2 ← 5c.1; 5c.3 ← 5c.2. Linear sequential. Each builds on previous.
- Atomic granularity: each droplet ≤3 files, ≤~110 LOC. **In envelope.**
- **Verdict:** **MITIGATED.**

#### A13 — 5c.3 A9 `mage check` redundancy

- **Hypothesis:** AC 5c.3 A9 requires `mage check` to pass with no regressions on `next/internal/core/`. But WORKFLOW.md Phase 5 is per-droplet `mage checkPkg <pkg>`; `mage check` is Phase 6 (drop-close). Putting `mage check` at the droplet AC duplicates Phase 6 work. Per `[[no_mage_gate_for_markdown_droplets]]` precedent (gating-discipline-as-lean-as-needed): droplet ACs gate on touched package only.
- **Evidence:** PLAN.md AC 5c.3 A8 already exercises `mage checkPkg internal/ports` (touched-package gate). A9's `mage check` adds a repo-wide pass at the droplet level. Not harmful (drop-close will exercise it anyway), but redundant. The "no regressions on `next/internal/core/`" framing is overly narrow — `mage check` exercises the whole repo, not just core.
- **Verdict:** **MITIGATED — LOW advisory.** Either drop A9 (rely on Phase 6 drop-close `mage check`) or keep it as defensive belt-and-suspenders. Not blocking.

#### A14 — `cmd/hylla` testless carve-out

- **Hypothesis:** PLAN.md AC 5c.1 A5 cites "DROP_3 precedent for testless packages." CLAUDE.md scopes the testless-carve-out to `next/cmd/hylla/` help stub only (later CLI drops do not inherit). Is the planner conflating the CLI-subcommand carve-out with the general testless-package coverage-gate-bypass?
- **Evidence:** The general testless coverage-gate-bypass is encoded in `next/magefile.go:174-178` (coverageGate excludes packages with zero `*_test.go` files). This is a STRUCTURAL property of the gate, not a special carve-out — it applies to any package that hasn't yet acquired tests. The CLI-subcommand carve-out is a SEPARATE rule about test-presence policy for `cmd/hylla` specifically. PLAN.md's invocation of "DROP_3 precedent" references the general bypass, which is correct.
- **Verdict:** **MITIGATED.**

#### A15 — Module path vs package path wording — **NIT (LOW)**

- **Hypothesis:** AC 5c.1 A1 reads "declares package `ports` (module `github.com/evanmschultz/hylla-next/internal/ports`)". Strictly: the module is `github.com/evanmschultz/hylla-next` (per `next/go.mod`); `internal/ports` is a package path within that module, not a module.
- **Evidence:** `next/go.mod` shows `module github.com/evanmschultz/hylla-next` exactly.
- **Verdict:** **MITIGATED — LOW NIT.** Wording could read "(import path `github.com/evanmschultz/hylla-next/internal/ports`)" for precision. Not blocking; builder will understand intent.

#### A16 — Fail-loud sentinel coverage

- **Hypothesis:** Per `[[fail_loud_always]]`: do ACs sentinel against forbidden imports / Go-specific type names so the gate fails loudly if violations sneak in?
- **Evidence:**
  - 5c.1 A2-A3: `rg`-verifiable forbidden-import + forbidden-field-name sentinels.
  - 5c.2 A3-A5: explicit `rg "golang\." next/internal/ports/...` + `rg "lang/go" next/internal/ports/` + Go-stdlib AST import absence.
  - 5c.3 A6-A7: same sentinels plus `var _ Port = (*Fake)(nil)` compile-time assertions.
- **Verdict:** **MITIGATED.** Strong fail-loud sentinel coverage at every droplet boundary.

#### A17 — `FakeLSP.References` shape preservation

- **Hypothesis:** Old-tree `References(ctx, fileURI string, pos golang.Position) ([]golang.Reference, error)`. Could the new LSPPort omit `fileURI` or restructure the params, drifting from old-tree semantic?
- **Evidence:** PLAN.md AC 5c.2 A2: "LSPPort declares the 4 methods from the old-tree shape (Definition, PackageInfo, References, Doc) using language-neutral DTO parameter and return types." Old-tree `fileURI string` is already lang-neutral. Only `golang.Position` / `golang.Definition` / `golang.PackageInfo` / `golang.Reference` need replacement.
- **Verdict:** **MITIGATED.** AC explicitly preserves the 4-method shape.

#### A18 — Compile-time interface assertion package placement

- **Hypothesis:** PLAN.md scope (line 100) says `ports_test.go` is `package ports_test`. Compile-time assertions `var _ ParserPort = (*FakeParser)(nil)` in `package ports_test` need import-prefixed names: `var _ ports.ParserPort = (*ports.FakeParser)(nil)`. Builder must handle correctly.
- **Evidence:** Standard Go pattern. AC 5c.3 A4-A5 say "or equivalent form," giving builder discretion to place assertions in either `ports_test.go` (`package ports_test`) or alongside fakes in `parser_fake.go`/`lsp_fake.go` (`package ports`).
- **Verdict:** **MITIGATED.** AC permissiveness covers both forms.

#### A19 — 5c.3 A9 repo-wide vs core-only scoping

- **Hypothesis:** A9 says `mage check` "with no regressions on `next/internal/core/`." But `mage check` is repo-wide — it runs the whole suite, not just core. The wording narrowly scopes regression-check but the gate is broad.
- **Evidence:** `next/magefile.go` `Check` target runs `go test -race -coverprofile=cover.out -covermode=atomic ./...` plus `go vet ./...` plus full coverage gate.
- **Verdict:** **MITIGATED.** Wording is conservatively narrow but the actual gate is stricter — harmless asymmetry.

#### A20 — `fileURI` URI vs path semantics

- **Hypothesis:** Old-tree `fileURI string` carries LSP URI semantics (scheme://) or local-path semantics? If port keeps string, builder discretion may drift either way.
- **Evidence:** Old-tree string is opaque — no AC pins URI form. PLAN.md leaves to builder.
- **Verdict:** **MITIGATED — LOW NIT.** Builder may add a Godoc clarifying expected form; AC envelope already covers Godoc requirement.

#### A21 — DROP_16 / DROP_22-28 adapter callability

- **Hypothesis:** After DROP_5c closes, the ports + fakes exist with no real adapter. Per SPEC §11.10, real adapters land DROP_16 (Go), DROP_22-28 (second-wave languages). Is the integration chain coherent — does DROP_16's tree-sitter Go adapter wire into THIS ports package?
- **Evidence:** SPEC §6.1 places adapters under `internal/lang/<grammar>`; adapters register at init via `lang.Register(grammar, adapter)`. The adapters consume the port interfaces FROM `internal/ports/` — that's the hex direction (adapters depend on ports, not vice versa). DROP_16's Go adapter will satisfy `ParserPort` / `LSPPort` from this package.
- **Verdict:** **MITIGATED.**

#### A22 — Tree-sitter adapter hardcoding (DROP_16 scope)

- **Hypothesis:** OWNERSHIP_CONTRACT row 70 lists `internal/adapters/parser/treesitter/parser.go:33-38` (hardcodes `tree_sitter_go.Language()`) as a hex violation. PLAN.md (line 38-39) defers to DROP_16+. Is this deferral valid?
- **Evidence:** The tree-sitter grammar hardcoding is an ADAPTER-side issue (it's in `internal/adapters/parser/treesitter/`), not a port-boundary issue. Ports + fakes (this drop's scope) don't depend on the tree-sitter adapter — the adapter depends on the ports. DROP_16 (Go adapter, per SPEC §11.10) is the correct home for the grammar-dispatch refactor.
- **Verdict:** **MITIGATED.** Correct deferral.

#### A23 — Port-structure convention not pinned for future ports — **CE-2 (LOW advisory)**

- **Hypothesis:** PLAN.md's "Decision: DTO types in `next/internal/ports/types.go`, not a sub-package" (line 117-119) commits flat structure for THIS drop only. Future port drops (DROP_6 Logger, DROP_7 StoragePort) could individually pick sub-packages, splitting `next/internal/ports/` into mixed-structure (some flat, some sub-package). Per `[[always-lean-clean-consistent]]` Rule 6: any future asymmetry is a contradiction.
- **Evidence:** PLAN.md Notes section addresses only DROP_5c structure. No forward commitment.
- **Severity:** **LOW advisory.** Doesn't block this drop's planner verdict. Future port-drop planners should re-read PLAN.md's structural decision and either match flat or explicitly justify a sub-package split via a port-package-wide refactor.
- **Mitigation path:** Optionally add to PLAN.md Notes: "Future port drops (DROP_6+) inherit flat `internal/ports/<port>.go` structure for consistency unless port-specific complexity (e.g., multiple variant adapters per port) justifies a sub-package split, in which case the splitting drop refactors `next/internal/ports/` whole-tree." Not blocking; advisory rolls to orchestrator.

#### A24 — `mage check` cwd assumption

- **Hypothesis:** AC 5c.3 A9 says `mage check` runs from `next/`. CLAUDE.md says "primary worktree" for `mage check`. Is "primary worktree" `next/` or the polyglot-foundation root?
- **Evidence:** Project CLAUDE.md § "Branch Context — polyglot-foundation": "Rebuild work treats `next/` as the project root for path-relative reasoning." `next/magefile.go` exists with the rebuild's own targets. `mage check` invoked from `next/` exercises `next/magefile.go`.
- **Verdict:** **MITIGATED.** `mage check` from `next/` is the correct invocation per branch context.

---

### Counterexample summary

| ID | Severity | Subject | Status |
|---|---|---|---|
| **CE-1** | **MED** | OWNERSHIP_CONTRACT row 70 framing contradiction — cited `next/internal/ports/...` paths never existed; row needs framing update at drop close ("CREATED clean," not "FIXED VIOLATIONS") | open — PLAN.md should commit to row 70 framing update at closeout |
| CE-2 | LOW | Port-structure convention not pinned for future port drops (DROP_6 Logger, DROP_7 Storage) | open — advisory; rolls to orchestrator for future-drop briefs |
| A13 | LOW | 5c.3 A9 `mage check` redundancy with Phase 6 drop-close gate | open — advisory; harmless belt-and-suspenders |
| A15 | LOW | 5c.1 A1 module-vs-package-path wording NIT | open — NIT; could be precision-edited |
| A20 | LOW | `fileURI string` URI-vs-path semantics underspecified | open — NIT; builder Godoc absorbs |

No HIGH counterexamples. One MED CE (CE-1) is framing-level, not decomposition-level — PLAN.md's atomic decomposition into 5c.1/5c.2/5c.3 stands.

---

### Asymmetries scanned per `[[always-lean-clean-consistent]]` Rule 6

- **Flat vs per-port subpackage (this drop):** consistent — 2 ports both flat. (CE-2 covers forward-looking consistency only.)
- **DTO naming vs §4.2.1 namespace:** different abstraction layers — no asymmetry.
- **Module path wording:** trivial wording NIT (A15) — not asymmetric.
- **`mage checkPkg` vs `mage check` gate scope:** A13 advisory — droplet ACs could be more uniform (touched-package only) but not breaking consistency materially.
- **Compile-time-assertion package placement:** AC permits either form; not asymmetric within a single drop.

---

### Hylla Feedback

N/A — Hylla MCP was unavailable this session per spawn prompt overrides. Falsification grounded in direct `Read` / `rg` / `Bash ls` against PLAN.md, SPEC.md, OWNERSHIP_CONTRACT.md, REFINEMENTS.md, CLAUDE.md, `next/` tree, and old-tree port files.

---

### Verdict

**PASS** with 1 MED CE + 4 LOW advisories.

- **PLAN.md decomposition stands.** 3-droplet atomic split (5c.1 DTO types → 5c.2 interfaces → 5c.3 fakes + tests) is correctly sized, sequentially blocked, and SPEC-aligned.
- **CE-1 (MED)** is framing-level: PLAN.md should add a commitment that drop-close updates OWNERSHIP_CONTRACT row 70 framing from "FIX VIOLATIONS" to "CREATED clean (paths were absent in `next/` pre-drop)" to avoid stale contradiction in the contract doc.
- **LOW advisories** roll to the orchestrator: CE-2 (forward port-structure convention), A13 (`mage check` redundancy in A9), A15 (module-vs-package wording), A20 (`fileURI` semantics).
- All attacks attempted; none escalate to HIGH. Plan-QA falsification gate clears.
