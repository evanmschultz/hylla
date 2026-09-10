VERDICT: REFUTED · node `SB-A-v2-plan-qa-proof` · 1 BLOCKING, 3 MAJOR, 3 MINOR
recorded: `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/36-2026-09-06-space-corpus-binding/SB-A-v2-plan-qa-proof.json`

**BLOCKING | SB-A8.json:4, SB-A9.json:4, SB-A10.json:4 | `"parent": null` | three named acceptance owners are orphans.** `rg -c '"parent": "SB-A-v2"'` returns 21 records = SB-A1..SB-A7 + 14 twins ONLY. SB-A8/A9/A10 and their 6 twins are detached. SB-A-v2.json:40 `require_children_complete: true`; clauses at :20 (TRANSPORT AND SCOPE → SB-A8), :22 (ROOT DECLARATION → SB-A9), :23 (DURABILITY EVIDENCE → SB-A10) and validation_plan :34 ("Grade SB-A1 through SB-A10") all name them. Segment can report complete with 3 of 10 owners unbuilt. `check_nodes.py` → `nodes=86 problems=0 RESULT: GREEN` — it performs no parent-linkage check, so the only automated gate is blind to this.

**MAJOR | SB-A8.json:28-33, SB-A9.json:27-32, SB-A10.json:35-40 | `"prod_symbols": 0, "prod_loc": 0, "test_loc": 0, "prod_files": 0` | sizing not STATED, and no `sizing_rederived`.** A1–A7 all carry real figures.

**MAJOR | SB-A6.json:99-101 | three distinct falsifiers (constant branch · lookup-failed text collision · lookup in render body) | DL-241 multi-oracle, should split.** Contrast SB-A5.json:87, which explicitly defends its two controls as "mutations of the same result decision" — A6 makes no such argument.

**MAJOR | SB-A4.json:22-24 + :80-82 | RESTORE ORACLE · WRITE CONTROL · HARNESS CONTRACT, each with its own falsifier | three oracles.** The segment itself assigns A4 two product observables (:17 restore, :23 durability).

**MINOR | SB-A3.json:90 / SB-A5.json:89 / SB-A6.json:105 / SB-A7.json:77 | in-prose sizing contradicts the canonical `sizing` field** (A3 prose 2/34/140 vs field 1/26/150; A5 2/40/140 vs 3/48/120; A6 4/110/290 vs 3/88/240; A7 3/65/200 vs 2/48/150). Builder reads the field.

**MINOR | five new e2e specs | no zero-console-error clause.** `console-collectors.ts` is used by 10+ existing specs; none of `space-root-surface` / `space-root-restore` / `space-binding` / `space-root-declare` / `space-root-declaration-error` names it in acceptance.

**MINOR | checker advisory on SB-A2 (+2 twins) | "cites file.rs:99 beside fs_stat" | FALSE POSITIVE, do not chase.** SB-A2.json:9 correctly reads StatKind at `:99` and fs_stat at `:442`; both verified.

**VERIFIED (nothing refuting found):** every `anchor_state: "existing"` symbol resolves — `client.ts:161/262`, `store.ts:5` (SpaceMeta today has neither `branch` nor `artifactId`) `:27`, `useSpaces.ts:52/86`, `useSpacesBoot.ts:55/64/101/102`, `activeSpace.ts:24`, `serialize.ts:202`, `SpaceSwitcher.tsx:364`, `InlineRename.tsx:11`, `popover.tsx:20`, `alert.tsx:30`, `App.tsx:966` (reads `spaces.find(...)?.root` live, so A7 needs no App.tsx edit — paths correct) and `App.tsx:922-933` as the only root writer, `sidebar/types.ts:1`, `fs/file.rs:99/442` with symlink at `:451` checked **before** dir at `:453` (SB-A2's stated trap is real), `workspace.rs:20`, `package.json:78`, `Cargo.lock:7683`, `settings/trust.rs:207/704`, `lib.rs:246`, `playwright.config.ts:249-258` (the three viewports the droplets reference as "configured projects"). Blocker graph acyclic and structurally enforces the stated one-Playwright-at-a-time chain; shared-file discipline holds on `SpaceSwitcher.tsx`, `tauri-mock.ts`, `useSpaces.ts`. SB-B1's four wire tags (`unknown`/`denied`/`trusted_unbound`+root/`bound`+root+artifact_id) match what A5/A6/A8 mirror. **Scope constraint HELD** — no droplet rebuilds terax; all reuse `InlineRename`, `SpaceRow`, `Popover`, `Alert`, the existing store and the existing `fs_*` commands.

**Observation that would have made me say SUPPORTED and did not appear:** SB-A8/A9/A10 (+6 twins) attached to `parent: "SB-A-v2"` with real sizing stated.

**Process note:** `brief.py` render was REFUSED by the planner/QA gate (only `node.py`/`check_nodes.py` are exempt); I graded from the records directly. I received no instruction preferring shell tools over the built-ins.
