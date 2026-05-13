# 5.3 Research — File Update Tracker

**Purpose**: durable record of EVERY file affected by DROP_5.3 research findings + dev decisions. No lingering stale context.

**Lifecycle**: created 2026-05-13 at TME-audit + plan-QA R1 + dev-directed deep-research phase. Updates appended as each phase lands. Never `git rm`d.

---

## Research streams (all returned)

| Stream | Agent | Model | Status | Output path |
|---|---|---|---|---|
| A — DGraph v25 dep-tracking shape | `go-research-agent` | opus | **completed 2026-05-13** | `RESEARCH/dgraph_v25_dep_shape.md` |
| B — Unstructured doc parsing libraries | `go-research-agent` | opus | **completed 2026-05-13** | `RESEARCH/doc_parsing_libs.md` |
| C — Current Hylla schema/design audit | `go-research-agent` | opus | **completed 2026-05-13** | `RESEARCH/hylla_audit.md` |
| D — ta polyglot requirements + library readiness | `go-research-agent` | opus | **completed 2026-05-13** | `RESEARCH/ta_polyglot_summary.md` (§A body extracted to `POLYGLOT_REQUIREMENTS_FOR_TA.md`) |
| E — ID-gen + parent_id + tail_symbol | `go-research-agent` | opus | **completed 2026-05-13** | `RESEARCH/id_gen_and_pointers.md` |

---

## Major corrections surfaced by research

- **Stream A correction**: prior analysis (mine + plan-QA twins) said "current Hylla has no `@facets`" based on schema-file alone. **WRONG.** Current Hylla uses `@facets` at the storage-adapter layer (`storage.go:515-526, 546-561, 829, 951, 2942-2969`). Facets aren't declared in DGraph schema — they're mutation-time edge attributes. **`@facets(eq(...))` FILTER syntax remains UNKNOWN** — Stream A §6.1.
- **Stream B correction → dev pivot**: original recommendation was goldmark + ta-as-MCP-client composition. Dev rejected ("ta IS the lib path") — ta becomes versioned `go mod` consumable with internal→pkg restructure (Stream D §8). Backport-into-ta REJECTED as massive build. Goldmark used internally as ta's CommonMark parsing engine; not as direct hylla-next dep.
- **Stream C correction**: 13 structural flaws in current Hylla. Flagship: `next/internal/ports/parser.go:5-13` imports `golang.*` — hexagonal violation at port boundary. The "polyglot foundation" claim is structurally false at the port boundary today. Fix is DROP_6+ precondition.
- **Stream D blocker**: cross-repo write to `ta/main/POLYGLOT_REQUIREMENTS.md` blocked by sandbox even with explicit dev authorization. **Workaround applied**: `POLYGLOT_REQUIREMENTS_FOR_TA.md` written at polyglot-foundation root; dev moves to ta/main/ manually.
- **Stream E correction on dev's stated facts**: 
  - dev said "parent_id isn't in old hylla" — **empirically false** (schema line 19 declares it). Direction is CONTAINMENT (child→container), NOT inbound-deps. Dev's concern about "children tracking what uses them" is a DIFFERENT axis (handled by `code.depends_on @reverse`). **KEEP parent_id**.
  - dev assumed "tail_symbol is just last part of dot-notated id, doesn't need another field" — substance correct (`core.TailSymbolForID` IS a pure function), but practical correction: field exists for `@index(term)` fast token-search hot path; separator is `/` (forward slash) not `.`. **KEEP field + move derivation to per-language adapter contract.**
  - dev said code ID-gen is "TRULY deterministic NO MATTER language" — **partial truth**. Algorithm IS pure-deterministic. Input ontology IS Go-shaped (`internal/lang/go/ids.go:14-21` takes Go-specific `Definition`, uses `path.Join`). Per-language `IDBuilder` lands in DROP_5b retroactive.

---

## Files affected by research findings — action list

### Worktree-root authoring files

| File | Affected by | Status | Notes |
|---|---|---|---|
| `SPEC.md` | All 5 streams | **PENDING 5.3 BUILDER** | Builder edits SPEC.md during Phase 4. Not orch-direct. PLAN R2 A-bullets define gates. |
| `POLYGLOT_GDD_DESIGN_NOTES.md` | All 5 streams | **PENDING orch-direct** | Part XIX revise (refined-hybrid); NEW Part XX (doc-side parsing strategy via ta-as-library). Surgical updates in next orch turn. |
| `REFINEMENTS.md` | All 5 streams | **PENDING orch-direct** | Add post-MVP items: ta-as-library §8 restructure tracking, academic-PDF gap, format defer set, hexagonal violation fix, CLI monolith decomp, comment-shape decomp. Surgical update next turn. |
| `POLYGLOT_REQUIREMENTS_FOR_TA.md` | Stream D | **landed 2026-05-13** at polyglot-foundation root | Dev moves to `/Users/evanschultz/Documents/Code/hylla/ta/main/POLYGLOT_REQUIREMENTS.md` manually. |

### DROP_5.3 sub-drop files

| File | Affected by | Status | Notes |
|---|---|---|---|
| `DROP_5.3_.../SKETCH.md` | All 5 streams | **R3 LANDED 2026-05-13** | Clean rewrite; supersedes R2 in full. 16 sections + 50 sentinels + 25 LOCKS. R2 in git history. |
| `DROP_5.3_.../PLAN.md` | All 5 streams | **PENDING planner R2 subagent (dispatched 2026-05-13)** | Planner subagent absorbs R1 + plan-QA findings + research findings into clean R2. |
| `DROP_5.3_.../OWNERSHIP_CONTRACT.md` (container) | All 5 streams | **PENDING orch-direct** | Cross-sub-drop boundary updates: DROP_5b retroactive scope expansion (code.Block decomp, IDBuilder, hexagonal fix); DROP_5c new sub-drop for hexagonal fix OR DROP_5b retroactive (dev decides). Surgical update next turn. |
| `DROP_5.3_.../RESEARCH/ta_inspiration_history.md` | Per dev §6.7 supersede | **PENDING orch-direct** | Archive of existing SPEC §6.7 ta-patterns content before builder removes from SPEC. Surgical update next turn or as part of build phase. |

### Sibling sub-drops (retroactive via DROP_5b OR new DROP_5c)

| File | Affected by | Status |
|---|---|---|
| `DROP_5.1_.../SKETCH.md` + `PLAN.md` | Streams A, B, C, D, E | Tracked for DROP_5b retroactive: doc-side adapter ports (md via ta-pkg/backend/md + record; pdf via pdfcpu wrap; docx via nguyenthenguyen/docx pending license; txt via stdlib); per-language `DepManifestParser` + `StdlibDetector` ports; per-language `IDBuilder` port; `code.Block` decomp into language-neutral core + per-language extension types. |
| `DROP_5.4` / `5.5` / `5.6` / `5.7` (not yet scaffolded) | Pending scaffold | 5.7 absorbs §1.1.17 full clauses + §7 execution model integration. 5.6 owns concept canonical-ID + algo registry. 5.5 owns config cascade. 5.4 owns GDD primitives + file_write_mode. |
| `DROP_5b` retroactive | All streams | Scope expanded: doc-side ports, IDBuilder ports, code.Block decomp, hexagonal violation fix, `[FUTURE §X]` marker resolution. |
| `DROP_5c` (NEW; possible) | Stream C flagship | Dedicated sub-drop for hexagonal violation fix IF DROP_5b retroactive doesn't absorb it. Dev decides. |
| `DROP_6+` | All streams | First real Go code drop (Logger slog port per existing plan). Polyglot precondition: hexagonal violation must be fixed first. |
| `DROP_16+` per-format adapter drops | Stream B, D | Per-format adapters consume ta `pkg/` packages: `internal/lang/md/`, `internal/lang/pdf/`, `internal/lang/docx/`, `internal/lang/txt/`. Doc-side concrete predicate enumeration for `doc.*` / `concept.*` / `paper.*` types. |

### Cross-org files (org-controlled, READ-ONLY for hylla-next research)

| File | Affected by | Status |
|---|---|---|
| ta repo at `/Users/evanschultz/Documents/Code/hylla/ta/main/` | Stream D | ta-as-library path requires §8 internal→pkg restructure. Documented in `POLYGLOT_REQUIREMENTS_FOR_TA.md` §8. ta-owner decides scope/timing. Dev moves the requirements doc to ta/main/POLYGLOT_REQUIREMENTS.md manually. |

### Cross-format library license verifications

| Library | Affected by | Status |
|---|---|---|
| `pdfcpu` | Stream B + D | Pending license verify (likely Apache 2.0). DROP_16+ owner verifies before adoption. |
| `nguyenthenguyen/docx` | Stream B + D | Pending license verify. DROP_16+ owner verifies. |
| `yuin/goldmark` (indirect via ta) | Stream B + D | Pending license verify (high confidence MIT). |
| `unioffice` | Stream B + D | REJECTED — commercial metered-key per Context7 quote. Not adopted. |
| `evanmschultz/laslig` (ta dep) | Stream D | Pending license verify (also evanmschultz-owned). |
| `odvcencio/gotreesitter` (ta dep) | Stream D | Pending license verify. |

### Research artifacts (durable, never `git rm`d)

| File | Status |
|---|---|
| `RESEARCH/FILE_UPDATE_TRACKER.md` | THIS file — updated 2026-05-13 (R3 SKETCH landed phase) |
| `RESEARCH/dgraph_v25_dep_shape.md` | committed |
| `RESEARCH/doc_parsing_libs.md` | committed |
| `RESEARCH/hylla_audit.md` | committed |
| `RESEARCH/ta_polyglot_summary.md` | committed |
| `RESEARCH/id_gen_and_pointers.md` | committed |
| `RESEARCH/ta_inspiration_history.md` | **pending archive** — current SPEC §6.7 ta-patterns content moves here when builder rewrites §6.7 during Phase 4 |

---

## Phase status (2026-05-13)

- ✅ Research streams A-E completed.
- ✅ SKETCH R3 clean rewrite landed (this turn).
- ✅ `POLYGLOT_REQUIREMENTS_FOR_TA.md` landed at polyglot-foundation root (dev moves manually).
- ⏳ PLAN R2 — planner subagent dispatched this turn (background).
- ⏳ Surgical updates to design notes / REFINEMENTS / OWNERSHIP_CONTRACT — orch-direct next turn after planner returns.
- ⏳ QA twins (completeness verification) — dispatched after planner returns + surgical updates land.
- ⏳ SPEC.md amendments — Phase 4 builder work; AFTER plan-QA R2 passes.

---

## Update protocol

After each phase lands:

1. Orch reviews changes.
2. Orch updates "Status" columns above per file edit.
3. Orch identifies any NEW files surfaced and adds rows.
4. After all phases close: this tracker carries the audit trail; never `git rm`d.
