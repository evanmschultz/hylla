Graphify commands run before the corresponding source reads:

```text
graphify query "Locate DG-1e and all its comments in docs/cascades/38-2026-09-08-dogfood-assembly, the droplet naming convention, and the three inaccurate documentation claims in crates/hylla-runtime/tests/drive_leg_audit_route.rs"
graphify query "Locate RunComposition rustdoc syntax recogniser coverage statements in crates/hylla-runtime/src/lib.rs" --budget 800
```

Read `DG-1e.json`, including all comments, and the directory listing. `DG-1h.json` is absent; the existing hardening draft assigns `DG-1h` to this doc correction. No files written; no Cargo or `node.py` executed.

```yaml
id: DG-1h
parent: DG
cascade: 38-2026-09-08-dogfood-assembly
structural_type: droplet
kind: build
status: pending

title: State and check the drive-leg recogniser's actual source-text limits

objective: >-
  Correct the recogniser's false claims of one-sided over-reporting,
  external reachability for every trait-impl method, and coverage of every
  public accessor. State what the current recogniser actually reads and
  reports, including its known omissions. Correct the mirrored coverage
  claim in RunComposition rustdoc. Preserve the recogniser's executable
  behavior; add checks that distinguish its three observed failure shapes
  and detect a prose-only reintroduction of the false claims.

acceptance:
  - >-
    ORACLE — The module documentation describes a source-text guard over
    crates/hylla-runtime/src/lib.rs and
    crates/hylla-harness/src/workflow.rs, locating RunComposition and
    WorkflowAgentSpawner and scanning recognised fields and same-file impl
    methods after comment stripping. It states that the predicate searches
    extracted field-type or method-return text for the whole identifier
    AuditDb; it does not resolve types or prove absence of an external route.
    Method parameters are not searched as method yields. Public fields and
    recognised public inherent methods are candidates; recognised
    trait-impl methods are candidates regardless of the trait's visibility.

  - >-
    ORACLE — The module documentation and RunComposition's recogniser
    coverage paragraph explicitly disclose all three observations:
    pub disguised: fn() -> Wrapper<(), AuditDb> can be truncated before
    AuditDb and silently under-reported; a public extern "C" inherent
    method returning &AuditDb is skipped entirely; a recognised method
    returning AuditDb through an impl of a private trait is reported
    despite that trait not being externally nameable. The recogniser can
    under-report and over-report. Neither documentation site claims
    universal accessor coverage or equates every trait impl with external
    reachability.

  - >-
    GUARD — A standing test named documented_recogniser_shapes_match_current_behavior
    observes three separate source fixtures. For the fn-pointer field,
    disguised is present but its extracted type stops at fn() -> Wrapper<(),
    and it is not reported. For the extern "C" method, the method is absent
    from the parsed population, while an ordinary public accessor in the
    same fixture is present and reported. For the explicitly declared
    private trait, its implementing method is present and reported.
    Absence is asserted for the skipped method, never disguised as a
    parsed non-violation. Existing Wrapper<AuditDb> and AuditDbHandle
    discrimination remains green.

  - >-
    GUARD — A standing test named recogniser_documentation_matches_reviewed_contract
    passes on the reviewed coverage text at both documentation sites and
    fails if any reviewed coverage paragraph is missing or changed in
    meaning-bearing text. Restoring any of the three false claims in
    comments alone produces a failure naming the documentation site.
    Rewrapping comments, changing indentation, or moving them by two lines
    leaves this check green. Finding approved wording only inside a test
    string does not satisfy the check.

  - >-
    GUARD — The documentation distinguishes a recognised simple
    Wrapper<AuditDb>, which is caught, from the truncated fn-pointer
    example. It names opaque wrappers/newtypes/aliases whose declarations
    are not followed; indirect Deref/AsRef or other-field routes; generated
    members; third-crate routes; and impls outside the two scanned files.
    It does not suggest that a literal AuditDb token rescues text outside
    those files or text the parser drops or truncates. It states that
    nonempty real-source populations do not establish complete populations,
    including for the spawner. The compile_fail locks remain described as
    exact spelling checks. Comments state present behavior without
    historical correction narrative.

  - >-
    GUARD — All five existing integration tests retain their results on
    unchanged declaration-site bytes. The integration target gains exactly
    the two named tests, for seven tests total. Existing doctest outcomes
    and counts remain unchanged from an execution baseline captured before
    implementation. Parser functions and production executable code remain
    unchanged.

paths:
  - crates/hylla-runtime/tests/drive_leg_audit_route.rs
  - crates/hylla-runtime/src/lib.rs

crates:
  - hylla-runtime

blocked_by:
  - DG-1e

validation_plan:
  - >-
    Future builder execution only, after exclusive access to the validation
    target: capture the integration and doctest baselines before editing.
    CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test -p hylla-runtime
    --test drive_leg_audit_route
  - >-
    CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo test --doc -p hylla-runtime
  - >-
    Implement the prose check against the actual leading module-doc block
    and the recogniser coverage paragraphs attached to RunComposition.
    Compare whitespace-normalised text with an independently reviewed
    expected contract; exclude fixture strings and test bodies from the
    documentation population. Missing or ambiguous anchors fail.
    Review the expected text against the parser bytes and all three
    established findings before accepting it.
  - >-
    FALSIFIER — With parser, fixtures, and expected contract unchanged,
    replace only the corrected module-doc under-report statement with:
    "A Fn() -> T field type perturbs the angle-bracket depth counter,
    which can only end a field early and so can only over-report."
    Run the integration command. Exactly
    recogniser_documentation_matches_reviewed_contract must fail, naming
    the module documentation; the other six tests must pass.
    Compilation failure is not the required red. Restore the comment.
  - >-
    Repeat the prose-only falsifier independently for the unconditional
    trait-reachability claim and universal public-accessor claim, including
    the mirrored RunComposition paragraph. Each run must fail only
    recogniser_documentation_matches_reviewed_contract and identify the
    mutated documentation site. Restore each mutation before the next.
  - >-
    Movement control: rewrap and move the reviewed comment text by two
    lines without changing its words. Both new tests and the five existing
    tests must remain green. Restore the temporary formatting mutation.
  - >-
    Run the integration and doctest commands on restored bytes, then:
    CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo clippy -p hylla-runtime
    --all-targets -- -D warnings
  - >-
    Review the final diff for unchanged parser behavior, unchanged
    production executable code, and no remaining contradictory coverage
    claims in the touched documentation. Do not repeat the settled
    disallowed_types probe or introduce its configuration in this droplet.

context_blocks:
  - ref: docs/cascades/38-2026-09-08-dogfood-assembly/DG-1e.json:150
    anchor_state: existing
    anchor_text: "The real-bytes population is asserted NONEMPTY per declaring type, never COMPLETE."
  - ref: docs/evidence/DG-1e-hardening-cut.md:178
    anchor_state: existing
    anchor_text: "**id** `DG-1h`"
  - ref: crates/hylla-runtime/tests/drive_leg_audit_route.rs:10
    anchor_state: existing
    anchor_text: "Externally reachable = an unqualified `pub` token, or a member supplied through a trait impl,"
  - ref: crates/hylla-runtime/tests/drive_leg_audit_route.rs:17
    anchor_state: existing
    anchor_text: "WHAT IT CATCHES: a renamed public field, a public accessor, a trait-provided member, and a"
  - ref: crates/hylla-runtime/tests/drive_leg_audit_route.rs:26
    anchor_state: existing
    anchor_text: "end a field early and so can only over-report."
  - ref: crates/hylla-runtime/tests/drive_leg_audit_route.rs:304
    anchor_state: existing
    anchor_text: "',' if depth <= 0 => return m,"
  - ref: crates/hylla-runtime/tests/drive_leg_audit_route.rs:399
    anchor_state: existing
    anchor_text: 'if matches!(w.as_str(), "async" | "unsafe" | "const" | "default") {'
  - ref: crates/hylla-runtime/tests/drive_leg_audit_route.rs:443
    anchor_state: existing
    anchor_text: "reachable: public || in_trait_impl,"
  - ref: crates/hylla-runtime/tests/drive_leg_audit_route.rs:519
    anchor_state: existing
    anchor_text: "let stripped = strip_comments(&src);"
  - ref: crates/hylla-runtime/tests/drive_leg_audit_route.rs:602
    anchor_state: existing
    anchor_text: 'const FIXTURE: &str = r#"'
  - ref: crates/hylla-runtime/src/lib.rs:252
    anchor_state: existing
    anchor_text: "[`WorkflowAgentSpawner`] at run time and reddens when any externally reachable one YIELDS an"

sizing:
  prod_symbols: 0
  prod_loc: 20
  test_loc: 160
  prod_files: 1
  estimate: "Two files; documentation changes and two test functions; no dependency."

residual:
  - >-
    The recogniser's detection defects remain. This droplet corrects its
    advertised coverage and records current behavior; it does not strengthen
    route exclusion.
  - >-
    The documentation check detects departure from reviewed wording, not
    semantic truth. A coordinated wrong edit to prose and expected text
    can pass. Behavioral fixtures substantiate only the three named shapes;
    other limits still require source review.
  - >-
    Behavioral fixtures alone would leave prose inert. The separate check
    of actual comments is what makes the prose-only falsifier red.
  - >-
    DG-1f and DG-1g appear as proposals in the hardening draft, not as
    directory records. This droplet assumes neither has landed and claims
    no newtype or Clippy enforcement. Concurrent changes to either owned
    file require re-deriving the reviewed text before implementation.
```

