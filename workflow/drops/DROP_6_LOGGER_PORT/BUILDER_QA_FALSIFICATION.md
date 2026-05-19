# DROP_6 — Build-QA Falsification

Append a `## Droplet N.M — Round K` section per QA falsification attempt. See `workflow/drops/WORKFLOW.md` § "Phase 5 — Build-QA (per droplet)" for what each section should contain.

## Droplet 6.1 — Round 1

- **QA Agent:** `go-qa-falsification-agent`
- **Reviewed commit:** `e87ebe9 feat(ports): drop 6.1 add logger port interface + loggerconfig`
- **Files in scope:**
  - `next/internal/ports/logger.go` (created)
- **Verdict:** **PASS**
- **Counterexamples found:** 0 (zero CONFIRMED)
- **Mage targets re-run:** `mage checkPkg internal/ports` from `next/` — cached `ok` at 100.0% coverage of statements.

### 1. Findings

- 1.1 **Attack family 1 — `slog.Level` port-level type leak (REFUTED).**
  - **Premises:** SPEC §1.1.5 mandates hexagonal interface-first ports; SPEC §1.1.19 mandates stdlib `log/slog` as the backing implementation with no third-party logger anywhere in Hylla source.
  - **Evidence:** SPEC §2.9 (lines 212–232) explicitly names `LoggerConfig` carrying "level, prefix/component label, caller reporting on/off, output writer" and §2.9 line 226 mandates `log/slog` as the backing adapter. SPEC §1.1.19 specifically calls out `slog` as the chosen stdlib package. PLAN.md §2 Decision 1 + §Notes "Decision: LoggerConfig uses `slog.Level` directly, not a custom LogLevel type" pin this — SPEC + plan converge on slog.Level over a custom abstraction.
  - **Trace:** `logger.go:8` imports `log/slog`; `logger.go:63` field `Level slog.Level`. The hexagonal invariant in §1.1.5 forbids services importing **adapter** packages; `log/slog` is stdlib, not an adapter package, and the port itself is permitted to surface stdlib types. The §1.1.19 hard rule explicitly designates slog as the canonical type source — abstracting it behind a Hylla-internal Level alias would BREAK §1.1.19's "no third-party logger" intent by encouraging type-conversion churn at the boundary.
  - **Conclusion:** REFUTED. `slog.Level` at the port layer is SPEC-mandated, not a leak.
  - **Unknowns:** none.

- 1.2 **Attack family 2 — `With` signature compatibility with concrete `*slog.Logger.With` (REFUTED).**
  - **Premises:** Port `With(keyvals ...any) Logger` must be cleanly implementable by 6.3's slog adapter, which wraps `(*slog.Logger).With(args ...any) *slog.Logger`.
  - **Evidence:** Context7 (`/golang/go` `log/slog`) confirms `(*slog.Logger).With(args ...any) *slog.Logger`. Port signature `With(keyvals ...any) Logger` differs by: (a) parameter name (cosmetic, irrelevant to compatibility), (b) return type (port returns interface `Logger`, stdlib returns concrete `*slog.Logger`).
  - **Trace:** A 6.3 adapter `func (a *Adapter) With(keyvals ...any) Logger { return &Adapter{inner: a.inner.With(keyvals...)} }` wraps cleanly — the returned `*Adapter` satisfies `Logger` because the interface declares only the 5 methods `*Adapter` implements. Variadic `...any` matches. The port's interface-return is broader than the concrete-return (covariance via interface satisfaction at construction). No reverse-compatibility hazard.
  - **Conclusion:** REFUTED. Port signature wraps slog cleanly.
  - **Unknowns:** none.

- 1.3 **Attack family 3 — Naming collision with stdlib `Logger` (REFUTED).**
  - **Premises:** `Logger` is a common name; collisions could appear in consuming code that imports both `ports` and `log/slog` (or `log`).
  - **Evidence:** Inside `package ports`, `Logger` refers unambiguously to the port interface (`logger.go:25`). Consuming-code references the port as `ports.Logger` per Go's package-qualification rules. `slog.Logger` and `log.Logger` are accessed via their respective package prefixes; no Go-level conflict.
  - **Trace:** Consumer-side, `import "log/slog"` + `import ".../ports"` gives `slog.Logger` (struct) and `ports.Logger` (interface) as distinct identifiers. The only friction would be a consumer that dot-imports both, which is a non-idiomatic anti-pattern, not a port-level defect. The Godoc on the interface (line 11–22) explicitly cross-refs `log/slog` to set reader expectations.
  - **Conclusion:** REFUTED. No Go-level collision; consumer-side ergonomics are idiomatic.
  - **Unknowns:** none.

- 1.4 **Attack family 4 — `LoggerConfig` field completeness vs SPEC §2.9 (REFUTED).**
  - **Premises:** SPEC §2.9 (line 224) prescribes "level, prefix/component label, caller reporting on/off, output writer" — four logical settings.
  - **Evidence:** `logger.go:58–83` declares `LoggerConfig` with exactly four exported fields:
    - `Level slog.Level` (line 63) — maps to SPEC §2.9 "level".
    - `Output io.Writer` (line 69) — maps to SPEC §2.9 "output writer".
    - `AddSource bool` (line 75) — maps to SPEC §2.9 "caller reporting on/off".
    - `Component string` (line 82) — maps to SPEC §2.9 "prefix/component label".
  - **Trace:** Four SPEC fields ↔ four struct fields, 1:1. PLAN.md droplet 6.1 §Scope (line 110) + AC A4 (line 120) also match. No extras (no `Prefix string` shadow of `Component`, no `TimeFormat string`, no `ReportTimestamp bool` — all old-tree-only setter-derived fields correctly absent).
  - **Conclusion:** REFUTED. Field set is exact.
  - **Unknowns:** none.

- 1.5 **Attack family 5 — Godoc cross-ref completeness (REFUTED, low-quality variation acceptable).**
  - **Premises:** Per Hylla CLAUDE.md "Godoc comments on every top-level declaration ... Explain *why*, not *how*"; PLAN.md AC A6 (line 122) requires Godoc on every exported declaration.
  - **Evidence:** Every exported symbol in `logger.go` has a Godoc:
    - Package doc lines 1–3.
    - `Logger` interface doc lines 11–24 — cross-refs §1.1.5, §3.1.4, §2.9, §1.1.19.
    - Each interface method (Debug/Info/Warn/Error/With) has a Godoc explaining what it does AND the keyvals convention.
    - `LoggerConfig` struct doc lines 50–57 — cross-refs §2.4, §2.9 and explains the construction-time setter-relocation pattern.
    - Each field (Level, Output, AddSource, Component) has its own Godoc.
  - **Trace:** All exported declarations covered. Cross-refs are present and SPEC-grounded. Compared to 5c.2's LSPPort fileURI Godoc (lsp.go lines 14–47), 6.1's Godoc is comparable in density: LSPPort repeats a 3-line fileURI block on each of 4 methods (12 lines of cross-reference); Logger repeats a 2-line keyvals convention block on each of 4 level methods (8 lines) plus richer interface- and struct-level prose. No asymmetric quality gap that would warrant a finding.
  - **Conclusion:** REFUTED. Godoc quality is parity-matched with the 5c.2 LSPPort precedent.
  - **Unknowns:** none.

- 1.6 **Attack family 6 — Parallel-quality fileURI-style precedent (REFUTED).**
  - **Premises:** 5c.2 LSPPort surfaces a non-obvious wire convention (LSP-style fileURI) with per-method Godoc reminders; if Logger had a similarly non-obvious convention without analogous prose, that would be a finding.
  - **Evidence:** Logger's analogous non-obvious convention is the "keyvals alternating key-value pairs" slog convention. Logger Godoc lines 26–47 repeat this on each of the 4 level methods + on `With`, mirroring the 5c.2 fileURI pattern. The interface-level doc (lines 18–22) also names the convention explicitly ("structured context is added via variadic key-value pairs following slog's 'keyvals ...any' convention").
  - **Trace:** Per-method repetition parity: LSPPort has 4 method-level fileURI reminder blocks (Definition / PackageInfo / References / Doc); Logger has 4 level-method blocks + 1 With block. Logger arguably has stronger interface-level framing because the interface doc commits to slog and to the 5-method shape up front, whereas LSPPort's interface doc only mentions fileURI in passing. Symmetric or better.
  - **Conclusion:** REFUTED. Godoc precedent parity holds.
  - **Unknowns:** none.

- 1.7 **Attack family 7 — `mage checkPkg internal/ports` live state (REFUTED).**
  - **Premises:** AC A7 (line 123) requires `mage checkPkg internal/ports` from `next/` to pass.
  - **Evidence:** Re-ran `mage checkPkg internal/ports` from `/Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/next/` during this falsification pass. Output: `ok  github.com/evanmschultz/hylla-next/internal/ports  (cached)  coverage: 100.0% of statements`. The mage cache invariant is sound here — no source changed between builder's run and this re-run; mage cache hit confirms package state.
  - **Trace:** 100% coverage holds because 6.1 added zero executable statements (interface declarations + a struct type + Godoc only; tests from DROP_5c cover the existing executable statements; new declarations contribute nothing to the coverage denominator).
  - **Conclusion:** REFUTED. mage passes.
  - **Unknowns:** none.

- 1.8 **Attack family 8 — DROP_5c regression / 5c file integrity (REFUTED).**
  - **Premises:** DROP_5c files (types.go, parser.go, lsp.go, parser_fake.go, lsp_fake.go, ports_test.go) MUST be byte-identical to their DROP_5 close state.
  - **Evidence:** `git diff ac5e408 HEAD -- next/internal/ports/types.go next/internal/ports/parser.go next/internal/ports/lsp.go next/internal/ports/parser_fake.go next/internal/ports/lsp_fake.go next/internal/ports/ports_test.go` returns empty (zero lines of diff). `git log ac5e408..HEAD -- next/internal/ports/` shows exactly one commit (`e87ebe9`) — the 6.1 commit. `git diff e87ebe9~1 e87ebe9 --stat` shows the 6.1 commit touched only `next/internal/ports/logger.go` (+83 lines, new file), `workflow/drops/DROP_6_LOGGER_PORT/BUILDER_WORKLOG.md`, and `workflow/drops/DROP_6_LOGGER_PORT/PLAN.md` (state flip).
  - **Trace:** Two-pass corroboration: empty diff vs DROP_5 close, AND single-commit log vs DROP_5 close, AND that commit's stat shows only logger.go. The 5c surface is untouched.
  - **Conclusion:** REFUTED. Zero 5c regression.
  - **Unknowns:** none.

- 1.9 **Attack family 9 — SPEC §1.1.19 sentinel + old-tree-import sentinel (REFUTED).**
  - **Premises:** SPEC §1.1.19 forbids any `github.com/charmbracelet/log`, `go.uber.org/zap`, `github.com/rs/zerolog`, `github.com/sirupsen/logrus`, `github.com/golang/glog`, `k8s.io/klog`, `github.com/inconshreveable/log15`, `github.com/apex/log`, `github.com/op/go-logging`, `golang.org/x/exp/slog` import in Hylla source. Old-tree-import rule (§1.1.10) forbids `github.com/evanmschultz/hylla/internal/` imports from `next/`.
  - **Evidence:** Direct Read of all 11 .go files under `next/internal/` confirms:
    - `next/internal/ports/logger.go` imports only `"io"` and `"log/slog"`.
    - `next/internal/ports/types.go` imports nothing (pure DTOs).
    - `next/internal/ports/parser.go`, `parser_fake.go`, `lsp.go`, `lsp_fake.go` import only `"context"`.
    - `next/internal/ports/ports_test.go` imports `"context"`, `"errors"`, `"testing"`, `"github.com/evanmschultz/hylla-next/internal/ports"` (correct rebuild module — not old-tree).
    - `next/internal/core/artifact_ref.go` and `enrichment_mode.go` were unchanged by this drop; no logger-import opportunity introduced.
  - **Trace:** Zero matches for any of the 10 banned logger imports across the entire `next/internal/` tree. Zero matches for `github.com/evanmschultz/hylla/internal/` (the old-tree module path). The rebuild module is `github.com/evanmschultz/hylla-next` — distinct.
  - **Conclusion:** REFUTED. Both sentinels green.
  - **Unknowns:** none.

- 1.10 **Attack family 10 — Setter methods absent from Logger interface (REFUTED).**
  - **Premises:** SPEC §2.9 (line 214) mandates that setters (`SetLevel`, `SetPrefix`, `SetReportCaller`, etc.) move to `LoggerConfig` at construction; the rebuild Logger interface must declare ZERO setters.
  - **Evidence:** `logger.go:25–48` declares exactly 5 methods: `Debug` (line 28), `Info` (line 32), `Warn` (line 36), `Error` (line 40), `With` (line 47). No `SetLevel`, no `SetPrefix`, no `SetReportCaller`, no `SetReportTimestamp`, no `SetTimeFormat`, no `SetColorProfile`, no `SetProcessLogStyles`, no `SetOutput`. Direct line-by-line read.
  - **Trace:** PLAN.md §1 Evidence captured the old-tree port carried 10 methods (5 level/log methods + 5 setters). The rebuild interface is exactly the 5 non-setter methods; the 5 old-tree setters are all relocated to `LoggerConfig` (Level + AddSource + Component cover SetLevel + SetReportCaller + SetPrefix; Output covers nothing the old-tree port had as a setter — it is a new construction-time field; ReportTimestamp and TimeFormat correctly absent from the rebuild per §2.9's reduced surface). AC A2 holds.
  - **Conclusion:** REFUTED. Setter-free interface, SPEC-exact.
  - **Unknowns:** none.

### 2. Counterexamples

None. Every attack family above was REFUTED with concrete evidence. No CONFIRMED counterexamples.

### 3. Summary

**Verdict:** PASS.

All ten attack surfaces enumerated in the spawn prompt were attacked with concrete evidence:

| # | Attack | Verdict |
|---|---|---|
| 1 | `slog.Level` port-level type leak | REFUTED — SPEC §1.1.19 mandates slog as the canonical type source |
| 2 | `With` signature vs concrete `*slog.Logger.With` | REFUTED — Context7-confirmed clean wrap |
| 3 | Naming collision with stdlib `Logger` | REFUTED — package-qualified access is idiomatic |
| 4 | `LoggerConfig` field completeness vs §2.9 | REFUTED — exact 4-field 1:1 mapping |
| 5 | Godoc cross-ref completeness | REFUTED — every exported symbol has SPEC-grounded Godoc |
| 6 | Parallel-quality vs 5c.2 fileURI precedent | REFUTED — symmetric per-method convention repetition |
| 7 | `mage checkPkg internal/ports` live state | REFUTED — re-ran; 100% coverage, ok |
| 8 | DROP_5c regression / 5c file integrity | REFUTED — git diff ac5e408..HEAD on 5c files is empty |
| 9 | §1.1.19 + old-tree-import sentinels | REFUTED — direct Read of all 11 next/internal go files; clean |
| 10 | Setter-methods absent from Logger interface | REFUTED — 5 methods, none of them setters; line-by-line verified |

Per `feedback-nits-first-class` and `feedback-no-role-separation-defenses`, no defensive "design-intent" arguments were used — every attack landed on the artifact itself with file:line or commit-hash evidence. The PASS verdict reflects that the artifact survives honest attack across all ten families.

### Hylla Feedback

N/A — Hylla MCP disconnected per spawn prompt override. All evidence came from direct `Read` of source files + `Read` of SPEC.md sections + Context7 `/golang/go` for slog API confirmation + `git diff` / `git log` for 5c regression check + `mage checkPkg` for live verification. No Hylla MCP query was attempted; no fallback chain was triggered.

## TL;DR

- **T1** — Ten attack families all REFUTED with concrete evidence (SPEC §1.1.5/§1.1.19/§2.9, Context7 slog API, `git diff ac5e408..HEAD`, `mage checkPkg internal/ports` cached 100%); zero CONFIRMED counterexamples.
- **T2** — No counterexamples.
- **T3** — **PASS** — droplet 6.1 R1 clears build-QA falsification.
