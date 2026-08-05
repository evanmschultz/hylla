# ARTICLES.md — what we publish, what must be true first

> Living index of every article/paper we intend to write about Hylla. Forward-looking only.
> **Posture (HYLLA.md §1 comms/metrics rigor):** only what we have DONE · reproducible method
> recorded for every published number · acknowledged gaps · no grand claims.
> An article is WRITABLE only when its "Preconditions" are all true. Nothing is drafted early.

## 0. The evidentiary bar — applies to EVERY entry below

Non-negotiable, and the reason article A0 ships first:

1. **Pre-register the method.** Write the protocol, the metric, and the falsification
   condition BEFORE the run. A metric chosen after seeing results is not a finding.
2. **State the control.** Every claim of the form "X helps" needs an arm without X. A result
   with no control arm is a demo, not evidence.
3. **Record method + data for every published number** (HYLLA.md §1). Corpus hash, model IDs,
   prompt body hash, seed, date, exact commands.
4. **Publish the negative result.** If the falsification condition fires, that IS the article.
   "More testing needed" is an acceptable conclusion; a silently dropped experiment is not.
5. **Name the confound.** GDD harness-drift caveat wherever agent behavior is measured.
6. **N is stated, always.** Anecdote is labeled anecdote.

**Count: 16 articles across 6 tracks.** 1 writable now, 3 gated on cascade dogfood,
5 gated on MVP code, 4 gated on G12/corpus, 3 gated on research runs.

---

## Track A — Posture (write FIRST)

### A0 · What we measured and what we didn't
**Status: WRITABLE NOW — preconditions none.**
**TLDR:** The evidentiary standard this project holds itself to, published before any result
so every later article is judged against a bar we set in advance rather than one we
retrofitted.
**Claim:** none. This is a methods statement.
**Why first:** it is the cheapest possible defense against the failure mode our own governance
forbids, and it makes every subsequent article's caveats read as discipline rather than
excuse-making.
**Test:** n/a. **Falsifier:** n/a.

---

## Track B — Cascade methodology

### B1 · Cascade: plan down, build up
**TLDR:** Recursive decomposition where planning flows top-down and building flows bottom-up;
QA pairs gate every level; atomic sizing is MEASURED (symbol count + LOC), never labelled.
**Claim:** measured-not-labelled sizing prevents the under-decomposition failure mode.
**Preconditions:** cascade run on ≥5 real Hylla units · a Rust-era progression table
comparable to the 2026-05-15 five-cascade table · per-cascade reactive-droplet overhead %.
**Test:** log for every droplet: planner's claimed symbol count, QA's re-derived count, final
actual count, and whether a re-split was forced. Compare reactive-droplet overhead between
label-trusted and count-verified arms.
**Falsifier:** if QA's re-derived count matches the planner's claim ≥95% of the time, the
enforcement is ceremony and the article says so.

### B2 · Asymmetric QA: proof and falsification are not two reviewers
**TLDR:** Two structurally different passes in separate contexts — "is the claim supported?"
vs "can the claim be false?" — find disjoint defect classes.
**Claim:** the falsification lane surfaces findings the proof lane structurally cannot.
**Preconditions:** N≥10 dispatches with per-lens finding attribution and a defect taxonomy.
**Test:** tag every finding by lane and class. Measure overlap. Seed anecdote already exists
(2026-08-04: Opus round 2 refuted round 1 AND found a false root cause it had passed over).
**Falsifier:** if >70% of findings are found by both lanes, one lane is redundant.

### B3 · Cross-family lensing: the same-family blind spot
**TLDR:** Same-model-family review has a measurable blind spot; a cross-family lens (Sol)
catches what same-family review misses.
**Claim:** cross-family review finds defects same-family review does not.
**Preconditions:** controlled comparison, NOT anecdote. Same units reviewed by (a) same-family
pair, (b) cross-family pair, blind to each other.
**Test:** three arms — Opus∥Opus, Opus∥Sol, Sol∥Sol — over identical dispatches. Count unique
defects per arm.
**Falsifier:** if Opus∥Opus finds the same defect set, the cross-family lens costs money for
nothing. **Highest hype risk in the whole list** — currently supported by one incident.

### B4 · Divergent agents: does deliberate perspective-shift beat cheap randomness?
**TLDR:** Agents tasked with producing deliberately orthogonal takes, whose output is then
reviewed convergently. Named `divergent` (Guilford), NOT "entropic" — the mechanism is aimed
orthogonality, not noise.
**Claim:** UNTESTED HYPOTHESIS. Article states it as such regardless of outcome.
**Preconditions:** four pre-registered arms, run before any claim is drafted.
**Test arms:** (1) baseline single normal agent · (2) N normal agents fused — isolates
multiplicity · (3) one normal agent at raised temperature — isolates cheap randomness ·
(4) divergent agent + convergent review — the hypothesis.
**Falsifier:** if arm 4 does not beat arms 2 AND 3, the finding is "divergence adds nothing
over multiplicity" and we publish that. NOT part of Hylla dev methodology — research track only.

---

## Track C — GDD (graph-driven development)

### C1 · Agents that edit through the graph, not through files
**TLDR:** Region-anchored edits via a two-phase dual-write coordinator, so the graph stays
true across edits instead of being re-derived after the fact.
**Preconditions:** GDD edit leg reachable for code (**currently blocked**) · G6/G9 ·
`hylla_gdd_commit` as sole commit surface.
**Test:** N edit sessions; measure graph-vs-disk divergence after each; count stranded working
rows recovered by the reconcile path.
**Falsifier:** any silent divergence between graph state and disk state.

### C2 · The anchor contract
**TLDR:** xxHash64 region anchors vs tree-sitter reparse — how you edit a file without
invalidating every downstream node.
**Preconditions:** G6/G9 · byte-identical anchor agreement with bage.
**Test:** mutation suite — edit inside/before/after/around an anchor; assert anchor survival or
typed fail-loud, never silent drift.
**Falsifier:** any anchor that resolves to the wrong region rather than failing loudly.

### C3 · Why agents should not use their own file tools
**TLDR:** The product goal — agents edit through Hylla's GDD tools, never built-in
Read/Edit/Write — and what that buys.
**Preconditions:** C1 · a real comparison of built-in-tools vs GDD-tools on the same task set.
**Test:** same units, two arms; measure graph staleness, incorrect-region edits, and recovery.
**Falsifier:** if GDD-tool edits are not measurably better, the constraint is overhead.

---

## Track D — The graph

### D1 · Bottom-up grounded summarization
**TLDR:** Ready-NOW per-node feed with a containment-scoped child-completeness gate beats
level-batched summarization; a parent is never summarized before its children exist.
**Preconditions:** G12 fresh dogfood · crash-recovery evidence (restart re-emits only
incomplete nodes).
**Test:** two arms — level-batched vs child-completeness-gated — on the same corpus. Measure
groundedness (does the summary cite only real children?) and token spend.
**Falsifier:** if level batching produces equally grounded summaries more cheaply.

### D2 · Concept mapping without slug matching
**TLDR:** Embeddings PREFILTER + LLM pairwise VERDICT over exact sense IDs — never slug
equality — with per-model thresholds rather than universal constants.
**Preconditions:** E7b-2B · E7c · E8 · **the concept-vs-community terminology ruling
(see Open Questions)**.
**Test:** labeled homonym/synonym pairs. Measure precision/recall of slug-match vs
prefilter+verdict. Report per-model threshold sensitivity.
**Falsifier:** if slug matching performs comparably on real corpora, the machinery is
unjustified.

### D3 · Real time-travel in a code graph
**TLDR:** Three-tier temporal model — Snapshot (ingest count) ≠ Version (release identity) ≠
git ordinal — with window-closing inside atomic apply.
**Preconditions:** Track V evidence · a worked query set spanning all three tiers.
**Test:** answer historical queries at N snapshots; verify against ground truth reconstructed
from git.
**Falsifier:** any query whose answer differs from git-derived ground truth.

### D4 · Graphify vs Hylla: an honest parity benchmark
**TLDR:** Side-by-side on identical queries over identical corpora.
**Preconditions:** a pre-registered query set · both tools indexed on the same commit ·
recorded conditions.
**Test:** fixed query set, both tools, blind scoring of answer correctness + latency + index
size.
**Falsifier / posture:** **do not write this until Hylla wins or ties on the stated axes — and
if it loses, say so.** Publishing only favorable comparisons is the exact failure this
project's posture forbids.

---

## Track E — Research & discovery

### E1 · The same methodology, a different oracle: cascade for literature
**TLDR:** The decomposition spine transfers from code to research unchanged; the LEAF ORACLE
does not. Code has a deterministic gate (`cargo xtask ci`), so cascade can skip droplet-level
LLM QA. Research has no compiler, so every leaf needs grounding verification and QA density
inverts.
**Claim:** decomposition generalizes; verification is domain-specific.
**Preconditions:** ≥1 real research cascade over a paper corpus.
**Test:** run the same cascade shape on a code goal and a literature goal; compare where
defects are caught and what the leaf gate had to become.
**Falsifier:** if research leaves are adequately gated by something deterministic after all.
**This is the strongest cross-domain article in the list.**

### E2 · Novel cross-domain connections in scientific papers
**TLDR:** Concept-group machinery applied to a paper corpus to surface connections a reader
would not have made.
**Preconditions:** paper corpus with source hashes + DOI/edition labels · **a pre-registered,
falsifiable definition of "novel"** · a baseline.
**Test:** blind expert rating of surfaced connections against three arms — (a) Hylla concept
groups, (b) plain embedding nearest-neighbor, (c) co-citation. "Novel" must be operationalized
BEFORE the run (e.g. "no co-citation in the corpus AND rated non-obvious by ≥2 of 3 raters").
**Falsifier:** if arm (b) produces equally-rated connections, the concept machinery adds
nothing. **Highest hype risk in the entire list** — without a fixed prior definition of
novelty this article is unpublishable, and we should not run it until that definition exists.

### E3 · Finding a real vulnerability by cross-surface JOIN
**TLDR:** Vulnerability as a JOIN across SARIF findings from independent scanners plus the
dependency graph — not re-detection.
**Preconditions:** SARIF JOIN landed · ≥1 real reproducible case in a real dependency.
**Test:** the JOIN surfaces something no single scanner reported; independently confirm it.
**Falsifier:** if every JOIN result was already reported by one scanner alone.
**Ethics:** responsible disclosure BEFORE publication, always.

---

## Track F — Agent infrastructure

### F1 · Lagom: authority as context minimality
**TLDR:** Minting a policy right IS the authority model — pin branch and snapshot bounds as
fixed tool args and the agent structurally cannot read or write outside them.
**Preconditions:** WF5C denial + canary evidence · pinned tool inventory.
**Test:** deterministic canary attempts every forbidden operation; assert zero successes and a
complete permitted-call stream.
**Falsifier:** any successful out-of-scope read or write.

### F2 · Universal agent isolation
**TLDR:** Every spawned agent gets its own dir, settings, and MCP config — no parent
inheritance — so isolation is structural rather than promised.
**Preconditions:** **a real-binary canary test.** Today the `--bare` guarantee rests on a
prose note from 2026-07-12 against CLI 2.1.207 while we run 2.1.221. That gap is itself worth
reporting.
**Test:** inject sentinel strings into every context source (user memory, project memory,
skills, hooks, output styles); assert absent from the spawned process's actual payload.
**Falsifier:** any sentinel that leaks.

### F3 · Auditing agents you don't trust
**TLDR:** Durable tool-call streams as ground truth — an agent's self-report is a claim to
check, never the audit source.
**Preconditions:** the audit recorder unit · NCA-2/3/4 server-boundary rows.
**Test:** seed agents that misreport; measure detection rate from the durable stream.
**Falsifier:** any misreport the audit cannot detect.
**Honest gap to publish:** built-in subagents are hook-capturable; headless and foreign-process
agents (codex) are convention-only — no hook can observe inside a non-Claude process.

### F4 · Measuring what a spawned agent actually costs
**TLDR:** `OTEL_LOG_RAW_API_BODIES` to capture real request payloads and attribute tokens to
memory vs tool schemas vs skill listing — measurement, not estimation.
**Preconditions:** capture harness · before/after on a real reduction.
**Test:** measure a spawned agent's true context bytes; verify a small model is not inheriting
orchestrator bloat.
**Falsifier:** n/a — this is instrumentation, and its value is that it makes F1/F2 checkable.

---

## Sequencing

1. **A0 now.** Sets the bar.
2. **B1–B3 as cascade dogfoods accumulate.** They are a byproduct of working, not extra work.
3. **F2, F4 next** — cheap, and they gate honest claims everywhere else.
4. **D1, D3 after G12.**
5. **C1–C3 after the GDD edit leg is reachable.**
6. **E1 once one research cascade has run** — likely the highest-impact article.
7. **D2, D4, E2, E3, F1, F3 last** — each blocked on substantial code.
8. **B4 whenever the four arms can be run.** Never before.

## Open questions blocking specific articles

- **⚠️ EVERY academic citation in this file and in SPEC §4.20 is UNVERIFIED TRAINING RECALL.**
  ISO 1087/704, W3C SKOS, WordNet, Formal Concept Analysis, Newman–Girvan, Louvain, Leiden,
  Infomap, Karrer–Newman, Peixoto, Fortunato–Barthélemy — none were looked up, none have a
  verified clause number, URL, or access date. They are research LEADS. **Verify every one
  against its primary source before publication.** A wrong ISO clause number is exactly the
  citation error §0's posture forbids.
- **Concept vs community — RESOLVED 2026-08-05, see SPEC §4.20.** They are different objects:
  communities are topology-only (computable from the adjacency matrix alone); Hylla's concept
  groups are semantically adjudicated and their members may share no edges. `concept` is KEPT;
  Hylla's misnamed `Community` type is RENAMED; the name `community` is RESERVED for genuine
  topological detection, which is now an MVP feature pending research (SPEC §4.20.3).
  **D2 unblocked once the rename lands.**
- **D4 is INVALID as currently framed.** Both Hylla and graphify expose `get_community` while
  computing different objects — that is a name collision, not parity. After the rename D4 must
  become TWO comparisons: Hylla concept groups vs graphify's semantic output, and (once §4.20
  ships) Hylla communities vs graphify's structural communities.
- **A new article is now possible: do topological communities and semantic concept groups
  cross-validate each other?** A concept whose members also form a community is differently
  evidenced than one whose members are topologically scattered. Potentially the most interesting
  result in the system. Blocked on §4.20 shipping. Needs a pre-registered agreement metric.
- **"Novel" must be operationalized before E2 runs.** No definition, no run.
- **B3 needs a real control arm.** One incident is not a finding.
