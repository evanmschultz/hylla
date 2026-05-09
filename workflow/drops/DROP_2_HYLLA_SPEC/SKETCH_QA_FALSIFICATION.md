# DROP_2 — Sketch QA Falsification — Round 1

## Verdict

`fail` — multiple unmitigated counterexamples landed. The sketch's biggest exposures are: (a) Agent C's skip-list and §5.3 priority chain misread `lykta`'s role per `hylla-architecture.md`; (b) Agent B's planning-doc enumeration (§3.3) misses `hylla-planning/NEXT.md` (20k) and `github-org-followups.md` (12k) and `license-server.md` (21k) entirely while duplicating `lykta-project.md`; (c) §7.8 anti-"v2" grep `\bv[12]\b` is shallow against realistic slip patterns and additionally produces false positives on legitimate "v1" historical references in body prose; (d) the SPEC §1 invariant set conflicts with `hylla-architecture.md §6.3` ("0.x.y forever, never go to 1.0") which is itself a load-bearing invariant that Agent B's current brief is not chartered to surface.

`fail` because counterexamples 1, 2, 3, and 5 below each name a concrete failure mode the sketch does NOT mitigate as written. Mitigations are proposed for each; dev decides accept/reject during Phase 3 discuss.

---

## Counterexamples

### Counterexample 1: Agent B's planning-doc enumeration is incomplete and self-contradictory (`high`)

**Attack (F2 + F10)**: §3.3 lists `hylla-project.md`, `hylla-cloud-auth.md`, `hylla-architecture.md`, `hylla-investor.md`, `hylla-brand-surfaces.md`, `apple-developer-enrollment.md`, plus a per-consumer set (`stil-project.md`, `lykta-project.md`, `ro-project.md`, `tillsyn-project.md`, `lykta-project.md`, `ro-email-project.md`, `stil-mobile-chrome.md`). Agent B's brief in §5.2 says "read … plus skim the per-consumer files."

**Failure scenario A — missing files**: Actual ground-truth listing of `/Users/evanschultz/Documents/Code/hylla/hylla-planning/` includes (verified by `ls`):
- `NEXT.md` (20k) — title implies active near-term priorities; NOT in §3.3.
- `github-org-followups.md` (12k) — NOT in §3.3.
- `license-server.md` (21k) — NOT in §3.3, and `hylla-architecture.md §1.2` describes license-server as part of the Hylla, Inc. tooling tier.
- `renovate-setup.md` (4.5k) — NOT in §3.3 (minor; CI config).

`NEXT.md` at 20k is the largest single un-enumerated planning doc. If it carries active prioritization, Agent B reads `hylla-project.md` / `hylla-architecture.md` / `hylla-cloud-auth.md` and silently misses the document the dev maintains as the live priority list.

**Failure scenario B — duplicate**: §3.3 lists `lykta-project.md` twice in the per-consumer enumeration. Agent B reading literally would wonder which is canonical; cosmetic but signals the list was hand-written without verification.

**Failure scenario C — vision content gap**: I verified by reading `hylla-architecture.md` §1.1 + §4 + §6.3 + §6.10 + §7.1 that the architecture doc commits to:
- A three-tier model (platform / tooling / product) governing every Hylla repo.
- A full cross-repo dependency DAG (§4) the SPEC §8 consumer contracts depend on.
- "0.x.y forever, never go to 1.0" (§6.3) — a load-bearing semver invariant that conflicts with the SPEC §1 framing of "rebuild's hard invariants."
- Per-ecosystem workspace linking + cross-ecosystem propagation (§7) — pure-spec concerns.

Agent B's brief (§5.2) reads `hylla-architecture.md` and "distill the cross-artifact graph + concept/category-edge model design intent." The brief steers Agent B toward the cross-artifact-graph axis only. Three-tier model + dependency DAG + 0-major versioning + workspace-linking-and-propagation discipline are NOT named in the brief. Agent B per the brief WILL miss them.

**Evidence**:
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:42-47` — §3.3 enumeration.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:97-101` — Agent B brief, narrowly scoped.
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/` — actual `ls` output: 16 markdown files including `NEXT.md`, `github-org-followups.md`, `license-server.md`, `renovate-setup.md`.
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md:14-89` — three-tier model + repo layout + dependency DAG.
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md:159-163` — "Permanent 0-major versioning … `0` is permanent."

**Mitigation**:
1. Sketch §3.3 enumeration replaced with a literal `ls` snapshot of `hylla-planning/` (with a per-file one-line "what's in it" tag), plus an explicit "if Agent B finds a planning doc not on this list, surface it" instruction.
2. Sketch §5.2 Agent B brief expanded with explicit named axes: "(a) cross-artifact graph + concept/category-edge model, (b) three-tier model + dependency DAG, (c) cloud + auth boundary, (d) versioning invariants (notably 0-major-forever), (e) per-ecosystem workspace linking + cross-ecosystem propagation."
3. Remove duplicate `lykta-project.md` from §3.3.
4. Sketch §4.1 invariants gain an entry "0.x.y permanent versioning per `hylla-architecture.md §6.3`" or explicitly mark as deferred to a future SPEC iteration with rationale.

---

### Counterexample 2: §5.3 Agent C skip-list misclassifies `lykta` (`high`)

**Attack (F3 + F11)**: §5.3 skip-list reads "Skip-list explicitly: `lykta`, `ro-vim`, `laslig`, `research`, `stil-mobile-chrome` unless the planning docs flag them as load-bearing v1 consumers."

`hylla-architecture.md §1.1 line 24` (verbatim, per `Read`):
> `lykta` — Go TUI adapter for stil. **Consumed by Tillsyn TUI and (future) Hylla TUI.**

`lykta` is not skip-eligible. It is the **prescribed Go TUI styling adapter for the rebuild's TUI**, which §5.3's own priority chain ranks second (after Swift). The skip-list directly contradicts the architecture doc the SKETCH itself instructs Agent B to read.

**Failure scenario**: Agent C runs with the skip-list as written. `lykta`'s consumer-contract surface (what it imports from Hylla today, what it would consume from the rebuild's TUI seam) is absent from `RESEARCH_CONSUMER_CONTRACTS.md`. Synthesis droplet authors `SPEC.md §8` per §4.8. The Hylla TUI consumer-contract spec is missing because Agent C correctly skipped lykta per the brief. SPEC §7.5 (acceptance: "every consumer in Agent C's research appears in SPEC §8") passes — because lykta isn't IN agent C's research — but the SPEC is wrong.

This is the textbook acceptance-criterion-passes-but-spec-is-wrong failure mode F5 attacks elsewhere.

Additionally: §5.3's priority order ("Swift first → bubbletea TUI second → solid/astro electron + web third") needs to be cross-checked against `hylla-architecture.md §2` Phase 1 / Phase 2 split. Phase 1 is "Apple-native everything"; `lykta` styling pass is **deferred to Phase 2** (per §2.2). The CURRENT Hylla TUI (`internal/cli/tui/`) is part of Phase 1's existing-product surface (`hylla — Existing — Hylla CLI/TUI Go`, §1.3). The bubbletea-TUI-second priority is plausible but should distinguish "current TUI surface (Phase 1, exists today, must keep working)" from "redesigned TUI with lykta styling (Phase 2)." The SKETCH conflates these.

**Evidence**:
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:103-106` — Agent C brief + skip-list.
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md:24` — lykta load-bearing TUI adapter.
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md:46-62` — Phase 1 / Phase 2 split; lykta styling pass deferred.
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md:40` — `hylla` is "Existing — Hylla CLI/TUI Go."

**Mitigation**:
1. Remove `lykta` from §5.3 skip-list. Move to "primary" alongside `tillsyn` (since lykta is consumed by both Tillsyn TUI and a future Hylla TUI).
2. Sketch §5.3 priority chain rewritten to distinguish "current Phase 1 TUI surface (must keep working)" from "redesigned Phase 2 TUI with lykta styling (consumer-contract baseline only)."
3. Sketch §3.4 sibling-repo enumeration adds `lykta` to the primary-read list and documents its dual-consumer role.

---

### Counterexample 3: §7.8 no-v2 grep is shallow AND produces false positives in body prose (`high`)

**Attack (F7)**: §7.8 acceptance criterion: "No occurrence of 'v2' or 'v1' anywhere in `SPEC.md` text … verifiable via `grep -rn '\bv[12]\b' main/SPEC.md workflow/drops/DROP_2_HYLLA_SPEC/` returning no matches."

**Failure scenario A — slip patterns the regex misses**:
- Uppercase `V1` / `V2` (regex is case-sensitive).
- Concatenations like `v_2`, `v.2`, `v-2` (the `\b` does not match around `_`/`.`/`-` consistently with author intent — `v_2` for example contains no word-boundary between `v` and `_2` because `_` is a word character, so `\bv` matches but `2\b` then doesn't match if followed by a word character).
- Spelled out: "version 2", "the second iteration," "Hylla 2," "next-gen Hylla," "successor."
- Numeric without `v`: "0.2.0," "1.0.0," "0.x.y" — the architecture doc itself commits to "0.x.y forever" (§6.3); the SPEC will reference it; the SKETCH's grep would NOT flag this even though it ARGUABLY fits the no-versioning ethos.
- URL fragments / query strings: `?version=2`, `/v2/`, `api-v2`.
- HTML / markdown attributes if the SPEC ends up rendered: `class="v2"`, `id="v1"`.

**Failure scenario B — false positives on legitimate body prose**: `SKETCH.md` itself, present-tense, uses "v1" multiple times in legitimate historical / Phase-1 contexts the rule was never meant to ban:
- Line 52 — `"the existing internal/cli/tui_* is the v1 TUI"` — "v1" labels the current TUI iteration, not a successor.
- Line 54 — `"unless the planning docs flag them as v1 consumers"` — "v1" labels current consumer set.
- Line 158 — `"if Agent C surfaces a current-tree consumer not on the priority list (e.g. lykta actually uses Hylla heavily), it's a candidate"` (example only — no v1 here, but other lines in §8/§9 have similar context-dependent uses).
- The architecture doc itself uses "v1" in a starting-points-only context (`hylla-project.md "Starting Limits [OPEN QUESTION — numbers are v1 starting points]"`).

If the rule is "no v2 framing for the rebuild as a successor," fine. If the rule is literally "grep `\bv[12]\b` returns zero," then legitimate references to the current implementation as "v1" violate, AND the rebuild can violate by writing "version 2" or "next-gen Hylla" without triggering. The acceptance criterion as written rejects the legitimate uses and admits the unsanctioned ones.

**Evidence**:
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:142-143` — §7.8 acceptance.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:52` — legitimate "v1 TUI" body usage.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:54` — legitimate "v1 consumers."
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-project.md` (paragraph "Starting Limits [OPEN QUESTION — numbers are v1 starting points]") — example of legitimate "v1" usage.

**Mitigation**: Reframe §7.8 in terms of *forbidden semantic patterns*, not literal regex:
1. Define the rule precisely: "the SPEC does not frame the rebuild as a successor to a prior versioned product" — call out specific banned phrases ("v2", "v.2", "version 2", "Hylla 2", "next-gen Hylla", "second iteration", "Hylla successor").
2. Two grep targets: (a) banned-pattern grep across `SPEC.md` returning zero, (b) allow-list audit for any `\bv[12]\b` match that DOES appear, manually reviewed against an allow-list of legitimate historical references (Phase 1 TUI labeled as "v1 surface," etc.).
3. Make the case-sensitivity explicit (`grep -i` or `[Vv]`).
4. Move acceptance from "automated grep returns zero" to "automated grep returns zero banned-pattern matches AND any `[Vv][12]` matches are on the allow-list." This is grep-verifiable but no longer fragile.

---

### Counterexample 4: §7.3 acceptance is name-grep-gameable (`medium`)

**Attack (F5)**: §7.3 reads: "Every external surface from Agent A's `RESEARCH_HYLLA_INVENTORY.md` appears in `SPEC.md` §2 (functional inventory). Verifiable: grep for surface-name strings in both files."

**Failure scenario**: Agent A's inventory lists `hylla.search` with input contract, capability tier, scope-binding behavior. Synthesis droplet writes SPEC §2.2 with the line "- `hylla.search`" (just the name). Grep passes (`hylla.search` is in both files). Spec is missing the input contract, capability tier, scope-binding behavior — the parts that make it a *contract*. §7.3 is satisfied; spec is hollow.

This is the trivially-gameable-acceptance-criterion failure §4.4 of `AGENT_CASCADE_DESIGN.md` warns about.

**Evidence**:
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:138` — §7.3 acceptance.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:64-71` — §4.2 contract elements per surface (input/output, capability tier, scope binding, etc.).

**Mitigation**: §7.3 strengthened to "Every external surface from Agent A's `RESEARCH_HYLLA_INVENTORY.md` appears in `SPEC.md` §2 with at least: name, current-behavior input/output contract, capability-tier classification, and scope-binding behavior. Verifiable: a sentinel test that for each surface name in `RESEARCH_HYLLA_INVENTORY.md`, the corresponding `SPEC.md §2` entry contains the four sub-fields." Same uplift for §7.4 (vision claims in §4 / §9) and §7.5 (consumers in §8).

---

### Counterexample 5: §4 SPEC outline IS a methodology commitment despite §1.6 deferral (`medium`)

**Attack (F13 + F6)**: §1.6 reads: "Methodology research + CLAUDE.md / WORKFLOW.md edits for spec-driven dev are **deferred** per dev decision during scoping; the rebuild authors against SPEC.md under current cascade rules until the dev runs that initiative separately." §10 reiterates "Spec-driven-development methodology research — deferred per dev decision."

§4.1 through §4.12 prescribe **exactly** which 12 sections SPEC.md will contain, with explicit per-section content commitments (mission + invariants → functional inventory current → functional invariants rebuild → cross-artifact graph → capability axes → polyglot tree-sitter → quality bars → consumer contracts → cloud + auth → migration → out-of-scope → references). §7.2 acceptance: "section count exactly matches."

That IS a methodology — a 12-section, contracts-first, invariants-stated, consumer-listed, deferred-tagged shape. By definition, choosing which 12 sections to require IS spec-driven-development methodology work. §1.6 says it's deferred; §4 commits anyway.

**Failure scenario**: Dev later runs the spec-driven-dev methodology initiative. The methodology produces a different shape (say, GitHub Spec Kit's `requirements/design/tasks` triple per RFC; or a strict OpenAPI-for-MCP per the MCP spec). DROP_2's SPEC.md, written under the §4 12-section shape, must be re-formatted. §8.7 acknowledges this ("If dev later runs the methodology drop and adopts e.g. GitHub Spec Kit, SPEC.md gets retro-formatted at that time") — so the cost is recognized but the framing is wrong: §1.6 calls it "deferred"; the SPEC structure says "decided informally now and re-formatted later."

**Evidence**:
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:22` — §1.6 deferral statement.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:62-84` — §4.1-§4.12 12-section commitment.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:136` — §7.2 "section count exactly matches" — locks the methodology choice into acceptance.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:159` — §8.7 explicit acknowledgement of retro-format cost.

**Mitigation**:
1. Reframe §1.6 / §10 as "methodology adoption deferred; the §4 outline below is an *interim* spec shape chosen to be content-equivalent across plausible methodologies (Spec Kit, RFC-style, OpenAPI-for-MCP). Each section is content-tagged so retro-formatting is mechanical."
2. Add to §11 References the candidate methodologies considered (GitHub Spec Kit, RFC 7322 / IETF spec style, MCP spec format) — even if rejected, naming them shows the §4 shape was chosen against alternatives.
3. §7.2 acceptance softens: "SPEC.md contains the §4 content domains" rather than "section count exactly matches" — so retro-formatting doesn't break the acceptance check.

---

### Counterexample 6: Agent A's brief misses non-Go surface families (`medium`)

**Attack (F1)**: §5.1 Agent A brief: "enumerate every external surface in committed Hylla Go code (CLI / MCP / TUI / ports / services / errors / mage targets). Hylla MCP first … fallbacks to Read / Grep / Bash."

**Failure scenarios**:

(a) **`magefile.go`** — at repo root, NOT in `internal/`. `mage -l` confirms 19+ targets including `bootstrap`, `build`, `check*` (default), `checkPkg`, `dev`, `dgraph:*` family (8 sub-targets), `fix`, `inspect`, `install`, `integration`, `ui:golden`, `ui:vhs`. Hylla MCP DOES index magefile (verified: keyword search returned `Integration` and `CheckPkg` under `magefile.go`), so it's reachable via Hylla — but the brief doesn't tell Agent A how to enumerate them as a *surface family* (the dgraph subcommands are an entire CLI-as-mage-target surface, not just N independent targets). The dgraph instance lifecycle (clean / destroy / list / logs / reset / start / stop / help) is exposed only via `mage dgraph:*` — a documented dev surface that consumers depend on.

(b) **TUI internal models** — `internal/cli/tui/` actually has very large model files: `chat.go` (205k), `graph_explorer.go` (133k), `inspect_screen.go` (47k), `app.go` (42k), `inspect_version_screen.go` (28k). §4.2.3 says "every screen / model / message in `internal/cli/tui_*`" — but `tui_*` is the wrong path glob (the actual path is `internal/cli/tui/`, no underscore/wildcard pattern matching the legacy `tui_adapter.go` etc. naming). Brief and outline drift on path conventions. Worse, "every model/message" at the size of `chat.go` (205k LOC) is an enormous surface — the brief's "if research grows past ~2k lines of MD, decompose" guardrail (§5.1) probably will fire, but the brief gives no guidance on what to PRIORITIZE if size forces decomposition (which screens are external-contract-bearing vs. internal helpers).

(c) **Error sentinels / typed errors** — `internal/cli/errors.go` exists; `internal/cli/tui/errors.go` exists (691 bytes); per §4.2.6, error contract is part of the surface. But sentinels can also live as private vars in package files, not necessarily named `errors.go`. The brief doesn't tell Agent A to grep for `errors.New` / `fmt.Errorf` patterns / typed `*Error` structs across `internal/`. Hylla MCP returns these via `hylla_search_keyword`, but the surface family "what sentinels / typed errors does each public method's contract expose to callers" is itself the contract; current brief implies enumerating only `errors.go` files.

**Evidence**:
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:92-96` — Agent A brief.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:67-71` — §4.2.3 / §4.2.6 / §4.2.7 surface-family scope.
- `mage -l` output verifies 19+ targets including dgraph sub-commands.
- `ls internal/cli/tui/` confirms `chat.go` 205k, `graph_explorer.go` 133k, etc.
- `ls internal/` confirms `internal/cli/tui/` (no underscore-glob shape).

**Mitigation**:
1. §5.1 Agent A brief: explicit per-surface-family decomposition guidance: "(a) CLI subcommands — `cmd/hylla` + `internal/cli/commands.go` + flag wiring; (b) MCP tools — `internal/cli/mcp_tools.go registerTools` enumeration; (c) TUI screens — list of Bubble Tea models with public-state shape only, NOT internal helpers; (d) `internal/ports/*` interfaces — every method on `StoragePort`, `LedgerPort`, `Logger`, `EnrichmentPort`, `GitPort`, `LSPPort`, `ParserPort`; (e) public service entrypoints; (f) error contracts — typed errors + sentinels exported AND those returned by public methods even if private; (g) mage targets — full `mage -l` enumeration with per-target capability description."
2. Path glob fix: §4.2.3 + §3.1 use `internal/cli/tui/` (no `_*`).
3. Decomposition guidance: if research grows past ~2k MD, prioritize CLI / MCP / ports / mage (external-contract surfaces) over TUI (consumer-of-services) and errors (depends on the public methods enumerated by other families).

---

### Counterexample 7: Agent B tool list missing external-semantics calls (`low`)

**Attack (F9)**: §5.2 Agent B tools: "Read + Grep + Bash. Hylla MCP not relevant for non-Go markdown."

**Failure scenario**: `hylla-architecture.md §5.3` references `stil/dist/bindings/bridge-protocol.json` — a typed message names + payload schemas contract for native↔web bridge calls (Capacitor plugins, WKScriptMessageHandler, Electron preload, Tauri, GTK WebKitGTK message handlers). `hylla-project.md` references tree-sitter, MCP spec, dgraph schema, gomobile bind, OpenAlex / arXiv / PubMed Central APIs. These are external standards. Agent B distilling vision constraints needs to verify external-spec compatibility: e.g., "does the MCP spec actually support stdio-native dynamic config?" or "is `gomobile bind` constraint compatible with the rebuild's no-CGO claim?" Read+Grep+Bash on local files cannot answer those.

**Evidence**:
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:99` — Agent B tool list.
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-architecture.md:139-143` — bridge-protocol.json reference + cross-stack consumers.
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-project.md:122-129` — architecture diagram referencing dgraph, MCP, electron, custom Go pipeline.
- `/Users/evanschultz/Documents/Code/hylla/hylla-planning/hylla-project.md:160` — `modernc.org/sqlite` (no-CGO sqlite); `gomobile` is implied via the architecture doc's xcframework reference.

**Mitigation**: §5.2 tool list extended to "Read + Grep + Bash + WebFetch + Context7 (for tree-sitter spec, MCP spec, dgraph spec verification)." Brief gains an instruction: "if a planning doc references an external standard, verify it via Context7 or WebFetch before treating it as a load-bearing constraint; capture the citation in `RESEARCH_VISION_DISTILLATION.md`."

---

### Counterexample 8: Synthesis-droplet sizing exceeds AGENT_CASCADE_DESIGN's per-domain rule (`medium`)

**Attack (F8)**: §6 says synthesis droplet 2.4 produces SPEC.md (~800-1500 lines per §9.4) covering 12 distinct sections from §4. `AGENT_CASCADE_DESIGN.md §5.3` rule: "if a planner node's output contains more than one Go package OR more than one distinct domain concern OR more than ~10 droplets, it must decompose into child planners instead of emitting droplets directly."

12 SPEC sections are 12 distinct domain concerns: mission / inventory / target / cross-artifact graph / capability axes / polyglot tree-sitter / quality bars / consumer contracts / cloud+auth / migration / deferred / references. Even granting that "sections of one markdown file" stretches the §5.3 "domain concern" definition (it was written for code), the principle survives: SPEC §4 (cross-artifact graph) and SPEC §6 (polyglot tree-sitter) are individually load-bearing greenfield design axes per the SKETCH itself (§4.4 "the rebuild's most novel design axis"; §4.6 "the single biggest greenfield design axis"). One 800-1500-line synthesis droplet bundles two single-biggest-design-axis concerns plus 10 others.

`DROP_1_MCP_SERVICE_LAYER/SKETCH.md §6.7.6` — "Sub-drop decomposition is MANDATORY; the cut is the planner's call" — applied AGENT_CASCADE_DESIGN.md §5.3 to a 5-source-file refactor and forced decomposition. By the same rule, DROP_2's synthesis IS a candidate for sub-drop decomposition (e.g., `2.4.a` SPEC §1-3 mission + inventory + invariants, `2.4.b` SPEC §4 cross-artifact graph, `2.4.c` SPEC §5-6 capability axes + polyglot, `2.4.d` SPEC §7-8 quality + consumers, `2.4.e` SPEC §9-12 cloud + migration + deferred + references).

§8.3 declares synthesis is orch-direct, not builder-spawn. That is its own decision (see Counterexample 9). Independent of WHO authors, SHOULD it be one droplet vs sub-decomposed?

**Evidence**:
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:121-128` — §6 synthesis droplet description.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:168` — §9.4 sizing estimate.
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:73,75` — §4.4 + §4.6 designate cross-artifact-graph and polyglot tree-sitter as "single biggest" design axes.
- `AGENT_CASCADE_DESIGN.md:144` — §5.3 decomposition rule.
- `workflow/drops/DROP_1_MCP_SERVICE_LAYER/SKETCH.md` post-revision §6.7.6 — sub-drop decomposition mandate applied to refactor work.

**Mitigation**:
1. §6 synthesis SPLIT into sub-droplets with explicit decomposition: 2.4.a (intake + §1 invariants), 2.4.b (§2 functional inventory current), 2.4.c (§3-4 invariants rebuild + cross-artifact graph), 2.4.d (§5-6 capability axes + polyglot), 2.4.e (§7-8 quality + consumers), 2.4.f (§9-12 cloud + migration + deferred + references).
2. Each sub-droplet has its own acceptance + appears in `_BLOCKERS.toml`. Sub-droplets serialize on shared `SPEC.md` write (only one writer at a time).
3. Alternative: if dev wants one synthesis droplet, mark it `irreducible: true` per AGENT_CASCADE_DESIGN.md §2.3 with an explicit justification — "SPEC narrative coherence requires single-pass authoring" or similar.

---

### Counterexample 9: Orch-direct authoring loses fresh-context falsification leverage (`medium`)

**Attack (F4)**: §8.3 + §6.3 commit synthesis to orch-direct authoring. Rationale: "faster + saves a hop."

**Failure scenario**: The orch has been deep in scoping conversation (this very chat), reading research findings, and authoring the SKETCH. By the time §6.3 fires, the orch has internalized assumptions that won't surface as explicit prose. A fresh builder reading only `RESEARCH_*.md` files + `SKETCH.md` would notice gaps the orch's hindsight covers silently. The §6.4 build-QA pair (sibling QAs) attacks the SPEC.md content — but the QA agents are themselves spawned with the same drop-context the orch authored.

The asymmetry the cascade earns from builder-spawn-over-orch-direct is **fresh context isolation**: a builder agent invoked with only the narrowly-scoped artifact set genuinely cannot cheat by remembering scope decisions made in chat. Orch-direct gives that up.

§8.3 itself acknowledges the trade: "Alternative: spawn a `go-builder-agent` with markdown-only scope. Orch-direct is faster + saves a hop; builder-spawn is more consistent with cascade discipline." The SKETCH leans orch-direct without resolving the trade-off. The cascade discipline argument is stronger than "saves a hop" — orch-direct cannot generate the same fresh-context evidence stream a builder would.

This is not a blocker; it's a cascade-discipline regression that DROP_1's sketch did NOT make (DROP_1 routes everything through builders).

**Evidence**:
- `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:125,155` — §6.3 + §8.3 orch-direct commitment.
- `CLAUDE.md` § "Orchestrator-as-Hub": "Every code change — every single one — goes through a builder subagent." Markdown is excluded, but the rationale (fresh-context isolation) applies regardless of language.
- `AGENT_CASCADE_DESIGN.md §1` — "Failure is local. A broken droplet invalidates one droplet's worth of context, not a whole drop." Orch-direct expands the failure blast radius (the whole orch session is the context).

**Mitigation**: §6 + §8.3 reverse to builder-spawn (markdown-scope `go-builder-agent`). Orch supplies the spawn prompt + research-MD references; builder authors SPEC.md afresh. Sibling QA pair attacks the builder's draft. Cascade discipline is preserved.

If dev still prefers orch-direct, document the trade-off in §6 explicitly: "Orch-direct authoring is chosen against the cascade-discipline default for narrative coherence. Mitigation: post-authoring, spawn a fresh research-agent to read SPEC.md cold and write a 'cold-read findings' MD; QA pair attacks both SPEC.md and cold-read findings."

---

## Hylla Feedback

I queried Hylla for two concept axes and recorded results:

- **Query**: `hylla_search_keyword` with `query="errors.New ErrNotFound sentinel"`, `fields=["content"]`. **Returned**: zero error-sentinel hits — only matched `magefile.go` `Integration` and `CheckPkg` (off-topic). Keyword search across `content` for an idiomatic Go phrase did not surface the intended `internal/core/errors.go` / similar sentinels.
  - **Missed because**: hypothesis — keyword score privileged `magefile.go` declarations matching "Integration" / "CheckPkg" via tail_symbol over actual `errors.New(...)` content matches in `internal/`. Either the indexed `content` field is summary-shaped, or my multi-token query was treated as OR-of-tokens and `Integration` happened to land in `magefile.go`.
  - **Worked via**: I deferred — falsification didn't strictly need an exhaustive sentinel listing, and the architectural attack stands on the planning-doc + sketch evidence I had. For a fuller answer I would have used `LSP` symbol search or `Read` on `internal/core/errors.go` (file does not exist by that exact name; sentinels live across `internal/cli/errors.go` and `internal/cli/tui/errors.go` per `ls`).
  - **Suggestion**: a Hylla recipe / cookbook entry for "find idiomatic-Go error sentinels in an artifact" — likely needs a `node_type=block` + `block_kind=var` + content-pattern filter for `errors.New(` or `fmt.Errorf(` rather than an unscoped keyword query.

- **Query**: `hylla_search` (vector mode) with `query="TUI Bubble Tea model message screen"`. **Returned**: error — `vector or query_text is required`. The hybrid `hylla_search` schema requires either an embedding `vector` or a `query_text` field even when `query` is provided. Schema gotcha matches `CLAUDE.md` § "Hylla Query Hygiene" warning.
  - **Missed because**: schema gotcha — `query` alone insufficient; hybrid needs `query_text` to feed embedding step.
  - **Worked via**: deferred (TUI surface confirmed via `ls /Users/evanschultz/Documents/Code/hylla/hylla/main/internal/cli/tui/`).
  - **Suggestion**: Hylla `hylla_search` could either auto-fill `query_text := query` when `vector` is unset, or return a clearer error message naming the exact missing field. Current error reads as if `vector` is also acceptable, but provides no embedding model — a tighter error like "vector mode requires either `vector` (length N) or `query_text` (will embed via default model)" would save a round-trip.

Two misses; both followed the project CLAUDE.md "one Hylla shot per axis, then fall back" rule and were absorbed without grinding. The architectural attacks here primarily relied on `Read` / `ls` against planning docs (non-Go, Hylla-out-of-scope) and the SKETCH itself, where Hylla isn't the right tool.
