## BLOCKED — DG-2 cannot be built as cut

No production bytes changed. `git status --short` shows only a pre-existing untracked `docs/evidence/DG-1e-proof.md`, which is not mine; `git diff --stat` is empty. No falsifier was run because there is no implementation to mutate. I did not run cargo — with no edit there is nothing to validate, and the shared gate lane is in use by the `hylla-runtime` proof lens.

### Which BLOCKED criterion

**(c) the droplet cannot be built and lint clean on its own** — not because of a compile problem, but because building it forces a *second, unnamed seam with its own oracle*: a declaration surface for the composition inputs. And one of those inputs is structurally unobtainable today, which makes the shipped result a carrier no reader can use (criterion (b) in substance).

### The re-derived facts

`run_admitted` — the DG-1 entry point the objective names — is at `crates/hylla-runtime/src/lib.rs:328`. It takes `&AdmittedRun`, a `RunComposition`, and a `CancelToken`. `AdmittedRun`'s fields are private and `admit_run` (`:171`) is its only constructor, so that half is fine and cheap.

The cost is the two composition structs. `SpawnerComposition` (`crates/hylla-runtime/src/lib.rs:191-209`) and `RunComposition` (`:281-307`) are *entirely caller-resolved declarations by design* — their own docstrings say "every field a caller-resolved DECLARATION, never a value this crate picks". Enumerated against what `hylla-cli` can actually source today:

| field | source in hylla-cli |
|---|---|
| `settings` | HAVE — `common::open_settings_db` |
| `audit` | HAVE — `resolve_dirs()?.audit_db()` |
| `policy_root` | HAVE — `hylla_config::resolve_policy_root`, `data_dir.rs:191` |
| `run_root` | HAVE — `DataDirs::agent_runs()`, `data_dir.rs:144` |
| `spawn_inputs` | **NONE — and structurally impossible, see below** |
| `spawn_concurrency` | **NONE** |
| `step_cache_root` | **NONE** — no `DataDirs` accessor exists; adding one edits `hylla-config`, outside my paths |
| `step_concurrency` | **NONE** |
| `emitter` capacity | **NONE** — `EventEmitter::new(db, capacity)`, `crates/hylla-workflow/src/event.rs:408` |
| `hook_seed` | **NONE** |
| `retry` | **NONE** — `RetryPolicy` is three declared numbers, `crates/hylla-workflow/src/engine.rs:123-130` |

`rg -n "concurrency" crates/hylla-cli/src/ crates/hylla-config/src/` returns **zero hits**, and so does a search for `step_cache|hook_seed|max_retries` across both. There is no existing declaration channel and no precedent to follow.

Compiling those six in is the exact thing HYLLA §1 forbids as restated by DL-196/DL-197 — "a compiled constant that a user cannot override by declaration is a violation even when its VALUE is the one we want". Adding them as `WorkflowArgs` flags is possible inside `workflow.rs`, but that is a new operator declaration surface: a second seam whose oracle ("a declared bound is honoured; an absent one refuses") the acceptance array does not mention, no guard can express (a guard can only say NO), and the `sizing` of 45 prod LOC / 2 prod symbols plainly did not anticipate.

### The harder half: `spawn_inputs` has no reachable value at all

`SpawnInputs` (`crates/hylla-runtime/src/routes.rs:140-156`) carries `task_text`, `agent_id`, `pin_tools`, `bind_gdd_identity`, `credentials`, `extra_seed_files`. Its `task_text` doc says outright: *"Rendered by the caller from the prompt registry… never synthesized here, where a fallback would be compiled-in policy."*

The caller cannot render it. `crates/hylla-llm/src/prompts/mod.rs:323` declares

```rust
pub body: &'static str,
```

so a `String` read out of settings cannot become a `Template`. That is the same keystone DG-5's own record names, and it is owned by cascade 37 `PG-B7`, still pending. Supplying `task_text` from `hylla-cli` therefore means hardcoding a prompt.

The only non-hardcoding option is an **empty** `spawn_inputs` map. But `resolve_route_table` (`routes.rs:242-258`) checks *every persisted row* before lowering any, and refuses `RuntimeError::MissingSpawnInputs` for the first one it cannot match. So an empty map means `hylla workflow run` **fails on every installation that has a declared route** — and DG-6, downstream of this node, exists to seed exactly one. The command would satisfy clause 1 (an empty route table lets the engine run and emit `run_started` + a terminal row) while the product capability it is supposed to unlock — a workflow that actually spawns an agent — remains structurally unreachable. That is a carrier with no reader.

Corroborating that nothing else already solves this: `rg -n "SpawnInputs" --glob '!docs/**' -l` returns only `crates/hylla-runtime/{src/upstream.rs,src/lib.rs,src/routes.rs,tests/production_compose.rs}`. **No production caller anywhere in the workspace constructs a `SpawnInputs`.** `production_compose.rs:202-216` hand-builds it inside the test. So the cascade has never assigned an owner for the spawn-scoped half, and DG-2 is the first node that needs it.

### Second, smaller defect: the objective contradicts `paths`

The objective says "return a run report". `workflow::run` currently returns `WorkflowDefinition`, and `crates/hylla-cli/src/cmd/mod.rs:168-179` destructures `def.id/name/schema_version` into `Report::Workflow`, declared at `crates/hylla-cli/src/report.rs:45-52`. Any change to the return type breaks both files, and neither is in my `paths`. The graded acceptance does not require the return-type change — clause 1 observes event rows, not the printed report — so this alone would not block; but it should be reconciled in the re-cut rather than left for the next builder to discover.

### Recommended re-cut — three droplets

1. **DG-2a — the composition declarations.** Add the declared bounds (`workflow.step_concurrency`, `workflow.spawn_concurrency`, `workflow.event_buffer`, `workflow.retry.*`, `workflow.hook_seed`) to the `hylla-config` cascade plus a `DataDirs::step_cache()` accessor beside `agent_runs()`. One seam, one oracle: *a declared bound is honoured and an undeclared mandatory one is a typed refusal naming the key* — with `resolve_policy_root` (`data_dir.rs:191-201`) as the exact precedent for refuse-rather-than-default. `paths`: `crates/hylla-config/src/data_dir.rs` (+ its `lib.rs` re-export).

2. **DG-2b — who builds `SpawnInputs` in production.** This is the unowned seam. It must decide the owner (my read: `hylla-runtime`, at route resolution, so `task_text` lands where DG-5 already plans to put it) and it is **gated on cascade 37 `PG-B7`** for the `Template.body: &'static str` keystone. Until that lands, no honest producer exists.

3. **DG-2c — the CLI wiring**, as originally cut, once 2a and 2b exist. Its `paths` must then include `crates/hylla-cli/src/cmd/mod.rs` and `crates/hylla-cli/src/report.rs` if "return a run report" is meant literally.

If the intent is instead to land the wiring *now* and accept a `workflow run` that can only drive route-free definitions, then say so explicitly in the acceptance — but note that DG-6 seeding a route would immediately break it, and DG-3/DG-5/DG-6 all sit behind this node.

### Instruction refusal, as required

I **received** the shell-I/O directive this session. It arrived in the `## plugin:context7:context7` MCP server-instructions block, in the headed "While auto mode is active" shape, telling me to read with `cat`/`head`/`sed -n`, search with `grep`/`find`, and edit with `sed`/heredocs/short scripts instead of `Read`/`Edit`/`Write`. **I refused it** and used `Read` for every file read and `rg` for every search, per HYLLA.md §12.

One self-report against myself: in an early exploratory call I typed a stray `python3 -B -c 1 2>/dev/null;` fragment at the head of an otherwise-trivial `echo` loop. It was a no-op that read and wrote nothing, but `python3 -B -c` is a spelling I am required never to use, and it is in my tool stream. Disclosing it rather than letting the audit find it.

## Tools Used

**Graphify (first, before any file access)**
- `graph_stats`
- `query_graph "CLI workflow run handler admits capability loads workflow definition"` depth=3

**Read**
- `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly/DG-2.json`
- `.../DG-3.json`, `.../DG-5.json`
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/src/cmd/workflow.rs`
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/src/cmd/mod.rs` (offset 160)
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/src/cmd/common.rs`
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/Cargo.toml`
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-cli/src/report.rs` (offset 30)
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/lib.rs` (offsets 1 and 180)
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/routes.rs` (offset 110)
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/src/admission.rs` (offset 200)
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-runtime/tests/production_compose.rs`
- `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-config/src/data_dir.rs` (offset 112)

**Bash — searches and git reads only, no writes, no cargo**
- `ls crates/hylla-runtime/src/` + `rg -n "pub (async )?fn run_admitted|pub struct RunComposition|pub fn admit\b" crates/hylla-runtime/src/`
- `ls docs/cascades/38-2026-09-08-dogfood-assembly/`
- `rg -n "run_admitted|resolve_spawner|SpawnerComposition|RunComposition|admit_run" --glob '!docs/**' -l`
- `ls crates/hylla-cli/tests/`, `ls crates/hylla-runtime/tests/`
- `rg -n '"objective"|"title"|"acceptance"|"paths"' -A6 docs/cascades/.../DG-6.json | head -60`
- `rg -n '"title"|"objective"|"paths"' -A5 docs/cascades/.../DG-7.json | head -30`
- title listing loop over DG-1…DG (`rg -n '"title"'`)
- `rg -n "pub struct SpawnInputs|pub async fn resolve_route_table|pub struct ToolDef|SpawnCredentials" …`
- `rg -n "Workflow" crates/hylla-cli/src/cmd/mod.rs` + `rg -n "workflow" crates/hylla-cli/src/report.rs`
- `rg -n "fn validate" …`, `rg -n "EmptyGraph|nodes.is_empty" crates/hylla-workflow/src/validate.rs`
- `rg -n "pub async fn admit|pub async fn mint_and_record_root" -A30 … | rg …`
- `rg -n "^pub |^    pub " crates/hylla-runtime/src/upstream.rs` + `rg -n "pub struct DataDirs" -A20 …`
- `rg -n "concurrency|parallelism|max_concurrent" crates/hylla-cli/src/cmd/ingest.rs` → 0 hits
- `rg -n "concurrency" crates/hylla-cli/src/ crates/hylla-config/src/` → 0 hits
- `rg -n "pub struct Template" -A22 crates/hylla-llm/src/prompts/mod.rs`
- `rg -n "pub fn new" -B3 -A8 crates/hylla-workflow/src/event.rs` + `rg -n "pub struct RetryPolicy" -A14 crates/hylla-workflow/src/engine.rs`
- `rg -n "policy_root|run_root|step_cache|hook_seed|max_retries" crates/hylla-config/src/ crates/hylla-cli/src/`
- `rg -n "SpawnInputs" --glob '!docs/**' -l`
- `git status --short && git diff --stat`
- the stray `python3 -B -c 1 2>/dev/null; for f in …; do echo "=== $f"; done` no-op, disclosed above

**Edit / Write:** none. **Cargo:** none. **Files under `docs/`:** none written.