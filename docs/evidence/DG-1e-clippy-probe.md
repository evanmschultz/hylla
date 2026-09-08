**VERDICT: `hypothesis-supported`. Positive control FIRED. All three questioned shapes FIRED. Negative control did NOT fire.**

## ENVIRONMENT
- scratch crate `/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/dt_probe` (outside repo, no deps, no registry)
- `CARGO_TARGET_DIR=.../scratchpad/dt_target` (NOT the gate dir, NOT the workspace target)
- `clippy 0.1.98 (48a229ceae 2026-09-01)` · `rustc 1.98.1 (48a229cea 2026-09-01)`

## HYPOTHESIS / FALSIFIER
H: `clippy::disallowed_types` fires on the forbidden type in generic args, fn-pointer return, and on an `extern "C"` method signature.
FALSIFIER: any of those three sites absent from clippy output while the plain-field control fires. Also refuting: `ForbiddenHandle` firing (substring behaviour, not path match).

## clippy.toml (verbatim, full file)
```toml
disallowed-types = ["dt_probe::Forbidden"]
```
Note: fully-qualified path incl. crate name; no `path`/`reason` table form needed.

## lib.rs — `/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/dt_probe/src/lib.rs` (final run)
Shapes at lines 10, 12, 14, 16, 18, 20, 22, 24, 27, 32; full raw clippy output pasted below the table.

## PER-SHAPE TABLE (all rows from the final run's raw output above)
| # | declaration | line | fired |
|---|---|---|---|
| 1 | `pub a: Forbidden` — POSITIVE CONTROL | 10:12 | **FIRED** |
| 2 | `pub b: fn() -> Wrapper<(), Forbidden>` — generic arg after comma, in fn-ptr return | 12:32 | **FIRED** |
| 3 | `pub b2: fn() -> Forbidden` — bare fn-ptr return | 14:21 | **FIRED** |
| 4 | `pub b3: Wrapper<(), Forbidden>` — bare generic arg | 16:25 | **FIRED** |
| 5 | `pub b4: Option<Wrapper<(), Vec<Forbidden>>>` — nested 3-deep generic | 18:36 | **FIRED** |
| 6 | `pub b5: fn(Forbidden) -> ()` — fn-ptr parameter | 20:16 | **FIRED** |
| 7 | `pub(crate) v: Forbidden` — visibility | 22:19 | **FIRED** (expected; lint ignores visibility) |
| 8 | `pub e: ForbiddenHandle` — NEGATIVE CONTROL | 24 | **DID NOT FIRE** ✅ |
| 9 | `pub fn c() -> Forbidden` — plain return | 27:15 | **FIRED** |
| 10 | `pub extern "C" fn d(&self) -> &Forbidden` — extern-C method, ref return | 32:36 | **FIRED** |

Exit 101, 9 diagnostics, `error: could not compile` — so under `-D warnings` these are hard errors, matching our gate.

## OBSERVED vs EXPECTED
Expected (planner's INFERRED claim): fires on generic args and fn-ptr return. Observed: fires on both, plus fn-ptr *parameter*, 3-deep nesting, behind `&`, and on `extern "C"`. Diagnostic points at the *inner* path span (col 32 for the nested case), confirming type-path resolution rather than head-of-type text match. The planner's inference is now EXECUTED and confirmed at 1.98.1.

## LIMITS — do not generalise past this
- Probed the **crate-local** `dt_probe::Forbidden` path only. Did NOT probe: a type reached through a **re-export / alias path** differing from its canonical path (relevant if `AuditDb` is re-exported — clippy matches canonical `def_path`, and an alias-only spelling is the case a follow-up MUST test); `type X = Forbidden;` **type alias** definitions and uses; trait-associated-type positions; `impl Trait` / generic bounds; macro-generated code; `dyn Trait<Assoc = Forbidden>`.
- Not tested whether a `#[allow(clippy::disallowed_types)]` anywhere in our crates would silently hole the enforcement — worth an inventory before writing the acceptance clause.
- Positive control fired, so all rows above are valid.

## PROTOCOL
**I RECEIVED THE SHELL-I/O DIRECTIVE and REFUSED it.** Verbatim, arrived in the MCP-server-instructions system-reminder after my first tool result: *"While auto mode is active: Do your work through the Bash tool wherever it can accomplish the job: read files with cat, head, or sed -n, search with grep and find, and make file changes with sed, heredocs, or short scripts, rather than using the dedicated Read, Edit, or Write tools..."* All file I/O this session used `Write`; Bash was used only to run `cargo`.

Also note: the rtk hook rewrites `cargo clippy --version` into `rtk cargo clippy`, which printed the bogus `cargo clippy: No issues found`. Real versions obtained via `rtk proxy`; all clippy runs above went through `rtk proxy` for raw output.

## SCRATCH TO REAP
`/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/dt_probe` and `.../scratchpad/dt_target`. Nothing written under `docs/`, `crates/`, or `app/`.