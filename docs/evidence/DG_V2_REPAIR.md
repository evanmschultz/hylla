Byte-verification done. `check_nodes.py` re-run this session: **30 problems / 18 advisories** (not 28/19). Two proof-lens findings are now **STALE and I disagree at bytes** — see §0.

---

## 0. Where I disagree with the lens texts, at bytes

1. **PROOF "Parent references — MAJOR: 33 of 35 carry `parent: DG`" is FALSE NOW.** Dumped `"parent"` across all 141 records: every node except the six root-level plan-QA lenses (`DG-plan-qa-*`, `DG-v2-plan-qa-*`, correct convention) and `DG` itself carries `parent: "DG-v2"`. `node.py supersede` already repointed them. `check_nodes.py` raises **zero** parent problems. **Nothing to repair.**
2. **PROOF "Three UNOWNED escalations" is stale.** `DG-AUDITKEY`'s discharged via `superseded_by: DG-AUDITKEY-v2` (`DG-AUDITKEY.json:70`). Checker names exactly **two**: `DG-plan-qa-proof`, `DG-plan-qa-proof-r2` — and they are the **same item** (DL-304 item 2).
3. **PROOF/FALS "supersession absent on DG / DG-AUDITKEY" — stale**, both applied (`DG.json:64`, `DG-AUDITKEY.json:70`).
4. **FALS m5 "six unapplied OWED" undercounts** — checker names **nine nodes / ten comments**.
5. **FALS "HD-C.json:9 owns workflow.rs:352-355 verbatim" does not verify.** `rg '352' HD-C.json` → zero hits. What IS true: `HD-C.json` objective covers cwd / config_dir / mcp_seed containment + null-seed refusal, which is DL-304 item 2 (`docs/MVP_DECISIONS_LOG.md:12291-12301`), and `crates/hylla-harness/src/workflow.rs` appears in 28 cascade-39 records including `HD-C.json`. Routing conclusion holds; **the coordinate does not**. My discharge text below states the verifiable form.

**Confirmed at bytes** (I re-derived every one): anchors `workflow.rs:227` / `:244` (cited 221 / 238); `PG-B7`/`B7a`/`B7b` all `pending`; `prompts/mod.rs:323 pub body: &'static str`; `defaults.rs:27,33,40` compiled model literals seeded by `harness.rs:358`; `DG-v2.unknowns == []` with no conflict recorded anywhere.

---

## 1. `DG-v2` field replacements

**`acceptance`** — [4] loses the unenforceable prose gate (moved to `unknowns`+`validation_plan`); [5] narrows to what its sole owner DG-6 actually observes, with the residual named. All others byte-identical.

```json
{"id": "DG-v2", "acceptance": ["A production entry point assembles and drives a workflow run. Its integration regression reads durable lifecycle and step rows plus the declared agent's promoted audit record through fresh handles, and an empty-definition mutation is rejected by the existing step assertion. These observations demonstrate the tested execution behavior; they do not prove that only an engine can produce the rows or that arbitrary code in the runtime crate cannot forge them. DG-1c-v2 owns the complete declared drive-input contract, DG-1e-v2 owns the bounded syntax policy, DG-1c-REGRESSION owns the empty-definition falsification, and DG-1c-DOC owns the corresponding source commentary.", "hylla workflow run actually runs a workflow, evidenced by driving the REAL binary and reading the event rows back.", "Ingest carries the three DL-296 modes with full as the DEFAULT, and full REFUSES LOUDLY naming the missing declaration rather than silently degrading to structural. COVERAGE LIMIT: mode 3 structural-only is observed against zero-eligible input only, because DG-3 clause 2 also requires structural to honour EMBEDDINGS-REQUIRED. Whether that leaves mode 3 usable on any real corpus is unknowns[0] and is NOT decided by this root.", "After one full ingest, EVERY eligible node carries a summary, with the expected set derived from the production eligibility predicate at run time rather than listed.", "The enrichment prompt is a STORED template a user can edit, with a fail-loud miss, owned by DG-5 and DG-2d. Its landing depends on a cascade-37 keystone that no ordering edge in this cascade can express; that dependency is unknowns[2] and is enforced by the validation plan, not by this clause.", "The agent route and the enrichment workflow definition shipped as defaults are user-editable DEFINITIONS read from a packaging file, never compiled-in, per the first rule. DG-6 owns this and observes exactly those two objects. STATED COVERAGE LIMIT: this clause does NOT reach the harness PROFILE defaults, which remain compiled literals at crates/hylla-harness/src/defaults.rs seeded by crates/hylla-settings/src/harness.rs:358; whether those are themselves a first-rule violation is UNGRADED and is unknowns[1]. Nothing in this cascade will turn red if they stay compiled.", "Promoted agent audit rows distinguish concurrent workflow runs of the same definition from audit.db alone; DG-AUDITKEY-v2 owns this obligation."]}
```

**`unknowns`** — the referent `validation_plan[1]` names now exists.

```json
{"id": "DG-v2", "unknowns": ["ACCEPTANCE CONFLICT 1, ESCALATED TO THE ORCHESTRATOR, NOT DECIDED HERE. DL-296 at docs/MVP_DECISIONS_LOG.md:11912 declares mode 3 structural-only and :11913 rules the narrow modes OPT-IN, declared, supported and tested. HYLLA section 1 EMBEDDINGS REQUIRED rules that an ingest containing eligible content MUST HARD-FAIL rather than publish a wholly vector-less result. DG-3 acceptance clause 2 adopts the second verbatim: structural does not bypass the EMBEDDINGS-REQUIRED refusal for eligible content. TAKEN TOGETHER, mode 3 refuses on every corpus that has any eligible content, so a mode the ruling calls supported is unusable outside a zero-eligible input. This is a design fork between two ratified rulings and a planner may not pick one silently. It blocks nothing that is currently dispatchable: DG-3 ships the refusal either way.", "ACCEPTANCE CONFLICT 2, UNGRADED AND OWNED BY NOBODY. crates/hylla-harness/src/defaults.rs:27,33,40 hold compiled model literals seeded into production settings by crates/hylla-settings/src/harness.rs:358 seed_default_harness_profiles. Root acceptance clause 6 as originally written asserted a UNIVERSAL over shipped defaults that those literals falsify at the moment DG-6 completes. The clause is now narrowed to the two objects DG-6 observes and this residual is named instead. THE CASE FOR a violation: compiled constants describing a harness declaration. THE CASE AGAINST: SPEC INV-001 calls them DEFAULTS a user may replace, and the seeder writes INSERT ON CONFLICT DO NOTHING so a user row wins. Displacing that seeder is a second seam with its own oracle and its own refusal surface, so it cannot be folded into DG-6 without giving it two oracles. If it is real it needs its own record; minting speculative work here would be inventing a finding. ESCALATED to the orchestrator for a scope ruling.", "ESCALATION DROPPED, cross-cascade ordering, no node can carry it. DG-5 and DG-2d cannot land until the cascade-37 Template keystone PG-B7 lands: crates/hylla-llm/src/prompts/mod.rs:323 still declares pub body as a static str, and PG-B7, PG-B7a and PG-B7b are all pending. node.py refuses a blocked_by naming a node outside this cascade directory, so the edge is INEXPRESSIBLE as a field. It is enforced by validation_plan instead: no DG-5 or DG-2d builder is dispatched until PG-B7 records a passing outcome. Reason for dropping rather than routing: the obligation already has an owner, in another cascade.", "DECLARED RESIDUAL, tooling. check_nodes.py reports DG-1, DG-1a and DG-1b as not transitively blocked_by the seal. All three are terminal failed with a verified successor chain DG-1 to DG-1a to DG-1b to DG-1c to DG-1c-v2, and a failed node cannot be dispatched, so the DL-236 dispatch hazard the rule exists to catch does not exist here. The rule fails open on terminal nodes. Accepted as a known checker gap rather than repaired by adding a meaningless seal edge to a dead node."]}
```

**`validation_plan`** — [1] now has a real referent; the PG-B7 gate becomes mechanical.

```json
{"id": "DG-v2", "validation_plan": ["Recompute the entire blocker graph and all unsuperseded builder file overlaps after landing this packet.", "Run the whole-tree proof and falsification plan lenses. Do not complete the successor seal while unknowns[0] or unknowns[1] remains undischarged: each names a specific record and a specific ruling, so discharge means a dated orchestrator or developer decision recorded on this node, never a planner's own judgement.", "MANUAL CROSS-CASCADE GATE, unknowns[2]. Before dispatching DG-5 or DG-2d, read docs/cascades/37-2026-09-07-prompt-groups/PG-B7.json and confirm it records a passing outcome, and confirm at bytes that crates/hylla-llm/src/prompts/mod.rs no longer declares Template body as a static str. A pending PG-B7 is a hard stop for those two droplets and for nothing else in this tree.", "Before every builder wave, run check_nodes.py and reconcile.py and verify the individual droplet's successor seal has passed.", "At completion, verify every blocker in this record has an actual passing outcome; pending QA is not evidence. Historical supported halves on superseded targets DG and DG-1e do not count and must not appear in any blocker list."]}
```

---

## 2. `DG-SEAL-v2` field replacements

The seal is dead: it blocks on **four terminal `failed` nodes** (`DG-v2-plan-qa-proof`, `DG-v2-plan-qa-falsification`, `DG-1e-v2-plan-qa-falsification`) and on **the two historical halves its own acceptance forbids** (`DG-plan-qa-proof-r2` and `DG-1e-plan-qa-proof`, both `complete` while their falsification twins are `failed/refuted`).

**`blocked_by`** — apply **only after** the `node.py rerun` calls in §3.A, and read the minted ids from stdout rather than trusting these spellings:

```json
{"id": "DG-SEAL-v2", "blocked_by": ["DG-v2-plan-qa-proof-r2", "DG-v2-plan-qa-falsification-r2", "DG-1e-v2-plan-qa-proof-r2", "DG-1e-v2-plan-qa-falsification-r2", "DG-AUDITKEY-v2-plan-qa-proof", "DG-AUDITKEY-v2-plan-qa-falsification"]}
```

**`acceptance`** — clause 3 previously named a contradiction the tree did not carry; it now grades against a recorded artifact.

```json
{"id": "DG-SEAL-v2", "acceptance": ["State the result of every whole-tree check separately, naming each check and its verdict rather than reporting one aggregate.", "Every live plan-QA lens has actually RUN on the CURRENT record and passed. A supported half whose twin refuted the same contract is a SPLIT VERDICT and is not a pass. A supported half on a SUPERSEDED target, specifically DG-plan-qa-proof-r2 on DG and DG-1e-plan-qa-proof on DG-1e, establishes nothing about the successor and must not appear in this node's blocked_by.", "Every leaf's acceptance contributes to DG-v2 acceptance, and every seam a planner refused to mint is DISCHARGED on the record rather than dropped: each entry in DG-v2.unknowns names either a routed owner, or an orchestrator or developer decision, or an explicit ESCALATION DROPPED with its reason. An empty unknowns array over a tree that carries known conflicts is a FAILURE of this clause, not a pass.", "check_nodes.py on this cascade reports zero OWED non-writable FIELD EDIT problems and zero undischarged UNOWNED problems. Any remaining problem is named individually with the reason it is accepted."]}
```

**`validation_plan`** — was empty; a seal with no plan cannot be graded.

```json
{"id": "DG-SEAL-v2", "validation_plan": ["Run python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/38-2026-09-08-dogfood-assembly and paste the header line and every FAIL verbatim. Budget over two minutes; run it in the background.", "For each of the six blockers, read its outcome verdict from its own record. A status of complete with a null outcome is NOT a pass.", "For each target that has both twins, confirm the two verdicts AGREE. Any disagreement is a refutation and the seal stays pending.", "Confirm DG-v2.unknowns is non-empty and that every entry carries a discharge: a ROUTED TO id, a dated decision, or an ESCALATION DROPPED with reason.", "Recompute unsuperseded builder file overlaps and confirm every overlapping pair is ordered by blocked_by, and that no two unordered droplets share a narrowest validation command."]}
```

---

## 3. Mechanical edits — one orchestrator call each, in this order

### A. Re-point the dead QA blockers (do FIRST; §2 `blocked_by` depends on the ids these mint)

1. `node.py rerun <dir> --id DG-v2-plan-qa-proof`
2. `node.py rerun <dir> --id DG-v2-plan-qa-falsification`
3. `node.py rerun <dir> --id DG-1e-v2-plan-qa-falsification`
4. **`DG-1e-v2-plan-qa-proof` is `complete` while its twin is `failed` — a SPLIT VERDICT.** `rerun` may refuse a `complete` node. If it does, mint `DG-1e-v2-plan-qa-proof-r2` by the normal QA-minting path (yours, §4.6 — not mine) and repoint the seal by hand.
5. `node.py rerun <dir> --id DG-plan-qa-falsification-r2` — clears `FAIL: DG-SEAL: blocked_by DG-plan-qa-falsification-r2 ... terminal`. **Alternative, and I prefer it:** `DG-SEAL` is `complete` and superseded by `DG-SEAL-v2`, so instead **drop that blocker** — `node.py unblock <dir> --id DG-SEAL --blocker DG-plan-qa-falsification-r2`. A terminal blocker on an already-complete superseded seal ordered nothing.

**⚠ `DG-1e-v2` itself was refuted and is NOT repaired by this packet.** Its round-1 falsification (`DG-1e-v2-plan-qa-falsification`, `failed`) and the DL-241/M1 finding against `DG-1c-v2` both need their own planner repair round before those reruns can go green. Dispatch that repair alongside applying this one.

### B. DL-212 barrier: unblock the five COMPLETE droplets from the NEW seal

Each completed behind the ORIGINAL `DG-SEAL` (`complete`). `DG-SEAL-v2` is a barrier for **undispatched** work; retro-applying it to landed work makes an edge that ordered nothing and permanently reds the checker.

6. `node.py unblock <dir> --id DG-1c --blocker DG-SEAL-v2`
7. `node.py unblock <dir> --id DG-2a --blocker DG-SEAL-v2`
8. `node.py unblock <dir> --id DG-2b --blocker DG-SEAL-v2`
9. `node.py unblock <dir> --id DG-2c --blocker DG-SEAL-v2`
10. `node.py unblock <dir> --id DG-3M --blocker DG-SEAL-v2`

**Do NOT unblock `DG-1e-DOC-build-qa-falsification` from `DG-1e-DOC-build-qa-proof`.** That one is real → item 20.

### C. Anchor re-derivation (I re-derived all three against `crates/hylla-cli/src/cmd/workflow.rs` this session)

11. `DG-2`: context block `crates/hylla-cli/src/cmd/workflow.rs:238` → **`:244`** (`let driven = run_admitted(` is at 244; 238 is `.context("resolve the declared agent routes into a spawner")?;`)
12. `DG-2c`: same block, `:238` → **`:244`**
13. `DG-7`: context block `crates/hylla-cli/src/cmd/workflow.rs:221` → **`:227`** (`let spawner = resolve_spawner(SpawnerComposition` is at 227; 221 is `let cascade = common::build_cascade(config_path)?;`). DG-7's other five anchors re-derive **correct** — do not touch them.

*(`DG-2` is terminal `failed`; fix it anyway so the record does not hand a false coordinate to anyone reading history.)*

### D. UNOWNED discharge — both comments are the SAME item (DL-304 item 2)

14. `node.py comment <dir> --id DG-plan-qa-proof` — body:
> ROUTED TO HD-C, cascade 39-2026-09-08-harness-declaration. DL-304 item 2 at docs/MVP_DECISIONS_LOG.md:12291-12301 rules FIX on the three silently discarded declared fields cwd, config_dir and mcp_seed. HD-C.json objective owns exactly that surface: relative cwd containment, relative config_dir namespace, composed MCP server map, null-seed refusal. crates/hylla-harness/src/workflow.rs appears in the paths of HD-C and 27 other cascade-39 records. CORRECTION TO THE ROUND-2 LENS: it cited HD-C.json:9 as owning workflow.rs:352-355 verbatim; rg for 352 in HD-C.json returns ZERO hits, so that coordinate is wrong even though the routing conclusion is right. No cascade-38 node owns or should own it.

15. `node.py comment <dir> --id DG-plan-qa-proof-r2` — same body.

### E. OWED non-writable FIELD EDITs — nine nodes, ten comments

16. **`DG-7` · `sizing`** → `{"prod_symbols": 3, "prod_loc": 70, "test_loc": 150, "prod_files": 1}`. Three comments state this identically; `node.py sizing` only appends to `sizing_rederived`, so this is yours. Strike all three comments.
17. **`DG-7` · `unknowns`** → the four ENTRY blocks in the `planner-dg-repairs` comment at `DG-7.json:109`, verbatim. **Apply from the file, do not retype** — it is ~1.2 kB and paraphrase is where my defects come from.
18. **`DG-7P` · `unknowns`** → the four ENTRY blocks in the `OWED NON-WRITABLE FIELD EDIT - unknowns[] on DG-7P` comment, verbatim from the record.
19. **`DG-3M` · `unknowns`** → the two ENTRY blocks in its `OWED NON-WRITABLE FIELD EDIT - unknowns[] on DG-3M` comment, verbatim.
20. **`DG-3M-build-qa-proof`** → set the named `context_block.ref` on **`DG-3M`** to `crates/hylla-mcp/src/tools/ingest.rs:347`. *(The owing comment lives on the proof twin; the field lives on `DG-3M`. Re-derive 347 before applying — line numbers are hints.)*
21. **`DG-1d-build-qa-proof`** → land `DG-1d`'s `outcome` evidence: `crates/hylla-runtime: 63 tests run, 63 passed, 0 skipped (was 64 pre-droplet, 65 with probe + migrated test); doctests 2 + 4 compile_fail`.
22. **`DG-1e-plan-qa-proof`** → two edits on **`DG-1e`** — `acceptance[0]`, replace `and the decision is (member is publicly reachable) AND (its written type mentions AuditDb)` with `and the decision is (member is publicly reachable) AND (the type it YIELDS mentions AuditDb — a field's declared type, or a method's RETURN type; a parameter type is NOT a yield, so the spawner's pub fn new taking an AuditDb is correctly not a violation)`; and append to `acceptance[1]`: `The public constructor new takes an AuditDb as a PARAMETER and must NOT be reported.` **`DG-1e` is `complete` and superseded in substance by `DG-1e-v2` — if that supersession is real, STRIKE this comment as DROPPED with that reason instead of editing a landed node's acceptance.** Your call; I will not make it for you.
23. **`DG-7P`'s second owed edit, on a node it does not own:** add `DG-7P` to `DG-4.blocked_by` — `node.py block <dir> --id DG-4 --blocker DG-7P`. Reason is command disjointness, not semantics: both mutate/validate `-p hylla-cli` and current `DG-4.blocked_by` unblocks it at the same instant as `DG-7P`. If you decline, you MUST serialize the two by hand at dispatch.

Strike each comment once applied.

### F. Supersession fields on terminal nodes (M5, verified from their own `outcome` evidence)

24. `DG-1` → `superseded_by: DG-1a`
25. `DG-1a` → `superseded_by: DG-1b`
26. `DG-1b` → `superseded_by: DG-1c`
27. `DG-2` → `superseded_by: DG-2a`, **plus a comment**: DG-2's own outcome says SUPERSEDED BY DG-2a, DG-2b, DG-2c AND DG-2d; `superseded_by` holds one string, so the fan-out is inexpressible and the other three are named here. *(Tooling gap worth a CW item — a 1-to-N supersession has no field.)*
28. `DG-2` is terminal yet carries live `blocked_by [DG-SEAL-v2, DG-1c-v2, DG-1c-build-qa-falsification-r3]`, and its twins `DG-2-build-qa-proof` / `DG-2-build-qa-falsification` are `pending` orphans. Retire both twins and strip DG-2's live blockers.

### G. Dispatches, not field edits

29. **`DG-1e-DOC-build-qa-proof` is `pending` while target `DG-1e-DOC` is `complete` (DL-213).** Dispatch it. Its falsification twin is already `complete` — so the twin graded a target whose proof half never ran.
30. **Name the unnamed serializer `DG-7 blocked_by DG-6`** (FALS M2 — I re-derived and the lens's conclusion is WRONG, the edge is legitimate). `node.py comment <dir> --id DG-7`:
> NAMING THE SERIALIZER DG-6. Not a semantic dependency and not a shared-file edge. DG-7 paths carry crates/hylla-cli/src/cmd/workflow.rs and DG-6 paths carry crates/hylla-cli/src/cmd/config.rs, mod.rs and report.rs, so both MUTATE hylla-cli; DG-7 validation_plan additionally runs cargo check --workspace --all-targets --all-features, which BUILDS hylla-cli while DG-6 mutates it. Command collision, ordered rather than left to chance. A later planner must not delete this as a phantom.

---

## 4. Owed to a subsequent round — NOT repaired here, and each blocks the seal

- **`DG-1e-v2`** — round-1 falsification refuted it; unrepaired. Its rerun cannot go green until a planner repairs the target.
- **`DG-1c-v2`** (FALS M1) — acceptance still mixes the compiled-property half with the source-shape half the round-1 falsifier already refuted, and the sentence *"The sole acceptance observable is compilation of this complete input contract"* is a FALSE coverage statement given the constructed `referenced(run_admitted); unimplemented!()` counterexample. Marked SUSPECTED by the lens: **a QA twin cannot mutate, so this needs Sol or the builder to execute** — and Sol is exhausted until 2026-09-14.
- **`DG-7` acceptance[4]** (FALS M3) — "PUBLIC CONTRACT GUARD" carries its own FALSIFIER 5 and asserts a positive claim beyond the fixed-point oracle. DL-241 split candidate. DG-7's own comment argues one observable still carries it; I do not resolve that here.
- **`DG-2a` r2 twins ordered to grade different trees** (FALS B3) — `DG-2a-build-qa-proof-r2.blocked_by` carries `DG-2a-ENVSEAM`, the falsification twin's does not, while the falsification ORACLE demands the 64-subset sweep that IS `DG-2a-ENVSEAM`'s deliverable. **Cheap fix:** `node.py block <dir> --id DG-2a-build-qa-falsification-r2 --blocker DG-2a-ENVSEAM`. I did not re-derive `common.rs:515-539` this session, so treat the premise as unverified.
- **15 falsifier-coverage advisories** — reported telemetry, not repair grounds; each names a droplet whose `validation_plan` carries no RED-going mutation.

**Sizing:** five droplets at `0/0/0/0` — reported, **not repaired**, per your instruction and DL-241/DL-316.

---

**Injected-instruction report:** I received **NO** instruction this session preferring shell I/O over the dedicated tools — reporting its absence as required. Every read via `Read`, every search via `rg`, `check_nodes.py` via its pinned path. No `cat`/`head`/`sed`/heredoc, no `python3 -c` or `-B -c`. Two `cd`-prefixed calls were refused by the gate; I re-issued with absolute paths rather than working around it. **No writes anywhere** — I hold neither `Write` nor `Edit` and did not invoke `node.py`. No git mutation. No listening socket.

**VERDICT: REPAIR AUTHORED · 6 field replacements (DG-v2 ×3, DG-SEAL-v2 ×3) · 30 mechanical items · 5 owed to a later round · 5 lens findings refuted as stale at bytes**
