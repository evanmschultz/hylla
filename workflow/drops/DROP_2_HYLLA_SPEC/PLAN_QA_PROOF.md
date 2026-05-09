# DROP_2 — Plan QA Proof — Round 1

## Verdict

`pass-with-revisions`

Nine of the ten brief checks (P1, P2, P3, P5, P6, P7, P8, P9, P10) pass cleanly with evidence-complete rationale. P4 has one explicit-citation gap (Droplet 2.3 acceptance row does not name `§7.12` the way 2.1 and 2.2 do, even though the brief P4 lists `§7.12` as one of 2.3's required sentinel hooks). The gap is mechanical-only: §7.12 is a synthesis-side heading-coverage sentinel that operates against any stable headings 2.3 produces, and 2.3's acceptance row already requires "One section heading per consumer." So the *output* will support §7.12 mechanically; the *acceptance row* doesn't name it as a hook. Recommend the planner add a one-line edit naming `§7.12` in 2.3's acceptance for parity with 2.1 and 2.2 (low severity; non-blocking).

Decomposition is sound, blocker ledger mirrors `Blocked by:` bullets, no synthesis droplet was emitted, no successor-framing slipped in, no edits outside owned files. Phase 3 may proceed on dev-OK plus the §7.12 mention edit (or accept the gap as documented).

## Findings

### Finding 1: Droplet 2.3 acceptance row does not explicitly name §7.12 as a sentinel hook

- **Severity:** low
- **Summary:** Brief P4 specifies that 2.3's acceptance row hooks `§7.5 (per-consumer) + §7.12 (research-MD coverage sentinel)`. The 2.3 acceptance row at `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:53` cites `§7.5` explicitly ("One section heading per consumer (per `SKETCH.md §7.5` per-consumer sentinel)") but does not name `§7.12`. By contrast, 2.1's row at `PLAN.md:37` cites `§7.3` + `§7.12` + `§7.13`, and 2.2's row at `PLAN.md:45` cites `§7.4` + `§7.12`. The asymmetry is documentation-only — `§7.12` is defined at `SKETCH.md:178` as a heading-string grep sentinel that operates against headings in all three research MDs (`RESEARCH_HYLLA_INVENTORY.md`, `RESEARCH_VISION_DISTILLATION.md`, `RESEARCH_CONSUMER_CONTRACTS.md`), and 2.3's acceptance row already requires stable per-consumer headings — so the droplet's output will support `§7.12` mechanically. The gap is in the acceptance row's named-sentinel inventory, not in the droplet's output shape.
- **Evidence:**
  - `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:53` — 2.3 acceptance row, names only `§7.5` (no `§7.12`).
  - `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:37` — 2.1 acceptance row, names `§7.3` + `§7.12` + `§7.13` (parity reference).
  - `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md:45` — 2.2 acceptance row, names `§7.4` + `§7.12` (parity reference).
  - `workflow/drops/DROP_2_HYLLA_SPEC/SKETCH.md:178` — `§7.12` definition: applies to all three research MDs.
- **Recommendation:** Planner appends a phrase to 2.3's acceptance row matching the 2.1 / 2.2 pattern, e.g. "Each section heading must be stable enough that the `SKETCH.md §7.12` research-MD coverage sentinel can grep against it post-synthesis." One-line edit; no scope change. Alternatively, dev accepts the gap as documented in this finding (the mechanical-coverage rationale above is sufficient for the gate to operate).

### Pass evidence — P1: Required fields present per droplet

- All three droplets carry **State**, **Paths**, **Packages**, **Acceptance**, **Blocked by** rows per `_TEMPLATE/PLAN.md:21-27` schema. Verified at `PLAN.md:32-38` (2.1), `PLAN.md:40-46` (2.2), `PLAN.md:48-54` (2.3). No skipped fields. The `Packages: —` placeholder ("markdown research; no Go package touched") is appropriate for non-Go droplets and is consistent across all three.

### Pass evidence — P2: Acceptance criteria yes/no-verifiable

- 2.1 acceptance is checkable file-by-file: file presence (`RESEARCH_HYLLA_INVENTORY.md` exists), eight-family coverage `(a)`–`(h)` each addressable as headings, sentinel-readiness (`§7.3` / `§7.12` / `§7.13`), Hylla-Feedback subsection presence, size guardrail (decompose if >2k lines). All yes/no.
- 2.2 acceptance: file presence, Step 0 `ls` cross-reference recorded, seven axes `(a)`–`(g)` + "additional axes found" section, verbatim quotes for load-bearing claims, Context7/WebFetch citations for external standards. All yes/no.
- 2.3 acceptance: file presence, five-consumer priority chain `(1)`–`(5)`, per-consumer current-call-shape + target-call-shape + surface + scope binding + capability + data shape, current-tree-vs-redesigned-TUI distinction, skip-list. All yes/no.
- No "etc." / "appropriate" / unnamed-load-bearing fuzz language anywhere in the three rows.

### Pass evidence — P3: Acceptance traces to SKETCH §5.x brief

- 2.1 covers all eight surface families verbatim against `SKETCH.md:97-106` ((a) CLI subcommands, (b) MCP tools, (c) TUI screens, (d) `internal/ports/*` interfaces, (e) public service entrypoints, (f) error contracts, (g) mage targets, (h) non-Go contract artifacts). Per-surface contract dimensions (name / I/O / capability / scope binding / oddities) match `SKETCH.md:106`.
- 2.2 covers all seven axes `(a)`–`(g)` against `SKETCH.md:113-120` (cross-artifact graph, three-tier model, cross-repo DAG, versioning, per-ecosystem workspace linking, cloud + auth, product-phase split). Step 0 re-`ls` requirement captured at `PLAN.md:45` per `SKETCH.md:112`.
- 2.3 covers five-consumer priority chain (`stil-swift` / bubbletea-TUI-chain incl. `lykta` + current `internal/cli/tui/` / solid-astro-electron / `tillsyn` / `ta`) against `SKETCH.md:127-131`. Vocabulary check: 2.3 uses "current-tree TUI surface" and "redesigned TUI with lykta styling" — the SKETCH-mandated vocabulary, NOT "Phase 1" / "Phase 2" framing. Confirmed at `PLAN.md:53`.

### Pass evidence — P5: `_BLOCKERS.toml` mirrors PLAN.md inline `Blocked by:` bullets

- `PLAN.md:38` (2.1), `PLAN.md:46` (2.2), `PLAN.md:54` (2.3) all show `Blocked by: —` (em-dash, parallel-eligible).
- `_BLOCKERS.toml:14-15` carries an empty-blockers comment block and zero `[[blockers]]` rows: `(no [[blockers]] rows — all three immediate children run in parallel)`. Mirrors PLAN.md truth exactly. Comment header at `_BLOCKERS.toml:1-13` correctly explains immediate-children scope and the "no inter-droplet blockers" rationale, consistent with `WORKFLOW.md:69-86`.

### Pass evidence — P6: No synthesis droplet emitted

- Planner section ends at Droplet 2.3 (`PLAN.md:48-54`). No `### Droplet 2.4` heading anywhere. The `## Notes` section (`PLAN.md:56-62`) explicitly documents "Synthesis is orch-direct, not a droplet" and cites `SKETCH.md §6` + `§8.3` for the decision, reaffirming Round-1 + Round-2 sketch-QA outcomes. This matches `SKETCH.md:147-157` (§6 orch-direct synthesis) and `SKETCH.md:187` (§8.3 DECIDED).

### Pass evidence — P7: Sub-drop decomposition evaluation traceable

- Planner's `## Notes` section (`PLAN.md:24`) explicitly explains "Why droplets, not sub-drops": three lanes are one domain concern each, no Go packages are touched, droplet-sizing rule is framed for code work and is dropped for orch-direct markdown synthesis per `SKETCH.md §6`, and the same reasoning applies to the markdown research droplets that feed it. Each droplet's brief in `SKETCH.md §5` already names a per-lane size guardrail.
- Cross-checked against `AGENT_CASCADE_DESIGN.md §5.3` rule: "if a planner node's output contains more than one Go package OR more than one distinct domain concern OR more than ~10 droplets, it must decompose into child planners." Drop 2 has zero Go packages, three distinct domain concerns each owned by one droplet, three droplets total (well below 10). Decomposition rule does not trigger. Evaluation is sound.

### Pass evidence — P8: Successor-framing audit

- Forbidden patterns scanned across `PLAN.md` and `_BLOCKERS.toml`: `[Vv]2`, `[Vv]\.2`, `version 2`, `Hylla 2`, `next-gen Hylla`, `second iteration`, `successor`, `Hylla successor`, `Mark II`, `revision 2`. Zero matches in either file. The planner uses the SKETCH-mandated vocabulary throughout: "rebuild" (drop title, scope, throughout `## Notes`), "current tree" (2.1 acceptance, 2.3 acceptance), "redesigned" (2.3 acceptance), "the foundation" (drop header). No allow-list audit needed — no matches at all.
- Note: the SKETCH file at `SKETCH.md:9` contains the forbidden phrases as a literal rule-statement (allow-listed per the rule's own `(b)` allow-list clause). The planner correctly did not echo those phrases into PLAN.md.

### Pass evidence — P9: Drop header consistency

- Drop-dir `PLAN.md:1` header: "DROP_2 — HYLLA_SPEC (foundational SPEC.md authoring; foundation for the rebuild on a new branch)".
- Project-root `PLAN.md:22` row: `DROP_2 | Hylla SPEC.md (foundational specification for the rebuild on a new branch) | planning | — | workflow/drops/DROP_2_HYLLA_SPEC/`.
- ID matches (`DROP_2`), state matches (`planning`), directory matches, blocked-by matches (`—`). The title prose differs slightly ("HYLLA_SPEC (foundational SPEC.md authoring..." vs "Hylla SPEC.md (foundational specification...") but both convey the same scope. Per `WORKFLOW.md:11-12`, drop-dir naming mirrors the project-root row title in `ALL_UPPERCASE_WITH_UNDERSCORES`; the human-readable content sentence is allowed to vary. Consistent.

### Pass evidence — P10: No edit outside owned files

- `git status --short` shows `M PLAN.md` (project-root) plus the untracked drop dir. The project-root `PLAN.md` diff (`git diff PLAN.md`) shows ONLY the addition of DROP_1 and DROP_2 rows in the drop-tree table — three lines net. These rows are scaffolding-era additions (DROP_1 by an earlier scaffold, DROP_2 by the drop-2 scaffold pass), not authored by this planner. The planner-owned write surface for Phase 1 is `workflow/drops/DROP_2_HYLLA_SPEC/PLAN.md` + `_BLOCKERS.toml` per `WORKFLOW.md` File Lifecycle table; both are inside the drop dir. No edits to `CLAUDE.md`, `WORKFLOW.md`, `SKETCH.md`, the four `SKETCH_QA_*.md` files, `AGENT_CASCADE_DESIGN.md`, or any other file outside the drop dir. Clean.

## Hylla Feedback

N/A — markdown-only review, Hylla not consulted. The target files (`PLAN.md`, `_BLOCKERS.toml`, `SKETCH.md`, `WORKFLOW.md`, `AGENT_CASCADE_DESIGN.md`, project-root `PLAN.md`, `_TEMPLATE/PLAN.md`) are all markdown / TOML and not indexed by Hylla. Per `CLAUDE.md` § "Code Understanding Rules" rule 3, Read / Grep / Glob / Bash were the correct tools and were used directly.
