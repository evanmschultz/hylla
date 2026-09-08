VERDICT: REFUTED

1. **MINOR — Q1:** Lock `:265` observes the exact field. Control: `... (line 251) ... ok`; lock: `Test compiled successfully, but it's marked compile_fail.` Result: `FAILED. 3 passed; 1 failed`.

2. **MAJOR — Q2:** Confirmed false-green after renaming/publicizing as `audit_db`. Verbatim: `test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`. Thus the lock fails on the stale name despite a public route.

3. **MINOR — Q3:** No—`rg` over runtime/harness/workflow/settings/audit for `AuditDb` returns, `Deref`, and relevant impls found only the spawner’s private field; none of the six current fields exposes `AuditDb`. Restored status: `?? docs/evidence/DG_PLANQA/DG-1c-proof.md` (pre-existing only).