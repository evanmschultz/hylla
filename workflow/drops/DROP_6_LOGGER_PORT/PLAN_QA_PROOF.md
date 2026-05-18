---
drop: DROP_6_LOGGER_PORT
pass: plan-qa-proof
round: 1
date: 2026-05-18
agent: go-qa-proof-agent
verdict: PASS_WITH_NITS
---

# DROP_6 — Plan-QA Proof (Round 1)

Proof pass verifies evidence completeness for the DROP_6 PLAN.md plan against current repo state, SPEC text, and DROP_5c convention. Verdict at end.

## Round 1 (Proof)

### Scope of this pass

PLAN.md decomposes Logger-port work into 4 droplets (6.1–6.4) targeting 7 files across 3 packages: `next/internal/ports` (6.1 + 6.2), `next/internal/adapters/log/slog` (6.3), `next/internal/adapters/log/noop` (6.4). Parent SPEC anchors: §1.1.19 (slog hard invariant), §2.4 (10-method old-tree port → 5-method rebuild port), §2.9 (rebuild Logger port spec), §8.1 (fakes + 70% coverage floor), §11.10 row 4 (drop ordering). DROP_5c CE-2 (flat-structure convention) is the structural inheritance.

### Checklist verification

#### 1. SPEC §1.1.19 verbatim citation

**Premise:** PLAN.md cites §1.1.19's slog-only hard invariant with its falsifiable clause.
**Evidence:** `SPEC.md:44` — "§1.1.19 — Logger backed by stdlib `log/slog`; no Charm-log or other third-party logger dependency in Hylla source. ... *Falsifiable: any `github.com/charmbracelet/log` import OR any non-stdlib logger import in Hylla source.*" PLAN.md §1 Evidence summary (line 50) cites it verbatim including the falsifiable clause.
**Trace:** PLAN.md line 50 substring match against SPEC.md line 44 — verbatim.
**Conclusion:** PASS.

#### 2. SPEC §2.9 verbatim citation (5-method interface + LoggerConfig + adapter paths + deferred handlers)

**Premise:** PLAN.md cites the 5-method interface, the LoggerConfig role, the slog adapter at `next/internal/adapters/log/slog/`, the NoOp adapter at `next/internal/adapters/log/noop/`, and names TUIHandler / file-rotating / MCP-capture as deferred.
**Evidence:** `SPEC.md:212-232` — §2.9 declares all five items above with exact paths. PLAN.md lines 36-48 cite all five items with matching paths and method signatures.
**Trace:** Method-by-method comparison —
- `Debug(msg string, keyvals ...any)`: SPEC:218 ↔ PLAN:36. Match.
- `Info(msg string, keyvals ...any)`: SPEC:219 ↔ PLAN:37. Match.
- `Warn(msg string, keyvals ...any)`: SPEC:220 ↔ PLAN:38. Match.
- `Error(msg string, keyvals ...any)`: SPEC:221 ↔ PLAN:39. Match.
- `With(keyvals ...any) Logger`: SPEC:222 ↔ PLAN:40. Match.
- LoggerConfig role: SPEC:224 ↔ PLAN:42. Match.
- slog adapter path `next/internal/adapters/log/slog/`: SPEC:226 ↔ PLAN:44. Match.
- NoOp adapter path `next/internal/adapters/log/noop/`: SPEC:228 ↔ PLAN:46. Match.
- Deferred handlers (TUIHandler / file-rotating / MCP-capture): SPEC:230 ↔ PLAN:48. Match.

**Conclusion:** PASS.

#### 3. SPEC §8.1 fakes mandate alignment

**Premise:** PLAN.md commits to a FakeLogger satisfying §8.1's per-port fake mandate.
**Evidence:** `SPEC.md:1510` — "Every port has a fake under `internal/ports/<port>/fake.go` (or equivalent). Service-package tests use the fake; integration tests wire concrete adapters." PLAN.md Droplet 6.2 (lines 127-161) creates `next/internal/ports/logger_fake.go` with `FakeLogger` satisfying the `Logger` interface, package `ports` (not `ports_test`) so service-package tests can import it.
**Trace:** §8.1's "(or equivalent)" clause is satisfied by the flat-structure DROP_5c CE-2 layout — flat `<port>_fake.go` instead of sub-package `<port>/fake.go`.
**Conclusion:** PASS.

#### 4. DROP_5c flat-structure convention (CE-2) applied to 6.1/6.2

**Premise:** 6.1/6.2 use the flat `internal/ports/<port>.go` + `internal/ports/<port>_fake.go` layout established by DROP_5c CE-2.
**Evidence:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5c_HEXAGONAL_VIOLATION_FIX/PLAN.md:142-144` — "DROP_5c picks flat structure for fakes: `ports/parser_fake.go` and `ports/lsp_fake.go` (one file per port, all in package `ports`). This is the convention for `next/internal/ports/`. Future port drops (DROP_6 Logger ...) inherit flat structure (`internal/ports/<port>.go` for interface, `internal/ports/<port>_fake.go` for fake) unless port-specific complexity ... explicitly justifies a sub-package split."

DROP_6 PLAN.md path declarations (lines 6-8) match this convention exactly: `next/internal/ports/logger.go`, `next/internal/ports/logger_fake.go`, `next/internal/ports/logger_test.go`.

**Trace:** Three-path comparison literal match.
**Conclusion:** PASS.

#### 5. Parallelization graph correctness (6.2/6.3/6.4 disjoint packages → parallel after 6.1)

**Premise:** 6.3 and 6.4 target disjoint Go packages (`adapters/log/slog` vs `adapters/log/noop`); 6.2 targets `ports` (same package as 6.1) so it serializes after 6.1.
**Evidence:** PLAN.md packages declarations —
- 6.1: `next/internal/ports` (line 105)
- 6.2: `next/internal/ports` (line 133) → `Blocked by: 6.1` (line 134) → correct serialization
- 6.3: `next/internal/adapters/log/slog` (line 170) → `Blocked by: 6.1` (line 171) → no blocker on 6.2/6.4 → parallel-eligible
- 6.4: `next/internal/adapters/log/noop` (line 211) → `Blocked by: 6.1` (line 212) + explicit "No blocked_by on 6.2 or 6.3 — disjoint packages; can run in parallel with 6.2/6.3 after 6.1 completes" (line 213) → parallel-eligible.

Parallelization graph diagram in PLAN.md §Notes (lines 267-273) correctly shows 6.2/6.3/6.4 fanning out from 6.1.

**Trace:** Three pairwise checks — (6.2, 6.3), (6.2, 6.4), (6.3, 6.4) — all have disjoint packages, no shared file paths. No cycle.

**Conclusion:** PASS.

#### 6. All droplets have yes/no-verifiable ACs

**Premise:** Each droplet's AC bullets are verifiable via `rg` / `Read` / `mage checkPkg` / compile-time-assertion patterns.

**Evidence:** Per-droplet AC review —
- 6.1 A1-A7 (lines 117-123): all `rg` / `Read` / `mage checkPkg`-verifiable.
- 6.2 A1-A7 (lines 154-160): all verifiable, including `var _ Logger = (*FakeLogger)(nil)` compile-time assertion.
- 6.3 A1-A10 (lines 192-201): all verifiable; A4-A6 use `bytes.Buffer` capture; A7-A8 use `rg` for charmbracelet absence; A9 uses directory listing; A10 uses `mage checkPkg`.
- 6.4 A1-A7 (lines 233-239): all verifiable.

**Trace:** All 31 ACs map to a concrete observation method.

**Conclusion:** PASS.

#### 7. Coverage gate per droplet (70% floor per §1.2.1 / §8.1)

**Premise:** Each droplet that produces test-file-bearing code declares the 70% coverage floor.

**Evidence:** Coverage gate mentions —
- 6.1 A7 (line 123): "`mage checkPkg internal/ports` passes from `next/` (package compiles cleanly; no test file added by this droplet)". 6.1 adds the interface only — coverage gate is a no-op for a testless addition.
- 6.2 A7 (line 160): "`mage checkPkg internal/ports` passes from `next/` with coverage ≥ 70% on the `ports` package." Explicit floor.
- 6.3 A10 (line 201): "`mage checkPkg internal/adapters/log/slog` passes from `next/` with coverage ≥ 70%." Explicit floor.
- 6.4 A7 (line 239): "`mage checkPkg internal/adapters/log/noop` passes from `next/` with coverage ≥ 70%." Explicit floor.

**Trace:** All three test-bearing droplets (6.2, 6.3, 6.4) explicitly state the 70% floor.

**Conclusion:** PASS.

#### 8. §1.1.19 falsifiability AC present in adapter droplets

**Premise:** At least one droplet has an AC enforcing `rg "github.com/charmbracelet/log" next/` returns 0 matches.

**Evidence:** 6.3 A8 (line 199): "`rg \"github.com/charmbracelet/log\" next/` returns 0 matches (repo-wide SPEC §1.1.19 check)." PLAN.md §Notes "SPEC §1.1.19 falsifiability gate" (lines 287-289) makes this the canonical sentinel. 6.3 A7 also adds a package-local check: `rg "charmbracelet/log" next/internal/adapters/log/slog/` returns 0 matches.

**Trace:** A8's scope is `next/` (rebuild source root), which is the correct scope — the old tree at branch root is reference-only per CLAUDE.md and is excluded from "Hylla source" per the rebuild's separation invariant.

**Conclusion:** PASS.

#### 9. LoggerConfig location at port level (not in adapter packages)

**Premise:** LoggerConfig lives in `next/internal/ports/logger.go` per SPEC §2.4 "setter methods moved to `LoggerConfig` struct consumed at adapter construction" and §2.9 "LoggerConfig struct — carries construction-time settings ... Consumed by adapter constructors; not exposed via the port interface."

**Evidence:** PLAN.md Decision 1 (lines 70-72) places LoggerConfig in `next/internal/ports/logger.go`. 6.1 paths declaration (line 104) — "`next/internal/ports/logger.go` (new — Logger interface + LoggerConfig struct)". Adapter constructors (6.3 line 177, 6.4 line 217) consume `ports.LoggerConfig`.

**Trace:** Port-level placement matches both §2.4's wording (setters moved to LoggerConfig) and §2.9's wording (consumed by adapter constructors).

**Conclusion:** PASS.

#### 10. Deferred handlers correctly out-of-scope

**Premise:** TUIHandler / file-rotating handler / MCP-capture handler do not appear in any 6.X droplet scope.

**Evidence:** PLAN.md Decision 6 (lines 90-92): "Deferred handlers are explicitly excluded — no stub files. TUIHandler, file-rotating handler, MCP-capture handler are NOT created even as stubs. Their surface drops handle them. ACs include a negative check: no handler files appear in `next/internal/adapters/log/` beyond the two adapter packages." 6.3 A9 (line 200) enforces this with a directory-shape check.

**Trace:** Decision 6 + 6.3 A9 = the deferred-handlers exclusion is both stated as design intent and enforced as an AC.

**Conclusion:** PASS.

#### 11. Old-tree Charm-log adapter NOT imported

**Premise:** DROP_6 builds NEW adapter code in `next/internal/adapters/log/`, not a copy or import of old-tree `internal/adapters/observability/logger/`.

**Evidence:** PLAN.md §1 Evidence summary line 56 — "old-tree reference (directly read): `internal/adapters/observability/logger/log.go` imports `github.com/charmbracelet/log` + `lipgloss` + `termenv`. This is what the rebuild REPLACES. The rebuild never imports from the old tree." 6.3 import declaration (line 183) — "Import: `\"log/slog\"`, `\"os\"`, `\"io\"` (for Output), `ports` package (`github.com/evanmschultz/hylla-next/internal/ports`). No Charm-log or other third-party logger import." Verified that old-tree `internal/adapters/observability/logger/log.go` indeed imports `github.com/charmbracelet/log` (line 9) and `github.com/charmbracelet/lipgloss` (line 8) — confirming the "what the rebuild replaces" framing is accurate.

**Trace:** Decision 1 + 6.3 imports + 6.4 imports (line 224) all forbid Charm-log. AC A7/A8 on 6.3 enforce.

**Conclusion:** PASS.

#### 12. slog API alignment — `With(keyvals ...any) Logger` maps to `(*slog.Logger).With(args ...any) *slog.Logger`

**Premise:** Our port's `With(keyvals ...any) Logger` cleanly wraps stdlib slog's `With`.

**Evidence:** PLAN.md §1 Evidence summary line 60 — "slog API (Context7-confirmed): `(*slog.Logger).With(args ...any) *slog.Logger`. Our port's `With(keyvals ...any) Logger` wraps this cleanly — the slog adapter's `With` method wraps `a.inner.With(keyvals...)` in a `Logger` interface value." Directly verified via `go doc log/slog.Logger.With`:
```
func (l *Logger) With(args ...any) *Logger
    With returns a Logger that includes the given attributes in each output
    operation.
```
6.3 With method body (line 180): "`With(keyvals ...any) Logger`: returns `&Adapter{inner: a.inner.With(keyvals...)}`." Direct variadic forward; signature alignment is exact (Go aliases `any = interface{}`).

**Trace:** Variadic-arg forwarding pattern: `keyvals ...any` from caller → `keyvals...` spread into `inner.With(args ...any)` → `*slog.Logger` return wrapped in `*Adapter` which implements the `Logger` interface.

**Conclusion:** PASS.

### Cross-cutting findings

#### F1 (advisory, no severity gate)

PLAN.md Droplet 6.1 `Blocked by:` line (line 106) reads "DROP_5c (complete — 5c creates `next/internal/ports/` package; 6.1 adds to it after 5c.3 closes)". The parenthetical is internally contradictory — "(complete" suggests DROP_5c has already closed, but "after 5c.3 closes" implies 5c.3 has NOT closed yet. Current repo state: DROP_5c is in `state: planning`, only droplet 5c.1 (types.go) is `state: done`; 5c.2 and 5c.3 are still `state: todo`. The drop-level `Blocked by:` (line 4) is correctly worded — "DROP_5 (specifically DROP_5c — must be fully complete before any DROP_6 builder run)". Recommend the planner align droplet-6.1's parenthetical wording with the drop-level statement to remove the apparent claim that DROP_5c is currently complete.

This is a wording NIT and does not invalidate the plan structurally — the actual blocker gate is correctly declared at drop level and at every 6.X droplet's `Blocked by: 6.1` / `Blocked by: DROP_5c` chain.

**Axis:** specify-block-well-formedness. **Severity:** low. **Fix hint:** rewrite droplet 6.1 line 106 as "**Blocked by:** DROP_5c (must be fully complete — DROP_5c creates `next/internal/ports/` package; 6.1 adds to it after 5c.3 closes)".

#### F2 (advisory, no severity gate)

PLAN.md 6.1 A7 (line 123) justifies the testless gate-pass with "existing test files from DROP_5c satisfy the 'has tests' check". At authoring time, this is forward-looking — by the time 6.1 runs, DROP_5c will have closed and `ports_test.go` will exist (per 5c.3 plan). The statement is correct under the gate's blocker semantics but currently relies on a not-yet-complete prerequisite. No fix needed if DROP_5c indeed lands before DROP_6 build, which the `Blocked by: DROP_5c` gate enforces. Surfaced for visibility only.

**Axis:** specify-block-well-formedness. **Severity:** low. **Fix hint:** none required if blocker gate is honored at build dispatch.

### Verdict

**PASS** — all 12 checklist items verified against evidence. PLAN.md is structurally sound, cites SPEC verbatim, applies the DROP_5c CE-2 convention correctly, has a clean parallelization graph, declares yes/no-verifiable ACs, enforces the §1.1.19 falsifiability gate, places LoggerConfig at port level per SPEC, scopes deferred handlers out, and uses Hylla-correct old-tree-vs-rebuild separation. Two advisory NITs (F1 wording inconsistency in 6.1 blocked_by; F2 forward-looking justification) are low severity and do not block builder dispatch. The falsification sibling should review for hidden-shared-state attacks the proof pass may have missed.

## Hylla Feedback

N/A — Hylla MCP was unavailable per spawn prompt overrides. All evidence gathered via `Read`, `Bash` (`rg`, `ls`), Context7 (Go stdlib `log/slog`), and `go doc`.
