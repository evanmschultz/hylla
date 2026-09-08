VERDICT: 3 droplets cut — `DG-1f` (A) → `DG-1g` (B) → `DG-1h` (C), strict serial chain. No shell-I/O-preference directive was delivered to me this session; reporting its absence as required. Nothing written; no cargo run.

---

## FIRST: the number you flagged. The assessment's "about six" is RIGHT for `src/` and WRONG for the gate.

Re-derived by reading every `AuditDb` line. The gate runs `cargo clippy --all-targets`, so test targets count.

| file | `AuditDb` lines | TYPE positions (lint fires) | rustdoc/doctest/string (no allow) | `AuditDb::open` expression paths (UNSETTLED) |
|---|---|---|---|---|
| `crates/hylla-runtime/src/lib.rs` | 10 | **3** — `:51` use, `:172` param, `:195` field | 7 (`:243,253,254,263,269,277,319`) | 0 |
| `crates/hylla-runtime/src/admission.rs` | 11 | **7** — `:11` use, `:98` param, `:243` param, `:302` use (`cfg(test)`), `:306` ret, `:315` ret, `:367` param | 1 (`:42`) | 3 (`:309,316,1607`) |
| `crates/hylla-runtime/tests/production_compose.rs` | 8 | **3** — `:25` use, `:175` param, `:219` ret | 2 (`:7,352-354`) | 4 (`:231,243,365,744`) |
| `crates/hylla-runtime/tests/drive_leg_audit_route.rs` | 12 | **0** — `:605-625` are inside the `FIXTURE` `r#"…"#` const (`:602`), rest is `//!`/`///` | 12 | 0 |

**Certain: 13. Up to 20** if `disallowed_types`' `check_path` arm also fires on `AuditDb::open` — I did not settle that and it is not settleable by reading; the command that settles it is B's positive control below. Clippy does **not** lint doctests, which is why the six rustdoc/doctest mentions in `lib.rs` are free.

**Where "six" came from:** it is exactly the `src/`-only, non-`cfg(test)` count (`lib.rs:51,172,195` + `admission.rs:11,98,243`). It silently assumed `-p hylla-runtime` rather than `--all-targets --all-features --workspace`, which is what `.github/workflows/ci.yml:100` and `xtask ci` actually run.

**What that does to option B's cost.** Mention count is 13-20, but *attribute placements* are fewer, because one attribute covers an item: **8 minimum — 3 narrow in `lib.rs`, 3 narrow + 1 on `mod tests` in `admission.rs`, 1 file-level `#![allow]` in `production_compose.rs`.` Two of those eight (`mod tests`, the file-level one) are **broad holes**. So the enumerating-defect charge lands *softer* than the raw number suggests but does not go away:

- The 3 `src/` production allows **are** an allowlist, and a 4th is how a future author reopens the hole. It is at least **visible in the diff**, which the recogniser's holes were not.
- The 2 broad allows sit in **test targets only**. The property is about the production surface, so they do not weaken `src/` enforcement — but they must be enumerated with a why-comment and stated as residual, not left implicit.
- **This is a real residual and I am not planning around it:** nothing reddens when someone adds a 4th `src/` allow. A guard against allow-widening is a candidate successor droplet (a scan for `#![allow(clippy::disallowed_types)]` at crate/module scope under `crates/hylla-runtime/src/`). I did **not** cut it — it is a second oracle, and it would be another hand-rolled source recogniser of the exact class just refuted. **Your call.**

**Grounded config-lookup fact (Context7, `clippy_config/src/conf.rs` + `book/src/configuration.md`):** lookup starts at `CLIPPY_CONF_DIR`, else `CARGO_MANIFEST_DIR`, else `.`, then walks **up**; **first match wins, no merging**. So `crates/hylla-runtime/clippy.toml` binds `hylla-runtime` only; siblings walk to the workspace root and find nothing (verified: no `clippy.toml` or `.clippy.toml` anywhere in the repo). `crates/hylla-runtime/Cargo.toml:57-58` is `[lints] workspace = true`, and `Cargo.toml:90-92` sets no level for `disallowed_types` — it is warn-by-default and inert until configured, becoming an error under `-D warnings`. **`AuditDb` is declared directly at `crates/hylla-audit/src/lib.rs:88`, not re-exported**, so `hylla_audit::AuditDb` IS the canonical path and the probe's stated re-export limit does not bite here.

**Crate split, one line:** A+B **defer** it, they do not obviate it — both are crate-internal conventions the crate can undo (add an accessor to `ResolvedSpawner`; add a 4th `#[allow]`), whereas unnameability makes the member fail to compile. Only the split is UNCONSTRUCTIBLE.

**One thing A costs that the assessment did not name:** `ResolvedSpawner` is a NEW type the DG-1e recogniser does not scan (it locates `RunComposition` and `WorkflowAgentSpawner` only), so A alone *narrows* tier-2 coverage. B closes that gap, since the lint forbids the `AuditDb` token anywhere in `hylla-runtime` including on `ResolvedSpawner`. That is the substantive reason B must follow A rather than run beside it.

---

## SCHEDULING (mine to own)

All three validate on `cargo … -p hylla-runtime`. **Not disjoint — strict serial chain, and all three edit `crates/hylla-runtime/src/lib.rs`.** Transitive closure: `-p hylla-runtime` builds `hylla-harness`, `hylla-audit`, `hylla-workflow`, `hylla-settings`, `hylla-config`; `-p hylla-cli` builds `hylla-runtime` (`crates/hylla-cli/Cargo.toml:40`). **Do not co-schedule any of these three with a builder mutating those five crates, nor with any droplet validating `-p hylla-cli` or `--workspace`.** `app/src-tauri` takes no `hylla-runtime` edge (verified), so no `--manifest-path app/src-tauri` obligation.

---

# DROPLET 1 — `DG-1f`

**id** `DG-1f`
**parent** `DG` · **cascade** `38-2026-09-08-dogfood-assembly`
**structural_type** `droplet` · **kind** `build` · **lens** `null` · **risky** `false` · **multiplicity** 1
**require_children_complete** `false` · **target_id** `null` · **qa_phase** `null` · **status** `pending`

**title**
`An opaque ResolvedSpawner deletes the harness half of the drive-leg audit property by privacy`

**objective**
The drive leg reaches `WorkflowAgentSpawner` in full: `resolve_spawner` returns it bare (`lib.rs:220-222`) and `RunComposition.spawner` is `pub` (`lib.rs:284`), so every member of the spawner — including the `pub extern "C" fn … -> &AuditDb` a lens ADDED, COMPILED, and watched the DG-1e recogniser drop — is reachable from another crate through the composition. Wrap it: `pub struct ResolvedSpawner(WorkflowAgentSpawner);` in `hylla_runtime::run`, single PRIVATE tuple field, no accessor, no `Deref`, no `AsRef`, no public trait impl yielding the inner. `resolve_spawner` returns `ResolvedSpawner`; `run_admitted` unwraps in-crate at `lib.rs:334`. **WHY THIS IS STRONGER THAN THE LOCKS IT SITS BESIDE:** a single-field tuple struct has an EXHAUSTIVE member namespace — `{0}` — so a `compile_fail` on `.0` is not a sample of the spellings, it is the whole population, and the rename axis that defeated the DG-1e locks does not exist for it. **THE RECOVERY LEG MUST SURVIVE.** `WorkflowAgentSpawner::recover` (`crates/hylla-harness/src/workflow.rs:252`) is the startup crash-recovery contract HYLLA §1 makes REQUIRED; hiding the inner spawner without re-exposing it DELETES a required capability. `ResolvedSpawner` delegates `recover`, and `RecoveryReport` (`crates/hylla-harness/src/promote.rs:83-89`) carries no `AuditDb`, so the delegate yields no route. **KNOWN AND ACCEPTED COST, stated not hidden:** `ResolvedSpawner` is a type the DG-1e recogniser does not scan, so this droplet narrows tier-2 coverage until DG-1g's lint covers the whole crate.

**paths**
- `crates/hylla-runtime/src/lib.rs`

**crates** `hylla-runtime`

**blocked_by** `["DG-1e"]`

**acceptance**
1. **ORACLE** — from OUTSIDE the crate, `ResolvedSpawner` yields nothing of the spawner it holds, over its EXHAUSTIVE member namespace rather than a sample. A `compile_fail` doctest naming `s.0` on a `ResolvedSpawner` fails to compile; a single-field tuple struct has exactly one member spelling, so this is a total check over the field axis rather than the name-pinned sample DG-1e refuted. Paired with a PLAIN doctest naming `hylla_runtime::run::ResolvedSpawner` in a signature, so the `compile_fail` cannot pass merely because a path is wrong.
2. **GUARD, can only say NO** — the type declares NO accessor for the inner spawner and NO impl that yields it: no inherent method returning `WorkflowAgentSpawner` or a reference to one, no `Deref`, no `DerefMut`, no `AsRef`, no `Into`/`From` in that direction, no public tuple field. Asserted against real bytes by the existing `drive_leg_audit_route.rs` predicate machinery being pointed at `ResolvedSpawner` as a third located type — reusing the shipped locate-or-fail path, no new parser.
3. **GUARD** — the REQUIRED recovery contract still reaches a caller: a plain doctest naming `hylla_runtime::run::ResolvedSpawner::recover` compiles, and the delegate's return type mentions no `AuditDb`. A wrapper that closes the property by deleting a capability is refused here.
4. **GUARD, nothing traded away** — `crates/hylla-runtime/tests/production_compose.rs` compiles and passes **UNCHANGED**: `resolve_spawner`'s result is bound at `:181` and moved into the struct-literal field at `:192`, both position-independent of the concrete type, so the newtype is source-compatible at that site. If any edit there proves necessary, the droplet returns BLOCKED rather than widening its `paths` — that file is DG-1d's.
5. **GUARD** — both existing `compile_fail` locks (`lib.rs:269-271`, `lib.rs:276-279`) and the plain control (`lib.rs:263`) still pass, and the crate nextest count is unchanged. `composition.spawner.audit` remains a compile error for a NEW reason — the inner type is unreachable rather than the field being private — and that reason is stated where the lock lives.
6. **GUARD — the coverage loss is DECLARED, not discovered.** The rustdoc on `ResolvedSpawner` states that until the crate-wide type denial lands, this newtype's own members are covered only by clause 2's scan, and names `DG-1g` as what generalises it. A narrowing whose new blind spot is undocumented is the unlocked-hardening shape.

**context_blocks**
| ref | anchor_state | anchor_text | kind | importance | label |
|---|---|---|---|---|---|
| `crates/hylla-runtime/src/lib.rs:220` | existing | `pub async fn resolve_spawner(` | code | critical | the producer whose return type becomes the newtype |
| `crates/hylla-runtime/src/lib.rs:222` | existing | `) -> Result<WorkflowAgentSpawner, RuntimeError> {` | code | critical | the exact signature edited |
| `crates/hylla-runtime/src/lib.rs:284` | existing | `pub spawner: WorkflowAgentSpawner,` | code | critical | the public field that today re-exports every spawner member through the composition |
| `crates/hylla-runtime/src/lib.rs:334` | existing | `composition.spawner,` | code | high | the in-crate consumer; becomes `composition.spawner.0` — `Engine<S: AgentSpawner>` (`crates/hylla-workflow/src/engine.rs:651,659,663`) takes the inner by value |
| `crates/hylla-runtime/src/lib.rs:278` | existing | `composition.spawner.audit` | code | critical | lock 2. Must stay `compile_fail` for the new reason |
| `crates/hylla-runtime/src/lib.rs:263` | existing | `fn nameable(_: &hylla_runtime::run::RunComposition` | code | high | the plain-control pattern clause 1 copies for `ResolvedSpawner` |
| `crates/hylla-harness/src/workflow.rs:252` | existing | `pub async fn recover(&self)` | code | critical | the REQUIRED crash-recovery leg clause 3 forbids deleting |
| `crates/hylla-harness/src/promote.rs:83` | existing | `pub struct RecoveryReport {` | code | high | its return carries no `AuditDb`, so the delegate opens no route |
| `crates/hylla-runtime/tests/production_compose.rs:181` | existing | `let spawner = resolve_spawner(SpawnerComposition {` | code | high | clause 4's subject: binding is type-agnostic |
| `crates/hylla-runtime/tests/production_compose.rs:192` | existing | `spawner,` | code | high | field-init shorthand, also type-agnostic |
| `crates/hylla-runtime/tests/drive_leg_audit_route.rs:36` | existing | `const SPAWNER: &str = "WorkflowAgentSpawner";` | code | high | the located-type table clause 2 extends with a third entry |

**sizing** `prod_symbols: 2` (`ResolvedSpawner`, `ResolvedSpawner::recover`) · `prod_loc: 40` · `test_loc: 25` · `prod_files: 1`

**validation_plan**
1. `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime` — unfiltered, a guard asserts a whole-crate count.
2. `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime` — REQUIRED and SEPARATE: nextest never runs a `compile_fail` lock, and clause 1's entire oracle is one. Capture the plain/`compile_fail` split BEFORE the first edit.
3. `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-runtime --all-targets -- -D warnings`.
4. **FALSIFIER 1 (clause 1, the whole point).** MUTATION: change the tuple field to `pub` — `pub struct ResolvedSpawner(pub WorkflowAgentSpawner);`. Compiles; every other site is unaffected because in-crate `.0` access is unchanged. MUST TURN RED: the `compile_fail` doctest on `s.0`, which now compiles and so FAILS as a `compile_fail`. MUST STAY GREEN: the plain nameability doctest, both existing locks, clause 3's `recover` doctest, and the whole nextest run — that green is what makes the red attributable to privacy rather than to a build break. REVERT; `git diff --exit-code crates/hylla-runtime`.
5. **FALSIFIER 2 (clause 2, a DIFFERENT mutation on a DIFFERENT axis).** MUTATION: leave the field private and add `impl ResolvedSpawner { pub fn inner(&self) -> &WorkflowAgentSpawner { &self.0 } }`. STATE LEFT: field privacy intact, an accessor route open. MUST TURN RED: clause 2's scan of `ResolvedSpawner`, naming `inner`. MUST STAY GREEN: falsifier 1's `compile_fail` lock — a `.0` lock cannot see a method, which is exactly why clause 2 is not redundant with clause 1. REVERT.
6. **FALSIFIER 3 (clause 3, capability-deletion control).** MUTATION: delete the `recover` delegate. MUST TURN RED: the plain doctest naming `ResolvedSpawner::recover` fails to compile, so the doctest tier reddens. MUST STAY GREEN: nextest and both existing locks. REASON THE RED IS REACHABLE BY THIS CLAUSE'S OWN INSTRUMENT: the doctest is compiled as an external crate against the real public API, so an absent public method is a compile error there and nowhere else. REVERT.
7. **NOT INDEPENDENTLY FALSIFIABLE, stated rather than faked:** clause 4 is a no-edit assertion about a file this droplet does not own. Its failure mode is a compile error in `production_compose.rs`, which surfaces in step 1 as a build break, not as a distinguishable red. It earns its place by forcing a BLOCKED return instead of a silent `paths` widening.
8. No new dependency. `WorkflowAgentSpawner` is already imported at `crates/hylla-runtime/src/lib.rs:53`; no manifest edit.

**unknowns**
- Whether `Engine::new` accepts `composition.spawner.0` without a turbofish at the call site. `Engine<S: AgentSpawner + 'static>` is generic and the argument is by value, so inference should bind `S = WorkflowAgentSpawner` as it does today. Settled by step 1; if it does not, an explicit `Engine::<WorkflowAgentSpawner>::new` is in scope for this droplet.

**residuals (stated, not planned around)**
- A caller that constructs `hylla_harness::WorkflowAgentSpawner::new` itself still holds full access — but that caller supplied the `AuditDb`, so this is outside the drive-leg property. Unchanged by this droplet.
- `ResolvedSpawner`'s own members are covered only by clause 2's syntax scan, which inherits every DG-1e recogniser limit (`extern` qualifier dropped at `drive_leg_audit_route.rs:399`; depth-counter truncation at `:419-437`). DG-1g is what generalises past them.

---

# DROPLET 2 — `DG-1g`

**id** `DG-1g`
**parent** `DG` · **structural_type** `droplet` · **kind** `build` · **lens** `null` · **risky** `false` · **multiplicity** 1
**require_children_complete** `false` · **target_id** `null` · **qa_phase** `null` · **status** `pending`

**title**
`clippy::disallowed_types makes the merge gate refuse an AuditDb type mention in the drive-leg crate`

**objective**
The DG-1e recogniser was REFUTED by three EXECUTED findings — a generic argument after a comma inside a fn-pointer return silently hidden by the depth counter (`drive_leg_audit_route.rs:419-437`), a `pub extern "C"` method dropped entirely because `extern` is absent from the qualifier list (`:399`), and trait-impl reachability asserted without checking the trait's own visibility (`:443`). A probe settled the replacement by EXECUTION at `clippy 0.1.98`: `clippy::disallowed_types` FIRED on the plain field (positive control), on a generic argument after a comma inside a fn-pointer return, on a bare fn-pointer return, on a bare generic argument, on a THREE-DEEP nested generic, on a fn-pointer PARAMETER, on a `pub(crate)` field, on a plain return, and on `pub extern "C" fn d(&self) -> &Forbidden`. It did NOT fire on `ForbiddenHandle`, and the diagnostic points at the INNER path span — so it RESOLVES TYPE PATHS rather than matching head-of-type text. Exit 101 under `-D warnings`. Configure it for `hylla-runtime` and let the gate enforce the property. **PLACEMENT IS THE LOAD-BEARING DECISION AND IT IS `crates/hylla-runtime/clippy.toml`, NOT THE WORKSPACE ROOT.** Clippy walks up from `CARGO_MANIFEST_DIR` and takes the FIRST match with NO merging, so a crate-local file binds this crate alone; at the root it would fire in `hylla-audit`, `hylla-harness` and every consumer. **THE ORACLE IS THAT THE LINT FIRES.** A config that exists and denies nothing is the unlocked-hardening shape, so the positive control runs BEFORE the allows land and its diagnostic count is recorded verbatim.

**paths**
- `crates/hylla-runtime/clippy.toml` (new)
- `crates/hylla-runtime/src/lib.rs`
- `crates/hylla-runtime/src/admission.rs`
- `crates/hylla-runtime/tests/production_compose.rs`

**crates** `hylla-runtime`

**blocked_by** `["DG-1f"]` — same file (`src/lib.rs`), same validation command; and DG-1f mints `ResolvedSpawner`, which this droplet's denial must cover.

**acceptance**
1. **ORACLE** — with `crates/hylla-runtime/clippy.toml` declaring `disallowed-types = ["hylla_audit::AuditDb"]`, `cargo clippy -p hylla-runtime --all-targets -- -D warnings` exits NON-ZERO and names the offending span whenever a member is added to `RunComposition`, `ResolvedSpawner`, or any other item in this crate whose declared or returned type resolves to `hylla_audit::AuditDb` — **under any member name, in any generic-argument position at any nesting depth, behind a reference, through a fn-pointer return, and on a method carrying any qualifier including `extern "C"`.** RANGE BASIS, not a sample: the lint resolves the type's `def_id` rather than recognising text, executed across nine shapes by the probe at `clippy 0.1.98`; `hylla_audit::AuditDb` is the canonical path (`crates/hylla-audit/src/lib.rs:88`, no re-export, no alias in `crates/`), so there is no second spelling to enumerate. **STATED COVERAGE LIMIT:** the denial is by TYPE NAME within ONE crate. It does not see a route through an opaque wrapper declared elsewhere, a `Deref`/`AsRef` impl, a macro-expanded member whose path the lint still resolves being IN scope but untested here, or any member of any other crate.
2. **GUARD, positive control ON THE CONFIG, run before any allow lands** — with the config in place and ZERO `#[allow]` attributes added, that command reports **at least 13** `clippy::disallowed_types` diagnostics naming `hylla_audit::AuditDb`, and the count and file breakdown are recorded VERBATIM in the outcome. This is what proves the configured path spelling RESOLVES; a typo'd path yields zero diagnostics, which is byte-identical to a config that denies nothing.
3. **GUARD** — after the allows land, `cargo clippy -p hylla-runtime --all-targets --all-features -- -D warnings` exits 0 on unmodified bytes. A denial so broad it reddens correct code is not enforcement, it is an outage.
4. **GUARD, allow PLACEMENT** — no `#![allow(clippy::disallowed_types)]` at the crate root of `hylla-runtime`, and no such allow on a `mod` item inside `src/`. Every `src/` allow sits on the NARROWEST item that needs it — the `use` item, the individual `fn`, the individual struct FIELD — each carrying a why-comment stating what legitimately holds the handle there. The two broad allows are confined to TEST targets and are ENUMERATED in the rustdoc, because they are holes and an unstated hole is the defect this crate keeps hitting.
5. **GUARD, scope control** — `cargo clippy -p hylla-harness --all-targets -- -D warnings` and `cargo clippy -p hylla-audit --all-targets -- -D warnings` both exit 0, proving the config is crate-scoped and did not leak up. `hylla-harness` names `AuditDb` at `crates/hylla-harness/src/workflow.rs:227` among others, so a leak is loudly observable rather than theoretical.
6. **GUARD — the strictly-stronger claim is MEASURED, not argued.** Under falsifiers 1 and 2 the DG-1e recogniser tests in `crates/hylla-runtime/tests/drive_leg_audit_route.rs` stay GREEN while clippy goes RED. That green is the evidence that this instrument reaches the two shapes the recogniser was refuted on; asserting it without the paired green would be asserting responsiveness, not derivation.

**context_blocks**
| ref | anchor_state | anchor_text | kind | importance | label |
|---|---|---|---|---|---|
| `crates/hylla-audit/src/lib.rs:88` | existing | `pub struct AuditDb {` | code | critical | canonical path is `hylla_audit::AuditDb` — declared in the crate root, no re-export, so the probe's alias limit does not bite |
| `crates/hylla-runtime/Cargo.toml:24` | existing | `hylla-audit = { path = "../hylla-audit" }` | code | high | the edge that makes the type nameable crate-wide; module privacy cannot substitute |
| `crates/hylla-runtime/Cargo.toml:57` | existing | `[lints]` | code | high | `workspace = true` at `:58`; `Cargo.toml:90-92` sets no level for `disallowed_types`, so warn-by-default + `-D warnings` = error |
| `crates/hylla-runtime/src/lib.rs:51` | existing | `use hylla_audit::{AdmissionRecord, AuditDb};` | code | critical | allow site 1 of 3 in `lib.rs` |
| `crates/hylla-runtime/src/lib.rs:172` | existing | `audit: &AuditDb,` | code | critical | allow site 2 — `admit_run`'s parameter; a PARAMETER, legitimately not a yield |
| `crates/hylla-runtime/src/lib.rs:195` | existing | `pub audit: AuditDb,` | code | critical | allow site 3 — `SpawnerComposition`'s field, where the capability legitimately enters |
| `crates/hylla-runtime/src/admission.rs:11` | existing | `use hylla_audit::{AdmissionLineage, AdmissionRecord, AuditDb, AuditError};` | code | critical | allow site 4 |
| `crates/hylla-runtime/src/admission.rs:98` | existing | `audit: &AuditDb,` | code | critical | allow site 5 |
| `crates/hylla-runtime/src/admission.rs:243` | existing | `audit: &AuditDb,` | code | critical | allow site 6 — the six `src/` sites the assessment counted |
| `crates/hylla-runtime/src/admission.rs:302` | existing | `use hylla_audit::{AdmissionLineage, AdmissionRecord, AuditDb};` | code | high | head of the `cfg(test)` block — the first BROAD allow, and clause 4 confines it here |
| `crates/hylla-runtime/tests/production_compose.rs:25` | existing | `use hylla_audit::{AuditDb, RunMeta};` | code | high | the second BROAD allow, file-scoped; the seven mentions in this file are the `--all-targets` burden the "six" figure omitted |
| `crates/hylla-runtime/tests/drive_leg_audit_route.rs:399` | existing | `"async" \| "unsafe" \| "const" \| "default"` | code | critical | the qualifier list with no `extern` — the executed under-report clause 1 supersedes |
| `crates/hylla-runtime/tests/drive_leg_audit_route.rs:435` | existing | `yields = c[start..m].iter().collect::<String>().trim().to_owned();` | code | critical | the depth-counter truncation that hides a token after a comma in generic args |
| `.github/workflows/ci.yml:100` | existing | `cargo clippy --all-targets --all-features --workspace -- -D warnings` | doc | critical | why `--all-targets` decides the allow burden, and why this is gate-enforced rather than advisory |

**sizing** `prod_symbols: 0` · `prod_loc: 14` (config + 6 narrow allows with why-comments + rustdoc enumerating the two broad ones) · `test_loc: 6` (two broad allows with why-comments) · `prod_files: 3`

**validation_plan**
1. **ORDER IS PART OF THE WORK.** Land `clippy.toml` FIRST and run `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-runtime --all-targets -- -D warnings` with NO allows. Record the diagnostic count and per-file breakdown verbatim (clause 2). Only then add allows. Reversing the order makes clause 2 unobservable forever.
2. `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-runtime --all-targets --all-features -- -D warnings` → exit 0 (clause 3).
3. `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-harness --all-targets -- -D warnings` and `… -p hylla-audit …` → exit 0 (clause 5).
4. `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime` and `… cargo test --doc -p hylla-runtime` — a `#[allow]` on a field or `use` cannot change behaviour, so both counts are unchanged from DG-1f's close.
5. **FALSIFIER 1 (clause 1 + clause 6, the Q1 shape the recogniser HID).** MUTATION: add `pub ledger: fn() -> Result<(), hylla_audit::AuditDb>,` to `RunComposition` at `crates/hylla-runtime/src/lib.rs:281-307`, and initialize it at `crates/hylla-runtime/tests/production_compose.rs:191-198`. **THE MUTATION MUST COMPILE:** that struct literal is exhaustive, so an added field without an initializer is a build break BEFORE clippy's diagnostic, and the red would be collateral. A fn-pointer field initializes with a closure-free `|| unimplemented!()` cast or a named `fn` item. MUST TURN RED: clause 1 — `cargo clippy -p hylla-runtime --all-targets -- -D warnings` exits non-zero naming `hylla_audit::AuditDb` at the inner path span. REASON THE RED IS REACHABLE BY THIS CLAUSE'S OWN INSTRUMENT: the probe FIRED on exactly this shape (generic argument after a comma inside a fn-pointer return, row 2), and the lint resolves the path rather than scanning text, so no depth counter exists to fool. MUST STAY GREEN: `cargo nextest run -p hylla-runtime`, including every `drive_leg_audit_route.rs` test — that green IS clause 6. REVERT both files; `git diff --exit-code crates/hylla-runtime`.
6. **FALSIFIER 2 (clause 1 + clause 6, the Q2 shape the recogniser DROPPED — a DIFFERENT mutation on a DIFFERENT axis).** MUTATION: leave every field alone and add `impl RunComposition { pub extern "C" fn ledger(&self) -> &hylla_audit::AuditDb { unimplemented!() } }` in `src/lib.rs`. Compiles (`unimplemented!()` is `!`), and the struct body is untouched so no initializer breaks. MUST TURN RED: clause 1, on the return-type span. REASON THE RED IS REACHABLE: probe row 10 fired on `pub extern "C" fn d(&self) -> &Forbidden`; the ABI string is invisible to the lint because it lints the TYPE, not the qualifier grammar. MUST STAY GREEN: all of `drive_leg_audit_route.rs` — `extern` is absent from its qualifier list at `:399`, so it skips the item entirely. That paired green is the executed evidence for clause 6 on the second axis. REVERT.
7. **FALSIFIER 3 (clause 2, config-is-live control).** MUTATION: with falsifier 1's field STILL IN PLACE, delete the `disallowed-types` line from `crates/hylla-runtime/clippy.toml`. MUST TURN GREEN: clippy exits 0. This runs in the opposite direction on purpose — it proves falsifier 1's red came FROM THE CONFIG and not from an unrelated lint or a build break. REVERT both.
8. **FALSIFIER 4 (clause 5, placement control).** MUTATION: move `clippy.toml` from `crates/hylla-runtime/` to the workspace root, unchanged. MUST TURN RED: `cargo clippy -p hylla-harness --all-targets -- -D warnings`, which names `AuditDb` at `crates/hylla-harness/src/workflow.rs:227,238,284` among others. This proves the placement decision is load-bearing and that first-match-wins ancestor lookup behaves as the clippy config source documents. REVERT.
9. **FALSIFIER 5 (clause 4, allow-breadth control).** MUTATION: replace the three narrow `src/lib.rs` allows with one `#[allow(clippy::disallowed_types)]` on `pub mod run` at `crates/hylla-runtime/src/lib.rs:46`, then apply falsifier 1's field. MUST TURN GREEN: clippy exits 0 with a public `AuditDb`-yielding field present. This is the enumerating defect made visible — a module-scoped allow silently converts the whole guard into nothing. REVERT. **NOTE HONESTLY: nothing in the standing suite reddens on this mutation; clause 4 is enforced by review of the landed diff, not by a test.** That gap is the residual below.
10. No new dependency. `clippy.toml` is a config file, not a manifest edit, and adds no crate edge.

**unknowns**
- Whether `disallowed_types` also fires on EXPRESSION paths such as `AuditDb::open(...)` (7 candidate sites: `admission.rs:309,316,1607`; `production_compose.rs:231,243,365,744`). This changes the certain count of 13 to as many as 20 but changes NO acceptance clause — the two broad test allows cover every one of them either way. **Settled by step 1's recorded output; do not resolve it by reading.**

**residuals (stated, not planned around)**
- **The allow list IS an enumeration and nothing reddens when it grows.** A future author adding a 4th `src/` allow reopens the hole; the only control is that the allow is visible in the diff. Falsifier 9 measures the failure but no standing test catches it. A guard against allow-widening is a candidate successor droplet and is deliberately NOT cut here — it would be a second oracle, and it would be another hand-rolled source recogniser of exactly the class DG-1e was refuted on.
- The denial is by type NAME within ONE crate. An opaque wrapper declared in another crate, a `Deref` impl, or a route through a third crate are outside it. Only unnameability — the `hylla-audit-model` crate split — makes those unconstructible, and that is a developer fork, not a droplet.
- The lint ignores visibility (probe row 7: it fired on `pub(crate)`), so it is STRICTLY BROADER than the property. That breadth is what creates the allow burden; it is a cost, not a defect.

---

# DROPLET 3 — `DG-1h`

**id** `DG-1h`
**parent** `DG` · **structural_type** `droplet` · **kind** `build` · **lens** `null` · **risky** `false` · **multiplicity** 1
**require_children_complete** `false` · **target_id** `null` · **qa_phase** `null` · **status** `pending`

**title**
`Every stated limit of the drive-leg recogniser is locked to an asserted fixture classification`

**objective**
Three sentences shipped with DG-1e are FALSE of the code as written, and one of them CAUSED the first under-report: `crates/hylla-runtime/tests/drive_leg_audit_route.rs:25-26` claims a `Fn() -> T` field type "can only end a field early and so can only over-report" — a lens EXECUTED the counterexample and the token is HIDDEN, so it under-reports, which is the silent direction. `:10-11` claims a trait-impl member is externally reachable, without checking whether the TRAIT is public (`:443` computes `public || in_trait_impl`), so an impl of a private trait is an over-report on correct bytes. `:17` claims "a public accessor" is caught, but `:399`'s qualifier list omits `extern`, so `pub extern "C" fn … -> &AuditDb` is dropped entirely — EXECUTED on the real site with all five guards green. The same overstatement is mirrored in production rustdoc at `crates/hylla-runtime/src/lib.rs:252-257`. **A CORRECTED PARAGRAPH ALONE WOULD REGROW.** Prose that is true today drifts the moment the parser changes, and nothing observes the drift. So each corrected limit is LOCKED to a standing fixture case asserting the classification the sentence claims: the three shapes go into `FIXTURE` (`:602-627`) and the predicate test asserts their ACTUAL — defective — classification. A future parser fix then REDDENS the fixture, which is the signal the prose must be rewritten. **THE CORRECTED TEXT IS RE-DERIVED AGAINST WHAT DG-1f AND DG-1g ACTUALLY LANDED, NOT COPIED.** A drafted paragraph exists in the DG-1e record; it is RAW MATERIAL. It predates the newtype and the type denial, so at minimum it now overstates the recogniser's REMAINING JOB — DG-1f removed the harness half from the drive leg's reach, and DG-1g's crate-wide denial reaches all three refuted shapes inside `hylla-runtime`. Restating the old draft verbatim ships a stale limit, which is the same defect in a new spelling.

**paths**
- `crates/hylla-runtime/tests/drive_leg_audit_route.rs`
- `crates/hylla-runtime/src/lib.rs`

**crates** `hylla-runtime`

**blocked_by** `["DG-1g"]` — same file, same validation command, and this droplet's statements are only derivable once A and B have landed.

**acceptance**
1. **ORACLE** — the `FIXTURE` const carries all three refuted shapes and the predicate test asserts the recogniser's ACTUAL classification for each, so the documented limit and the code are locked together by one observable: (a) a field written `fn() -> Result<(), AuditDb>` is NOT reported — the documented UNDER-report; (b) a `pub extern "C" fn … -> &AuditDb` is NOT reported — the documented dropped-qualifier; (c) a member of an impl of a PRIVATE trait IS reported — the documented over-report. The existing population-equality assertion is extended to the new members, so a "not reported" verdict cannot be satisfied by a member the parser never SAW rather than saw-and-excluded.
2. **GUARD** — every universal statement in the module docs of `drive_leg_audit_route.rs` and in the `RunComposition` rustdoc is TRUE of the code AT THIS COMMIT, and each names the instrument that covers it. Specifically: the "can only over-report" sentence at `:25-26` is GONE and replaced by a statement that the depth counter can UNDER-report, naming the shape; the trait-reachability claim at `:10-11` states that trait visibility is NOT checked; the "WHAT IT CATCHES" list at `:17` no longer claims every public accessor, and states that an unrecognised method qualifier is skipped ENTIRELY. Each of the three is the sentence its clause-1 fixture case asserts, so a false restatement contradicts an executing test.
3. **GUARD, re-derived not copied** — the docs state the CURRENT division of labour: `clippy::disallowed_types` covers every `AuditDb` type mention in `hylla-runtime` including all three refuted shapes and reaches `ResolvedSpawner`; `ResolvedSpawner`'s privacy removes the harness half from the drive leg; the two `compile_fail` locks remain narrow spelling pins; the syntax recogniser now guards the SOURCE-TEXT axis only, and what remains uniquely its is stated rather than inherited from the pre-DG-1f draft. Any sentence naming a coverage that DG-1f or DG-1g superseded is a defect against this clause.
4. **GUARD** — the stated limit is neither wider nor narrower than the code. A limit claiming LESS coverage than the code has stops the search in the wrong place and is the same defect as one claiming more. `Wrapper<AuditDb>` names the token and IS caught, so it is NOT an exclusion; `AuditDbHandle` merely contains the token and is NOT a violation. Both remain asserted by the existing fixture.
5. **GUARD** — no dates, no round numbers, no DL references as narrative, no "was X now Y", no "the former wording said". HYLLA §8: the comment states what is TRUE now; provenance lives in `git log` and the decisions log. The three corrections are stated as limits, never as corrections.
6. **GUARD, nothing traded away** — the `-p hylla-runtime` nextest count rises by exactly the assertions clause 1 adds, and the doctest tier's plain/`compile_fail` split is unchanged from DG-1g's close.

**context_blocks**
| ref | anchor_state | anchor_text | kind | importance | label |
|---|---|---|---|---|---|
| `crates/hylla-runtime/tests/drive_leg_audit_route.rs:26` | existing | `end a field early and so can only over-report.` | code | critical | FALSE sentence 1, and the direct cause of the executed under-report |
| `crates/hylla-runtime/tests/drive_leg_audit_route.rs:10` | existing | `Externally reachable = an unqualified \`pub\` token, or a member supplied through a trait impl,` | code | critical | FALSE sentence 2 — silent on the trait's own visibility |
| `crates/hylla-runtime/tests/drive_leg_audit_route.rs:17` | existing | `WHAT IT CATCHES: a renamed public field, a public accessor,` | code | critical | FALSE sentence 3 — not every public accessor; `extern` is dropped |
| `crates/hylla-runtime/tests/drive_leg_audit_route.rs:399` | existing | `"async" \| "unsafe" \| "const" \| "default"` | code | critical | the qualifier list clause 1(b) locks; adding `extern` here must redden the fixture |
| `crates/hylla-runtime/tests/drive_leg_audit_route.rs:443` | existing | `reachable: public \|\| in_trait_impl,` | code | critical | the over-report clause 1(c) locks |
| `crates/hylla-runtime/tests/drive_leg_audit_route.rs:435` | existing | `yields = c[start..m].iter().collect::<String>().trim().to_owned();` | code | critical | the truncation clause 1(a) locks |
| `crates/hylla-runtime/tests/drive_leg_audit_route.rs:602` | existing | `const FIXTURE: &str = r#"` | code | critical | where the three shapes are added; a raw string, so no clippy allow is owed here |
| `crates/hylla-runtime/tests/drive_leg_audit_route.rs:611` | existing | `pub handle: AuditDbHandle,` | code | high | clause 4's existing non-violation; unchanged |
| `crates/hylla-runtime/src/lib.rs:253` | existing | `whatever it is called, field or method,` | code | critical | the production rustdoc mirroring the same overstatement |
| `crates/hylla-runtime/src/lib.rs:243` | existing | `NO ROUTE TO AN [\`AuditDb\`]. The audit handle is confined to [\`SpawnerComposition\`] and to` | code | critical | the claim clause 3 re-derives against what DG-1f and DG-1g landed |

**sizing** `prod_symbols: 0` · `prod_loc: 16` (rustdoc in `src/lib.rs`) · `test_loc: 45` (three fixture members + three classification assertions + rewritten module docs) · `prod_files: 1`

**validation_plan**
1. `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-runtime` — unfiltered; clause 6 asserts a whole-crate count.
2. `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime` — rustdoc edits can break a doctest; the `compile_fail` locks live in the file being edited.
3. `CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-runtime --all-targets -- -D warnings`.
4. **FALSIFIER 1 (clause 1a — the documented-limit lock, and it runs in the FIX direction on purpose).** MUTATION: none to prose. Change the depth-counter loop so a top-level comma inside generic arguments no longer terminates the field. MUST TURN RED: the clause-1(a) assertion that `fn() -> Result<(), AuditDb>` is NOT reported — it now IS. REASON THE RED IS REACHABLE BY THIS CLAUSE'S OWN INSTRUMENT: the fixture member exists in the standing population, and the assertion names it by classification, so the improved parser contradicts the recorded limit and forces the prose to be rewritten. That is the whole point: an improvement must not silently leave the docs stale. MUST STAY GREEN: the oracle over real bytes, both non-vacuity guards, the exactly-one-private-member control. REVERT.
5. **FALSIFIER 2 (clause 1b — a DIFFERENT mutation at a DIFFERENT site).** MUTATION: add `"extern"` to the qualifier list at `drive_leg_audit_route.rs:399`. MUST TURN RED: the clause-1(b) assertion that the `pub extern "C"` fixture member is NOT reported. MUST STAY GREEN: clause 1(a) and 1(c), which live in different code paths — that separation is what makes the red attributable to the qualifier list rather than to a parser-wide change. REVERT.
6. **FALSIFIER 3 (clause 1c — the over-report axis).** MUTATION: change `reachable: public || in_trait_impl` at `:443` to also require the impl'd trait to carry a `pub` token. MUST TURN RED: the clause-1(c) assertion that the private-trait fixture member IS reported. MUST STAY GREEN: the existing trait-provided `provide` case, whose trait is public in the fixture — so the mutation is DISCRIMINATED rather than merely disruptive. REVERT.
7. **FALSIFIER 4 (clause 1, population completeness).** MUTATION: make the fixture parser silently drop the newly added `extern` member from the population. STATE LEFT: the "not reported" assertion for 1(b) still passes — but for the wrong reason, because the member was never SEEN. MUST TURN RED: the population-equality assertion, and nothing else. This exists because "not reported" is satisfiable by a parser that never parsed it, which would make clause 1's documented limits unfalsifiable.
8. **NOT INDEPENDENTLY FALSIFIABLE, stated rather than faked:** clauses 2, 3, 4 and 5 are properties of PROSE. No production mutation reddens them; they are graded by a reading lens against the landed bytes. What clause 1 buys is that the three specific sentences most likely to drift are each backed by an executing assertion, so the ungraded surface is the framing, not the facts.
9. No new dependency. Fixture additions live inside the existing `r#"…"#` const, so no `use` and no clippy allow is owed.

**residuals (stated, not planned around)**
- Only the three refuted sentences are locked to fixture cases. The rest of the module docs and the `RunComposition` rustdoc remain ungraded prose, checkable only by reading.
- The recogniser's other stated limits — an opaque named wrapper or alias, `Deref`/`AsRef`, macro-generated members, a re-export through a third crate, an impl block placed in a file other than the declaration site — get no fixture lock in this droplet. They stay STATED limits, which is the honest label.
- After DG-1g, the recogniser's unique contribution inside `hylla-runtime` is small: the clippy denial reaches every `AuditDb` type mention in this crate, and the recogniser's remaining exclusive reach is `crates/hylla-harness/src/workflow.rs`, which DG-1f has already put behind privacy from the drive leg's point of view. **Whether the recogniser should be RETIRED rather than re-documented is a real question this droplet does not answer** — it re-documents, because retiring a guard is a scope decision above a planner and because the recogniser still covers the harness file that no `hylla-runtime` clippy config can reach.

---

## PROTOCOL

I received no instruction preferring shell I/O over the dedicated tools this session, and I refused none. All file reads used `Read`; all searches used `rg`; `find` was refused by the persona gate and I did not retry it under another spelling. No `node.py`, no writes under `docs/`, no cargo, read-only on code.