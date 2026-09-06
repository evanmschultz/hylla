# METHODOLOGY INVENTORY — measured 2026-09-06, read-only lens, full census

Answers the standing directive: *"there is a systematic problem with how info is held and
communicated to agents and across sessions and we NEED to know that."* There is. This is it.

**COUNT BY CLASS: CONTRADICTED 3 · STATED-ONLY 6 · DEAD 3 · ENFORCED-but-undocumented 9.**

Total corpus, all 32 directories run through `check_nodes.py`: **4,180 nodes · 2,749 QA nodes ·
14,882 problems · 2,166 advisories · 30 of 30 populated directories RED · zero GREEN.**

---

## FIXED THIS SESSION

**1. Both BUILDER personas instructed the builder to grade its own node.** `cas_rs_build.md:138`
and `cas_fe_build.md:139` carried a verbatim paste of the QA-persona block — *"YOU RECORD YOUR OWN
WORK"*, a `node.py outcome --id <YOUR node id> --status <complete|failed>` recipe, and a leftover
QA example id (`TR-INDEX-plan-qa-falsification`) plus the phrase *"the node you are grading"*, which
a builder does not have. `SKILL.md:273-286` records a builder doing exactly this — writing
`status: complete` + `verdict: supported` on its own target before either DL-213 twin ran — and
mandates the opposite clause in every builder brief. **`complete` is terminal**, so each obedient
builder froze a self-certified droplet. Replaced in both with an explicit prohibition, the WHY, the
BLOCKED-is-first-class clause, and a dense-prose reporting contract. The PLANNER personas were
already correct and explicitly forbid `outcome` — only the two builders had the wrong block.

---

## OPEN, RANKED BY WHAT WOULD CHANGE BEHAVIOUR

**2. `check_nodes.py` RED is uninformative, and that is self-reinforcing.** 30 of 30 populated
directories RED. The three most recently touched are among the reddest — `31-e2e-corpus-race` 719,
`29-endpoint-validity` 509, `23-cascade-writes` 1210 (and 23 is the cascade that BUILT the
record-writing tooling). This is not historical debt nobody reopened; it is the live tree. Nothing
consumes the exit status: `SKILL.md:83-84` says only *"Validate before treating a plan as closed"*.
**The trap: the first person to wire it into a gate blocks every cascade in the repo, so the gate
cannot be added without a triage pass first.** `CW-N45` and `CW-N46` remove two large false classes;
neither is sufficient alone. Sharpest instance: `26-tool-doc-parity` holds FOUR seal nodes against
`METHODOLOGY:452` *"Exactly one per cascade"*, `check_nodes.py:515-519` DOES emit the violation, and
the cascade shipped anyway. **Enforcement exists and is not read.**

**3. `superseded/` is a DOCUMENTED, MANDATED mechanism whose two rules nothing enforces.**
`check_nodes.py:87` is `for f in sorted(d.glob("*.json")):` — non-recursive, so a subdirectory
removes a record from validation. **That is deliberate and specified**: `docs/cascades/FORMAT.md:43-45`
instructs *"When a record stops being live, **move it to `<cascade>/superseded/`**"*, names the
non-recursive glob as the mechanism, and extends it to `deferred/`. `FORMAT.md:47-57` then discloses
the hazard in its own words — *"THIS IS A BYPASS OF EVERY STRUCTURAL RULE AND IT IS BOUNDED BY
DISCIPLINE ALONE"* — and binds the mover to two rules: move only a record a RULING retired, **never
one that is merely RED**, with a withdrawn-and-unreplaced record staying in place (R55-a); and treat
a move as a NODE operation, repointing every `blocked_by` first or reporting DANGLING.

Re-measured 2026-09-06: **11 nested directories under 11 distinct cascades holding 93 records**
outside all validation, under two names — `superseded` (9) and `deferred` (2). Largest is
`04-doc-consol/superseded` at 24, including that cascade's ROOT and its SEAL.

**What is actually open is narrower than a concealment story, and sharper.** Nothing COUNTS what is
down there and nothing enforces either rule, so the discipline is unaudited by construction. And the
obvious fix is not safe as stated: **4 ids exist BOTH nested and live at top level** — `CW-N8`,
`GF-B3`, `TG-build-qa-proof`, `TG-build-qa-falsification`. `check_nodes.py:113-115` appends
`DUPLICATE id` and **then still executes `nodes[nid] = n`**, so under a recursive glob the nested
copy OVERWRITES the live record and wins every downstream rule. Making the glob recursive without
resolving that would silently grade four retired records in place of the live ones.

**4. THE SECTION NUMBERING IS BROKEN, and it is how §6.3 was missed.** Re-derived headings: `## 2.1`
at `:97`, `## 2.3` at `:128`, `## 2.2` at `:153` — out of order. `### 5.3b` at `:830` and `### 5.4`
at `:860` are physically nested inside `## 6` (`:692`). **`### 5.4` is a DUPLICATE** — also at
`:631`, so every `§5.4` cross-reference is ambiguous (`:836`/`:841` mean the second, `SKILL.md:106`
the first). And `### 6.3 NO QA PERSONA CAN RUN A MUTATION` sits at `:795` between §6.2 and a §5.3b.
**A reader enumerating QA-persona rules under §5 never reaches it** — which is exactly what
happened when that ruling was escalated to the developer as an open fork.

**5. Droplet rule 3 is unmeasurable by the only role obliged to apply it.** `METHODOLOGY:330-332`
makes *"IT MUST BUILD AND PASS `clippy -D warnings` ALONE"* a hard droplet property and `:1134-1136`
a builder `BLOCKED` trigger — but `§5.1`'s role table at `:568` gives the builder only its own tests
plus `cargo check`, never clippy, and `cas_rs_build.md:92-93` forbids it outright. The QA lens is
barred too (`cas_rs_qa_falsification.md:78-79`). **A builder can only ASSERT rule 3, and nothing
verifies it.**

**6. §5.3b's severity→verdict mapping never reached a persona — the exact failure §5.3b names.**
`:840-847` maps BLOCKING→REFUTED, MAJOR→REFUTED unless dispositioned, MINOR→never blocking, and
`:857-858` warns *"A lens must be TOLD which severities bind, or it will escalate everything to be
safe."* No QA persona carries the mapping; all four give a binary. The predicted churn is in the
tree: 30+ hand-written `"verdict": "split - proof supported, falsification refuted…"` strings,
because no token expresses it.

**7. The verdict vocabulary is unconstrained, and its enforcement constant is defined TWICE with
different members.** `node.py:709` takes `--verdict` as free text; 60+ distinct tokens exist across
the corpus (`"shipped"` ×99, `"SHIPPED"` ×48, `"FAILED"` ×45, `"COMPLETE"` ×18, plus
multi-paragraph rulings stored as verdicts). `check_nodes.py:432` binds `SEALING_VERDICTS` and
`:1578` REBINDS it with two extra members, so two rules grade against different sets. **That is the
methodology's own duplicated-vocabulary defect, inside the enforcement tool.**

**8. §2.1's worktree-per-lane rule — dev-ruled, a whole section, 12 mentions — has never been
practiced.** `git worktree list` returns one live worktree. All 32 cascades ran in `main/`. The
physical serialization the section exists to remove is being paid every wave, and §2.2's "lane
integration is the core orchestrator job" describes work nobody does.

**9. The seal's TEST-SCOPE check is agent-judgement while its shared-FILE twin is machine-checked.**
`:654-657` lists both as seal duties; only the file overlap has a rule (`check_nodes.py:744-767`).
No rule compares `validation_plan` commands across siblings, though `:149-151` makes the record the
enforcement point — so it is enforceable and simply is not enforced.

**10. §2.2.1's two mandatory duplication controls are unimplementable as written.** `:169-171`
requires a planner to PRE-DECLARE shared abstractions; there is no field for it, and
`rule_no_unknown_keys` (`check_nodes.py:884-886`) REJECTS any key outside the fixed set — **so a
planner obeying the rule turns its record RED.** `:174-177` requires a cross-lane duplication audit
before merge; 14 `audit` nodes exist across 32 cascades and none is per-lane pre-merge.

**11. DEAD: `multiplicity`** has a whole subsection (`:474-479`) and is a legal key, with **zero
producers and zero consumers** across ~4,000 records.

**12. DEAD IN PRACTICE: `retro` has run ONCE in 32 cascades** —
`01-t0-eviction/T0-RETRO.json`, 2026-08-09. `:460-462` calls it *"the feedback loop that keeps the
methodology improving rather than ossifying"*; `SKILL.md:326-327` schedules it at every close;
nothing requires it. **The mechanism designed to catch exactly the drift in this document is the
one that stopped running.**

---

## REVERSE: rules `check_nodes.py` ENFORCES that the methodology never states

Nine, absence-proved with `rg -ci` against the methodology (`shred` 0, `duty` 0, `unanchored` 0,
`FIELD EDIT` 0, `closeout` 2 and neither is the rule):
`rule_acceptance_clause_is_not_duty_shaped:1748` · `rule_acceptance_is_not_shredded:1770` ·
`rule_owed_field_edits_are_drained:1790` · `rule_closeout_covers_every_build_twin:371` (a
substantial cascade-wide ordering obligation) · `rule_no_delegated_decision:661` (nine banned
phrases) · `rule_paths_entry_is_one_file:689` (the whole overlap rule depends on it) ·
`rule_no_piped_cargo_commands:1680` · `rule_declared_crates_are_reachable:1645` ·
`rule_plan_names_a_falsifier:1701`. Plus `rule_child_not_blocked_on_joining_parent:592` and
`rule_blocker_is_not_terminal:575`, where §9 names the remedy but not the rule.

**A planner reading the method authority cannot know these exist, and learns them only by going
RED.** That is the same failure as the twin-as-writer doctrine (`CW-N46`), nine more times.
