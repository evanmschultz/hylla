# Verification of three challenged claims — 2026-09-10

Working root: `/Users/evanschultz/Developer/hylla/hylla/main`. Examined main at `24fe9555bcbc488e76ae8a4cc94cd48f8841e84a`. Verdicts below derive from source and Git, not cascade verdicts or objectives.

Method: Graphify queries preceded subsystem source inspection, beginning with `graphify query "test-doubles test_doubles_guard hylla_ingest testing CasDrift apply_cas advance workflow_autonomy_start lane-a" --budget 2500`. Further queries covered the vector/overlap paths and embeddings fixture. Graphify located `testing.rs`, `test_doubles_guard.rs`, and `advance.rs`; its truncated results were navigation only, never absence evidence. It reported 21,481 nodes and package/skill skew (0.9.55/0.9.54). No graph rebuild or extraction was performed; query token budgets are not measured model token cost, which was not exposed.

No Cargo command, test, listener, or Git mutation was run. Shell reads used `sed -n`, `head`, and `rg`; no plain `grep`, Python command, or suppressed search errors supplied evidence. Broad truncated output was followed by narrower reads where needed. Exploratory searches also named nonexistent `error.rs`, `vectors.rs`, and `xtask/src/ci.rs`; those errors were visible and supplied no absence finding. Full individual manifest reads supplied the census below. **No instruction preferring shell I/O over available dedicated tools was received in this session; there was no such instruction to refuse.** HYLLA.md:1096 describes that instruction as a refusal policy, not an instruction to follow it. The user's explicit shell-read allowance governed reads; the dedicated patch tool wrote this sole evidence file.

## Claim 1 — test doubles and “MD-4 needs no code work”

**PARTLY.** The default binary build is supported by the declared dependency graph; the claimed universal compiler guarantee is false. The fixed-vector fixture is appropriate for limited supporting tests. Neither that fact nor the manifest guard proves there is no build-time escape hatch, or that every release artifact excludes its code.

**(a) Resolver separation: holds narrowly; unconditional exclusion does not.** `Cargo.toml:2` explicitly selects resolver **3**. `crates/hylla-cli/Cargo.toml:22` depends normally on ingest without features. Ingest declares `test-doubles = ["hylla-llm/test-doubles"]` at `crates/hylla-ingest/Cargo.toml:44`, and enables it through its self dev-dependency at line 50. The other enabling dependency entries are dev entries, listed below. There is no default feature enabling it in these manifests. The actual size-check build recipe is `cargo build --release -p hylla-cli` at `xtask/src/size.rs:234`.

Resolver 2 separates dev-dependency features **unless the dev dependencies are being built**; tests/examples and `cargo build --all-targets` can unify them. Resolver 3 retains this feature behavior and changes Rust-version preference. Therefore an ordinary binary-only release build with no feature opt-in is expected to exclude the fixture, whereas a workspace build including test targets has different feature inputs. `--release` does not itself exclude features. These are resolver deductions, not an executed Hylla build. [Cargo resolver documentation](https://doc.rust-lang.org/cargo/reference/resolver.html#feature-resolver-version-2).

There is a concrete source-level counterexample to “cannot compile it”: `crates/hylla-ingest/src/lib.rs:34` gates the public module solely on `feature = "test-doubles"`, with no release-profile exclusion. A release build selecting the workspace and `--all-features` selects that feature; an explicit feature selection can also enable it. The permitted same-name forwarding reaches the LLM feature. Cargo explicitly exposes those command-line selections. [Cargo feature options](https://doc.rust-lang.org/cargo/reference/features.html#command-line-feature-options).

The lockfile does **not** close the empirical question: `Cargo.lock:2575` records ingest, including its self dev-dependency and test support, and `Cargo.lock:2610` records LLM with test support. Those package lists do not record a particular binary's active feature set; lock resolution and compilation feature selection are separate. [Cargo lockfile feature resolution](https://doc.rust-lang.org/cargo/reference/resolver.html#features).

**Empirical verdict: OPEN.** No release build or artifact inspection was performed, as instructed. Enabling a Rust module during compilation does not prove its unused functions survive linking into the final `hylla` executable. The release profile strips symbols and enables thin LTO (`Cargo.toml:116`). Thus this pass does not claim either measured presence or measured absence of `hylla_ingest::testing` in a release executable. The comments asserting structural impossibility at `crates/hylla-llm/Cargo.toml:24`, `crates/hylla-ingest/Cargo.toml:42`, and `crates/hylla-llm/src/bounded.rs:39` exceed the evidence.

**(b) The guard is a bounded manifest policy, not Cargo feature-resolution enforcement.** Reading its implementation, rather than its opening description, establishes:

- `xtask/src/test_doubles_guard.rs:204` recursively enumerates manifests in the supplied root. It skips directories named `target`, `node_modules`, and `.git` (`:189`), does not descend symlinked directories, and does not resolve out-of-tree workspace members. An excluded but in-tree Tauri manifest is still scanned.
- `:252` reads and parses TOML; parse failures become violations. `:142` rejects an empty manifest sweep. `:388` also reports malformed feature-list shapes where the policy applies. Dev feature lists are allowed even when malformed; Cargo, not this guard, would reject their invalid shape.
- `:481` treats root `patch`/`replace` as production; otherwise the outermost dependency-kind component decides. Normal/build/target dependency entries enabling the named feature are refused. Workspace dependency entries are conservatively refused even if inherited only as dev dependencies. Dependency renaming does not change that decision.
- `:495` matches exactly `test-doubles` or a string ending `/test-doubles`, including weak forwarding. `:355` refuses such enables under other `[features]` keys, including `default`, **but allows the `[features].test-doubles` declaration/forwarding itself**. `:402` allows dev-dependency enables. `:344` excludes package/workspace metadata subtrees. Unrelated feature names and non-enabling strings are not violations.
- It does not inspect build command flags, decide which test targets are being built, resolve the external dependency graph/defaults, or inspect linked executables. An outside consumer and explicit CLI feature activation are outside this scan. The dispatch at `xtask/src/main.rs:57` calls this check; an ordinary Cargo build is not automatically intercepted by it.

The manifest scan found the currently declared enabling dependency entries only in dev sections: ingest self and LLM (`crates/hylla-ingest/Cargo.toml:46`, `:50`, `:54`), enrich (`crates/hylla-enrich/Cargo.toml:25`, `:32`), fe-api (`crates/hylla-fe-api/Cargo.toml:56`, `:61`), MCP (`crates/hylla-mcp/Cargo.toml:44`, `:48`), and Tauri (`app/src-tauri/Cargo.toml:76`, `:81`). Feature declarations/forwarding are at LLM `:28`, ingest `:44`, and fe-api `:50`. This is a source census, **not a reported execution or PASS of the xtask guard**.

**(c) “No downstream crates”: unsupported; its proposed proof partly points the other way.** Every one of the 26 `crates/*/Cargo.toml` files and `app/src-tauri/Cargo.toml` was read in full. None contains a `publish` key, and the root workspace package table does not supply one. Absence of `publish = false` is not a publishing prohibition. [Cargo publishing controls](https://doc.rust-lang.org/cargo/reference/manifest.html#the-publish-field).

All declared `hylla-*` dependency entries in this census have local paths. Strict “path deps only” omits two path-plus-version entries: `crates/hylla-ingest/Cargo.toml:38` and `crates/hylla-concept/Cargo.toml:25`. External dependencies include registry and workspace-inherited dependencies, so “path only” cannot describe the complete dependency graph either. Nothing here proves that nobody consumes a library through Git or a filesystem path. Tauri is itself a separate consuming package: root `Cargo.toml:5` excludes it, and `app/src-tauri/Cargo.toml:65` begins its Hylla dependencies. External downstream usage was not established either way.

The complete census is recorded compactly here. Paths are `crates/<name>/Cargo.toml`, except the last row. Each span was read through its final line; all rows have **no publish key** and **all Hylla dependency entries carry paths**.

| Manifest | Read span |
|---|---:|
| hylla-audit | 1–23 |
| hylla-blob-fs | 1–25 |
| hylla-checks | 1–30 |
| hylla-cli | 1–68 |
| hylla-concept | 1–34 |
| hylla-config | 1–26 |
| hylla-deps | 1–32 |
| hylla-doc | 1–31 |
| hylla-enrich | 1–38 |
| hylla-fe-api | 1–73 |
| hylla-findings | 1–23 |
| hylla-gdd | 1–33 |
| hylla-harness | 1–47 |
| hylla-ingest | 1–61 |
| hylla-llm | 1–40 |
| hylla-log | 1–23 |
| hylla-mcp | 1–56 |
| hylla-model | 1–24 |
| hylla-runtime | 1–58 |
| hylla-search | 1–30 |
| hylla-settings | 1–27 |
| hylla-skill | 1–29 |
| hylla-storage | 1–25 |
| hylla-storage-libsql | 1–28 |
| hylla-test-support | 1–31 |
| hylla-workflow | 1–25 |
| app/src-tauri/Cargo.toml | 1–126 |

The binary and Tauri targets are real declarations (`crates/hylla-cli/Cargo.toml:11`, `app/src-tauri/Cargo.toml:11`). Release automation invokes CLI artifact production at `.github/workflows/release.yml:79` and Tauri at `:175`. That establishes intended artifact producers, not successful publication or absence of library consumers. There is also a feature-gated devserver binary (`crates/hylla-fe-api/Cargo.toml:52`).

**(d) Fixed-vector port double: confirmed in a limited sense. HTTP fixture: confirmed in real code.** `crates/hylla-llm/src/traits.rs:97` defines the `Embedder` port, requiring ordered results and model identity. `crates/hylla-ingest/src/testing.rs:67` implements it in-process: `embed` maps every input to an eight-component vector of `0.125` (`:26`, `:31`, `:45`, `:68`) and returns the declared model (`:72`). It has no HTTP client. `content_embedding_runtime` (`:85`) constructs the real runtime with the real token counter/guard and this injected embedder. Tests at `:116` and `:128` assert declared values and output shape; the helper at `:143` uses real libsql and ingest. These source facts support a deterministic supporting double, not evidence of semantic embedding quality or HTTP timeout behavior.

HYLLA.md:599 permits supporting faithful port doubles, with shared contract locks, while requiring real adapters/models for their respective semantic claims. Merely implementing `Embedder` does not prove every fidelity obligation: the inspected fixture tests do not establish a shared embedding contract suite, and identical output for every input cannot independently prove ordering or model quality. The storage contract suite exported at `crates/hylla-test-support/src/lib.rs:18` is not a certificate for this embedder. The broad adjective “FAITHFUL” must not conceal those limits.

DL-190's fixture relocation intent is at `docs/MVP_DECISIONS_LOG.md:5323`; existence is independently established by `crates/hylla-test-support/src/lib.rs:19` and `crates/hylla-test-support/src/fixture_server.rs:72`: `spawn_fixture_server` binds loopback and writes the supplied HTTP status/body. `crates/hylla-test-support/src/fixture_server.rs:167` implements the repeated `/v1/embeddings` fixture, validating method/path and constructing the requested number of constant vectors. Production-client tests import the shared fixture at `crates/hylla-llm/src/openai_compat.rs:280` and `crates/hylla-llm/src/guard.rs:518`; a CLI ingest test uses the embeddings fixture at `crates/hylla-cli/tests/search_after_cli_ingest.rs:38`. The real bounded client sets both timeouts at `crates/hylla-llm/src/openai_compat.rs:95`. These are wire fixtures, not a real embedding model; none was started in this pass.

**Answer to the developer:** The fixed-vector supporting tests are not themselves a demonstrated vulnerability, and this pass found no declared default production edge turning them on. But we did overstate the boundary: enabling the public LLM feature exposes `BoundedEmbedder::from_untimed_for_tests`, whose entire body wraps any supplied embedder without checking or imposing a timeout (`crates/hylla-llm/src/bounded.rs:43`). The runtime accepts that wrapper (`crates/hylla-ingest/src/embedding.rs:559`). That is a real build-time escape from the claimed timeout-construction guarantee, available to code compiled with the feature; it is not evidence that a user can toggle the feature in an already-built application or that the shipped CLI uses it. The manifest policy protects the ordinary build configuration but does not make the escape impossible. Keep the useful supporting tests; do not close MD-4 on “structurally unreachable.” Enforcing an absolute guarantee would require a code/design change, whereas accepting a deliberately feature-scoped test escape requires an honest narrower guarantee. No release exposure or test-suite PASS was empirically established here.

## Claim 2 — EV-CASDRIFT is stale and closed

**REFUTED.** The error remains used for failures that are not an `apply_cas` stale-anchor comparison. **STALE was the wrong verdict.** These live producers decide the question regardless of any record's status:

| Case | Executable source and path | What the failure means |
|---|---|---|
| Vector sweep multiplication refusal | `crates/hylla-storage-libsql/src/vector.rs:827` detects a repeated `(node_id, embedding start)` in the join and returns `LibsqlError::CasDrift` at `:829`. `sweep_orphan_embedding_windows` calls that reader at `:945`. Ordinary `apply` reaches the sweep through `apply.rs:126`, `:1555`, `:1575`; `promote.rs:386` also calls it. | One embedding fits more than one stored node time window. That is ambiguous stored history, not proof a caller's CAS anchor changed. |
| Node-window overlap refusal | `crates/hylla-storage-libsql/src/apply.rs:3203` queries closed windows for overlap; `:3238` returns `CasDrift`. Ordinary `apply` calls `write_prevalidated_batch` at `:126`, which enables overlap enforcement at `:1561`; `write_batch` calls `apply_node` at `:1629`, which calls the refusal at `:3263`. | An incoming time interval overlaps an existing closed interval. No CAS expectation is required on this path. |
| Working-band scope refusal | `crates/hylla-storage-libsql/src/advance.rs:126` checks `scope.is_corpus()` and returns `CasDrift` at `:128`. Public `advance_working_set` (`:1293`) invokes it for node opens at `:1328` and edge opens at `:1337`, before the transaction/write stages. | The requested working row uses an unsupported scope. This is a request-shape refusal, not concurrent mutation. |

For a concrete ordinary-apply example, `crates/hylla-storage-libsql/src/apply.rs:4034` seeds `[1,5)`, attempts an open window starting at 3, and expects unchanged windows plus `CasDrift`; its assertion inspects `detail` at `:4055`. The vector test similarly inspects both window descriptions in `detail` at `crates/hylla-storage-libsql/src/vector.rs:4917`. These are existing tests read as source, not newly executed proofs.

**Can a caller distinguish overlap from genuine CAS drift without matching text? No, not from this returned error's typed data.** The adapter variant contains only `id: NodeId` and `detail: String` (`crates/hylla-storage-libsql/src/lib.rs:514`). Conversion preserves that exact pair in `StorageError::CasDrift` (`:756`); the port variant likewise has no reason discriminant (`crates/hylla-storage/src/error.rs:446`). A node id does not identify the cause. Knowing which operation was called may narrow possibilities, but does not supply the missing structured reason, especially where shared helpers also run under CAS. The documented instruction to branch on the variant cannot separate causes that share that variant.

The refusals protect data by rejecting bad writes; this finding is about **misclassified errors and the missing typed distinction**, not a claim those refused writes commit. A distinct overlap/scope error or a structured reason is still needed if callers must handle these failures differently. This pass makes no record/status change.

## Claim 3 — branch/worktree state and stranded work

**PARTLY.** All supplied branch measurements are confirmed. No lane has unique committed history, and the only non-ignored untracked source is preserved exactly in main. However, “nothing is stranded” is misleading if it means all authored work has landed in its runnable location: lane-a's test is still untracked as a test and exists on main only as an evidence text file.

`git worktree list --porcelain` confirmed all three lanes and main. Read-only `git log --format=%H` calls counted each direction independently:

| Ref | Measured full commit | Ahead of main | Behind main | Tracked modifications / non-ignored untracked files |
|---|---|---:|---:|---|
| lane-a | `ebed9a652112dc35424073240e815095e9d3219e` | 0 | 24 | 0 / 1 |
| lane-b | `ebed9a652112dc35424073240e815095e9d3219e` | 0 | 24 | 0 / 0 |
| lane-c | `ebed9a652112dc35424073240e815095e9d3219e` | 0 | 24 | 0 / 0 |
| main | `24fe9555bcbc488e76ae8a4cc94cd48f8841e84a` | — | — | Clean at initial measurement; concurrent handoff edit detected at final check |
| origin/main, local tracking ref | `26d436a9420998ab72b64075820079f2f1ed04f5` | — | — | Main is 1 ahead, 0 behind |

The ref bytes were also read directly: `../refs/heads/lane-a:1`, `../refs/heads/lane-b:1`, `../refs/heads/lane-c:1`, `../refs/heads/main:1`, and `../refs/remotes/origin/main:1` (paths relative to the working root). No fetch was performed; `origin/main` is the measured local tracking ref, not a fresh claim about GitHub. Final status additionally showed a concurrent modification to `docs/HANDOFF.md`; this pass did not write or alter that file. Its sole write is this evidence file.

The additional checks that commit counting misses were:

- `git --no-optional-locks -C ../lane-{a,b,c} status --short --untracked-files=all`, run separately for each lane: only lane-a returned `?? crates/hylla-cli/tests/workflow_autonomy_start.rs`. This is **untracked**, not a modification to a tracked test. `git diff` alone would omit it.
- `git stash list --format='%gd %H %gs'`: exit 0, empty output. There is no current stash entry.
- Each lane's branch reflog has creation at `5c821c7d68c2cb9ffecb19e7501ce4967f017162`, then fast-forward to `ebed9a65`; no intervening lane commit. Direct bytes: `../logs/refs/heads/lane-a:1`, `lane-b:1`, `lane-c:1`. Each worktree HEAD reflog additionally has a reset **to the same commit**, not a discarded tip: `../worktrees/lane-a/logs/HEAD:2`, `lane-b/logs/HEAD:2`, `lane-c/logs/HEAD:2`.
- `git log --all --reflog --not main --format='%H %s'`: exit 0, empty output. No commit reachable through current refs or retained reflogs lies outside main's history. Expired reflogs and unreachable objects without retained references are outside this evidence; “nothing was ever lost” would exceed it.
- Status including `--ignored=matching` exposed `.claude/settings.local.json`, `graphify-out/`, and `target/` in each lane. These ignored local/configuration/build areas were not recursively certified as containing no unique bytes. The work-preservation conclusion concerns the discovered source file and retained Git history, not every ignored artifact on disk.

**The lane-a file is preserved exactly.** `git diff --no-index -- ../lane-a/crates/hylla-cli/tests/workflow_autonomy_start.rs docs/evidence/WA0_workflow_autonomy_start.rs.txt` returned **exit 0 and no diff**. SHA-256 of the lane file, the main-worktree evidence copy, and `git show main:docs/evidence/WA0_workflow_autonomy_start.rs.txt` all matched:

```text
d7fa63a005d85055205e260e1d78dd32fd7ef4fb4069c004eec3013d9673184d
```

The copy is 334 lines. Its workflow identifier is at `docs/evidence/WA0_workflow_autonomy_start.rs.txt:35`; the reported-run/event join assertions are at `:296`. The latest commit touching that copy is `df1155c92433373a80a982ad0094fdd9094c880c`, obtained with `git log -1 -- docs/evidence/WA0_workflow_autonomy_start.rs.txt`; the `git show main:...` hash independently proves the bytes are in main's committed tree. No reliance was placed on the handoff's claim that this test compiles or passes.

**Answer:** no unique lane commit or differing source content was found stranded away from main. There **is** authored test work awaiting integration: lane-a holds the runnable-path file, while main preserves exactly the same bytes as evidence, outside the test suite. “Preserved” is confirmed; “landed as a test” is refuted. The earlier conclusion based on commit counts alone did not establish either fact.
