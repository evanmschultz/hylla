# DROP_2 — Sketch QA Falsification — Round 2

## Verdict

`pass-with-mitigations` — Round 1 mitigations are largely real, not cosmetic. 12 of the 17 Round 1 issues land as `real-mitigation`; 5 land as `mitigation-incomplete` (most surgical; one structural). Three new failure modes were introduced by draft 2's revisions (Phase 1/Phase 2 framing leak, hylla-planning/ list lock-in, build-QA as sole authoring defender). One untouched attack axis: `.hylla/config.toml` resolve-order migration is referenced in §4.2.1 but no acceptance check ensures it carries forward. None of the new findings are blockers individually; cumulatively they are addressable in one revision pass before planner spawn. Pass requires acting on R2-1 through R2-3 + the §5.1 non-Go-surface gap from C6 review + dev decision on the C5/§7.2 12-domain lock.

The biggest remaining exposure is Counterexample R2-1 — the SKETCH borrows "Phase 1 / Phase 2" terminology from `hylla-architecture.md` but uses it with a different meaning (TUI iteration vs Apple-native scope). A research agent reading the SKETCH literally and then reading the architecture doc will resolve the ambiguity wrong roughly half the time.

---

## Part A — Round 1 mitigation adversarial review

Each Round 1 finding (F1–F8) and counterexample (C1–C9) reconstructed; draft 2's edit checked against the original failure scenario.

### F1 — Pre-MVP no-version-framing rule violated in 5 places

**Status: real-mitigation.**

Original failure: §7.8 grep would re-fire on stale SKETCH content even after SPEC.md is clean. Fix required: replace 5 `v1` references.

Draft 2 verification: I read the entire SKETCH.md (lines 1-257) and find no `v1` / `v2` / `version 2` / `next-gen` / `successor` / `Hylla 2` / `second iteration` literal matches in body prose. The only places these phrases appear are §1's pre-MVP rule statement (`SKETCH.md:9` — banned-phrase enumeration) and the literal banned-pattern list in §7.8(a) (`SKETCH.md:168`) — both legitimate per the §7.8(b) allow-list.

Counter-mitigation attempt: search for casing variants and concatenations.
- `V1` / `V2` uppercase: not present.
- `v_2` / `v.2` / `v-2` concatenations: not present.
- "version 2" spelled out: not present.
- "next-gen", "second iteration", "Hylla 2", "successor" spelled out: not present.

The Round 1 text-replacement is complete. Failure mode no longer reachable.

---

### F2 — Agent C tool selection (`general-purpose`) deviates from project rules

**Status: real-mitigation (with a caveat to dev).**

Original failure: SKETCH §5.3 named `general-purpose` for Agent C, which is not in the project's binding table.

Draft 2 verification: §5.3 (line 120) now reads `go-research-agent` for Agent C and §5.3 footnote-style note (line 138) explains the choice — "consistent with A and B; Read covers any-language file; Hylla MCP useful for `ta` and `tillsyn` Go-indexed siblings." This is internally consistent.

Adversarial attack: project CLAUDE.md "Agent Bindings (Cascade Defaults)" table maps Research → "Claude's built-in `Explore` subagent" — not `go-research-agent`. So draft 2 swapped one off-table choice (`general-purpose`) for another off-table choice (`go-research-agent`). The proof's Round 1 alternative (b) "keep but justify" was effectively chosen, but the justification cites cross-agent consistency rather than acknowledging the project rule deviation. This is a minor caveat — the dev clearly accepted `go-research-agent` for A and B as the de-facto research binding, and Agent C uses the same pattern. Not a blocker.

Counter-mitigation: if dev wants strict adherence, swap A/B/C all to `Explore`. Otherwise leave as is — internal consistency wins.

---

### F3 — Synthesis-droplet ownership inconsistency (orch-direct vs `BUILDER_WORKLOG.md`)

**Status: real-mitigation.**

Original failure: §6.3 cited `BUILDER_WORKLOG.md` while §6 said orch-direct authoring.

Draft 2 verification: §6.3 (line 150) now reads "Orch records cited sources in `CLOSEOUT.md` § 'Sources Synthesized' at drop close. **No `BUILDER_WORKLOG.md` entries for synthesis** — orch-direct authoring; the markdown drop has no real 'build.'" §8.3 (line 180) reaffirms orch-direct. Internally consistent with §6, §6.3, §8.3 all aligned on orch-direct.

Counter-mitigation attempt: scan for any residual `BUILDER_WORKLOG.md` references that contradict orch-direct. None found in the synthesis sections. (Pre-existing references in §1.6 / §6 generic-mention contexts are absent in draft 2.)

Failure mode no longer reachable.

---

### F4 — §7.4 acceptance criterion uses fuzzy "load-bearing" judgment

**Status: real-mitigation (with one residual fuzziness).**

Original failure: §7.4 read "Every load-bearing vision claim … appears" — judgment-dependent.

Draft 2 verification: §7.4 (line 163) now reads "Every section heading in Agent B's `RESEARCH_VISION_DISTILLATION.md` (one heading per design axis named in §5.2(a)–(g) plus any 'additional axes found') has a matching cite in `SPEC.md` §1 (invariants) / §4 (cross-artifact graph) / §9 (cloud + auth) / §11 (deferred). Verifiable: grep heading strings in both files." This adopts proof Round 1 recommendation (a) — heading-based grep, not "load-bearing" judgment.

Counter-mitigation: §7.4 still contains "Agent B's brief puts the load-bearing judgment on Agent B (it picks which axes to surface as headings)." The judgment is moved one step earlier (Agent B authoring), not eliminated. But the §7.4 *acceptance check itself* is now mechanical (heading grep). Round 1's intent was to make §7.4 mechanically verifiable; it is.

Residual concern: if Agent B over-surfaces minor axes as headings, §7.4 forces the SPEC to cover all of them. This could push SPEC bloat. Not a blocker — Agent B's brief gives it discretion, and the SPEC's deferred-section §11 absorbs anything Agent B surfaces but the orch decides isn't ready yet.

---

### F5 — Drop sizing claim — 800-1500-line synthesis as one droplet

**Status: real-mitigation.**

Original failure: §9.4 said synthesis would be 800-1500 lines, framed as one droplet, contradicting `AGENT_CASCADE_DESIGN.md §5.3` decomposition rule.

Draft 2 verification: §6 (line 142) explicitly drops the droplet framing: "orch authors `main/SPEC.md` directly (orch-direct, decided sketch-QA Round 1) … markdown drops have no compile-unit pressure; the cascade's droplet sizing rule was framed for code work; the build-QA pair attacks the SPEC after orch authors it." §6.3 confirms "No `BUILDER_WORKLOG.md` entries for synthesis." §12 (line 254) confirms "orch-direct synthesis is not a droplet — happens after `2.1`/`2.2`/`2.3` close."

Counter-mitigation: by removing the droplet framing entirely, the §5.3 rule does not apply (the rule scopes to "planner node's output"; orch-direct synthesis is not a planner node's emission). This is consistent. C8 below revisits whether dropping the droplet framing is itself the right call.

Failure mode (sizing rule violation as written) no longer reachable.

---

### F6 — §3.4 third-tier FE consumer ordering tension with hylla-project.md

**Status: real-mitigation.**

Original failure: planning corpus said Electron primary; dev said Swift first; SKETCH didn't acknowledge the conflict.

Draft 2 verification: §1.5 (line 21) explicitly captures both framings: "Build-order sequencing per dev: Swift app first … Architectural identity per `hylla-architecture.md §1.1` and `hylla-project.md:146`: Electron is the primary UI for non-developer reach … SPEC §8 captures both framings." §3.4 (line 54) and §5.3 (line 124) repeat this. §7.5 (line 164) requires per-consumer acceptance.

Counter-mitigation: could a SPEC §8 entry be inconsistently classified? E.g., does the SPEC entry for Electron say "primary UI but third in build order" coherently? §1.5 + §5.3 + §7.5 create the framework but don't actually describe the per-consumer table shape. A research agent could write "Electron — build order: 3, primary-UI: true" in two columns (consistent) or write paragraph-form "Electron is third in build order, but Electron is primary" (also consistent). Either is fine. Both framings will land cleanly in §8.

Failure mode no longer reachable.

---

### F7 — Minor naming drift on DROP_1's "capability" axis ("capability tier" vs "capability")

**Status: real-mitigation.**

Original failure: SKETCH used "capability tier"; DROP_1 SKETCH uses "capability."

Draft 2 verification: every reference in §3.2 (line 41), §4.5 (line 76), §5.1 (line 102), §7.6 (line 165) now uses "capability" not "capability tier." The only remaining "tier" reference in the SKETCH is "Hylla, Inc. tooling tier" (line 48) — distinct semantic context (architecture three-tier model), correct.

Counter-mitigation: search for stray "capability tier" survivors. None found in body prose.

Failure mode no longer reachable.

---

### F8 — §3.4 sibling repo list duplicate `lykta-project.md`

**Status: real-mitigation.**

Original failure: §3.4 listed `lykta-project.md` twice.

Draft 2 verification: §3.3 (line 51) lists per-consumer files: `stil-project.md`, `lykta-project.md`, `ro-project.md`, `tillsyn-project.md`, `ro-email-project.md`, `stil-mobile-chrome.md`. No duplicate.

Failure mode no longer reachable.

---

### C1 — Agent B's planning-doc enumeration is incomplete and self-contradictory

**Status: real-mitigation (with a small residual).**

Original failure: §3.3 missed `NEXT.md`, `github-org-followups.md`, `license-server.md`, `renovate-setup.md`. Duplicated `lykta-project.md`.

Draft 2 verification: §3.3 (lines 42-51) now lists `hylla-project.md`, `hylla-cloud-auth.md`, `hylla-architecture.md`, `NEXT.md`, `github-org-followups.md`, `license-server.md`, `hylla-investor.md`, `hylla-brand-surfaces.md`, `apple-developer-enrollment.md`, `renovate-setup.md`, plus the per-consumer files. I cross-checked against `/bin/ls /Users/evanschultz/Documents/Code/hylla/hylla-planning/`:

```
apple-developer-enrollment.md  github-org-followups.md  hylla-architecture.md
hylla-brand-surfaces.md        hylla-cloud-auth.md       hylla-investor.md
hylla-project.md                license-server.md        lykta-project.md
NEXT.md                         README.md                 renovate-setup.md
ro-email-project.md             ro-project.md             stil-mobile-chrome.md
stil-project.md                 tillsyn-project.md
```

(Plus an `assets/` subdir, a `.gitignore`, a `.git/` dir.)

Reconcile against §3.3:
- All 16 markdown files referenced in §3.3 vs 17 actually present? `README.md` is NOT in §3.3.
- `tillsyn-project.md` IS in §3.3 (line 51).

The missing one is `README.md`. Reading `hylla-planning/README.md` (3862 bytes) would tell Agent B what the planning dir is *for* — meta-doc, navigation aid, conventions. Probably skim-only / contextual but not load-bearing for SPEC content. The §3.3 footnote ("if Agent B finds a planning doc not on this list, surface it") catches this — Agent B will surface `README.md` and orch decides skim vs read.

The "if Agent B finds a planning doc not on this list, surface it" instruction is a real safety net. The C1 mitigation is real with one tiny gap (`README.md` not listed; Agent B will surface it via the safety net).

Counter-mitigation: also note `assets/` subdir exists. Agent B's brief is bounded to `*.md`, so this doesn't matter — but worth knowing the planning corpus is bigger than just the MD listing.

Vision-content gap (§5.2 axis enumeration): §5.2 (lines 109-115) now names 7 axes — (a) cross-artifact graph, (b) three-tier model, (c) cross-repo dependency DAG, (d) versioning invariants, (e) per-ecosystem workspace linking + cross-ecosystem propagation, (f) cloud + auth, (g) Phase 1 vs Phase 2 product split. This addresses the Round 1 attack about Agent B missing three-tier / dependency-DAG / 0-major-versioning / workspace-propagation. Real.

---

### C2 — §5.3 Agent C skip-list misclassifies `lykta`

**Status: real-mitigation (with one new bias risk — see Counterexample R2-1 below).**

Original failure: skip-list contained `lykta` despite `hylla-architecture.md §1.1` calling lykta a load-bearing TUI styling adapter.

Draft 2 verification: §5.3 (line 129) skip-list now reads "`ro-vim`, `laslig`, `research`, `stil-mobile-chrome`. (`lykta` removed from skip-list — it's part of the priority chain at (2) per `hylla-architecture.md §1.1`.)" Lykta is now at priority (2) in the §5.3 priority chain (line 123) alongside the bubbletea TUI consumer chain.

Counter-mitigation: did the priority chain reorder correctly capture lykta's "consumed by Tillsyn TUI AND future Hylla TUI" dual role? §5.3 (line 123) says: "Bubbletea TUI consumer chain — `lykta` (Go TUI styling adapter, consumed by Tillsyn TUI and the future Hylla TUI per `hylla-architecture.md §1.1`)." Both consumers named explicitly. Good.

But: the wording "the future Hylla TUI" implicitly assumes the rebuild's TUI exists. The current Hylla TUI at `internal/cli/tui/` does not consume lykta today (lykta consumer is Tillsyn TUI per `hylla-architecture.md §1.1`); the future Hylla TUI styling pass is `hylla-architecture.md §2.2` Phase 2 work. So the "future Hylla TUI" phrasing is correct. But §5.3 (123) ALSO says "**current Hylla TUI surface at `internal/cli/tui/` (Phase 1 surface that must keep working)**" — which leads into Counterexample R2-1's framing problem (see Part B).

Real mitigation for the C2 skip-list issue itself. The Phase-framing leak is a separate new finding.

---

### C3 — §7.8 no-v2 grep is shallow AND produces false positives

**Status: real-mitigation.**

Original failure: regex `\bv[12]\b` missed casing variants, concatenations, spelled-out forms, and produced false positives on legitimate "v1" historical references.

Draft 2 verification: §7.8 (lines 167-169) now has two passes:
- (a) Banned-pattern grep returning zero across `main/SPEC.md` + drop dir: enumerates `[Vv]2`, `[Vv]\.2`, `[Vv]_2`, `version 2`, `Hylla 2`, `next-gen Hylla`, `second iteration`, `successor`, `Hylla successor`, `[0-9]+\.[0-9]+\.[0-9]+ rebuild`. Case-insensitive (`grep -iE`).
- (b) Allow-list audit: any `[Vv][12]` match must be on the allow-list of legitimate references (planning-doc verbatim quotes; sketch-QA file body that names the forbidden phrases as a rule statement; `hylla-architecture.md §6.3` "0.x.y forever" semver context). Documented in `CLOSEOUT.md`.

Counter-mitigation — find a slip pattern the new banned-list ALSO misses:
- `Hyllav2` (concatenated, no space) — banned-pattern `[Vv]2` matches at "v2" within "Hyllav2"; OK, caught.
- `H2` / `H1` (Hylla → H abbreviation): not on the list, but "H1" / "H2" alone don't carry successor framing — these would be HTML heading anchors. Allow-list resolves.
- `the successor product` (lowercase): banned-pattern includes "successor" alone — matched. Good.
- `Mark 2` / `Mark II` (variant naming): NOT in the banned list. Could slip through. Low risk — unidiomatic for software.
- `revision 2`: NOT in the banned list. "Revision 2" carries different semantics than "version 2" in everyday usage; whether this slips depends on dev intent.
- `rebuild 2.0` / `rebuild 1.0`: `[0-9]+\.[0-9]+\.[0-9]+ rebuild` requires three-digit semver — would NOT match `rebuild 2.0` (only two digits). But "0.x.y forever" still applies; "rebuild 1.0" violates the 0-major rule architecturally even if it slips the regex.
- `the new generation` / `next generation` (no hyphen): NOT in banned list. "next-gen" matches "next-gen Hylla" but not bare "next gen Hylla."

The list is good but not exhaustive. Allow-list audit (b) catches most of these because reviewer will eyeball anything suspicious. But the banned list has gaps — `Mark II`, `revision 2`, `next gen`, `rebuild 2.0` (two-digit). Recommendation: tighten the regex in §7.8(a) to also include `\brebuild [0-9]+\.[0-9]+`, `\bMark (II|2)\b`, `\bnext gen Hylla\b`. Low priority — these are unusual phrasings and the allow-list catches what the regex misses. Not a blocker.

Allow-list ambiguity: §7.8(b) lists three legitimate-reference categories. What if a planning doc verbatim quote contains "v2"? Per §7.8(b), planning-doc verbatim quotes are auto-allowed. Is that auto-allowed without per-quote review, or does each quote need explicit allow-list registration in `CLOSEOUT.md`? §7.8(b) says "Orchestrator self-reviews at closeout; allow-list documented in `CLOSEOUT.md`." So per-quote review at closeout is required. Tightened correctly.

Real mitigation. Surgical residuals only.

---

### C4 — §7.3 acceptance is name-grep-gameable

**Status: real-mitigation.**

Original failure: §7.3 said "every external surface … appears in SPEC §2" — gameable by writing just the surface name.

Draft 2 verification: §7.3 (line 162) strengthened to: "Every external surface from Agent A's `RESEARCH_HYLLA_INVENTORY.md` appears in `SPEC.md` §2 with at least: (a) name, (b) current-behavior input/output contract, (c) capability classification (read / mutation / ingest), (d) scope-binding behavior. Verifiable: per-surface sentinel check that each surface name in `RESEARCH_HYLLA_INVENTORY.md` has a `SPEC.md §2` entry containing all four sub-fields."

Counter-mitigation — find a way the new 4-sub-field check is STILL gameable: does the sentinel verify *correctness* or just *presence*? Reading line 162 strictly: "containing all four sub-fields." The sentinel checks **presence** of all four sub-fields, not **correctness** of each.

Specifically: a SPEC entry for `hylla.search` could read:
```
- **hylla.search** — current input/output: TODO; capability: TODO; scope binding: TODO.
```
This satisfies "name + four sub-fields present" but the sub-fields are placeholders. The §7.3 sentinel passes; the SPEC is hollow.

Stronger version would specify "each sub-field is non-empty AND non-TODO AND matches Agent A's research." That's harder to grep — requires LLM judgment. The Round 1 mitigation moved from name-only to name+four-fields-present. That's an improvement but still gameable on field content.

This is a `mitigation-incomplete`. The fix is to add to §7.3 something like "**Each sub-field is non-empty and non-TODO**; build-QA falsification verifies each entry's sub-fields against Agent A's research findings." Counter-mitigation: dev could accept the incomplete mitigation since build-QA falsification is explicitly tasked (per §6.4) with attacking SPEC content; the mechanical sentinel + LLM falsification together cover the gap. Acceptable as paired enforcement.

**Status: mitigation-incomplete (acceptable in pairing with §6.4 build-QA falsification, but flag to dev).**

---

### C5 — §4 SPEC outline IS a methodology commitment despite §1.6 deferral

**Status: mitigation-incomplete.**

Original failure: §1.6 said methodology deferred; §4 prescribed exactly which 12 sections SPEC.md will contain — itself a methodology choice.

Draft 2 verification: §1.6 (line 22) now reads: "Formal methodology research + CLAUDE.md / WORKFLOW.md edits for spec-driven dev are **deferred** per dev decision during scoping. The §4 outline below is an **interim spec shape** — orchestrator-authored numbered-section format chosen to be content-equivalent across plausible methodologies (GitHub Spec Kit, RFC 7322 / IETF spec style, OpenAPI-for-MCP). Each section is content-tagged so retro-formatting is mechanical when the dev later runs the methodology drop." §11 References (lines 240-242) lists the candidate methodologies considered.

§7.2 (line 161) now reads: "`SPEC.md` contains the 12 content domains per §4 (mission + invariants → references). Domain-level coverage matches; ordering is the planner's call."

Counter-mitigation — does the §1.6 acknowledgment ACTUALLY change anything semantically, or is it still locking methodology in via §7.2?

Comparison: Round 1's §7.2 was "section count exactly matches" (Round 1 falsification C5 quoted that as `SKETCH.md:136 — §7.2 'section count exactly matches'`). Draft 2's §7.2 says "12 content domains … ordering is the planner's call." The change:
- Section count → content-domain count (still 12).
- Ordering: locked → planner's call.

So **ordering is unlocked**, but **domain count stays locked at 12**. If a future methodology says "SPEC content fits cleanly in 8 domains" or "this needs 15 domains," §7.2 still fails. The §1.6 "content-equivalent across plausible methodologies" claim asserts the 12 domains map cleanly to Spec Kit's `requirements/design/tasks` triple, RFC 7322's section-numbered-spec shape, and OpenAPI-for-MCP. Is that claim defensible?

Adversarial check: Spec Kit's triple is 3 top-level sections with substructure. RFC 7322 specifies abstract / introduction / discussion / acknowledgements / references — about 5-7 standard sections with substructure. OpenAPI-for-MCP is a tree of `info` / `paths` / `components` / `tools` / etc. — strictly schema-shaped, not section-shaped. Domain count 12 is **not** content-equivalent across these — it's content-equivalent across formats that use roughly 8-15 sections for narrative specs but **not** content-equivalent with strict-schema methodologies like OpenAPI.

So §1.6's "content-equivalent across plausible methodologies" is partially true (across narrative methodologies) and partially false (across schema methodologies). The sketch acknowledges retro-formatting cost but doesn't acknowledge that schema-style methodologies might require structural re-decomposition, not just re-formatting.

Counter-mitigation: this is `mitigation-incomplete`. Two paths to close:
- (a) Drop "OpenAPI-for-MCP" from the §11 candidate-methodologies list since §4's 12-domain shape is not content-equivalent with it.
- (b) Soften §7.2 further: "`SPEC.md` covers the §4 content domains" (drop the "12" count). Author note in §4: "approximately 12 content domains; planner may consolidate or split during authoring as content dictates."

Either is fine; (b) is cleaner. **This is a real residual to fix or to dev-accept.** Not a blocker — the SPEC will be readable in any of the candidate methodologies' shapes, and retro-formatting cost is acknowledged.

---

### C6 — Agent A's brief misses non-Go surface families

**Status: mitigation-incomplete (most surfaces caught, but new surfaces still missed).**

Original failure: §5.1 didn't enumerate `magefile.go` / TUI-priority guidance / error-sentinels-from-public-methods properly.

Draft 2 verification: §5.1 (lines 95-103) now has explicit per-family decomposition (a) CLI, (b) MCP tools, (c) TUI screens (public-state-only), (d) `internal/ports/*` interfaces, (e) public service entrypoints, (f) error contracts (typed errors AND from public methods even if vars private), (g) mage targets. §5.1 last bullet adds priority guidance "prioritize CLI / MCP / ports / mage … over TUI … and errors." §3.1 fixes the path glob to `internal/cli/tui/`.

Counter-mitigation — find a non-Go surface family NOT in the list:

Verified `/bin/ls /Users/evanschultz/Documents/Code/hylla/hylla/main/`:
- **`.golangci.yml`** present — golangci-lint config that consumers / contributors interact with. NOT in §5.1.
- **`.goreleaser.yml`** present — release artifact config, binary distribution surface. NOT in §5.1.
- **`.github/workflows/ci.yml` and `release.yml`** — CI surface (12k + 575 bytes). NOT in §5.1.
- **`resources/schema/dgraph_v25.dql`** — DQL schema. DROP_1 SKETCH §4.7 (line 115) treats this as a load-bearing surface (`artifact_subpath` field exists in schema). Schema versioning is a contract surface. NOT in §5.1.
- **`.hylla/config.toml`** — example/template config; per `internal/cli/config.go:58-87` (cited in DROP_1 §4.16) it's the user-facing config seam. NOT in §5.1 — though §4.2.1 mentions "every config field at every layer of the resolve order."
- **`docs/`** content — documentation surface. NOT in §5.1.

Of these, `.goreleaser.yml`, `.github/workflows/ci.yml`, and `resources/schema/dgraph_v25.dql` are arguably load-bearing for a SPEC that captures consumer-facing contracts: how Hylla is built, distributed, schema-versioned. The §5.1 priority guidance ("prioritize CLI / MCP / ports / mage") could be misread by Agent A as "skip everything else" — including the schema and CI surfaces.

`.golangci.yml` is dev-internal and skim-only is fine. `.hylla/config.toml` is partially covered via §4.2.1's config-resolve-order requirement.

**Status: mitigation-incomplete.** The §5.1 list is now Go-symbol-bound; non-Go contract surfaces (release config, schema DQL, CI workflows) are still missing. Add an (h) sub-bullet to §5.1: "Non-Go contract surfaces — `.goreleaser.yml`, `.github/workflows/*`, `resources/schema/*.dql`. Per-surface: what consumer / dev workflow depends on it, and what its current contract is."

Counter-mitigation: if dev judges these surfaces too out-of-scope for a SPEC.md, document explicitly in §5.1 ("explicitly out of scope: lint config, CI workflow files") so Agent A knows to skip rather than wonder.

Could Agent A interpret the priority guidance ("CLI/MCP/ports/mage over TUI/errors") as license to skip TUI/errors entirely? §5.1 last bullet (line 106) says "prioritize CLI / MCP / ports / mage (external-contract surfaces) over TUI (consumer-of-services) and errors (depends on public methods enumerated by other families)." "Prioritize over" can be read as "do these first" or "do these instead." A research agent under size pressure could rationalize skipping TUI / errors entirely and claim §5.1 backs it. Tighten: "prioritize for early enumeration; complete TUI / errors before report close."

---

### C7 — Agent B tool list missing external-semantics calls

**Status: real-mitigation.**

Original failure: §5.2 tools were "Read + Grep + Bash" only — no Context7 / WebFetch.

Draft 2 verification: §5.2 (line 117) now reads "Read + Grep + Bash + Context7 + WebFetch (for verifying external standards referenced — tree-sitter spec, MCP spec, dgraph schema, gomobile bind, OpenAlex / arXiv / PubMed Central APIs). Hylla MCP not relevant for non-Go markdown." §5.2 brief gains: "if a planning doc references an external standard, verify via Context7 / WebFetch before treating it as a load-bearing constraint; capture the citation."

Counter-mitigation — sufficient for the external standards Agent B will encounter, or are there more? Possibilities:
- **tree-sitter grammar version compatibility** — tree-sitter has multiple grammar API versions (v0.20, v0.21, etc.). Agent B should know which version Hylla targets. Context7 covers tree-sitter docs.
- **MCP protocol version** — MCP spec has 2024-11-05, 2025-03-26, etc. revisions. Hylla currently uses `mark3labs/mcp-go v0.46.0` per DROP_1 §4.2; pinning to which protocol version matters. Context7 covers MCP docs.
- **dgraph version compatibility** — Hylla uses DGraph v25 per CLAUDE.md tech stack. Schema syntax and behaviors differ across DGraph versions. Context7 / WebFetch can verify.
- **Capacitor / Electron / Tauri / WKWebView protocol versions** — per `hylla-architecture.md §5.3` bridge-protocol is consumed cross-stack; version compat is real. WebFetch can pull docs.

The §5.2 tool list covers all of these. Real mitigation.

---

### C8 — Synthesis-droplet sizing exceeds AGENT_CASCADE_DESIGN's per-domain rule

**Status: real-mitigation (BUT see Counterexample R2-3 in Part B for the new exposure this creates).**

Original failure: §5.3 cascade rule says decompose at >1 distinct domain concern; SPEC has 12 distinct sections.

Draft 2 verification: §6 (line 142) drops the droplet framing entirely — "Markdown drops have no compile-unit pressure; the cascade's droplet sizing rule was framed for code work." The sizing rule no longer applies. Also dropped is the "synthesis is droplet 2.4" framing.

Counter-mitigation — does dropping the droplet framing avoid the AGENT_CASCADE_DESIGN §5.3 rule, or just sidestep it?

§5.3 reads (verbatim from `AGENT_CASCADE_DESIGN.md:144`): "if a planner node's output contains more than one Go package OR more than one distinct domain concern OR more than ~10 droplets, it must decompose into child planners instead of emitting droplets directly."

The rule has three triggers:
1. More than one Go package — N/A (markdown).
2. More than one distinct domain concern — TRIGGERED (12 SPEC sections).
3. More than ~10 droplets — N/A (zero droplets).

§6 declares synthesis is not "a planner node's output" — it's an orch-direct authoring pass. So trigger (2) doesn't fire because there's no planner node and no droplets being emitted.

But: the *spirit* of §5.3 is bounded blast radius (`AGENT_CASCADE_DESIGN.md §1` thesis: "Bounded blast radius + parallel extraction + retry-cheap leaves"). An 800-1500-line orch-direct synthesis has the SAME blast radius as a 12-droplet decomposition would have — actually larger, because if the synthesis produces a bad section, the orch's whole-context state is the failure unit. Sub-decomposition would let a single section's failure invalidate just that section's context.

Is there a cascade-discipline reason the synthesis SHOULD still be sub-decomposed even when not framed as droplets? Yes:
- **Parallel extraction**: orch-direct authoring is single-threaded by definition (one orch session). Sub-decomposition into orch-spawned-builder droplets COULD parallelize across sections.
- **Retry-cheap leaves**: orch-direct re-author of one section means re-running the orch's full-context author pass; sub-droplets would let one section retry without re-touching the rest.
- **Local failure**: an orch-authoring mistake silently propagates across sections (e.g., an inconsistent terminology used in §1 and §4); sub-droplets would create natural review boundaries.

But: §6.4 says "build-QA pair attacks the SPEC after orch authors it (that IS the fresh-context attack — orch authors, then proof + falsification agents see SPEC.md cold and attack)." This recovers some of the bounded-blast-radius benefit at QA time. It does NOT recover parallel extraction or retry-cheap leaves.

§6.4 mitigation is real but **strictly weaker** than sub-decomposition would be. Round 1 C8 is `real-mitigation` for the *literal cascade-rule violation* (the rule no longer applies because the droplet framing is dropped) but `mitigation-incomplete` for the *cascade-discipline spirit*. New exposure surfaces in Part B as Counterexample R2-3.

---

### C9 — Orch-direct authoring loses fresh-context falsification leverage

**Status: mitigation-incomplete.**

Original failure: §8.3 + §6.3 commit synthesis to orch-direct, losing fresh-context isolation.

Draft 2 verification: §6 (line 142) reframes the orch-direct decision: "the build-QA pair attacks the SPEC after orch authors it (that IS the fresh-context attack — orch authors, then proof + falsification agents see SPEC.md cold and attack)." §6.4 (line 151) elaborates: "Each agent reads SPEC.md cold (no chat history) — that is the fresh-context attack the cascade earns." §9.8 (line 198) is a Risk row acknowledging "Orch-direct authoring loses fresh-context isolation during authoring. Falsification C9 (Round 1) raised this. Mitigation: build-QA pair (§6.4) reads SPEC.md cold and attacks — fresh context lands at QA, not authoring. If dev later prefers builder-spawn for synthesis, reverse §6 in a future drop revision."

Counter-mitigation — is the §6.4 build-QA mitigation actually equivalent to the original C9 builder-spawn proposal, or strictly weaker?

The original C9 attack named two specific authoring-quality risks orch-direct creates:
1. Orch's hindsight makes assumptions that don't surface as explicit prose.
2. Gaps a fresh builder reading only research MDs would notice.

§6.4's build-QA pair runs **after** authoring. Build-QA can:
- Catch missing surfaces (verifiable via §7.3 sentinel grep).
- Catch claims unsupported by research findings (verifiable via cross-cite against research MDs).
- Catch internal inconsistencies (verifiable via cross-section read).

What build-QA **cannot** do:
- Un-write a confused or biased authoring framing. If orch says "the rebuild treats X as primary," build-QA can confirm the claim is consistent with research, but if the framing itself is biased, build-QA accepts it as-is.
- Replace authoring choices that drop signal silently. E.g., if orch decides §1 invariants emphasize stdio-MCP and de-emphasizes polyglot-tree-sitter, build-QA verifies both are present (per §7.7) but cannot judge whether the *emphasis* matches research.

So §6.4 build-QA QA is a **post-authoring quality gate** — it catches errors in what was written, not biases in what was selected to write. This is strictly weaker than fresh-context authoring would be.

§9.8 acknowledges this implicitly ("If dev later prefers builder-spawn for synthesis, reverse §6 in a future drop revision") — the door is left open.

**Status: mitigation-incomplete.** Real residual; dev-acceptable trade-off but worth surfacing again. The dev's decision was "saves a hop"; cascade discipline says builder-spawn would be cleaner. §6.4 closes the lower-quality risks but not the framing-bias risk. Acceptable in pairing with the §9.8 acknowledgement.

---

### Part A summary

| # | Round 1 issue | Status |
|---|---|---|
| F1 | v1-naming violations | real-mitigation |
| F2 | Agent C tool selection | real-mitigation (caveat) |
| F3 | Synthesis-droplet ownership | real-mitigation |
| F4 | §7.4 fuzzy "load-bearing" | real-mitigation |
| F5 | 800-1500-line synthesis as one droplet | real-mitigation |
| F6 | FE consumer ordering tension | real-mitigation |
| F7 | "capability tier" naming drift | real-mitigation |
| F8 | Duplicate `lykta-project.md` | real-mitigation |
| C1 | Planning-doc enumeration | real-mitigation |
| C2 | Lykta skip-list | real-mitigation |
| C3 | §7.8 grep shallowness + false positives | real-mitigation (residual) |
| C4 | §7.3 name-grep gameable | mitigation-incomplete (dev-acceptable in pairing with §6.4) |
| C5 | §4 outline as methodology commitment | mitigation-incomplete (12-domain still locked) |
| C6 | Agent A non-Go surface families | mitigation-incomplete (lint/release/CI/schema still missing) |
| C7 | Agent B external-semantics tools | real-mitigation |
| C8 | Synthesis sizing vs §5.3 rule | real-mitigation (literal); mitigation-incomplete (spirit) — see R2-3 |
| C9 | Orch-direct loses fresh context | mitigation-incomplete (dev-accepted; §9.8 acknowledged) |

12 real-mitigation; 5 mitigation-incomplete; 0 cosmetic; 0 paper-over.

---

## Part B — New failure modes introduced by draft 2's revisions

Three counterexamples; one moderate, two minor.

### Counterexample R2-1: "Phase 1 / Phase 2" framing leak from architecture doc

**Severity:** medium

**Attack:** SKETCH §3.4 (line 54) and §5.3 (line 123) both label `internal/cli/tui/` as the **"Phase 1 TUI surface (must keep working)"** — but `hylla-architecture.md` uses "Phase 1" with a different meaning. Verbatim from the architecture doc (verified by direct read):

- `hylla-architecture.md §2.1` (line 46): **"Phase 1 — Apple-native everything (current)."** Phase 1 is the *Apple-native scope*: Tillsyn / ro-email / ro-browse on macOS+iOS; brand surfaces; license-server; hylla-website; stil-solid primitives only; **`lykta` deferred unless Tillsyn TUI styling work begins.**
- `hylla-architecture.md §1.3` (line 40): the `hylla` repo (the one we're working in) is **"Existing — Hylla CLI/TUI Go"** — product tier, not Phase-1 or Phase-2 specifically.
- `hylla-architecture.md §2.2` (line 61): **"Tillsyn TUI gets `lykta` styling pass"** is a Phase 2 deliverable.

So in the architecture doc's Phase-1/Phase-2 vocabulary:
- The current Hylla TUI (Go bubbletea) is "Existing — Hylla CLI/TUI Go" — neither Phase 1 nor Phase 2 specifically.
- A future Hylla TUI lykta-styling pass would be Phase 2.

The SKETCH using "Phase 1 TUI surface" for "the current Go TUI in `internal/cli/tui/`" silently overloads the architecture doc's vocabulary. A research agent (Agent C) reading the SKETCH and then reading the architecture doc will resolve the ambiguity inconsistently:
- Read 1 (SKETCH): "Phase 1 TUI = the Go TUI in `internal/cli/tui/`."
- Read 2 (architecture): "Phase 1 = Apple-native everything; lykta deferred; current Hylla TUI is 'Existing.'"

Failure scenario: Agent C captures consumer contracts and labels them with phase-tags. The labels drift between agents (Agent B reading architecture treats "Phase 1" as Apple-native scope; Agent C reading the SKETCH treats "Phase 1" as the current Go TUI). When orch synthesizes, the SPEC inherits both meanings under one term.

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:54` — "current `internal/cli/tui/` is the Phase 1 TUI surface (must keep working); the Phase 2 redesigned TUI uses lykta styling."
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:123` — "current Hylla TUI surface at `internal/cli/tui/` (Phase 1 surface that must keep working)."
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md:46` — "Phase 1 — Apple-native everything (current)."
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md:53` — "lykta deferred unless Tillsyn TUI styling work begins" (Phase 1).
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md:61` — "Tillsyn TUI gets `lykta` styling pass" (Phase 2).
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md:40` — "`hylla` — existing. Connection-discovery system. Desktop only" (product tier; no Phase tag).

**Mitigation:**

(a) Drop "Phase 1 / Phase 2" labels from §3.4 and §5.3 in the SKETCH. Replace with: "current-tree TUI surface (`internal/cli/tui/`, must keep working; consumer-contract baseline)" and "future redesigned TUI with lykta styling (target only, no implementation in DROP_2)." This avoids overloading the architecture doc's vocabulary.

(b) Or: keep "Phase 1 / Phase 2" labels but explicitly cite the architecture doc's meaning AND distinguish: "Note: 'Phase 1' here refers to the current iteration of the Hylla TUI on the existing tree — distinct from the architecture doc's 'Phase 1 = Apple-native scope' use of the term. The two meanings are both 'first / current' but bind different referents."

(a) is cleaner; (b) is honest about the overload but fragile (agents under size pressure could clip the disambiguation).

---

### Counterexample R2-2: §3.3 list lock-in

**Severity:** low

**Attack:** §3.3 (lines 42-51) explicitly enumerates the planning-doc list with byte-sizes and one-line tags. The intent (per Round 1 C1 mitigation) is to make the list complete. But the list is **inline-prose**, not a parameterized "scan this dir" instruction. If the dev adds a planning doc between sketch lock and Agent B spawn, Agent B reads the SKETCH list, doesn't scan the dir, and silently misses the new doc.

§3.3 last bullet (line 52) does say "Per-consumer planning files (...)" — but doesn't say "Agent B's brief: re-list the dir at spawn time and reconcile against this list." §5.2 (lines 108-117) does NOT include an explicit "re-list the planning dir at spawn time" step.

Counter-mitigation: §3.3 footnote (line 42): "Agent B reads them all; if Agent B finds a planning doc not on this list, surface it." This is a safety net but requires Agent B to actively *check* whether the list is complete. A literal-minded research agent could read "Agent B reads them all" → "read the listed files only."

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:42` — "literal `ls` snapshot — Agent B reads them all; if Agent B finds a planning doc not on this list, surface it"
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:108-119` — Agent B brief; no explicit re-list step.

**Mitigation:** add to §5.2 brief a top-level instruction: "**Step 0 (before reading any doc)**: re-list `/Users/evanschultz/Documents/Code/hylla/hylla-planning/*.md` and compare against §3.3. Surface any new file or any missing file. THEN read all docs (listed + new)." This makes the dir-scan explicit, not implicit.

Alternative: parameterize the brief — "Agent B reads every `*.md` file in `/Users/evanschultz/Documents/Code/hylla/hylla-planning/` (current count: ~16 files; literal snapshot in §3.3 for context)." Then the §3.3 list becomes a reference snapshot, not a literal scope constraint.

Low severity — the safety net catches this most of the time, but the failure mode is real for a literal-minded agent.

---

### Counterexample R2-3: Build-QA as sole defender of SPEC quality

**Severity:** medium

**Attack:** Round 1 C8 (synthesis sizing) and C9 (orch-direct fresh-context loss) both got partial mitigations that lean on §6.4's build-QA pair. Specifically:
- C8: dropped droplet framing → §6.4 is the new defense against authoring-quality regressions.
- C9: orch-direct → §6.4 is the explicit fresh-context attack.

§6 (line 144) frames §6.4 as: "build-QA pair attacks the SPEC after orch authors it (that IS the fresh-context attack — orch authors, then proof + falsification agents see SPEC.md cold and attack)."

But what happens if **build-QA misses something authoring should have caught**? Authoring-stage quality has different failure modes than QA-stage quality:
- Authoring catches **silent omissions** (a research finding never makes it into prose).
- QA catches **explicit errors** (a written claim is wrong or unsupported).

A silent omission is harder for QA to detect than an explicit error. QA agents reading SPEC.md cold (per §6.4) attack what's written; they have no inherent reason to ask "what's NOT here that should be?" unless the §7 acceptance criteria mechanically compel them to. §7.3 / §7.4 / §7.5 sentinel grep DOES catch some omission patterns (per-surface / per-axis / per-consumer). But a research finding that's relevant to SPEC §1 (invariants) but Agent B didn't surface as a heading wouldn't be caught by §7.4 — §7.4 only checks against Agent B's actual headings.

So the orch-authoring → build-QA pipeline has a **silent-omission gap**: the orch can drop research findings that Agent B didn't tag as load-bearing-axis-headings, and build-QA won't notice.

This isn't a draft 2 regression strictly — Round 1 had the same gap because synthesis was always going to be one pass. But Round 2 made it more visible by leaning explicitly on §6.4 as the C8 + C9 mitigation.

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:144` — §6 description of build-QA as fresh-context attack.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:151` — §6.4 build-QA brief (catches missing surfaces / unsupported invariants / drift).
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:194` — §9.4 risk row leaning on §6.4 as mitigation.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:197-198` — §9.8 acknowledging C9 trade-off.

**Mitigation:**

(a) Add a §7.X acceptance criterion: "Every research-MD section is either cited in SPEC.md OR explicitly marked as not-relevant in `CLOSEOUT.md` § 'Research Findings Dropped (with rationale).'" This forces orch to acknowledge what was dropped at authoring time, giving build-QA a list to attack.

(b) Or: spawn a third QA agent — `go-research-agent` reads research MDs cold (no SPEC.md visibility) and writes "what should be in SPEC §X but you might miss" predictions; build-QA falsification cross-checks SPEC against the predictions list. (Higher cost; cascade discipline.)

(c) Accept the gap: dev acknowledges authoring-stage silent omissions are an inherent risk of orch-direct, mitigated only by §6.4 + dev review at §7 acceptance check.

Recommend (a) — minor bookkeeping, big visibility win. Surface to dev in Phase 3.

---

### Part B summary

3 new failure modes:
- R2-1 medium severity (Phase 1/Phase 2 vocabulary leak).
- R2-2 low severity (§3.3 list lock-in).
- R2-3 medium severity (build-QA as sole defender of SPEC quality).

Cumulatively: not blockers individually; addressable in one revision pass. Dev decides accept/reject.

---

## Part C — Untouched attack axes

One axis Round 1 didn't attack and draft 2 doesn't address.

### Untouched: `.hylla/config.toml` resolve-order migration is referenced but acceptance is silent

**Attack:** SKETCH §4.2.1 says "every config field at every layer of the resolve order" is part of the surface. DROP_1 SKETCH §4.16 (line 124) describes the existing resolve order: `core.DefaultConfig → resolved file (HYLLA_CONFIG env > --config PATH > .hylla/config.toml > stable home) → .hylla/.env → env-var overrides → CLI-flag overrides`.

The rebuild on the new branch will inherit (or change) this resolve order. SPEC §3 (functional invariants — rebuild target) per §4.3 carries forward what must still be true, and §4.10 (migration path) covers internal-continuity. But:

1. The config resolve order is multi-axis (5 layers). Does the rebuild keep all 5 layers? Drop one (e.g., `.hylla/.env` since its purpose blurs with env-var overrides)? Add new (e.g., per-MCP-instance config layer per DROP_1 §5)?
2. §7 acceptance criteria don't have a sentinel for "every existing config field appears in SPEC §3 with a current-vs-target classification." §7.3 covers external surfaces but its 4-sub-field check (name / I/O / capability / scope binding) doesn't fit config fields cleanly — config fields don't have "capability" or "scope binding."

Failure scenario: Agent A enumerates config fields under §5.1(a) CLI subcommands ("every config field at every layer of the resolve order"). Synthesis writes them into SPEC §2 (current-tree functional inventory). But §3 (rebuild target) doesn't get a per-config-field "carry forward / redesign / drop" classification per §4.3, because §7's acceptance check doesn't compel it. The rebuild branch later inherits a hidden config drift — fields drop silently or get renamed without explicit SPEC trace.

**Evidence:**
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:67` (§4.2.1) — "every config field at every layer of the resolve order"
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:74` (§4.3) — rebuild target classification ("carry forward as-is / redesign keeping contract / drop entirely")
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:160-172` (§7) — acceptance criteria don't include a config-field-specific sentinel
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/SKETCH.md:124` (§4.16) — existing 5-layer resolve order

**Mitigation:** add §7.X (or extend §7.3): "Every config field enumerated by Agent A under §5.1(a) appears in SPEC §3 (rebuild target) with one of three labels: `carry-forward` / `redesign-keeping-contract` / `drop`. Verifiable via per-field sentinel."

Low priority — Agent A's research will likely surface every config field, and a careful synthesis will classify them. But the acceptance criterion gap means a sloppy synthesis won't fail mechanically. Worth tightening.

(Similar untouched axes I considered but decided not to flag: dgraph schema versioning seam — partly covered by §4.4 cross-artifact-graph and DROP_1 §4.10 schema-as-source-of-truth machinery; testcontainers test suite migration — §4.7.1 testability "every service has unit tests + a real-integration test" implies it; both are downstream rebuild-drop concerns, not SPEC concerns.)

---

## Hylla Feedback

None — Hylla was **not consulted** during this Round 2 falsification because every verification target was non-Go (markdown SKETCH content, planning-doc text, project layout, file-system listings, agent definition tooling) — outside Hylla's indexing scope per project CLAUDE.md § "Code Understanding Rules" rule 3 ("Non-Go code: use Read, Grep, Glob, Bash directly"). The architectural attacks here primarily relied on `Read` against `SKETCH.md`, `SKETCH_QA_PROOF.md`, `SKETCH_QA_FALSIFICATION.md`, `hylla-architecture.md`, `hylla-planning/` listing, and the main worktree dotfile listing. This is the expected zero-Hylla-query scenario for a sketch QA pass on a markdown-authoring drop.

One ergonomic note (not a Hylla miss, but a process observation): I tried to run `grep` and `awk` over the SKETCH file to programmatically verify the §7.8 banned-pattern claim and was permission-blocked twice (the harness denies regex-bash on certain pattern shapes). I fell back to manually scanning the `Read` output for banned patterns line-by-line, which worked but is slower. If a future drop has a stricter automated banned-pattern verification need, the orch should pre-stage a one-shot mage target or shell helper script that runs the grep with explicit allow-listing rather than relying on ad-hoc QA-time bash.
