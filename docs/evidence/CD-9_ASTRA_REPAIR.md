**Supersede CD-9 with a new plan id, proposed `CD-9-R`, and give it fresh round-1 proof and falsification twins.** This is a material repair: it changes the correctness oracle, permits incremental scoring, adds executable test mechanisms and fixture paths, and replaces an unobservable universal with bounded claims. Preserve the old plan and its refutation as evidence; do not grade the replacement as round 2 of the old clause set.

No files were changed, and no Cargo commands were run. All assertion names below are proposed build deliverables, not claims that tests already exist.

**1. B1 — Replace the transpose/grouping requirement**

Current location: [CD-9.json:24](/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/16-2026-08-28-community-detection/CD-9.json:24).

Replacement clause:

> “`optimizer_recovers_planted_partition` asserts that the optimizer’s returned membership relation equals the independently specified planted membership relation on a fixed, explicitly weighted, small dense-blocks fixture, comparing membership modulo module-label renaming. The fixture records its complete declaration and is qualified as having the planted partition as its unique minimum, modulo labels, under that declaration before it is used to grade the search. This clause observes partition recovery only; orientation discrimination belongs to CD-14 and is not repeated here.”

Add a separate fixture qualification clause:

> “`optimizer_planted_fixture_has_unique_minimum` asserts that the minimum CD-12 codelength gap between the planted partition and every other unlabeled partition of the fixture is greater than the fixture’s predeclared numeric tolerance. The test enumerates all partitions of this deliberately small graph and rejects non-finite scores. This certificate covers this fixture and its recorded declaration only.”

Observable and failure:

- Recovery observes one membership relation. A merged block, split block, missing node, all-singletons result, or all-in-one result fails.
- Qualification observes the minimum competing-score gap. A tie, better competing partition, insufficient gap, or non-finite score fails. This prevents “planted” from being mistaken for proof that the objective prefers that grouping.

**Delete the transpose assertion entirely from CD-9.** Asymmetry alone does not prove a grouping must change. Nor should the lens’s broader claim of transpose invariance for this loosely specified fixture family be elevated into a theorem; the decisive defect is that the demanded difference is unjustified and conflicts with the symmetrization arm.

These are synthetic weighted inputs, **not a choice of CD-8’s production weight derivation**. Qualify explicitly labeled declaration cases for the orientation modes supplied by CD-14; a case’s orientation is a test input, not a shipping ruling. If a fixture is instead derived from Hylla imports, it must name the assumed CD-8 weight and orientation arms and remain conditional on the developer ruling.

**2. B2 — Replace the universal constants claim with bounded behavioral evidence**

Current location: [CD-9.json:28](/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/16-2026-08-28-community-detection/CD-9.json:28).

I would not adopt the suggested source scan as proof of this universal. A syntax scan can range over source items; it cannot thereby establish that **every value capable of affecting partition membership** originates in a declaration. Literals, derived expressions, algorithmic constants, PRNG mechanics and policy are not distinguished by scanning names or numbers.

Replace clause 5 with these separate, bounded clauses:

> “`optimizer_iteration_limit_controls_stop` asserts the expected termination-reason and completed-iteration-count pair for two otherwise identical declarations on a fixed fixture: a small limit reached before convergence and a generous limit permitting convergence. Expected counts are fixed before the optimizer result is observed. Coverage is limited to iteration-limit application on this fixture; it does not establish absence of other compiled policy.”

> “`optimizer_epsilon_controls_stop` asserts the expected completed-iteration count for two otherwise identical declarations whose improvement epsilons lie on opposite sides of an independently CD-12-scored positive improvement on a fixed search trajectory. The iteration limit is non-binding in both cases. Coverage is limited to improvement-epsilon application on this trajectory; it does not establish absence of other compiled policy.”

The first observes termination status/count; a silent limit, ignored declaration, false convergence report, or configured count substituted for completed work fails. The second observes completed iterations; ignoring epsilon, substituting a compiled epsilon, or applying the wrong stopping comparison fails.

Use these to replace the overlapping old clause 4 as well, rather than retaining its compound claim. The epsilon fixture must specify iteration units and the stopping comparison before freezing expected counts.

Seed application gets its own clause below. Markov time and orientation remain CD-14’s concern; declaration completeness remains CD-15’s. Do not add graphify’s split policies merely to make an enumerated list appear complete.

**Coverage consequence:** this repair does **not** discharge a crate-wide absence-of-compiled-policy universal. That residual limitation must remain explicit at the root and seal; CD-10’s dependency-closure instrument cannot discharge it.

**3. M1 — Delete the inert different-seeds sentence**

Current location: [CD-9.json:26](/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/16-2026-08-28-community-detection/CD-9.json:26).

“Different seeds are permitted to differ” belongs in explanatory prose, not acceptance. Deleting it is necessary, but leaves a separate gap: a compiled seed can satisfy identical-seed determinism.

Add:

> “`optimizer_seed_controls_visit_order` asserts that the node-visitation sequences actually consumed by the production search differ for two recorded declared seeds on a fixed fixture containing a randomized visitation step. The test observes the search through a test-only trace of consumed visitation decisions, not a separately invoked PRNG helper. Coverage is seed application to this search trajectory; different final partitions are not required.”

Observable: the consumed visitation sequence. Ignoring the declared seed, using one compiled seed, or producing a trace disconnected from consumed decisions fails. A correct optimizer may still return the same optimal partition for both seeds.

Land this unit-level instrumentation and assertion in `crates/mapeq/src/optimize.rs`, already covered by CD-9’s paths.

**4. M2 — Give cross-process determinism a mechanism and path**

Replace the remainder of clause 3 with:

> “`optimizer_cross_process_assignments_match` asserts byte equality of the assignment payloads produced by two successful fresh child-process invocations with identical graph bytes and complete declaration bytes. The integration test re-executes `std::env::current_exe()` with an exact worker-test selector and a worker-mode environment marker preventing recursive spawning. Each worker invokes the public optimizer and emits one strictly parsed, nonempty assignment payload containing every input node exactly once. Serialization orders entries by stable node id and preserves returned module ids; it does not relabel modules to conceal assignment drift. Missing, malformed or incomplete payloads and unsuccessful workers fail before comparison.”

Observable: assignment payload equality. Different assignments or module ids fail; two empty outputs cannot pass.

Add **`crates/mapeq/tests/`**, concretely `crates/mapeq/tests/optimizer_process.rs`, to `paths`.

The re-execution route avoids a new binary target or manifest edit. It is a concrete choice, not the only structurally possible route: a unit-test executable can also re-execute itself. The lens overstated that exclusivity.

**5. M3 — Permit incremental deltas, lock their agreement with CD-12**

Current location: [CD-9.json:25](/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/16-2026-08-28-community-detection/CD-9.json:25).

Replace clause 2 with two clauses:

> “`optimizer_partition_score_meets_fixture_bounds` asserts that the returned partition’s CD-12 codelength is strictly below both degenerate-partition scores and no greater than the planted-partition score plus the fixture’s predeclared numeric tolerance. All scores use the same graph and declaration, and non-finite scores fail. This establishes search quality on the qualified fixture only, not global optimality on arbitrary graphs.”

> “`optimizer_delta_matches_evaluator` asserts that each production incremental move delta exercised by the test agrees, within a predeclared absolute-plus-relative tolerance, with `CD12(after) - CD12(before)` for the same graph and declaration. The test ranges over every legal single-node move from every partition of a fixed small weighted graph suite and over recorded seeded generated cases, including moves into a new module and moves emptying a source module. Comparisons use production cache state after successive moves as well as initialization. Coverage is the exercised graphs, declarations and move sequences; it is not a proof over arbitrary inputs.”

The first observes the returned partition’s score against fixed bounds. A poor partition fails.

The second observes delta residuals. A wrong sign, missing objective term, stale cache or incorrect module-removal update fails. Comparing production deltas to the independent full evaluator prevents the search from grading itself.

**Delete the ban on a second implementation of the objective.** The relevant prohibition is unverified divergence, not incremental arithmetic. These tests belong in `optimize.rs`; they do not transfer ownership of the objective formula from CD-12.

**6. M4 — Make the planted fixture consumable by CD-13**

The dependency is explicit in [CD-13.json:9](/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/16-2026-08-28-community-detection/CD-13.json:9); its exporter lands at line 20.

Add:

> “`optimizer_shared_fixture_identity` asserts that the weighted graph, complete declaration cases and planted membership loaded from `fixtures/planted.rs` equal the fixture descriptor frozen for the optimizer oracle. The shared module is ordinary Rust source without `cfg(test)` gating and depends only on the crate’s public vocabulary. The integration-test consumer imports it as an external consumer of the library, using the same module-inclusion route specified for CD-13’s exporter.”

Observable: the loaded fixture descriptor. Changed edges, weights, declaration values or memberships fail; an inaccessible module or dependence on private library internals prevents the consumer from compiling.

Add:

- `crates/mapeq/fixtures/planted.rs`
- `crates/mapeq/tests/optimizer_fixture.rs`

The CD-13 exporter can include the shared module by relative path. It does not need a public test-helper API or a new dependency. **CD-13 retains ownership of `examples/ab_export.rs`; do not add that sibling’s file to CD-9.** CD-13 must actually use this module, rather than recreate the graph.

The current defect is a missing reachability contract. No optimizer fixture exists yet, so describing an actual existing fixture as `cfg(test)` would overstate the evidence.

**7. The three minor findings**

- **Omitted fourth policy value.** [CD_PARITY_BASELINE.txt:67](/Users/evanschultz/Developer/hylla/hylla/main/docs/evidence/CD_PARITY_BASELINE.txt:67) lists four policies through line 70, including `_COHESION_SPLIT_MIN_SIZE`. Delete the erroneous inventory with old clause 5. If retained as context, use this exact text:

  > “The reference records four split policies: oversize fraction, oversize minimum size, cohesion threshold and cohesion minimum size. This inventory is historical evidence, not a complete detector of compiled policy.”

  This is context, not acceptance; no assertion is warranted for correcting a quotation.

- **Drifted anchors.** Point the specification context to [SPEC.md:446](/Users/evanschultz/Developer/hylla/hylla/main/SPEC.md:446), with the objective at line 448 and further constraints at lines 450–452. DL-254 begins at [MVP_DECISIONS_LOG.md:9234](/Users/evanschultz/Developer/hylla/hylla/main/docs/MVP_DECISIONS_LOG.md:9234). These are record corrections, not new acceptance clauses.

- **Undecomposed subtree can escape the seal.** Replace the seal’s “every twin carries an outcome” condition with:

  > “`seal_current_planner_qa_coverage` asserts that the set of current planner nodes beneath CD lacking either a supported proof twin or a supported falsification twin grading their current executable plan fields is empty.”

  Observable: the uncovered-planner set, computed by traversal rather than a handwritten inventory. A missing twin, stale target snapshot, pending verdict or refutation fails.

  Operationally, decompose CD-9-R before admitting its builders, and extend the existing seal’s blockers to any newly created planner twins. Build leaves need their normal build-QA, not invented plan-QA twins. If decomposition occurs after sealing, the barrier must be reassessed before dispatch. This is a **CD-SEAL repair**, not optimizer acceptance.

**8. Additional defects the lens missed**

**The root reproduces the false oracle.** [CD.json:24](/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/16-2026-08-28-community-detection/CD.json:24) requires transpose-induced grouping change, and line 29 treats unchanged partitions after parameter changes as failure. Both can reject correct behavior.

Delete those grouping-change discriminations at the root. Reference CD-14’s objective-level orientation/markov-time checks and CD-9-R’s seed-consumption check. Repairing only the child leaves root-to-leaf acceptance inconsistent.

**Epsilon application is untested.** Old clause 4 mentions epsilon but varies only the iteration limit. An ignored epsilon can pass. The separate epsilon clause above closes this gap.

**Planted membership is not automatically the objective optimum.** Bridge strength, weights and markov time matter. The qualification clause above supplies the missing certificate and avoids rejecting an equally good alternative without justification.

**Clause 6 re-owns CD-10 and overstates its instrument.** [CD-9.json:29](/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/16-2026-08-28-community-detection/CD-9.json:29) bans any Hylla “type, module or dependency.” Cargo’s resolved closure ranges over packages, not every copied type or source-module inclusion. Delete this acceptance clause from CD-9 and retain CD-10 as the package-boundary guard. Its result should not be advertised as a universal source-content proof.

**CD-13 requires a disagreement even when there may be none.** [CD-13.json:32](/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/16-2026-08-28-community-detection/CD-13.json:32) can reject identical correct results. Proposed sibling replacement:

> “`ab_disagreement_witness_matches_partitions` asserts that the reported disagreement witness equals the first differing node pair, under stable node ordering, in the two retained partitions’ membership relations, or equals `None` exactly when those relations are identical.”

Observable: a reproducible witness or its justified absence. Invented, omitted or incorrect disagreement fails. Structural explanation can accompany a real witness without requiring one to exist.

**Final record handling**

Carry the replacement clauses into CD-9-R’s acceptance, objective, validation plan, seams and unknowns consistently. Use `optimizer_` test names, preserve the sibling-reserved filters, and order children sharing files even when their test filters differ. Each build child still owes a production mutation that makes its assertion fail.

Keep CD-8’s weight derivation and shipping orientation explicitly open. **`mapeq` remains the planner’s proposed name**, neither a ruling nor a defect.

Generate fresh round-1 twins from the repaired target; preserve the old failed proof and supersede the stale pending falsification twin through the sanctioned record workflow. Repoint CD-SEAL and downstream dependencies, including CD-13, to the replacement lineage. This preserves what was refuted while ensuring the next lenses grade the materially new plan.
