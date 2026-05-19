# DROP_6 — Logger port (slog-backed)

**State:** done (closed 2026-05-16)
**Blocked by:** DROP_5 (specifically DROP_5c — must be fully complete before any DROP_6 builder run; DROP_5c creates `next/internal/ports/` and establishes the flat-structure convention DROP_6 inherits)
**Paths (expected):**
- `next/internal/ports/logger.go` (new — Logger interface + LoggerConfig struct)
- `next/internal/ports/logger_fake.go` (new — FakeLogger implementation for service-package tests)
- `next/internal/ports/logger_test.go` (new — fake coverage + compile-time assertions)
- `next/internal/adapters/log/slog/adapter.go` (new — stdlib slog-backed Logger adapter)
- `next/internal/adapters/log/slog/adapter_test.go` (new — slog adapter test)
- `next/internal/adapters/log/noop/adapter.go` (new — discard-all NoOp adapter)
- `next/internal/adapters/log/noop/adapter_test.go` (new — NoOp adapter test)
**Packages (expected):**
- `github.com/evanmschultz/hylla-next/internal/ports`
- `github.com/evanmschultz/hylla-next/internal/adapters/log/slog`
- `github.com/evanmschultz/hylla-next/internal/adapters/log/noop`
**PLAN.md ref:** `PLAN.md` → DROP_6 row (to be added at root PLAN.md on drop open)
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-18
**Closed:** —

## Scope

Create the rebuild Logger port and its two concrete adapters. The Logger port is the foundational observability primitive every subsequent DROP (StoragePort, enrichment, ingest pipeline, service layer) depends on for structured logging. The SPEC mandates a 5-method interface (Debug/Info/Warn/Error/With) backed by Go's stdlib `log/slog`; runtime-setter methods from the old 10-method Charm-log-backed port are replaced by a `LoggerConfig` struct consumed at adapter construction time. Two adapters ship in this drop: a default slog adapter (`next/internal/adapters/log/slog/`) and a NoOp adapter (`next/internal/adapters/log/noop/`). Deferred handlers (TUIHandler, file-rotating, MCP-capture) are explicitly out of scope per SPEC §2.9 — they land in their respective surface drops. The port interface + fake live in `next/internal/ports/` (the flat-structure convention established by DROP_5c CE-2).

Cross-references: SPEC §2.9 (full Logger port spec), §1.1.19 (slog-only hard invariant), §8.1 (testability floor + fake mandate), §3.1.4 (hexagonal architecture), §11.10 row 4 (drop sequencing).

## Planner

### §1 Evidence summary

**SPEC §2.9 Logger port spec (verbatim-read):**

Port interface at `next/internal/ports/logger.go`:
- `Debug(msg string, keyvals ...any)` — structured debug log.
- `Info(msg string, keyvals ...any)` — structured info log.
- `Warn(msg string, keyvals ...any)` — structured warning log.
- `Error(msg string, keyvals ...any)` — structured error log.
- `With(keyvals ...any) Logger` — returns a new Logger with keyvals bound as default fields.

LoggerConfig struct: construction-time settings (level, prefix/component label, caller reporting on/off, output writer). Not exposed via the port interface. Consumed by adapter constructors.

Default slog adapter: `next/internal/adapters/log/slog/`. Stdlib `log/slog`-backed. No Charm-log or other third-party logger.

NoOp adapter: `next/internal/adapters/log/noop/`. Discards all log calls. Used in tests and quiet-mode operation.

Deferred (NOT in DROP_6): TUIHandler, file-rotating handler, MCP-capture handler.

**SPEC §1.1.19 (verbatim):** "Logger backed by stdlib `log/slog`; no Charm-log or other third-party logger dependency in Hylla source." Falsifiable: any `github.com/charmbracelet/log` import OR any non-stdlib logger import in Hylla source.

**SPEC §8.1 (verbatim):** "Every port has a fake under `internal/ports/<port>/fake.go` (or equivalent). Service-package tests use the fake; integration tests wire concrete adapters." Coverage floor: 70% per package.

**DROP_5c CE-2 flat-structure convention (PLAN.md §Notes, directly read):** Future port drops inherit `internal/ports/<port>.go` (interface) + `internal/ports/<port>_fake.go` (fake), all in package `ports`. Sub-package split only if explicitly justified by complexity.

**old-tree reference (directly read):** `internal/adapters/observability/logger/log.go` imports `github.com/charmbracelet/log` + `lipgloss` + `termenv`. This is what the rebuild REPLACES. The rebuild never imports from the old tree.

**old-tree `internal/ports/logger.go` (directly read):** 10-method interface including 5 setter methods (SetLevel, SetPrefix, SetReportTimestamp, SetReportCaller, SetTimeFormat). SetColorProfile and SetProcessLogStyles are NOT on the port — they are concrete-adapter-only methods on the Charm-log-backed `*Logger` struct in `internal/adapters/observability/logger/log.go` (termenv-typed parameters; not port-level). All 5 port setters are moved to LoggerConfig in the rebuild — they do NOT appear on the rebuild's Logger interface.

**slog API (Context7-confirmed):** `(*slog.Logger).With(args ...any) *slog.Logger`. Our port's `With(keyvals ...any) Logger` wraps this cleanly — the slog adapter's `With` method wraps `a.inner.With(keyvals...)` in a `Logger` interface value.

**Module:** `github.com/evanmschultz/hylla-next` (confirmed via `next/go.mod`).

**Mage gate:** `mage checkPkg <pkg>` from `next/` (confirmed via `next/magefile.go`). Argument form: bare import path (e.g. `internal/ports`, `internal/adapters/log/slog`), NOT module-qualified.

**`next/internal/` current state:** only `core/` exists. No `ports/`, no `adapters/` yet. DROP_5c creates `ports/`; DROP_6 creates `adapters/log/slog/` and `adapters/log/noop/`.

### §2 Design decisions

**Decision 1: LoggerConfig lives in `next/internal/ports/logger.go`.**

LoggerConfig is the construction-time settings struct that adapters consume. It belongs at the port level — alongside the Logger interface — because it defines the contract for how adapters are initialized. Fields: `Level slog.Level` (log verbosity; uses stdlib slog.Level directly since slog is the backing implementation), `Output io.Writer` (destination writer; nil → os.Stderr default), `AddSource bool` (include source file:line in output), `Component string` (prefix/component label added as a default attribute). All fields carry Godoc.

**Decision 2: Rebuild Logger interface has NO LogLevel type.**

The old tree defines `type LogLevel int` with 5 constants in `internal/ports/logger.go`. The rebuild does not carry this type forward — the port interface's methods take `msg string, keyvals ...any` and the level is expressed by method name (Debug/Info/Warn/Error). LoggerConfig uses `slog.Level` directly for the construction-time verbosity gate. No custom LogLevel type in `next/internal/ports/`.

**Decision 3: FakeLogger in `next/internal/ports/logger_fake.go`, package `ports`.**

FakeLogger satisfies the Logger interface. Fields: `Calls []FakeLogCall` (recorded calls), `WithAttrs []any` (attrs bound via With). Methods record calls; `With` returns a derived FakeLogger with attrs pre-populated. Pattern: same style as DROP_5c's FakeParser/FakeLSP. Package `ports` (not `ports_test`) so service-package tests can import it.

**Decision 4: slog adapter uses `slog.New(handler)` where handler comes from LoggerConfig.**

Constructor: `func New(cfg LoggerConfig) *Adapter`. The `Adapter` struct wraps a `*slog.Logger`. `New` builds a `slog.HandlerOptions{Level: cfg.Level, AddSource: cfg.AddSource}` and creates a `slog.NewTextHandler(w, &opts)` where `w = cfg.Output` (defaulting to `os.Stderr` if nil). This gives human-readable text format for the default adapter. The builder may choose JSON handler if they judge it better — the AC verifies behavior (structured fields present in output), not the specific handler type.

**Decision 5: NoOp adapter has a zero-arg constructor.**

`func New() *Adapter`. NoOp discards all output. No LoggerConfig needed — there is nothing to configure when you discard everything. The builder may optionally add a `New(cfg LoggerConfig)` signature for consistency, but ACs do not require it.

**Decision 6: Deferred handlers are explicitly excluded — no stub files.**

TUIHandler, file-rotating handler, MCP-capture handler are NOT created even as stubs. Their surface drops handle them. ACs include a negative check: no handler files appear in `next/internal/adapters/log/` beyond the two adapter packages.

**Decision 7: `With()` method on FakeLogger captures attrs for test assertions.**

`FakeLogger.With(keyvals ...any) Logger` returns a new `*FakeLogger` with `WithAttrs` pre-populated. This allows callers in tests to assert that structured context flows through the chain.

### §3 Droplets

#### Droplet 6.1 — Logger interface + LoggerConfig struct

- **State:** done
- **Paths:**
  - `next/internal/ports/logger.go` (new)
- **Packages:** `next/internal/ports`
- **Blocked by:** DROP_5c (must be fully closed; DROP_5c creates `next/internal/ports/` package which 6.1 extends after 5c.3 closes)

**Scope:** Create `next/internal/ports/logger.go`. Declare:
1. `Logger` interface with 5 methods: `Debug(msg string, keyvals ...any)`, `Info(msg string, keyvals ...any)`, `Warn(msg string, keyvals ...any)`, `Error(msg string, keyvals ...any)`, `With(keyvals ...any) Logger`.
2. `LoggerConfig` struct with fields: `Level slog.Level`, `Output io.Writer`, `AddSource bool`, `Component string`. Godoc on every field explaining its role at construction time.

This file is NEW — not yet in the rebuild tree. The `ports` package already exists (created by DROP_5c). This droplet ADDS to it.

Imports: `"io"`, `"log/slog"`. No third-party imports. No old-tree imports.

**Acceptance:**
- A1: `next/internal/ports/logger.go` exists, declares package `ports`.
- A2: `Logger` interface declares exactly 5 methods: `Debug`, `Info`, `Warn`, `Error`, `With`. No setter methods (no SetLevel, SetPrefix, SetReportTimestamp, etc.).
- A3: `With(keyvals ...any) Logger` return type is `Logger` (the interface), NOT `*Logger` or any concrete type.
- A4: `LoggerConfig` struct exists with at least fields `Level`, `Output`, `AddSource`, `Component` — all exported with Godoc comments.
- A5: `LoggerConfig` imports `"log/slog"` for the `Level` field type. No `github.com/charmbracelet/log` import anywhere in the file.
- A6: Every exported declaration (interface + struct + all methods if any) has a Godoc comment.
- A7: `mage checkPkg internal/ports` passes from `next/` (package compiles cleanly; no test file added by this droplet; coverage gate passes because DROP_5c.3 already lands tests in this package, and 6.1 adds zero new statements).

---

#### Droplet 6.2 — FakeLogger + Logger tests

- **State:** done
- **Paths:**
  - `next/internal/ports/logger_fake.go` (new)
  - `next/internal/ports/logger_test.go` (new — may extend existing `ports_test.go` pattern; must NOT replace it)
- **Packages:** `next/internal/ports`
- **Blocked by:** 6.1

**Scope:** Create `next/internal/ports/logger_fake.go` and `next/internal/ports/logger_test.go`.

`FakeLogger` in `logger_fake.go`, package `ports`:
- Fields: `Calls []FakeLogCall` (slice of recorded calls), `WithAttrs []any` (attrs bound via With).
- `FakeLogCall` struct: `Level string` (e.g. "DEBUG", "INFO", "WARN", "ERROR"), `Msg string`, `Keyvals []any`.
- Methods: `Debug(msg string, keyvals ...any)` appends a `FakeLogCall{Level: "DEBUG", Msg: msg, Keyvals: keyvals}`. Same for Info/Warn/Error.
- `With(keyvals ...any) Logger` returns a new `*FakeLogger` with `WithAttrs` pre-populated from the input keyvals (merged with any existing). Returns as `Logger` interface value.
- Godoc on all exported types and methods.

`logger_test.go`, package `ports_test`:
- Compile-time assertion: `var _ Logger = (*FakeLogger)(nil)`.
- At least one `TestFakeLogger_*` function exercising all 5 methods: call Debug/Info/Warn/Error/With and assert `Calls` is populated correctly, and that a logger returned by `With()` records subsequent calls.
- Table-driven where input variants exist (e.g. table of log levels → call the method → assert the Call level field).
- Tests must NOT import `github.com/charmbracelet/log` or any non-stdlib third-party logger.

Note: `next/internal/ports/ports_test.go` (from DROP_5c) already exists with compile-time assertions for FakeParser and FakeLSP. The new `logger_test.go` is a SEPARATE file (not appended to the existing file) following the per-port test-file pattern.

**Acceptance:**
- A1: `next/internal/ports/logger_fake.go` exists, declares `FakeLogger` and `FakeLogCall` in package `ports`.
- A2: `FakeLogger` satisfies the `Logger` interface — compile-time assertion `var _ Logger = (*FakeLogger)(nil)` present in test file.
- A3: `next/internal/ports/logger_test.go` exists with at least one `TestX` function.
- A4: Calling `FakeLogger.Debug("msg", "k", "v")` appends a `FakeLogCall` with `Level="DEBUG"`, `Msg="msg"`, `Keyvals=["k","v"]` to `Calls`. Same shape verified for Info/Warn/Error.
- A5: `FakeLogger.With("k", "v").Info("msg2")` returns a Logger; calling Info on the returned Logger records the call (the returned logger is non-nil and functional).
- A6: Zero occurrences of `github.com/charmbracelet/log` in either new file — verified by `rg --type go -i "charmbracelet/log" next/internal/ports/` returning 0 matches.
- A7: `mage checkPkg internal/ports` passes from `next/` with coverage ≥ 70% on the `ports` package.
- A8: `FakeLogger.With` uses Impl A (isolated Calls). Verified: after `child := fake.With("k","v"); child.Info("msg")`, `len(fake.Calls) == 0` and `len(child.(*FakeLogger).Calls) == 1`. Parent Calls slice is NOT mutated by calls through a With-derived child.

---

#### Droplet 6.3 — slog adapter

- **State:** done
- **Paths:**
  - `next/internal/adapters/log/slog/adapter.go` (new — new package, new directory)
  - `next/internal/adapters/log/slog/adapter_test.go` (new; R2 adds `TestAdapter_With_ChainAccumulatesAttrs`)
- **Packages:** `next/internal/adapters/log/slog`
- **Blocked by:** 6.1 (needs Logger interface from ports package)
- **R2 (absorbed LOW advisory):** Build-QA falsification raised a LOW advisory — chained-With test gap. R2 adds `TestAdapter_With_ChainAccumulatesAttrs` to `adapter_test.go`: constructs a slog adapter with `bytes.Buffer`, chains `.With("key1","val1").With("key2","val2")`, logs via grandchild, asserts both attributes appear in output. Structural symmetry with 6.4's `TestAdapter_With_ChainDoesNotPanic`. Production code (`adapter.go`) is immutable. Coverage remains 100%.

**Scope:** Create `next/internal/adapters/log/slog/adapter.go` and its test.

`Adapter` struct in package `slogadapter` (or `slog` — builder chooses package name; must not shadow stdlib `"log/slog"` import; common pattern is to use `package slogadapter`):
- Fields: `inner *slog.Logger`.
- Constructor `New(cfg ports.LoggerConfig) *Adapter`: builds `slog.HandlerOptions{Level: cfg.Level, AddSource: cfg.AddSource}`, sets `Output` defaulting to `os.Stderr` if `cfg.Output == nil`, creates a `slog.NewTextHandler(output, &opts)`, then `slog.New(handler)`. If `cfg.Component != ""`, calls `a.inner = a.inner.With("component", cfg.Component)` to bind the component label as a default attribute.
- `Debug(msg string, keyvals ...any)`: calls `a.inner.Debug(msg, keyvals...)`.
- `Info/Warn/Error`: same pattern.
- `With(keyvals ...any) Logger`: returns `&Adapter{inner: a.inner.With(keyvals...)}`.
- Godoc on all exported symbols.

Import: `"log/slog"`, `"os"`, `"io"` (for Output), `ports` package (`github.com/evanmschultz/hylla-next/internal/ports`). No Charm-log or other third-party logger import.

`adapter_test.go`, package `slogadapter_test` (or matching external test package):
- Compile-time assertion: `var _ ports.Logger = (*Adapter)(nil)`.
- Tests use a `bytes.Buffer` as the output writer to capture slog text output and assert content.
- At minimum: `TestNew_DefaultOutput_NotNil`, `TestAdapter_Debug_WritesOutput`, `TestAdapter_With_RetainsFields`.
- Table-driven for the 4 log-level methods (Debug/Info/Warn/Error): same call pattern, verify buffer is non-empty after call.

**Acceptance:**
- A1: `next/internal/adapters/log/slog/adapter.go` exists, new package declared (not `main`).
- A2: `Adapter` struct exists with a `New(cfg ports.LoggerConfig) *Adapter` constructor.
- A3: Compile-time assertion `var _ ports.Logger = (*Adapter)(nil)` present in test file.
- A4: Calling `adapter.Debug("msg")` on an Adapter constructed with a `bytes.Buffer` output writes content to the buffer (verified in test).
- A5: Calling `adapter.With("k", "v").Info("msg")` returns a non-nil Logger; subsequent call writes content including the "k" key to the buffer.
- A6: `cfg.Output == nil` → adapter defaults to `os.Stderr` (verified by constructing with `LoggerConfig{}` and confirming no panic).
- A7: Zero occurrences of `github.com/charmbracelet/log` in any file under `next/internal/adapters/log/slog/` — verified by `rg --type go -i "charmbracelet/log" next/internal/adapters/log/slog/` returning 0 matches.
- A8: Repo-wide SPEC §1.1.19 sentinel (broader — covers charmbracelet AND common non-stdlib loggers including long-tail): `rg --type go -i "github\.com/charmbracelet/log|go\.uber\.org/zap|github\.com/rs/zerolog|github\.com/sirupsen/logrus|github\.com/golang/glog|k8s\.io/klog|github\.com/inconshreveable/log15|github\.com/apex/log|github\.com/op/go-logging|golang\.org/x/exp/slog" next/` returns 0 matches.
- A9: No handler files (TUIHandler, FileRotatingHandler, MCPCaptureHandler or similar) appear under `next/internal/adapters/log/` — verified by confirming only `slog/` and `noop/` subdirs exist post-build.
- A10: `mage checkPkg internal/adapters/log/slog` passes from `next/` with coverage ≥ 70%.
- A11: `rg --type go -i "github\.com/evanmschultz/hylla/internal/" next/` returns 0 matches (old-tree-import sentinel — guards rebuild-vs-old-tree separation; the rebuild module is `github.com/evanmschultz/hylla-next`).

---

#### Droplet 6.4 — NoOp adapter

- **State:** done
- **Paths:**
  - `next/internal/adapters/log/noop/adapter.go` (new — new package, new directory)
  - `next/internal/adapters/log/noop/adapter_test.go` (new)
- **Packages:** `next/internal/adapters/log/noop`
- **Blocked by:** 6.1 (needs Logger interface from ports package)
- (No blocked_by on 6.2 or 6.3 — disjoint packages; can run in parallel with 6.2/6.3 after 6.1 completes)

**Scope:** Create `next/internal/adapters/log/noop/adapter.go` and its test.

`Adapter` struct in package `noop` (or `noopadapter` — builder's choice):
- No fields.
- Constructor `New() *Adapter`: returns `&Adapter{}`. Zero-arg — NoOp has nothing to configure.
- `Debug(msg string, keyvals ...any)`: no-op (empty body). Same for Info/Warn/Error.
- `With(keyvals ...any) Logger`: returns `&Adapter{}` (a new empty Adapter; with-chaining is a no-op). Return type is `Logger` interface value.
- Godoc on all exported symbols, explaining that this adapter discards all log output (used in tests and quiet-mode operation).

Import: `ports` package only (`github.com/evanmschultz/hylla-next/internal/ports`). No `"log/slog"` import needed — the NoOp discards everything. No Charm-log import.

`adapter_test.go`, package `noop_test` (or matching):
- Compile-time assertion: `var _ ports.Logger = (*Adapter)(nil)`.
- `TestNew_NoOp_DoesNotPanic`: call all 5 methods on a `New()` adapter and assert no panic.
- `TestAdapter_With_RetainsLogger`: `adapter.With("k", "v")` returns a non-nil Logger (no panic; correct interface type).
- Table-driven for the 4 log-level methods verifying no panic.

**Acceptance:**
- A1: `next/internal/adapters/log/noop/adapter.go` exists, new package declared.
- A2: `Adapter` satisfies `Logger` interface — compile-time assertion `var _ ports.Logger = (*Adapter)(nil)` present.
- A3: Calling all 5 methods on `New()` adapter produces no panic (test verifies).
- A4: `With("k", "v")` returns a non-nil Logger that is also callable without panic.
- A5: Zero occurrences of `github.com/charmbracelet/log` in any file under `next/internal/adapters/log/noop/` — verified by `rg --type go -i "charmbracelet/log" next/internal/adapters/log/noop/` returning 0 matches.
- A6: No `"log/slog"` import in the NoOp adapter source (NoOp does not depend on slog — it discards everything).
- A7: `mage checkPkg internal/adapters/log/noop` passes from `next/` with coverage ≥ 70%.

---

## Notes

### Decision: FakeLogger.With uses Impl A (isolated Calls per With-child)

Plan-QA R1 CE-1 identified two valid implementations for `FakeLogger.With` Calls semantics; both satisfied the original A5 but would diverge under service-package tests written against either. This drop picks **Impl A**: `FakeLogger.With(keyvals ...any) Logger` returns a NEW `*FakeLogger` whose `Calls` slice is independent of the parent's `Calls` slice. Calls through the With-derived child are recorded ONLY in the child's Calls; the parent's Calls is NOT mutated. Chained `With` semantics: `WithAttrs` accumulates across the chain (merged, not overwritten), per Decision 7 prose. This pinning is load-bearing for service-package test ergonomics in DROP_7+ — each `With`-derived logger is self-contained. Builders must NOT implement Impl B (shared backing array). The Godoc on `FakeLogger.With` must state the isolation invariant. AC A8 on 6.2 enforces this.

### Decision: flat-structure CE-2 for Logger port

Logger port follows DROP_5c's flat-structure convention (CE-2): `next/internal/ports/logger.go` (interface + LoggerConfig), `next/internal/ports/logger_fake.go` (fake), `next/internal/ports/logger_test.go` (coverage). Not a sub-package. This is consistent with `ports/parser_fake.go` and `ports/lsp_fake.go` from DROP_5c.

### Decision: LoggerConfig uses `slog.Level` directly, not a custom LogLevel type

The old tree defines `type LogLevel int` with 5 constants in `internal/ports/logger.go`. The rebuild discards this type entirely — it is a Charm-log-era artifact. The rebuild's LoggerConfig uses `slog.Level` (stdlib) for the verbosity gate. The port interface methods do not expose LogLevel; level is expressed by method name. This is correct per SPEC §2.4: setter methods move to LoggerConfig, not ported as interface methods.

### Decision: slog adapter package name avoids shadowing stdlib `"log/slog"`

The Go package at `next/internal/adapters/log/slog/` must declare a package name that does not shadow the stdlib `"log/slog"` import within the same file. Common pattern: `package slogadapter`. The builder chooses the exact name; AC A1 verifies it is not `main`. The import path for this package is `github.com/evanmschultz/hylla-next/internal/adapters/log/slog` (full module-qualified); code outside the package uses the builder's declared package name.

### Decision: deferred handlers are out of scope — zero stub files

TUIHandler, file-rotating handler, MCP-capture handler are NOT created as stubs or placeholder files. SPEC §2.9 explicitly defers them to "their respective surface drops." AC A9 on 6.3 checks that only `slog/` and `noop/` directories exist under `next/internal/adapters/log/` — no additional handler directories.

### Decision: builder runs from `next/` directory

All `mage checkPkg` invocations use bare import paths relative to `next/` (e.g. `internal/ports`, `internal/adapters/log/slog`). The builder must run mage from `next/`, not from the worktree root. The worktree-root mage (old tree) does not know about `next/` packages.

### Parallelization graph

```
DROP_5c (complete)
    └─> 6.1 (Logger interface + LoggerConfig)
            ├─> 6.2 (FakeLogger + tests) [next/internal/ports]
            ├─> 6.3 (slog adapter) [next/internal/adapters/log/slog]
            └─> 6.4 (NoOp adapter) [next/internal/adapters/log/noop]
```

6.2, 6.3, and 6.4 are all unblocked by each other — disjoint packages, fully parallel after 6.1 completes.

### Mage targets per droplet

| Droplet | Verification target |
|---|---|
| 6.1 | `mage checkPkg internal/ports` (from `next/`) |
| 6.2 | `mage checkPkg internal/ports` (from `next/`) |
| 6.3 | `mage checkPkg internal/adapters/log/slog` (from `next/`) |
| 6.4 | `mage checkPkg internal/adapters/log/noop` (from `next/`) |
| DROP_6 close | `mage check` (from `next/`) → full suite |

### SPEC §1.1.19 falsifiability gate

The canonical §1.1.19 sentinel (6.3 A8) covers charmbracelet AND the most common non-stdlib loggers including long-tail: `rg --type go -i "github\.com/charmbracelet/log|go\.uber\.org/zap|github\.com/rs/zerolog|github\.com/sirupsen/logrus|github\.com/golang/glog|k8s\.io/klog|github\.com/inconshreveable/log15|github\.com/apex/log|github\.com/op/go-logging|golang\.org/x/exp/slog" next/`. Scoped to `.go` files via `--type go` and case-insensitive via `-i` to cover legacy-capitalized import forms. The check fires on 6.3's ACs (slog adapter — highest risk of drift) and covers the full `next/` tree. Additionally, 6.3 A11 guards against old-tree cross-imports (`rg --type go -i "github\.com/evanmschultz/hylla/internal/" next/` — wrong module path for the rebuild).

### Hylla Feedback

N/A — this planning pass used only `Read`, `Bash` (ls), and Context7 (Go stdlib slog). Hylla MCP was unavailable this session per spawn prompt overrides. All planning is grounded in directly-read source files and SPEC text.
