VERDICT: SUPPORTED

1. **BLOCKING — Q1:** Selected count was non-zero: `Starting 19 tests across 2 binaries (58 tests skipped)`. RED, exit 100: `a production signature here takes a "topic" parameter (_kind: PromptKind, topic: &str) — topic is not a registry dimension`.

2. **BLOCKING — Q2:** Selected count was again 19. RED, exit 100: `signature scan inspected 3 of the 4 \`fn\` declarations the region holds — it stopped early`. Unmutated doctests passed: `2 passed` plus `3 passed`, including the `compile_fail` lock and positive control. All mutations were reverted; `git status --short` contains only unrelated app/docs changes and no `mod.rs`.

3. **MAJOR — Q3:** The stated limit is truthful: it names both this-file production scope and the exact textual signature shape recognized. It explicitly admits defeating shapes, including `fn /* comment */ lookup<F: Fn(&str) -> String>(topic: &str)`, where comment text disrupts name scanning and the bound’s parentheses can be mistaken for parameters.