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

**Count: 21 articles across 6 tracks** (verified `grep -cE '^### [A-F][0-9]+ ·'` = 21 —
a prior line claimed 17, then 20 after F5 landed — BOTH byte-false. RE-RUN the grep; do not trust
the recorded number. Note the failure mode: this line already carried a self-verifying command and
was still wrong, because F5 was inserted and `:25` was updated while this count was not.)
**1 writable now: A0.** F5 is placed next to F2 because they share a canary, not in numeric order.
Everything else is gated — see each entry's Preconditions, and Sequencing below.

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

### B5 · The instruments lie: false-green and false-red in agent verification
**TLDR:** Every verification instrument in this project has, at least once, returned a CONFIDENT
WRONG reading — not an error, a plausible answer that happened to be false. The interesting claim is
not "bugs exist"; it is that **the standard verification moves an agent reaches for are exactly the
ones with silent failure modes**, and that the surviving defence is reading the instrument's OWN
declared result rather than a proxy for it.
**Claim:** in agent-driven development, verification instruments fail SILENTLY and ASYMMETRICALLY —
false-green is far more common than false-red, because the cheap check is usually the one that
short-circuits.
**Preconditions:** every instance below is MEASURED and reproducible from this repo's history. No
instance may be included on recollection. The article must state how many verification steps ran in
total, not only the ones that misfired — otherwise it is survivorship bias dressed as a finding.
**The measured instances (2026-08-08 unless noted):**
1. **Shell exit code vs. declared result.** The pre-push gate piped to `tail`; the harness reported
   **exit 0** while the gate's own output said `GATE_RESULT: FAIL`. An earlier recipe version ended
   `|| echo "PARTITION $N FAILED"`, swallowing a real partition failure AND a `cargo xtask coverage`
   exit-100 while still returning 0. **Defence: read the instrument's declared verdict line, never the
   pipeline's status.**
2. **`count(*)` on a vector-indexed table.** Via external `sqlite3`,
   `SELECT COUNT(*) FROM node_embeddings` is **ANALYZE-state-dependent**: on the same populated rows
   it returns 0 before `ANALYZE` and the correct count after `ANALYZE; PRAGMA optimize;`, with an
   identical `EXPLAIN QUERY PLAN`. The engine then in use was libsql, since replaced by stock SQLite
   (DL-363); its `libsql_vector_idx(embedding)` EXPRESSION index had an empty
   b-tree by design and the planner could pick it as a covering index. So the reading is not reliably
   zero and not reliably right — it is **unpredictable**, which is the reason to ban it rather than
   to memorize a wrong value. `count(node_id)` reads correctly. This produced a near-published "embeddings failed" conclusion when embeddings were
   working — and the same query sat in PRODUCTION code (`vector.rs`) guarding an early
   `return Ok(Vec::new())`, i.e. one planner change away from silently disabling all vector search.
3. **Per-crate green is not workspace green.** A builder ran `cargo check`, `nextest`, and `clippy`
   scoped to its crate — all green — and shipped a `std::env::var` call outside the sole env-reader
   crate, which only the workspace-level `cargo xtask env-guard` detects.
4. **A test that cannot fail.** A secret-leak guard destructured `env: _` and asserted only on COLUMN
   NAMES, so a real credential written to disk kept it green. Separately, a proposed replacement was
   `blocked_by` the fix itself, meaning it could never be observed red.
5. **Doc-as-instrument.** The active resume document asserted CI was RED (stale by days, since fixed
   and green), contradicted itself about whether a guard had shipped, and cited a diagnostic string
   (`prompt-unregistered`) that **does not exist anywhere in the codebase**.
6. **Second-hand reasoning.** An academic framing (Formal Concept Analysis) was proposed for a data
   structure the author had never opened, on the strength of one agent's one-line summary. It was
   withdrawn — the formalism required a lattice derivation the system does not perform.
7. **A gate that lied RED (DL-166) — FIXED; this is a historical instance.** The live embed test in
   `crates/hylla-llm/src/guard.rs` gated on `OPENAI_API_KEY` being merely SET, hardcoded
   `api.openai.com`, and `.expect`ed the response — so ANY transport blip became a product-failure
   verdict. **The fix shipped:** `:600` reads the env, `:606-607` accept a
   `HYLLA_EMBED_GUARD_LIVE_URL` override so the host is no longer hardcoded, and `:622-642` is an
   exhaustive `match` whose `Err(Transport | Timeout)` arm prints `SKIP` and returns instead of
   asserting, with a `// DL-166` why-comment at `:624-625`. It fired during the DL-167
   disk-exhaustion window and reported a defect in a healthy tree; CI stayed green only because CI
   has no key and never reaches the assertion. This is the mirror of false-green and is not milder:
   a false green hides one defect, whereas a false red teaches the process to discount a red gate,
   disarming every subsequent true red — and it makes local and hosted CI disagree about the same
   commit, so neither is authoritative.
8. **The instrument-reader lies too — and the article must indict its own author.** Diagnosing #7,
   the orchestrator wrote a ruling attributing the red to absent OpenAI egress, reasoning from the
   documented OpenRouter canonical route. A builder refuted it with one `curl`: **HTTP 401, reached**,
   and the test passing live in 2.66 s. The symptom was real, the mechanism invented — a plausible
   causal story assembled from true facts and never probed. **This is the same failure as #6, one
   level up:** #6 was reasoning about code nobody had opened, #8 is reasoning about a network nobody
   had pinged. The defence is identical and cheap — issue the one command that could refute you
   BEFORE writing the finding down. A false diagnosis in a ruling is worse than a false test result,
   because rulings are read later and acted on WITHOUT re-derivation.
9. **The scope of a gate is invisible from inside it (DL-168).** A commit landed that left the tree
   RED, and every gate passed. `app/src-tauri` is EXCLUDED from the cargo workspace, so **no
   `--workspace` invocation, at any feature setting, ever compiles it.** Hours earlier this same
   session had hardened the criterion from `--all-targets` to `--all-features` after a
   `required-features`-gated crate slipped through — a real fix that does nothing here. Builder and
   proof twin both ran exactly the specified commands and reported honestly: **the criterion was
   blind, the reviewers were not.** The ladder, each rung learned separately: per-crate green ⊄
   workspace green ⊄ **repo** green. **A verification instrument's blind spot is not visible in its
   output** — a green from a command that never compiled the broken file is indistinguishable from a
   green from one that did. The only defence is enumerating what a gate does NOT cover, in writing,
   next to the gate.
**Test:** classify every verification step in a bounded window as true-green / false-green /
true-red / false-red, with the ground truth established independently. Report the base rate.
**Falsifier:** if false readings are rare relative to total verification steps, this is anecdote, not
a finding — publish the base rate either way. **Second falsifier:** if the same misfires occur at the
same rate in human-driven development, the "agent" framing is wrong and the finding is simply about
verification instruments.
**Honest scope:** several instances were caught by an adversarial cross-family pass rather than by
process, so this entry partially depends on B3, whose own evidence base is thin. Do not present the
two as independent confirmations of each other.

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
**Preconditions:** WF5C allowlist shipped as the **default profile DEFINITION** (never
"non-overridable" — DL-157 forbids compiled-in policy; HYLLA.md §1 stamps DL-156's floor
⛔ DO-NOT-BUILD pending re-ruling), ENFORCED with fail-loud when the declaration cannot be honoured
+ sealed server-side MCP projection + canary evidence · pinned tool inventory.
**BLOCKING PRECONDITION: `hylla-harness` must be reached by ≥1 production entry point.** It has
ZERO today, so every claim in this article is currently unfalsifiable and it CANNOT be written as
described. (DL-156: "denial" was the pre-2026-08-07 framing; a denylist is not a capability
boundary — measured bypass.)
**Test:** deterministic canary attempts every forbidden operation; assert zero successes and a
complete permitted-call stream.
**Falsifier:** any successful out-of-scope read or write.

### F2 · Isolation as a shipped default workflow — and proving it holds
**TLDR:** Our default profile gives each spawned agent its own dir, settings, and MCP config, and
Hylla ENFORCES that declaration and fails loud when it cannot. Users may run agents wherever they
choose — isolation is a shipped, tested default, NOT policy Hylla imposes (DL-157).
**BLOCKING PRECONDITION, same as F1:** no production ENTRY POINT reaches `hylla-harness` — its only caller, `hylla-runtime`, itself has zero reverse dependencies, and neither crate is linked by any binary, so
"isolation holds" is unfalsifiable today. The earlier title ("Universal") and TLDR ("structural
rather than promised") both overclaimed and are retired.
**Preconditions:** **a real-binary canary test.** UPDATED 2026-08-07: the prose note this
previously rested on (2026-07-12, CLI 2.1.207) is now doubly stale — we run **2.1.226**, and
`--bare` has been REMOVED from our default claude profile because it forces API-key auth
(see F5). The canary is therefore MORE necessary, not less: whatever replaces `--bare`'s
suppression must be proven, not assumed.
**Test:** inject sentinel strings into every context source (user memory, project memory,
skills, hooks, output styles); assert absent from the spawned process's actual payload.
**Falsifier:** any sentinel that leaks.

### F5 · The config-isolation surface, and where it fails SILENTLY
**TLDR:** A harness-of-harnesses must give every agent its own instructions, tools, and MCP set
without dictating the user's auth, cwd, or flags. Most of that is now achievable by flag — but
the remaining gaps fail *silently*, which is the actual hazard for anything launching agents
programmatically.

**Status: NOT WRITABLE YET.** An earlier draft of this entry called itself "writable now"; an
adversarial pass returned BLOCKING and refuted three of its central claims. Preliminary evidence
exists (2026-08-07, CLI **2.1.223**, macOS, three lenses) but the entry is gated on: the F2 canary ·
**N stated separately for EVERY arm** · retained commands/output/controls as durable artifacts ·
second-version replication. Several arms are N=1 and one (`Monitor`) is N≥2.

> **This entry's own history is the strongest argument for its evidentiary bar, and belongs IN the
> article.** The first draft asserted that filesystem confinement did not exist, that
> arbitrary-filename memory imports did not exist, and that no code depended on deny-framing.
> **All three were false and were caught by an independent lens before publication.** The recurring
> error shape was *asserting capability-ABSENCE from insufficient probing* — specifically, grepping
> `--help` for a CLI that deliberately hides real flags from it. Any article claiming a vendor gap
> must survive that failure mode; ours did not, twice, until an adversarial pass forced it to.

**What is POSSIBLE — publish this first, so the gap section is not mistaken for whining:**
- Settings: `--settings <file>` + `--setting-sources`. Empty-string form suppresses all scopes
  (**empirically verified, NOT documented** — flag that).
- MCP: `--mcp-config` + `--strict-mcp-config` pins the set (project `.mcp.json` exclusion
  directly observed; **user-scope exclusion is doc-only, UNVERIFIED**).
- Tools: `--tools` yields an exact allowlist.
- Instructions: `--append-system-prompt-file <abs path>` — true arbitrary path, arbitrary
  filename, **fails loud** on a missing file.
- Memory layer: `CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD=1` + `--add-dir <abs dir>`.
- Skills: `--plugin-dir` from an arbitrary path.

**THE ASK — exactly ONE upstream defect. Everything else below is ours, or discoverability.**

**The defect: a project-external memory import is dropped SILENTLY in non-interactive mode.**
A CLAUDE.md `@path` import resolving outside the working directory requires approval — documented,
correct security behaviour. Interactively a dialog appears. Under `-p` there is no dialog, so the
import is omitted with **no warning, no diagnostic, and exit status 0**; the agent runs without its
instructions and nothing signals it. Verified N=2, absent from text, JSON, stream-JSON, and
import-specific debug output. **The fix asked for is a non-interactive diagnostic (warning or
non-zero status) or an explicit pre-approval mechanism — not removal of the approval requirement.**
Note precisely: *the approval gate is not the bug; the silence is.* An earlier draft called the
approval behaviour itself a correctness bug — that was wrong, and conflating fail-closed security
with a defect is exactly how a vendor ask loses credibility.

**NOT gaps — corrected after an adversarial pass refuted them:**
- ~~No filesystem confinement~~ — **FALSE.** Settings-based `sandbox.filesystem.denyRead`/
  `denyWrite` are OS-enforced and ship today. Canary: the `Monitor` bypass returned `cat:
  ./secret.txt: Operation not permitted` under sandbox. **Hylla simply does not use it** — an
  adoption gap of ours, not a vendor gap. A RunDir supplies cwd, never confinement.
- ~~No arbitrary-filename memory route~~ — **FALSE.** `@path` imports accept arbitrary absolute
  filenames and load at user scope.
- ~~Denylist gating is a vendor defect~~ — **reframed.** The `Monitor` bypass (N≥2) is real and
  worth reporting, but the lesson is a BUILDER lesson: gate with an allowlist and compose the
  sandbox. Deny-by-name decays as the tool surface grows; that is inherent, not a bug to file.

**Genuine friction, worth reporting but NOT asked as fixes:** no per-subagent `settings.json` ·
no `--cwd`/`--chdir` · `--settings` merges rather than replaces, so "no inheritance" needs proof
not assumption · `--strict-mcp-config` pins server CONFIGS, not the TOOLS a server advertises ·
several load-bearing flags (`--system-prompt-file`, `--append-system-prompt-file`,
`--append-subagent-system-prompt`) are hidden from `--help` while being officially documented,
so **`--help` is not a sufficient oracle** — a discoverability defect that directly caused two of
our own false conclusions · `--bare` forces API-key auth, which is why it cannot be a
subscription-authenticated tool's isolation default.

**Test:** for every mechanism above, a behavioral canary that does not depend on model
self-report (a codeword the model must emit, or an out-of-band `sqlite3`/`cat` check) plus a
negative control with the mechanism removed.
**Falsifier:** any mechanism we call impossible turning out to exist, or any silent failure we
report turning out to emit a warning we missed. **Both already fired once during research and
were caught** — that is the standard this entry is held to.
**Honest scoping:** single CLI version, single OS, several items observed once (marked above).
State N. Do not generalize to other harnesses — we have not tested them.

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
2. **F5 after its gates close, not before.** It is the one entry asking an UPSTREAM fix, which
   raises its bar rather than lowering it: a wrong vendor ask is worse than a late one, and this
   entry's first draft already had three central claims refuted. Needs the F2 canary, per-arm N,
   retained artifacts, and second-version replication.
3. **B1–B3 as cascade dogfoods accumulate.** They are a byproduct of working, not extra work.
4. **F2, F4 next** — cheap, and they gate honest claims everywhere else. F2's canary is shared
   with F5, so run them together.
5. **D1, D3 after G12.**
6. **C1–C3 after the GDD edit leg is reachable.**
7. **E1 once one research cascade has run** — likely the highest-impact article.
8. **D2, D4, E2, E3, F1, F3 last** — each blocked on substantial code.
9. **B4 whenever the four arms can be run.** Never before.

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
