# CI design review 1

VERDICT: needs changes

1. **Tests that read files across the tree are dropped, so some changes pass with those tests never run.** Nothing was run; each fact below was read in the code.
   - Level 2 (`DESIGN.md:136-142`) selects only the changed package, the packages the scanner finds reading it, and `rdeps()`. The research's own step, "∪ {whole-tree readers} ∪ {xtask}" (`changed.md:169`), is missing, and so is its guard lint (`changed.md:237-239`).
   - Measured case: `crates/hylla-config/tests/effort_domain_is_one_domain.rs:30-46` resolves `CARGO_MANIFEST_DIR/../..` plus string constants. It reads `README.md`, `app/src/lib/hylla/types.ts`, `app/src/settings/sections/AlgoModelsPanel.tsx`, `app/tests/e2e/settings-algo-models.spec.ts` and `crates/hylla-mcp/src/tools/settings.rs`.
   - `hylla-config/Cargo.toml` does not depend on `hylla-mcp`. So an edit to `hylla-mcp/src/tools/settings.rs` selects `rdeps(hylla-mcp)` and never runs this test.
   - A README-only diff selects "only lint-core" (L2 acceptance, `DESIGN.md:229`). The repo already says README is read by tests (`ci_job.rs:151-153`).
   - An edit to `types.ts` selects frontend jobs and no `test` job.
   - **Fix:** keep a named, lint-locked set of whole-tree readers. It always runs whenever any path outside the proven-unaffected list changes. The lint fails on any new `join("../..")`, `.parent()` or `.ancestors()` off `CARGO_MANIFEST_DIR` that is not on the list. Give it a positive control (a planted reader must turn it red).

2. **Level 1 switches from a denylist to an allowlist, which undoes a rule the repo measured.**
   - `ci_job.rs:60-66` records why: an allowlist missed files read at run time, while an incomplete denylist only costs minutes.
   - `DESIGN.md:124-134` lists jobs as "selected when a changed path is under…", and falls back to FULL only for paths no rule classifies.
   - So `app/**` classifies as frontend-only and drops `test`, although `hylla-test-support` reads `app/tests/e2e/fixtures/embedding-declaration.json` and the item 1 test reads `app/src/...`. The fallback never fires, because the path was classified.
   - **Fix:** give every job its own `Filter::SkipOnlyIf(<unaffected list>)`, as `tauri-suites` has. Extend `out_of_tree_reads_are_never_on_the_unaffected_list` to every list, plus a TS-side equivalent for the frontend lists.

3. **L8, making the §2.1 gate affected-only by default, weakens the only runner of several tiers, and the push authorization rests on it.**
   - Hosted CI does not run doctests, doc-counts, doc-foundation, owned-pins, size or e2e (HYLLA §2.1; `gate.md:223-226`).
   - L8's acceptance, "docs-only diff runs lint-core only", skips doc-counts and doc-foundation on exactly the diffs they check.
   - Standing push authority is `GATE_RESULT: PASS` (HYLLA §6), and it would then rest on a partial run.
   - `GATE_FULL=1` is a flag someone can forget, and forgetting it makes the gate weaker. That breaks the design's own rule that a forgotten setting can only make a run stricter (`DESIGN.md:188-192`).
   - It also reverses the research's recommendation that the gate stays FULL (`changed.md:249-251`), without saying why.
   - **Fix:** drop the default flip in L8. The gate stays FULL; at most, offer an opt-in `GATE_SCOPED=1` whose verdict can never be `GATE_RESULT: PASS`.

4. **L9 (hosted PR scoping) goes beyond the developer's ask and moves the risk of under-selection onto the only check before merge.**
   - He asked for scoping on local runs. Contributors do not pay for hosted minutes on their own machine.
   - With L9, a miss from items 1 and 2 reports success on the PR and is caught only after merge, on main.
   - There is no merge queue (Q8), and whether branch protection is on is unverified (`DESIGN.md:270`). "Hosted CI must still protect main" would then hold only after the merge.
   - **Fix:** drop L9 and Q7. PR runs keep every job, with `tauri-suites` filtered as today.

5. **The tool-to-test mapping cannot see how tests actually require a server, so contributors are still forced to install servers.** This makes TLDR 5 false.
   - On the lane, `require_server` is called with a variable: `lsp.rs:19,104` (`require_server(language)`) and `support/mod.rs:164-168` (`require_all_servers()`, called from `communities.rs:48` and `lsp.rs:175`). A lint keyed on the literal `require_server("x")` misses all of these.
   - Tests outside the foundation crate check servers their own way, for example `hylla-cli/tests/ingest_typescript_tsc_lsp.rs:18-30`. Others start servers through product ingest with no helper call at all.
   - "One binary per server" does not match the tree: the C, C++ and C# tests share `lsp.rs` with the Rust, Python, TypeScript and Go ones. `re_exports.rs:662-664` requires three servers in one test.
   - **Fix:** the real guard should be something that runs. Add a hosted job (nightly is enough) with no language servers on PATH, running `HYLLA_DEV_PROFILE=contributor` over the full set. It must end PASS, with every missing-tool test named as a SKIP. Map tools to tests with exact `test(=…)` names or a naming convention. List `require_all_servers` tests under every tool.

6. **Existing tests that return early already report PASS when a tool is missing, on every machine including hosted CI.**
   - `vendor/pdfium` is untracked (`git ls-files vendor/pdfium` returns nothing), and no workflow provides it outside `release.yml`.
   - These tests print a "SKIP" line and then return, which nextest counts as a pass: `hylla-mcp/src/tools/ingest.rs:3427-3432`, `hylla-cli/tests/serve_ingest_blob_root.rs`, `hylla-doc/tests/declared_caps.rs`, `hylla-doc/src/loader.rs`, `hylla-cli/src/cmd/ingest.rs`, `hylla-cli/src/cmd/workflow.rs` and `hylla-llm/src/guard.rs`.
   - That contradicts two of the design's claims: "a skip is never a plain PASS" and "hosted CI still judges them".
   - **Fix:** make pdfium a `Tool` with a filterset, so a contributor gets a SKIP and the maintainer gets a FAIL. Turn the early returns into precondition panics. Either provide pdfium in hosted CI, or name it NOT COVERED everywhere.

7. **Tool versions conflict with the exact-pin rule (DL-357), and the maintainer's version check leaves tools out.**
   - The install hints are ranges or unpinned: `gopls@latest` (`ci_job.rs:298`), `typescript@7`, `cargo install --locked cargo-nextest` (`:129`), basedpyright, cargo-llvm-cov.
   - The probes check only that nextest, gopls, pyright, osv-scanner and cargo-deny exist, not their versions.
   - **Fix:** probes use `Reports` with the exact versions read from `.github/actions/language-servers/action.yml` and `ci.yml`. A mismatch fails under maintainer and warns under contributor. Hints give exact versions. Pull the design's "optional later" `lsp-install` into L6 or L7.

8. **The profile fails open.** An unset value falls back to the lenient contributor profile, and nothing says what happens to an unknown value such as `maintaner`.
   - A second clone on his machine (a fresh clone for a G12 check, say) quietly becomes a contributor run.
   - **Fix:** an unknown value is a hard error naming the key. Recommend `git config --global hylla.devProfile maintainer` for him, not the per-clone form. Keep the `PROFILE: … (source)` line. Nothing I found leaks the profile into git; git config was the right choice.

9. **Q4 (DL-348 item 10) is scoped too narrowly.** Under the maintainer profile too, affected-only selection leaves the foundation tests out whenever `hylla-foundation` is not selected.
   - **Fix:** Q4 must ask about both profiles. The ratchet's "filtered" state must be tested in both directions: not a false RED, not a false GREEN.

10. **The nextest filter can fail on edge cases (loud, not silent).**
   - nextest rejects `package()`, `rdeps()` or `binary()` terms that match nothing (`expect_non_empty_packages`, Context7 `/websites/nexte_st`). A changed Tauri crate is outside the workspace, and a deleted package no longer exists, so both break the `-E` expression.
   - The default `--no-tests=auto` fails a run with zero tests.
   - **Fix:** build `-E` only from workspace members in `cargo metadata`. When nothing is selected, do not call nextest; print NOT SELECTED with the reason. Never use `--no-tests=pass` or `warn`.

11. **Simpler options the design missed:**
   - Add `rust-analyzer` to the components in `rust-toolchain.toml` (today rustfmt, clippy and llvm-tools-preview). Every contributor then gets it free, at the pinned version.
   - Name the skipped tests with `cargo nextest list -E '<skip filter>' --message-format json`, which lists each test's `filter-match`. This settles the `ReportSkipPolicy` unknown.
   - Correct "lint-core is seconds and needs only rustup": clippy across the workspace is a full check build and needs a C compiler. Either select fmt and clippy only when Rust or Cargo paths change, using a denylist, or state the real cost.
   - Settled unknown: act sets up the same environment variables GitHub does (act README, Context7 `/nektos/act`), so the `GITHUB_ACTIONS` backstop holds inside act.

12. **Minor:**
   - Contributor `doctor` requires node in L6 but only for `app/` changes in (a); pick one.
   - A hand-run `ci-job changed` misses new untracked files; add `git ls-files --others --exclude-standard`. The pre-push hook is not affected.
   - The research's table of cross-crate reads is incomplete. I found more cross-crate `include_str!` reads and `join("../..")` readers, for example `hylla-doc/src/gate.rs:650` and `hylla-test-support/src/fixture_server.rs:398`. Those checked are covered by `rdeps` today, but the list must come from the scanner, never from prose.
   - A git hook started from a GUI git client does not read `.zshenv`. Under maintainer that is a loud FAIL; document it.

Files:
- /private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/32433e49-02dd-46b0-a0c4-97c1a8b0620b/scratchpad/ciscope/DESIGN.md (reviewed)
- /Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-config/tests/effort_domain_is_one_domain.rs
- /Users/evanschultz/Developer/hylla/hylla/main/xtask/src/ci_job.rs
- /Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-mcp/src/tools/ingest.rs
- /Users/evanschultz/Developer/hylla/hylla/main/rust-toolchain.toml