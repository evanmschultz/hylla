# DROP_2 — Plan QA Falsification — Round 1

## Verdict

`pass-with-mitigations`

The planner's three-parallel-research-droplet decomposition holds up under adversarial review on all four mandatory attack axes (F1–F4 — shared paths/packages, blocker cycles, PLAN.md ↔ `_BLOCKERS.toml` drift). The plan correctly inherits sketch-QA Round 2's resolutions for the synthesis-as-implicit-droplet question and the "Phase 1/Phase 2" framing leak, neither of which re-opens at planner level.

Four counterexamples surface — three medium, one low — none individually a blocker, all addressable in one revision pass before builder spawn:

- **CE 1 (medium):** Three droplets share durable append-write files (`BUILDER_QA_PROOF.md`, `BUILDER_QA_FALSIFICATION.md`); concurrent dispatch with concurrent QA spawn produces an append-write race against the same file. Plan does not declare a serialization rule.
- **CE 2 (medium):** Droplet 2.3's priority-chain coverage of 5 consumers carries no "do not skip under size pressure" guardrail — asymmetric with 2.1's analogous guardrail for TUI / errors families.
- **CE 3 (medium):** PLAN.md line 30 — "build-QA twins fire per droplet at package-or-above level — for these markdown droplets, build-QA fires at the drop level" — is ambiguous on per-droplet-individual vs batch-after-all-three QA timing. The dispatch-when question matters because of CE 1's append-write race.
- **CE 4 (low):** Droplet 2.1 acceptance says "Hylla MCP first per CLAUDE.md rule 1" without acknowledging that surface family (h) (non-Go contract artifacts: `.goreleaser.yml`, `.golangci.yml`, `.github/workflows/*`, `resources/schema/*.dql`) is explicitly out of Hylla's scope per CLAUDE.md rule 3. Agent A reading both rules can deduce the asymmetry but the acceptance could be explicit.

`pass-with-mitigations` because each counterexample names a concrete failure mode and a concrete mitigation; dev decides accept/reject during Phase 3 discuss. None block planner spawn revision.

---

## Counterexamples

### Counterexample 1: Three droplets share durable append-write files (`BUILDER_QA_PROOF.md` / `BUILDER_QA_FALSIFICATION.md`) without serialization rule

**Severity:** medium

**Attack (F1 + F13):** Mandatory attack F1 (missing `blocked_by` between droplets sharing a file). Mandatory attack F13 (build-QA-fires-when ambiguity).

**Failure scenario:**
1. PLAN.md line 30 says: "Orch dispatches all three droplets concurrently via multi-tool `Agent` invocations per `AGENT_CASCADE_DESIGN.md §10.1`."
2. WORKFLOW.md File Lifecycle table (lines 41-43) declares `BUILDER_QA_PROOF.md` and `BUILDER_QA_FALSIFICATION.md` as **single durable files** — each QA round appends `## Droplet N.M — Round K` per WORKFLOW.md Phase 5 step 3: "Each appends `## Droplet N.M — Round K` section to its own durable md (`BUILDER_QA_PROOF.md`, `BUILDER_QA_FALSIFICATION.md`)."
3. Three concurrent droplets → three concurrent builder completions → three concurrent build-QA spawn pairs. Each QA-proof agent appends `## Droplet 2.X — Round 1` to **the same `BUILDER_QA_PROOF.md` file**; same for QA-falsification.
4. WORKFLOW.md Phase 5 step 4 acknowledges the issue partially: "Append-not-overwrite. Two parallel subagents writing to different files — no merge race. If both write to the same file via append-edit and one fails because the other won the write, orch retries the loser." This step contemplates **two** parallel agents (proof + falsification per droplet) writing to **different** files. It does NOT contemplate **six** parallel agents (3 droplets × 2 QA roles) writing to **two** shared files (3 proofs to `BUILDER_QA_PROOF.md`, 3 falsifications to `BUILDER_QA_FALSIFICATION.md`).
5. The same applies to `BUILDER_WORKLOG.md` for the three concurrent builders — though §6.3 of the SKETCH says "No `BUILDER_WORKLOG.md` entries for synthesis." But droplets 2.1/2.2/2.3 ARE builder-spawn (per PLAN.md line 26: "All three droplets spawn `go-research-agent`") and Phase 4 step 3 of WORKFLOW.md says "Builder ... appends `## Droplet N.M — Round 1` section to `BUILDER_WORKLOG.md`." So three concurrent research-builders ALSO append to one shared `BUILDER_WORKLOG.md`.

**Concrete race:** Three research-agents finish around the same wall time (typical for concurrent dispatch with similar workloads). Each tries to `Edit`-append to `BUILDER_WORKLOG.md`. The Edit tool reads-then-writes; two of the three see the file at version T and write at version T+1, T+2 — one append silently overwrites another's. The audit trail loses one droplet's `## Droplet 2.X — Round 1` section.

WORKFLOW.md Phase 5 step 4's "orch retries the loser" mitigation only fires if the loser's tool call **fails** with an error. If the writes succeed but the file content lost a section, orch doesn't know to retry.

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:30` — concurrent dispatch.
- `workflow/drops/WORKFLOW.md:41-43` — single durable file shape for `BUILDER_WORKLOG.md`, `BUILDER_QA_PROOF.md`, `BUILDER_QA_FALSIFICATION.md`.
- `workflow/drops/WORKFLOW.md:184` — Phase 4 builder appends to `BUILDER_WORKLOG.md`.
- `workflow/drops/WORKFLOW.md:193-194` — Phase 5 QA append + step 4 retry-on-failure.
- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:38, 46, 54` — all three droplets `Blocked by: —` (no serialization).

**Proposed mitigation:**

(a) **Serialize at the worklog-write boundary, not at the work boundary.** Add to the planner's `## Notes`: "Concurrent builders / build-QA agents must NOT append to `BUILDER_WORKLOG.md` / `BUILDER_QA_PROOF.md` / `BUILDER_QA_FALSIFICATION.md` simultaneously. Orch's dispatch loop appends each agent's returned report sequentially after spawn-result, rather than letting agents directly Edit the shared file."

(b) **Per-droplet worklog files.** Allow droplet-scoped `BUILDER_WORKLOG_2.1.md`, `BUILDER_QA_PROOF_2.1.md`, etc., and have CLOSEOUT.md aggregate. This is a WORKFLOW.md change, not just a planner change — escalate to dev for Phase 3 discuss.

(c) **Add explicit `blocked_by` between 2.1/2.2/2.3** to serialize them. Trades parallelism for write-safety. Heavy-handed; (a) is preferred.

(d) **Status-quo + retry hardening.** Document in PLAN.md `## Notes` that orch is responsible for serializing append-writes and retrying on Edit-tool conflicts. Lowest-cost; relies on orch discipline.

Recommend (a) — explicit serialization at orch dispatch boundary keeps the parallel-droplet shape and contains the write-safety concern. Surface to dev in Phase 3 discuss.

---

### Counterexample 2: Droplet 2.3 lacks the "do-not-skip-under-size-pressure" guardrail that 2.1 has

**Severity:** medium

**Attack (F11):** Droplet 2.1 acceptance carries an explicit guardrail: "Scope guardrail per `SKETCH.md §5.1`: prioritize CLI / MCP / ports / mage / non-Go artifacts (external-contract surfaces) over TUI / errors (consumer-of-services / depends-on-public-methods); **even under size pressure, do NOT skip TUI or errors entirely** — produce shorter coverage rather than zero coverage."

Droplet 2.3 acceptance (PLAN.md line 53) covers a priority chain of 5 consumers — `stil-swift`, bubbletea TUI chain (`lykta` + current Hylla TUI), solid/astro electron + web, `tillsyn`, `ta`. It has a skip-list (`ro-vim`, `laslig`, `research`) but **no "do NOT skip priority-chain consumer X under size pressure"** safeguard.

**Failure scenario:** Agent C reads sibling repos. The Hylla TUI surface alone is large (`internal/cli/tui/chat.go` 205k bytes per sketch-QA Round 1 evidence; `graph_explorer.go` 133k). Plus stil-swift (Swift codebase, no Hylla MCP coverage), tillsyn (Go, Hylla-indexed but `tillsyn/main/SPAWN_PIPELINE.md` is markdown). Agent C's research output approaches the implicit ~2k-line ceiling. With no guardrail prohibiting skipping a priority-chain consumer, Agent C could rationally clip `ta` (markdown parsing reference, lowest-prioritized of the 5) to keep the output under size.

The §7.5 acceptance criterion in SKETCH says "Every consumer in Agent C's `RESEARCH_CONSUMER_CONTRACTS.md` appears in `SPEC.md` §8" — which is satisfied if Agent C silently dropped `ta` from its own research (the consumer would not be **in** Agent C's research, so §7.5 doesn't catch the omission). Same false-pass-but-spec-is-wrong pattern that sketch-QA Round 1 Counterexample 2 raised against the lykta skip-list.

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:37` — Droplet 2.1 explicit "even under size pressure, do NOT skip TUI or errors entirely" rule.
- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:53` — Droplet 2.3 acceptance; no analogous guardrail for the 5 priority-chain consumers.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:169` — §7.5 acceptance grep is satisfied if Agent C's research itself omits a consumer.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH_QA_FALSIFICATION.md:50-77` — Round 1 C2 named the same false-pass pattern for lykta.

**Proposed mitigation:**

Add to droplet 2.3 acceptance, after the existing skip-list bullet: "Even under size pressure, do NOT skip any priority-chain consumer (Swift / TUI chain / Electron-web / Tillsyn / ta) entirely — produce shorter coverage rather than zero coverage. If `RESEARCH_CONSUMER_CONTRACTS.md` would exceed ~2k lines, decompose into per-consumer sub-files (`RESEARCH_CONSUMER_CONTRACTS_SWIFT.md`, etc.) and have `RESEARCH_CONSUMER_CONTRACTS.md` index them, mirroring 2.1's per-family decomposition pattern."

Trivial mitigation; pure plan-level wording fix. Surface to dev in Phase 3 discuss; if accepted, planner edits in place during Phase 3 cleanup.

---

### Counterexample 3: PLAN.md is ambiguous on per-droplet vs batch build-QA timing

**Severity:** medium

**Attack (F8 + F13):** PLAN.md line 30 says "build-QA twins fire per droplet at package-or-above level — for these markdown droplets, build-QA fires at the drop level (against each `RESEARCH_*.md`) rather than per-package because no Go package is involved." PLAN.md line 59 (Notes) repeats: "Build-QA twins fire at the drop level for each `RESEARCH_*.md`."

**Failure scenario — three readings, three different operational behaviors:**

Reading A: "per droplet" (line 30 first phrase) — Build-QA fires the moment **each individual droplet** (2.1, 2.2, 2.3) closes. Three concurrent dispatches → three concurrent build-QA spawn pairs → CE 1 write race.

Reading B: "fires at the drop level" (line 30 second phrase, line 59) — Build-QA fires **once at the drop level** after all three close. The "drop level" idiom in WORKFLOW.md / AGENT_CASCADE_DESIGN.md usually means "the L1 drop's QA pass" (one pair, attacking the drop's whole produced surface). But that contradicts line 30's "per droplet" qualifier and the planner's intent to attack each `RESEARCH_*.md` individually.

Reading C: "per droplet at the drop level" (compound phrase) — Build-QA fires per droplet, but the QA agents read at drop scope (the whole drop dir's content), not at package scope. Compatible with reading A on timing but with broader read scope.

These three readings disagree on **dispatch cardinality** (one pair total, three pairs total in parallel, three pairs serial). WORKFLOW.md Phase 5 doesn't clarify (it assumes Go packages and per-package gates).

**Why this matters:** CE 1's write-race only fires under reading A or C with parallel dispatch. Reading B avoids the race entirely (single QA pair attacking three files in one go). The planner has not declared which reading applies, and the choice has operational consequences (cost: one QA pair vs three; latency: serial vs parallel; write safety: as per CE 1).

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:30` — "build-QA twins fire per droplet at package-or-above level — for these markdown droplets, build-QA fires at the drop level (against each `RESEARCH_*.md`) rather than per-package."
- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:59` — "Build-QA twins fire at the drop level for each `RESEARCH_*.md`."
- `workflow/drops/WORKFLOW.md:188-198` — Phase 5; Go-package-centric, doesn't cover non-Go drops.
- `AGENT_CASCADE_DESIGN.md:84-103` — §4.1 (package-level gate) + §4.2 (planner-level build-QA twins). Both Go-package-rooted.

**Proposed mitigation:**

Pick one reading and document it explicitly. Recommended:

> Build-QA dispatch: **one QA-proof agent and one QA-falsification agent per droplet, dispatched after that droplet's builder closes its `RESEARCH_*.md`**. Three concurrent droplets produce up to six concurrent QA spawns; orch sequences worklog appends per CE 1 mitigation (a) to avoid `BUILDER_QA_*.md` write races. Drop-end `mage check` (Phase 6) verifies markdown-only changes don't break the Go build.

This is reading A with explicit per-droplet dispatch + the CE 1 serialization rule. Alternative: reading B (single QA pair attacks all three RESEARCH MDs in one read) — cheaper, but loses fresh-context isolation across the three independently-authored research outputs. Planner should pick; surface to dev in Phase 3 discuss.

---

### Counterexample 4: Droplet 2.1 acceptance asserts "Hylla MCP first" without acknowledging surface family (h) is non-Go and out of Hylla's scope

**Severity:** low

**Attack (F14):** Droplet 2.1 acceptance (PLAN.md line 37) says: "Hylla MCP first per `CLAUDE.md` § 'Code Understanding Rules' rule 1; fallbacks recorded under `## Hylla Feedback`."

But surface family (h) is "Non-Go contract artifacts (`.goreleaser.yml`, `.golangci.yml`, `.github/workflows/*`, `resources/schema/*.dql`)" — explicitly non-Go. CLAUDE.md § "Code Understanding Rules" rule 3 says: "Non-Go code (markdown, TOML, YAML, magefile, SQL, etc.): use `Read`, `Grep`, `Glob`, `Bash` directly. Hylla doesn't cover non-Go files."

So "Hylla MCP first" doesn't apply to family (h). The acceptance line conflates rule 1 (Go code → Hylla first) with rule 3 (non-Go → skip Hylla entirely).

**Failure scenarios:**

(a) **Wasted Hylla queries on non-Go files.** Agent A, reading the acceptance literally, runs Hylla queries against `.goreleaser.yml` / `.golangci.yml` / `.github/workflows/` / `resources/schema/dgraph_v25.dql`. Hylla returns zero hits (correctly — out of scope). Agent A records each as a Hylla miss in `## Hylla Feedback`. The HYLLA_FEEDBACK.md drop-end aggregation then carries spurious "Hylla missed `.goreleaser.yml`" entries that aren't actually misses — they're out-of-scope queries.

(b) **Worse — assumed coverage.** A literal-minded Agent A reads "Hylla MCP first" and, finding nothing in Hylla for family (h), concludes the family is empty / not present in the repo. Agent A's research silently omits the four non-Go contract artifacts.

Sketch-QA Round 2 falsification Part C ("Untouched: `.hylla/config.toml` resolve-order migration") flagged a related pattern (SKETCH-internal acceptance silent on a config-resolve-order detail) — same family of "acceptance assumes a tool covers a surface that the tool doesn't cover."

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:37` — droplet 2.1 acceptance "Hylla MCP first."
- `CLAUDE.md` § "Code Understanding Rules" rule 1 — Go code → Hylla first.
- `CLAUDE.md` § "Code Understanding Rules" rule 3 — non-Go → `Read` / `Grep` / `Glob` / `Bash` directly.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:97-105` — §5.1 brief, surface family (h) declaration.

**Proposed mitigation:**

Tighten droplet 2.1 acceptance to scope "Hylla MCP first" to surface families (a)–(g) only:

> Tools per surface family per `CLAUDE.md` § "Code Understanding Rules": for families (a)–(g) (Go-code surfaces), Hylla MCP first per rule 1; fallbacks recorded under `## Hylla Feedback`. For family (h) (non-Go contract artifacts: `.goreleaser.yml`, `.golangci.yml`, `.github/workflows/*`, `resources/schema/*.dql`), use `Read` / `Grep` / `Glob` / `Bash` directly per rule 3 — Hylla MCP is out of scope; do NOT record Hylla queries against (h) as misses.

Pure wording fix. Surface to dev in Phase 3 discuss; trivial planner edit.

---

## Mandatory Attack Coverage Summary (F1–F14)

| ID | Attack | Verdict | Lands as |
|---|---|---|---|
| F1 | Missing `blocked_by` between droplets sharing a file | CONFIRMED | CE 1 (output paths distinct, but durable append-write files shared) |
| F2 | Missing `blocked_by` between droplets sharing a Go package | REFUTED | All three `Packages: —`; vacuously satisfied |
| F3 | Cycles in `blocked_by` | REFUTED | All three `Blocked by: —`; no edges, no cycle |
| F4 | `_BLOCKERS.toml` / PLAN.md drift | REFUTED | PLAN.md has 3× `Blocked by: —`; `_BLOCKERS.toml` has zero `[[blockers]]` rows; aligned |
| F5 | Acceptance gameability | REFUTED (with marginal residual) | 2.1's "captured in a form that the SKETCH §7.13 carry-forward sentinel can later be applied to" requires named/identifiable config fields; the brief's enumeration mandate (§5.1(a) "every config field at every layer of the resolve order") plus the SKETCH §7.13 explicit per-field label requirement make gameability low. Marginal residual covered by sketch-QA Round 2 build-QA pairing. |
| F6 | Sub-drop pressure (under-decomposition) | REFUTED | Eight surface families argued explicitly in PLAN.md line 24 + SKETCH §6 as "one domain concern per lane" with the per-lane size guardrail; sketch-QA accepted this read across two rounds |
| F7 | Synthesis-as-implicit-droplet (audit-trail) | REFUTED (dev-decided) | Sketch-QA Round 1 Finding 3 + Counterexample 9 + Round 2 C9 status all settled; CLOSEOUT.md "Sources Synthesized" + git log of `main/SPEC.md` carry the audit trail. Plan-QA does not re-litigate. |
| F8 | Build-QA fires "at the drop level" claim consistency with WORKFLOW.md Phase 5 | CONFIRMED | CE 3 — ambiguity in PLAN.md line 30 |
| F9 | 2.1 size guardrail loophole | REFUTED | Per-family sub-file decomposition is file-shape, not scope-shape; eight families bound the work |
| F10 | 2.2 Step 0 escape hatch | REFUTED | "Surface" instruction is for transparency, not gating; Agent B reads everything; designed-in flexibility |
| F11 | 2.3 priority-chain ordering coverage | CONFIRMED | CE 2 |
| F12 | Successor-framing leak in PLAN.md / `_BLOCKERS.toml` | REFUTED | Both files clean; `rebuild` used as doctrine-approved alternative throughout |
| F13 | Plan-QA itself / build-QA dispatch timing | CONFIRMED | CE 3 (combined with F8) |
| F14 | Hylla MCP asymmetry for surface family (h) | CONFIRMED | CE 4 |

**Tally:** 14 attacks executed. 4 CONFIRMED counterexamples (CE 1, CE 2, CE 3, CE 4). 9 REFUTED. 1 REFUTED-with-marginal-residual (F5).

---

## Hylla Feedback

None — Hylla was not consulted during this Round 1 plan-QA falsification because the verification targets (PLAN.md, `_BLOCKERS.toml`, SKETCH.md, the four sketch-QA round files, project-root PLAN.md, CLAUDE.md, WORKFLOW.md, AGENT_CASCADE_DESIGN.md) are entirely non-Go markdown / TOML — outside Hylla's indexing scope per project CLAUDE.md § "Code Understanding Rules" rule 3 ("Non-Go code: use `Read`, `Grep`, `Glob`, `Bash` directly. Hylla doesn't cover non-Go files."). Verification used `Read` for full-file content scans and direct cross-reference between PLAN.md, `_BLOCKERS.toml`, SKETCH.md, sketch-QA outputs, WORKFLOW.md, and AGENT_CASCADE_DESIGN.md. This is the expected zero-Hylla-query scenario for a plan-QA pass on a markdown-authoring drop, identical to sketch-QA Round 1 + Round 2 footprints (per `SKETCH_QA_FALSIFICATION.md` Hylla Feedback section + `SKETCH_QA_FALSIFICATION_R2.md` Hylla Feedback section).
