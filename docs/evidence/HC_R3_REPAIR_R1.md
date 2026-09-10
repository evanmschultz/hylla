VERDICT: REFUTED

BLOCKING: release remains blocked by historical seal violations and failed review dependencies. Checker: **99 records, 66 QA records, 12 problems, 16 advisories; RED**.

Applied six explicit blockers and repaired parent scope metadata through absolute-path `node.py`. Reused existing HC-R3-10/11; created no duplicate children. Each pending child retains one oracle; HC-R3-11 owns the successful composed trace.

Both requested graphify queries ran with `--budget 1300`; truncated maps were followed by source-byte verification. No cargo commands run, no tests selected or claimed passing. No mutations; final `git status --short` shows unrelated concurrent work.

**HC-R3-1 — replacement fields**
```json
{"blocked_by":["HC-R3-10","HC-R2-4","HC-R2-9F"]}
```

**HC-R3-4 — replacement fields**
```json
{"blocked_by":["HC-R3-3","HC-R2-10"]}
```

**HC-R3-5 — replacement fields**
```json
{"blocked_by":["HC-R3-4","HC-R2-11"]}
```

**HC-R3-6 — replacement fields**
```json
{"blocked_by":["HC-R3-5","HC-R2-10"]}
```

**HC-R3-7 — replacement fields**
```json
{"blocked_by":["HC-R3-6","HC-R2-12"]}
```

**HC-R3 — replacement fields**
```json
{
  "paths": [
    "crates/hylla-settings/src/migrate.rs",
    "crates/hylla-settings/src/composite.rs",
    "crates/hylla-settings/src/lib.rs",
    "crates/hylla-workflow/src/lib.rs",
    "crates/hylla-workflow/src/def.rs",
    "crates/hylla-workflow/src/engine.rs",
    "crates/hylla-fe-api/src/bin/devserver.rs",
    "crates/hylla-fe-api/tests/devserver_routes_wired.rs",
    "app/src-tauri/src/settings_cmds.rs",
    "app/src-tauri/src/lib.rs",
    "crates/hylla-cli/src/cmd/workflow.rs",
    "crates/hylla-cli/tests/workflow_run_executes.rs",
    "crates/hylla-harness/src/workflow.rs"
  ],
  "crates": [
    "hylla-settings",
    "hylla-workflow",
    "hylla-fe-api",
    "terax",
    "hylla-cli",
    "hylla-harness"
  ]
}
```

Sizing is a planner **ESTIMATE**, recorded through `node.py sizing`; build-QA re-derives implementation counts from the diff.

**HC-R3 — replacement fields**
```json
[
  {
    "id": "HC-R3",
    "prod_symbols": 0,
    "prod_loc": 0,
    "test_loc": 0,
    "prod_files": 0,
    "why": "Planner ESTIMATE: this parent performs planning only. Implementation counts belong to its eleven existing children and are not double-counted here. Completed HC-R3-2 retains its historical baseline and build-QA drift."
  }
]
```
