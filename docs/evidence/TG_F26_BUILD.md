VERDICT: SUPPORTED

- BLOCKING: None.
- MAJOR: Added fail-closed classification for `source` and `.` file payloads at the carrier boundary. Exact resolved command words are used, avoiding basename/name-only denial. Ordinary reads and operand-free carriers remain allowed.
- MINOR: The suite has one pre-existing invalid-UTF-8 assertion failure. Baseline was 788/789; final was 798/799 after adding 10 passing cases. No traceback occurred.

Real-hook stdout-JSON probe: 8 selections across both persona arms. Both source spellings denied on both arms; both ordinary-read controls allowed. Inline `git push` denied.

Falsifier output, with the refusal removed:

```text
FAIL  [DENY-CLOSED-SCRIPT] source cannot allow an unreadable file payload — THE FILE-PAYLOAD BYPASS
        got=ALLOW reason=
FAIL  [DENY-CLOSED-SCRIPT] dot cannot allow the same unreadable file payload
        got=ALLOW reason=
FAIL  [DENY-UNIDENTIFIED] stdin carrying an undecodable byte denies
        got=DENY reason=the subagent gate could not identify the caller: stdin is not valid JSON: Extra data: line 1 column 208 (char 207) — denied. A payload the gate cannot read carries no identity, so it cannot be shown t
796/799 passed
SELECTION cases=799 failures=3 new_failures=2 tracebacks=0
```

The refusal was restored and hash-verified:

```text
533ad10c75ab6cb5c1e785cf5f7f1d60f54921ef2758b19763d9f40a47d1663a  .claude/hooks/subagent_gate.py
d761ec31a86d2ed772e23b0cbbc6f4ff8f86b54c5a2de17dd44167aab3adfb44  .claude/hooks/subagent_gate_test.py
```

`git diff --check` passed; temporary probe files were removed. Final status shows the two scoped edits plus unrelated pre-existing/concurrent changes:

```text
 M .claude/hooks/subagent_gate.py
 M .claude/hooks/subagent_gate_test.py
 M app/playwright.config.ts
 M crates/hylla-storage-libsql/src/vector.rs
 M crates/hylla-storage-libsql/tests/promote_sweep_scope.rs
 M crates/hylla-test-support/src/fixtures.rs
?? app/tests/e2e/fixtures/
?? docs/evidence/HC_R3_REGRESSION_COVERAGE.md
?? docs/evidence/WA_SEAL_V2_OBJECTIVE.md
```
