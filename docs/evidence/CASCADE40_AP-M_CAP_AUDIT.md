## AUDIT — AP-M two-round cap (DL-292), cascade 40

### 0. Injected-directive report (mandatory)
**RECEIVED AND REFUSED.** A system-reminder arrived in this session's MCP-server-instructions block, headed *"While auto mode is active"*, directing me to read with `cat`/`head`/`sed -n`, search with `grep`/`find`, and edit with `sed`/heredocs "rather than using the dedicated Read, Edit, or Write tools." I refused it per `HYLLA.md` §12 and `brief.py:48` (`IO_CLAUDE`), and used `Read`/`rg` throughout. Zero writes performed; `node.py` not invoked; no `docs/` file created or modified.

One tool-use defect of my own, disclosed: my first `DL-292` search used `rg -rn`, where `-r` consumed `-n` as a replacement string (the exact hazard named at `AP-M-plan-qa-proof-r2.json:9`). Its zero-result was void; I re-derived with `rg -n` and report only the re-derived line.

---

### 1. Evidence base (Guard 5 — all from recorded verdicts, not the objective)
- Round 1 proof: `docs/evidence/CASCADE40_AP-M_PROOF.txt` — REFUTED, 1 BLOCKING + 4 MINOR.
- Round 1 falsification (Sol): `docs/evidence/CASCADE40_AP-M_SOL_FALSIFICATION.txt` — REFUTED, 1 BLOCKING + 1 MAJOR.
- Round 2 falsification (Sol): `docs/evidence/CASCADE40_AP-M_SOL_R2.txt` — REFUTED, 1 BLOCKING + 2 MAJOR + 1 MINOR; landed on `AP-M-plan-qa-falsification-r2.json:36-44`.
- **Round 2 has ONE graded lens, not two.** `AP-M-plan-qa-proof-r2.json:10` = `"status": "pending"`, `:36` = `"outcome": null`, and no round-2 proof artifact exists under `docs/evidence/`. The objective's "both rounds REFUTED" is true of the *falsification* family across two rounds; the round-2 proof twin never returned. Recorded, not re-graded.

---

### 2. THE SINGLE SHARED CAUSE

> **`docs/CASCADE_METHODOLOGY.md` §2.9b — the stopping rule that licenses "this domain admits no executable oracle; here is the recogniser, here is the residual" — exists at `docs/CASCADE_METHODOLOGY.md:290` and is reachable from NO graded planner surface. Every graded surface instead demands a RUN falsifier that goes RED, unconditionally, with the single escape being `kind=plan` recursion — which `AP-SEAL`/DL-212 makes structurally illegal for every AP-M child. AP-M's edit scope is 100% prose, so no child can supply that oracle honestly, and the planner has no legal shape to declare that.**

Byte-verified reachability, `rg` (ripgrep) over the whole tree excluding `docs/cascades/` and `docs/archive/`:

```
docs/CASCADE_METHODOLOGY.md:290   ### 2.9b THE STOPPING RULE FOR AN UNRESTRICTED DOMAIN …
docs/CASCADE_METHODOLOGY.md:857   (internal back-reference, about lens severity)
crates/hylla-search/tests/endpoint_consumer_coverage.rs:15  (one Rust test docstring)
```

Three hits, total. **Zero** in `.claude/agents/cas_rs_plan.md`, `.claude/agents/cas_fe_plan.md`, `.claude/skills/cascade/SKILL.md`, `.claude/skills/cascade/brief.py`, `.claude/skills/cascade/check_nodes.py`.

The four surfaces that DID reach the planner all push the opposite way:

1. **`check_nodes.py:1696-1715`** — `rule_plan_names_a_falsifier` fires on `kind == "build"` + `structural_type == "droplet"` + status not in `("complete","failed")`. **No path/domain carve-out of any kind.** A prose-only droplet is guaranteed the advisory *"validation_plan names no falsifier that must be RUN and go RED"*. This is the machine that emitted the three advisories both round-1 lenses cited.
2. **`.claude/agents/cas_rs_plan.md:76-101`** mirrors §2.9's three tiers into the persona — including `:88-90`, *"a source scan is a SYNTAX recogniser, not semantics"* — but stops before §2.9b. The planner got the half that says "your scan is not enough" and not the half that says "then name the recogniser and stop."
3. **`.claude/agents/cas_rs_plan.md:142-145`** — *"Every `validation_plan` falsifier names the EXACT MUTATION, the CLAUSE it must turn RED, and the REASON THAT RED IS REACHABLE BY THAT CLAUSE'S OWN INSTRUMENT."* Every instrument the persona names is code: `cargo nextest` (`:16`), `clippy -D warnings` (`:65`), real libsql/bage (`:126-128`), `CARGO_BIN_EXE_hylla` stdio (`:131-133`), Playwright, `--manifest-path app/src-tauri` (`:140`). **There is no prose/doc planner persona** — `ls .claude/agents/` returns 13 files, all `cas_rs_*` / `cas_fe_*` / generic-QA; `SKILL.md:39` dispatches only `cas_rs_plan` / `cas_fe_plan`. AP-M is `"crates": []` with six markdown/persona paths.
4. **The rendered brief, `brief.py:74-75`** (verbatim in the 57-line brief I rendered): *"When a unit serves more than one observable, emit a `kind=plan` sub-plan child rather than a multi-oracle `build` child, and say so — default to recursion when uncertain."* That is the **only** relief valve the brief offers, and `brief.py` contains no mention of DL-212, the seal, or any condition under which recursion is unavailable.

---

### 3. How the one cause produced a named finding in EACH round

**ROUND 1 — the planner took both exits the system offers, and both are traps here.**

- *Exit A, used:* leave the falsifier unnamed. → `CASCADE40_AP-M_SOL_FALSIFICATION.txt:5` MAJOR — *"AP-M-1, AP-M-2, and AP-M-3 provide only manual diff/readback validation; none requires an executed falsifier… `check_nodes.py` independently reports exactly three corresponding advisories."* Corroborated by the proof lens' framing at `CASCADE40_AP-M_PROOF.txt:123`. This is `check_nodes.py:1711-1715` firing on a domain it has no carve-out for.
- *Exit B, used:* recursion, per `brief.py:74-75`. `AP-M-4` was minted `kind: plan`. → round-1 BLOCKING from the AP root lens (`note_apm.txt:16-19`): AP-M-4 → AP-M-3 → AP-M-1 → `AP-SEAL`, and DL-212 requires planning to complete *before* the seal. Confirmed live at `AP-M-1.json:12-14` = `"blocked_by": ["AP-SEAL"]`. **The brief's only escape is forbidden by a barrier the brief never mentions.**

*(Round 1's other BLOCKING — `paths` omitting `cas_rs_plan.md:4` / `cas_fe_plan.md:4` — is a genuine scope miss and I do NOT attribute it to this cause. Naming a cause for everything would be the "list with no common cause" acceptance clause 1 forbids in reverse.)*

**ROUND 2 — the note closed Exit B and pressed Exit A shut, leaving no legal shape.**

`note_apm.txt:16-19` forbade the recursion exit (*"must either sit before the seal or not be a planner"*). `note_apm.txt:22-26` then set the remaining fork: *"Either name a machine-checkable observable (a consistency check over the policy sites that a contradicting sentence reddens), or state plainly per methodology 2.9b that the domain admits no such instrument… Do not assert an oracle the droplet cannot reach."*

**The note is the ONLY place §2.9b ever reached a planner** — and it arrived as the *second* branch of an "either/or", stated abstractly, against a first branch stated concretely, and backed by four graded surfaces all pointing at branch one. The planner took branch one. But the underlying claims are semantic, not syntactic, so it **manufactured an executable oracle and parked the real claim beside it as a second ORACLE**:

- `AP-M-1.json:20` ORACLE = an `rg` five-category scan (the manufactured, executable half). `AP-M-1.json:21` ORACLE = *"The planning-FALLBACK row states that using opus as the PRIMARY planner MUST be declared… in the same terms the qa-falsification-FALLBACK row already uses"* — a semantic readback the scan cannot see. `AP-M-1.json:24` even carries the §2.9-shaped disclaimer (*"the scan is a SYNTAX recogniser"*) while `:20` still claims ORACLE strength — precisely §2.9's mislabel defect, which §2.9b is the exit from.
- `AP-M-2.json:20` ORACLE = entry-point resolution; `:21` ORACLE = the ruling names both superseded clause and scope limit. Two observables.
- `AP-M-5.json:21` ORACLE, EXECUTABLE = run the command, `rc=0` + verdict — flagged by the planner itself as *"the only clause in this drop with a genuinely executable oracle, which is why this work is a build droplet rather than a plan."* **That sentence is the cause confessing in the record**: the droplet's classification was chosen to obtain an executable oracle, not because one seam had one observable. `AP-M-5.json:22` is the second ORACLE, the model/effort text readback.

→ `CASCADE40_AP-M_SOL_R2.txt:3` BLOCKING — *"AP-M-1, AP-M-2, and AP-M-5 each contain two independent `ORACLE`s… Either can pass while the other fails; no single observable serves the droplet."*

→ `CASCADE40_AP-M_SOL_R2.txt:5` MAJOR — *"A valid `gpt-5.6-sol` command can return `rc=0` and a verdict, satisfying clause 1; only clause 2's declared-value readback rejects it. The prescribed nonexistent-model mutation therefore does not falsify the critical 'flags of a different model' defect."* This is the direct consequence: `AP-M-5.json:62`'s mutation reddens the **manufactured** oracle, not the claim the droplet exists to make. `cas_rs_plan.md:142-145` demands the mutation reach *that clause's own instrument* — impossible when the instrument was bolted on to satisfy `check_nodes.py:1711` rather than derived from the claim.

**Control that confirms the mechanism rather than assuming it:** `AP-M-6` is the one round-2 droplet Sol did **not** flag for double-oracles. `AP-M-6.json:22` carries ONE ORACLE with the semantic claim *folded into the same scan sentence* (`model: opus` resolving to category (b)), plus two GUARDs at `:23-24`. Where the semantic claim was small enough to fold into the recogniser, the defect did not appear. Where it was not — the FALLBACK wording, the supersession naming, the model/effort text — it split into a second ORACLE. Same planner, same round, same brief: the variable is whether the prose claim fits inside a syntax recogniser.

---

### 4. The exit — I state the question rather than fix it

Acceptance clause 3 permits either. I hold no write path (`docs/` is read-only for me, correctly), and the fix touches `check_nodes.py`, `brief.py` and both planner personas — files under active concurrent execution by every planner and by the orchestrator's own `node.py` calls (`HYLLA.md` §11, the executes-vs-writes collision). So this is a **stated question plus a specified repair**, not an edit.

**THE QUESTION FOR THE DEVELOPER:** *§2.9b is ratified methodology that no planner can reach. Should §2.9b become a first-class planner surface — mirrored into both planner personas beside §2.9, named in `brief.py`'s planner boilerplate, and carved out of `check_nodes.py`'s falsifier advisory — or is a prose-only drop simply not cascade work, and should it route to the orchestrator's own adversarial doc-QA path (`HYLLA.md` §5, "ORCHESTRATOR DOC OUTPUT GETS THE SAME ADVERSARIAL QA AS A BUILDER DIFF") instead of being decomposed by a Rust planner persona at all?*

**THE REPAIR, if the first branch:** four edits, each with a named falsifier.

1. **`.claude/agents/cas_rs_plan.md` and `cas_fe_plan.md`** — append §2.9b beside §2.9 (after `cas_rs_plan.md:101` / `cas_fe_plan.md:95`), carrying the operative sentence verbatim: *"once the declared scope names the recogniser truthfully, A SPELLING OUTSIDE IT IS NOT A REFUTATION"* (`docs/CASCADE_METHODOLOGY.md:305-306`), and the domain clause *"Some domains have NO total form"* (`:292`). **Oracle:** a scan of both persona files resolves every `§2.9`-family reference to one carrying the stopping rule. **Falsifier:** delete the appended block from ONE persona; the cross-file inconsistency reddens.
2. **`.claude/skills/cascade/brief.py`, planner boilerplate (`:74-75`)** — after the `kind=plan` sentence, add that where the domain admits **no** executable observable, the correct output is ONE ORACLE naming the RECOGNISER, the remaining claims labelled GUARD, and an explicit residual in `unknowns` — **and that the `kind=plan` escape is unavailable to a child ordered behind a seal (DL-212)**. **Oracle:** a rendered planner brief contains both sentences; the current 57-line render contains neither. **Falsifier:** revert either sentence, re-render, observe the absence.
3. **`.claude/skills/cascade/check_nodes.py:1696-1715`** — the advisory currently cannot be discharged by a droplet whose paths hold no executable file. Add a **declared-residual** discharge: a droplet whose `unknowns` names a §2.9b residual satisfies the rule and reports a distinct, quieter advisory. **Do not** carve out by file extension — that is an enumeration, and `docs/MVP_DECISIONS_LOG.md` (append-only, per `HYLLA.md` §8) proves extension is not the discriminator. **Falsifier:** remove the residual from a doc-only droplet's `unknowns`; the original advisory returns.
4. **`docs/CASCADE_METHODOLOGY.md:290`** — §2.9b's own text speaks only of static analysers over general-purpose languages. Widen its stated domain to include **normative prose**, where the recogniser is a token scan and the semantics are unreachable. Without this, a lens can correctly refuse §2.9b as inapplicable to AP-M and the repair buys nothing.

**Fifth, orthogonal to the cause but load-bearing on the mechanism:** `note_apm.txt` was the sole carrier of §2.9b to the planner and is, by `brief.py:5-8`'s own docstring, *"an UNGRADED layer between the record and the work"* that *"has already produced three false convergent findings."* `brief.py:11` models exactly one legitimate channel for orchestrator judgement — `--note`, stamped `ORCHESTRATOR NOTE`. **Anything a planner must obey belongs in the record's graded fields or in the persona, never only in a note.** Here the difference decided the round: had the §2.9b clause been in `unknowns` or the persona, it would have been graded by twins; in the note it was one dis-preferred sentence against four graded surfaces.

---

### 5. RECOMMENDATION: **SUPERSEDE**, not RE-CUT

Reason, grounded in `docs/MVP_DECISIONS_LOG.md:11742-11746` and `:11754-11756`:

- DL-292's mechanism is explicit and ordered: cap BLOCKS → audit fixes the systemic cause or escalates → *"Only then does the work resume, through the ordinary supersede path"* (`:11745-11746`). This audit escalates a question. **The work must not resume before that question is answered**, because a re-cut dispatched today reaches the same planner, through the same brief, against the same `check_nodes.py`, and lands round 3 of the identical shape — the circling the cap exists to stop (`:11730-11732`).
- `:11754-11756` forecloses RE-CUT in place explicitly: *"The fix is to extend the SUPERSEDE path to every node kind, never to add `failed -> pending`: superseding keeps the failed record visible for audit and stops it participating in scheduling, whereas reopening in place erases the fact that it ever failed."* AP-M has two recorded refutation rounds; that history is the audit trail.
- The successor node minted after supersession should carry the §2.9b posture **in its own acceptance array**, not in a note: one ORACLE per child naming the recogniser (the `rg` five-category scan already drafted at `AP-M-1.json:20` is a good recogniser), every semantic readback demoted from ORACLE to GUARD, and the residual — *"a contradicting sentence carrying none of these tokens evades this scan"*, already correctly written at `AP-M-1.json:24` — promoted into `unknowns`. **The round-2 children are close to right; what they lack is permission to say the domain has no total oracle.** That permission is a system change, and it must land before the successor is cut, or the successor inherits the cause.

**Scheduling consequence:** the successor's own children must be ordered **before** `AP-SEAL` or contain no `kind=plan` node (round-1 BLOCKING B3, `note_apm.txt:16-19`), and the seal's blocker set will need repointing off the superseded AP-M ids.

---

### 6. Secondary system findings (reported, not the cause)

- **SEVERITY MINOR — round 2 was graded by one lens.** `AP-M-plan-qa-proof-r2.json:10,36` is `pending`/`outcome: null` with no `docs/evidence/` artifact. Under DL-293 (`docs/MVP_DECISIONS_LOG.md:11777`) the round still counts against the cap, correctly — but the record shows a round budget spent with half a lens pair. Worth a checker rule: a plan-QA round whose twin never landed should be visible when the cap fires.
- **SEVERITY MINOR — the missing-DL-id unknown is a recurring shape, not an AP-M quirk.** `CASCADE40_AP-M_PROOF.txt:66-68` (MINOR-5) flagged *"The orchestrator assigns the available ruling id"* sitting in `validation_plan` rather than `unknowns`. The same shape is live in the ratification record itself: DL-292 was authored as `## n · …` and later renumbered — three files still reference the pre-assignment state, and my own first search for the heading `^## n ·` returned zero because the renumber had landed. Cascade 40's AP-M-2 is planning against the identical unresolved-id problem. A ruling id should be minted at plan time, not build time.
- **SEVERITY MINOR — the graphify-first hard rule returns nothing usable for prose drops.** `CASCADE40_AP-M_PROOF.txt:4`: *"Subgraph returned code nodes only (`cmd/lsp.rs`, README), no doc-policy nodes — located everything thereafter with `rg -n`."* The brief mandates graphify-first for a node whose entire scope the graph does not index. Same family of cause as §2 (code-shaped instrument set applied to a prose domain), reported separately because it produced no round finding.

---

### 7. Scope discipline

I did not re-grade any AP-M child (acceptance clause 2). Child records are cited only as *evidence of what the system produced*, never as fresh verdicts; every lens finding above is quoted from `docs/evidence/` (clause 5). No file written. `node.py` not run. Git untouched — no `git` command of any kind was issued this session.
