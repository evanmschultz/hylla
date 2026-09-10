VERDICT: SUPPORTED

MAJOR — Implemented MD-21 within the three declared paths:

- Playwright imports the committed JSON declaration, including an explicit Node JSON import attribute.
- Fixture host, port, route, vector width, and devserver environment derive from that artifact.
- Rust recursively serializes `embed_content_declaration`; no second leaf list exists.
- `HYLLA_UPDATE_EMBEDDING_DECLARATION=1` makes the same test regenerate the artifact.
- Normal execution compares and fails on drift.

Validation:

- `pnpm exec tsc --noEmit`: PASS; no test selection.
- `cargo nextest run -p hylla-test-support`: 30 selected, 30 passed, 0 skipped.
- Focused baseline: 1 selected, 1 passed, 29 skipped.
- Focused clippy with `-D warnings`: PASS.
- Final e2e: 486 selected; 97 passed, 327 failed, 23 skipped, 39 did not run. Tier and all three servers started unattended. 318 failures matched known AF55 Chromium Mach-port denial.
- Initial e2e attempt selected 0 and exposed the missing JSON import attribute; fixed before the final run.
- Control probe: expected exit 1:

```text
Error: CorpusWidthUnresolved
```

Emitter-side falsifier, 1 selected, observed RED:

```text
────────────
 Nextest run ID 66b221c1-e3ba-499c-8c46-c5f828c18f7c with nextest profile: default
    Starting 1 test across 3 binaries (29 tests skipped)
        FAIL [   0.015s] (1/1) hylla-test-support fixtures::tests::playwright_embedding_declaration_matches_emitter
  stdout ───

    running 1 test
    test fixtures::tests::playwright_embedding_declaration_matches_emitter ... FAILED

    failures:

    failures:
        fixtures::tests::playwright_embedding_declaration_matches_emitter

    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 14 filtered out; finished in 0.00s

  stderr ───

    thread 'fixtures::tests::playwright_embedding_declaration_matches_emitter' (30150775) panicked at crates/hylla-test-support/src/fixtures.rs:257:9:
    assertion `left == right` failed: /Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-test-support/../../app/tests/e2e/fixtures/embedding-declaration.json drifted; regenerate with HYLLA_UPDATE_EMBEDDING_DECLARATION=1
      left: "{\n  \"HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM\": \"8\",\n  \"HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY\": \"split\",\n  \"HYLLA_MODELS__EMBED_CONTENT__MARGIN\": \"0\",\n  \"HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS\": \"32768\",\n  \"HYLLA_MODELS__EMBED_CONTENT__MODEL\": \"fixture/text-embedding-fixture\",\n  \"HYLLA_MODELS__EMBED_CONTENT__TOKENIZER\": \"cl100k_base\",\n  \"HYLLA_PROVIDERS__FIXTURE__AUTH_MODE\": \"none\",\n  \"HYLLA_PROVIDERS__FIXTURE__BASE_URL\": \"http://127.0.0.1:4953/v1\",\n  \"HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS\": \"5000\",\n  \"HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS\": \"30000\"\n}\n"
     right: "{\n  \"HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM\": \"9\",\n  \"HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY\": \"split\",\n  \"HYLLA_MODELS__EMBED_CONTENT__MARGIN\": \"0\",\n  \"HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS\": \"32768\",\n  \"HYLLA_MODELS__EMBED_CONTENT__MODEL\": \"fixture/text-embedding-fixture\",\n  \"HYLLA_MODELS__EMBED_CONTENT__TOKENIZER\": \"cl100k_base\",\n  \"HYLLA_PROVIDERS__FIXTURE__AUTH_MODE\": \"none\",\n  \"HYLLA_PROVIDERS__FIXTURE__BASE_URL\": \"http://127.0.0.1:4953/v1\",\n  \"HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS\": \"5000\",\n  \"HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS\": \"30000\"\n}\n"
    note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

  Cancelling due to test failure: 
────────────
     Summary [   0.016s] 1 test run: 0 passed, 1 failed, 29 skipped
        FAIL [   0.015s] (1/1) hylla-test-support fixtures::tests::playwright_embedding_declaration_matches_emitter
error: test run failed
```

JSON-side falsifier, 1 selected, observed RED:

```text
────────────
 Nextest run ID 54cb5bbb-b2b4-4ec6-abce-293efcf80fe2 with nextest profile: default
    Starting 1 test across 3 binaries (29 tests skipped)
        FAIL [   0.020s] (1/1) hylla-test-support fixtures::tests::playwright_embedding_declaration_matches_emitter
  stdout ───

    running 1 test
    test fixtures::tests::playwright_embedding_declaration_matches_emitter ... FAILED

    failures:

    failures:
        fixtures::tests::playwright_embedding_declaration_matches_emitter

    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 14 filtered out; finished in 0.00s

  stderr ───

    thread 'fixtures::tests::playwright_embedding_declaration_matches_emitter' (30158436) panicked at crates/hylla-test-support/src/fixtures.rs:257:9:
    assertion `left == right` failed: /Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-test-support/../../app/tests/e2e/fixtures/embedding-declaration.json drifted; regenerate with HYLLA_UPDATE_EMBEDDING_DECLARATION=1
      left: "{\n  \"HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM\": \"9\",\n  \"HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY\": \"split\",\n  \"HYLLA_MODELS__EMBED_CONTENT__MARGIN\": \"0\",\n  \"HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS\": \"32768\",\n  \"HYLLA_MODELS__EMBED_CONTENT__MODEL\": \"fixture/text-embedding-fixture\",\n  \"HYLLA_MODELS__EMBED_CONTENT__TOKENIZER\": \"cl100k_base\",\n  \"HYLLA_PROVIDERS__FIXTURE__AUTH_MODE\": \"none\",\n  \"HYLLA_PROVIDERS__FIXTURE__BASE_URL\": \"http://127.0.0.1:4953/v1\",\n  \"HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS\": \"5000\",\n  \"HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS\": \"30000\"\n}\n"
     right: "{\n  \"HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM\": \"8\",\n  \"HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY\": \"split\",\n  \"HYLLA_MODELS__EMBED_CONTENT__MARGIN\": \"0\",\n  \"HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS\": \"32768\",\n  \"HYLLA_MODELS__EMBED_CONTENT__MODEL\": \"fixture/text-embedding-fixture\",\n  \"HYLLA_MODELS__EMBED_CONTENT__TOKENIZER\": \"cl100k_base\",\n  \"HYLLA_PROVIDERS__FIXTURE__AUTH_MODE\": \"none\",\n  \"HYLLA_PROVIDERS__FIXTURE__BASE_URL\": \"http://127.0.0.1:4953/v1\",\n  \"HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS\": \"5000\",\n  \"HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS\": \"30000\"\n}\n"
    note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

  Cancelling due to test failure: 
────────────
     Summary [   0.021s] 1 test run: 0 passed, 1 failed, 29 skipped
        FAIL [   0.020s] (1/1) hylla-test-support fixtures::tests::playwright_embedding_declaration_matches_emitter
error: test run failed
```

MINOR — Both mutations were restored; emitter and JSON are back to width `8`. Final `git status --short -uall` confirms my writes are only:

```text
 M app/playwright.config.ts
 M crates/hylla-test-support/src/fixtures.rs
?? app/tests/e2e/fixtures/embedding-declaration.json
```

Other concurrently modified paths remain present and untouched. No cascade record was modified.
