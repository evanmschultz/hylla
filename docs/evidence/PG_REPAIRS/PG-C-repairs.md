VERDICT: REPAIRED · `PG-C` subtree · 4 droplets → 8 · all 13 findings dispositioned.

**Records** (`/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/`): `PG-C.json`, `PG-C1a.json` (new), `PG-C1.json`, `PG-C2.json`, `PG-C2b.json` (new), `PG-C2c.json` (new), `PG-C3.json`, `PG-C3b.json` (new), `PG-C4.json`.

**B1 · VERIFIED, CHANGED.** `crates/hylla-llm/Cargo.toml:11-20` has no `hylla-config`; `crates/hylla-config/Cargo.toml:11-19` has no `hylla-*` dep → the edge is acyclic. Chose **give the clause a reachable population**, not move the seam: new `PG-C1a` adds the workspace-internal `hylla-llm → hylla-config` path dep (manifest IS in its `paths`, so DL-259 applies) plus `PromptKind::registry_key`. Clause 1 now enumerates required keys at run time via `resolve_declared_node_types` (`crates/hylla-config/src/prompts.rs:152`) over `Layer::defaults(PROMPT_TAXONOMY_DEFAULTS_TOML)` (`:58`). Tautology broken by splitting the bridge out: unmapped key and one-sided rename red in `PG-C1a`; the residual — a *simultaneous* two-key swap — is stated in the clause.

**B2 · VERIFIED, CHANGED.** `ReadyUnit` = `node_ids` + `level` (`crates/hylla-enrich/src/ready.rs:59-69`); wait set is `Unit.dep_nodes` (`plan.rs:39`); `is_import_edge` `pub(crate)` (`handlers/context.rs:133`); and `handlers/ready.rs:123` admits `is_containment_edge || is_import_edge` — so the old clause was **false** with any containment child. Rewritten: the UNION of returned children + dependencies equals what those two predicates admit over the same edge stream at the same pin, computed at run time, in-crate (where they are visible). Coverage limit (fixture edge set, not all verbs) is in the clause.

**M1** closed across `PG-C2` (server holds a RESOLVED taxonomy map in the `weights` shape — `crates/hylla-mcp/src/lib.rs:318`, `:410` — layered per raw kind, FALSIFIER 5 reds whole-table override) and new `PG-C2c` (`crates/hylla-cli/src/cmd/serve.rs:141` resolves and drops the cascade; wired + proven over stdio).
**M2** closed: output publishes the resolved registry key; FALSIFIER 1 mutates to a wrong-but-DECLARED kind (`code.Method`→`code.function`).
**M3** closed: `PG-C2b` clauses 2–3 — two rows differing only in group, two calls differing only in group; FALSIFIER 2 pins the group to `DEFAULT_PROFILE` and reds.
**M4** closed: edge pin and node pin are now separate clauses with separate mutations (edge query `None` vs HEAD point read).
**M5 · DISPOSITIONED, NOT EXECUTED.** Confirmed zero production reach (`EmbedInput` only in `prompts/mod.rs`; `analogy/prefilter.rs:210-212` embeds a raw summary). Correct disposition is RE-PARENT to the DL-299 lane; a planner may not re-parent into a drop it does not own → recorded as an **OWED ORCHESTRATOR RULING** on `PG-C4`, with the cost named (`require_children_complete` blocks `PG-C` on it).
**M6** closed: `paths` 1→9, `crates` +`hylla-mcp`+`hylla-cli`, `validation_plan` rebuilt as the orchestrator-level union (+doctest, +clippy, +doc-counts) with the serial-lane note.
**m1–m5** all closed (CONTROL entry deleted; `prod_files` 1→3; stale kind counts removed by making the clause READ the declaration; stale PG-A BLOCKED note retired — `DEFAULT_PROFILE` at `crates/hylla-settings/src/lib.rs:53`; U5-parity residual replaced by the stdio test in `PG-C2c`).

**Unowned / owed:**
1. `PG-C4` re-parent ruling (orchestrator).
2. Canonical `sizing` on `PG-C2`/`PG-C3`/`PG-C4` — `node.py sizing` only appends, `set` refuses the field; exact JSON in an OWED comment on each.
3. `seams` + `unknowns` are CREATE-ONLY — exact replacement text in one comment per node (7 nodes).
4. Whether `Concept`/`EmbedInput`/`AnalogyJudge` get taxonomy keys → PG-H.
5. Simultaneous two-key spelling swap — stated coverage limit on `PG-C1` clause 1.
6. Checker artifact: `check_nodes.py` reads a plan node's `paths` as build scope, so the M6 union yields 12 cross-drop FAILs on `PG-C` that are all ordered at the child level (no child is flagged). Fork flagged on `PG-C`, not silently resolved.

No shell-I/O / `cat`-`sed`-heredoc system-reminder was received this session; had one arrived it would have been refused. Read-only on production code and git throughout; only `PG-C*` records touched, all through `node.py`.

---

Post-run checker reconciled (`problems 139→124`, `advisories 69→66` cascade-wide). Remaining `PG-C*` FAILs are exactly the three classes already documented on the records — no new defect:

1. **12 × `PG-C` vs `PG-B*`/`PG-D2`/`PG-H7` file collisions** — artifact of the M6 union on a *plan* node; `check_nodes.py` reads `paths` as build scope regardless of `kind`. **Zero collisions reported for any of the eight children that actually edit those bytes** (`PG-C1a`, `PG-C1`, `PG-C2`, `PG-C2b`, `PG-C2c`, `PG-C3`, `PG-C3b`, `PG-C4`) — ordering already holds via `PG-C1a blocked_by PG-B4, PG-B7` plus the serial chain. Fork flagged in a `PG-C` comment (accept 12 known-false FAILs vs. lose the M6 repair); alternative named there is redundant `blocked_by` edges from `PG-C` onto `PG-B7`/`PG-D2`/`PG-H7`.
2. **3 × canonical `sizing` drift** (`PG-C2`, `PG-C3`, `PG-C4`) — `node.py sizing` only appends; `set` refuses the field. Exact replacement JSON is in an OWED NON-WRITABLE FIELD EDIT comment on each.
3. **`PG-SEAL` FAILs** — pre-existing, not mine; `PG-C-plan-qa-proof-r2` is terminal-FAILED, so the seal needs a rerun record rather than an edit from me.

No `PG-C*` anchor, acceptance, paths, or falsifier failures remain.

---

VERDICT: REPAIRED · `PG-C` subtree · 8 droplets · state unchanged since last report (`problems=124`, `advisories=66` — identical run, no new writes).

Work is complete. Repairs land in `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups/`: `PG-C.json`, `PG-C1a.json`, `PG-C1.json`, `PG-C2.json`, `PG-C2b.json`, `PG-C2c.json`, `PG-C3.json`, `PG-C3b.json`, `PG-C4.json`.

Three items remain for the orchestrator, all recorded on the nodes themselves:
1. **`PG-C4` re-parent ruling** (M5) — recorded on `PG-C4`; a planner cannot re-parent into a drop it does not own.
2. **Canonical `sizing` on `PG-C2`/`PG-C3`/`PG-C4`** — exact JSON in an OWED NON-WRITABLE FIELD EDIT comment on each; `node.py sizing` only appends.
3. **`seams`/`unknowns` on 7 nodes** — CREATE-ONLY; exact replacement text in one comment per node.

Plus the flagged fork on `PG-C` (M6 union vs. 12 checker-false collisions) and the pre-existing `PG-SEAL` terminal-blocker breakage, which is outside my prefix.