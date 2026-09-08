VERDICT: REFUTED

- MAJOR — Q1: visibility is underspecified. A scanner treating every `pub…` token as externally public passes all controls but falsely reports `pub(crate)`/`pub(super)`. Conversely, [`AgentSpawner::spawn`](/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/workflow.rs:257) is publicly callable through a trait despite having no `pub` token; this reachable method shape is neither tested nor listed as excluded.

- MAJOR — Q2: falsifier 1 destroys guard 2’s precondition by changing the sole private AuditDb-yielding field into a public field. An unfiltered RED may therefore be collateral. Falsifiers 2 and 3 reach their intended assertions; falsifier 3 must clone `audit` before its move into `SpawnerComposition`. A clean F1 would add a differently named public AuditDb field while retaining the private control field.

- MAJOR — Q3: both member lists cannot be empty because guard 2 catches the spawner list. But `RunComposition` can be located while its parsed list is empty; the nonempty spawner list still satisfies aggregate non-vacuity and guard 2. Require and test a nonempty population separately for each declaring type.

- MINOR — Q4: “generic wrapper” overstates the exclusion: `Wrapper<AuditDb>` literally mentions `AuditDb` and must be caught. The real exclusion is an opaque named wrapper whose declaration the recognizer does not follow. Missing limits include restricted visibility and trait-provided methods without explicit `pub`.

Counts re-derived statically: 6 doctests currently declared—2 plain controls and 4 `compile_fail` locks. Exact nextest/doctest execution baselines require the two recorded Cargo commands; I did not run them. Intended sizing remains approximately 0 production symbols, 10 production documentation lines, 160 test lines, and 1 production file; canonical sizing still records zeros.

No mutations or files were written. Final `git status --short`:

```text
 M crates/hylla-runtime/tests/production_compose.rs
```

That concurrent builder modification was not mine. No instruction told me to prefer shell I/O over dedicated tools; such an instruction was absent.