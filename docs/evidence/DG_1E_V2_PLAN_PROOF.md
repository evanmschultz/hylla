## VERDICT: SUPPORTED — node `DG-1e-v2-plan-qa-proof` (grading `DG-1e-v2`, `qa_phase=plan`)

Not recorded to any node: brief forbids writing under `docs/`. Orchestrator lands the outcome.

**Graphify-first:** `graph_stats` (21130 nodes) → `query_graph "RunComposition WorkflowAgentSpawner AuditDb"` → located `RunComposition` `crates/hylla-runtime/src/lib.rs:310`, `WorkflowAgentSpawner` `crates/hylla-harness/src/workflow.rs:224`, `AuditDb` `crates/hylla-audit/src/lib.rs:88`. All re-derived from bytes.

**My clause:** *"Every clause has a reachable instrument; no semantic capability guarantee is inferred from syntax."* → SUPPORTED.

### Per-clause instrument reachability (VERIFIED against bytes)
| Clause of DG-1e-v2 acceptance | Instrument | Tier |
|---|---|---|
| complete violation set over declared AST population, must be empty | `syn::parse_file` of the two decl files + recursive item walk; population derived from the PRODUCTION files at run time | RANGES (over production set, not a literal copy) |
| unqualified-pub field whose type AST has segment `== AuditDb` | `syn::Visibility::Public` + `PathSegment.ident` equality | reachable |
| any explicit inherent/trait impl method, return-type AST, **regardless of visibility** | `ImplItemFn.sig.output` | reachable — and it is exactly what dissolves DG-1e Q3 (`public \|\| in_trait_impl` was a semantic trait-visibility judgement; v2 replaces it with a syntactic over-approximation) |
| assoc const types + assoc type defs in those impls | `ImplItemConst.ty` / `ImplItemType.ty` | reachable — also closes `impl Deref for WorkflowAgentSpawner { type Target = AuditDb; }`, which the refuted scanner could not see |
| method parameter types excluded | do not visit `sig.inputs` | reachable |
| every nested type traversed (bare-fn in/out, generic args, qualified paths, assoc bindings) | `syn::visit::Visit` walk is complete over syn's AST **by construction** | RANGES/near-UNCONSTRUCTIBLE |
| unreadable / missing / ambiguous / parse failure / unsupported construct = ERROR not empty | `read_to_string` Err, struct-decl count `!= 1`, `parse_file` Err, and a `match syn::Type` whose default/`Verbatim`/`Macro` arm **errors** | reachable, fail-CLOSED |
| sole observable = violation-or-error result | single named observable, DL-241 satisfied | ok |

Design constraint the builder must honour (already named at `DG-1e-v2.json:41`): a bare `syn::visit` default walk satisfies the traversal clause but **not** the unsupported-construct clause — `Type::Macro`/`Type::Verbatim` would be walked to nothing and yield a silent empty result. The two clauses are jointly realizable only with an explicit `Type` match whose default arm errors.

**No semantic capability inferred from syntax:** objective states the syntax-only scope and lists exclusions. The residual semantic prose is routed, not stranded: `DG-1c-DOC.json:18-25` owns `crates/hylla-runtime/src/lib.rs`, `production_compose.rs` and `drive_leg_audit_route.rs` and requires "contains no universal no-route or engine-only-writer claim". Ordering is sound: `DG-1c-DOC` ← `DG-1c-REGRESSION` ← `DG-1e-v2-build-qa-{proof,falsification}` ← `DG-1e-v2`, so the shared file `drive_leg_audit_route.rs` is transitively serialized. Blockers `DG-SEAL-v2`(pending) `DG-1c-v2`(in_progress) `DG-1d`(complete) `DG-1e`(complete) `DG-1e-DOC`(complete) all exist; acyclic.

**Plan is satisfiable on real bytes** (so the oracle is not dead on arrival): `lib.rs:310-336` — six pub fields, none naming `AuditDb`; **zero `impl RunComposition` blocks anywhere in `lib.rs`** (`rg '^\s*impl\b'` → only `AdmittedRun`, `RunAdmission for AdmittedRun`, `RuntimeError`). `workflow.rs:224-229` — `audit: AuditDb` private; `new`→`Self`, `recover`→`Result<RecoveryReport, PromoteError>`, `AgentSpawner::spawn`→`impl Future<…>`. Violation set is empty today.

**syn version claim VERIFIED:** `Cargo.lock:4949-4951` `syn 2.0.118`. No workspace crate declares `syn` directly today (`rg` over all `Cargo.toml`) — this is a NEW direct dev-dependency edge.

### Findings
- **MAJOR — sizing is zeroed, not stated.** `DG-1e-v2.json:30-35` = `prod_symbols 0, prod_loc 0, test_loc 0, prod_files 0`. prod counts are correctly 0 (no production path), but the droplet **rewrites `crates/hylla-runtime/tests/drive_leg_audit_route.rs`, currently 706 lines** (`wc -l`, VERIFIED). `test_loc: 0` is false, not merely absent. Per DL-241 a count is never a veto — the planner still owes the statement. *OWED NON-WRITABLE FIELD EDIT:* set `sizing.test_loc` to the planner's real estimate for the syn rewrite (current file 706 lines is the anchor); leave `prod_*` at 0.
- **MINOR — new external dependency assigned to the builder.** `validation_plan[0]` tells the builder to add `syn` to `crates/hylla-runtime/Cargo.toml`. HYLLA §2: agents never acquire external deps (surface to orch); the pin owes a `WHY` comment at the manifest line and a recorded yank/RUSTSEC/date verification (DL-305). Neither is in the validation plan. Suggest the orchestrator perform the add, or the plan add a clause requiring the `WHY` comment + advisory check.
- **MINOR — the stated coverage limit omits one shape inside its own wording.** Population = "explicit impl items … written in their two declaration files"; exclusions list macro expansion, alias resolution, blanket impls, impls in other files, dependency internals, transitive value reachability. **A trait-DEFAULT-provided item is not named**: `impl SomeTrait for WorkflowAgentSpawner {}` (empty body, trait supplies `fn audit(&self) -> AuditDb`) is an impl explicitly written in the file whose *item* is not, so the instrument does not reach it and the exclusion list does not say so. The word "explicit" carries it implicitly; make it explicit.
- **NOTE — firing control.** No mutation-response step (DG-1e's falsification plan had one at its `validation_plan[4]`). The fixture shapes at `DG-1e-v2.json:40` (fn-ptr return with nested generic comma, `extern` methods, private traits, assoc items, `AuditDb`-as-substring identifiers) ARE positive controls that must REPORT, so the policy is not `is_none`-shaped. Adequate; the build-QA falsification twin should still drive a bypass.
- **NOTE — zero impls on `RunComposition` is the true current state.** "fail on missing or ambiguous targets" applies to the **struct declaration**, not to impl blocks; a builder reading it as "≥1 impl required" would error on correct bytes.

### Process
No tests run: target is a `qa_phase=plan` node, status `pending`, no diff exists; its `validation_plan` belongs to the build node and running it would hold the cargo lock against siblings. Read-only throughout; no git mutation; nothing written under `docs/`. **No instruction preferring shell I/O over `Read`/`rg` was received this session** — I received only two planner/QA-gate refusals of commands containing `cd`, which I complied with by re-issuing with absolute paths.

Files load-bearing to this verdict: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-1e-v2.json`, `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-1c-DOC.json`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/tests/drive_leg_audit_route.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/lib.rs`, `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-harness/src/workflow.rs`.
