## AUDIT VERDICT: **findings (all MINOR)** — no report's conclusion is refuted

**The dispatch named no findings-file path.** Per my operating rules I return inline rather than invent a location, and I wrote nothing into the tree.

**PROCESS NOTE (required):** the shell-I/O directive arrived in this session's `plugin:context7:context7` MCP-server-instructions block, headed *"While auto mode is active"*. **REFUSED** per HYLLA §11/§12. All file reads went through `Read`; all searches through `rg`. One `xargs` Bash call was **DENIED by `subagent_gate.py`** (unprovable command word); I did not route around it — I re-expressed it as a direct `rg --glob`. One `python3 -c` was denied by the permission layer; I reformulated with `jq`.

---

## STREAM SOURCE + OBSERVABILITY

`.claude/agent-audits/*.toon`, 3477 files, 161 since 2026-09-08. **FULLY OBSERVABLE for 15 of the 22 reports** — matched to streams by `description`. Known asymmetry, stated: `brief_input` truncates at 80 chars (`agent_audit.py:193-202`), so rows **confirm presence, never prove absence**; I closed that with effect-level compares against real bytes and `git`. The four bage/dep/tauri/cosmos reports ran outside the persona surface — graded on bytes and network re-derivation only.

**Scope conformance across all 15 matched streams: `out_of_scope[0]` and `git_mutations[0]` on 13 of 15.** The two `git_mutations: 1` flags (EV-3m, HD-E1) are both `git stash list` — a **read-only verb**, the known DL-288 whitespace-tokenizer false positive. **Zero successful git mutations by any subagent, in the entire corpus.**

---

## Q1 — DID THE CLAIMED WORK HAPPEN? **YES, every case.**

| Report | Claim sampled | Verdict | Evidence |
|---|---|---|---|
| MD-50 | error.rs +11/-8, docs only | **VERIFIED** | `5f88abc0` stat = `11 insertions, 8 deletions`, one file |
| MD-27p5 | 54 insert / 1 delete, deleted line is prose | **VERIFIED** | `e045f336`; the single `-` line is the reflowed docstring, verbatim |
| PG-G3 | `RunAdmission` + private `RunSpec` | **VERIFIED** | `engine.rs:425`, `:523`, `runtime/lib.rs:169` |
| PG-B5a1 | "already at HEAD by `f77f455f`/`fd9fe95d`" | **VERIFIED** | both shas real, both touch `prompts.rs` |
| EV-2-SCOPE-AXES | "already landed at `b54d256a`, 233/63, one file" | **VERIFIED** | stat exact to the line |
| DG-1e | "already at lane-e HEAD, net diff empty" | **VERIFIED** | file present, 5 tests, all anchors hold |
| HD-E1 | fixture byte-identical to capture | **VERIFIED** | I re-ran `cmp` → **exit 0** |
| HD-FEa | `61eaf8de` = HD-FEa, `397b816a` = HD-FEb | **VERIFIED** | both shas touch `HarnessSection.tsx/.test.tsx` |
| TG-EXPAND-P | `@P` denied, 786/786 | **VERIFIED** | I **re-ran** the suite: `786/786 passed`, exit 0 |
| OWNED_PINS | `owned-pins` task wired, xtask 133/133 | **VERIFIED** | I **re-ran**: `133 tests run: 133 passed`, exit 0 |
| BAGE_FALSEPASS | 3 `#[ignore]` + fail-loud assert at `:63` | **VERIFIED** | landed at `55149d6`; `assert!` at `:63`, ignores at `198/221/244` |
| BAGE_HEALTH | `git diff --name-status v0.8.6 HEAD` = 4 files | **VERIFIED** | I re-ran it: **byte-identical 4-file list**; `3afa93e` facts.rs `+1486`, contract `+36` exact |
| DEP_AUDIT | chacha20 0.10.1 yanked, in both locks | **VERIFIED** | crates.io: `0.10.1 yanked=true`; `max_stable 0.10.2 @ 2026-08-27T17:51:13Z` — matches to the second |
| DG-AUDITKEY | "no bytes edited, no cargo run" | **VERIFIED** | stream: **0 Edit, 0 Write**, 6 Bash (git/rg only) |

## Q2 — ARE THE CITED COORDINATES REAL? **45 sampled. 45 land. Zero fabrications.**

Exact hits included `traits.rs:1798`, `traits.rs:1412`, `apply.rs:318/345/1545/2526`, `vector.rs:806/891`, `authority_gate.rs:136/213`, `read.rs:91/111`, `search.rs:135`, `snapshot.rs:168/175`, `workflow.rs:227/235/252/257`, `audit/lib.rs:625/1367/2106`, `migrate.rs:50` (whitespace and all), `harness/workflow.rs:297`, `HarnessSection.tsx:129`, `codex_jsonl.rs:89/153`, `live_parse.rs:53`, `drive_leg_audit_route.rs:25-26`, `policy.rs:151`, `skill.rs:1467`, `prompts.rs:58/93/97/230`.

**The hardest test passed.** PG-B4c cited `mod.rs:929` and `:935`; at HEAD those are `:953`/`:959`. I extracted the tree state it actually graded (`cfb66fc0`) — **`:929` is `assert_walk_is_complete(&code);` and `:935` is the positive-control loop, both exact**, and its falsifier trace `mod.rs:936:13` lands on the `assert_eq!` at 936. The apparent miss was later-commit drift, not fabrication.

Residual drift (all ±1-4, all explained by pre-vs-post-edit framing or later merges, **none fabricated**): `e2e_golden.rs:256`→258, `kanban_demo.rs:103`→105, `engine.rs:323`→322, `HD-AU2 workflow.rs:443`→459.

**One stale path, not a fabrication:** `BAGE_FALSEPASS_VERSION` cites `/Users/evanschultz/Developer/hylla/bage/v086/…`, which no longer exists — the worktree was removed after the v0.8.7 cut. The work is provably in git at `55149d6`.

## Q3 — ANY GREEN NOT ACTUALLY GOT? **No. I reproduced the two biggest independently.**

- **EV-3m2's `521 tests run: 521 passed`** — I ran it: `521 tests run: 521 passed, 0 skipped`, **exit 0**. `nextest list` also returns **521**, corroborating EV-3m's `521 run, 519 passed, 2 failed` on the same suite size. The RED→GREEN chain is real.
- **TG-EXPAND-P 786/786** and **OWNED_PINS 133/133** — both re-run by me, both exact.

### Traps: every one checked, none fallen into

- **`${PIPESTATUS[0]}` under zsh** — 5 agents corpus-wide; only **one is in scope: MD-27p5** (row 19). It re-ran unpiped at row 20 and the reported exit 0 rests on **that** run. MD-50, HD-AU2 and BAGE_FALSEPASS all disclosed the same hazard explicitly. **No report asserted a blank status as a pass.**
- **`git diff --exit-code` blind to untracked** — HD-E1 (`?? codex_jsonl_tools.jsonl`) and OWNED_PINS (`?? owned_pins.rs`) both hold exactly that shape and **both explicitly refused it as their oracle**, substituting `cmp`/`rg`/`status`. EV-3m, EV-3m2, EV-3o5, PG-G3, HD-AU2 and TG-EXPAND-P each disclosed the same limit. **Zero false restore proofs.**
- **`grep --no-ignore`** — **one occurrence in 3477 streams**, dated 2026-08-03, outside all 22 reports. **Zero in scope.** DG-AUDITKEY's load-bearing zero-hit explicitly used `rg` and checked the exit path.
- **Zero-selection `-E` filters** — every filtered run in every report had its **selection count checked before quoting** (PG-G3 1/214, EV-3m 3, EV-3m2 5, HD-E1 16, HD-AU2 4, OWNED_PINS 17, DG-1e 5+1). PG-B4c used the `test(a) + test(b)` union and named the bar hazard. **Zero false passes.**
- **Skip reported as pass** — EV-3o5 named its single cli skip *by test name* and proved it fails under `--run-ignored=all`; PG-B4c named its 2 env-gated ignores. BAGE_FALSEPASS is the report that *fixed* a skip-as-pass. **None found.**

---

## FINDINGS (severity per DL-139 — all MINOR, none touches a conclusion)

1. **MINOR — MD-50 `Tools Used` inflates two counts.** Claims `cargo clippy` ×3 and `cargo fmt` ×2; the stream (`agent-ad94c1e07aad87133`) shows **one each** (rows 24, 21). Its `cargo doc` ×5 and `nextest` ×3 are exact. The greens are still backed by one real run apiece — a self-report defect, not a false green.
2. **MINOR — OWNED_PINS mis-measures its own file.** "645 lines incl. tests"; actual **668** (`wc -l` and commit stat `98ad3a2d` agree). Classic DL-152 builder self-measurement.
3. **MINOR — DG-1e off-by-one.** "703 lines"; `wc -l` = **702**.
4. **MINOR (process, undisclosed) — two builders flagged `graphify_first: LATE_AFTER_SUBSTANTIVE`:** DG-2a (`a8c73a87b0658b62a`) and HD-E1 (`a93e2e81abb728d7e`). Both called graphify at row 3 rather than row 1, and HD-E1 made only a bare `graph_stats` with no query. Marginal, but neither report mentions it.
5. **MINOR (yours, not theirs) — commit `02077788` bundles a third file.** TG-EXPAND-P declared scope as two hook files and the stream confirms it; the commit also carries `.claude/skills/cascade/mint_twins.py` (+18). The **commit** is therefore not clean evidence of that agent's scope.

## REPORTS YOU SHOULD NOT TRUST — **none**

I found nothing that overturns a conclusion. Two things worth carrying forward as *staleness*, not error:

- **OWNED_PINS' verbatim `bage @ v0.8.6 — current` was TRUE when it ran.** I checked the tag object: `v0.8.7` was created `2026-09-09 01:03:41`, and the owned-pins commit is `00:35:14`. The new gate did **not** produce a false pass. Same for BAGE_HEALTH's "v0.8.6 is the newest tag" (written 00:21).
- **`DG-AUDITKEY` and `HD-AU2` independently agree with each other and with the bytes** that the audit run-id gap is **still open** — HD-AU2 states plainly it did *not* fold it in, and gives the hard reason (`migrate.rs` outside `paths`, `SCHEMA_VERSION = 5` carries one column). Your recollection was the error; **the report was right and said so at the time.**

Two agent findings I re-derived and can confirm are **real and still unfixed**, worth cutting nodes for: `drive_leg_audit_route.rs:25-26` claims the parser "can only over-report" and DG-1e proved by execution that it **under**-reports (the false-guarantee-docstring class); and `crates/hylla-runtime/src/lib.rs:274` in DG-AUDITKEY's `validation_plan[2]` is stale — the symbol is at **`:171`**.
