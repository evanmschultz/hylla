# DROP_2 — Droplet 2.2 Build QA Falsification

## Droplet 2.2 — Round 1

## Verdict

`pass-with-mitigations`

Two counterexamples found — both low-medium severity, neither blocks acceptance. Recommend orchestrator notes them at synthesis time so the SPEC author handles them.

## Counterexamples

### CX-1 — `### Finding N` sub-headings risk inflating the §7.4 sentinel grep

**Severity**: low-medium.

**Attack** (F6 — synthesis-readiness): SKETCH §7.4 verifier is "every section heading in `RESEARCH_VISION_DISTILLATION.md` (one heading per design axis named in §5.2(a)–(g) plus any 'additional axes found') has a matching cite in `SPEC.md` §1/§3/§4/§9/§10/§11. Verifiable: grep heading strings in both files." If the sentinel implementation greps **all** heading strings (any `^##` or `^###`) in the deliverable without filtering to the axis (a–g) + (h/i/j) set, then the five `### Finding N — ...` sub-headings (deliverable lines 418, 422, 426, 434, 438) would each demand a matching SPEC cite — but Findings 1–5 are doc-drift reconciliation notes, **not** design axes the SPEC needs to cite. Result: the sentinel either trips falsely (Finding 1's heading doesn't appear in SPEC.md) or silently passes only if the sentinel is filtered upstream — neither is robust.

**Evidence**:
- Deliverable line 414: `## Findings during reading (drift / inconsistency notes)`
- Deliverable lines 418, 422, 426, 434, 438: five `### Finding N — ...` sub-headings.
- SKETCH §7.4: heading-string grep verifier definition.
- Builder design note at `BUILDER_WORKLOG_2.2.md:37` says findings are "kept separate so axis distillation reads cleanly" — i.e., builder intends them as distinct from axis headings, but the structure doesn't tell a naive grep verifier that.

**Mitigation** (orch-actionable, no rebuild needed):
1. The simplest fix is at SPEC-author/sentinel time: grep ONLY `^## Axis ` headings + `^### [hij]\.` sub-headings inside "Additional axes found". The naming discipline already supports this — every primary axis heading starts with `## Axis (` and every additional axis starts with `### [hij]. `.
2. Alternatively, demote `Findings during reading` to bullets under a single `## Findings during reading` heading (no sub-`###` per finding) — but this is a deliverable revision, not strictly required.
3. Document the sentinel filter in `CLOSEOUT.md` § "Sentinel verifications" so a future re-run doesn't re-discover the issue.

**Why low-medium not blocking**: the deliverable's content is correct; this is a sentinel-implementation hazard, not a content hazard. Orchestrator can resolve at SPEC synthesis time without round 2.

---

### CX-2 — `"v1" / "v2"` in deliverable prose line 432 leans on an allow-list term not literally present in §7.8(b)

**Severity**: low.

**Attack** (F5 — successor-framing leak): deliverable line 432 contains the prose `do NOT propagate "v1" / "v2" framing into the rebuild's own SPEC prose.` The override directive's banned-pattern list is `[Vv]2`, `version 2`, etc. The SKETCH §7.8(b) allow-list names three legitimate-reference categories: (i) planning-doc verbatim quotes, (ii) sketch-QA file body that names forbidden phrases as a rule statement, (iii) `hylla-architecture.md §6.3` "0.x.y forever" context. Line 432 is **prose in a research MD** (not a sketch-QA file, not a verbatim quote, not §6.3 context) that names the forbidden phrases as a rule warning. Functionally equivalent to allow-list category (ii), but textually outside the literal §7.8(b) terms.

**Evidence**:
- Deliverable line 432: `Quote with cite when the SPEC's deferred-features section needs them; do NOT propagate "v1" / "v2" framing into the rebuild's own SPEC prose.`
- SKETCH §7.8(b) allow-list (line 174): names "sketch-QA file body" specifically — not "research MD body."
- Override directive at top of spawn prompt: bans `v2` literally; allow-lists "Planning-doc verbatim quotes" only.

**Mitigation** (deliverable polish, not blocking):
1. Wrap the `v1` / `v2` tokens in inline code fences (`` `v1` `` / `` `v2` ``) so they grep as code-tokens rather than prose words, OR
2. Rephrase: `do NOT propagate the prior-tree-versioning framing into the rebuild's own SPEC prose.` (kills the literal token).
3. Orchestrator self-review (per SKETCH §7.8(b)) explicitly extends the allow-list term (ii) to cover research-MD-body rule restatements at closeout, documenting the extension in `CLOSEOUT.md`.

**Why low not blocking**: the leak is a meta-warning *against* successor-framing, not actual successor-framing of the rebuild. Functionally compliant with the rule's intent; only literally non-compliant with §7.8(b)'s phrase list. Trivial to mitigate.

---

## Attacks attempted and refuted (no counterexample produced)

### F1 — Cross-artifact-graph axis distillation depth: REFUTED

Axis (a) at deliverable lines 33-76 surfaces every load-bearing constraint from `hylla-project.md §"Graph Structure"`: passage / document / concept node trichotomy (lines 41-45 cite `:107-113`); cross-domain traversal as load-bearing capability (lines 47-49 cite `:113`); edges-as-weighted-hypotheses (lines 51-53 cite `:115`); provenance + versioning first-class (lines 55-57 cite `:117`); microplastics example for trajectory-not-snapshot (lines 59-61 cite `:93`); GRAPH-VERSIONING open question (lines 63-65 cite `:417`). Spot-verified all six cites against `hylla-project.md` lines 107-117, 93, 417 — every quote is exact verbatim. Constraints implied (lines 67-75) are well-grounded. Nothing material missed.

### F2 — Missing planning doc: REFUTED

`ls /Users/evanschultz/Documents/Code/hylla/hylla-planning/*.md` returns 17 files (verified). SKETCH §3.3 enumerates 17 docs. Deliverable line 7 reports "17 docs on disk; SKETCH §3.3 enumerates 17 docs; zero drift." Confirmed.

### F3 — Architecture-section nuance preservation: REFUTED

- §1.1 three-tier model — deliverable lines 91-97 quote `hylla-architecture.md:21-27` verbatim; spot-checked against file lines 21-27. Match.
- §4 DAG — deliverable lines 134-163 reproduce the DAG exactly; verified file lines 96-123 match.
- §6.3 versioning — deliverable lines 187-194 quote `hylla-architecture.md:160-163` verbatim plus `NEXT.md:164` reinforcement; verified both. The `x` / `y` / `0` semantics (line 191) is preserved at constraint 1.d.3 (line 200). Match.
- §7 workspace linking — deliverable lines 211-216 quote `hylla-architecture.md:204-207` verbatim; verified. Cross-ecosystem propagation (deliverable lines 219-223) quotes file lines 211-214; verified. Charm v2 paths (deliverable lines 230-241) quote `lykta-project.md:19-29` per cited; constraint 1.e.3 (line 254) carries the "MUST NOT mix legacy v1 paths" rule. No nuance dropped.

One mild gap: §6.4 "TOML over YAML" convention (file line 165-167) is not surfaced as a constraint. But this is a build-time convention, not a rebuild-design vision constraint — fair to omit per SKETCH §5.2 scope guardrail.

### F4 — Drift findings accuracy: REFUTED

All five drift findings spot-verified against the cited lines:
1. Hylla→lykta DAG omission: `hylla-architecture.md:24` says "(future) Hylla TUI"; DAG at lines 96-123 (especially line 103) shows only `lykta ──→ tillsyn (TUI)`. CONFIRMED.
2. `hylla-project.md` predates pivot: `NEXT.md:226` flags it as ⚠️ stale "No Apple-only-now context." `hylla-project.md:122-129` shows architecture diagram with Electron + MCP + HTTP all equal-tier. CONFIRMED.
3. v1/v2 quotes at `hylla-project.md:296,370`: file line 296 reads exactly "Sponsor-funded ingestion: removed from v1. May return in v2+..."; file line 370 reads exactly "This is a v2+ feature noted as a goal..." Both CONFIRMED.
4. `hylla-project.md:170-181` monorepo aspirational: file lines 170-181 contain the aspirational `core/ ingestion/ api/ mcp/ cli/ electron/ tui/ docs/` layout. `hylla-architecture.md:40` says "`hylla` — existing. Connection-discovery system. Desktop only." CONFIRMED.
5. `ro-shared/` → `hylla-shared/`: `NEXT.md:228` flags `ro-email-project.md` as partially stale on this exact point. `hylla-architecture.md §6.5` (file lines 169-171) confirms `ro-shared` does not exist as its own repo. CONFIRMED.

### F5 — Successor-framing leak (outside CX-2): REFUTED

Manual scan of the full deliverable (lines 1-479) for `[Vv]2`, `version 2`, `next-gen`, `Hylla 2`, `second iteration`, `successor`, `Mark II`, `revision 2` produced these matches:
- Lines 428-430: two `> verbatim quote` blocks containing `v1` / `v2+` — allow-listed per §7.8(b) category (i).
- Line 432: prose containing `"v1" / "v2"` — see CX-2 above (allow-list-extension issue, not a substantive leak).
- No matches outside Finding 3 (lines 426-432).

`v1` is NOT on the override directive's banned list (only `v2`/`version 2`/etc. are). The deliverable's own analysis prose uses "rebuild" / "current tree" / "pre-MVP" / "the foundation" exclusively — verified at lines 199, 320, 333, etc.

### F6 — §7.4 sentinel grep robustness: see CX-1 above.

### F7 — External-standard-skip risk: REFUTED

Builder skipped Context7/WebFetch verifications. Spot-checked whether any axis (a–g) constraint hinges on external-standard semantics:
- Axis (e) cites Charm v2 paths from `lykta-project.md:19-29` — but the constraint emitted ("rebuild MUST NOT mix legacy v1 paths") is structural and survives any specific path-string. The exact strings are validated at build time in DROP_3+, not vision time.
- Axis (f) cites `hylla-cloud-auth.md` endpoint surface — these are Hylla's own design, not external standards.
- No dgraph schema fields appear in the deliverable; F7's specific concern about dgraph schema is moot.
- No tree-sitter / MCP spec / OpenAlex / arXiv API fields appear as load-bearing constraints; those land in DROP_3+ rebuild SKETCHes.

Builder's rationale at `BUILDER_WORKLOG_2.2.md:23-30` is sound — verifications would add noise without changing constraint shape at this distillation layer.

### F8 — Cloud+auth boundary depth: REFUTED

Axis (f) at deliverable lines 263-329 captures every load-bearing constraint from `hylla-cloud-auth.md`:
- Hot-path API gate vs license-server distinction (lines 269-276 cite `:1-4`, `:21-22`).
- API-keys-not-signed-tokens rationale (line 280 cites `:80-84`).
- Privacy non-negotiable (line 284 cites `:110-112`).
- Endpoint surface enumeration (lines 288-294 cite `:41-47`).
- Local-vs-hosted boundary binary (lines 300-301 cite `hylla-project.md:131-138`).
- Same-binary verifiability (line 304-305 cite `hylla-project.md:140`).
- Apple anti-steering deferral (lines 313-329 cite `stil-mobile-chrome.md:160-164`).

Six constraints implied (1.f.1 through 1.f.6) cover SPEC §9 needs plus the `hylla-project.md:127-138` zero-network-call invariant. Implementation details (rate-limiting windows, Stripe billing, DB schema, Redis trigger) are correctly excluded — they are cloud-auth's internals, not boundary constraints for the rebuild.

### F9 — "Additional axes found" rigor: REFUTED

All three additional axes spot-verified:
- (h) polyglot ingestion: cites `hylla-project.md:107` (passage node, verified) and `:71` (validated sources, verified at file line 71). Implication well-grounded.
- (i) license permanence: cites `hylla-investor.md:13` (verified at file line 13), `hylla-project.md:194` (verified at file line 194), `hylla-investor.md:168` (verified at file line 168). All exact verbatim.
- (j) profit-sharing: cites `hylla-project.md:312` (verified at file line 312) and back-references axis (a)'s `:117` provenance citation. Sound.

None speculative — each has at least one verbatim load-bearing planning-doc quote with `path:line`.

### F10 — Worklog completeness: REFUTED

`BUILDER_WORKLOG_2.2.md` (67 lines) contains:
- `## Droplet 2.2 — Round 1` heading (line 3).
- Work-performed enumeration (lines 7-17).
- External-standard-verification skip rationale (lines 19-30) — covers F7's concern.
- Design notes covering successor-framing audit + heading discipline + finding placement (lines 32-38).
- Counts including 5 drift findings (line 45) and the v1/v2 allow-list note (line 48).
- Files-written and files-NOT-touched discipline (lines 50-61).
- `## Hylla Feedback` section (line 63) with N/A justification per CLAUDE.md rule 3 (line 65-67).

All required sections present.

### F11 — Routed Unknowns rigor: REFUTED

All four Unknowns (deliverable lines 466-469) examined for "could deeper reading have answered this":
- 1.u.1 Hylla TUI Phase 1/2 — genuine doc-drift between `hylla-architecture.md:24` ("(future) Hylla TUI") and the DAG figure at file lines 96-123. Cannot be resolved by reading further; needs dev-side decision on whether the DAG figure or the platform-tier description is canonical. Properly routed.
- 1.u.2 graph-algorithm SPEC commitment depth — already deferred per SKETCH §8.4. Routing-forward is correct.
- 1.u.3 hylla-cloud-auth Phase 1/2 — `hylla-architecture.md §2` (lines 46-61) does not enumerate cloud-auth in either phase. `hylla-project.md:127-138` describes hosted mode operationally without phase-stamping it. Genuinely ambiguous; properly routed.
- 1.u.4 drift-finding canonical interpretation — pure decision-routing for orch / dev. Cannot be resolved by reading further.

None of the four could have been silently resolved by deeper reading. All four are genuinely routed Unknowns.

---

## Summary

Verdict: `pass-with-mitigations`. Two counterexamples surfaced — both low-severity sentinel/textual-discipline issues, neither a content defect.

Severity breakdown:
- Medium: 0
- Low-medium: 1 (CX-1, sentinel filter risk)
- Low: 1 (CX-2, allow-list-extension textual issue)
- Refuted attacks: 9 (F1, F2, F3, F4, F5, F7, F8, F9, F10, F11 — note F6 is the source of CX-1)

The deliverable survives the 11 attack axes substantively. Orchestrator should resolve CX-1 at SPEC-synthesis time (sentinel filter scoped to axis-headings only) and may resolve CX-2 by either inline-code-fencing the prose tokens or extending the allow-list documentation in `CLOSEOUT.md`.

## Hylla Feedback

**N/A — Droplet 2.2's substrate is markdown only (deliverable + planning docs + sketch).**

CLAUDE.md § "Code Understanding Rules" rule 3 places markdown outside Hylla's indexed scope; falsification work consulted Read + Bash + manual scan exclusively. No Hylla queries attempted, no Hylla misses to surface.
