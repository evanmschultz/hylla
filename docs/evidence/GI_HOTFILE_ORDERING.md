OPUS FALLBACK PLANNER

Graphify: `graph_stats` 20912 nodes / 53135 edges. Located the seam by bytes thereafter (`crates/hylla-mcp/src/tools/gdd.rs`).

## What the RED actually is

`check_nodes.py` reports 36 shared-file FAILs = the full cross product `GI-B2-{1,2,3}` x `GI-C2-{1..12}`. **Both families are ALREADY strict internal chains** (B2-1←B2-2←B2-3; C2-1←C2-2←…←C2-12), and `GI-C2-1.blocked_by` already contains `GI-B2`.

The 36 FAILs exist for ONE reason, re-derived from the checker: `check_nodes.py:538-547` propagates a blocker across a parent **only when that parent carries `require_children_complete`**. `GI-C2.json:60` is `true`; **`GI-B2.json:37` is `false`.** So `blocked_by: ["GI-B2"]` on `GI-C2-1` stops at the plan node and never reaches B2's three children.

`false` there is a record defect, not a design choice. GI-B2's whole acceptance array is delegated: `GI-B2-1.objective` "GI-B2 delegates its ORACLE and two of its guards to this node"; `GI-B2-2` "GI-B2's second guard, delegated whole"; `GI-B2-3` "GI-B2's third guard, delegated whole". A node whose every clause lives in its children cannot close before them.

**Nothing needs a new edge. One field flip clears all 36.**

## Per-droplet verdict

Option (a) throughout — and it is EARNED, not defaulted. Positions and predecessors below are the ones already recorded; none changes.

```
GI-B2-1  | a | pos 1, pred GI-SEAL | migrates ~60 fixtures onto real worktrees: `init_git_repo_on_main` is defined ONCE at gdd.rs:6313 against 106 combined `init_git_repo_on_main|tempfile::tempdir` sites, and every later droplet's fixture drives a leg that its gate will refuse outside a repo. Nothing else can be written first.
GI-B2-2  | a | pos 2, pred GI-B2-1  | edits the SAME `From<GddToolError>` match; catch-all byte-verified at gdd.rs:1265 `other => rmcp::ErrorData::internal_error(other.to_string(), None)`. Its own validation_plan states the command is identical to B2-1's and B2-3's.
GI-B2-3  | a | pos 3, pred GI-B2-2  | test-only, but writes gdd.rs's own `mod tests` (:5911) — NOT (c). Its third GUARD asserts "the hylla_error tag GI-B2-2 installed", so it literally consumes B2-2's output.
GI-C2-1  | a | pos 4, pred GI-B2 (subtree join) | mints a working node inside a bound session; the fixture only survives B2-1's repo-absent gate once B2-1's migration has landed.
GI-C2-2  | a | pos 5,  pred GI-C2-1  | re-points guard_fresh_or_adopted_band at "the derived target" — the derivation does not exist before C2-1.
GI-C2-3  | a | pos 6,  pred GI-C2-2  | binds session identity on that same derived target; a bind keyed on a band the probe still reads from another branch is incoherent, so the probe must follow first.
GI-C2-4  | a | pos 7,  pred GI-C2-3  | its ORACLE needs two concurrently-writable shadow sessions, which is exactly what C2-3 establishes; also first consumer of C2-3's shadow_id-Some helper.
GI-C2-5  | a | pos 8,  pred GI-C2-4  | the close leg's dual-committed edge seed presupposes the edge mint path C2-4 routes.
GI-C2-6  | a | pos 9,  pred GI-C2-5  | objective states it verbatim: "Same dual-committed-seed discipline as GI-C2-5".
GI-C2-7  | a | pos 10, pred GI-C2-6  | last write-leg routing; its per-variant fixture reuses the dual-committed seed C2-5/C2-6 establish, and its no-wildcard GraphEditLegTag match (enum at gdd.rs:88) is only meaningful once the mode-2 legs agree on the target.
GI-C2-8  | a | pos 11, pred GI-C2-7  | gdd.rs:2309-2311 documents read reach must EQUAL write reach; locking a read against a write reach still being moved by C2-4..C2-7 would lock a moving target.
GI-C2-9  | a | pos 12, pred GI-C2-8  | resume's ORACLE ends "the session's next edit is admitted", which needs the routed read/write pair complete.
GI-C2-10 | a | pos 13, pred GI-C2-9  | fixture requires REAL open shadow working rows ("one add_node first"); adds a GddToolError variant whose wire mapping follows the arm shape B2-2 installs.
GI-C2-11 | a | pos 14, pred GI-C2-10 | abandon's live-band-spared oracle needs shadow rows from the routed legs, and it edits the commit/abandon neighbourhood C2-10 just changed.
GI-C2-12 | a | pos 15, pred GI-C2-11 | pure coverage lock ranging over GddWriteLeg (enum gdd.rs:163, drive_leg gdd.rs:13685) across the seams its eleven predecessors build. Definitionally last.
```

**(b) rejected, re-derived here rather than copied from cascade 38.** All 15 records declare the SAME narrowest command, and gdd.rs:6040-6047 states why in-source: *"Every test in this module is prefixed `tools_gdd_` … this build unit's acceptance command is `cargo nextest run -p hylla-mcp tools_gdd`."* A module split changes neither half of that command — the filter is a test-NAME prefix and the package is `-p hylla-mcp`, one crate build, one test binary. Concurrency bought: **zero**. Second disqualifier: splitting a 13.7k-line file is itself an unowned code change that would have to land pre-seal and would collide with all 15.

**(c) rejected for all 15, shown not asserted.** B2-1 adds a recogniser + call sites in gdd.rs; B2-2 adds the arm at gdd.rs:1265; C2-1..C2-11 each edit a `run_*` leg in gdd.rs. The two test-only droplets (B2-3, C2-12) still WRITE gdd.rs, because `mod tests` is inside it at :5911. The lagom/policy route named in the domain note does not apply: `GI-C2-1` only READS `ShadowSessionIdentity::is_hollow` (verified at `crates/hylla-mcp/src/authority.rs:193`) to single-source blank-is-absent; its edit lands in gdd.rs.

**(d) rejected.** The cut is by SEAM, not by name: entry predicate / wire tag / promotion lock / per-leg routing / read reach / resume / commit refusal / abandon / range lock. Each has its own falsifier naming its own clause. Merging them would produce droplets with two independent oracles (DL-241).

## The change

One record. Every `blocked_by` list below is the COMPLETE desired list and is byte-identical to what is on disk today — the applier should compute an empty difference for all fifteen droplets:

- `GI-B2-1`: `["GI-SEAL"]`
- `GI-B2-2`: `["GI-SEAL","GI-B2-1"]`
- `GI-B2-3`: `["GI-SEAL","GI-B2-1","GI-B2-2"]`
- `GI-C2-1`: `["GI-SEAL","GI-B2"]`
- `GI-C2-2` … `GI-C2-12`: `["GI-C2-1"]` … `["GI-C2-11"]` respectively, each blocked on its immediate predecessor only.

Applier command (the field IS in `node.py`'s `SETTABLE`, node.py:50):

```
python3 -B .claude/skills/cascade/node.py set docs/cascades/41-2026-09-08-gdd-isolation --id GI-B2 --field require_children_complete --value true
```

### GI-B2

```json
{
  "id": "GI-B2",
  "cascade": "41-2026-09-08-gdd-isolation",
  "parent": "GI",
  "structural_type": "drop",
  "kind": "plan",
  "lens": null,
  "title": "Refuse an unbacked GDD write at the entry, repo-absent only (supersedes GI-B)",
  "objective": "SUPERSEDES GI-B, refuted by BOTH round-1 lenses with four complementary findings. Implement SPEC DES-164, the commit-boundary gate at the WRITE ENTRY, which SPEC itself marks missing: today a GDD content leg mutates real worktree bytes on an unbacked path and only refuses later at promotion. THE SCOPE CORRECTION THAT DEFINES THIS SUCCESSOR. The predecessor refused BOTH repo-absent AND existing-untracked sources. Refusing untracked is WRONG and would break the module: init_git_repo_on_main does gix::init plus a hand-written HEAD symref with NO INDEX AND NO STAGING, commit_fixture then writes main.go with std::fs::write and immediately drives EditRegion, so the target is EXISTING AND UNTRACKED at edit time and the gate would panic the fixture and take 14 dependent tests including the promotion tests the acceptance requires preserved. Re-derived population: 44 EditRegion sites, roughly 30 on success paths, only about 14 inside a repo, NONE tracked at edit time. THE SEMANTIC POINT: INV-181 makes the COMMIT BOUNDARY the enforcement point, and a repository that EXISTS is a reachable boundary because an untracked file can be staged at promotion. UNTRACKED IS NOT UNBACKED. This successor refuses REPO-ABSENT ONLY. THREE FURTHER FINDINGS THIS SUCCESSOR MUST CARRY. ONE: the promotion-time refusal is an UNLOCKED guard. NotAGitRepo occurs 9 times in the GDD tool module and ZERO tests reference it, so once the entry gate fires no test reaches the promotion path and deleting that refusal would stay green; preserving it needs its own reachable regression, not a guard clause. TWO: distinct typed errors can FALSE-GREEN below the public surface, because the tool converts errors through rmcp ErrorData whose catch-all emits identical untagged internal_error, so a test matching two private Rust variants passes while an MCP client receives nothing machine-distinguishable; the acceptance must require distinct wire-level error tags and must test the public conversion path. THREE: discover-and-open-once is not observable through a bytes-and-mtime test, since a double-open implementation passes every named falsifier; it needs its own observable or it is dropped. FOUR: crates/hylla-gdd/src/coordinator.rs was in the predecessor paths with no child owning it, and Coordinator::recover converges files at startup from the CLI serve path, entirely OUTSIDE the handler gate.",
  "status": "pending",
  "risky": true,
  "blocked_by": [],
  "paths": [
    "crates/hylla-mcp/src/tools/gdd.rs"
  ],
  "crates": [],
  "acceptance": [
    "ORACLE: A GDD content-landing leg whose target path is in NO git repository refuses, leaving bytes and modification timestamp unchanged, and an EXISTING UNTRACKED path inside a repository is ACCEPTED and lands its bytes. Both halves are required: refusing the untracked case is the defect that refuted the predecessor, and a test asserting only the refusal would pass an over-broad gate.",
    "GUARD: The refusal is distinguishable AT THE PUBLIC SURFACE, carrying a machine-readable error tag through the MCP conversion path rather than only as a private Rust variant, because the catch-all flattens variants into an untagged internal error a client cannot branch on.",
    "GUARD: The promotion-time repo-absent refusal gains its own reachable regression test. It currently has ZERO test references, so it is an unlocked guard that could be deleted silently, and the entry gate makes it even harder to reach.",
    "GUARD: The full module suite is green, not merely one narrow test. The module documents its own acceptance command in-source, and a green narrow run over a red module reads as a pass.",
    "GUARD: No temporary-copy fallback. A non-git source is REFUSED, never redirected into a copy that has no commit boundary to promote into.",
    "GUARD: require_children_complete is TRUE. Every clause above is delegated whole to GI-B2-1, GI-B2-2 and GI-B2-3, so this node cannot close while any of them is outstanding; and GI-C2-1's blocked_by on this node therefore orders the entire GI-C2 chain after all three, which is what makes the shared gdd.rs safe without a fifteen-node edge mesh."
  ],
  "context_blocks": [],
  "sizing": {
    "prod_symbols": 4,
    "prod_loc": 100,
    "test_loc": 260,
    "prod_files": 1
  },
  "validation_plan": [
    "Run the module-wide suite the module names in-source, not only a narrow --exact filter, and confirm the selection count is non-zero before recording any filter.",
    "FALSIFIER, run and observed RED then reverted with verbatim output: remove the entry gate and observe a repo-absent case MUTATE the file. Separately confirm an over-broad gate that also refuses untracked FAILS the acceptance positive half."
  ],
  "unknowns": [],
  "seams": [],
  "require_children_complete": true,
  "target_id": null,
  "qa_phase": null,
  "comments": [],
  "outcome": null
}
```

The added final GUARD is optional and needs `node.py replace --field acceptance` with five `--value`s; the `set` command alone clears the RED. If the acceptance rewrite is skipped, put the reason in a `comment` on GI-B2 rather than losing it.

## Two things I did NOT change, and one correction

1. **Residual RED after this flip** (independent of the decision, not mine to apply): 23 unanchored citations across 14 nodes, and one OWED non-writable field edit on `GI-A2-plan-qa-proof`.
2. **Two of the six advisories are FALSE — do not "fix" them.** `GI-C2-3` cites `gdd.rs:1082 and :1086` for `bound_shadow` and `presented_shadow` **in that order**; bytes confirm `bound_shadow` at 1082 and `presented_shadow` at 1086. `GI-C2-7` cites `gdd.rs:2252-2253` as run_graph_edit's derivation; `run_graph_edit` opens at 2248, so 2252-2253 is inside it. Both advisories are name-pairing artefacts in the checker, not record defects.
3. No node writes made — I hold no write path and was scoped read-only on `docs/`. This decision exists only in this message; persist it as a comment on `GI-B2` when applying.

VERDICT: all 15 droplets = (a), chain already recorded, ZERO new edges · single fix = `GI-B2.require_children_complete` false→true · clears all 36 shared-file FAILs
