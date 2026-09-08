VERDICT: REFUTED

- BLOCKING — Q1 reproduced. Adding `pub disguised: fn() -> Wrapper<(), AuditDb>,` to the fixture left the predicate test green after including `disguised` in the population expectation. The depth counter terminates at the generic’s first comma, hiding `AuditDb`. The “can only over-report” claim in [drive_leg_audit_route.rs](/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/tests/drive_leg_audit_route.rs:25) is false; it silently under-reports.

- BLOCKING — Q2 reproduced on the real composition site. A public `extern "C"` inherent method returning `&AuditDb` compiled, but the parser dropped it because `extern` is not a recognized method qualifier. All five guard tests remained green, including the per-type nonempty guard and oracle. Thus [impl_body_methods](/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/tests/drive_leg_audit_route.rs:394) does not derive a complete population.

- MAJOR — Q3: yes. The docs’ universal trait-reachability claim is also false. The parser marks every trait-impl method reachable via `public || in_trait_impl`, without determining whether the trait itself is public. A private trait therefore produces false positives. The fixture does not test this distinction.

Measurements before mutation: 6 doctests passed—2 plain and 4 compile-fail. Nextest passed 68 cases, exactly 5 above the 63-case pre-droplet expectation.

The record was read in full; its `comments` array is empty. No instruction preferring shell I/O over dedicated tools was received.

Every falsifier mutation was restored. Final target test: 5/5 passed. Target files and record are clean. Final `git status --short` showed only unrelated concurrent changes:

```text
 M app/src/settings/sections/HarnessSection.test.tsx
 M app/src/settings/sections/HarnessSection.tsx
```