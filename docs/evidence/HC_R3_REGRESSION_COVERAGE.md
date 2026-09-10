VERDICT: SUPPORTED

Both BLOCKING findings already have child owners; no new droplets owed. Updated HC-R3 through absolute-path `node.py` and verified readback.

- **BLOCKING — transport regression:** HC-R3-4/5 and HC-R3-6/7 own HTTP/IPC restoration; HC-R3-11 owns successful execution.
- **BLOCKING — recompilation requirement:** HC-R3-3 owns stored precedence; HC-R3-11 requires runtime authoring and trace changes without rebuilding.

**HC-R3 — replacement fields**
```json
{
  "acceptance": [
    "ORACLE: hc_r3_declaration_reachability is discharged by HC-R3-11's hc_r3_http_authored_composite_changes_successful_spawn_trace: a fresh-name runtime-authored composite and its referencing workflow are stored through the same shipped HTTP transport; the production declared-library/read paths feed a successful real Engine run; replacing only the composite changes the successful spawn trace with the same prebuilt binaries and no intervening Rust edit or rebuild. This single composed observable covers both HC1_CAPABILITY_REGRESSION findings: end-to-end declaration reachability and adding/changing a composite without recompilation.",
    "GUARD: restore the lost HTTP and IPC declaration capability while preserving HC-1's five-primitive enum and strict serde. Existing HC-R3-4/5 own the shipped HTTP workflow and composite authoring paths; HC-R3-6/7 own the workflow core and production-dispatched IPC authoring paths. HC-R3-1 owns gated raw persistence; completed HC-R3-2 and additive HC-R3-10 own storage; HC-R3-3 owns shipped-plus-stored loading with stored-name precedence, so shipped definitions are overridable defaults rather than the only authorable library; HC-R3-8 owns CLI resolution. Every child advances HC-R3-11's chain or supplies a required caller migration, refusal check or accurately scoped documentation repair. This decomposition argument is human review, not another executable oracle."
  ]
}
```

Graphify commands run:

- `graphify query "HC-R3 declaration capability regression child acceptance stored composite HTTP IPC"`
- `graphify query "CompositeLibrary SHIPPED_COMPOSITES insert_json load_declared workflow_upsert_core" --budget 1300`

Both maps truncated; relevant bytes verified directly.

“No command. This is a planning record; its leaves carry the commands. Planner selection counts: no cargo commands run, no tests selected or claimed passing.”

No mutations to revert. `git status --short` checked; unrelated changes preserved. No seal touched.

**Sizing — planner ESTIMATES**
```json
[
  {
    "id": "HC-R3",
    "prod_symbols": 0,
    "prod_loc": 0,
    "test_loc": 0,
    "prod_files": 0,
    "why": "Planner ESTIMATE: parent acceptance repair only; no production or test changes. Implementation estimates remain apportioned to existing children. Build-QA re-derives them from the diff."
  }
]
```
