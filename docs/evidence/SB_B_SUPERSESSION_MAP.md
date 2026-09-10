OPUS FALLBACK PLANNER (astra exhausted; HYLLA.md §5 declared fallback).

**VERDICT: RE-CUT JUSTIFIED — not a rename.** Substance differs on three axes: the B5/B6 oracle is DELETED rather than repaired a third time, two transport droplets absorb their assertion-only siblings by WIDENING the production case set, and the argv droplet gets a production signature change that makes its second claim observable at all. Four droplets carry near-intact — a re-cut owes difference in the substance that caused refutation, not everywhere.

**Note on format:** each record's `sizing` is in its own fence per the output contract; merge it into the record. No `anchor_text` appears on any whole-file `ref`.

---

## SHARED CAUSE (ruling out the alternatives first)

- **NOT misleading docs.** Every production anchor cited in `SB-B-v2`'s tree re-derives EXACT, re-checked by me this session: `app/src-tauri/src/lib.rs` 23/181/245/246 and 337-339, `crates/hylla-settings/src/trust.rs` 207/351/704, `crates/hylla-fe-api/src/bin/devserver.rs` 640-642/941, `app/src-tauri/src/hylla.rs` 205/218/236/274/310/328/433 and call sites 277/493/539/637/661/856, `crates/hylla-config/src/layers.rs:61`, `crates/hylla-config/src/data_dir.rs:182`, `app/src-tauri/Cargo.toml` 2/60/65, `crates/hylla-fe-api/Cargo.toml:52-54`, `app/src-tauri/tests/log_refusal.rs:21`, `xtask/src/env_guard.rs:18,461-470`. Zero findings across both rounds turned on a wrong byte.
- **NOT a checker accusing wrongly.** The opposite: `check_nodes.py` returned GREEN in round 1 while eight droplets sat at `parent: null` — `rule_parent_resolves` fires only on a NON-null unresolved parent, so it has no orphan rule. The two FAILs it did raise (anchor_text on a whole-file ref; unanchored citations) are correct and are repaired here by construction.
- **NOT a brief aimed at the wrong contract.** That was real in round 1 (`SB-B1` pointed at failed `SB-B.json`) and it WAS repaired at `SB-B1.json:51-55`. It is not the repeat cause.

**THE CAUSE: the decomposition minted a droplet per ASSERTION, not per SEAM.** Five of twelve (`SB-B5`, `SB-B6`, `SB-B7`, `SB-B8`, `SB-B12`) own no production symbol; their entire content is "add one more test beside what a sibling landed". A droplet with no seam of its own cannot produce the fields a droplet record requires, and every repeat finding is that shortfall surfacing in a different field:

1. `sizing` 0/0/0/0 on exactly the eight batch-minted records — nothing to measure, because the seam belongs to a sibling.
2. `context_blocks` that cite a SIBLING RECORD to explain the droplet's own existence (B5→B6, B6→B5, B7→B1, B8→B2, B12→B4, B4→B12), plus objective citations of `SB-SEAL.json:26` with no covering block. A droplet needing its sibling's record to state its purpose has none of its own.
3. **The B5/B6 escalation is the cause at its sharpest.** The no-branch-key property is ALREADY ranged over by `SB-B1.json:23` / `SB-B2.json:22` — those compare COMPLETE JSON objects, so an added key fails exact equality — plus the wildcard-free match, under which a new `TrustBinding` variant fails to COMPILE (tier-1 UNCONSTRUCTIBLE). Having minted a separate droplet for a property its sibling already covers, round 1 gave it a prose verdict and round 2 had to manufacture a DISTINGUISHABLE executable oracle, landing on run-time Rust enum enumeration, which the language does not offer (`crates/hylla-settings/src/trust.rs:206-221`: no `strum`, no `EnumIter`, no `ALL`). That is METHODOLOGY §2.9b's named failure — manufacturing an oracle to look conformant. **It could not be repaired because there was no seam left to observe.**
4. `SB-B9.json:25`'s argv-interaction guard is the mirror image: a genuinely second observable bolted onto a droplet whose oracle is a pure parser, and unobservable because `parse_launch_dir()` (`lib.rs:23`) takes no parameter.
5. `SB-B1`'s registration residual is claimed recorded at :9, :74 and `SB-B-v2.json:17`, and `unknowns` is `[]`. `SB-B2` solved the same problem by driving the built router; `SB-B1` cannot, so the plan wrote the residual as prose.
6. The nine `parent: null` records whose objectives assert reparenting are the SAME mechanism at the record layer — **the repair was NARRATED in `objective` instead of WRITTEN to the field**, twice. The eight orphans are exactly the eight batch-minted assertion-only/precursor droplets.

The re-cut removes the shape that produced all six: every droplet owns a seam, its case set is drawn to the constructible input space rather than to a sample, and no droplet cites a sibling record to justify its existence.

---

# SB-B-v3

```json
{
  "id": "SB-B-v3",
  "cascade": "36-2026-09-06-space-corpus-binding",
  "parent": "SB",
  "structural_type": "segment",
  "kind": "plan",
  "lens": null,
  "title": "corpus scope seam: reach the binding from a product surface, and accept an explicit declaration",
  "objective": "SUPERSEDES SB-B-v2, which was refuted by both lenses in two consecutive rounds; the DL-237 cap fired and DL-292 permits a re-cut, never a third reading. THE SHARED CAUSE OF BOTH REFUTATIONS: the prior decomposition minted a droplet per ASSERTION rather than per SEAM. Five of its twelve droplets owned no production symbol - their whole content was adding one more test beside a sibling's work - so they could not produce the fields a droplet record requires, and each repeat finding was that shortfall surfacing in a different field: all-zero sizing on exactly those records, context_blocks citing a sibling record to justify the droplet's own existence, an unknowns array left empty while three sentences claimed it held the residual, and a parent field left null while the objective narrated a reparenting that was never written. Its sharpest form was SB-B5 and SB-B6: the no-branch-key property was already ranged over by SB-B1 and SB-B2, whose oracles compare COMPLETE JSON objects so an added key fails exact equality, plus a wildcard-free match under which a new TrustBinding variant fails to COMPILE. Having minted a separate droplet for a property its sibling already covered, round one gave it a prose verdict and round two manufactured a run-time enum enumeration Rust does not offer. THIS RE-CUT REMOVES THAT SHAPE: eight droplets, each owning a seam, each drawing its case set from the constructible input space rather than from a sample, none citing a sibling record to explain itself. Ruled out as causes and stated so the next lens need not re-derive: every production anchor in the prior tree resolves exact, so no finding rested on a misleading document; check_nodes.py was GREEN in round one while eight droplets were orphans, because rule_parent_resolves fires only on a non-null unresolved parent, so the checker under-reported rather than accused wrongly; the wrong-contract defect was real in round one and was repaired. PARENT IS SB, not SB-B-v2: SB.require_children_complete is true, SB-B sits at parent SB, and SB-B-v2's own objective declared SB its intended parent while its parent field stayed null - the round-two BLOCKING this record does not reproduce. A live node may not hang off a record about to be marked failed. THE SEGMENT IS TOTALLY ORDERED AND THAT IS PHYSICAL: app/src-tauri/Cargo.toml:65 declares hylla-fe-api a path dependency, so every droplet validating --manifest-path app/src-tauri BUILDS the crate SB-B14 mutates. Parallelism for this wave lives on the SB-A side.",
  "status": "pending",
  "risky": false,
  "blocked_by": [],
  "paths": [],
  "crates": [],
  "acceptance": [
    "THE DIRECTORY BINDING LOOKUP IS REACHABLE THROUGH BOTH PRODUCT TRANSPORTS, AND EACH PROJECTS THE WHOLE CONSTRUCTIBLE INPUT SPACE. SB-B13 owns the Tauri projection, SB-B14 the HTTP route. Each pins the complete serialized result for every input the lookup can be given through the real SettingsDb: unknown, denied, trusted-unbound, bound, bound to the empty string, and bound to an identifier carrying a double quote, a comma and the literal text branch. Because the comparison is exact over complete objects, an added key, a mis-mapped arm, a coerced empty identifier and an injected payload key are all the SAME failure of the SAME assertion - which is why they are one droplet each and not six. Compile-time totality over the closed TrustBinding enum comes from a wildcard-free match: a new variant fails to compile rather than falling through. STATED COVERAGE LIMIT: the run-time half ranges over the constructible payload space of the lookup as it exists; it does NOT reach a future serde flatten attribute, a hand-written Serialize impl, a serialize_with, or an alternate response wrapper. STATED COVERAGE LIMIT, SECOND: the Tauri invoke DISPATCHER is executed by no droplet here; registration on that leg is reviewed, and the residual is recorded in SB-B13.unknowns. The HTTP leg has no such residual because SB-B14 drives the built router.",
    "THE DESKTOP PARTITIONS ITS ARGUMENT LIST BETWEEN ITS TWO CONSUMERS WITHOUT EITHER SWALLOWING THE OTHER'S VALUE. SB-B15 owns it as ONE observable: a single production function returns both the optional configuration path and the optional launch directory, and parse_launch_dir becomes its caller. That is what makes the interaction assertable - the prior plan named it and could not observe it, because parse_launch_dir takes no parameter and reads process argv directly. STATED COVERAGE LIMIT: this ranges over the declared argument shapes for this flag and the existing bare-operand behaviour; it says nothing about any other flag the binary may later accept.",
    "THE DESKTOP LOADS OR LOUDLY REFUSES A POINTED FILE, AND HONOURS IT IN BOTH CASCADES. SB-B16 owns loading, delegating to Layer::from_file without swallowing. SB-B17 owns precedence, OBSERVED THROUGH RESOLVED ROOTS: bootstrap is shipped defaults then explicit file then environment; governing inserts persisted model settings below the file. Preservation of persisted model settings is a NEGATIVE GUARD on SB-B17, not a segment observable, because deleting settings_model_layer leaves every root observation unchanged. No configuration discovery is added.",
    "A REFUSED DECLARATION IS SELECTED BEFORE STORAGE AND SETTINGS STARTUP, DELIVERED DURABLY, AND OBSERVABLE FROM OUTSIDE THE PROCESS. Three droplets because there are three falsifiers, and folding them would hide two: SB-B18 owns the accept-versus-refuse conditional, whose Ok arm is NOT observable at process level without launching a window; SB-B19 owns delivery, whose unwritable-root and resolver-error arms are not reachable from a spawned child; SB-B20 owns the process outcome and is the ONLY discriminator of an inert SB-B18, since an unwired init_state panics at 101 and writes no artifact. Later settings, path-resolution and storage failures keep their existing handling and are not reclassified.",
    "THE DEVELOPER LIGHT-TOUCH INSTRUCTION SURVIVES THIS DECOMPOSITION. No droplet renames a terax concept, merges the terax spawn-root registry into Hylla trusted paths, adds a second store for a fact either store already holds, or moves the space switcher. SB-B15 REFACTORS parse_launch_dir rather than replacing it, and its existing bare-operand behaviour is unchanged - that is reuse, and it is the one terax structure this segment touches."
  ],
  "context_blocks": [
    {
      "ref": "app/src-tauri/Cargo.toml:65",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "the hylla-fe-api path dependency: the manifest fact making fe-api mutation and src-tauri validation a transitive collision, which forces the total order",
      "anchor_text": "hylla-fe-api = { path = \"../../crates/hylla-fe-api\" }"
    },
    {
      "ref": "docs/cascades/36-2026-09-06-space-corpus-binding/SB.json",
      "anchor_state": "existing",
      "kind": "record",
      "importance": "critical",
      "label": "the parent cascade; its acceptance clause 2 authorises the transport leg and clause 3 the explicit-declaration leg, and its objective carries the developer light-touch instruction and the EXPLICITLY OUT list"
    },
    {
      "ref": "docs/evidence/SB_B_V2_PLAN_QA_FALSIFICATION_R2.md",
      "anchor_state": "existing",
      "kind": "evidence",
      "importance": "high",
      "label": "round-two falsification, 3 BLOCKING 6 MAJOR 2 MINOR; its DISCHARGED entry settles that six droplets for one ratified clause is HOW not WHETHER, so no developer ruling is owed on scope"
    },
    {
      "ref": "docs/evidence/SB_B_V2_PLAN_QA_PROOF_R2.md",
      "anchor_state": "existing",
      "kind": "evidence",
      "importance": "high",
      "label": "round-two proof, 2 BLOCKING 4 MAJOR 4 MINOR; names the compile-time-totality argument this re-cut adopts in place of the manufactured run-time enumeration"
    }
  ],
  "validation_plan": [
    "Trace each acceptance clause to SB-B13 through SB-B20. Confirm no clause is owned by a droplet that adds only a test beside a sibling's production symbol - that shape is what this re-cut exists to remove, and its reappearance is a refutation of this plan rather than of a droplet.",
    "Verify the total order and its manifest basis. FE-API FIRST: SB-B14. SRC-TAURI SECOND: SB-B13 then SB-B15 then SB-B16 then SB-B17 then SB-B19 then SB-B18 then SB-B20. Confirm no fe-api mutator is co-schedulable with any droplet whose validation builds app/src-tauri, derived from app/src-tauri/Cargo.toml:65 and not from the command strings. All Cargo work uses CARGO_TARGET_DIR=/private/tmp/hylla-gate.",
    "Confirm every droplet's parent field literally reads SB-B-v3 and every sizing field carries a measured figure with a sizing_rederived basis. Both were narrated rather than written in the superseded plan, twice, and a lens that reads only objectives will miss it again.",
    "Run python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/36-2026-09-06-space-corpus-binding over the whole directory. It has no orphan rule, so a GREEN result is NOT evidence that parents resolve - check the parent fields by hand. Pending descendants are planned repairs, not evidence of shipped behaviour.",
    "DL-237 CAP: this is round ONE for SB-B-v3. Its twins carry no -r2 suffix and no prior round transfers."
  ],
  "unknowns": [
    "SB-A3.blocked_by names SB-B12, the superseded segment tail. It must be repointed to SB-B20, and this planner is forbidden to author or repoint any SB-A record because a sibling agent is concurrently re-cutting the A arm. ORCHESTRATOR RECONCILES.",
    "SB-SEAL.blocked_by's A-arm entries are the sibling planner's to set. The complete list supplied by this planner leaves them byte-identical to their current values and changes only the B-arm pair.",
    "The twelve superseded droplets SB-B1 through SB-B12 and the segment SB-B-v2 need status failed plus superseded_by set. SB-B2 is currently blocked_by SB-SEAL, so leaving it live would present a second unblocked builder target against the same seam."
  ],
  "seams": [],
  "require_children_complete": true,
  "target_id": null,
  "qa_phase": null,
  "comments": [],
  "outcome": null
}
```

```json
{
  "sizing": { "prod_symbols": 0, "prod_loc": 0, "test_loc": 0, "prod_files": 0 },
  "sizing_rederived": [
    {
      "ts": "2026-09-09T00:00:00Z",
      "by": "planner-opus-fallback",
      "basis": "COMPOSITION NODE: owns no file and writes no symbol; all production work is in SB-B13 through SB-B20, each of which carries its own measured figure. Zero here is the measurement, not an unfilled field.",
      "derived": { "prod_symbols": 0, "prod_loc": 0, "test_loc": 0, "prod_files": 0 },
      "drift": {}
    }
  ]
}
```

---

# SB-B13

```json
{
  "id": "SB-B13",
  "cascade": "36-2026-09-06-space-corpus-binding",
  "parent": "SB-B-v3",
  "structural_type": "droplet",
  "kind": "build",
  "lens": null,
  "title": "Tauri hylla_trust_binding projects the whole constructible binding input space",
  "objective": "Add TrustBindingWire, trust_binding_impl and hylla_trust_binding, all anchor_state=new, in app/src-tauri/src/trust.rs, mirroring the command-over-_impl pattern the three existing trust commands use there. Register the command in the existing generate_handler invocation in app/src-tauri/src/lib.rs beside trust::hylla_trust_check, trust::hylla_trust_set and trust::hylla_trust_list. Delegate to SettingsDb::trust_binding at crates/hylla-settings/src/trust.rs:704 through a WILDCARD-FREE match over TrustBinding and its Option payload, so a new variant fails to compile. Derived Serialize, state-tagged: unknown and denied carry no payload, trusted_unbound carries root, bound carries root and artifact_id. No branch field. THE CASE SET IS THE CONSTRUCTIBLE INPUT SPACE, NOT A SAMPLE: crates/hylla-settings/src/trust.rs:351 trust_bind validates the path only, so an empty identifier and a metacharacter-bearing identifier are both reachable fixtures and both belong in the one assertion rather than in separate droplets.",
  "status": "pending",
  "risky": false,
  "blocked_by": ["SB-B14"],
  "paths": ["app/src-tauri/src/trust.rs", "app/src-tauri/src/lib.rs"],
  "crates": ["app/src-tauri"],
  "acceptance": [
    "ONE ORACLE: trust_binding_projection_matches_production_case_set compares the ORDERED VECTOR of complete serialized results from the production projection against the exact expected vector, over one real in-memory SettingsDb seeded with six independent fixtures: an unknown path, a denied root, a trusted root with no binding, a trusted root bound to a pinned identifier, a trusted root bound to the empty string, and a trusted root bound to an identifier containing a double quote, a comma and the literal text branch. Each query is for a DESCENDANT of the stored root, so deepest-ancestor resolution stays owned by hylla-settings. The comparison is exact over complete JSON objects including the canonical root, so an added top-level key, a mis-mapped arm, an empty identifier coerced to an absence, and a payload value escaping into a key position are all the SAME assertion failing. STATED COVERAGE LIMIT, AND IT IS TWO-PART. Run time: the vector ranges over the payload space the lookup can actually be given today; it does NOT reach a future serde flatten attribute, a hand-written Serialize impl, a serialize_with, or an alternate command return path added later - a spelling outside that recogniser is an enhancement request, not a refutation. Compile time: the wildcard-free match makes a new TrustBinding variant fail to compile rather than fall through, which is the only totality claim made here.",
    "NEGATIVE GUARDS: no trust write, no persisted field, no migration, no ancestor-matching reimplementation, no custom serializer, no flatten, no branch-generation path, no validity guarantee about any stored identifier. These constrain the implementation and introduce no second oracle."
  ],
  "context_blocks": [
    {
      "ref": "app/src-tauri/src/trust.rs",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "the three sibling trust commands and the command-over-_impl pattern to mirror; TrustEntryWire and TrustListWire show the wire-type convention and stay unchanged"
    },
    {
      "ref": "app/src-tauri/src/lib.rs:246",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "the generate_handler list; the three existing trust entries sit near :337-339 - re-derive both coordinates",
      "anchor_text": ".invoke_handler(tauri::generate_handler!["
    },
    {
      "ref": "crates/hylla-settings/src/trust.rs:704",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "SettingsDb::trust_binding, the lookup this projects",
      "anchor_text": "pub async fn trust_binding("
    },
    {
      "ref": "crates/hylla-settings/src/trust.rs:207",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "enum TrustBinding: three variants plus an Option payload, the closed type the wildcard-free match ranges over",
      "anchor_text": "pub enum TrustBinding {"
    },
    {
      "ref": "crates/hylla-settings/src/trust.rs:351",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "high",
      "label": "trust_bind validates the path only and applies no identifier check, which is what makes the empty and metacharacter fixtures constructible rather than hypothetical",
      "anchor_text": "pub async fn trust_bind("
    },
    {
      "ref": "crates/hylla-model/src/artifact.rs",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "medium",
      "label": "ArtifactRef::new rejects an empty identifier at construction while derived Deserialize bypasses that constructor - the reason this read-only projection PRESERVES rather than validates"
    }
  ],
  "validation_plan": [
    "NARROWEST COVERING COMMAND: env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run --manifest-path app/src-tauri/Cargo.toml -E 'test(trust_binding_projection_matches_production_case_set)'. Run once and REPORT THE SELECTED COUNT, which must be nonzero - a zero-selection filter prints a passing-looking run. Then env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets.",
    "SINGLE ORACLE MUTATION, RUN AND OBSERVED RED: swap the Denied and Unknown projection arms. The vector assertion goes RED at the denied element because it compares complete JSON objects element by element; all six fixtures still seed, all six queries still return, and the other five elements still match - so the red is detection at the assertion, never at setup.",
    "POSITIVE CONTROL ON THE INSTRUMENT, run first: confirm the assertion goes RED under the mutation above BEFORE writing the passing version, so a vector built from zero or from the wrong fixtures cannot pass as a proof.",
    "Review the command delegation and the generate_handler registration DIRECTLY, as review rather than as an assertion. A helper test does not execute the invoke dispatcher; that residual is in unknowns and is not claimed anywhere in acceptance.",
    "Construction-site audit: the wire type and command do not exist in the current file; TrustEntryWire and TrustListWire remain unchanged. Introduce no SettingsError variant - crates/hylla-fe-api/src/bin/devserver.rs holds the workspace's only exhaustive match over it and a new variant lands E0004 there.",
    "ORDERING, EACH EDGE NAMED: SB-B14 precedes because it is the segment's only hylla-fe-api mutation and THIS droplet builds hylla-fe-api through app/src-tauri/Cargo.toml:65 - a mid-edit devserver.rs fails this build, and command disjointness does not cover it. SB-B15 follows because both write app/src-tauri/src/lib.rs."
  ],
  "unknowns": [
    "THE TAURI INVOKE DISPATCHER IS EXECUTED BY NO DROPLET IN THIS CASCADE. Registration in generate_handler is reviewed, not asserted: a helper-level test reaches trust_binding_impl and never crosses the IPC boundary, and app/src-tauri is workspace-excluded so no workspace gate reaches it either. A registration typo therefore ships green. The HTTP leg carries no equivalent residual because SB-B14 drives the built router, where an unregistered route fails the same assertion with a 404 body."
  ],
  "seams": [],
  "require_children_complete": false,
  "target_id": null,
  "qa_phase": null,
  "comments": [],
  "outcome": null
}
```

```json
{
  "sizing": { "prod_symbols": 3, "prod_loc": 40, "test_loc": 95, "prod_files": 2 },
  "sizing_rederived": [
    {
      "ts": "2026-09-09T00:00:00Z",
      "by": "planner-opus-fallback",
      "basis": "PLANNER MEASURE against real bytes. prod_symbols 3 = TrustBindingWire, trust_binding_impl, hylla_trust_binding. prod_loc 40 = state-tagged wire enum ~14 plus wildcard-free match impl ~17 plus the thin command ~8, plus one registration line in lib.rs. prod_files 2 = app/src-tauri/src/trust.rs and app/src-tauri/src/lib.rs. test_loc 95 = one real in-memory SettingsDb, six independent fixture setups against a tempdir root each with a descendant query, plus the expected vector literal; measured against the existing test module at app/src-tauri/src/trust.rs:230 for per-fixture cost. Absorbs the test bodies formerly carried by SB-B5 and SB-B7, which is why this is above the 60 the prior SB-B1 recorded.",
      "derived": { "prod_symbols": 3, "prod_loc": 40, "test_loc": 95, "prod_files": 2 },
      "drift": { "test_loc": { "recorded": 60, "measured": 95 }, "prod_loc": { "recorded": 38, "measured": 40 } }
    }
  ]
}
```

---

# SB-B14

```json
{
  "id": "SB-B14",
  "cascade": "36-2026-09-06-space-corpus-binding",
  "parent": "SB-B-v3",
  "structural_type": "droplet",
  "kind": "build",
  "lens": null,
  "title": "devserver POST /trust_binding projects the same input space through the registered route",
  "objective": "Add a binding response type and a trust_binding handler, both anchor_state=new, to crates/hylla-fe-api/src/bin/devserver.rs, and register POST /trust_binding beside the three existing trust routes. Reuse TrustCheckReq verbatim as the request body. Delegate to SettingsDb::trust_binding through a wildcard-free match over TrustBinding, emitting the same four state tags and the same key set as SB-B13, with no branch field. THE ORACLE DRIVES THE REGISTERED ROUTE BY ONESHOT AGAINST THE BUILT ROUTER, never the handler function: registration is recoverable on this transport, so declining it would leave the parent's reachability claim unobserved on a leg where it need not be. THIS DROPLET RUNS FIRST IN THE WHOLE SEGMENT because it mutates hylla-fe-api, which every app/src-tauri validation command builds.",
  "status": "pending",
  "risky": false,
  "blocked_by": ["SB-SEAL"],
  "paths": ["crates/hylla-fe-api/src/bin/devserver.rs"],
  "crates": ["hylla-fe-api"],
  "acceptance": [
    "ONE ORACLE: trust_binding_route_matches_production_case_set builds the production router, issues six oneshot POST /trust_binding requests against ONE real in-memory SettingsDb seeded with the same six fixtures SB-B13 uses - unknown, denied, trusted-unbound, bound to a pinned identifier, bound to the empty string, bound to an identifier containing a double quote, a comma and the literal text branch - and compares the ORDERED VECTOR of complete deserialized response bodies against the exact expected vector. Because the requests traverse the route table, an unregistered route fails this same assertion with a 404 body: registration and mapping are ONE observable here, not two. The comparison is exact over complete objects, so an added key, a mis-mapped arm, a coerced empty identifier and a payload escaping into a key position all fail the same assertion. STATED COVERAGE LIMIT, TWO-PART. Run time: the vector ranges over the payload space the lookup can be given today and does NOT reach a future flatten attribute, a hand-written Serialize impl, a serialize_with or an alternate response wrapper. Compile time: the wildcard-free match makes a new TrustBinding variant fail to compile.",
    "NEGATIVE GUARDS: no write_lock acquisition, no trust write, no schema change, no second resolver, no custom serializer, no flatten, no branch generation, no new shared error variant. No browser, CORS or cross-transport runtime-equivalence claim is made."
  ],
  "context_blocks": [
    {
      "ref": "crates/hylla-fe-api/src/bin/devserver.rs:640-642",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "the three existing trust routes the new one registers beside",
      "anchor_text": ".route(\"/trust_check\", post(trust_check))"
    },
    {
      "ref": "crates/hylla-fe-api/src/bin/devserver.rs:941",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "TrustCheckReq, reused verbatim as the request body type",
      "anchor_text": "struct TrustCheckReq {"
    },
    {
      "ref": "crates/hylla-fe-api/Cargo.toml:52-54",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "the devserver bin's required-features gate: a featureless check compiles this file away entirely and reports a false clean, so every command here carries --all-features",
      "anchor_text": "required-features = [\"devserver\"]"
    },
    {
      "ref": "crates/hylla-settings/src/trust.rs:704",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "SettingsDb::trust_binding, the lookup this projects",
      "anchor_text": "pub async fn trust_binding("
    },
    {
      "ref": "crates/hylla-settings/src/trust.rs:351",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "high",
      "label": "trust_bind validates the path only, which is what makes the empty and metacharacter fixtures constructible",
      "anchor_text": "pub async fn trust_bind("
    },
    {
      "ref": "app/src-tauri/Cargo.toml:65",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "the hylla-fe-api path dependency: why this droplet must complete before any --manifest-path app/src-tauri command in this segment runs",
      "anchor_text": "hylla-fe-api = { path = \"../../crates/hylla-fe-api\" }"
    }
  ],
  "validation_plan": [
    "NARROWEST COVERING COMMAND: env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-fe-api --all-features -E 'test(trust_binding_route_matches_production_case_set)'. Run once and REPORT THE SELECTED COUNT, which must be nonzero. Then env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check -p hylla-fe-api --all-targets --all-features; without --all-features the bin is gated out and the check proves nothing.",
    "SINGLE ORACLE MUTATION, RUN AND OBSERVED RED: swap the Denied and Unknown tags in the projection. The vector assertion goes RED at the denied element because it compares complete deserialized bodies element by element; the router still builds, all six fixtures still seed, all six requests still return 200 and the other five elements still match - so the red is detection. Pairwise distinctness is NOT the oracle.",
    "POSITIVE CONTROL ON THE INSTRUMENT, run first: confirm the assertion goes RED under the mutation above BEFORE writing the passing version.",
    "Construction-site audit: the response type and handler do not exist today; TrustCheckReq and existing public types stay unchanged; all additions stay inside devserver.rs. Add no SettingsError variant - the exhaustive match near devserver.rs:623 would land E0004.",
    "ORDERING, EACH EDGE NAMED: blocked only by the seal and FIRST in the segment. SB-B13 follows because it validates --manifest-path app/src-tauri, which builds hylla-fe-api per app/src-tauri/Cargo.toml:65, and a mid-edit devserver.rs fails that build. No other droplet in this segment writes this file."
  ],
  "unknowns": [],
  "seams": [],
  "require_children_complete": false,
  "target_id": null,
  "qa_phase": null,
  "comments": [],
  "outcome": null
}
```

```json
{
  "sizing": { "prod_symbols": 2, "prod_loc": 45, "test_loc": 95, "prod_files": 1 },
  "sizing_rederived": [
    {
      "ts": "2026-09-09T00:00:00Z",
      "by": "planner-opus-fallback",
      "basis": "PLANNER MEASURE against real bytes. prod_symbols 2 = the state-tagged response type and the trust_binding handler; the route line is a one-line edit inside the existing builder near devserver.rs:640-642 and is not a symbol. prod_loc 45 = response type ~14, handler with wildcard-free match and SettingsDb access ~30, one route line. prod_files 1. test_loc 95 = router construction, one real in-memory SettingsDb, six fixture setups, six oneshot requests with body collection, and the expected vector; measured against the existing oneshot test style in the same file. Absorbs the test bodies formerly carried by SB-B6 and SB-B8, which is why this is above the 60 the prior SB-B2 recorded.",
      "derived": { "prod_symbols": 2, "prod_loc": 45, "test_loc": 95, "prod_files": 1 },
      "drift": { "test_loc": { "recorded": 60, "measured": 95 }, "prod_loc": { "recorded": 42, "measured": 45 } }
    }
  ]
}
```

---

# SB-B15

```json
{
  "id": "SB-B15",
  "cascade": "36-2026-09-06-space-corpus-binding",
  "parent": "SB-B-v3",
  "structural_type": "droplet",
  "kind": "build",
  "lens": null,
  "title": "one function partitions the desktop argument list between both of its consumers",
  "objective": "THE PRIOR PLAN NAMED THIS INTERACTION AND COULD NOT OBSERVE IT, which is why the shape changes here rather than the wording. app/src-tauri/src/lib.rs:23 fn parse_launch_dir() -> Option<String> takes no parameter and reads std::env::args directly, skipping dash-prefixed tokens and adopting the first operand that canonicalizes to a directory - so a --hylla-config VALUE naming a directory is silently swallowed as the launch dir, and no test can supply an argument list to demonstrate it. Introduce CliArgs and parse_cli_args, both anchor_state=new, in app/src-tauri/src/hylla.rs: parse_cli_args takes an iterator of strings and returns Result<CliArgs, Box<dyn std::error::Error>>, where CliArgs carries the optional configuration path as Utf8PathBuf and the optional launch directory as String. A value-taking flag consumes its following token; a trailing --hylla-config with no value is Err naming the flag; a dash-prefixed following token is not consumed as a path; the existing bare-operand canonicalize-and-is-dir rule is preserved unchanged for the launch directory. parse_launch_dir in lib.rs (anchor_state=existing, called at :181) becomes a thin caller reading std::env::args and returning the launch_dir field. env::args is explicitly permitted outside hylla-config by xtask/src/env_guard.rs. THAT REFACTOR IS THE WHOLE POINT: both claims collapse into ONE vector comparison over one function's output, so the interaction is asserted rather than guarded.",
  "status": "pending",
  "risky": false,
  "blocked_by": ["SB-B13"],
  "paths": ["app/src-tauri/src/hylla.rs", "app/src-tauri/src/lib.rs"],
  "crates": ["app/src-tauri"],
  "acceptance": [
    "ONE ORACLE: cli_args_partition_matches_declaration compares the ORDERED VECTOR of normalized parse_cli_args outcomes against the exact expected vector over these argument lists: empty, a bare existing directory operand, --hylla-config followed by a file path, --hylla-config followed by an EXISTING DIRECTORY, --hylla-config as the final token, --hylla-config followed by another dash-prefixed flag, and --hylla-config followed by a file path with a bare existing directory operand after it. The comparison covers BOTH fields of CliArgs at once, so the existing-directory case asserts config is that directory AND launch_dir is None in the same element - a second consumer swallowing the flag's value fails the same assertion that a missing-value error failing to be raised does. Supplied paths are preserved verbatim. The function reads neither process argv nor the environment. STATED COVERAGE LIMIT: this ranges over the declared argument shapes for THIS flag plus the preserved bare-operand rule; it says nothing about any other flag the binary may later accept, and the canonicalize-and-is-dir rule remains filesystem-dependent, so its fixtures are real temporary directories rather than synthetic strings.",
    "NEGATIVE GUARDS: parse_launch_dir keeps its signature and its existing bare-operand behaviour and gains no new public surface; no configuration discovery, no environment read, no clap dependency, no second argv scan anywhere in the crate. The helper stays crate-visible until SB-B17 integrates it and the build is clippy-clean under -D warnings."
  ],
  "context_blocks": [
    {
      "ref": "app/src-tauri/src/lib.rs:23-37",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "parse_launch_dir, the second argv consumer being refactored to delegate; it skips dash-prefixed tokens and adopts the first operand canonicalizing to a directory, and is called at :181 - re-derive both",
      "anchor_text": "fn parse_launch_dir() -> Option<String> {"
    },
    {
      "ref": "app/src-tauri/src/hylla.rs",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "where the new partition function lands; init_state near :433 is the eventual caller and is not touched by this droplet - re-derive"
    },
    {
      "ref": "crates/hylla-fe-api/src/bin/devserver.rs",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "medium",
      "label": "db_path_arg and settings_db_path_arg: the in-repo argv-scan style and its loud missing-value error, returning a boxed error from a string literal"
    },
    {
      "ref": "xtask/src/env_guard.rs:461-470",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "medium",
      "label": "the guard bans env::var outside hylla-config and explicitly never flags env::args, which is why parse_launch_dir may keep reading process argv - re-derive",
      "anchor_text": "fn does_not_flag_env_args() {"
    },
    {
      "ref": "app/src-tauri/Cargo.toml:60",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "medium",
      "label": "camino supplies Utf8PathBuf for the CliArgs field - re-derive",
      "anchor_text": "camino = \"1\""
    }
  ],
  "validation_plan": [
    "NARROWEST COVERING COMMAND: env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run --manifest-path app/src-tauri/Cargo.toml -E 'test(cli_args_partition_matches_declaration)'. Run once and REPORT THE SELECTED COUNT, which must be nonzero. Then env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets.",
    "SINGLE ORACLE MUTATION, RUN AND OBSERVED RED: stop consuming the token after --hylla-config, so the flag's value falls through to the launch-directory rule. The vector assertion goes RED at the existing-directory element, because that element pins config=Some(dir) AND launch_dir=None and the mutation inverts both; every list still parses and returns, and the missing-value and dash-follows elements still match - so the red is detection at the assertion. This is the exact defect the superseded plan could name and not observe.",
    "POSITIVE CONTROL ON THE INSTRUMENT, run first: confirm the assertion goes RED under the mutation above BEFORE writing the passing version, so a vector built over zero lists cannot pass as a proof.",
    "Verify parse_launch_dir's observable behaviour is unchanged for a bare directory operand by keeping and running any existing lib.rs test that covers it; a behaviour change there is a refactor defect, not a feature.",
    "ORDERING, EACH EDGE NAMED: SB-B13 precedes because both write app/src-tauri/src/lib.rs and SB-B13 is the prior writer, and because mutating this crate concurrently with its suite is forbidden. SB-B16 follows because both write app/src-tauri/src/hylla.rs."
  ],
  "unknowns": [],
  "seams": [],
  "require_children_complete": false,
  "target_id": null,
  "qa_phase": null,
  "comments": [],
  "outcome": null
}
```

```json
{
  "sizing": { "prod_symbols": 3, "prod_loc": 52, "test_loc": 75, "prod_files": 2 },
  "sizing_rederived": [
    {
      "ts": "2026-09-09T00:00:00Z",
      "by": "planner-opus-fallback",
      "basis": "PLANNER MEASURE against real bytes. prod_symbols 3 = CliArgs and parse_cli_args (new) plus parse_launch_dir (changed, app/src-tauri/src/lib.rs:23-37). prod_loc 52 = the struct ~6, the partition loop carrying both the flag rule and the preserved canonicalize-and-is-dir rule ~38 (the existing parse_launch_dir body is 15 lines and moves in whole), plus the ~8-line thin caller replacing it. prod_files 2. test_loc 75 = seven argument lists with two real temporary directories, a normalization helper mapping the boxed error to a comparable form, and the expected vector. The superseded SB-B9 recorded all zeros while naming a new production symbol; this is the first measured figure for this seam.",
      "derived": { "prod_symbols": 3, "prod_loc": 52, "test_loc": 75, "prod_files": 2 },
      "drift": { "prod_symbols": { "recorded": 0, "measured": 3 }, "prod_loc": { "recorded": 0, "measured": 52 }, "test_loc": { "recorded": 0, "measured": 75 }, "prod_files": { "recorded": 0, "measured": 2 } }
    }
  ]
}
```

---

# SB-B16

```json
{
  "id": "SB-B16",
  "cascade": "36-2026-09-06-space-corpus-binding",
  "parent": "SB-B-v3",
  "structural_type": "droplet",
  "kind": "build",
  "lens": null,
  "title": "load an optional pointed TOML or return its real error",
  "objective": "Introduce load_config_layer, anchor_state=new, in app/src-tauri/src/hylla.rs, taking Option<&Utf8Path> and returning Result<Option<Layer>, Box<dyn std::error::Error>>. None stays None; Some delegates to Layer::from_file at crates/hylla-config/src/layers.rs:61, anchor_state=existing, WITHOUT swallowing the error. The caller owns refusal delivery. Keep the loaded Layer available for reuse in both desktop cascades so the file need not be reread after settings startup; Layer already derives Clone.",
  "status": "pending",
  "risky": false,
  "blocked_by": ["SB-B15"],
  "paths": ["app/src-tauri/src/hylla.rs"],
  "crates": ["app/src-tauri"],
  "acceptance": [
    "ONE ORACLE: config_file_result_matches_input compares the ORDERED VECTOR of normalized loader outcomes against the exact expected vector for an absent declaration, a valid temporary TOML, a nonexistent path and a malformed temporary TOML. The valid result retains its declared sentinel value; both invalid results are errors retaining the offending path and the cause. Returning an absent layer for a failed load fails this assertion. STATED COVERAGE LIMIT: this ranges over the four declared input shapes; it makes no claim about every malformed TOML document, about filesystem permission classes, or about what any consumer later does with the returned Layer.",
    "NEGATIVE GUARDS: no new error type, no path computation, no discovery, no environment read. The helper stays crate-visible until SB-B17 integrates it and the build is clippy-clean under -D warnings."
  ],
  "context_blocks": [
    {
      "ref": "app/src-tauri/src/hylla.rs",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "parse_cli_args from SB-B15 lands here; this loader sits beside it and SB-B17 integrates both"
    },
    {
      "ref": "crates/hylla-config/src/layers.rs:61",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "Layer::from_file, the loader this delegates to without swallowing; the Clone derive sits near :37 - re-derive",
      "anchor_text": "pub fn from_file("
    },
    {
      "ref": "app/src-tauri/Cargo.toml:60",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "medium",
      "label": "camino supplies Utf8Path for the signature - re-derive",
      "anchor_text": "camino = \"1\""
    }
  ],
  "validation_plan": [
    "NARROWEST COVERING COMMAND: env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run --manifest-path app/src-tauri/Cargo.toml -E 'test(config_file_result_matches_input)'. Run once and REPORT THE SELECTED COUNT, which must be nonzero. Then env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets.",
    "SINGLE ORACLE MUTATION, RUN AND OBSERVED RED: replace a failed Layer::from_file result with Ok(None). The vector assertion goes RED on both the nonexistent-path and malformed-TOML elements because each pins an expected error carrying the offending path; the absent and valid elements still match and every call still returns, so the red is detection.",
    "POSITIVE CONTROL ON THE INSTRUMENT, run first: confirm the assertion goes RED under the mutation above BEFORE writing the passing version.",
    "ORDERING, EACH EDGE NAMED: SB-B15 precedes because both write app/src-tauri/src/hylla.rs. SB-B17 follows for the same file and consumes this loader."
  ],
  "unknowns": [],
  "seams": [],
  "require_children_complete": false,
  "target_id": null,
  "qa_phase": null,
  "comments": [],
  "outcome": null
}
```

```json
{
  "sizing": { "prod_symbols": 1, "prod_loc": 14, "test_loc": 60, "prod_files": 1 },
  "sizing_rederived": [
    {
      "ts": "2026-09-09T00:00:00Z",
      "by": "planner-opus-fallback",
      "basis": "PLANNER MEASURE. prod_symbols 1 = load_config_layer. prod_loc 14 = signature, None arm, delegation to Layer::from_file with the error boxed rather than swallowed, plus rustdoc. prod_files 1. test_loc 60 = four inputs with two temporary files written in-test, a normalization helper mapping the boxed error to a comparable form, and the expected vector. The superseded SB-B10 recorded all zeros while naming load_config_layer in its own objective; this is the first measured figure.",
      "derived": { "prod_symbols": 1, "prod_loc": 14, "test_loc": 60, "prod_files": 1 },
      "drift": { "prod_symbols": { "recorded": 0, "measured": 1 }, "prod_loc": { "recorded": 0, "measured": 14 }, "test_loc": { "recorded": 0, "measured": 60 }, "prod_files": { "recorded": 0, "measured": 1 } }
    }
  ]
}
```

---

# SB-B17

```json
{
  "id": "SB-B17",
  "cascade": "36-2026-09-06-space-corpus-binding",
  "parent": "SB-B-v3",
  "structural_type": "droplet",
  "kind": "build",
  "lens": null,
  "title": "the desktop honours an explicit config file the way the CLI does",
  "objective": "Integrate the optional Layer returned by SB-B16 into both desktop cascades without discarding persisted models. Existing anchors in app/src-tauri/src/hylla.rs, all anchor_state=existing and ALL TO BE RE-DERIVED: build_cascade near 205, push_shipped_defaults near 218, settings_model_layer near 236, build_cascade_with_settings near 274, build_state_with near 310, build_state_from near 328, init_state near 433. Introduce build_state_with_config and injected-layer cascade helpers, anchor_state=new, preserving the existing no-file wrappers so current call sites keep compiling. Bootstrap precedence is shipped defaults then explicit file then environment. Governing precedence is shipped defaults then persisted model settings then explicit file then environment, matching the CLI's operator-overrides placement in crates/hylla-cli/src/cmd/common.rs. Clone the loaded Layer as needed; Layer already implements Clone. init_state parses and loads the declaration before entering the state builder; until SB-B18 lands, use a cause-specific expect at that declaration boundary.",
  "status": "pending",
  "risky": false,
  "blocked_by": ["SB-B16"],
  "paths": ["app/src-tauri/src/hylla.rs"],
  "crates": ["app/src-tauri"],
  "acceptance": [
    "ONE ORACLE: config_layer_resolves_pointed_root compares the RESOLVED-ROOT observations from the actual bootstrap and governing cascade constructors against their expected roots across file-present, file-absent and environment-overrides-file controls. Use a real temporary TOML and injected environment Layers, never process environment mutation. The file-present roots equal the declared root; the no-file controls use a distinct explicit test base; an injected environment data_dir wins in both cascades. This detects adding the file to bootstrap while dropping it during the governing rebuild. STATED COVERAGE LIMIT, AND IT IS THE HONEST ONE: this observes RESOLVED ROOTS ONLY. The root comes from data_dir and the model key from models.embed_content, so this oracle cannot see model-settings preservation at all - that is the negative guard below, not an observable, and the parent clause says so.",
    "NEGATIVE GUARDS: preserve settings_model_layer and its position below the operator file and the environment; preserve resolver ownership in resolve_data_dirs; add no discovery and no alternate path computation; update the affected cascade and startup rustdoc to describe the implemented precedence; keep later settings and storage errors at the existing state-construction boundary. These are implementation guards and introduce no second oracle."
  ],
  "context_blocks": [
    {
      "ref": "app/src-tauri/src/hylla.rs",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "build_cascade with no file layer, build_cascade_with_settings, build_state_from taking the cascade injected, init_state - every coordinate in the objective is a hint to re-derive"
    },
    {
      "ref": "crates/hylla-cli/src/cmd/common.rs",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "the CLI cascade precedence to mirror: defaults, then the optional from_file layer, then from_env"
    },
    {
      "ref": "crates/hylla-config/src/data_dir.rs:182",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "high",
      "label": "resolve_data_dirs stays the sole resolver - re-derive",
      "anchor_text": "pub fn resolve_data_dirs("
    },
    {
      "ref": "docs/cascades/36-2026-09-06-space-corpus-binding/SB.json",
      "anchor_state": "existing",
      "kind": "record",
      "importance": "high",
      "label": "acceptance clause 3, THE APP ACCEPTS AN EXPLICIT DECLARATION THE WAY THE CLI DOES, is the developer-ratified authority for this leg existing at all"
    }
  ],
  "validation_plan": [
    "NARROWEST COVERING COMMAND: env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run --manifest-path app/src-tauri/Cargo.toml -E 'test(config_layer_resolves_pointed_root)'. Run once and REPORT THE SELECTED COUNT, which must be nonzero. Then env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets.",
    "SINGLE ORACLE MUTATION, RUN AND OBSERVED RED: omit the file layer from the GOVERNING rebuild while retaining it in bootstrap. The governing-root observation goes RED against its expected declared root while the bootstrap observation still passes - precisely the asymmetry this oracle exists to catch - and both cascades still construct, so the red is detection.",
    "POSITIVE CONTROL ON THE INSTRUMENT, run first: confirm the assertion goes RED under the mutation above BEFORE writing the passing version.",
    "Preserve and run the existing desktop tests covering settings-backed startup and state construction. build_cascade call sites re-derived: app/src-tauri/src/hylla.rs:277 is PRODUCTION inside build_cascade_with_settings at :274, and 493, 539, 637, 661 and 856 are FIVE test calls. Preserving the no-file wrappers means none of those five needs a signature rewrite.",
    "ORDERING, EACH EDGE NAMED: SB-B16 precedes because both write app/src-tauri/src/hylla.rs and this droplet consumes its loader. SB-B19 follows for the same file."
  ],
  "unknowns": [],
  "seams": [],
  "require_children_complete": false,
  "target_id": null,
  "qa_phase": null,
  "comments": [],
  "outcome": null
}
```

```json
{
  "sizing": { "prod_symbols": 4, "prod_loc": 48, "test_loc": 70, "prod_files": 1 },
  "sizing_rederived": [
    {
      "ts": "2026-09-09T00:00:00Z",
      "by": "planner-opus-fallback",
      "basis": "CARRIED from SB-B3's canonical re-derived figure (4 / 48 / 80 / 1) with ONE correction the superseded record itself flagged and never applied: its basis prose said four existing build_cascade test call sites while its own validation plan and my re-derivation both count FIVE (app/src-tauri/src/hylla.rs 493, 539, 637, 661, 856, with 277 production inside build_cascade_with_settings at 274). test_loc drops 80 to 70 because preserving the no-file wrappers means those five call sites need no expect and no rewrite at all - the 80 figure was priced for a call-site sweep this droplet's own objective removes. prod_symbols 4 = build_state_with_config plus the injected-layer bootstrap and governing helpers plus the changed build_cascade.",
      "derived": { "prod_symbols": 4, "prod_loc": 48, "test_loc": 70, "prod_files": 1 },
      "drift": { "test_loc": { "recorded": 80, "measured": 70 } }
    }
  ]
}
```

---

# SB-B18

```json
{
  "id": "SB-B18",
  "cascade": "36-2026-09-06-space-corpus-binding",
  "parent": "SB-B-v3",
  "structural_type": "droplet",
  "kind": "build",
  "lens": null,
  "title": "desktop startup selects refusal only for an argv or file-loading error",
  "objective": "Replace the declaration-boundary expect introduced by SB-B17 with a testable conditional before state construction. init_state sits in app/src-tauri/src/hylla.rs near :433, anchor_state=existing - re-derive. Add accept_config_or_else, anchor_state=new: it consumes Result<T,E>, returns the Ok value, and invokes an injected FnOnce(E) -> T only for Err. Production supplies a diverging refusal closure that builds a fresh environment-only Cascade, obtains SB-B19's delivery report, prints it and exits 1. The accepted optional Layer goes to SB-B17's build_state_with_config. Later settings and storage errors keep the existing state-construction expect. No boxed-error downcast and no error-string classification is needed, because argv parsing and file loading are separated before asynchronous state construction. THE INTEGRATION INTO init_state IS NOT ASSERTED HERE and an inert change defining the conditional without wiring it satisfies this oracle - SB-B20 is the droplet that discriminates that case. THIS DROPLET EXISTS SEPARATELY BECAUSE ITS Ok ARM IS NOT OBSERVABLE AT PROCESS LEVEL: a valid declaration launches a window and never exits, so SB-B20 cannot spawn a control for it and an elapsed-time success inference is refused.",
  "status": "pending",
  "risky": false,
  "blocked_by": ["SB-B19"],
  "paths": ["app/src-tauri/src/hylla.rs"],
  "crates": ["app/src-tauri"],
  "acceptance": [
    "ONE ORACLE: config_refusal_selection_matches_result compares the observed outcome of the exact production accept_config_or_else against the expected accepted value or refusal marker for Ok(Some(layer)), Ok(None) and Err. The test callback returns a distinct marker instead of exiting; no Tauri Builder and no child process is started. A valid declaration and an absent declaration retain their values and do not invoke refusal; an error invokes refusal with that error. STATED COVERAGE LIMIT: this observes the CONDITIONAL only. It does not observe that init_state calls it, and no clause here claims it does.",
    "NEGATIVE GUARDS: do not classify errors from build_state_with_config as file-loading errors; do not bypass persisted-model construction; do not add a progress-only launch flag; do not move logging initialization. The production error closure never continues into state construction."
  ],
  "context_blocks": [
    {
      "ref": "app/src-tauri/src/hylla.rs",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "init_state and its existing expect naming the libsql FeApi as the cause; the declaration-boundary expect SB-B17 leaves behind is what this replaces"
    },
    {
      "ref": "app/src-tauri/tests/log_refusal.rs:21",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "high",
      "label": "the shipped child-process refusal pattern this mirrors in shape: spawn the binary, assert exit 1, refusal exits before Builder",
      "anchor_text": "let mut child = Command::new(env!(\"CARGO_BIN_EXE_terax\"))"
    },
    {
      "ref": "app/src-tauri/src/lib.rs:245",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "high",
      "label": "init_state is evaluated inside the builder chain before run, so an exit there precedes any window - re-derive",
      "anchor_text": ".manage(hylla::init_state())"
    }
  ],
  "validation_plan": [
    "NARROWEST COVERING COMMAND: env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run --manifest-path app/src-tauri/Cargo.toml -E 'test(config_refusal_selection_matches_result)'. Run once and REPORT THE SELECTED COUNT, which must be nonzero. Then env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets.",
    "SINGLE ORACLE MUTATION, RUN AND OBSERVED RED: make accept_config_or_else invoke refusal for an Ok input. The valid-input outcome assertion goes RED because it compares the returned value against the accepted layer and receives the marker instead; the function still returns and the Err arm still behaves, so the red is detection. There is no timeout-based success oracle anywhere in this droplet.",
    "POSITIVE CONTROL ON THE INSTRUMENT, run first: confirm the assertion goes RED under the mutation above BEFORE writing the passing version.",
    "Review init_state's production use of the tested conditional and of the fresh environment-only diagnostic cascade. This is a non-spawning conditional proof and the review does not substitute for SB-B20's observation.",
    "ORDERING, EACH EDGE NAMED: SB-B19 precedes because both write app/src-tauri/src/hylla.rs and this droplet consumes its report. SB-B20 follows because it compiles and spawns the binary this droplet finishes wiring."
  ],
  "unknowns": [],
  "seams": [],
  "require_children_complete": false,
  "target_id": null,
  "qa_phase": null,
  "comments": [],
  "outcome": null
}
```

```json
{
  "sizing": { "prod_symbols": 1, "prod_loc": 14, "test_loc": 55, "prod_files": 1 },
  "sizing_rederived": [
    {
      "ts": "2026-09-09T00:00:00Z",
      "by": "planner-opus-fallback",
      "basis": "CARRIED UNCHANGED from SB-B4, whose figures were measured and which neither lens contested in either round. prod_symbols 1 = accept_config_or_else; the init_state wiring and the diverging production closure are edits inside an existing function. Re-checked against app/src-tauri/src/hylla.rs:433 this session.",
      "derived": { "prod_symbols": 1, "prod_loc": 14, "test_loc": 55, "prod_files": 1 },
      "drift": {}
    }
  ]
}
```

---

# SB-B19

```json
{
  "id": "SB-B19",
  "cascade": "36-2026-09-06-space-corpus-binding",
  "parent": "SB-B-v3",
  "structural_type": "droplet",
  "kind": "build",
  "lens": null,
  "title": "deliver a config refusal through an independent diagnostic root",
  "objective": "Introduce config_refusal_report, anchor_state=new, in app/src-tauri/src/hylla.rs. Given the rendered declaration error and an explicitly injected diagnostic Cascade, resolve its root ONLY through resolve_data_dirs at crates/hylla-config/src/data_dir.rs:182, anchor_state=existing - re-derive, create the root when needed, and write config-refusal.txt verbatim. Return the stderr report naming the artifact. If resolution or writing fails, return the original refusal followed by a named no-durable-copy reason. Production integration in SB-B18 supplies a fresh environment-only cascade, deliberately excluding the rejected file. This diagnostic destination never resumes startup with a fallback configuration. THIS DROPLET EXISTS SEPARATELY BECAUSE ITS TWO FAILURE ARMS ARE NOT REACHABLE FROM A SPAWNED CHILD: an unwritable diagnostic root and a resolver error cannot be induced through the binary's argument list, so SB-B20's process oracle observes only the writable arm.",
  "status": "pending",
  "risky": false,
  "blocked_by": ["SB-B17"],
  "paths": ["app/src-tauri/src/hylla.rs"],
  "crates": ["app/src-tauri"],
  "acceptance": [
    "ONE ORACLE: config_refusal_delivery_matches_outcome compares the delivery observation - the returned report together with the readable artifact contents - against the expected outcome for a writable temporary diagnostic root, for a deliberately unwritable root represented by a regular file, and for a diagnostic resolver error. On success the artifact equals the rendered refusal byte for byte and the report names that exact artifact. On failure the report retains the refusal and names the delivery error, with no claim that a durable copy exists. All three arms are the SAME delivery-result decision under different environments, not three contracts. No GUI and no process exit occurs in this test. STATED COVERAGE LIMIT: this ranges over the three declared environment shapes; it makes no claim about every filesystem failure class and none about what the caller does with the returned report.",
    "NEGATIVE GUARDS: invent no second path fallback when the diagnostic root cannot be written; leave app/src-tauri/src/lib.rs and its existing log-refusal writer unchanged; the diagnostic cascade never becomes a startup configuration. The helper stays crate-visible until SB-B18 integrates it and the build is clippy-clean under -D warnings."
  ],
  "context_blocks": [
    {
      "ref": "app/src-tauri/src/hylla.rs",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "build_state_with_config from SB-B17 lands here; this helper sits beside it and SB-B18 integrates it"
    },
    {
      "ref": "crates/hylla-config/src/data_dir.rs:182",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "resolve_data_dirs is the ONLY permitted resolver for the diagnostic root - re-derive",
      "anchor_text": "pub fn resolve_data_dirs("
    },
    {
      "ref": "app/src-tauri/src/lib.rs",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "high",
      "label": "the existing log-refusal writer shows the rendered-plus-artifact stderr shape to mirror; read only, this droplet does not edit this file"
    }
  ],
  "validation_plan": [
    "NARROWEST COVERING COMMAND: env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run --manifest-path app/src-tauri/Cargo.toml -E 'test(config_refusal_delivery_matches_outcome)'. Run once and REPORT THE SELECTED COUNT, which must be nonzero. Then env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets.",
    "SINGLE ORACLE MUTATION, RUN AND OBSERVED RED: report successful delivery while omitting the write. The ARTIFACT half of the delivery assertion goes RED on the writable arm because it reads the file back and compares bytes; the report string still returns and both failure arms still behave, so setup is intact and the red is detection.",
    "POSITIVE CONTROL ON THE INSTRUMENT, run first: confirm the assertion goes RED under the mutation above BEFORE writing the passing version.",
    "ORDERING, EACH EDGE NAMED: SB-B17 precedes because both write app/src-tauri/src/hylla.rs. SB-B18 follows for the same file and consumes this report."
  ],
  "unknowns": [],
  "seams": [],
  "require_children_complete": false,
  "target_id": null,
  "qa_phase": null,
  "comments": [],
  "outcome": null
}
```

```json
{
  "sizing": { "prod_symbols": 1, "prod_loc": 34, "test_loc": 70, "prod_files": 1 },
  "sizing_rederived": [
    {
      "ts": "2026-09-09T00:00:00Z",
      "by": "planner-opus-fallback",
      "basis": "PLANNER MEASURE. prod_symbols 1 = config_refusal_report. prod_loc 34 = resolve through resolve_data_dirs, create_dir_all, write config-refusal.txt, build the success report naming the artifact, build the two failure reports naming the delivery error, plus rustdoc. prod_files 1. test_loc 70 = three environment arms with a temporary dir, a regular file standing in for an unwritable root, an injected cascade that fails resolution, plus artifact read-back and byte comparison. The superseded SB-B11 recorded all zeros while naming config_refusal_report in its own objective; this is the first measured figure.",
      "derived": { "prod_symbols": 1, "prod_loc": 34, "test_loc": 70, "prod_files": 1 },
      "drift": { "prod_symbols": { "recorded": 0, "measured": 1 }, "prod_loc": { "recorded": 0, "measured": 34 }, "test_loc": { "recorded": 0, "measured": 70 }, "prod_files": { "recorded": 0, "measured": 1 } }
    }
  ]
}
```

---

# SB-B20

```json
{
  "id": "SB-B20",
  "cascade": "36-2026-09-06-space-corpus-binding",
  "parent": "SB-B-v3",
  "structural_type": "droplet",
  "kind": "build",
  "lens": null,
  "title": "observe the refused desktop executable and its diagnostic artifact",
  "objective": "Add a process integration regression for the fully wired refusal in a new app/src-tauri/tests/config_refusal.rs. Spawn ONLY a launch whose --hylla-config names a nonexistent file. Observe exit status, stderr and config-refusal.txt as ONE process-delivery outcome. THIS IS THE SEGMENT'S INTEGRATION OBSERVER: SB-B18 proves the conditional in isolation and an inert SB-B18 that never wires init_state passes its own oracle, so the discrimination lives here - an unwired init_state panics at SB-B17's declaration-boundary expect, exits 101 rather than 1, and writes no artifact. No valid-declaration child is spawned and no elapsed-time success inference is made: a valid launch opens a window and never exits, which is why SB-B18 remains a separate droplet rather than being folded in here.",
  "status": "pending",
  "risky": false,
  "blocked_by": ["SB-B18"],
  "paths": ["app/src-tauri/tests/config_refusal.rs"],
  "crates": ["app/src-tauri"],
  "acceptance": [
    "ONE ORACLE: config_refusal_process_outcome_matches_contract spawns CARGO_BIN_EXE_terax with --hylla-config naming a nonexistent path, a temporary HYLLA_DATA_DIR and RUST_LOG set to error. It observes exit status EXACTLY 1, a readable config-refusal.txt naming the offending path, and stderr CONTAINING the artifact text and the named delivery line. Containment rather than exact equality, and RUST_LOG pinned to error, because log initialization runs before init_state and any WARN or INFO line emitted between them would break an exact-equality assertion for a reason unrelated to this contract. Because an unwired init_state panics and exits 101 with no artifact, this same assertion discriminates an inert SB-B18. Use bounded waiting only as a failure ceiling; kill and reap on timeout. STATED COVERAGE LIMIT: this observes the refused path only. It makes no claim about the accepted path, which is not observable at process level without launching a window, and a regression bypassing refusal could still reach a window before the ceiling - that is a residual hazard, not a claimed prevention guarantee.",
    "NEGATIVE GUARDS: scrub inherited HYLLA_STORAGE__DB_PATH from the child environment so the fixture has one declared path authority; reap the child on every failure path; add no production symbol and no public type."
  ],
  "context_blocks": [
    {
      "ref": "app/src-tauri/tests/log_refusal.rs:21",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "the shipped child-process refusal pattern to mirror: spawn CARGO_BIN_EXE_terax, assert exit 1, refusal exits before Builder - re-derive",
      "anchor_text": "let mut child = Command::new(env!(\"CARGO_BIN_EXE_terax\"))"
    },
    {
      "ref": "app/src-tauri/Cargo.toml:2",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "the package name is why CARGO_BIN_EXE_terax resolves - re-derive",
      "anchor_text": "name = \"terax\""
    },
    {
      "ref": "app/src-tauri/src/hylla.rs",
      "anchor_state": "existing",
      "kind": "file",
      "importance": "critical",
      "label": "init_state after SB-B18 - the wiring this test observes from outside the process"
    }
  ],
  "validation_plan": [
    "NARROWEST COVERING COMMAND: env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run --manifest-path app/src-tauri/Cargo.toml -E 'test(config_refusal_process_outcome_matches_contract)'. Run once and REPORT THE SELECTED COUNT, which must be nonzero - the filter matches the TEST name, not the file stem. Then env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets.",
    "SINGLE ORACLE MUTATION, RUN AND OBSERVED RED: restore a panic at the declaration boundary in place of the SB-B18 conditional. The process-outcome assertion goes RED on exit status, 101 rather than 1, and on the missing artifact; the child still spawns and still terminates, so the fixture and the wait path are intact and the red is detection. Do NOT claim panic text necessarily omits the offending path - the status and artifact legs carry the discrimination.",
    "POSITIVE CONTROL ON THE INSTRUMENT, run first: confirm the assertion goes RED under the mutation above BEFORE writing the passing version, so a test that never spawns cannot pass as a proof.",
    "Run the existing log-refusal integration test unchanged as a regression check. Its pass does not substitute for this assertion.",
    "Keep fixture creation, process waiting and output collection bounded; reap the child on every failure path.",
    "ORDERING, EACH EDGE NAMED: SB-B18 precedes because this droplet compiles and spawns the binary SB-B18 finishes wiring, and because both validate the same crate. THIS DROPLET IS THE SEGMENT TAIL: SB-A3 must block on it, which is the single edge keeping every Cargo command in this segment out of the Playwright window, since Playwright's webServer runs cargo run against the same gate target dir and would contend for the package-cache lock."
  ],
  "unknowns": [
    "SB-A3.blocked_by currently names SB-B12, the superseded tail. It needs repointing to SB-B20. This planner is forbidden to touch any SB-A record while the A arm is being re-cut concurrently; the orchestrator reconciles."
  ],
  "seams": [],
  "require_children_complete": false,
  "target_id": null,
  "qa_phase": null,
  "comments": [],
  "outcome": null
}
```

```json
{
  "sizing": { "prod_symbols": 0, "prod_loc": 0, "test_loc": 65, "prod_files": 0 },
  "sizing_rederived": [
    {
      "ts": "2026-09-09T00:00:00Z",
      "by": "planner-opus-fallback",
      "basis": "PLANNER MEASURE. prod_symbols 0, prod_loc 0 and prod_files 0 are CORRECT and measured, not unfilled: this droplet adds a test file and touches no production module, and its objective says so. That is exactly why the whole file is in paths. test_loc 65 = a new app/src-tauri/tests/config_refusal.rs holding the spawn with a scrubbed and pinned child environment, bounded wait with kill-and-reap on every failure path, status comparison, artifact read-back and two stderr containment assertions; measured against app/src-tauri/tests/log_refusal.rs, which does the same job at 21 lines for a single assertion. The superseded SB-B12 recorded test_loc 0 while its own paths added this file.",
      "derived": { "prod_symbols": 0, "prod_loc": 0, "test_loc": 65, "prod_files": 0 },
      "drift": { "test_loc": { "recorded": 0, "measured": 65 } }
    }
  ]
}
```

---

## MAPPING: old -> new, and WHAT IS LOST

| old | new | carries |
|---|---|---|
| `SB-B1` | `SB-B13` | intact, case set widened 4 -> 6 |
| `SB-B5` | `SB-B13` | fixture + coverage-limit prose only; **oracle deleted** |
| `SB-B7` | `SB-B13` | empty-id fixture folded into the vector |
| `SB-B2` | `SB-B14` | intact, case set widened 4 -> 6 |
| `SB-B6` | `SB-B14` | fixture + coverage-limit prose only; **oracle deleted** |
| `SB-B8` | `SB-B14` | empty-id fixture folded into the vector |
| `SB-B9` | `SB-B15` | **restructured** — guard promoted into the oracle via a production signature change |
| `SB-B10` | `SB-B16` | intact |
| `SB-B3` | `SB-B17` | intact; `test_loc` corrected 80 -> 70 |
| `SB-B11` | `SB-B19` | intact |
| `SB-B4` | `SB-B18` | intact |
| `SB-B12` | `SB-B20` | intact; stderr clause relaxed to containment + `RUST_LOG=error` |

**LOST — stated, not silently dropped:**

1. **`SB-B5`/`SB-B6`'s branch-key claim as an independently falsifiable clause.** No test remains whose SOLE failure mode is "a branch key appeared" — it is folded into exact-vector equality, which also reddens for a wrong tag or a wrong root. **Loss is diagnostic sharpness, not coverage:** the red no longer names its cause without reading the diff. Accepted deliberately; the alternative was a third attempt at an oracle Rust cannot express.
2. **`SB-B5`/`SB-B6`'s claimed run-time RANGE over enum members.** Deleted, not weakened-and-kept. The totality claim is now compile-time only (wildcard-free match ⇒ new variant fails to compile) plus a run-time range over the constructible PAYLOAD space. That is narrower than what round 2 claimed and is the only version that is true.
3. **`SB-B7`/`SB-B8` as separate regression records.** Their assertions survive as vector elements; what is lost is a per-record `-E` filter selecting the empty-id case alone. A future regression there reddens `SB-B13`/`SB-B14`'s named test instead.
4. **`SB-B3`'s `test_loc: 80` basis.** Deliberately reduced to 70 — the 80 priced a `build_cascade` call-site sweep the droplet's own no-file-wrapper preservation makes unnecessary, and the basis prose said "four" where the file has five.
5. **`SB-B12`'s exact stderr equality.** Relaxed to containment with `RUST_LOG` pinned. Loss: a stray log line between init and refusal is no longer caught. That was never this contract's subject and the strict form was a measured MINOR.
6. **NOT lost, explicitly:** the metacharacter-payload fixture; the flatten/`serialize_with`/alternate-wrapper residual; the invoke-dispatcher residual (now WRITTEN into `SB-B13.unknowns`, not narrated); `SB-B9`'s argv-swallow claim (promoted from unobservable guard to oracle element); `SB-B4`'s isolated `Ok` arm (kept as its own droplet — I checked whether it folds into `SB-B20` and it does not, because a valid declaration launches a window and never exits).

---

## SB-SEAL.blocked_by — COMPLETE desired list

```json
{
  "id": "SB-SEAL",
  "blocked_by": [
    "SB-plan-qa-proof",
    "SB-plan-qa-falsification",
    "SB-B-v3-plan-qa-proof",
    "SB-B-v3-plan-qa-falsification",
    "SB-A-v2-plan-qa-proof-r2",
    "SB-A-v2-plan-qa-falsification-r2"
  ]
}
```

B-arm change only: `SB-B-v2-plan-qa-proof-r2` / `-falsification-r2` (now terminal — SEAL acceptance clause 2 deadlock) replaced by **round-one** twins `SB-B-v3-plan-qa-proof` / `SB-B-v3-plan-qa-falsification`, which I do NOT author (FORMAT §4.6). A-arm entries left byte-identical — the sibling planner owns them. `SB-plan-qa-proof` and `SB-plan-qa-falsification` re-derived `status: pending`, non-terminal, correctly retained.

---

## OWED NON-WRITABLE FIELD EDITS (orchestrator)

1. `SB-B-v2.json` — `status: "failed"`, `superseded_by: "SB-B-v3"`.
2. `SB-B1` … `SB-B12` — each `status: "failed"`, `superseded_by` naming its row in the mapping table above. **`SB-B2` is `blocked_by: ["SB-SEAL"]` and would otherwise present a second unblocked builder target against the same seam.**
3. `SB-A3.blocked_by` — `SB-B12` -> `SB-B20`. **A-arm record; I did not touch it.**
4. `SB-B-v2-plan-qa-falsification.json` comment carrying `OWED NON-WRITABLE FIELD EDIT` — strike it; the edit was applied (`SB-SEAL.json:15-16`) and the unstruck comment is `check_nodes.py` FAIL #5.
5. `check_nodes.py` has **no orphan rule** (`rule_parent_resolves` fires only on a non-null unresolved parent) — it returned GREEN over eight orphans in round 1. Not mine to fix; naming it so the next reader does not treat GREEN as parent verification.

---

VERDICT: RE-CUT · 9 records emitted (`SB-B-v3` + `SB-B13`…`SB-B20`) · 12 -> 8 droplets · 5 named losses · 5 owed edits · no code/git/docs writes · **I received NO instruction preferring shell I/O over the built-in tools this session.**
