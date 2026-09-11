VERDICT: 1 CONFIRMED · 0 REFUTED · 2 PARTLY · 0 UNVERIFIED

## PARTLY — Claim 1

All four record facts are confirmed:

- `HC-SEAL` is `complete`, blocks on both HC-R3 twins, and has outcome timestamp `2026-09-10T14:59:35Z`: `docs/cascades/44-2026-09-08-hardcode-conformance/HC-SEAL.json:11-18,41-47`.
- Both twins were created later, at `2026-09-10T16:07:12Z`, and are `failed` with `refuted` outcomes. Their evidence reports 2 and 4 BLOCKING findings respectively: `HC-R3-plan-qa-proof.json:5,11,33-38` and `HC-R3-plan-qa-falsification.json:5,11,33-38`.
- `HC-R3-2` is `complete` while listing `HC-R2-12` as its blocker: `HC-R3-2.json:11-15`.
- `HC-R2-12` is still `pending`: `HC-R2-12.json:9-16`.

But “the seal was lifted over a refuted plan” is the wrong explanation. Methodology §9 says a failed blocker seals a dependent shut; it cannot lift it: `docs/CASCADE_METHODOLOGY.md:1090-1098`. The seal’s outcome predates the twins’ creation by 68 minutes, so those edges could not have existed when the seal completed. They were attached afterward. That is retrospective history rewriting, exactly the class described at `docs/HANDOFF.md:21-26` and prohibited by transition persistence at `docs/CASCADE_METHODOLOGY.md:1383-1389`.

There was nevertheless a real DL-212 violation, distinct from the corrupted seal history: **HC-R3-2 was built against an ungraded HC-R3 plan.** DL-212 requires both lenses to pass before any builder: `docs/CASCADE_METHODOLOGY.md:644-648`.

The ordering is independently visible in Git:

- HC-R3-2’s implementation landed in `784060bb` at `2026-09-10T09:21:30-07:00`.
- The falsification evidence landed in `e7d5b67f` at `11:02:03-07:00`.
- The proof evidence landed in `11224289` at `11:13:49-07:00`.
- Both reviews discuss HC-R3-2 as already complete: `docs/evidence/HC_R3_PLAN_PROOF.md:34-48` and `docs/evidence/HC_R3_PLAN_FALS.md:41-47`.

HC-R3-2 is the only completed HC-R3 build; the other HC-R3 build records remain pending at their respective line 11.

Therefore:

- **Current seal-over-failed-twins appearance:** history rewritten after completion, not a seal lifted through failed blockers.
- **Actual builder-before-plan-QA breach:** confirmed, builder node **HC-R3-2**.
- Whether the `HC-R2-12` edge itself existed when HC-R3-2 dispatched is **UNVERIFIED** because cascade records are gitignored and retain no revision history for that field.

## CONFIRMED — Claim 2

The capability regression is confirmed, with one correction about why deserialization fails.

- The only production call to `WorkflowDefinition::load_declared` is the CLI: `crates/hylla-cli/src/cmd/workflow.rs:197-201`. The other direct call is test code at `crates/hylla-workflow/tests/e2e_golden.rs:565`.
- HTTP still typed-deserializes the raw body into `WorkflowDefinition` before persistence and reads with plain `load`: `crates/hylla-fe-api/src/bin/devserver.rs:1651-1664,1677-1686`.
- Tauri does the same: `app/src-tauri/src/settings_cmds.rs:622-635,677-687`.
- Current `Node` has exactly five variants—`Agent`, `Parallel`, `Pipeline`, `Conditional`, and `Loop`: `crates/hylla-workflow/src/def.rs:101-158`.

The correction: an unknown `kind: "judge"` or `kind: "composite"` is rejected by the enum’s five-variant tagged vocabulary. `deny_unknown_fields` rejects extra fields on an otherwise recognized variant; the tests demonstrate that distinction using `kind: "agent"` plus `junk`: `crates/hylla-workflow/src/def.rs:737-768`. Composite declarations work only when raw JSON is lowered before typed deserialization: `crates/hylla-workflow/src/def.rs:419-435`.

The recompile claim is also confirmed:

- The only production `insert_json` call is inside `CompositeLibrary::shipped`: `crates/hylla-workflow/src/def.rs:389-410`.
- That method iterates two compile-time `include_str!` assets: `crates/hylla-workflow/src/def.rs:372-375`.
- Direct user-file `insert_json` calls exist only in tests: `crates/hylla-workflow/tests/e2e_golden.rs:629,668`.
- No production path loads stored composites into the library. Consequently a new or changed composite still requires rebuilding the binary.

`judge` was declarable over both transports before `80923418`:

- `git show 80923418^:crates/hylla-workflow/src/def.rs:95-129` shows `Judge` and `Fusion` as accepted `Node` variants.
- The historical HTTP path deserialized to `WorkflowDefinition` and persisted it: `80923418^:crates/hylla-fe-api/src/bin/devserver.rs:1642-1663`.
- The historical Tauri path did likewise: `80923418^:app/src-tauri/src/settings_cmds.rs:622-647`.
- The historical persistence gate validated and stored accepted definitions: `80923418^:crates/hylla-workflow/src/lib.rs:139-165`.
- The Tauri commands were registered: `80923418^:app/src-tauri/src/lib.rs:350-355`.

## PARTLY — Claim 3

`docs/HANDOFF.md` is modified. `git diff --numstat` reports 20 additions and 23 deletions, grouped into the three named subjects: MD-4, the §2 lane material, and HC-R3.

### Changed MD-4 passage

The developer disposition is confirmed as intent: embeddings must fail loudly, any untimed constructor is a defect, and tests use a short timeout: `HYLLA.md:297-305,676-685`.

It is not implemented. The current function still accepts only an `Arc<dyn Embedder>` and installs no `Duration`: `crates/hylla-llm/src/bounded.rs:37-46`. Thus “the hatch takes a short Duration and the guarantee becomes absolute” is true only as the ruled fix, not as current code.

The old MD-4 record still carries the withdrawn “make test doubles unreachable” framing: `docs/cascades/17-2026-08-28-mv-defects/MD-4.json:8-9`. No later live record found by the full cascade search owns `from_untimed_for_tests`. However, MD-4 itself is now terminal: `status: failed` at line 10 and `verdict: closed-by-developer` at lines 96-102.

### Changed lane passages

Confirmed now:

- `git branch` returns only `main`.
- `git worktree list --porcelain` returns the bare root and this `main` worktree.
- The preserved test exists at `docs/evidence/WA0_workflow_autonomy_start.rs.txt` and no runnable `crates/hylla-cli/tests/workflow_autonomy_start.rs` exists.
- WA-0 owns that runnable path and is blocked: `docs/cascades/45-2026-09-08-workflow-autonomy/WA-0.json:9-18`.
- DG-2d owns the production `SpawnInputs` work and remains pending: `docs/cascades/38-2026-09-08-dogfood-assembly/DG-2d.json:8-20`.
- The CLI still supplies an empty production map: `crates/hylla-cli/src/cmd/workflow.rs:227-238`.
- The post-commit hook launches `_rebuild_code` using the committing checkout’s current directory/root: `../hooks/post-commit:121-159,185-194`.
- Cascade records are ignored: `.gitignore:115-119`.

The historical pre-deletion measurements are recorded at `docs/evidence/THREE_CLAIM_VERIFICATION_2026-09-10.md:95-125`, but cannot now be independently repeated because the lane refs and worktrees were deleted. The deletion date and developer consent are therefore **UNVERIFIED from durable Git bytes**.

“Nothing was lost” is also **UNVERIFIED**, not confirmed. The retained evidence explicitly excludes expired/unreachable history and ignored lane artifacts from its proof: `docs/evidence/THREE_CLAIM_VERIFICATION_2026-09-10.md:116-117`. Preservation of the one discovered source file is confirmed; universal absence of any lost bytes is not.

### Changed HC-R3 passage

Confirmed:

- HC-R3’s current acceptance explicitly names both declaration reachability and no-recompile behavior: `docs/cascades/44-2026-09-08-hardcode-conformance/HC-R3.json:37-39`.
- Both plan-QA twins are failed/refuted with BLOCKING findings.
- The current seal record is complete over them.
- HC-R3-2 built before those reviews completed.

The phrase “which is a DL-212 barrier breach” conflates two events. The HC-R3-2 dispatch was a real DL-212 breach; the seal’s late blocker edges are history rewriting.

### Other false or stale HANDOFF sentences

- `docs/HANDOFF.md:146-151`: “do NOT close MD-4” / “not a settled node” is stale as node status. MD-4 is now failed and closed by developer: `MD-4.json:10,90-102`. The underlying code defect remains unimplemented.
- `docs/HANDOFF.md:152`: “EV-CASDRIFT … the node is LIVE” is false as record state. It is terminal `failed`: `docs/cascades/29-2026-09-01-endpoint-validity/EV-CASDRIFT.json:8-15,61-66`. The product defect itself remains real: non-CAS producers still return `CasDrift` at `crates/hylla-storage-libsql/src/apply.rs:3233-3244`, `vector.rs:827-836`, and `advance.rs:126-134`, while the variant carries only `id` and prose `detail`: `crates/hylla-storage-libsql/src/lib.rs:508-518`.
- `docs/HANDOFF.md:155-156`: routing future disposition through MD-27y is stale. MD-27y is failed and closed by developer: `docs/cascades/17-2026-08-28-mv-defects/MD-27y.json:10,54-71`. Its developer ruling may remain intent; the node is not live ownership.
- `docs/HANDOFF.md:190-191`: cascade 16 is stale as the implementation pointer. Its root is failed and closed by developer: `docs/cascades/16-2026-08-28-community-detection/CD.json:8-12,86-97,113-116`.
- `docs/HANDOFF.md:223-239`: the “actively being built” map is incomplete. It omits pending cascade 49.
- `docs/HANDOFF.md:264`: “This is not a cascade yet” is false. `docs/cascades/49-2026-09-11-pin-freshness/PF.json:2-11` is the pending cascade for exactly the GitHub Actions, Rust, Node, pnpm, and FE-pin work described at HANDOFF lines 253-267.
- `docs/HANDOFF.md:157-160,197-202`: the categorical “nothing is lost” wording exceeds its own evidence and should be narrowed to the one preserved source file and retained reachable history.

Graphify calls: 2
