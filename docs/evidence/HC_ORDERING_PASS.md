OPUS FALLBACK PLANNER

**FAIL count: 82 → 14.** (`problems=82 advisories=22` → `problems=14 advisories=22`)

## Edges added — ONE, not fifty-two

`HC-R3-2 <- HC-R2-12` | HC-R3-2 mutates `crates/hylla-settings/src/{migrate,composite,lib}.rs`; `crates/hylla-workflow/Cargo.toml:21` takes `hylla-settings` by path, `app/src-tauri/Cargo.toml:65-70` takes fe-api+settings+workflow, `crates/hylla-cli/Cargo.toml:34,37` takes settings+workflow — so every earlier droplet's `-p`/`--manifest-path` command BUILDS the crate HC-R3-2 mutates. HC-R2-12 is the unique tail of the pre-existing DAG (`R2-12 <- R2-11 <- R2-10 <- R2-9F <- {HC-9, HC-R2-6}`, and HC-9 covers HC-1,2,3,5,7,8,R2-4), and HC-R3-2 is the head of the R3 chain (`R3-2 → 1 → 3 → 4 → 5 → {6,8} → 7 → 9`). One edge therefore orders every R3 leaf after every earlier leaf.

That single edge cleared **all 62 file-sharing FAILs and all 9 seal-reachability FAILs** — the latter because `HC-R2-12 → … → HC-1 → HC-SEAL`, so DL-236's transitive requirement is satisfied without a direct edge onto the complete seal.

**Why not per-pair edges.** The pre-existing tree is already a total order; there is no sibling parallelism among HC-1…HC-R2-12 to preserve. The only parallelism theoretically lost is R3-1/R3-3 running alongside R2-10/R2-11/R2-12 — and that is not real: R3-1/R3-3 MUTATE `hylla-workflow` while R2-10 also mutates it and R2-11/R2-12's commands build it. That is the named mutate-vs-run collision, so the edge is required, not conservative. The genuine parallel pair the R3 planner identified (R3-8 ∥ R3-6/R3-7) is untouched and still runs concurrently.

## Anchors re-derived (written with `anchor`)

| node | symbol | old ref | NEW ref | literal bytes |
|---|---|---|---|---|
| HC-1 | `Node` enum | `def.rs:103` | `crates/hylla-workflow/src/def.rs:107` | `pub enum Node {` |
| HC-1 | schema generator | `def.rs:249` | `crates/hylla-workflow/src/def.rs:241` | `schemars::schema_for!(WorkflowDefinition)` |
| HC-R2-4 | engine hook-limits call site | `engine.rs:1187` | `crates/hylla-workflow/src/engine.rs:1179` | `HookRuntime::new(HookLimits::default()` |

## Stale blocks needing YOUR `replace` (I hold no such verb)

1. `HC-1` — ref `crates/hylla-workflow/src/def.rs:103` (superseded by the new `:107` block)
2. `HC-1` — ref `crates/hylla-workflow/src/def.rs:249` (superseded by the new `:241` block)
3. `HC-R2-4` — ref `crates/hylla-workflow/src/engine.rs:1187` (superseded by the new `:1179` block)

## Anchors I could NOT re-derive — the symbol no longer exists

4. `HC-1` — ref `crates/hylla-workflow/src/engine.rs:1063`, `anchor_text` `Node::Judge { id, inputs } => {`
5. `HC-1` — ref `crates/hylla-workflow/src/engine.rs:1067`, `anchor_text` `Node::Fusion { id, inputs } => {`

`rg 'Node::Judge|Node::Fusion'` over `def.rs` and `engine.rs` returns **zero hits**, and `rg -i composite` over `engine.rs` returns **zero hits** — HC-1 removed both variants and moved composite handling entirely into `def.rs`, where lowering happens before the engine sees the graph. There is no line these two can point at. Re-anchoring them to whatever now sits at 1063/1067 (`Node::Parallel`, `Node::Pipeline`) would silently change what the record asserts, which you forbade. **DELETE both; if you want the referent preserved, the successor construct is `crates/hylla-workflow/src/def.rs:432` — `pub fn resolve(&self, declaration: &Value) -> Result<WorkflowDefinition, CompositeError> {` — label `CompositeLibrary::resolve`.**

## Anchor I could not WRITE — tool limit, not a byte problem

6. `HC-3` — ref `crates/hylla-workflow/src/engine.rs:1126`. **Re-derived: the line is now `crates/hylla-workflow/src/engine.rs:1118`**, literal bytes `.invoke(HookKind::Predicate, expr, input)`. `node.py anchor --context-block` splits its key=value pairs on commas, and this `anchor_text` contains two. Needs `--context-block-file` or `replace`. This also clears three `HC-3*` advisories.

## Terminal records — re-derived, NOT written (they are `failed`, ordering and repair both moot)

- `HC-4` ref `engine.rs:1187` → now **`engine.rs:1179`**, `let rt = HookRuntime::new(HookLimits::default(), seed);`
- `HC-11` ref `devserver.rs:2907-2908` → now **`devserver.rs:2910`**, `fn cors_layer_is_the_terminal_call_of_the_only_router_construction() {`

## The remaining 14 FAILs, none of them mine to fix

- 1 — `HC-SEAL` missing `HC-R3-plan-qa-falsification` / `HC-R3-plan-qa-proof`. Yours: the twins do not exist yet, and `block` onto a nonexistent id is not something I should mint. **Note the ordering consequence: the seal is already `complete`, so adding these blockers re-opens a satisfied barrier.**
- 1 — `HC-1-build-qa-falsification` blocked on FAILED `HC-1-build-qa-proof`. Needs `node.py rerun`.
- 3 — bare `lib.rs:233` in `HC-R3-1` + both twins. Needs `replace`; the intended file is `crates/hylla-workflow/src/lib.rs:233`.
- 7 — the stale/unresolvable anchor blocks listed above (items 1-6 plus `HC-4`/`HC-11`).
- 1 — `UNANCHORED CITATIONS`: 24 citations across 9 nodes, **all in the `HC-R3*` tree's own `objective`/`acceptance` prose**. This is the R3 planner's owed work, not anchor drift: each needs its cited bytes verified and a covering `context_block` minted, and 11 of the 24 are bare filenames (`def.rs:373`, `devserver.rs:1615`, `Cargo.toml:5`) that must first be qualified to a full path — a `replace` verb I do not hold. I did not guess any of them.

## Verbs called

`block` ×1, `anchor` ×2. No `unblock` was needed. No source file, no doc, no git, no cargo, no build command, nothing under `crates/hylla-settings/`. I read `crates/hylla-settings/*` only through `rg` on `Cargo.toml` manifests — never opened a `.rs` file in that crate.

**I received no mid-session instruction preferring shell tools over the built-ins.** All reads were `Read`/`Grep`; the one redirect I attempted was refused by the DL-211 gate and I did not route around it.
