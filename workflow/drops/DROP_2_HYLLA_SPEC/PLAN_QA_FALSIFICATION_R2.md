# DROP_2 — Plan QA Falsification — Round 2

## Verdict

`pass-with-mitigations`

Round 1's four counterexamples (CE1–CE4) and one proof Finding (F1) all received real, structural mitigations in the revised PLAN.md — not cosmetic patches. CE1's per-droplet append-file split is the largest structural fix and stands up to adversarial review of the resulting 9-file dispatch graph. CE2's 2.3 size-pressure guardrail mirrors 2.1's wording almost verbatim. CE3's dispatch-cardinality ambiguity is closed by an explicit "3 pairs total, one per droplet, dispatched per-droplet-as-builder-closes" + the per-droplet-append rationale that explains why concurrent QA-pair dispatch is now safe. CE4's Hylla-scope is now explicitly partitioned (a)–(g) Hylla-first vs (h) Read/Grep/Glob/Bash. F1's §7.12 hook on droplet 2.3 acceptance landed verbatim.

Three new failure modes surface, none individually a blocker, all addressable in one revision pass before builder spawn:

- **B1 (low):** the per-droplet append-file dispatch graph (9 files across 3 droplets × {WORKLOG, QA_PROOF, QA_FALSIFICATION}) is not bound to anything that prevents an agent for droplet 2.X from accidentally writing to droplet 2.Y's append file. The droplet's `Paths` row enumerates the correct files but does not say "agent for 2.X writes ONLY 2.X's files." The per-role appendices in `WORKFLOW.md` § "Per-Role Spawn Appendices" name "drop's `BUILDER_WORKLOG.md` path" / "target append file (`BUILDER_QA_PROOF.md` ...)" — DROP_2's per-droplet variant must override these in spawn appendices.
- **B2 (medium):** mixed file-naming convention inside the same drop dir — round-suffix for plan-QA + sketch-QA (`PLAN_QA_PROOF_R2.md`, `SKETCH_QA_FALSIFICATION_R2.md`), per-droplet for build-QA (`BUILDER_QA_PROOF_2.1.md`). The combined convention has no defined story for "Round 2 of build-QA on droplet 2.1" — would the file be `BUILDER_QA_PROOF_2.1_R2.md`, or does it remain a single append file with `## Droplet 2.1 — Round 2` heading inside `BUILDER_QA_PROOF_2.1.md`?
- **B3 (medium): CONFIRMED counterexample.** `CLOSEOUT.md` (template stub already in tree) line 15 contains the banned phrase "Hylla v1 inventory" inside a `<...>` directive comment. SKETCH `§7.8(a)` banned-pattern grep is scoped to "`main/SPEC.md` + `workflow/drops/DROP_2_HYLLA_SPEC/`" — the stub at `workflow/drops/DROP_2_HYLLA_SPEC/CLOSEOUT.md:15` would fire `§7.8(a)` at drop close. Whether this is an §7.8(b) allow-list candidate (template prose, not produced text) is the dev's call; either way, the planner / orch should resolve before drop close. The PLAN.md `## Notes` "do NOT delete the template stubs" rule means this lives in tree.

Part C surfaces one untouched axis: the per-droplet `## Hylla Feedback` aggregation path from droplet to drop-end `HYLLA_FEEDBACK.md` root is implied across CLAUDE.md + CLOSEOUT.md + droplet acceptance rows but is not anchored in PLAN.md text — Round 1 did not attack it and Round 2 doesn't address it.

`pass-with-mitigations`: Round 1 mitigations real (5 of 5); 3 new failure modes (1 low, 2 medium of which 1 is CONFIRMED counterexample); 1 untouched axis (low). None block planner closeout; all addressable in one wording pass + a CLOSEOUT.md `<...>` template-comment scrub. Dev decides accept/reject during Phase 3 discuss.

---

## Part A — Round 1 mitigation adversarial review

For each Round 1 issue, reconstructed the failure scenario and tested whether Round 2's edit makes it unreachable, or just renames / hides / papers over.

### CE1 — three droplets share durable append-write files

**Status: real-mitigation.**

**Original failure:** three concurrent `go-research-agent` builders + up to six concurrent build-QA agents append to three shared files (`BUILDER_WORKLOG.md`, `BUILDER_QA_PROOF.md`, `BUILDER_QA_FALSIFICATION.md`). The Edit tool's read-then-write is not atomic — section-loss races are reachable.

**Round 2 edit:** PLAN.md droplets 2.1 / 2.2 / 2.3 each declare per-droplet append files in their `Paths` row:
- Droplet 2.1 (line 35): `BUILDER_WORKLOG_2.1.md`, `BUILDER_QA_PROOF_2.1.md`, `BUILDER_QA_FALSIFICATION_2.1.md`.
- Droplet 2.2 (line 43): `BUILDER_WORKLOG_2.2.md`, `BUILDER_QA_PROOF_2.2.md`, `BUILDER_QA_FALSIFICATION_2.2.md`.
- Droplet 2.3 (line 51): `BUILDER_WORKLOG_2.3.md`, `BUILDER_QA_PROOF_2.3.md`, `BUILDER_QA_FALSIFICATION_2.3.md`.

PLAN.md `## Notes` (line 60) makes the divergence from `WORKFLOW.md` File Lifecycle table explicit and dev-accepted, names the rationale (N-way concurrent dispatch beyond 2-way "retry the loser" baseline), and flags the underlying cascade-rule gap as a future-refinement candidate (not in DROP_2 scope).

**Counter-mitigation attempt — does the failure scenario remain reachable?**

The original race required N>2 concurrent agents writing to the same file. With per-droplet files, three concurrent builders write three distinct files (no race). Six concurrent build-QA agents write six distinct files (no race). Each file has at most one writer per round. The race surface is eliminated structurally — not patched, not retried, not serialized — the shared resource itself is split.

Reachability from a literal-minded agent: an agent for droplet 2.1 receives a spawn appendix saying "target append file `BUILDER_QA_PROOF_2.1.md`" (per WORKFLOW.md § "Per-Role Spawn Appendices" with the per-droplet substitution). Could the agent open `BUILDER_QA_PROOF.md` instead (the legacy template name)? See B1 below — that's a residual risk, but it's a different failure mode (file-target-mismatch) than the original concurrent-write race, and it's not a "CE1 mitigation incomplete" — it's a new failure mode introduced by the per-droplet split.

**Verdict: real-mitigation.** Original concurrent-write failure is structurally unreachable. Residuals (correct-file-targeting per agent) belong in Part B as new failure modes.

### CE2 — droplet 2.3 lacked the "do-not-skip-under-size-pressure" guardrail

**Status: real-mitigation.**

**Original failure:** Agent C under size pressure could rationally clip a priority-chain consumer (e.g. `ta`); §7.5 acceptance grep would still pass because the consumer is missing from Agent C's research, not from SPEC §8.

**Round 2 edit:** PLAN.md droplet 2.3 acceptance (line 53) now includes: "Scope guardrail (parity with droplet 2.1's size-pressure rule): even under size pressure, do NOT skip any priority-chain consumer (Swift / lykta TUI chain / Electron+web / Tillsyn / `ta`) entirely — produce shorter coverage rather than zero coverage. If `RESEARCH_CONSUMER_CONTRACTS.md` would exceed ~2k lines of MD, decompose into per-consumer sub-files in this drop dir (`RESEARCH_CONSUMER_CONTRACTS_SWIFT.md`, etc.) and have `RESEARCH_CONSUMER_CONTRACTS.md` index them, mirroring 2.1's per-family decomposition pattern."

**Counter-mitigation attempt — wording slack between 2.1 and 2.3?**

Compare the two guardrails verbatim:

- 2.1 (line 37): "even under size pressure, do NOT skip TUI or errors entirely — produce shorter coverage rather than zero coverage."
- 2.3 (line 53): "even under size pressure, do NOT skip any priority-chain consumer (Swift / lykta TUI chain / Electron+web / Tillsyn / `ta`) entirely — produce shorter coverage rather than zero coverage."

Both use "even under size pressure," "do NOT skip ... entirely," and "produce shorter coverage rather than zero coverage." Identical wording shape. The 2.3 version explicitly enumerates all five priority-chain consumers — strictly stronger than 2.1's "TUI or errors." Decomposition fallback ("decompose into per-consumer sub-files") matches 2.1's family-decomposition pattern.

Slack search:
- Could Agent C interpret "the lykta TUI chain" (one chain item) as collectively skippable if "lykta" alone is partially covered? The bullet enumerates lykta TUI chain as one priority-chain entry; "do NOT skip ... entirely" applies to that chain entry. An agent could rationalize partial coverage of the chain (e.g., cover lykta but not the current Hylla TUI). But that's coverage *quality* under size pressure, not *skip*; the same slack exists in 2.1's "TUI or errors." Symmetric across both droplets.
- Could "produce shorter coverage rather than zero coverage" be read as "two lines per consumer is shorter coverage"? Yes, but again symmetric with 2.1; the QA pair attacks the resulting file. Not a 2.3-specific slack.

**Verdict: real-mitigation.** Wording strength matches 2.1 verbatim across the load-bearing clauses; explicit five-consumer enumeration is strictly stronger; decomposition fallback is parity. No CE3-style asymmetry remains.

### CE3 — PLAN.md ambiguous on per-droplet vs batch build-QA timing

**Status: real-mitigation (with one residual edge case).**

**Original failure:** PLAN.md line 30 read "build-QA twins fire per droplet at package-or-above level — for these markdown droplets, build-QA fires at the drop level (against each `RESEARCH_*.md`)." Three readings (A: per droplet parallel, B: one pair drop-level, C: per droplet drop-scope) yielded different dispatch cardinality.

**Round 2 edit:** PLAN.md line 30 (within `## Planner` paragraph): "Build-QA fires as **3 pairs total, one per droplet, dispatched per-droplet-as-builder-closes** (one QA-proof agent + one QA-falsification agent per droplet, dispatched after that droplet's `RESEARCH_*.md` is written). Pairs run in parallel because per-droplet append files (CE1 mitigation, see `## Notes` below) eliminate inter-pair file-write races. Each pair attacks its own droplet's `RESEARCH_*.md` output — not the drop as a single unit — preserving fresh-context isolation across the three independently-authored research outputs."

PLAN.md `## Notes` (line 59) reaffirms: "Build-QA dispatch — 3 pairs total, one per droplet, dispatched per-droplet-as-builder-closes. Each droplet's builder closes its `RESEARCH_*.md`; orch then immediately spawns one QA-proof + one QA-falsification agent for that droplet's output. With three droplets dispatched in parallel, up to six concurrent QA spawns are in flight — possible because each pair writes to per-droplet append files."

**Counter-mitigation attempt — admit edge cases?**

Reading-A is unambiguously chosen ("3 pairs total, one per droplet, dispatched per-droplet-as-builder-closes"). Reading-B (single pair drop-level) is implicitly excluded by "3 pairs total." Reading-C (per-droplet drop-scope) is excluded by "Each pair attacks its own droplet's `RESEARCH_*.md` output — not the drop as a single unit."

Edge case the brief flagged: "all 3 builders finish near-simultaneously — do all 3 QA pairs dispatch as a 6-agent burst?" Per the Round 2 wording ("dispatched per-droplet-as-builder-closes") and `## Notes` ("with three droplets dispatched in parallel, up to six concurrent QA spawns are in flight — possible because each pair writes to per-droplet append files"), the answer is **yes** — up to 6 concurrent QA spawns. The text permits it explicitly; the per-droplet-append rationale explains why the burst is safe.

Residual edge case: if builder for 2.1 closes at T, builder for 2.2 closes at T+epsilon, builder for 2.3 closes at T+2-epsilon, and orch dispatches QA pairs strictly per-builder-close, there are three temporally-staggered 2-agent dispatches rather than one 6-agent burst. PLAN.md's wording does not pin this — "per-droplet-as-builder-closes" is compatible with both staggered and burst. Both are operationally fine (per-droplet files = no race in either case); orch's dispatch-loop policy is left implementation-detail. Not a counterexample — neither timing pattern produces a failure.

**Verdict: real-mitigation.** Cardinality is "3 pairs total" unambiguously. Concurrency burst-vs-stagger is unspecified but operationally equivalent under the per-droplet-append regime.

### CE4 — droplet 2.1 acceptance "Hylla MCP first" silently included surface family (h)

**Status: real-mitigation (with a precise scope-boundary edge case).**

**Original failure:** PLAN.md line 37 said "Hylla MCP first per `CLAUDE.md` rule 1; fallbacks recorded under `## Hylla Feedback`" — applied to all eight surface families (a)–(h). Family (h) is non-Go (`.goreleaser.yml`, `.golangci.yml`, `.github/workflows/*`, `resources/schema/*.dql`); CLAUDE.md rule 3 says non-Go uses Read/Grep/Glob/Bash directly. Agent A reading literally would either (a) waste Hylla queries on (h), or (b) silently omit (h) when Hylla returns nothing.

**Round 2 edit:** PLAN.md droplet 2.1 acceptance (line 37, near end): "Tools per surface family per `CLAUDE.md` § 'Code Understanding Rules': for surface families (a)–(g) (Go-code surfaces), Hylla MCP first per rule 1; fallbacks recorded under `## Hylla Feedback`. For surface family (h) (non-Go contract artifacts: `.goreleaser.yml`, `.golangci.yml`, `.github/workflows/*`, `resources/schema/*.dql`), use `Read` / `Grep` / `Glob` / `Bash` directly per rule 3 — Hylla MCP is out of scope for (h); do NOT record Hylla queries against (h) as misses."

**Counter-mitigation attempt — clean scope boundary?**

The brief asks: "what if a (g) (mage targets) reference points to a non-Go file (e.g. a magefile.go imports a YAML target that calls into .github/workflows/*)?"

`magefile.go` itself is Go (Hylla-indexed). Family (g) brief enumerates "full `mage -l` enumeration with the `dgraph:*` family called out as its own CLI-as-mage-target surface" — i.e. the targets, not the implementation files they call. If Agent A finds a mage target that wraps a `.github/workflows/*` file, the *target* (Go function body in `magefile.go`) is family (g) Hylla-first; the *workflow YAML* it invokes is family (h) Read/Grep/Glob/Bash. The boundary lies on "is this artifact's authoritative source Go or non-Go?"

Edge cases:
- Mage target imports a YAML file inline via go:embed: `magefile.go` is Go → (g); the embedded YAML content is part of `magefile.go`'s Go source from Hylla's perspective. No drift.
- `.github/workflows/ci.yml` calls `mage check`: the YAML is (h) Read; the `Check` mage target is (g) Hylla-first. Two authoritative sources, two tools — clean.
- `dgraph:*` mage subcommands operate against `resources/schema/dgraph_v25.dql`: target body in `magefile.go` is (g); schema content is (h).

The scope rule is: family-name → tool. Family-name is determined at enumeration-time (the eight named families in §5.1(a)–(h)). An (h) file is one named in family (h)'s explicit list — `.goreleaser.yml`, `.golangci.yml`, `.github/workflows/*`, `resources/schema/*.dql`. There is no implicit category-promotion rule. Boundary is clean.

Residual edge case: what if Agent A finds a non-Go contract artifact NOT in family (h)'s named list (e.g., `.editorconfig`, a `Makefile` that wraps mage, or a TOML file in `internal/`)? PLAN.md is silent — the family (h) list is closed. Agent A would default to "this isn't (h), so use rule 1" — wasted Hylla queries. The list closure is an acceptance-criterion gap. Low severity (these would be unusual artifacts; most non-Go files in a Go repo are dotfiles already named in (h)). Not a counter-mitigation against CE4 — it's a separate pre-existing scope-list gap.

**Verdict: real-mitigation.** The (a)–(g) Hylla-first vs (h) Read/Grep/Glob/Bash partition is explicit and grounded in the named-family list. The mage→workflow / mage→schema cross-references are correctly handled by the family-name → tool mapping. Residual closure-of-(h)-list is pre-existing, not a CE4 incompleteness.

### F1 — droplet 2.3 acceptance row did not name §7.12 explicitly

**Status: real-mitigation.**

**Original failure:** Round 1 proof Finding 1 noted that 2.3's acceptance row cited §7.5 only; 2.1 cited §7.3 + §7.12 + §7.13; 2.2 cited §7.4 + §7.12. Mechanical-only gap.

**Round 2 edit:** PLAN.md droplet 2.3 acceptance (line 53): "One section heading per consumer (per `SKETCH.md §7.5` per-consumer sentinel). Each section heading must also be stable enough that the `SKETCH.md §7.12` research-MD coverage sentinel can grep against it post-synthesis (parity with droplets 2.1 / 2.2 acceptance hooks)."

**Counter-mitigation attempt — citation parity vs mechanical hook?**

The Round 1 finding was "explicit-citation gap." The Round 2 edit cites `§7.12` by name AND grounds the citation in mechanical operation ("section heading ... stable enough that the §7.12 ... sentinel can grep against it post-synthesis"). The wording matches 2.2's §7.12 hook ("one section heading per axis — so §7.4 acceptance grep can match heading-by-heading"; 2.2 acceptance line 45) almost verbatim in operational shape. Citation parity with 2.1 / 2.2 lands.

The eventual `§7.12` sentinel will grep heading strings across all three RESEARCH MDs vs SPEC + CLOSEOUT (per SKETCH §7.12). 2.3's acceptance row now both produces stable headings AND names §7.12 as the consumer of those headings. No remaining "citation parity" gap.

**Verdict: real-mitigation.** Citation lands, mechanical operation is explicit, parity with 2.1 / 2.2 achieved.

### Part A summary

| # | Round 1 issue | Status |
|---|---|---|
| CE1 | Concurrent append-write race | real-mitigation |
| CE2 | 2.3 size-pressure guardrail asymmetry | real-mitigation |
| CE3 | Build-QA dispatch cardinality ambiguity | real-mitigation |
| CE4 | "Hylla MCP first" applied to surface family (h) | real-mitigation |
| F1 | 2.3 acceptance row missed §7.12 citation | real-mitigation |

5 real-mitigation; 0 cosmetic; 0 mitigation-incomplete; 0 paper-over.

---

## Part B — New failure modes introduced by Round 2's revisions

### B1 — 9-file dispatch graph: nothing binds an agent to its droplet's files

**Severity:** low

**Attack:** Per-droplet append files (CE1 mitigation) introduce 9 distinct files: `BUILDER_WORKLOG_2.{1,2,3}.md`, `BUILDER_QA_PROOF_2.{1,2,3}.md`, `BUILDER_QA_FALSIFICATION_2.{1,2,3}.md`. Each droplet's `Paths` row enumerates the three files for that droplet. But the `Paths` row is descriptive ("here are the files this droplet will produce / append to") — it is not an enforcement mechanism on the spawned agent.

**Failure scenario:** orch spawns the build-QA-proof agent for droplet 2.1. Per `WORKFLOW.md` § "Per-Role Spawn Appendices" the appendix names "target append file (`BUILDER_QA_PROOF.md` ...)" — the legacy single-file template name. If orch substitutes correctly, the appendix says `BUILDER_QA_PROOF_2.1.md` — but if orch forgets the substitution, the agent writes to `BUILDER_QA_PROOF.md` (the template stub from `_TEMPLATE/`), not the per-droplet file. The agent's behavior is consistent with its appendix; the failure is at orch's spawn-prompt level, not the agent's level.

A second variant: an agent for droplet 2.1 receives the correct appendix (`BUILDER_QA_PROOF_2.1.md`) but, having read the drop dir's `## Notes` section saying "drop-level template-stamped `BUILDER_WORKLOG.md` and `CLOSEOUT.md` files already in the drop dir remain as scaffolding placeholders", might mistakenly believe `BUILDER_QA_PROOF.md` is also a template stub and write to it. (The Round 2 `## Notes` correctly names only `BUILDER_WORKLOG.md` + `CLOSEOUT.md` as the template stubs — but only if the agent reads the section carefully.)

Cumulatively: the failure mode is reachable if (a) orch's spawn appendix omits the per-droplet substitution OR (b) an agent reads the `## Notes` casually and conflates the QA file naming.

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:35,43,51` — droplets 2.{1,2,3} `Paths` row enumerating per-droplet files.
- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:60` — `## Notes` CE1 mitigation paragraph naming the template stubs.
- `workflow/drops/WORKFLOW.md:241` — Per-Role Spawn Appendices: "target append file (`BUILDER_QA_PROOF.md` or `BUILDER_QA_FALSIFICATION.md`)" — legacy single-file naming.

**Mitigation:**

(a) Add to PLAN.md `## Notes` an explicit orch-discipline bullet: "Orch's per-droplet build-QA spawn appendix MUST substitute `BUILDER_QA_PROOF_2.X.md` / `BUILDER_QA_FALSIFICATION_2.X.md` / `BUILDER_WORKLOG_2.X.md` for the legacy single-file names from `WORKFLOW.md` § 'Per-Role Spawn Appendices'. Each agent writes ONLY to its assigned per-droplet file — do not write to the template-stamped `BUILDER_WORKLOG.md` or to a sibling droplet's per-droplet file."

(b) Or: have the planner add a one-liner to each droplet's acceptance row: "Builder writes ONLY `BUILDER_WORKLOG_2.X.md` (this droplet's). QA-proof writes ONLY `BUILDER_QA_PROOF_2.X.md` (this droplet's). QA-falsification writes ONLY `BUILDER_QA_FALSIFICATION_2.X.md` (this droplet's). Do not append to any other build-or-QA file in this drop dir."

Either is fine; (a) is one-paragraph in `## Notes`, (b) is per-droplet explicit. (a) preferred for terseness.

Low severity because the failure surfaces at orch's spawn-prompt authoring (not at an agent doing something illegal in isolation) and the per-droplet file names are distinctive enough that an agent acting in good faith will use the right one. But the PLAN.md does not currently contain an explicit binding rule, and the WORKFLOW.md per-role-appendix template still names the legacy single-file form.

### B2 — mixed file-naming convention has no Round-2-of-build-QA story

**Severity:** medium

**Attack:** The drop dir mixes two persistence patterns from `WORKFLOW.md` File Lifecycle table (lines 47–49):

- **Round-suffix** (plan-QA, sketch-QA): `PLAN_QA_PROOF.md` (Round 1), `PLAN_QA_PROOF_R2.md` (Round 2), `PLAN_QA_PROOF_R3.md` (Round 3) — one file per round.
- **Append-round** (build-QA per WORKFLOW.md baseline): single durable file with `## Droplet N.M — Round K` headings appended for each round.

Round 2 PLAN.md created a third, hybrid pattern: **per-droplet append-round files** (`BUILDER_QA_PROOF_2.1.md`). For Round 1 of build-QA on droplet 2.1, the file is `BUILDER_QA_PROOF_2.1.md` with one `## Droplet 2.1 — Round 1` heading. For Round 2 of build-QA on droplet 2.1 (if QA pair fails Round 1 and respawns), the file is...

**Failure scenario — three plausible answers, none documented:**

Reading α: append-round persists, per-droplet only. Round 2 appends `## Droplet 2.1 — Round 2` to the existing `BUILDER_QA_PROOF_2.1.md`. Net file count stays at 9.
Reading β: per-droplet AND round-suffix combined. Round 2 creates `BUILDER_QA_PROOF_2.1_R2.md`. Net file count grows by 1 per round per failed droplet.
Reading γ: revert to drop-shared for Round 2 since per-droplet was a Round-1 race-eliminating accommodation. Round 2 appends to `BUILDER_QA_PROOF.md`. Net file count picks up one file (the legacy template stub gets used).

PLAN.md `## Notes` (line 60) doesn't pin this. WORKFLOW.md File Lifecycle table doesn't pin this (it predates the per-droplet variant). The `## Notes` paragraph says per-droplet append files apply "per droplet" without saying "per droplet AND per round" or "per droplet across all rounds." `WORKFLOW.md` Phase 5 step 6 ("Fail (either) → orch ... QA appends `## Droplet N.M — Round 2` to its files") implies append-round persistence on the same files (reading α) — but `WORKFLOW.md` is also the doc that says the legacy single-file shape, so there's tension.

Reading α is most consistent with the CE1-mitigation rationale ("eliminate the race surgically for this drop only") — if Round 2 of build-QA reverts to a shared file, the race surface returns. Reading α also keeps the file count at 9 across all rounds.

But: PLAN.md does not declare reading α explicitly. An agent (or future maintainer) reading PLAN.md cannot tell whether `BUILDER_QA_PROOF_2.1_R2.md` should exist for Round 2 on droplet 2.1. This is the same kind of ambiguity CE3 raised against build-QA dispatch cardinality — three readings, none operationally identical, no winner declared.

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:35,43,51,60` — per-droplet append files declared in Paths and `## Notes`, no Round-2-naming guidance.
- `workflow/drops/WORKFLOW.md:47-49` — round-suffix for plan-QA; append-round for build-QA. No per-droplet variant.
- `workflow/drops/WORKFLOW.md:196` — Phase 5 step 6: "QA appends `## Droplet N.M — Round 2` to its files" — assumes append-round persistence.

**Mitigation:**

(a) Add to PLAN.md `## Notes` Round-N-naming clarification: "Per-droplet append files persist append-round-style across QA rounds: a Round 2 of build-QA on droplet 2.X appends `## Droplet 2.X — Round 2` to the existing `BUILDER_QA_PROOF_2.X.md` / `BUILDER_QA_FALSIFICATION_2.X.md`. No `_R2` suffix on per-droplet build-QA files (round-suffix applies to plan-QA only)."

(b) Or: declare reading β (round-suffix per-droplet) and have build-QA Round 2 produce `BUILDER_QA_PROOF_2.1_R2.md`. Heavier file count but symmetric with plan-QA convention.

Recommend (a) — preserves the CE1 race-elimination rationale and minimizes file proliferation. Still surface to dev for Phase 3 confirmation.

Medium severity because it's reachable on the first build-QA failure of any droplet, and the resolution shapes the drop dir's eventual file count. Not a blocker (no build-QA round has fired yet) but worth pinning before Phase 4 starts.

### B3 — banned-phrase hit in CLOSEOUT.md template stub: "Hylla v1 inventory" — CONFIRMED counterexample

**Severity:** medium

**Attack:** SKETCH §7.8 is the drop's anti-successor-framing acceptance criterion. §7.8(a) is a banned-pattern grep "across `main/SPEC.md` + `workflow/drops/DROP_2_HYLLA_SPEC/`" — explicitly scoped to the drop dir (not just SPEC.md). §7.8(a)'s banned-pattern list (per `SKETCH.md:173`) includes `[Vv]2`, `[Vv]\.2`, `[Vv]_2`, `[Vv]-2`, `version 2`, `Hylla 2`, `next-gen Hylla`, `second iteration`, `successor`, `Hylla successor`, `Mark II`, `revision 2`, `[0-9]+\.[0-9]+\.[0-9]+ rebuild`, `[0-9]+\.[0-9]+ rebuild` — case-insensitive (`grep -iE`).

The list does not literally include `\bv1\b` or `[Vv]1` standalone — but it includes `[Vv]2` standalone and the `(b)` allow-list audit clause specifically catches "any `[Vv][12]` match" — meaning §7.8(b) sweeps across both `v1` and `v2` matches as candidates for allow-list registration. The §7.8(b) audit, run at drop close, would find any `v1` / `V1` / `v-1` / `v_1` / `v.1` match and require it to be on the allow-list.

**Concrete hit:** I read `workflow/drops/DROP_2_HYLLA_SPEC/CLOSEOUT.md:15` directly. The line reads (verbatim, inside a `<...>` template directive comment):

> `... Especially important for this drop — the Hylla v1 inventory agent will be Hylla MCP's largest single-session workout to date and is likely to surface many corner-case misses.>`

The phrase "Hylla v1 inventory" contains `[Vv]1` (matches §7.8(b) allow-list audit scope: "any `[Vv][12]` match that does appear must be on the allow-list"). Per §7.8(b), this match must be either (a) explicitly registered on the allow-list in CLOSEOUT.md at drop close, or (b) edited out before drop close.

**Why this matters now (planner-stage, not closer-stage):**

PLAN.md `## Notes` (line 60) explicitly forbids deleting the template stubs: "Do NOT delete the template stubs." The CLOSEOUT.md template stub at line 15 is the exact stub that paragraph protects. So the banned-phrase hit cannot be resolved by deletion — it must be either (a) edited in place to drop the banned phrase, (b) registered on the §7.8(b) allow-list at drop close, or (c) the template stub itself updated upstream (in `_TEMPLATE/CLOSEOUT.md`) and re-stamped.

This is a CONFIRMED counterexample because:
- §7.8(a)/(b) is a dev-named acceptance criterion of the drop.
- The banned phrase "Hylla v1 inventory" is literally present in the drop dir at `CLOSEOUT.md:15`.
- The stub's "do NOT delete" rule lives in PLAN.md `## Notes`.
- The planner has not flagged this contradiction and has not proposed a §7.8(b) allow-list registration in PLAN.md.

A future drop-close reviewer (or the §7.8(b) audit itself) would surface this as an acceptance-criterion violation. The planner should either (a) edit the template-stub directive comment to remove the banned phrase before builder spawn, (b) document the §7.8(b) allow-list registration in PLAN.md `## Notes` so it survives to CLOSEOUT.md, or (c) flag this to the dev for Phase 3 discuss.

Sketch-QA Round 1 Finding 1 caught five `v1` leaks INSIDE SKETCH.md. The sketch-QA pass did not extend to template stubs in the drop dir. Plan-QA Round 1 didn't catch this either (its surface was PLAN.md + `_BLOCKERS.toml`, not the template stubs). Round 2 plan-QA falsification is the first review pass with the template stubs in scope.

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/CLOSEOUT.md:15` — verbatim "the Hylla v1 inventory agent will be Hylla MCP's largest single-session workout to date" inside a template directive comment.
- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:60` — `## Notes` "Do NOT delete the template stubs."
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:173` (§7.8(a)) — banned-pattern grep scope: "across `main/SPEC.md` + `workflow/drops/DROP_2_HYLLA_SPEC/`".
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:174` (§7.8(b)) — "any `[Vv][12]` match that does appear must be on the allow-list."

**Mitigation:**

(a) Edit `CLOSEOUT.md:15` directive comment in place to replace "the Hylla v1 inventory agent" with "the current-tree Hylla inventory agent." One-word fix; preserves the directive's intent; eliminates the banned-phrase hit. Recommended.

(b) Update `_TEMPLATE/CLOSEOUT.md` upstream so future drops don't inherit the same hit, then re-stamp DROP_2's CLOSEOUT.md from the updated template.

(c) Add a `## Notes` bullet to PLAN.md flagging the existing CLOSEOUT.md hit and pre-registering it on the §7.8(b) allow-list in advance. Less clean than (a)/(b).

Medium severity because §7.8 is a dev-named drop acceptance criterion AND the hit is in tree right now AND PLAN.md's "do NOT delete the template stubs" rule blocks the simplest resolution path. Recommend the planner pick (a) or (b) before builder spawn.

### Part B summary

| # | Issue | Severity |
|---|---|---|
| B1 | Per-droplet file targeting bound only by orch spawn-prompt discipline | low |
| B2 | Mixed file-naming convention has no documented Round-2-of-build-QA story | medium |
| B3 | "Hylla v1 inventory" banned-phrase hit in CLOSEOUT.md template stub — CONFIRMED counterexample | medium |

3 new failure modes (1 low, 2 medium of which 1 is a CONFIRMED counterexample against §7.8 acceptance).

**Brief checks B4 / B5 / B6 — verified, no findings:**

- **B4 (orphan template stubs).** PLAN.md `## Notes` line 60 explicitly acknowledges the orphan state: "The drop-level template-stamped `BUILDER_WORKLOG.md` and `CLOSEOUT.md` files already in the drop dir remain as scaffolding placeholders (template-shaped, untouched by the research droplets) — they are NOT used for the research droplets' append flow; `CLOSEOUT.md` is populated by orch at drop close per `WORKFLOW.md` Phase 7. Do NOT delete the template stubs." This addresses the orphan-stub concern explicitly. Not a finding. (B3 above is a separate issue — content of one stub, not the orphan-stub state itself.)
- **B5 (line 16 banned phrases as rule-statement allow-list).** PLAN.md line 16 contains the phrase `Hylla is **pre-MVP** — no "v2" framing anywhere; this is *the design*, not a successor.` This contains "v2" and "successor" — both banned. Per SKETCH §7.8(b), allow-listed legitimate references include "sketch-QA file body that names the forbidden phrases as a rule statement." PLAN.md is not a sketch-QA file; the SKETCH §7.8(b) wording technically does not cover PLAN.md prose. However, the line's structure is identical to SKETCH.md's own §1 line 9 ("This sketch deliberately avoids successor-framing ('v2', 'version 2', ...)") — i.e. naming the banned phrases as the rule statement itself. The SKETCH §7.8(b) allow-list spirit clearly intends to cover this case across all drop-dir files, not just sketch-QA files. **Not a counterexample as written**, but a wording sharpen for §7.8(b) to explicitly cover "PLAN.md / drop-dir doc body that names the forbidden phrases as a rule statement" would close the technical gap. Low priority. Recorded here for completeness; not promoted to a numbered B-finding because the spirit-vs-letter gap is on SKETCH §7.8(b)'s wording, not on PLAN.md's content.

  Other PLAN.md banned-phrase scan: line 22 prose ends `**reaffirmed Round 2 §6 / §8.3**` — no banned phrase. No other PLAN.md location contains banned phrases outside line 16's rule-statement allow-list. (Confirmed by manual line-by-line scan of PLAN.md content read into context above.)

- **B6 (CE1 future-refinement flag wording: trigger criterion?).** PLAN.md `## Notes` line 60 ends with: "Future-refinement flag — not in DROP_2 scope: the underlying cascade rule ... is a candidate for a future workflow-refinement drop ... DROP_2 does not solve the general rule — it patches one drop with the per-droplet-append pattern and surfaces the gap." The "candidate for a future workflow-refinement drop" wording does not name a trigger criterion. The flag is a design question for the dev / future planner — when a future drop's planner detects N>2 concurrent-append pressure, the flag's existence informs that planner's brief. The trigger criterion is implicit ("when N>2 concurrent dispatch arises again, the future-refinement-drop is a candidate"). Recording-as-flag without explicit trigger is a known orchestrator-discipline pattern (cf. SKETCH §8.x open-decision rows). **Not a counterexample** — the flag is informational and the trigger is implicit-but-discoverable.

---

## Part C — Untouched attack axes

One axis Round 1 didn't attack and Round 2 still doesn't address.

### Untouched: per-droplet `## Hylla Feedback` aggregation path is implied but not anchored in PLAN.md

**Severity:** low

**Attack:** Each droplet's acceptance row (lines 37, 45, 53) says "any Hylla misses are recorded under a `## Hylla Feedback` heading per `CLAUDE.md` § 'Code Understanding Rules'" (or equivalent wording) inside the droplet's deliverable MD (`RESEARCH_HYLLA_INVENTORY.md`, etc.) AND inside the droplet's per-droplet `BUILDER_WORKLOG_2.X.md` (per CLAUDE.md § "Code Understanding Rules" rule 1: "the subagent must record the miss in its closing comment under a `## Hylla Feedback` heading inside the drop's `BUILDER_WORKLOG.md`, `BUILDER_QA_PROOF.md`, or `BUILDER_QA_FALSIFICATION.md`"). Per-droplet append files (CE1 mitigation) split this into per-droplet variants — so misses from droplet 2.1 land in `BUILDER_WORKLOG_2.1.md` and `BUILDER_QA_*_2.1.md`; same for 2.2 and 2.3. The deliverable MDs (`RESEARCH_HYLLA_INVENTORY.md` etc.) ALSO carry `## Hylla Feedback` per their acceptance rows.

`CLOSEOUT.md` (template stub line 15) says "Roll up every `## Hylla Feedback` subsection from `BUILDER_WORKLOG.md`, `BUILDER_QA_PROOF.md`, `BUILDER_QA_FALSIFICATION.md`, plus any from the three research-agent output MDs in this drop dir. Deduplicate. Append the consolidated entry to the project-root `HYLLA_FEEDBACK.md`."

The aggregation chain is therefore:
- 9 per-droplet append files (3 droplets × 3 file types) × 1 `## Hylla Feedback` subsection per file (where applicable) = up to 9 per-droplet `## Hylla Feedback` instances.
- 3 deliverable MDs (`RESEARCH_HYLLA_INVENTORY.md`, `RESEARCH_VISION_DISTILLATION.md`, `RESEARCH_CONSUMER_CONTRACTS.md`) × 1 `## Hylla Feedback` subsection each = up to 3 more.
- Total source instances: up to 12 `## Hylla Feedback` subsections to aggregate at drop close.

**Failure scenario:** The CLOSEOUT.md template stub line 15 names only "`BUILDER_WORKLOG.md`, `BUILDER_QA_PROOF.md`, `BUILDER_QA_FALSIFICATION.md`" (singular, drop-shared filename) — not the per-droplet `BUILDER_WORKLOG_2.X.md` / `BUILDER_QA_*_2.X.md`. Orch reading the stub at drop close per `WORKFLOW.md` Phase 7 could literally aggregate from the template-stamped (empty) shared files, miss the per-droplet files that actually carry the misses, and append nothing to `HYLLA_FEEDBACK.md`. The 12 source instances silently drop on the floor.

PLAN.md `## Notes` (line 60) names the per-droplet append files explicitly but does not name the aggregation step. CLOSEOUT.md's stub instruction does not mention per-droplet variants. Neither file describes the rollup path that applies under DROP_2's CE1 mitigation.

**Why Round 1 didn't attack this:** Round 1's CE1 mitigation list contemplated per-droplet worklog files as option (b) — but only as a proposed mitigation, not as the chosen one. Round 2 made it the chosen mitigation and added the per-droplet `Paths` rows, but did not propagate the aggregation update into CLOSEOUT.md. The implication chain is subtle: per-droplet files exist → Hylla Feedback subsections live in per-droplet files → CLOSEOUT aggregation must walk per-droplet files, not the (empty) shared files. None of those steps is wrong individually; the chain isn't documented end-to-end.

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:35,43,51` — per-droplet append files declared.
- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:60` — `## Notes` CE1 mitigation; no aggregation update.
- `workflow/drops/DROP_2_HYLLA_SPEC/CLOSEOUT.md:15` — stub instruction names shared files only.
- `CLAUDE.md` § "Code Understanding Rules" rule 1 — per-droplet `## Hylla Feedback` recording requirement.
- `workflow/drops/WORKFLOW.md:219` — Phase 7 closeout aggregation step.

**Mitigation:**

(a) Add to PLAN.md `## Notes` (extending the CE1 mitigation paragraph): "Drop-end Hylla Feedback aggregation walks the per-droplet `BUILDER_WORKLOG_2.{1,2,3}.md`, `BUILDER_QA_PROOF_2.{1,2,3}.md`, `BUILDER_QA_FALSIFICATION_2.{1,2,3}.md`, AND the three research-agent output MDs (`RESEARCH_HYLLA_INVENTORY.md`, `RESEARCH_VISION_DISTILLATION.md`, `RESEARCH_CONSUMER_CONTRACTS.md`) — NOT the (empty) drop-shared template stubs. CLOSEOUT.md aggregation step must walk all 12 source files explicitly."

(b) Or: update CLOSEOUT.md's stub directive at line 15 to enumerate the per-droplet variants explicitly.

(c) Or: in the future-refinement-drop flagged at PLAN.md `## Notes` line 60, include a CLOSEOUT.md template update that reflects per-droplet aggregation under the per-droplet-append regime.

Recommend (a) — single-paragraph PLAN.md edit, in scope for DROP_2; CLOSEOUT.md stub revision can wait for the future-refinement drop.

Low severity because: the orch authoring CLOSEOUT.md at Phase 7 likely-but-not-certainly notices the per-droplet files exist and aggregates from them; the failure scenario requires orch to read CLOSEOUT.md literally and miss the per-droplet pattern. But the failure mode is real-and-silent (drops would fail to surface Hylla misses to the project-root aggregation), and DROP_2 is specifically the largest expected Hylla-MCP workout (per CLOSEOUT.md stub line 15) — silently losing those misses defeats the drop's secondary outcome (Hylla self-improvement signal).

(Other untouched-axis candidates considered and rejected: Inter-droplet output dependency — confirmed independent per PLAN.md line 22 and `_BLOCKERS.toml`; not a counterexample. Recovery semantics if 2.2 fails build-QA — confirmed `Blocked by: —` across all three; failure of one droplet's build-QA does not block another's progress per `WORKFLOW.md` Phase 5. Not promoted.)

---

## Hylla Feedback

None — Hylla was **not consulted** during this Round 2 plan-QA falsification because every verification target was non-Go markdown (PLAN.md, `_BLOCKERS.toml`, SKETCH.md, all four sketch-QA round files, both Round-1 plan-QA files, project-root PLAN.md, CLAUDE.md, WORKFLOW.md, BUILDER_WORKLOG.md and CLOSEOUT.md template stubs) — outside Hylla's indexing scope per project CLAUDE.md § "Code Understanding Rules" rule 3 ("Non-Go code: use Read, Grep, Glob, Bash directly. Hylla doesn't cover non-Go files."). Verification used `Read` for full-file content scans and direct cross-reference between Round 2 PLAN.md, Round 1 plan-QA outputs, the SKETCH-QA two-round chain, and the drop dir's template stubs. This is the expected zero-Hylla-query scenario for a plan-QA pass on a markdown-authoring drop, identical to Round 1 plan-QA + sketch-QA Rounds 1+2 footprints.

One ergonomic note (not a Hylla miss, but a process observation): I attempted to run `grep -niE` over PLAN.md to programmatically verify the §7.8 banned-pattern claim across PLAN.md content and was permission-blocked twice (the harness denies certain regex-bash invocations). I fell back to manually scanning the `Read` output for banned patterns line-by-line, which was sufficient (PLAN.md is one read-window). Same observation as the sketch-QA Round 2 falsification's process note — would benefit from a one-shot mage target or shell helper for §7.8 banned-pattern verification at drop close, rather than relying on ad-hoc QA-time bash.
