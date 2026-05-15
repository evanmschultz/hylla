# DROP_5.5 — Config cascade + MCP config surface

**State:** planning
**Blocked by:** 5.4 (closed 2026-05-14 — `file_write_mode` semantics live in §1.1.3 / §3.1.3; 5.5 commits cascade storage for tuple knobs)
**Paths (expected):** `SPEC.md` (worktree root; markdown-only amendments)
**Packages (expected):** — (no Go code)
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5.5 row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-14
**Closed:** —

## Scope

Amend `SPEC.md` to land:

- **NEW §3.1.X "Configuration cascade"** — 7-layer L0 compile-time → L6 per-spawn-ephemeral; most-specific wins; TOML-canonical + DGraph-mirror with `version_start/version_end`.
- **NEW §1.1.15** hard invariant — config canonical TOML + git-trackable; DGraph mirror read-only-queryable; SQLite explicitly NOT used (already §1.1.13, but config-specifically restated as an invariant).
- **NEW §5.X MCP config surface** — `hylla.config.show` + `hylla.config.reload` + `shadow.config.isolate`; NO `hylla.config.set` in MVP; future L4.5 runtime-overrides + validation surface scoped as forward-pointer.
- **§3.1.6 graph-registry** confirm `[graphs.<key>]` sections are L3 home (cascade layer pinning).

Source-of-truth inputs:

- `POLYGLOT_GDD_DESIGN_NOTES.md` **Part XIV** — canonical design content for config cascade + MCP config surface.
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` — 5.5 owns L0-L6 cascade + MCP config surface + §1.1.15 invariant. Cross-cuts: 5.4's `file_write_mode` semantics anchor here; 5.7's concurrency tuple sub-axes (concurrency_max / dispatch_priority / tenant_id) store here; `models.<algo_id>` keypath family declared here per OWNERSHIP_CONTRACT row 77; algo registry per-tenant scoping references here from 5.6.
- `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` — DROP_5 container §1.1.X slot table (§1.1.15 reserved for 5.5).

After 5.5, SPEC has formal 7-layer config cascade + canonical-TOML invariant + MCP config surface + `models.<algo_id>` storage commitment + tuple knob storage for 5.4/5.7 additions.

## Planner

Single droplet decomposition, matching 5.1.1/5.2.1/5.3.1/5.7.1/5.4.1 precedent. One builder round touches SPEC.md at five insertion/amendment points. R2 absorbs: CE1 (DROP-ID leak → generic forward-pointer), CE2 (sentinel §14.36 count 1→2), CE3 (§6.11.2 stale bracket → 5th site), mental-model shift to tool-keyed cascade namespace per OWNERSHIP_CONTRACT §6.5.

### Droplet 5.5.1 — SPEC.md amendments: config cascade + §1.1.15 + §5.11 + §3.1.6 confirmation + §6.11.2 bracket closure

| Field | Value |
|---|---|
| State | todo |
| Paths | `SPEC.md` |
| Packages | — (markdown only) |
| Blocked by | — (sole droplet) |

**Builder action sequence (5 insertions/amendments, in order):**

1. **Append §3.1.6 confirmation** — append one sentence to the existing §3.1.6 bullet confirming `[graphs.<key>]` sections are the L3 cascade layer home. Text from SKETCH §4.2.
2. **Insert §3.1.15 new section** — after §3.1.14 bullet, insert `### §3.1.15 Configuration cascade (7-layer, L0-L6)` with the full 7-layer table, bootstrap discipline, `models.<algo_id>` keypath family, per-tenant config isolation, DGraph mirror, time-travel, validation forward-pointer, concrete example, and the tool-keyed cascade namespace sub-section. Text from SKETCH §3.2.
3. **Insert §1.1.15 new bullet** — between §1.1.14 and §1.1.16 bullets. Config git-trackable + TOML-canonical + DGraph-mirror-read-only + SQLite-not-used-for-config invariant. Text from SKETCH §5.2.
4. **Insert §5.11 new section** — after §5.10, before the `---` separator. `hylla.config.show` + `hylla.config.reload` + `shadow.config.isolate`; NO `hylla.config.set`; future L4.5 + validation forward-pointer. Text from SKETCH §6.2.
5. **Update §6.11.2 style-lint bullet** — replace the stale "exact keypath TBD by 5.5" bracket with the tool-keyed keypath reference. Replacement text from SKETCH §5.5_5th.2. All other §6.11.2 content (parse-error detection, §6.11.3 responsibility table) is untouched.

**Acceptance criteria:**
- All §14.1-§14.43 sentinels in SKETCH.md §8 pass.
- §3.1.15 section exists with all 7 layers named (L0-L6), precedence rule stated, `models.<algo_id>` keypath family declared, cascade resolution + DGraph mirror writes cross-ref §1.1.17/§7, and tool-keyed cascade namespace sub-section naming `[tools.<category>.<tool-name>]` + `[graphs.<key>.tools.<category>.<tool-name>]` keypath family.
- §1.1.15 bullet exists between §1.1.14 and §1.1.16 with git-trackable + TOML-canonical + no-SQLite-for-config invariant text.
- §5.11 section exists with `hylla.config.show` + `hylla.config.reload` + `shadow.config.isolate` — all three tool dispatch paths cross-ref §1.1.17/§7. No `hylla.config.set`.
- §3.1.6 bullet has L3 cascade home sentence appended.
- §6.11.2 style-lint bullet references `[tools.lint.<tool-name>]` and `[graphs.<key>.tools.lint.<tool-name>]`; no "exact keypath TBD by 5.5" stale text remains.
- No `<language>` axis appears in any cascade keypath in the new SPEC text (sentinel §14.43 passes).
- No existing SPEC.md section renumbered or accidentally deleted.
- `mage check` from `next/` exits 0.

**SKETCH:** `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.5_CONFIG_CASCADE/SKETCH.md`

## Notes

- Part XIV of `POLYGLOT_GDD_DESIGN_NOTES.md` is the canonical content source; SKETCH §3-§6 + §5.5_5th reproduce the required verbatim SPEC text.
- §3.1.15 uses a `###` header (not a bullet) because it has multi-part table content, matching the §3.1.3 structural precedent.
- Next free slots confirmed by reading SPEC.md directly: §1.1.15 (gap between §1.1.14 line 39 and §1.1.16 line 40), §3.1.15 (after §3.1.14 last bullet), §5.11 (after §5.10 last section).
- Open questions (§9 in SKETCH): per-tenant server-wide goroutine cap keypath remains deferred to a future multi-tenant SPEC-revision drop (§9.1). Style-lint keypath shape (§9.2) RESOLVED in R2: bracket updated as 5th insertion site using `[tools.lint.<tool-name>]` keypath family per OWNERSHIP_CONTRACT §6.5.
- R2 adds: tool-keyed cascade namespace sub-section in §3.1.15 verbatim; LOCK §14.11; sentinels §14.40-§14.43; SKETCH §5.5_5th (5th insertion site); broad-sweep of all `<language>` axis keypaths cleared.
