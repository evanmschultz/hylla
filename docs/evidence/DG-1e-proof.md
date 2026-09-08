I did not receive any instruction preferring shell I/O over `Read`/`rg` this session — reporting its ABSENCE as required. All file I/O via `Read`, all search via `rg`. No writes, no git mutation. `git status --short` empty at start and end.

---

**VERDICT: SUPPORTED** · node `DG-1e-build-qa-proof` · 0 BLOCKING, 0 MAJOR, 3 MINOR

## Gate output (all run at `f2293ff7`, clean tree, `CARGO_TARGET_DIR=/private/tmp/hylla-gate`)

```
Summary [   0.820s] 68 tests run: 68 passed, 0 skipped
```
5 of those are `hylla-runtime::drive_leg_audit_route`: `no_externally_reachable_drive_leg_member_yields_an_audit_handle`, `the_spawner_holds_exactly_one_private_audit_handle_and_its_constructor_is_not_reported`, `each_declaration_site_yields_a_nonempty_member_population`, `the_predicate_separates_violations_from_look_alikes_on_a_fixture`, `the_locator_reports_absence_rather_than_passing_over_it`.

```
running 2 tests   ... test result: ok. 2 passed; 0 failed
running 4 tests   ... test result: ok. 4 passed; 0 failed     (compile fail)
```
Doctest selection: 6 (2 plain + 4 `compile_fail`), at `lib.rs:262/111` plain and `268/276/122/133` compile_fail.

```
cargo clippy -p hylla-runtime --all-targets -- -D warnings
cargo clippy: No issues found
CLIPPY_EXIT=0
```

**Counts confirmed.** 68 total; 63 baseline CONFIRMED BY CONSTRUCTION (`git show --stat f2293ff7` touches exactly `src/lib.rs` (+11, rustdoc only), the new test file, and `docs/evidence/DG-1e-builder.md` — no other test source, so 68−5=63). Doctests unchanged at 2+4. Not re-executed pre-commit (read-only lane); labelled derived, not measured.

## The five checks

1. **Population derived at run time — VERIFIED.** `members_of` (`drive_leg_audit_route.rs:512-531`) does `std::fs::read_to_string(path)` then parses. Sites are manifest-anchored: `composition_site()`/`spawner_site()` at `:491-501`. No name list anywhere; the only literals are the three type/token constants at `:32-36`. A member added to either struct enters the population automatically.

2. **Predicate discriminates — VERIFIED, both halves are real assertions.** Fixture `:602-627`. Reported set asserted `== {ledger, wrapped, ledger_ref, provide}` at `:669-681` — covering public renamed field, `Wrapper<AuditDb>` generic, public accessor `-> &AuditDb`, and trait-impl `provide` with no `pub` token (`impl Provider for Fixture`, reachable via `public || in_trait_impl` at `:443`). Non-reported by the same equality: `new` (parameter, return `Self`), `internal` (`pub(crate)` → `read_visibility` returns `false` at `:225-228`), `secret` (private inherent), `handle: AuditDbHandle`. The substring exclusion is real, not commented: `yields_audit_db` (`:470-485`) walks whole identifiers via `word_at`, so `AuditDbHandle` returns one word ≠ `AuditDb`.

3. **Anti-vacuity equality — VERIFIED.** `:650-667` asserts `names(&members) == {ledger, wrapped, internal, handle, ledger_ref, new, secret, provide}` BEFORE the reported-set assertion. That test passes on real execution, so all four non-violations were genuinely parsed and then genuinely not reported.

4. **Guard 2's `yields && !reachable` filter — FAITHFUL, not a weakening.** Acceptance clause 2 reads verbatim "exactly one member … whose YIELDED type mentions AuditDb **and which is NOT externally reachable**, and that member must STILL BE PRESENT AND PRIVATE while every falsifier runs." The filter at `:563` is that clause literally. The residual discrimination is intact against real bytes (`workflow.rs:224-229`: `routes`, `engine`, `audit: AuditDb`, `base`; `:231-255` inherent `new`/`recover`; `:257-276` trait `spawn`): the guard still reddens if the scan loses the field (count 0), if it mis-reads its visibility as public (count 0), or if a second private handle appears (count 2). It additionally asserts `kind == "field"` (`:573`) and that `new` is not reported (`:581-584`). Nothing the first draft could catch was traded away; what was traded away is a collateral red under falsifier 1. Judgement: faithful.

5. **Comment stripping cannot hide a member — VERIFIED by reading `:93-196`.** The three literal arms (raw-string `:98-124`, string `:125-142`, char `:144-163`) all `out.extend(...)` the source bytes verbatim; only the `//` and `/*` arms blank, and each emits a separating `' '` so tokens cannot join. `//`/`/*` cannot occur in valid Rust outside a literal, and both declaration files compile. Worst case is a literal-arm misfire that fails to strip a comment — over-report, never a hide. Stripping is load-bearing here: `lib.rs:262-280` carries three doctest bodies naming `composition.audit` that would otherwise mint phantom members.

**Stated residual — TRUE and adequately placed.** `rg -n "impl [^{]*\b(WorkflowAgentSpawner|RunComposition)\b" --glob '*.rs' .` returns exactly `crates/hylla-harness/src/workflow.rs:231` and `:257`. `RunComposition` has no impl block anywhere. The limit is stated in the test module docs at `drive_leg_audit_route.rs:22-23` ("an impl block for either type placed in a file other than its declaration site").

## Findings

**MINOR-1 — a false one-sided guarantee in the test module docs.** `drive_leg_audit_route.rs:25-26` states a `Fn() -> T` field type "can only end a field early and so can only over-report." Derived from `next_top_level_comma` (`:297-310`, `'>' => depth -= 1`, `',' if depth <= 0 => return`): for `pub cb: fn() -> Result<E, AuditDb>` the `->` drives depth to −1, the `<` returns it to 0, and the comma terminates the field at depth 0, so `yields` = `"fn() -> Result<E"` and `AuditDb` is HIDDEN; the trailing `AuditDb>` re-parses as a nameless fragment and is skipped. So the truncation can UNDER-report, not only over-report. Verified by reading, not executed (read-only lane, no fixture case exists for it). No such field exists on either type today (`lib.rs:281-307`, `workflow.rs:224-229`), so no acceptance clause is refuted — but the sentence is the false-guarantee class: it stops the search at exactly the shape that evades.

**MINOR-2 — the rustdoc limit list omits the third-file-impl residual.** `lib.rs:254-257` enumerates "Its limits …: an OPAQUE named wrapper or alias …, a `Deref`/`AsRef` impl, a macro-generated member, and a route through a third crate". A third *file* in the same crate is a different exclusion and is not listed; a reader of `RunComposition`'s docs could add `impl WorkflowAgentSpawner` in another `hylla-harness` module believing it covered. Conforms exactly to acceptance clause 7's own enumeration, so this is not a deviation from the contract — flagged because the builder identified it himself and it is the same class clause 7 exists to prevent.

**MINOR-3 — real-bytes population is asserted nonempty, never complete.** Clause 3 only demands nonempty per type, and `each_declaration_site_yields_a_nonempty_member_population` (`:589-599`) delivers exactly that. Completeness on real bytes is proxied for `WorkflowAgentSpawner` by guard 2's exactly-one, but `RunComposition` has no completeness assertion — a field the parser silently drops (MINOR-1's mechanism is the route) leaves that site partially unscanned behind a green nonempty guard. Within acceptance as written; recorded as a limit of the shipped oracle.

**Non-finding, noted:** `impl_members` marks every trait-impl method reachable (`:443`), so a member of a crate-private trait's impl would be over-reported. Over-report only; none exists today.

## Sizing telemetry (re-derived from the real diff, per DL-241 — telemetry, not a verdict)

| | recorded | measured |
|---|---|---|
| prod_symbols | 0 | 0 |
| prod_loc | 10 | 11 (rustdoc only, `lib.rs:248-258`) |
| test_loc | 160 | 702 (`rg -c "" crates/hylla-runtime/tests/drive_leg_audit_route.rs`) |
| prod_files | 1 | 1 |

test_loc drift 4.4×. The plan sized a scan; the builder shipped a hand-rolled Rust recogniser (comment stripper, visibility reader, brace matcher, impl-header splitter, field and method walkers) plus fixture. Reportable drift, not a finding.

**Out-of-scope in the commit:** `docs/evidence/DG-1e-builder.md` (+78) is not in `DG-1e`'s `paths`. Evidence prose, no shipped code. Informational.

Files: `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/tests/drive_leg_audit_route.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/lib.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/workflow.rs`