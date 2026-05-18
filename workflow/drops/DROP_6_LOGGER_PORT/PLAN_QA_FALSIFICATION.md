# DROP_6 — Plan-QA Falsification (Round 1)

**Verdict:** pass (no unmitigated HIGH/MED CEs; 1 MED CE accepted-with-mitigation as a builder-discretion AC tightening; 3 LOW advisory CEs roll to orchestrator)
**Round:** 1
**Reviewer:** go-qa-falsification-agent
**Date:** 2026-05-18
**Plan under review:** `workflow/drops/DROP_6_LOGGER_PORT/PLAN.md` (R1 — 4 droplets across 3 packages: 6.1 Logger interface + LoggerConfig in `next/internal/ports/`; 6.2 FakeLogger + tests in `next/internal/ports/`; 6.3 slog adapter in `next/internal/adapters/log/slog/`; 6.4 NoOp adapter in `next/internal/adapters/log/noop/`).

**Authority docs read directly this round:** SPEC.md §2.9 (lines 212-232), SPEC §1.1.19 (line 44), SPEC §2.4 (lines 151-163), SPEC §8.1 (lines 1508-1513), SPEC §11.10 row 4 (line 1717), SPEC §11.11 (lines 1740-1748), `internal/ports/logger.go` (old-tree, lines 1-43), `next/internal/ports/types.go` (current state confirmation), `next/magefile.go` (Phases CheckPkg + coverageGate lines 100-263), DROP_5c PLAN.md (§Notes CE-2 flat-structure convention).

---

## Round 1 (Falsification)

### Scope of R1 review

R1 attacks the planner's decomposition. 12 attack surfaces from the spawn brief were exercised, plus 2 additional surfaces discovered during the read pass (TR-1 FakeLogger.With ambiguity; TR-2 ports-package coverage-gate path for 6.1). All attacks state, attempt, mitigation OR confirmed-counterexample with severity. No droplet was attacked on grounds of scope-creep — every droplet's footprint is well under the cascade's 200-LOC soft ceiling and 3-file cap.

R1 does not re-attack DROP_5c — DROP_5c.2 + 5c.3 are still `todo`; DROP_6 PLAN explicitly blocks on full DROP_5c completion (PLAN.md:4). The 6.1 blocker is structurally correct.

---

### CE-1 (MED, accepted-with-mitigation) — FakeLogger.With semantics not pinned by AC

**Attack 1 / Attack 6 hybrid.** PLAN.md Decision 7 says `FakeLogger.With(keyvals ...any) Logger` returns "a new `*FakeLogger` with `WithAttrs` pre-populated from the input keyvals (merged with any existing)". AC A5 (6.2) checks only that the returned logger is "non-nil and functional".

**Concrete counterexample shape.** Two valid implementations both satisfy AC A5:

- **Impl A** — `With` returns a NEW `*FakeLogger{Calls: nil, WithAttrs: append(parent.WithAttrs, keyvals...)}`. The child has its OWN `Calls` slice; calls through the chain do NOT appear in the parent's `Calls`.
- **Impl B** — `With` returns a new `*FakeLogger` that SHARES the parent's `Calls` backing array (e.g., a pointer to the parent or a slice-header value copy). Calls through the chain DO appear in the parent's `Calls`, so a service-package test can do `assert(len(fake.Calls) == 3)` regardless of which logger in the With-chain recorded each call.

Both pass AC A5. Service-package tests written against Impl B will fail under Impl A (and vice-versa). This is a real semantic underspecification.

A second sub-axis is the AC silence on chained `With`: does `fake.With("a", "b").With("c", "d").WithAttrs` equal `[a, b, c, d]` (merge) or `[c, d]` (overwrite)? Decision 7 says "merged with any existing" — that pins the answer to merge — but AC A5 does not test the chain so a builder that silently re-implements as overwrite passes the AC.

**Severity: MED** (not HIGH because (a) the fake is a planner-defined helper, not a SPEC-defined contract; (b) DROP_6 has no service-package consumers yet, so the test-fragility surface only materializes in DROP_7+ when StoragePort consumers start importing FakeLogger; (c) Decision 7 prose at least pins the merge axis even if AC does not).

**Mitigation (accepted as builder-discretion AC tightening, not blocker).** The builder, when authoring `logger_test.go`, SHOULD add two assertions beyond AC A5 — (1) `fake.With("k","v").Info("msg")` is observable in `fake.Calls` (or, if Impl A is chosen, explicitly document the choice in Godoc on FakeLogger), and (2) `fake.With("a","b").With("c","d")`-derived logger has `WithAttrs == [a,b,c,d]` matching Decision 7's prose. Either pinning is acceptable as long as the builder picks one explicitly. The orchestrator routes this as a builder-side discretionary tightening rather than blocking the plan — the SPEC does not specify FakeLogger semantics, so this is a planner/builder helper-design axis, not a SPEC-falsifiable surface.

---

### CE-2 (LOW advisory) — §1.1.19 broader-import sentinel narrower than SPEC text

**Attack 7.** SPEC §1.1.19 (line 44) falsifiable clause: "any `github.com/charmbracelet/log` import OR any non-stdlib logger import in Hylla source". The OR clause is broader than the literally-named example. PLAN.md ACs check only the narrow pattern:

- 6.3 A7: `rg "charmbracelet/log" next/internal/adapters/log/slog/` (charmbracelet only)
- 6.3 A8: `rg "github.com/charmbracelet/log" next/` (charmbracelet only, repo-wide)
- 6.4 A5: `rg "charmbracelet/log" next/internal/adapters/log/noop/` (charmbracelet only)
- 6.2 A6: zero imports of `github.com/charmbracelet/log` (charmbracelet only)

§1.1.19's body text itself names alternative libs that ALSO trip the falsifiable clause: `github.com/rs/zerolog`, `go.uber.org/zap`. By extension: `sirupsen/logrus`, `golang/glog`, `k8s.io/klog`, `apex/log`, `hashicorp/go-hclog`, `inconshreveable/log15`, etc.

**Concrete counterexample.** A builder accidentally pulls in `go.uber.org/zap` (e.g., via a transitive dep through a future LoggerConfig field type, or via a copy-paste from a reference repo). All 6.x ACs pass green. §1.1.19 falsifiable fires the moment a QA reviewer or auditor runs the broader check.

**Severity: LOW** (not MED because (a) the SPEC text in §1.1.19's body is the broader contract, but the PLAN.md's narrow AC catches the most-likely accidental import — `charmbracelet/log` survives from the old tree; (b) `go.sum` enumerates all transitive deps so a missed import surfaces at any later `mage check` or at drop-close repo-wide `mage check`; (c) the §11.11 row 4 build-QA falsification pass on DROP_6 will catch the broader violation if it lands).

**Mitigation (LOW advisory roll to orchestrator).** Recommend adding to 6.3 A8 OR a new 6.3 A11 (and parallel additions on 6.2/6.4): a repo-wide `rg "(rs/zerolog|go.uber.org/zap|sirupsen/logrus|golang/glog|k8s.io/klog|apex/log|hashicorp/go-hclog|inconshreveable/log15)" next/` check returning 0, OR a `go list -m all | grep -E "(zerolog|zap|logrus|glog|klog|apex/log|hclog|log15)"` check on the rebuild module. The orchestrator decides whether this is a fix-in-plan absorption (R2) or a fix-in-build (tighten the build-QA AC in the agent's prompt).

---

### CE-3 (LOW advisory) — SPEC §2.9 setter-set ≠ planner §1 Evidence setter-set (factual mis-citation)

**Attack 1 sub-axis.** PLAN.md §1 Evidence summary (line 58) describes the old-tree port as a "10-method interface including setter methods (SetLevel, SetPrefix, SetReportTimestamp, SetReportCaller, SetTimeFormat, SetColorProfile, SetProcessLogStyles)" — that's 7 setters + 5 logs = 12, not 10.

Actual old-tree `internal/ports/logger.go` (Read-confirmed, lines 1-43): 5 setters (`SetLevel`, `SetReportTimestamp`, `SetReportCaller`, `SetTimeFormat`, `SetPrefix`) + 5 logs (`Debug`, `Info`, `Warn`, `Error`, `With`) = 10. **`SetColorProfile` and `SetProcessLogStyles` are NOT on the port — they live on the concrete `*Logger` struct in `internal/adapters/observability/logger/log.go`** (rg-confirmed on lines 110-119 of that file; the methods take `termenv.Profile` which is a Charm-/lipgloss-typed parameter that has no business on a hex port).

**Severity: LOW** (this is an evidence-summary factual nit, NOT a design defect — the rebuild correctly excludes BOTH the 5 actual port setters AND the 2 concrete-adapter setters from the rebuild Logger interface; `LoggerConfig`'s field set (Level, Output, AddSource, Component) doesn't depend on the misremembered setter list). The misattribution does not propagate into any droplet's AC or Decision.

**Mitigation (LOW advisory roll to orchestrator).** Recommend a one-line PLAN.md §1 Evidence fix at line 58: replace "10-method interface including setter methods (SetLevel, SetPrefix, SetReportTimestamp, SetReportCaller, SetTimeFormat, SetColorProfile, SetProcessLogStyles)" with "10-method interface including 5 setter methods (SetLevel, SetReportTimestamp, SetReportCaller, SetTimeFormat, SetPrefix). The concrete Charm-log-backed `*Logger` adapter additionally exposes `SetColorProfile` and `SetProcessLogStyles` (termenv-/lipgloss-typed; these are adapter-only, not port-level)." Routes via REFINEMENTS.md or fix-in-plan R2 absorption, orchestrator's call. Build behavior is unchanged either way.

---

### Attack 2 (REFUTED) — slog.Logger.With(args ...any) semantic equivalence

**Attack.** Planner claims port `With(keyvals ...any) Logger` maps to slog's `With(args ...any) *slog.Logger` "cleanly". But slog's `With` expects "key-value pairs (or `slog.Attr` values)". Edge cases: odd number of args, non-string keys, `slog.Attr` mix.

**Attempt.** stdlib slog (Go 1.21+) `slog.Logger.With(args ...any) *slog.Logger` behavior, verified from stdlib docs (Context7 resolved to wrappers only; stdlib `log/slog` not separately indexed there, so reasoning is from `go doc log/slog` knowledge):

- Odd-numbered args: a trailing key with no value triggers a logged `LevelError` event with a `!BADKEY` attribute (handler-dependent). Does NOT panic.
- Non-string keys: the same `!BADKEY` path fires.
- `slog.Attr` mix: any positional arg that IS a `slog.Attr` is treated as a pre-built attribute, NOT as a key half.

These semantics are inherited verbatim by the slog adapter's `With` because it directly forwards: `a.inner.With(keyvals...)`. The port's `With(keyvals ...any) Logger` contract returns "a new Logger with keyvals bound as default fields" — the SPEC §2.9 language is permissively compatible with slog's `args ...any` semantics (no contract is violated by slog's BADKEY-recovery).

**Verdict: REFUTED.** The mapping is semantically clean. The bracket cases are stdlib-defined behavior the port inherits and the port's SPEC text does not contradict. No counterexample landed.

---

### Attack 3 (REFUTED) — 6.2 / 6.3 parallelism unsafe

**Attack.** PLAN.md claims 6.2 (FakeLogger in `next/internal/ports/`) and 6.3 (slog adapter in `next/internal/adapters/log/slog/`) can run parallel after 6.1. 6.3's tests import `ports.Logger` and `ports.LoggerConfig`. If 6.2 modifies `logger.go`, parallelism is unsafe.

**Attempt.** PLAN.md 6.2 Scope (line 136) lists paths as `next/internal/ports/logger_fake.go` (new) and `next/internal/ports/logger_test.go` (new — "may extend existing `ports_test.go` pattern; must NOT replace it"). Both are ADD-only on new files; `logger.go` (the file 6.1 lands) is NOT in 6.2's paths. The `must NOT replace it` clause on `ports_test.go` defends against accidental overwrite of the DROP_5c.3 file.

Parallel sequence: 6.1 completes → ports package has `types.go` (from 5c.1) + `parser.go` (5c.2) + `lsp.go` (5c.2) + `parser_fake.go` (5c.3) + `lsp_fake.go` (5c.3) + `ports_test.go` (5c.3) + `logger.go` (6.1). 6.2 ADDS `logger_fake.go` + `logger_test.go`. 6.3 in `adapters/log/slog/` imports `ports` — sees `logger.go` from 6.1 already complete. 6.2's writes are independent files; 6.3's compile-resolution of `ports` package sees `logger.go`, doesn't need 6.2's `logger_fake.go`.

**Verdict: REFUTED.** Files are strictly additive and disjoint. No shared-file race. The atomic-file-write semantics of every builder means 6.3's `mage checkPkg internal/adapters/log/slog` resolves a self-consistent `ports` package state.

---

### Attack 4 (REFUTED) — 6.3 / 6.4 parallelism unsafe

**Attack.** Same shape as Attack 3: do 6.3 and 6.4 share any file?

**Attempt.** PLAN.md 6.3 paths (line 168-169): `next/internal/adapters/log/slog/adapter.go` (new), `next/internal/adapters/log/slog/adapter_test.go` (new). 6.4 paths (line 209-210): `next/internal/adapters/log/noop/adapter.go` (new), `next/internal/adapters/log/noop/adapter_test.go` (new). Different directories, different packages, no shared file.

**Verdict: REFUTED.** Disjoint packages. Fully parallel-safe.

---

### Attack 5 (REFUTED) — LoggerConfig struct vs functional-options

**Attack.** Old-tree port uses setter methods. SPEC §2.9 moves these to `LoggerConfig`. But could the rebuild use a functional-options pattern (`WithLevel(level)` etc.) instead of a struct? PLAN.md commits to struct.

**Attempt.** SPEC §2.9 line 224 verbatim: "LoggerConfig **struct** — carries construction-time settings (level, prefix/component label, caller reporting on/off, output writer)." The SPEC explicitly names "struct" (not "options pattern", not "Config interface"). A functional-options API on the adapter constructor would be a different API surface — `slog.New(WithLevel(slog.LevelDebug), WithOutput(os.Stderr))` — which contradicts SPEC §2.9's struct mandate. The planner's struct commitment matches SPEC.

**Verdict: REFUTED.** SPEC §2.9 is explicit on "struct". Planner aligns.

---

### Attack 6 (REFUTED) — 70% coverage gate feasibility on 6.2 FakeLogger

**Attack.** FakeLogger is configurable return values. Achieving 70% statement coverage requires exercising every method. Is one TestX enough? PLAN.md ACs should require multi-method exercise.

**Attempt.** PLAN.md 6.2 AC A4 mandates verification of all 4 log-level methods (Debug/Info/Warn/Error) producing FakeLogCalls with correct Level/Msg/Keyvals. AC A5 mandates verification of `With` and a follow-on call on the returned logger. So the ACs DO require exercise of all 5 FakeLogger methods. Each FakeLogger method body is ~1-3 statements (append a struct, return). Five methods × ~2 statements = ~10 statements total, of which all 10 are covered by the AC-mandated exercises. 100% method-level statement coverage; well above the 70% floor.

The package-wide coverage gate aggregates across the package: ports package post-6.2 has (from 5c.3) parser_fake.go + lsp_fake.go statements covered by ports_test.go, + (from 6.2) logger_fake.go statements covered by logger_test.go. As long as each fake's tests exercise its own methods, the aggregate stays ≥70%.

**Verdict: REFUTED.** AC A4 + A5 jointly enforce multi-method exercise. Coverage feasibility is structural.

---

### Attack 8 (REFUTED) — Compile-time assertion AC coverage

**Attack.** Adapter `Logger` interface satisfaction must be verified via compile-time assertion (`var _ ports.Logger = (*Adapter)(nil)`) in slog + noop + fake adapter ACs.

**Attempt.** PLAN.md ACs explicitly require this:

- 6.2 A2: `var _ Logger = (*FakeLogger)(nil)` in test file.
- 6.3 A3: `var _ ports.Logger = (*Adapter)(nil)` in test file.
- 6.4 A2: `var _ ports.Logger = (*Adapter)(nil)`.

All three adapter-class droplets pin the compile-time assertion. The 6.1 droplet itself declares the interface and has no implementation to assert against, so no assertion is needed (correctly).

**Verdict: REFUTED.** Pin is uniformly present.

---

### Attack 9 (PARTIAL refute, covered by CE-2) — repo-wide no-imports check

**Attack.** PLAN.md should have AC that NO file in `next/` imports `github.com/charmbracelet/log` or any old-tree adapter path — repo-wide, not just the slog adapter file.

**Attempt.** 6.3 A8: `rg "github.com/charmbracelet/log" next/` returns 0 — this is the repo-wide check. PLAN.md §"SPEC §1.1.19 falsifiability gate" (line 287-289) explicitly designates 6.3 as the canonical sentinel-hosting droplet for the repo-wide rg check.

For the OLD-TREE adapter path attack (`github.com/evanmschultz/hylla/internal/...`): no AC explicitly bans this. The rebuild's import path is `github.com/evanmschultz/hylla-next/...` (PLAN.md line 62, go.mod-confirmed). An accidental import of `github.com/evanmschultz/hylla/internal/adapters/observability/logger` would be valid Go (modules can cross-reference) but a structural violation of the rebuild-vs-old-tree separation.

**Verdict: PARTIAL refute on repo-wide charmbracelet check (present); covered by CE-2 on the broader §1.1.19 OR-clause; advisory on old-tree adapter path goes to orchestrator.**

**Mitigation (LOW advisory).** Recommend a 6.3 A11 (or expand A8): `rg "github.com/evanmschultz/hylla/internal/" next/` returns 0 matches. This sentinel guards against accidental cross-tree imports during the polyglot-foundation branch life. Same orchestrator routing as CE-2.

---

### Attack 10 (REFUTED) — deferred-handlers explicit non-creation

**Attack.** TUIHandler / file-rotating / MCP-capture are deferred per SPEC §2.9. Does any droplet AC explicitly verify these handlers are NOT created (no stub files, no empty types)? If silent, surface as gap.

**Attempt.** 6.3 AC A9 verbatim: "No handler files (TUIHandler, FileRotatingHandler, MCPCaptureHandler or similar) appear under `next/internal/adapters/log/` — verified by confirming only `slog/` and `noop/` subdirs exist post-build." This is a directory-shape assertion that catches both file-level and type-level stub creation (since both would require either a new directory or a new file inside `slog/`/`noop/`, and the latter would surface in 6.3/6.4 AC A1/A2 file paths).

**Verdict: REFUTED.** A9 is the explicit non-creation gate. PLAN.md Decision 6 (line 90-92) also explicitly states "ACs include a negative check: no handler files appear in `next/internal/adapters/log/` beyond the two adapter packages."

---

### Attack 11 (REFUTED) — DROP_5c partial-completion start gate

**Attack.** DROP_6 builder cannot start until DROP_5c completes. PLAN.md says "blocked by DROP_5 (specifically DROP_5c)". But what is the EXACT 5c completion criterion DROP_6 waits on? Could DROP_6 start after 5c.1 only (which lands `types.go`)? If yes, dispatch could parallelize aggressively.

**Attempt.** Read PLAN.md line 4: "blocked by DROP_5 (specifically DROP_5c — must be fully complete before any DROP_6 builder run; DROP_5c creates `next/internal/ports/` and establishes the flat-structure convention DROP_6 inherits)". The phrase "must be fully complete" pins the gate to ALL of DROP_5c, not just 5c.1.

Could DROP_6 start earlier? Technically 6.1 (`logger.go` adds Logger interface + LoggerConfig in `next/internal/ports/`) only needs the `ports` package to exist + the flat-structure convention to be declared. 5c.1 alone creates `next/internal/ports/types.go` which lands the package. So 6.1 COULD start after 5c.1 only.

But pulling 6.1 forward creates two race surfaces:
- 5c.2 lands `parser.go` + `lsp.go` while 6.1 is mid-write on `logger.go` (different files, but concurrent ports-package edits from two builders).
- 5c.3 lands `parser_fake.go` + `lsp_fake.go` + `ports_test.go` while 6.2/6.3/6.4 are queued — 6.2 specifically needs `ports_test.go` to exist (PLAN.md line 151 says "from DROP_5c") for the per-port test-file pattern.

So the planner's full-DROP_5c gate is conservatively-correct. Pulling 6.1 forward to start after 5c.1 only is feasible but introduces dual-builder concurrency on `next/internal/ports/`. The planner's choice prefers serialization safety over parallelization gain.

**Verdict: REFUTED.** The "fully complete" gate is conservative but correct. The planner's note acknowledges the convention-inheritance reason; the orchestrator could optionally relax the gate to "DROP_5c.1 done + flat-structure convention declared" if cycle time matters more than serialization safety, but that's an orchestrator-policy call, not a plan-QA falsification.

---

### Attack 12 (REFUTED) — `Logger` interface name collision

**Attack.** `ports.Logger` is a common Go interface name. Could collide with `log.Logger` (stdlib `log` package) or `slog.Logger` (stdlib `log/slog` package). Planner notes the slog adapter package needs to avoid stdlib shadowing (U2 in planner output). Is `ports.Logger` itself safe?

**Attempt.** Within the `ports` package, declaring `Logger` interface is the package-local name; nothing else in the package is named `Logger`. Outside the package, callers reference `ports.Logger` (qualified) — no collision with `log.Logger` or `slog.Logger` because all three are qualified by their package name. The risk Planner U2 calls out (slog adapter package name shadowing `log/slog` import) is correctly scoped to the adapter package, not the port. PLAN.md line 253-255 directly addresses U2: "package name does not shadow the stdlib `log/slog` import within the same file. Common pattern: `package slogadapter`."

**Verdict: REFUTED.** The interface name itself is safe under Go's qualified-import model. The only naming risk is the adapter package name, which the planner explicitly addresses.

---

### Attack TR-1 (REFUTED) — ports-package coverage path for 6.1

**Discovered during read pass.** 6.1 lands `logger.go` with `Logger` interface (zero statements) + `LoggerConfig` struct (zero statements; field declarations are not statements). Once 5c.3 completes, the ports package has `ports_test.go` covering parser_fake + lsp_fake. The coverageGate in `next/magefile.go` (line 174-263) excludes testless packages and applies the 70% floor to tested packages.

After 6.1 lands, the ports package is "tested" (has `ports_test.go`). Its statement count is unchanged by 6.1 (zero added statements). Coverage percentage is identical to post-5c.3. Gate passes trivially. 6.1 AC A7's wording ("gate is a no-op for testless additions") is technically imprecise — the gate is NOT a no-op (it runs and counts statements), but the result is a trivial pass because no statements were added. The wording could be tightened, but the logical outcome is correct.

**Verdict: REFUTED on substance.** Wording-only nit; not blocker-worthy. (No advisory needed.)

---

### Attack TR-2 (REFUTED) — single-test-file vs split

**Discovered during read pass.** 6.2 says new file is `logger_test.go` (separate file, not appended to `ports_test.go` from 5c.3). The note on line 151 explicitly defends the split: "follows the per-port test-file pattern". Go's test discovery handles any `*_test.go` file in the package, so the split is structurally fine. No race because 6.2 only writes new files and does NOT modify the 5c.3 `ports_test.go`.

**Verdict: REFUTED.** Split is intentional and safe.

---

### Cascade-vocabulary attacks

Per `qa-falsification-checker` skill's cascade-vocabulary attacks:

- **Droplet-with-children:** 6.1-6.4 are all leaf droplets. No children. PASS.
- **Segment path/package overlap without `blocked_by`:** 6.2 (`next/internal/ports/`) and 6.3 (`next/internal/adapters/log/slog/`) and 6.4 (`next/internal/adapters/log/noop/`) — disjoint packages, parallel-safe. 6.1 is blocked_by DROP_5c; 6.2/6.3/6.4 all blocked_by 6.1. No sibling shares paths OR packages with another sibling. PASS.
- **Empty-`blocked_by` confluence:** No confluence drops. PASS.
- **Confluence with partial upstream coverage:** N/A. PASS.
- **Role / structural_type contradictions:** N/A — DROP_6 is a single-level cascade with leaf droplets only. PASS.

### §4.4 global L1 plan-QA sweep

DROP_6 is not an L1 plan (it's L1 only in the sense that its parent is PLAN.md root, but it has no sub-plans). The §4.4 sweep applies to the 4-droplet decomposition:

1. **Blocker-graph acyclicity.** 6.1 → {6.2, 6.3, 6.4}. No cycle. PASS.
2. **Sibling-overlap-without-blockers.** Verified — see segment overlap attack. PASS.
3. **Leaf-acceptance-criteria-compose-into-L1-outcome.** The 4 droplets together produce: Logger interface (6.1) + FakeLogger (6.2) + slog adapter (6.3) + NoOp adapter (6.4). This composes into "DROP_6 Logger port shipped per SPEC §2.9 + §1.1.19" — the SPEC's named deliverables (port interface, default slog adapter, NoOp adapter, deferred handlers excluded) are all covered. PASS.
4. **Orphan-droplet check.** Every droplet has a parent (DROP_6) and an upstream (6.1 or DROP_5c). PASS.

### Shipped-but-not-wired attack family

DROP_6 is a "port shipped" drop, not a "behavior wired" drop. The downstream consumers (StoragePort, ingest, service layer) are future drops. There is no claim in DROP_6 that the Logger port is wired into a consumer; the deliverable is the port surface + adapters. No shipped-but-not-wired surface to attack.

---

## Verdict

**PASS** — no unmitigated HIGH/MED CEs.

- 1 MED CE (CE-1 FakeLogger.With semantics underspecified): accepted-with-mitigation as a builder-discretion AC tightening. Builder picks Impl A (isolated Calls) or Impl B (shared Calls) explicitly and documents in Godoc; chained-With merge semantics already pinned by Decision 7 prose. The orchestrator may route as a build-time tightening rather than re-opening the plan.
- 3 LOW advisory CEs (CE-2 broader §1.1.19 sentinel; CE-3 setter-set factual mis-citation; Attack-9 old-tree import sentinel): roll to orchestrator. None blocks DROP_6 from entering build. CE-2 and Attack-9 are AC-tightening recommendations; CE-3 is a one-line PLAN.md prose fix.

**No droplet decomposition change recommended.** 4-droplet, 3-package, 6.1 → {6.2 ∥ 6.3 ∥ 6.4} shape is correct.

---

## Hylla Feedback

N/A — Hylla MCP was unavailable per spawn-prompt override. All evidence gathering used `Read`, `Bash` (`rg` only, no `cat`/`grep`/`awk` due to env policy), and Context7 resolution. No fallback miss to record because the artifact was never queried.
