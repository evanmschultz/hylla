# R4 — HANDOFF, MVP_EXECUTION_PLAN, PLATFORM_VISION

> Researched by `cas_research`, transcribed by the orchestrator — that persona holds no
> `Write`/`Edit`. Misrouted dispatch, orchestrator's error. Research is the agent's.

## Counts

| document | rows | verdicts | dispositions |
|---|---|---|---|
| `docs/HANDOFF.md` | 30 of ~120 assertions — **coverage is partial and stated as such** | VERIFIED 10 · STALE 9 · REFUTED 3 · CONTRADICTED 3 · UNVERIFIED 3 · PARTIAL 1 · DUPLICATE 1 | FIX 13 · KEEP 10 · hold 3 · DELETE 2 · CONSOLIDATE 1 · ASK 1 |
| `docs/MVP_EXECUTION_PLAN.md` | 19, whole file | STALE 8 · DUPLICATE 5 · VERIFIED 3 · CONTRADICTED 2 · PLANNED-dead 1 | DELETE 8 · CONSOLIDATE 5 · KEEP 3 · FIX 3 |
| `docs/PLATFORM_VISION.md` | 12, whole file | VERIFIED/KEEP-historical 6 · DUPLICATE 3 · CONTRADICTED 2 · STALE 1 | KEEP 5 · ASK 3 · FIX 2 · CONSOLIDATE 1 · DELETE 1 |

## §0-START's pending chain does NOT match reality — five of nine directories

Nine `check_nodes.py` runs, executed:

| dir | checker | records | what HANDOFF says |
|---|---|---|---|
| doc-consol | GREEN, 0 problems | 24 | `:168` predicts RED, `:189` says GREEN with 21 nodes — self-contradictory, and 21 is wrong |
| emb-batch | RED, 24 | 24 | `:325` "14 node records; plan-QA twins MISSING" — both wrong |
| gate-fix | GREEN | 14, all complete | `:153` CLOSED — correct |
| pdfcaps | RED, 3 | 13 | not in the chain |
| seal-enforce | GREEN | 44, 29 complete | `:162` "23 nodes, 7 refuted rounds, round 8 owed" — wrong on all three |
| seal-migrate | GREEN | 26 | `:172` says 23 |
| t0-eviction | **RED, 24** | 33 | `:456` says GREEN — refuted |
| toolgate | GREEN | 14, all pending | **absent from the chain entirely** |
| tooling | RED, 19 | 29, 2 `failed` | `:183` correct |

## The five that matter

1. **`:296-299` is the most dangerous line in the file.** It states "`DL-236` IS NOT YET ENFORCED … each reports exactly two `must be blocked_by` failures". REFUTED — the checker now enforces DL-236 by name and gate-fix/seal-enforce report **zero** problems. HANDOFF is acted on WITHOUT re-derivation, so this tells the next orchestrator to fix a RED that no longer exists and calls an enforced ruling unenforced.
2. **`:303` push state is stale by 56 commits.** Claims HEAD `d6f4adfa` / 26 unpushed; real HEAD `32379fd1`, 82 unpushed (no-fetch caveat — `git fetch` is denied to subagents). Its zero-Rust claim still holds: `git diff --name-only 84c1a34a..HEAD | grep -cE '\.(rs|ts|tsx)$'` = **0**.
3. **FORK-3 is asserted both CLOSED (`:440`, by DL-206) and "open and owed a ruling" (`:1181`)** — a live internal contradiction inside the state authority. Needs a developer ruling, not an edit.
4. **`emb-batch` `:323-330` is wrong in the direction that unblocks work** — says the plan-QA twins are MISSING and `EB-FORK` needs a ruling; both twins exist and `EB-FORK` is `complete`, consistent with `:27` (DL-227 "Closes `EB-FORK`") three hundred lines earlier in the same file.
5. **`MVP_EXECUTION_PLAN.md` is ~60% dead.** §0-A `active_units[36]` duplicates HANDOFF `open_units[19]` (HANDOFF says so verbatim); §2 lanes, §3 waves, Tracks S/Sk/G are landed-or-never-used framing. Only Tracks **Em, Hs, V, Q4-Q6** remain authoritative unit specs.

## §0-STOP / §0-NOW — ZERO stale references in this slice

`rg -n '0-STOP|0-NOW' docs/HANDOFF.md` → exit 1, no hits. HYLLA.md:21's warning is satisfied for
HANDOFF. Live references survive only in files DL-203 marks historical:
`docs/archive/WAVE2_PLAN.md:9` and `docs/archive/REMEDIATION_AND_ENRICHMENT_PLAN.md:9` both point at
"`docs/HANDOFF.md` §0-NOW" as a live target — and `WAVE2_PLAN.md:9` carries a **"Do not delete:
referenced by"** clause resting on it. Plus 10 historical mentions in the append-only decisions log
(carve-out, leave).

## PLATFORM_VISION.md:200-204 — KEEP, verified verbatim, not edited

`:200-201` = "**RATIFIED: omp = omp.sh** (Pi fork) — an EXAMPLE harness, not special; generic tuple
covers any harness. Isolation wrapper must defeat its .claude/.codex MCP auto-inherit."
`:202-204` = "**RATIFIED: fusion = BOTH paths, user-selectable** — OpenRouter-style naive backbone
AND bage unit-level fusion; full customizability, lock-in nothing. Users can design their own
fusion/judge compositions." Matches HYLLA.md's protection note exactly.

## Unsettled — rulings owed

- **FORK-3**: which of `:440` / `:1181` is current.
- **PLATFORM_VISION rulings relocation.** `HANDOFF:406` records it as "STILL DEFERRED, not ruled".
  §RULINGS (`:186-221`) and R-A..R-K (`:222-259`) duplicate the decisions log and
  `MVP_EXECUTION_PLAN.md:141-158`. Under DL-203 exactly one home exists. **ASK.**
- **`PLATFORM_VISION:236` R-C cites `gdd.rs next_version`** — HYLLA.md §10 records that citation as
  DANGLING (no `gdd.rs` in `hylla-gdd`; real mint is `hylla-mcp/src/tools/gdd.rs:1024-1025`).
  Retargeting a *ratified ruling's* citation is a ruling-record edit. **ASK.**
- **`tooling/TL-B1.json` and `TL-B2.json` carry `"status": "failed"`** — TERMINAL per HANDOFF
  `:201-215`. They are BUILD nodes, not QA twins, so `:208`'s claim is literally true, but whether
  `tooling` is structurally dead needs the `SM-B1a` recovery arm, not a doc edit.
- **UNVERIFIED, unretrievable in-lane:** last hosted-CI SHA (`gh` unavailable) · true `origin/main`
  position (`git fetch` denied; 82 is a no-fetch count) · `:1272` throwaway target dir outside the
  worktree · `0-DEMOS` rows `:601-616` ("re-verified 2026-08-09", 17 days stale).

## Graph-count note

`graphify-out/graph.json` reads **16802 nodes / 43946 links** — not the 16798 quoted in the dispatch,
nor the 16,218 at `HANDOFF:657`. That drift is itself the evidence for that line's own
"re-derive, never quote" caveat.

## SEARCHES RUN

`git log --oneline -15` · `git status -sb` · `wc -l` on all three · `rg -n '^#{1,4} ' docs/HANDOFF.md` ·
`git rev-list --count origin/main..HEAD` (=82, no fetch) · `git rev-parse --short=8 HEAD` (=32379fd1) ·
`git diff --name-only 84c1a34a..HEAD | grep -cE '\.(rs|ts|tsx)$'` (=0) ·
`git log --oneline d6f4adfa..HEAD | wc -l` (=56) · `check_nodes.py` on all nine cascade dirs ·
per-dir `grep -h '"status"' | sort | uniq -c` · `rg -n '0-STOP|0-NOW'` across docs/, HYLLA.md,
.claude/, SPEC.md · `rg -n 'auto-clean'` across six docs · `rg -c 'G12' SPEC.md` (=0) ·
`rg -n 'DEFAULT_SEARCH_LIMIT|fn search' crates/hylla-storage-libsql/src/search.rs` ·
`rg -n 'with_content_embedding' crates/ --glob '!*tests*'`.
