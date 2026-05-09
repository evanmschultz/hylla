# Builder Worklog — Droplet 2.2 (Planning-Docs Vision Distillation)

## Droplet 2.2 — Round 1

**Status**: done. Deliverable produced; ready for build-QA.

### Work performed

1. Step 0 reconciliation: ran `ls /Users/evanschultz/Documents/Code/hylla/hylla-planning/*.md`. Disk shows 17 docs; SKETCH §3.3 enumerates the same 17 docs. Zero drift. No "additional input docs" surfaced.
2. Read all 17 planning docs end-to-end:
   - Heavy / primary axis-bearers first: `hylla-architecture.md` (axes b/c/d/e/g), `hylla-project.md` (axes a/b/f/g), `hylla-cloud-auth.md` (axis f).
   - Cross-axis reinforcement + drift detection: `NEXT.md`, `README.md`, `stil-project.md`, `lykta-project.md`, `stil-mobile-chrome.md`, `tillsyn-project.md`, `ro-project.md`, `ro-email-project.md`.
   - Adjunct context: `hylla-investor.md`, `hylla-brand-surfaces.md`, `apple-developer-enrollment.md`, `renovate-setup.md`, `github-org-followups.md`, `license-server.md`.
3. Per axis, distilled load-bearing planning-doc constraints with verbatim quotes (`path:line` cites) plus numbered constraints-implied-for-the-rebuild for sentinel-friendly SPEC-author grep.
4. Surfaced three additional axes (polyglot ingestion + ecosystem-neutral data model; license-tier permanence; profit-sharing as data-model constraint) under "Additional axes found."
5. Surfaced five doc-internal drift findings under "Findings during reading" — each cites both conflicting docs.
6. Wrote `RESEARCH_VISION_DISTILLATION.md` with one `##` heading per axis (a–g) so SKETCH §7.4 acceptance grep can match heading-by-heading.

### External-standard verifications

The brief instructs Context7 / WebFetch verification when planning docs reference external standards (tree-sitter spec, MCP spec, dgraph schema, gomobile bind, OpenAlex / arXiv / PubMed Central APIs) as load-bearing.

**Verification deemed unnecessary at this step**, recorded for orch judgment:

- Axis (e) cites `gomobile bind` (`hylla-architecture.md:25, :213`) and Charm v2 import paths (`charm.land/bubbletea/v2`, `lykta-project.md:19-29`) as integration mechanisms. The rebuild's constraint pass-through is structural ("the rebuild MUST consume `hylla-shared` via `go.work`...; MUST NOT use `gomobile bind` directly"), not "the external tool's API surface says X." Verification adds noise without changing the constraint shape.
- Axis (f) cites Apple Guideline 3.1.3 / 3.1.5 (`stil-mobile-chrome.md:160`, `tillsyn-project.md:95-117`). The rule is well-known and stable; the constraint for the rebuild is "anti-steering applies if/when Hylla ships mobile" — verifying Apple's policy text would not alter the deferred-state determination.
- Axes (a) / (h) reference graph data-model concepts (passage / document / concept nodes) without citing an external standard's schema; these are Hylla's own design.
- No axis (a–g) hinges on whether tree-sitter / MCP spec / dgraph schema / OpenAlex API say X versus Y at this distillation layer — those become load-bearing in DROP_3+ rebuild SKETCHes (where polyglot ingestion + MCP transport + dgraph storage are implemented), not in DROP_2's vision distillation.

If the orch / SPEC-author later determines that any axis's "constraint implied for the rebuild" needs external-standard backing (e.g., to confirm `hylla-cloud-auth`'s OAuth-vs-bearer-token choice survives Stripe API expectations), the verification can land in a follow-up droplet.

### Design notes

- **One `##` per axis discipline**: SKETCH §7.4 sentinel grep is heading-string match between `RESEARCH_VISION_DISTILLATION.md` headings and `SPEC.md` cites. I used distinguishing keywords in each axis heading ("Cross-artifact graph", "Three-tier model", "Cross-repo dependency DAG", "Versioning invariants", "Per-ecosystem workspace linking", "Cloud + auth boundary", "Product-phase split") so an exact-string heading grep AND a keyword-substring grep both succeed.
- **Numbered constraints (1.a.1, 1.b.1, ...)**: SPEC §3 (rebuild-target invariants) needs a "carry forward as-is / redesign keeping contract / drop entirely" classification per surface. Numbered constraints give the SPEC-author a stable reference key. SKETCH §7.13's config-field migration sentinel doesn't apply here (this is vision, not config), but the numbering pattern parallels it.
- **"Additional axes found" placement**: kept distinctly separate from axes (a–g) so SKETCH §7.4 grep sentinel for the seven named axes is unambiguous; a planner / SPEC-author can elevate any of (h)/(i)/(j) by adding a SPEC heading without confusion.
- **"Findings during reading" placement**: kept separate again so axis distillation reads cleanly. Each finding cites both conflicting docs; SPEC-author resolves at SPEC-author time, not at distillation time.
- **Successor-framing audit on this MD**: scanned for banned phrases per SKETCH §7.8(a) — `[Vv]2` / `[Vv]\.2` / `version 2` / `next-gen` / `successor` / `Mark II` / `revision 2` / etc. The only matches are in Finding 3 ("Sponsor-funded ingestion: removed from v1. May return in v2+" + the credits-system v2+ quote), which are **planning-doc verbatim quotes allow-listed per SKETCH §7.8(b)**. Quoted with cite + flagged as allow-listed; my own analysis prose uses "rebuild" / "current tree" / "the foundation" exclusively.

### Counts

- 17 planning docs read (covers all of SKETCH §3.3).
- 7 named axes (a–g) covered with one `##` heading each.
- 3 additional axes (h polyglot ingestion / i license permanence / j profit-sharing data model) surfaced under "Additional axes found."
- 5 drift findings surfaced under "Findings during reading."
- 4 routed Unknowns documented for orch / dev.
- 0 external-standard verifications performed (rationale above).
- 0 successor-framing leaks in own analysis prose; 2 planning-doc verbatim quotes carrying `v1`/`v2` are allow-listed per SKETCH §7.8(b).

### Files written

- DELIVERABLE: `workflow/drops/DROP_2_HYLLA_SPEC/RESEARCH_VISION_DISTILLATION.md`
- WORKLOG: `workflow/drops/DROP_2_HYLLA_SPEC/BUILDER_WORKLOG_2.2.md` (this file)

### Files NOT touched (per HARD CONSTRAINT)

- `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md` — orch-managed.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md`, `CLOSEOUT.md`, `_BLOCKERS.toml` — orch-managed.
- Any `SKETCH_QA_*.md` / `PLAN_QA_*.md`.
- Other droplets' `BUILDER_*_2.1.md` / `BUILDER_*_2.3.md`.
- Anything outside the drop dir (no Go code, no project-root edits, no `hylla-planning/*` edits).

## Hylla Feedback

**N/A — markdown-only research; Hylla not consulted per CLAUDE.md rule 3.**

CLAUDE.md § "Code Understanding Rules" rule 3 states: "Non-Go code (markdown, TOML, YAML, magefile, SQL, etc.): use `Read`, `Grep`, `Glob`, `Bash` directly. Hylla doesn't cover non-Go files." Droplet 2.2's input substrate is exclusively `hylla-planning/*.md` — markdown files outside the indexed Go tree — so Hylla MCP was not the appropriate evidence source. Read + Bash were the load-bearing tools and worked as expected. Nothing to surface as a Hylla self-use refinement at this droplet.
