# DROP_2 — Droplet 2.2 Build QA Proof

## Droplet 2.2 — Round 1

## Verdict

`pass-with-revisions`

The deliverable supports all SKETCH §5.2 brief requirements and all §7.4 / §7.12 sentinel hooks. One low-severity revision routed to orch / SPEC-author judgment (banned-phrase rule-statement use in own prose; precedent exists in SKETCH §7.8(b) but not explicitly invoked in the deliverable).

## Findings

### 1. [low] Banned-phrase rule-statement use in own prose without explicit §7.8(b) self-tag

**Severity**: low — does not block droplet acceptance; surfaces a SPEC-author-time grep noise pattern.

**Summary**: Two locations in the deliverable use banned tokens in own analysis prose (not inside `>` quote blocks). Each is a *rule statement* about the banned phrases, paralleling SKETCH's own use in §7.8 / §9.5 — but the deliverable does not explicitly tag itself as following the §7.8(b) "rule statement" allow-list precedent the SKETCH carved out for its own body.

**Evidence**:
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_VISION_DISTILLATION.md:426` — `### Finding 3 — hylla-project.md references v1 / v2 framing for sponsor-funded ingestion` — heading naming a finding about banned-phrase appearance in source planning docs.
- `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_VISION_DISTILLATION.md:432` — `Quote with cite when the SPEC's deferred-features section needs them; do NOT propagate "v1" / "v2" framing into the rebuild's own SPEC prose.` — own-prose statement of the don't-propagate rule.

**Comparison to SKETCH precedent**: `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:9` and `:34` use `"v2"`, `"version 2"`, `"successor"`, etc. in own prose — explicitly to **state the rule**. SKETCH §7.8(b) carves out an allow-list that includes "sketch-QA file body that names the forbidden phrases as a rule statement." The deliverable's two uses fit the same pattern but the deliverable does not name the precedent.

**Why low and not blocking**: per the spawn-prompt directive `Banned phrases inside > verbatim quote blocks with path:line cites are fine; banned phrases in own-analysis prose are NOT.` — strict reading would block. But the SKETCH itself sets a precedent in §7.8(b) for rule-statement own-prose, and Finding 3 + line 432 match that precedent functionally. The risk is a SPEC-author-time §7.8(a) grep flagging these and forcing a §7.8(b) audit anyway — minor noise, not a vision-distillation defect.

**Recommendation**: orch / SPEC-author decides one of:
- (i) Accept under §7.8(b) precedent. At drop close, document Finding 3 heading + line 432 in `CLOSEOUT.md` § "§7.8(b) Allow-list audit" alongside any other rule-statement uses.
- (ii) Have the planner / orch ask the builder to revise — replace `v1 / v2 framing for sponsor-funded ingestion` with `successor-style framing for sponsor-funded ingestion` (descriptive substitute), and replace line 432's `"v1" / "v2" framing` with `successor-style framing`. Quotes-in-`>`-blocks still carry the actual phrases via the verbatim-quote allow-list.

The orchestrator-side spawn prompt itself uses the banned tokens to state the rule (`Banned: "v2", "version 2", ...`) — so option (i) is the straightforward read of intent. Either resolution is mechanical; surfacing for explicit dev / orch acknowledgment.

## Brief-item-by-item proof matrix

Each of P1–P10 from the spawn prompt verified:

- **P1 — Seven named axes (a)–(g) each have a `##` heading**: PASS. Headings at `RESEARCH_VISION_DISTILLATION.md:33` (a), `:79` (b), `:128` (c), `:184` (d), `:206` (e), `:263` (f), `:333` (g). All 7 cleanly grep-matchable via `^## Axis \([a-g]\)`.
- **P2 — Each axis has at least one verbatim quote with `path:line` cite**: PASS. Every axis has multiple `>` blocks with trailing `— path:line` cites; spot-counts: (a) 7+ quotes, (b) 4 quotes, (c) 3 quotes, (d) 2 quotes, (e) 7 quotes, (f) 9 quotes, (g) 5 quotes.
- **P3 — Each axis names "constraints implied for the rebuild"**: PASS. Each axis has a `### Constraints implied for the rebuild` subsection with numbered items: 1.a.1–1.a.7, 1.b.1–1.b.5, 1.c.1–1.c.5, 1.d.1–1.d.5, 1.e.1–1.e.8, 1.f.1–1.f.6, 1.g.1–1.g.5.
- **P4 — "Additional axes found" section exists with (h)/(i)/(j)**: PASS. `RESEARCH_VISION_DISTILLATION.md:378–410` documents (h) polyglot ingestion + ecosystem-neutral data model, (i) license-tier permanence, (j) profit-sharing as data-model constraint. Worklog confirms.
- **P5 — Step 0 reconciliation reported**: PASS. Deliverable line 7 + worklog line 9 both report `ls hylla-planning/*.md` enumerated 17 docs; SKETCH §3.3 enumerates same 17; zero drift. Independently verified by this QA pass (`ls` returned 17 docs).
- **P6 — Successor-framing audit**: PASS-with-revisions. Verbatim quotes inside `>` blocks (Finding 3 quotes at lines 428 + 430) are allow-listed per §7.8(b). Two own-prose uses (Finding 3 heading line 426; rule-statement at line 432) fit SKETCH §7.8(b)'s "rule statement" allow-list precedent but are not explicitly tagged — Finding 1 above documents the precise resolution choices.
- **P7 — Cite accuracy spot-check (3 quotes)**: PASS.
  - `hylla-project.md:107-109` "passage node — paragraph, equation, code function..." — verified verbatim against source line 109.
  - `hylla-cloud-auth.md:80-84` "API keys are generated server-side... Argon2id... Bearer..." — verified verbatim against source lines 80–84.
  - `hylla-architecture.md:160-163` "Every Hylla package versions as 0.x.y forever..." — verified verbatim against source lines 160–163.
  All three cite ranges accurate; quote text matches source exactly. (Note: deliverable splits a single source paragraph block at `:107-117` into multiple sub-line cites — `:107-109`, `:111-113`, `:113`, `:115`, `:117` — each pointing to the paragraph that carries the quoted sentence; this is paragraph-granular cite hygiene, not drift.)
- **P8 — §7.4 sentinel feasibility**: PASS. Heading text uses `## Axis (X) — <descriptive phrase>` pattern; SPEC.md `## §1` etc. cites need only match by axis-letter or descriptive-phrase substring. Distinguishing keywords ("Cross-artifact graph", "Three-tier model", "Cross-repo dependency DAG", "Versioning invariants", "Per-ecosystem workspace linking", "Cloud + auth boundary", "Product-phase split") are stable for keyword-substring grep too. Both grep modes succeed.
- **P9 — §7.12 sentinel feasibility**: PASS. All 11 `##` headings (7 axes + 4 organizational) are stable, descriptive, and unique. Heading-string grep across this MD vs. SPEC.md and CLOSEOUT.md will be unambiguous.
- **P10 — Cloud + auth boundary captured (axis f)**: PASS. Axis (f) at lines 263–330 pulls 5 distinct quote blocks from `hylla-cloud-auth.md` (`:1-4`, `:21-22`, `:80-84`, `:110-112`, `:41-47`) covering mission, license-server-vs-this-service distinction, bearer-token model, privacy/no-content-logging, endpoint surface. Plus cross-doc reinforcement from `hylla-project.md` for hosted-mode behavior. Substantive content depth, not bare acknowledgement.

## Additional verification observations (non-blocking)

- **17/17 doc coverage.** The deliverable's doc-by-doc relevance matrix (lines 11–29) covers all 17 planning docs; cross-checked against `ls` output. No silent drops.
- **Drift findings are SPEC-author-time inputs, not deliverable defects.** Findings 1–5 (lines 416–440) flag doc-internal inconsistencies the SPEC-author resolves at SPEC-authoring time; surfacing them here is correct scope (vision distillation includes drift detection per SKETCH §5.2 brief implication that "additional axes found" + drift surface during reading).
- **Numbered-constraint pattern is sentinel-friendly.** The 1.X.N constraint IDs (1.a.1, 1.b.3, etc.) give the SPEC-author a stable cite key for §3 (rebuild-target invariants) carry-forward / redesign / drop classification per §7.13. Builder design note at worklog line 35 anticipates this.
- **External-standard verifications skipped with rationale (worklog lines 21–30).** Builder declined Context7 verification for `gomobile bind` / Charm v2 / Apple Guidelines / tree-sitter / OpenAlex on the grounds that the rebuild's constraint pass-through is structural, not external-API-shape-dependent at this distillation layer. Reasonable scope decision; flagged for orch judgment if SPEC-author later finds a load-bearing claim that does need external backing.

## Hylla Feedback

**N/A — vision-distillation review against markdown deliverable + markdown sources only; Hylla MCP not consulted.**

The deliverable distills `hylla-planning/*.md` (markdown) and the QA pass verifies cite accuracy against the same `*.md` sources via `Read` + `Bash`. No Go code under review. CLAUDE.md § "Code Understanding Rules" rule 3 instructs Hylla skip-pattern for non-Go markdown work. Nothing to surface as a Hylla self-use refinement at this droplet's QA layer.
