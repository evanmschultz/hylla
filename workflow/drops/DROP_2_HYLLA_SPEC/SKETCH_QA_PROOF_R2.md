# DROP_2 — Sketch QA Proof — Round 2

## Verdict

`pass-with-revisions`

Every Round 1 finding (F1–F8) and every Round 1 counterexample (C1–C9) is meaningfully mitigated in draft 2 — no paper-overs, no rename-only patches. The five `v1` leaks are all gone; the lykta classification is fixed (out of skip-list, into priority chain, with Phase 1 / Phase 2 distinction landing cleanly across §3.4 / §5.3); §6 / §6.3 / §8.3 are now internally consistent on orch-direct authoring; §7.3 / §7.4 / §7.5 acceptance criteria all carry sub-field sentinel checks instead of name-only greps; §7.8 anti-successor grep is split into banned-pattern + allow-list audit; the §3.3 ls snapshot is now literal and includes `NEXT.md` / `github-org-followups.md` / `license-server.md` / `renovate-setup.md`; Agent B's brief now lists 7 named axes; Agent C is `go-research-agent` with cross-agent consistency rationale.

Five new issues introduced in draft 2 — one medium-severity (§7.4 allowed-section list is too narrow for the broadened 7-axis brief), four low/cosmetic. None block planner spawn; all are addressable in a small revision pass.

---

## Part A — Round 1 mitigation verification

### Round 1 Proof Findings (F1–F8)

- **F1 (5 v1 leaks at lines 41/52/54/106/165): `mitigated`.** Spot-checked draft 2 for each Round 1 leak location. Old L41 ("Sketch v1 covering...") → new L41 reads "Sketch covering Drops 1–5 of the MCP arc" (clean). Old L52 ("v1 TUI") → new L54 reads "current Phase 1 TUI surface (must keep working)" — `v1` gone, replaced with the architecturally-correct Phase 1/2 framing. Old L54 ("v1 consumers") → new L56 reads "load-bearing current-tree consumers" (clean). Old L106 ("v1 consumers") → new L129 reads "load-bearing current-tree consumers" (clean). Old L165 ("**Hylla v1 inventory**") → new L191 reads "**Current-tree Hylla inventory**" (clean). All five Round 1 leak sites match the doctrine-approved alternatives from `feedback_no_v2_naming.md`.
- **F2 (Agent C type deviation `general-purpose`): `mitigated`.** Draft 2 §5.3 line 120 names `go-research-agent` for Agent C with explicit rationale: "consistent with A and B; Read covers any-language file; Hylla MCP useful for `ta` and `tillsyn` Go-indexed siblings." The §5 closing rationale block (lines 135–138) reaffirms cross-agent consistency. `go-research-agent` exists (`~/.claude/agents/go-research-agent.md`, verified by `ls`). No deviation traded for another — the project agent table is honored.
- **F3 (synthesis ownership: orch-direct vs BUILDER_WORKLOG inconsistency): `mitigated`.** §6 line 142 commits to "orch-direct authoring (orch-direct, decided sketch-QA Round 1)." §6.3 line 150 reads "Orch records cited sources in `CLOSEOUT.md` § 'Sources Synthesized' at drop close. **No `BUILDER_WORKLOG.md` entries for synthesis** — orch-direct authoring; the markdown drop has no real 'build.'" §8.3 line 180 reads "Synthesis authoring agent: DECIDED. Orch-direct authoring (not a builder droplet). Decided sketch-QA Round 1." All three sections internally consistent — no `BUILDER_WORKLOG.md` reference contradicting orch-direct. Round 1 Option A landed.
- **F4 (§7.4 fuzzy "load-bearing"): `mitigated`.** §7.4 line 163 now reads: "Every section heading in Agent B's `RESEARCH_VISION_DISTILLATION.md` (one heading per design axis named in §5.2(a)–(g) plus any 'additional axes found') has a matching cite in `SPEC.md` §1 / §4 / §9 / §11. Verifiable: grep heading strings in both files. Agent B's brief puts the load-bearing judgment on Agent B (it picks which axes to surface as headings); §7.4 mechanically verifies SPEC coverage of those headings." Round 1 Recommendation (b) landed — the load-bearing judgment moves to Agent B's brief, §7.4 mechanically verifies coverage. (See Part B New Issue 1 for an introduced narrowness issue with the §1/§4/§9/§11 allowed-sections list.)
- **F5 (drop sizing 800-1500 lines): `mitigated`.** §6 line 142 explicitly drops the droplet framing: "Per dev decision during sketch-QA Round 1: orch-direct authoring, not framed as a builder droplet. Markdown drops have no compile-unit pressure; the cascade's droplet sizing rule was framed for code work." §6.3 line 150 confirms ("the markdown drop has no real 'build.'"). The §9.4 sizing risk (line 194) is preserved with mitigation routed through §7 acceptance + build-QA fresh-context attack — the underlying coherence-of-large-author-pass concern is addressed via the QA gate, not by ignoring it. The droplet-sizing rule (`AGENT_CASCADE_DESIGN.md §2.1`/§5.3) genuinely doesn't apply to this work; Round 1 Recommendation (a) landed.
- **F6 (FE order tension): `mitigated`.** §1.5 line 21 captures both framings explicitly: "Build-order sequencing per dev: Swift app first (`stil-swift`), bubbletea TUI second (`lykta`-styled per `hylla-architecture.md §1.1`), solid/astro electron + web third. Architectural identity per `hylla-architecture.md §1.1` and `hylla-project.md:146`: Electron is the primary UI for non-developer reach; Swift / TUI are platform-specific frontends. SPEC §8 captures both framings." §5.3(3) line 124 reaffirms the dual framing. §8.8 line 185 marks "FE consumer order: DECIDED." This is a coherent both-and resolution, not paper-over: build sequence and architectural identity are different axes that can hold different orderings simultaneously. (See Part B New Issue 5 for a minor cite-precision niggle on the `hylla-architecture.md §1.1` reference.)
- **F7 (capability tier → capability rename): `mitigated`.** §3.2 line 41 reads "five orthogonal axes (transport / tool list / scope binding / capability / shadow)" — `tier` removed. §4.5 line 76 reads "the five orthogonal axes (transport / tool list / scope binding / capability / shadow)" — `tier` removed. Spot-checked the rest of the SKETCH for residual "capability tier" — none remain (the §4.2.2 / §4.2.6 / §4.7 / §5.1 / §5.3 / §7 / §8 references all use "capability classification" or "capability" alone). Trivial one-word rename landed correctly.
- **F8 (lykta-project.md duplicate): `mitigated`.** §3.3 line 51 lists each per-consumer planning file exactly once: `stil-project.md`, `lykta-project.md`, `ro-project.md`, `tillsyn-project.md`, `ro-email-project.md`, `stil-mobile-chrome.md`. Single mention of `lykta-project.md`. Trivial fix landed.

### Round 1 Falsification Counterexamples (C1–C9)

- **C1 (Agent B incomplete + 0-major-forever): `mitigated`.** Sub-failure (a) missing files: §3.3 lines 46–50 add `NEXT.md` (20k), `github-org-followups.md` (12k), `license-server.md` (21k), `renovate-setup.md` (4.5k) — all four C1-flagged misses now enumerated. Sub-failure (b) duplicate `lykta-project.md`: removed (see F8). Sub-failure (c) vision content gap: §5.2 lines 108–116 list 7 explicit named axes (a)–(g): cross-artifact graph, three-tier model, cross-repo dependency DAG, versioning invariants, per-ecosystem workspace linking + cross-ecosystem propagation, cloud + auth, Phase 1 vs Phase 2 split. Plus an "additional axes found" instruction. Sub-failure (d) §4.1 invariants missing 0-major-forever: §4.1 line 65 now includes `"0.x.y forever" semver` as a falsifiable design constraint. (Note: the §3.3 ls snapshot misses `README.md` — see Part B New Issue 2; minor friction since the "if Agent B finds a planning doc not on this list, surface it" instruction handles it.)
- **C2 (lykta misclassification): `mitigated`.** §5.3 line 129 explicitly removes lykta from the skip-list with rationale: "(`lykta` removed from skip-list — it's part of the priority chain at (2) per `hylla-architecture.md §1.1`.)" §5.3(2) line 123 places lykta in the priority chain alongside the current Hylla TUI surface. §3.4 line 53 places lykta in "Primary read." §3.4 line 54 distinguishes "current Phase 1 TUI surface (must keep working)" from "Phase 2 redesigned TUI uses lykta styling per `hylla-architecture.md §2`" — both move-out-of-skip-list AND Phase 1/Phase 2 distinction landed. Cross-checked against `hylla-architecture.md §1.1` line 24 (`lykta` consumed by Tillsyn TUI and (future) Hylla TUI) and §2.2 line 61 (Tillsyn TUI gets lykta styling pass) — draft 2 framing is consistent with both.
- **C3 (§7.8 grep shallow): `mitigated`.** §7.8 line 168 splits acceptance into (a) banned-pattern grep and (b) allow-list audit. Banned patterns now include: `[Vv]2`, `[Vv]\.2`, `[Vv]_2`, `version 2`, `Hylla 2`, `next-gen Hylla`, `second iteration`, `successor`, `Hylla successor`, `[0-9]+\.[0-9]+\.[0-9]+ rebuild`. Case-insensitive (`grep -iE`). Allow-list per §7.8(b) covers planning-doc verbatim quotes, sketch-QA file body that names the forbidden phrases as a rule statement, and `hylla-architecture.md §6.3` "0.x.y forever" semver context. C3's specific slip patterns (uppercase, version 2, second iteration, Hylla 2, next-gen Hylla, successor) are all in the banned list. C3's "0.2.0/1.0.0/0.x.y" concern is handled by the allow-list. (Minor gap: hyphenated `[Vv]-2` not in the banned-pattern list — see Part B New Issue 3.)
- **C4 (§7.3 name-grep gameable): `mitigated`.** §7.3 line 162 now reads: "Every external surface from Agent A's `RESEARCH_HYLLA_INVENTORY.md` appears in `SPEC.md` §2 with at least: (a) name, (b) current-behavior input/output contract, (c) capability classification (read / mutation / ingest), (d) scope-binding behavior. Verifiable: per-surface sentinel check that each surface name in `RESEARCH_HYLLA_INVENTORY.md` has a `SPEC.md §2` entry containing all four sub-fields." The four sub-fields C4 demanded (name + I/O + capability + scope-binding) are all present. The same sub-field strengthening pattern propagates to §7.5 for consumer contracts.
- **C5 (§4 IS methodology): `mitigated`.** §1.6 line 22 reframes: "Formal methodology research + CLAUDE.md / WORKFLOW.md edits for spec-driven dev are **deferred** per dev decision during scoping. The §4 outline below is an **interim spec shape** — orchestrator-authored numbered-section format chosen to be content-equivalent across plausible methodologies (GitHub Spec Kit, RFC 7322 / IETF spec style, OpenAPI-for-MCP). Each section is content-tagged so retro-formatting is mechanical when the dev later runs the methodology drop." §4 line 63 reaffirms ("Per §1.6, this outline is an *interim* shape chosen to be content-equivalent across plausible methodologies — retro-formatting is mechanical."). §7.2 line 162 softens to "the 12 content domains per §4 (mission + invariants → references). Domain-level coverage matches; ordering is the planner's call" — section ORDER no longer locked, only domain coverage. §11 References (line 240) lists the candidate methodologies considered. Round 1 Mitigation 1 + 3 landed; the §1.6 acknowledgment + interim-shape framing genuinely closes the methodology-commitment criticism.
- **C6 (Agent A non-Go families): `mitigated`.** §5.1 lines 95–103 broaden the Agent A brief into 7 explicit per-family bullets (a)–(g): CLI subcommands + flag wiring, MCP tools (`mcp_tools.go registerTools`), TUI screens (`internal/cli/tui/` — correct path), `internal/ports/*` interfaces, public service entrypoints, error contracts (with explicit grep guidance for `errors.New` / `fmt.Errorf` / `*Error` struct types in public APIs), mage targets (with `dgraph:*` family called out as its own CLI-as-mage-target surface). All three C6 sub-failures (magefile + dgraph family, TUI path glob, error sentinels grep) addressed. §5.1 also includes prioritization guidance for size-driven decomposition (line 106: prioritize CLI / MCP / ports / mage over TUI / errors).
- **C7 (Agent B tools): `mitigated`.** §5.2 line 117 lists tools as "Read + Grep + Bash + Context7 + WebFetch (for verifying external standards referenced — tree-sitter spec, MCP spec, dgraph schema, gomobile bind, OpenAlex / arXiv / PubMed Central APIs)." Plus §5.2 scope guardrail line 119: "If a planning doc references an external standard, verify via Context7 / WebFetch before treating it as a load-bearing constraint; capture the citation." Both Context7 and WebFetch added per Round 1 mitigation; instruction to verify external-standard cites included.
- **C8 (sizing — same as F5): `mitigated`.** See F5. Droplet framing dropped; sizing rules don't apply to orch-direct markdown synthesis. §9.4 retains the size risk (line 194) with mitigation routed through §7 acceptance sub-field checks + build-QA fresh-context attack — large-author-pass coherence concern addressed at the QA gate.
- **C9 (orch-direct loses fresh-context): `partial — dev-accepted`.** §6.4 line 151 explicitly routes fresh-context to QA: "Each agent reads SPEC.md cold (no chat history) — that is the fresh-context attack the cascade earns." §9.8 line 198 acknowledges the trade-off and offers a reverse-path: "If dev later prefers builder-spawn for synthesis, reverse §6 in a future drop revision." The mitigation is real (cold-read QA does happen) but does not fully address C9's deeper concern that orch's internalized assumptions during authoring won't surface as explicit prose for the QA agents to attack — the QA agents reading SPEC.md cold can attack what's THERE; they cannot attack what's MISSING because the orch reflexively excluded it. However, the dev decided orch-direct in Round 1 (per §6 / §8.3 / Round 1 closeout); Round 2 honors that decision and adds the cold-read QA mitigation. Recording as `partial` to reflect the genuine residual exposure, not as `not addressed` because the decision is dev-accepted with explicit reversal path documented.

### Mitigation Status Summary

- `mitigated`: F1, F2, F3, F4, F5, F6, F7, F8, C1, C2, C3, C4, C5, C6, C7, C8 — 16 of 17.
- `partial — dev-accepted`: C9 — 1 of 17.
- `not addressed`: 0.
- `paper-over`: 0.

---

## Part B — New issues in draft 2

Five new issues introduced by draft 2's revisions. One medium-severity (`§7.4 narrowness`); four low/cosmetic.

### New Issue 1: §7.4 allowed-section list is too narrow for the broadened 7-axis Agent B brief

**Severity:** medium

**Summary:** §7.4 line 163 reads: "Every section heading in Agent B's `RESEARCH_VISION_DISTILLATION.md` ... has a matching cite in `SPEC.md` §1 (invariants) / §4 (cross-artifact graph) / §9 (cloud + auth) / §11 (deferred)."

The §5.2 brief now mandates 7 explicit axes (a)–(g):
- (a) cross-artifact graph + concept/category-edge model → SPEC §4 ✓ allowed
- (b) three-tier model (platform / tooling / product) → could land in SPEC §1 (invariants) or §4 (cross-artifact graph). Plausibly both. Within allowed set ✓
- (c) cross-repo dependency DAG → could land in SPEC §1, §4, or §10 (migration). §10 NOT in §7.4 allowed set.
- (d) "0.x.y forever" versioning invariant → SPEC §1 ✓ allowed
- (e) per-ecosystem workspace linking + cross-ecosystem propagation → most natural fit is SPEC §10 (migration) or §11 (deferred). §10 NOT in §7.4 allowed set.
- (f) cloud + auth → SPEC §9 ✓ allowed
- (g) Phase 1 vs Phase 2 product split → most natural fit is SPEC §10 (migration). §10 NOT in §7.4 allowed set.

If Agent B writes headings for axes (c), (e), (g) and orch (correctly) lands them in SPEC §10 (migration path) instead of §1 / §4 / §9 / §11, the §7.4 grep across §1/§4/§9/§11 misses them and acceptance fails on a SPEC that actually addresses the axis correctly. This is a false-failure mode — strictly worse than the Round 1 fuzzy "load-bearing" because it produces incorrect mechanical verdicts.

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:163` — §7.4 acceptance with §1/§4/§9/§11 allowed list.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:108-116` — §5.2 7-axis brief.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:74` — §4.3 / SPEC §3 (Functional invariants — rebuild target) — natural home for axis (b) three-tier and possibly (c) DAG.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:84` — §4.10 / SPEC §10 (Migration path) — natural home for axis (e) workspace linking and axis (g) Phase 1 / Phase 2.

**Recommendation:** Broaden §7.4's allowed-section list to match the axis set. Either:

(a) Expand the allowed list explicitly: "matching cite in `SPEC.md` §1 (invariants) / §3 (functional invariants — rebuild) / §4 (cross-artifact graph) / §9 (cloud + auth) / §10 (migration path) / §11 (deferred)." Covers all 7 axes' likely homes.
(b) Drop the per-section allowed list entirely: "matching cite anywhere in `SPEC.md` body." The strength of §7.4 is the heading-grep mechanical check; constraining to specific sections adds little once Agent B chooses the heading wording.
(c) Hybrid: "matching cite in `SPEC.md` §1 / §3 / §4 / §9 / §10 / §11. Vision axes that don't fit cleanly into one of these get a one-line entry in `SPEC.md §11` (deferred / out-of-scope) with rationale, so every axis lands somewhere."

Recommend (a) — minimum change, preserves the audit-friendly per-section structure.

---

### New Issue 2: §3.3 ls snapshot omits `README.md`

**Severity:** low

**Summary:** §3.3 lines 42–51 enumerate planning-dir contents as "literal `ls` snapshot" but actual `ls` of `/Users/evanschultz/Documents/Code/hylla/hylla-planning/` includes `README.md` (3.9k) which is NOT in the SKETCH list. Other 16 markdown files are present. The snapshot's own caveat — "if Agent B finds a planning doc not on this list, surface it" — handles the friction (Agent B will surface README.md), so this is not a correctness failure. But it slightly betrays the "literal" claim.

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:42-51` — §3.3 ls snapshot.
- `ls /Users/evanschultz/Documents/Code/hylla/hylla-planning/` — confirms `README.md` (3.9k) plus 16 other md files matching the snapshot.

**Recommendation:** Add `README.md` to §3.3 with a one-line tag (e.g. "`README.md` — orientation index for `hylla-planning/`; skim only"). Trivial.

---

### New Issue 3: §7.8 banned-pattern list missing hyphenated `[Vv]-2` variant

**Severity:** low

**Summary:** §7.8 line 168 banned-pattern list includes `[Vv]2`, `[Vv]\.2`, `[Vv]_2` but NOT `[Vv]-2`. Realistic slip patterns C3 flagged covered "v_2 / v.2 / v-2"; draft 2 added `_2` and `\.2` but missed `-2`. An author writing "v-2" or "V-2" would slip past the banned-pattern grep.

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:168` — §7.8(a) banned-pattern grep list.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH_QA_FALSIFICATION.md:84` — Round 1 C3 slip patterns including `v-2`.

**Recommendation:** Append `[Vv]-2` to §7.8(a) banned-pattern list. Trivial one-token fix.

---

### New Issue 4: §3.4 sibling-repo skip-list conflates `stil-mobile-chrome.md` (planning doc) with a sibling repo

**Severity:** low

**Summary:** §3.4 line 56 reads "Skim only unless planning docs flag as load-bearing current-tree consumers — `ro-vim`, `laslig`, `research`, `stil-mobile-chrome`." This is under §3.4 "Sibling repos at `/Users/evanschultz/Documents/Code/hylla/`" — but `stil-mobile-chrome` is NOT a sibling repo. `ls /Users/evanschultz/Documents/Code/hylla/` shows directories: `autent`, `blick`, `hylla`, `hylla-planning`, `laslig`, `license-server`, `lykta`, `ro-vim`, `research`, `ro`, `stil`, `stil-solid`, `stil-swift`, `ta`, `tillsyn`, `valv` — no `stil-mobile-chrome`. The name `stil-mobile-chrome` exists only as a planning doc (`hylla-planning/stil-mobile-chrome.md`, properly listed in §3.3). The §3.4 line 56 entry is a category error — putting a planning-doc subject into the sibling-repo skim list.

This was present in draft 1 (Round 1 F8 noted the planning-doc existence but didn't catch the §3.4 conflation), so technically a carry-over miss rather than a draft-2-introduced regression. Logging here under Part B because Round 2's verification surface includes it explicitly.

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:52-56` — §3.4 sibling-repo enumeration with skip-list.
- `ls /Users/evanschultz/Documents/Code/hylla/` — no `stil-mobile-chrome` directory.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:51` — `stil-mobile-chrome.md` correctly listed under §3.3 planning-docs enumeration.

**Recommendation:** Remove `stil-mobile-chrome` from §3.4 line 56 sibling-repo skip-list. The planning doc is already covered by §3.3; Agent B reads it; Agent C has no sibling repo by that name to skim. Trivial.

---

### New Issue 5: §1.5 cite for "lykta-styled" is mildly imprecise

**Severity:** low

**Summary:** §1.5 line 21 reads "bubbletea TUI second (`lykta`-styled per `hylla-architecture.md §1.1`)." The cited §1.1 of `hylla-architecture.md` describes lykta as "Go TUI adapter for stil. Consumed by Tillsyn TUI and (future) Hylla TUI" — which establishes that lykta IS the TUI styling adapter, but does not directly say "lykta-styled" Hylla TUI. The "lykta-styled Tillsyn TUI" framing belongs to `hylla-architecture.md §2.2` line 61: "Tillsyn TUI gets lykta styling pass" (Phase 2). For the Hylla TUI specifically, §1.1 says "(future) Hylla TUI" — the styling-pass timing is not established explicitly in §1.1.

So citing §1.1 alone for "lykta-styled" elides the §2.2 Phase 2 timing. Strictly, the cite should be `hylla-architecture.md §1.1` (lykta as the adapter) + `§2.2` (styling pass timing).

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:21` — §1.5 single-cite to §1.1.
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md:24` — §1.1 lykta as TUI adapter.
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md:55-61` — §2 Phase 1 / Phase 2 split, with line 61 "Tillsyn TUI gets `lykta` styling pass."
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:54` — §3.4 line 54 ALREADY cites §2 for the Phase 2 framing — the precision exists elsewhere in the SKETCH.

**Recommendation:** Either (a) extend §1.5's cite to "`hylla-architecture.md §1.1` + §2.2"; or (b) drop the cite from §1.5 since §3.4 / §5.3 already capture the Phase 1 / Phase 2 framing precisely. Cosmetic.

---

### Banned-phrase consistency check (line 9 vs §7.8)

Not a numbered new issue but worth flagging in passing: SKETCH line 9 lists banned phrases as "v2", "version 2", "next-gen Hylla", "Hylla 2", "second iteration", "successor" (6 phrases). §7.8(a) line 168 banned-pattern list includes "Hylla successor" as a 7th phrase. Line 9 is mildly out of sync with §7.8 authoritative list. Trivial — append "Hylla successor" to line 9 for parity with §7.8. Not a separate issue per Part B because it's prose-vs-grep-list parity, not a substantive disagreement.

---

## Hylla Feedback

None — Hylla answered everything needed. (More precisely: Hylla was **not consulted** during this Round 2 proof review because the verification targets — markdown SKETCH content, filesystem path existence, planning-doc text, agent definition file existence — are entirely non-Go and outside Hylla's indexing scope per project CLAUDE.md § "Code Understanding Rules" rule 3 — "Non-Go code: use Read, Grep, Glob, Bash directly." Verification used `Read` for full-file content scans, `Bash ls` for filesystem state, and direct cross-reference between draft 2 and Round 1 QA outputs. This is the expected zero-Hylla-query scenario for a sketch QA pass on a markdown-authoring drop, identical to Round 1's Hylla Feedback footprint.)
