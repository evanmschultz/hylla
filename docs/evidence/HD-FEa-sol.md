VERDICT: REFUTED

- **MAJOR:** Acceptance 1 is internally inconsistent. `{"mcpServers":null}` is a parsed, non-null, non-array object, so [HarnessSection.tsx](/Users/evanschultz/Developer/hylla/hylla/main/app/src/settings/sections/HarnessSection.tsx:103) admits it, despite it supplying no usable `mcpServers` map. A temporary refusal assertion failed, confirming the guard enforces only the root shape—not the stated “can address an MCP server” rationale.
- **MINOR:** Q1 confirmed `v !== null` is load-bearing. Removing only it caused exactly the null-refusal test to fail: 1 failed, 7 passed.
- **MINOR:** Q2’s array refusal uses the same `isSeedObject` predicate and `SEED_REQUIRED` message; it is not a second oracle.

Counts re-derived: 1 test file, 8 tests, 10 static `expect` sites and 12 runtime expectation evaluations. Baseline and restored runs: 8/8 passed.

All falsifier mutations were reverted. Final `git diff` for both subject files and `git status --short` were empty. No docs files were modified.

Shell-I/O instruction was present in the graphify skill (`cat`/`head` examples); I refused it and used `rg` only.