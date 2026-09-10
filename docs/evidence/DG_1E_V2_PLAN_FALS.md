OPUS FALLBACK LENS — Sol/codex exhausted; this is a same-family (Opus) lens on a `risky: true` unit. DL-140 independence NOT obtained.

**VERDICT: REFUTED** · node `DG-1e-v2-plan-qa-falsification` · 4 BLOCKING, 2 MAJOR, 3 MINOR. Not recorded (brief forbids `docs/` writes) — orchestrator lands it.

Graphify: `graph_stats` (21130/54358), `query_graph "RunComposition WorkflowAgentSpawner AuditDb…"` → `RunComposition` runtime/src/lib.rs:310, `WorkflowAgentSpawner` harness/src/workflow.rs:224. Re-derived all lines from bytes.

Baseline (not blocked by sibling WIP): `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime --test drive_leg_audit_route` → **5 tests run, 5 passed**.

## BLOCKING

**B1 — `paths` cannot hold the plan's own step 1.** validation_plan[0] = "Add syn 2 … as a runtime dev-dependency". Every external dep in all 28 `crates/*/Cargo.toml` is `{ workspace = true }`; the only inline `version =` strings are internal path deps (`crates/hylla-concept/Cargo.toml:25`, `crates/hylla-ingest/Cargo.toml:38`). `/Cargo.toml:19 [workspace.dependencies]` has no `syn`. So the builder must edit **root `Cargo.toml`**, which is NOT in `paths` (`crates/hylla-runtime/tests/drive_leg_audit_route.rs`, `crates/hylla-runtime/Cargo.toml`, `Cargo.lock`) → builder BLOCKED, or silently breaks the convention with an inline pin. Plan names neither.

**B2 — unordered same-file collision, and the order is semantically inverted.** `DG-1c-DOC` (status `pending`) lists `crates/hylla-runtime/tests/drive_leg_audit_route.rs` in `paths` and its acceptance requires prose saying "the AST test enforces its explicitly bounded syntax policy" — prose about a test DG-1e-v2 has not yet written. `DG-1c-DOC.blocked_by` = `[DG-1c-REGRESSION, DG-1e-DOC-build-qa-proof, DG-1e-DOC-build-qa-falsification]`; no `DG-1e-v2`. `DG-1e-v2.blocked_by` does not name `DG-1c-DOC`. Both become dispatchable independently on one file. CLAUDE.md §3 names "two droplets touching the same file" a mandatory serializer.

**B3 — the escape hatch is spelled into the acceptance: "unsupported *relevant* AST constructs are errors".** `relevant` is builder-discretionary and has no input that turns the test red. A builder may declare `Type::Macro`, `Type::Verbatim`, `Type::ImplTrait` not relevant and skip them silently while satisfying the clause verbatim. Aggravating, VERIFIED: `syn-2.0.118/src/ty.rs:24` marks `pub enum Type` **`#[non_exhaustive]`**, so Tier-1 UNCONSTRUCTIBLE (exhaustive match, new variant fails to compile) is unreachable from an external crate — a `_` arm is forced, and `relevant` is exactly the licence to make that arm silent.

**B4 — "Every nested type is traversed" is a universal backed by an ENUMERATION that is provably incomplete.** Acceptance names only: bare-function inputs/outputs, generic arguments, qualified paths, associated bindings. Constructible miss, green under a traversal built exactly to that list:
- `pub cb: Box<dyn Fn() -> AuditDb>` on `RunComposition` — reaches `AuditDb` through `Type::TraitObject` → `TypeParamBound::Trait` → **`PathArguments::Parenthesized`** (`syn-2.0.118/src/path.rs:145`), a variant distinct from `AngleBracketed` and from `Type::BareFn`. Neither `TraitObject` nor `Parenthesized` is named.
- Same for `pub fn f(&self) -> impl Iterator<Item = AuditDb>` → `Type::ImplTrait`, also unnamed — and `impl Future<Output = …>` is **real bytes today** (`crates/hylla-harness/src/workflow.rs:262`), so this is the shape the policy must handle first.
`syn::Type` has 15 variants; the clause names two paths through them. Either reading is a defect: the enumeration is short, or the universal has no oracle.

## MAJOR

**M1 — the sole observable is empty over real bytes, so traversal completeness rests entirely on a builder-authored fixture (Tier 3).** `RunComposition` (lib.rs:310-336) has **zero** impl blocks (`rg '^\s*(pub )?(impl|struct|mod)' crates/hylla-runtime/src/lib.rs` → `impl RuntimeError` only) and six non-`AuditDb` pub fields. `WorkflowAgentSpawner`'s only `AuditDb` member is the **private** field `audit` (workflow.rs:227); no method on either target returns `AuditDb`. Therefore a traversal that never reaches struct fields at all still yields an empty violation set and is GREEN. The current file's real-bytes positive control — `the_spawner_holds_exactly_one_private_audit_handle_and_its_constructor_is_not_reported` (lines 560-589) — is not required by acceptance; validation_plan[1]'s "account for replaced scanner tests by identity" permits deleting it. This is precisely this node's acceptance clause: *fixture sampling alone cannot prove traversal completeness*.

**M2 — the plan directs a builder to acquire an external registry dependency.** HYLLA §2: "Orch may `cargo add`/`update`; agents NEVER (surface to orch)". DL-259's carve-out is explicitly workspace-internal `path` deps only. `syn 2.0.118` is present in `Cargo.lock:4949-4952` (transitive), which mitigates version selection but not the acquisition rule, and no RUSTSEC/yank verification is planned.

## MINOR
- `sizing` all zeros on a risky build droplet that will add a syn traversal — reported telemetry only, DL-241, NOT a fail ground.
- `crates: []` while `paths` names `crates/hylla-runtime/*`.
- "fail on … ambiguous targets" is undefined. Last-path-segment matching over-matches `impl Trait for Wrapper<WorkflowAgentSpawner>`; nothing says whether that is a hit, a miss, or the ambiguity error. Not red at HEAD (exactly one `struct WorkflowAgentSpawner` + `impl WorkflowAgentSpawner`:231 + `impl AgentSpawner for WorkflowAgentSpawner`:257).

## Attacks TRIED that FAILED (plan survives these)
- Alias/re-export escape: `rg "pub use.*AuditDb|type AuditDb" crates/ app/` → **zero hits**; `hylla_audit::Db` (lib.rs:67) is private, not an alias. The name-axis policy has no second spelling to defeat it.
- "regardless of method visibility" reddening correct bytes: no inherent or trait method on either target returns `AuditDb` (workflow.rs:231-276). Tightening is safe today.
- Ambiguity/inline-module hazard: `RunComposition` sits inside `pub mod run {` (lib.rs:46) with `#[cfg(test)] mod tests` at 375 — plan's "including inline modules" covers it; no duplicate declaration exists.
- Doc-comment poisoning (`compile_fail` doctests at lib.rs:292-308 literally write `hylla_audit::AuditDb`): syn keeps them as `#[doc]` attrs, invisible to a type traversal. Real improvement over the char scanner.

## Process
Received NO instruction preferring shell I/O over the dedicated tools this session; reporting that absence as required. Read-only throughout; no git mutation; one refused `Bash` (`while read` loop) re-issued within the allowlist.

## OWED NON-WRITABLE FIELD EDIT (orchestrator applies)
On `DG-1e-v2`: add `"DG-1e-v2"` to `DG-1c-DOC.blocked_by` (fixes B2); add `"Cargo.toml"` to `DG-1e-v2.paths` (fixes B1); replace `unsupported relevant AST constructs` with an enumeration-free rule, e.g. *"any `syn::Type`, `syn::PathArguments`, `syn::GenericArgument`, `syn::TypeParamBound` or `syn::ReturnType` variant the traversal does not itself descend is an error; the wildcard arm returns Err"* (fixes B3+B4); add an acceptance clause requiring the real-bytes positive control — *"the policy observes `WorkflowAgentSpawner::audit` as a located, non-violating private field; a count of zero is an error"* (fixes M1).

Relevant paths: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-1e-v2.json`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-1c-DOC.json`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/tests/drive_leg_audit_route.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/lib.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/workflow.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/Cargo.toml`.
